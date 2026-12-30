//! The parts of a returned value as results of their own ([`Function::results`]).
//!
//! A function that returns `Some(v)` or `(v, rest)` makes a cell that its caller reads and frees.
//! Here such a function returns the parts, and the caller reads them where it read the cell:
//!
//! ```text
//! fn find(..) -> ref                    fn find(..) -> [i32, ref]
//!   r = switch tag(t) {                   switch tag(t) {
//!     0 { n = make None; yield n }          0 { return false, "" }
//!     1 { s = make Some(v); yield s }       1 { return true, v }
//!   }                                     }
//!   return r                              unreachable
//!
//! o = call find(..)                     found, v = call find(..)
//! switch tag(o) {                       if found { use(v) } else { .. }
//!   0 { .. }
//!   1 { v = field o#Some.0; use(v) }
//! }
//! ```
//!
//! # Contract
//!
//! ```text
//! Rule ID: multiple results
//! Theory: unboxing of a constructed product result.
//! Equation: f = C[return K(a, b)]; x = f(); D[x.i]   ⇒   f = C[return a, b]; x0, x1 = f(); D[xi]
//! Preconditions: the module is at Stage::ClosuresConverted.
//! Postconditions: the module verifies. Every call of a function with results is a direct call
//!         with one destination per result.
//! Preserves: evaluation order, effects, failures, defects, and the points at which a finalizer
//!         runs. A part that the caller does not read may be released at another point.
//! Deopt: a function that something other than a direct call may call (exported, constant,
//!         external, lifted, used as a value, the `show` of an error), or that suspends. A type
//!         that may hold a finalizer, that a backend holds by value already, or with more words than
//!         the limit. A return of anything but a constructor or a call of a function that this pass
//!         rewrites. A function with no call that only reads the parts.
//! Budget: linear in the size of the module for each round of the selection, which ends when no
//!         function leaves it.
//! Measures: Stats::multi_returns (functions), Stats::multi_return_boxes (calls after which the
//!           value is made again because something other than a read needs it).
//! ```
//!
//! # The results
//!
//! A tuple or a record has one result for each field with a representation. An enum with a variant
//! without fields and one with fields (`Option`) has a `Bool` first, which says whether the value
//! has the fields. That is not left to the field: `Some([])` holds null. Without the fields, their
//! results hold a constant of the representation that reference counting ignores, so a pass may
//! read out of such a result only where the `Bool` is known to be true ([`optional`]).

use emela_core::opt::reduce::may_hold_finalizer;
use emela_core::{CtorRef, Module as CoreModule, Type, TypeId};
use rustc_hash::{FxHashMap, FxHashSet};

use super::Stats;
use super::borrow_signature::functions_taken_as_values;
use super::reuse::{by_value, plain};
use super::sra::{rewrite_stmt, rewrite_term};
use crate::analysis::values::all_scalar;
use crate::heap::compact;
use crate::heap::suspend::children;
use crate::ir::{
    Callee, CaseKey, Const, FnId, Function, LabelData, LabelId, Module, OnFail, Operand, Seq,
    SeqId, Stmt, StmtId, SwitchOn, Term, Value, VarData, VarId,
};
use crate::repr::{Repr, repr_of};

/// Rewrites the functions whose result has at most `max_words` words, and their calls.
pub fn run(m: &mut Module, max_words: usize) -> Stats {
    let mut stats = Stats::default();
    let parts = parts_of_returns(m, max_words);
    if parts.is_empty() {
        return stats;
    }
    let selection = select(m, &parts);
    if selection.returns.is_empty() {
        return stats;
    }
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    let mut changed = Vec::new();
    for id in ids {
        if let Some((f, boxes)) = rewrite(m, &parts, &selection, id) {
            stats.multi_return_boxes += boxes;
            changed.push((id, f));
        }
    }
    stats.multi_returns = selection.returns.len() as u32;
    let ids: Vec<FnId> = changed.iter().map(|&(id, _)| id).collect();
    for (id, f) in changed {
        m.functions[id] = f;
    }
    // Together, because a call is checked against its callee.
    for id in ids {
        super::check_function(m, id);
    }
    stats
}

/// The constructors of an enum with a variant without fields and one with fields.
#[derive(Debug, Clone, Copy)]
struct Optional {
    some: CtorRef,
    none: CtorRef,
}

/// The constructors of `ty` if it is such an enum. The results after the first of a function that
/// returns it are valid only where the first is true.
fn optional(core: &CoreModule, ty: TypeId) -> Option<Optional> {
    let &Type::Enum(enum_id, _) = core.ty(ty) else {
        return None;
    };
    if !plain(core, enum_id) {
        return None;
    }
    let ctor = |variant| CtorRef { enum_id, variant };
    let [a, b] = core.enums[enum_id].variants.as_slice() else {
        return None;
    };
    let (some, none) = match (a.tys.is_empty(), b.tys.is_empty()) {
        (true, false) => (ctor(1), ctor(0)),
        (false, true) => (ctor(0), ctor(1)),
        _ => return None,
    };
    Some(Optional { some, none })
}

/// The results of the calls in `f` that give an optional value: the first one, and the ones that hold
/// a constant without a count where the first is false.
pub(super) fn optional_parts(m: &Module, f: &Function) -> FxHashMap<VarId, Vec<VarId>> {
    f.stmts
        .iter()
        .filter_map(|(_, s)| match s {
            Stmt::Let {
                dsts,
                value:
                    Value::Call {
                        callee: Callee::Direct(g),
                        ..
                    },
                ..
            } if optional(&m.core, m.functions[*g].ret).is_some() => {
                let (&some, parts) = dsts.split_first()?;
                Some((some, parts.to_vec()))
            }
            _ => None,
        })
        .collect()
}

#[derive(Debug, Clone, Copy)]
enum Shape {
    Tuple,
    Record(CtorRef),
    Optional(Optional),
}

impl Shape {
    /// The constructor of the value with fields, or `None` for a tuple.
    fn ctor(self) -> Option<CtorRef> {
        match self {
            Shape::Tuple => None,
            Shape::Record(ctor) | Shape::Optional(Optional { some: ctor, .. }) => Some(ctor),
        }
    }
}

/// How the results of a function hold a value of its type.
#[derive(Debug)]
struct Parts {
    shape: Shape,
    results: Vec<TypeId>,
    /// The result of each field, or `None` for a field without representation.
    fields: Vec<Option<usize>>,
    /// What the results of the fields hold where an optional value has none.
    absent: Vec<Const>,
}

/// The shape and the field types of a tuple, a record, or an optional value.
fn fields_of(core: &mut CoreModule, ty: TypeId) -> Option<(Shape, Vec<TypeId>)> {
    let (id, args) = match core.ty(ty) {
        Type::Tuple(tys) => return Some((Shape::Tuple, tys.clone())),
        Type::Enum(id, args) if plain(core, *id) && !core.enums[*id].is_mutable() => {
            (*id, args.clone())
        }
        _ => return None,
    };
    let shape = match core.enums[id].variants.len() {
        1 => Shape::Record(CtorRef {
            enum_id: id,
            variant: 0,
        }),
        _ => Shape::Optional(optional(core, ty)?),
    };
    let variant = shape.ctor().expect("a constructor of an enum").variant;
    let tys = core.enums[id].variants[variant].tys.clone();
    let tys = tys.into_iter().map(|t| core.types.subst(t, &args));
    Some((shape, tys.collect()))
}

/// Whether the backends may hold a value of `ty`, which is not a scalar, without a cell.
fn inline(core: &CoreModule, ty: TypeId) -> bool {
    repr_of(core, ty) == Repr::Ref && by_value(core, ty, &[], 0)
}

/// The number of machine values that hold a result of type `ty`: those of the scalars of a product
/// without references, and one for any other. A product with references counts as its cell, because
/// whether a backend holds it by value depends on the whole module.
fn words(core: &CoreModule, ty: TypeId) -> usize {
    all_scalar(core, ty).map_or(1, |layout| layout.leaves.len())
}

fn parts(core: &mut CoreModule, ty: TypeId, max_words: usize) -> Option<Parts> {
    if repr_of(core, ty) != Repr::Ref || by_value(core, ty, &[], 0) || may_hold_finalizer(core, ty)
    {
        return None;
    }
    let (shape, tys) = fields_of(core, ty)?;
    let mut results = Vec::new();
    if matches!(shape, Shape::Optional(_)) {
        // There is no constant for an absent value without a cell.
        if tys.iter().any(|&t| inline(core, t)) {
            return None;
        }
        results.push(TypeId::BOOL);
    }
    let mut fields = Vec::new();
    for ty in tys {
        let some = repr_of(core, ty) != Repr::Void;
        fields.push(some.then_some(results.len()));
        results.extend(some.then_some(ty));
    }
    if results.is_empty() || results.iter().map(|&t| words(core, t)).sum::<usize>() > max_words {
        return None;
    }
    let absent = match shape {
        Shape::Optional(_) => &results[1..],
        _ => &[],
    };
    let absent = absent.iter().map(|&t| absent_part(core, t)).collect();
    Some(Parts {
        shape,
        results,
        fields,
        absent,
    })
}

/// A constant that no reference counts.
fn absent_part(core: &CoreModule, ty: TypeId) -> Const {
    match repr_of(core, ty) {
        Repr::I32 => Const::Int(0),
        Repr::I64 => Const::Int64(0),
        Repr::F64 => Const::Float(0.0),
        Repr::Ref => Const::String(String::new()),
        Repr::Void => unreachable!("a result has a representation"),
    }
}

/// The parts of each type that a function which may have results returns.
fn parts_of_returns(m: &mut Module, max_words: usize) -> FxHashMap<TypeId, Parts> {
    let mut seen = FxHashSet::default();
    let mut out = FxHashMap::default();
    for (_, f) in m.functions.iter() {
        if internal(f)
            && seen.insert(f.ret)
            && let Some(parts) = parts(&mut m.core, f.ret, max_words)
        {
            out.insert(f.ret, parts);
        }
    }
    out
}

/// Whether the function alone allows that only direct calls call it and that they get its results
/// at once.
fn internal(f: &Function) -> bool {
    !f.exported
        && !f.constant
        && !f.suspends
        && f.external.is_none()
        && f.env.is_none()
        && f.body.is_some()
}

/// Where the variables of a function are defined and used. Covers the code that the body reaches.
#[derive(Default)]
struct Index {
    seqs: Vec<SeqId>,
    defs: FxHashMap<VarId, StmtId>,
    uses: FxHashMap<VarId, Vec<Use>>,
}

#[derive(Clone, Copy)]
enum Use {
    /// The statement switches on its tag.
    Switch(StmtId),
    /// The statement reads a field.
    Read(StmtId),
    Other,
}

impl Index {
    fn of(f: &Function) -> Index {
        let mut index = Index {
            seqs: f.body.into_iter().collect(),
            ..Index::default()
        };
        let mut next = 0;
        while let Some(&seq) = index.seqs.get(next) {
            next += 1;
            for &s in &f.seqs[seq].stmts {
                index.stmt(s, &f.stmts[s]);
            }
            index.operands(f.seqs[seq].term.operands());
        }
        index
    }

    fn stmt(&mut self, id: StmtId, stmt: &Stmt) {
        self.defs.extend(stmt.dst().map(|d| (d, id)));
        self.seqs.extend(children(stmt));
        match stmt {
            Stmt::Let { value, .. } => match value {
                Value::Field { base, .. } | Value::TupleGet { base, .. } => {
                    self.add(*base, Use::Read(id));
                }
                _ => value.for_each_var(|v| self.add(v, Use::Other)),
            },
            Stmt::If { cond, .. } => self.operands(std::slice::from_ref(cond)),
            Stmt::Switch { on, .. } => match on {
                SwitchOn::Tag(v) => self.add(*v, Use::Switch(id)),
                SwitchOn::Lit(v) => self.add(*v, Use::Other),
            },
            Stmt::Loop { inits, .. } => self.operands(inits),
            Stmt::Block { .. } | Stmt::Protect { .. } => {}
            Stmt::Dup(v) | Stmt::Drop(v) => self.add(*v, Use::Other),
        }
    }

    fn operands(&mut self, os: &[Operand]) {
        for o in os {
            if let Operand::Var(v) = o {
                self.add(*v, Use::Other);
            }
        }
    }

    fn add(&mut self, v: VarId, u: Use) {
        self.uses.entry(v).or_default().push(u);
    }

    fn uses(&self, v: VarId) -> &[Use] {
        self.uses.get(&v).map_or(&[], Vec::as_slice)
    }
}

/// How a function comes to return its parts.
#[derive(Debug, Default)]
struct Returns {
    /// The sequences that end by returning the value that the statement makes: a constructor, or a
    /// call in `forwards`.
    leaves: Vec<(SeqId, StmtId)>,
    /// The calls whose results the function returns.
    forwards: FxHashMap<StmtId, FnId>,
    /// The compound statements whose arms return, each the last one of its sequence.
    sunk: Vec<(SeqId, StmtId)>,
}

impl Returns {
    /// `None` if the function returns a value that is not made for it.
    fn of(f: &Function, index: &Index, parts: &Parts) -> Option<Returns> {
        let mut returns = Returns::default();
        for &seq in &index.seqs {
            if let Term::Return(vs) = &f.seqs[seq].term {
                returns.value(f, index, parts, seq, vs.first())?;
            }
        }
        Some(returns)
    }

    /// Follows the value that leaves `seq` to be returned.
    fn value(
        &mut self,
        f: &Function,
        index: &Index,
        parts: &Parts,
        seq: SeqId,
        value: Option<&Operand>,
    ) -> Option<()> {
        let Some(Operand::Var(v)) = value else {
            return None;
        };
        let ([_], Some(&def)) = (index.uses(*v), index.defs.get(v)) else {
            return None;
        };
        if f.vars[*v].ty != f.ret {
            return None;
        }
        let arms = match &f.stmts[def] {
            Stmt::Let {
                value: Value::Make { args, .. } | Value::Tuple(args),
                on_defect: None,
                on_suspend: None,
                ..
            } => {
                let fits = args
                    .iter()
                    .zip(&parts.fields)
                    .all(|(o, field)| match (o, field) {
                        (Operand::Var(v), Some(i)) => f.vars[*v].ty == parts.results[*i],
                        _ => true,
                    });
                self.leaves.push((seq, def));
                return fits.then_some(());
            }
            Stmt::Let {
                value:
                    Value::Call {
                        callee: Callee::Direct(g),
                        ..
                    },
                on_defect: None,
                on_suspend: None,
                ..
            } => {
                self.leaves.push((seq, def));
                self.forwards.insert(def, *g);
                return Some(());
            }
            stmt @ (Stmt::If { .. } | Stmt::Switch { .. } | Stmt::Loop { .. }) => children(stmt),
            Stmt::Block { label, body, .. } => {
                let mut arms = vec![*body];
                breaks(f, *body, *label, &mut arms).then_some(arms)?
            }
            _ => return None,
        };
        if f.seqs[seq].stmts.last() != Some(&def) {
            return None;
        }
        self.sunk.push((seq, def));
        for arm in arms {
            match &f.seqs[arm].term {
                Term::Yield(value) => self.value(f, index, parts, arm, value.as_ref())?,
                Term::Break { value, .. } if arms_break(f, def, arm) => {
                    self.value(f, index, parts, arm, value.as_ref())?;
                }
                _ => {}
            }
        }
        Some(())
    }
}

/// Whether the sequence breaks out of the block that the statement is.
fn arms_break(f: &Function, block: StmtId, seq: SeqId) -> bool {
    matches!(
        (&f.stmts[block], &f.seqs[seq].term),
        (Stmt::Block { label, .. }, Term::Break { label: to, .. }) if label == to
    )
}

/// Adds the sequences inside `seq` that break to `label`. `false` if one is in a `protect`, or if
/// a failure goes to the label.
fn breaks(f: &Function, seq: SeqId, label: LabelId, out: &mut Vec<SeqId>) -> bool {
    for &s in &f.seqs[seq].stmts {
        let stmt = &f.stmts[s];
        if let Stmt::Let {
            value: Value::Call { on_fail, .. } | Value::Fiber { on_fail, .. },
            ..
        } = stmt
            && *on_fail == Some(OnFail::Break(label))
        {
            return false;
        }
        let before = out.len();
        if !children(stmt).into_iter().all(|c| breaks(f, c, label, out))
            || (matches!(stmt, Stmt::Protect { .. }) && out.len() > before)
        {
            return false;
        }
    }
    if matches!(&f.seqs[seq].term, Term::Break { label: to, .. } if *to == label)
        && !out.contains(&seq)
    {
        out.push(seq);
    }
    true
}

/// What the pass does.
struct Selection {
    /// The functions that get results.
    returns: FxHashMap<FnId, Returns>,
    /// The calls whose value is only read. Of a function in `returns`, any other call that is not
    /// one of the forwarding ones has to make the value again.
    reads: FxHashSet<(FnId, StmtId)>,
}

fn select(m: &Module, parts: &FxHashMap<TypeId, Parts>) -> Selection {
    let taken = functions_taken_as_values(m);
    let shows: FxHashSet<FnId> = m.error_shows.iter().map(|&(_, f)| f).collect();
    let mut returns: FxHashMap<FnId, Returns> = FxHashMap::default();
    let mut indices = Vec::new();
    for (id, f) in m.functions.iter() {
        let index = Index::of(f);
        if let Some(parts) = parts.get(&f.ret)
            && internal(f)
            && !taken.contains(&id)
            && !shows.contains(&id)
            && let Some(r) = Returns::of(f, &index, parts)
        {
            returns.insert(id, r);
        }
        indices.push((id, index));
    }
    let mut reads = FxHashSet::default();
    let mut calls = Vec::new();
    for (id, index) in indices {
        let f = &m.functions[id];
        for s in index.seqs.iter().flat_map(|&seq| &f.seqs[seq].stmts) {
            if let Stmt::Let {
                dst,
                value:
                    Value::Call {
                        callee: Callee::Direct(g),
                        ..
                    },
                ..
            } = &f.stmts[*s]
                && returns.contains_key(g)
            {
                let parts = &parts[&m.functions[*g].ret];
                calls.push((id, *s, *g));
                if dst.is_none_or(|d| only_read(f, &index, parts, d)) {
                    reads.insert((id, *s));
                }
            }
        }
    }
    // A function leaves when it returns the results of one that left. So does one that nothing
    // gains from, and one that is given a value like the one it returns where a caller needs the
    // cell: it writes the new value into the old cell (`opt::reuse`), which a caller cannot do.
    loop {
        let before = returns.len();
        let mut useful: FxHashSet<FnId> = FxHashSet::default();
        let mut boxed: FxHashSet<FnId> = FxHashSet::default();
        for &(caller, s, g) in &calls {
            let forwards = returns.get(&caller).map(|r| &r.forwards);
            if reads.contains(&(caller, s)) {
                useful.insert(g);
            } else if !forwards.is_some_and(|r| r.contains_key(&s)) {
                boxed.insert(g);
            }
        }
        let mut open: Vec<FnId> = useful.iter().copied().collect();
        while let Some(f) = open.pop() {
            for &g in returns.get(&f).iter().flat_map(|r| r.forwards.values()) {
                if useful.insert(g) {
                    open.push(g);
                }
            }
        }
        let leaving: Vec<FnId> = returns
            .iter()
            .filter(|&(id, r)| {
                let f = &m.functions[*id];
                let rebuilds = f.params.iter().any(|&p| f.vars[p].ty == f.ret);
                !useful.contains(id)
                    || (rebuilds && boxed.contains(id))
                    || r.forwards
                        .values()
                        .any(|g| !returns.contains_key(g) || m.functions[*g].ret != f.ret)
            })
            .map(|(&id, _)| id)
            .collect();
        for id in leaving {
            returns.remove(&id);
        }
        if returns.len() == before {
            return Selection { returns, reads };
        }
    }
}

/// Whether every use of `v` reads a part of the value.
fn only_read(f: &Function, index: &Index, parts: &Parts, v: VarId) -> bool {
    index.uses(v).iter().all(|u| match *u {
        Use::Switch(s) => arms(f, s, parts.shape).is_some(),
        Use::Read(s) => match &f.stmts[s] {
            Stmt::Let {
                dst,
                value,
                on_defect: None,
                on_suspend: None,
                ..
            } => {
                let index = match value {
                    Value::Field { ctor, index, .. } if parts.shape.ctor() == Some(*ctor) => index,
                    Value::TupleGet { index, .. } => index,
                    _ => return false,
                };
                match (dst, parts.fields.get(*index)) {
                    (None, Some(_)) => true,
                    (Some(d), Some(Some(i))) => f.vars[*d].ty == parts.results[*i],
                    _ => false,
                }
            }
            _ => false,
        },
        Use::Other => false,
    })
}

/// The arm of the switch for a value with fields, and the one for a value without.
fn arms(f: &Function, switch: StmtId, shape: Shape) -> Option<(SeqId, Option<SeqId>)> {
    let Stmt::Switch { cases, default, .. } = &f.stmts[switch] else {
        return None;
    };
    let arm = |ctor: CtorRef| {
        let case = cases
            .iter()
            .find(|c| c.keys.contains(&CaseKey::Variant(ctor.variant)));
        case.map(|c| c.body).or(*default)
    };
    match shape {
        Shape::Tuple => None,
        Shape::Record(ctor) => Some((arm(ctor)?, None)),
        Shape::Optional(Optional { some, none }) => Some((arm(some)?, Some(arm(none)?))),
    }
}

/// The function with its results and the calls in it rewritten, and how many calls make the value
/// again. `None` if nothing changes.
fn rewrite(
    m: &Module,
    parts: &FxHashMap<TypeId, Parts>,
    selection: &Selection,
    id: FnId,
) -> Option<(Function, u32)> {
    let index = Index::of(&m.functions[id]);
    let mut w = Rewriter {
        f: m.functions[id].clone(),
        index: &index,
        renames: FxHashMap::default(),
        removed: FxHashSet::default(),
        after: FxHashMap::default(),
        boxes: 0,
    };
    let returns = selection.returns.get(&id);
    let mut changed = returns.is_some();
    for s in index
        .seqs
        .iter()
        .flat_map(|&seq| &m.functions[id].seqs[seq].stmts)
    {
        let Stmt::Let {
            value:
                Value::Call {
                    callee: Callee::Direct(g),
                    ..
                },
            ..
        } = &m.functions[id].stmts[*s]
        else {
            continue;
        };
        if !selection.returns.contains_key(g) {
            continue;
        }
        changed = true;
        let ret = m.functions[*g].ret;
        let only_read = selection.reads.contains(&(id, *s));
        let forwards = returns.is_some_and(|r| r.forwards.contains_key(s));
        w.call(&m.core, *s, ret, &parts[&ret], only_read, forwards);
    }
    if let Some(returns) = returns {
        w.returns(returns, &parts[&w.f.ret]);
    }
    changed.then(|| (w.finish(), w.boxes))
}

struct Rewriter<'a> {
    f: Function,
    /// Of the function as it was.
    index: &'a Index,
    /// The destination of a removed read → the result.
    renames: FxHashMap<VarId, VarId>,
    removed: FxHashSet<StmtId>,
    /// The statement to add after a statement.
    after: FxHashMap<StmtId, StmtId>,
    boxes: u32,
}

impl Rewriter<'_> {
    fn var(&mut self, hint: &str, repr: Repr, ty: TypeId) -> VarId {
        self.f.vars.alloc(VarData {
            hint: hint.to_owned(),
            repr,
            ty,
        })
    }

    /// Gives the call one destination per result.
    fn call(
        &mut self,
        core: &CoreModule,
        s: StmtId,
        ty: TypeId,
        parts: &Parts,
        only_read: bool,
        forwards: bool,
    ) {
        let whole = self.f.stmts[s].dst();
        let hint = whole.map_or("r".to_owned(), |d| self.f.vars[d].hint.clone());
        let results: Vec<VarId> = parts
            .results
            .iter()
            .map(|&ty| self.var(&hint, repr_of(core, ty), ty))
            .collect();
        if let Stmt::Let { dst, dsts, .. } = &mut self.f.stmts[s] {
            *dst = None;
            dsts.clone_from(&results);
        }
        let Some(whole) = whole.filter(|_| !forwards) else {
            return;
        };
        if only_read {
            self.reads(whole, parts, &results);
        } else {
            self.boxes += 1;
            let stmt = self.make(whole, ty, parts, &results);
            self.after.insert(s, stmt);
        }
    }

    /// Reads the results where the function read the value.
    fn reads(&mut self, whole: VarId, parts: &Parts, results: &[VarId]) {
        for u in self.index.uses(whole) {
            match *u {
                Use::Switch(s) => {
                    let arms = arms(&self.f, s, parts.shape);
                    let (some, none) = arms.expect("a switch on a value that is only read");
                    let dst = self.f.stmts[s].dst();
                    self.f.stmts[s] = match none {
                        Some(none) if none != some => Stmt::If {
                            dst,
                            cond: results[0].into(),
                            then: some,
                            else_: none,
                        },
                        _ => Stmt::Block {
                            dst,
                            label: self.f.labels.alloc(LabelData {
                                hint: "arm".to_owned(),
                            }),
                            body: some,
                        },
                    };
                }
                Use::Read(s) => {
                    let index = match &self.f.stmts[s] {
                        Stmt::Let {
                            value: Value::Field { index, .. } | Value::TupleGet { index, .. },
                            ..
                        } => *index,
                        _ => unreachable!("a read of a field"),
                    };
                    if let (Some(d), Some(i)) = (self.f.stmts[s].dst(), parts.fields[index]) {
                        self.renames.insert(d, results[i]);
                    }
                    self.removed.insert(s);
                }
                Use::Other => unreachable!("a value that is only read"),
            }
        }
    }

    /// A statement that makes the value of the results.
    fn make(&mut self, dst: VarId, ty: TypeId, parts: &Parts, results: &[VarId]) -> StmtId {
        let part = |i: &Option<usize>| i.map_or(Operand::Const(Const::Unit), |i| results[i].into());
        let args = parts.fields.iter().map(part).collect();
        let none = match parts.shape {
            Shape::Tuple => return self.let_(dst, Value::Tuple(args)),
            Shape::Record(ctor) => return self.let_(dst, Value::Make { ctor, args }),
            Shape::Optional(Optional { none, .. }) => none,
        };
        let some = parts.shape.ctor().expect("a constructor of an enum");
        let mut arm = |ctor, args| {
            let v = self.var("made", Repr::Ref, ty);
            let stmts = vec![self.let_(v, Value::Make { ctor, args })];
            let term = Term::Yield(Some(v.into()));
            self.f.seqs.alloc(Seq { stmts, term })
        };
        let (then, else_) = (arm(some, args), arm(none, Vec::new()));
        self.f.stmts.alloc(Stmt::If {
            dst: Some(dst),
            cond: results[0].into(),
            then,
            else_,
        })
    }

    fn let_(&mut self, dst: VarId, value: Value) -> StmtId {
        self.f.stmts.alloc(Stmt::Let {
            dst: Some(dst),
            dsts: Vec::new(),
            value,
            on_defect: None,
            on_suspend: None,
        })
    }

    /// Makes the function return its parts.
    fn returns(&mut self, returns: &Returns, parts: &Parts) {
        self.f.results = Some(parts.results.clone());
        for &(seq, s) in &returns.sunk {
            match &mut self.f.stmts[s] {
                Stmt::If { dst, .. }
                | Stmt::Switch { dst, .. }
                | Stmt::Loop { dst, .. }
                | Stmt::Block { dst, .. } => *dst = None,
                _ => unreachable!("a statement with arms"),
            }
            self.f.seqs[seq].term = Term::Unreachable;
        }
        for &(seq, s) in &returns.leaves {
            let Stmt::Let { dsts, value, .. } = &self.f.stmts[s] else {
                unreachable!("the value of a leaf");
            };
            let results = match value {
                Value::Make { args, .. } | Value::Tuple(args) => {
                    let args = args.clone();
                    self.removed.insert(s);
                    self.constructed(parts, &args)
                }
                _ => dsts.iter().map(|&d| d.into()).collect(),
            };
            self.f.seqs[seq].term = Term::Return(results);
        }
    }

    /// The results for a constructor with the arguments. An absent part of an optional value has a
    /// constant.
    fn constructed(&self, parts: &Parts, args: &[Operand]) -> Vec<Operand> {
        let mut results = Vec::new();
        if matches!(parts.shape, Shape::Optional(_)) {
            results.push(Const::Bool(!args.is_empty()).into());
            if args.is_empty() {
                results.extend(parts.absent.iter().map(|c| Operand::Const(c.clone())));
                return results;
            }
        }
        let fields = args.iter().zip(&parts.fields);
        results.extend(fields.filter(|(_, i)| i.is_some()).map(|(o, _)| o.clone()));
        results
    }

    fn finish(&mut self) -> Function {
        for (_, seq) in self.f.seqs.iter_mut() {
            seq.stmts = seq
                .stmts
                .iter()
                .filter(|s| !self.removed.contains(s))
                .flat_map(|&s| [Some(s), self.after.get(&s).copied()])
                .flatten()
                .collect();
            rewrite_term(&mut seq.term, &self.renames);
        }
        for (_, stmt) in self.f.stmts.iter_mut() {
            rewrite_stmt(stmt, &self.renames);
        }
        compact(&self.f)
    }
}
