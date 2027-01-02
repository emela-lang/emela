//! Perceus reuse: what a `match` takes apart is moved out of its cell, and the cell is written
//! again by a constructor of the same size.
//!
//! Reference counting gives the fields a `match` binds a reference each and then releases the
//! matched value, whose release walks the same fields to take a reference back and puts the cell
//! on a free list, from which the next constructor takes it. When the value is held once, which is
//! the common case for a value a function owns, all of that cancels out.
//!
//! # Contract
//!
//! ```text
//! Rule ID: C4 Perceus reuse
//! Theory: Perceus, drop specialisation and reuse analysis (Reinking et al.)
//! Equation: dup x; dup y; drop v; …; let d = make C(args)      (x, y views of slots of v)
//!       ⇒   if v is held once { release the other slots of v; t = the cell of v }
//!           else { dup x; dup y; give up the reference of v; t = none }
//!           …; let d = make C(args) in t, or in a new cell if t is none
//! Preconditions: the module is at Stage::RefCounted and balanced, and the reference of a view is
//!         taken where it is first needed (`opt::defer`), so the `dup`s stand before the `drop`.
//!         The constructor of `v` is known at the `drop`: from the arm of a `switch`, a list test,
//!         a read of a field, or the definition of `v`. A part of an optional result where the
//!         value is absent has no cell, so its `drop` releases nothing.
//! Postconditions: Function::unpacks has an entry for each `drop` that moves slots out or keeps the
//!         cell; Function::reuse maps each `let` that writes into a cell to the variable of the
//!         cell. The variable owns the cell like any reference: each path either writes into it or
//!         releases it with a `drop` of DropKind::Cell, which the balance check verifies.
//! Preserves: evaluation order, effects, landings, and the values. The uniqueness test is made at
//!         run time, so a value that is held twice is never written. Which references are released
//!         at the `drop` is the same; no release runs code of the program.
//! Deopt: a function that suspends (a frame would have to save the cell); an error value, a host
//!         value or a type with a finalizer; a type a backend may hold by value, which has no cell;
//!         a constructor inside a loop, for a cell from outside it; a constructor with an edge.
//! Budget: one walk of each function, and for each `drop` of a known constructor a scan of the
//!         statements after it.
//! Measures: Stats::reuse (the constructors that write into a cell), Stats::unpacked (the `drop`s
//!         that move slots out).
//! ```
//!
//! # Where the cell goes
//!
//! The cell of a `drop` goes to the first constructor of the same number of slots after it. Where
//! control splits, each arm looks for its own; an arm without one releases the cell at its start,
//! so memory is not held longer than an arm that uses it needs. The cell may be held across a call:
//! that is what makes an update of a tree reuse the path from the root.

use emela_core::{CtorRef, EnumId, Module as CoreModule, Type, TypeId};
use rustc_hash::{FxHashMap, FxHashSet};

use super::Stats;
use super::multi_return::optional_parts;
use crate::heap::suspend::children;
use crate::ir::{
    CaseKey, DropKind, Function, LabelId, Module, Operand, SeqId, Stage, Stmt, StmtId, SwitchOn,
    Term, Unpack, Value, VarData, VarId,
};
use crate::repr::{Repr, enum_repr, repr_of, repr_of_subst};

/// Moves the slots of matched values out of their cells and reuses the cells. See the module
/// documentation. A second run finds the `dup`s gone and the constructors taken and changes
/// nothing.
pub fn run(m: &mut Module) -> Stats {
    let mut stats = Stats::default();
    if m.stage != Stage::RefCounted {
        return stats;
    }
    let optional: Vec<_> = (m.functions.iter())
        .map(|(_, f)| optional_parts(m, f))
        .collect();
    let core = &m.core;
    let mut rewritten = Vec::new();
    for ((id, f), optional) in m.functions.iter_mut().zip(optional) {
        let Some(body) = f.body else { continue };
        if f.suspends {
            continue;
        }
        let unpacks = f.unpacks.len();
        let views = slots_of_views(f);
        let mut r = Reuse {
            core,
            f,
            views,
            stats: &mut stats,
        };
        let mut shapes = Shapes {
            optional,
            ..Shapes::default()
        };
        r.seq(body, &mut shapes);
        // Every rewrite takes a `drop` apart.
        if f.unpacks.len() > unpacks {
            rewritten.push(id);
        }
    }
    for id in rewritten {
        super::check_function(m, id);
    }
    stats
}

/// The constructor a value is known to be made by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Ctor(CtorRef),
    Tuple,
    Cons,
    Nil,
    /// Not made: a part of an optional value that is absent.
    Absent,
}

/// What is known about the variables at a point. Values do not change, so a fact stays true for
/// the rest of the sequence it is learnt in, and is taken back at its end.
#[derive(Default)]
struct Shapes {
    of: FxHashMap<VarId, Shape>,
    /// The facts in the order learnt, with what was known before.
    trail: Vec<(VarId, Option<Shape>)>,
    /// The list that a condition says is empty. A condition is defined once, so this needs no
    /// scope.
    empty_tests: FxHashMap<VarId, VarId>,
    /// The parts that a condition says are there ([`optional_parts`]).
    optional: FxHashMap<VarId, Vec<VarId>>,
}

impl Shapes {
    fn set(&mut self, v: VarId, shape: Shape) {
        if self.of.get(&v) != Some(&shape) {
            let before = self.of.insert(v, shape);
            self.trail.push((v, before));
        }
    }

    fn mark(&self) -> usize {
        self.trail.len()
    }

    fn undo(&mut self, mark: usize) {
        for (v, before) in self.trail.drain(mark..).rev() {
            match before {
                Some(shape) => self.of.insert(v, shape),
                None => self.of.remove(&v),
            };
        }
    }

    /// Learns from a `let`.
    fn learn(&mut self, dst: Option<VarId>, value: &Value) {
        match value {
            Value::Field { base, ctor, .. } => self.set(*base, Shape::Ctor(*ctor)),
            Value::TupleGet { base, .. } => self.set(*base, Shape::Tuple),
            Value::ListHead(v) | Value::ListTail(v) => self.set(*v, Shape::Cons),
            _ => {}
        }
        let Some(d) = dst else { return };
        match value {
            Value::Make { ctor, .. } => self.set(d, Shape::Ctor(*ctor)),
            Value::Tuple(_) => self.set(d, Shape::Tuple),
            Value::List { elems, .. } if !elems.is_empty() => self.set(d, Shape::Cons),
            Value::ListIsEmpty(v) => {
                self.empty_tests.insert(d, *v);
            }
            _ => {}
        }
    }

    /// The sequences inside a statement, each with what its start says about variables.
    fn arms(
        &self,
        core: &CoreModule,
        f: &Function,
        stmt: &Stmt,
    ) -> Vec<(SeqId, Vec<(VarId, Shape)>)> {
        match stmt {
            Stmt::If {
                cond: Operand::Var(c),
                then,
                else_,
                ..
            } if self.empty_tests.contains_key(c) => {
                let list = self.empty_tests[c];
                vec![
                    (*then, vec![(list, Shape::Nil)]),
                    (*else_, vec![(list, Shape::Cons)]),
                ]
            }
            Stmt::If {
                cond: Operand::Var(c),
                then,
                else_,
                ..
            } if self.optional.contains_key(c) => {
                let absent = self.optional[c].iter().map(|&v| (v, Shape::Absent));
                vec![(*then, vec![]), (*else_, absent.collect())]
            }
            Stmt::Switch {
                on: SwitchOn::Tag(v),
                cases,
                default,
                ..
            } => {
                let enum_id = match core.ty(f.vars[*v].ty) {
                    Type::Enum(id, _) => Some(*id),
                    _ => None,
                };
                cases
                    .iter()
                    .map(|c| {
                        let fact = match (c.keys.as_slice(), enum_id) {
                            (&[CaseKey::Variant(variant)], Some(enum_id)) => {
                                vec![(*v, Shape::Ctor(CtorRef { enum_id, variant }))]
                            }
                            _ => vec![],
                        };
                        (c.body, fact)
                    })
                    .chain(default.map(|d| (d, vec![])))
                    .collect()
            }
            _ => children(stmt).into_iter().map(|c| (c, vec![])).collect(),
        }
    }
}

/// The variable and slot that each view of a cell reads.
fn slots_of_views(f: &Function) -> FxHashMap<VarId, (VarId, usize)> {
    let mut out = FxHashMap::default();
    for (_, s) in f.stmts.iter() {
        let Stmt::Let {
            dst: Some(d),
            value,
            ..
        } = s
        else {
            continue;
        };
        let slot = match value {
            Value::Field { base, index, .. } | Value::TupleGet { base, index } => (*base, *index),
            Value::ListHead(v) => (*v, 0),
            Value::ListTail(v) => (*v, 1),
            _ => continue,
        };
        out.insert(*d, slot);
    }
    out
}

/// The representations of the slots of the cell of a value of `ty` made by `shape`: empty for a
/// value without a cell of its own (static data, the empty list), `None` for one the pass leaves
/// alone.
fn cell(core: &CoreModule, ty: TypeId, shape: Shape) -> Option<Vec<Repr>> {
    if shape == Shape::Absent {
        return Some(Vec::new());
    }
    if by_value(core, ty, &[], 0) {
        return None;
    }
    match (core.ty(ty), shape) {
        (Type::List(_), Shape::Nil) => Some(Vec::new()),
        (Type::List(elem), Shape::Cons) => Some(vec![repr_of(core, *elem), Repr::Ref]),
        (Type::Tuple(fields), Shape::Tuple) => {
            Some(fields.iter().map(|&t| repr_of(core, t)).collect())
        }
        (Type::Enum(id, args), Shape::Ctor(ctor)) if *id == ctor.enum_id && plain(core, *id) => {
            let variant = core.enums[*id].variants.get(ctor.variant)?;
            Some(
                variant
                    .tys
                    .iter()
                    .map(|&t| repr_of_subst(core, t, args))
                    .collect(),
            )
        }
        _ => None,
    }
}

/// Whether the values of the enum are ordinary cells: not errors, which are told apart at run
/// time, not host values, and not bare tags.
pub(super) fn plain(core: &CoreModule, id: EnumId) -> bool {
    let def = &core.enums[id];
    !def.error && !def.external && enum_repr(core, id) == Repr::Ref
}

/// Whether a backend may hold a value of `ty` by value: a record or tuple whose leaves are all
/// scalars. It answers yes when it cannot tell.
pub(super) fn by_value(core: &CoreModule, ty: TypeId, args: &[TypeId], depth: u32) -> bool {
    if depth > 16 {
        return true;
    }
    match core.ty(ty) {
        Type::Param(i) => match args.get(*i) {
            Some(&t) => by_value(core, t, &[], depth + 1),
            None => true,
        },
        Type::Tuple(fields) => fields.iter().all(|&t| by_value(core, t, args, depth + 1)),
        Type::Enum(id, own) if plain(core, *id) => {
            let def = &core.enums[*id];
            let [variant] = def.variants.as_slice() else {
                return false;
            };
            !def.is_mutable()
                && variant
                    .tys
                    .iter()
                    .all(|&t| by_value(core, t, own, depth + 1))
        }
        _ => repr_of(core, ty) != Repr::Ref,
    }
}

/// The number of slots of the cell that the statement makes, if a cell can be given to it. A list
/// of several elements takes the cell for its last one.
fn makes(core: &CoreModule, f: &Function, s: StmtId) -> Option<usize> {
    let Stmt::Let {
        dst: Some(d),
        value,
        on_defect: None,
        on_suspend: None,
        ..
    } = &f.stmts[s]
    else {
        return None;
    };
    let slots = match value {
        Value::Make { ctor, args } if plain(core, ctor.enum_id) => args.len(),
        Value::Tuple(elems) => elems.len(),
        Value::List { elems, .. } if !elems.is_empty() => 2,
        _ => return None,
    };
    (slots > 0 && !f.reuse.contains_key(&s) && !by_value(core, f.vars[*d].ty, &[], 0))
        .then_some(slots)
}

/// How many statements one search for a constructor reads before it gives up, so that the pass
/// stays linear in a function of thousands of statements.
const MAX_SEARCH: u32 = 2000;

/// Whether some path from statement `from` of the sequence reaches a constructor that `wanted`
/// accepts, not counting the body of a loop and what is past [`MAX_SEARCH`].
fn reaches(f: &Function, id: SeqId, from: usize, wanted: &dyn Fn(StmtId) -> bool) -> bool {
    fn search(
        f: &Function,
        stmts: &[StmtId],
        wanted: &dyn Fn(StmtId) -> bool,
        left: &mut u32,
    ) -> bool {
        stmts.iter().any(|&s| {
            if *left == 0 {
                return false;
            }
            *left -= 1;
            wanted(s)
                || match &f.stmts[s] {
                    stmt @ (Stmt::If { .. } | Stmt::Switch { .. } | Stmt::Block { .. }) => {
                        children(stmt)
                            .iter()
                            .any(|&c| search(f, &f.seqs[c].stmts, wanted, left))
                    }
                    _ => false,
                }
        })
    }
    search(
        f,
        &f.seqs[id].stmts[from..],
        wanted,
        &mut MAX_SEARCH.clone(),
    )
}

/// The parameters whose cell a constructor of the same type could take over if the function owned
/// them, for borrow inference: borrowing such a parameter would keep the cell in use.
pub(crate) fn reusable_params(core: &CoreModule, f: &Function) -> FxHashSet<VarId> {
    let mut out = FxHashSet::default();
    if let Some(body) = f.body
        && !f.suspends
        && f.params.iter().any(|&p| f.vars[p].repr == Repr::Ref)
    {
        find_reusable(core, f, body, &mut Shapes::default(), &mut out);
    }
    out
}

fn find_reusable(
    core: &CoreModule,
    f: &Function,
    id: SeqId,
    shapes: &mut Shapes,
    out: &mut FxHashSet<VarId>,
) {
    // Checks the parameters learnt since `mark`, from statement `from` of the sequence.
    let check = |shapes: &Shapes, mark: usize, from: usize, out: &mut FxHashSet<VarId>| {
        for &(p, _) in &shapes.trail[mark..] {
            if out.contains(&p) || !f.params.contains(&p) {
                continue;
            }
            let Some(slots) = cell(core, f.vars[p].ty, shapes.of[&p]) else {
                continue;
            };
            let same_type = |s: StmtId| {
                makes(core, f, s) == Some(slots.len())
                    && f.stmts[s]
                        .dst()
                        .is_some_and(|d| same_head(core, f.vars[d].ty, f.vars[p].ty))
            };
            if !slots.is_empty() && reaches(f, id, from, &same_type) {
                out.insert(p);
            }
        }
    };
    // The caller learnt at most one fact about a parameter for this sequence, the last one.
    check(shapes, shapes.mark().saturating_sub(1), 0, out);
    let start = shapes.mark();
    for (i, &s) in f.seqs[id].stmts.iter().enumerate() {
        let stmt = &f.stmts[s];
        if let Stmt::Let { dst, value, .. } = stmt {
            let mark = shapes.mark();
            shapes.learn(*dst, value);
            check(shapes, mark, i + 1, out);
        }
        for (c, facts) in shapes.arms(core, f, stmt) {
            let mark = shapes.mark();
            for (v, shape) in facts {
                shapes.set(v, shape);
            }
            find_reusable(core, f, c, shapes, out);
            shapes.undo(mark);
        }
    }
    shapes.undo(start);
}

/// Whether two types have the same outermost constructor.
fn same_head(core: &CoreModule, a: TypeId, b: TypeId) -> bool {
    match (core.ty(a), core.ty(b)) {
        (Type::Enum(x, _), Type::Enum(y, _)) => x == y,
        (Type::List(_), Type::List(_)) | (Type::Tuple(_), Type::Tuple(_)) => true,
        _ => false,
    }
}

struct Reuse<'a> {
    core: &'a CoreModule,
    f: &'a mut Function,
    views: FxHashMap<VarId, (VarId, usize)>,
    stats: &'a mut Stats,
}

impl Reuse<'_> {
    fn seq(&mut self, id: SeqId, shapes: &mut Shapes) {
        let start = shapes.mark();
        let mut i = 0;
        while let Some(&s) = self.f.seqs[id].stmts.get(i) {
            match self.f.stmts[s].clone() {
                Stmt::Drop(v) => {
                    if let Some(&shape) = shapes.of.get(&v)
                        && !self.f.unpacks.contains_key(&s)
                        && let Some(slots) = cell(self.core, self.f.vars[v].ty, shape)
                    {
                        i = self.release(id, i, s, v, &slots);
                    }
                }
                stmt => {
                    if let Stmt::Let { dst, value, .. } = &stmt {
                        shapes.learn(*dst, value);
                    }
                    for (c, facts) in shapes.arms(self.core, self.f, &stmt) {
                        let mark = shapes.mark();
                        for (v, shape) in facts {
                            shapes.set(v, shape);
                        }
                        self.seq(c, shapes);
                        shapes.undo(mark);
                    }
                }
            }
            i += 1;
        }
        shapes.undo(start);
    }

    /// Rewrites `drop v`, statement `i` of the sequence, for a value whose cell has `slots`.
    /// Returns the new position of the `drop`.
    fn release(&mut self, id: SeqId, i: usize, s: StmtId, v: VarId, slots: &[Repr]) -> usize {
        if slots.is_empty() {
            self.f.drop_kinds.insert(s, DropKind::Static);
            return i;
        }
        // The `dup`s right before the `drop` whose views read a slot of the cell.
        let mut moved: Vec<(usize, VarId)> = Vec::new();
        let mut gone: Vec<StmtId> = Vec::new();
        let mut first = i;
        while let Some(&d) = first
            .checked_sub(1)
            .and_then(|p| self.f.seqs[id].stmts.get(p))
            && let Stmt::Dup(x) = self.f.stmts[d]
        {
            first -= 1;
            if let Some(&(base, slot)) = self.views.get(&x)
                && base == v
                && slots.get(slot) == Some(&Repr::Ref)
                && !moved.iter().any(|&(taken, _)| taken == slot)
            {
                moved.push((slot, x));
                gone.push(d);
            }
        }
        moved.sort_unstable_by_key(|&(slot, _)| slot);
        let rest: Vec<usize> = (0..slots.len())
            .filter(|k| slots[*k] == Repr::Ref && !moved.iter().any(|(slot, _)| slot == k))
            .collect();

        let core = self.core;
        let n = slots.len();
        let reused = reaches(self.f, id, i + 1, &|s| makes(core, self.f, s) == Some(n));
        if moved.is_empty() && !reused {
            if rest.is_empty() {
                self.f.drop_kinds.insert(s, DropKind::Block);
            }
            return i;
        }

        self.f.seqs[id].stmts.retain(|d| !gone.contains(d));
        let at = i - gone.len();
        let cell = reused.then(|| {
            self.f.vars.alloc(VarData {
                hint: "cell".into(),
                repr: Repr::Ref,
                ty: self.f.vars[v].ty,
            })
        });
        self.stats.unpacked += u32::from(!moved.is_empty());
        self.f.drop_kinds.remove(&s);
        self.f.unpacks.insert(
            s,
            Unpack {
                slots: n,
                moved,
                rest,
                cell,
            },
        );
        if let Some(cell) = cell {
            self.place(id, at + 1, n, cell);
        }
        at
    }

    /// Gives the cell to a constructor on every path from statement `from` of the sequence that
    /// reaches one, and releases it on the others.
    fn place(&mut self, id: SeqId, from: usize, n: usize, cell: VarId) {
        let core = self.core;
        let stmts = self.f.seqs[id].stmts[from..].to_vec();
        for s in stmts {
            if makes(core, self.f, s) == Some(n) {
                self.f.reuse.insert(s, cell);
                self.stats.reuse += 1;
                return;
            }
            let stmt = self.f.stmts[s].clone();
            let arms = children(&stmt);
            match &stmt {
                Stmt::Let { .. } => {
                    for landing in arms {
                        self.release_at_start(landing, n, cell);
                    }
                }
                Stmt::If { .. } | Stmt::Switch { .. } | Stmt::Block { .. } => {
                    let takes: Vec<bool> = arms
                        .iter()
                        .map(|&arm| reaches(self.f, arm, 0, &|s| makes(core, self.f, s) == Some(n)))
                        .collect();
                    if takes.contains(&true) {
                        for (arm, takes) in arms.into_iter().zip(takes) {
                            if takes {
                                self.place(arm, 0, n, cell);
                            } else {
                                self.release_at_start(arm, n, cell);
                            }
                        }
                        return;
                    }
                    self.release_on_exits(&stmt, n, cell, &mut Vec::new(), false);
                }
                _ => self.release_on_exits(&stmt, n, cell, &mut Vec::new(), false),
            }
        }
        // Only when the search gave up early.
        if self.f.seqs[id].term != Term::Unreachable {
            let s = self.release_stmt(n, cell);
            self.f.seqs[id].stmts.push(s);
        }
    }

    fn release_stmt(&mut self, n: usize, cell: VarId) -> StmtId {
        let s = self.f.stmts.alloc(Stmt::Drop(cell));
        self.f.drop_kinds.insert(s, DropKind::Cell(n));
        s
    }

    fn release_at_start(&mut self, id: SeqId, n: usize, cell: VarId) {
        let s = self.release_stmt(n, cell);
        self.f.seqs[id].stmts.insert(0, s);
    }

    /// Releases the cell on every way out of the compound statement other than its end.
    fn release_on_exits(
        &mut self,
        stmt: &Stmt,
        n: usize,
        cell: VarId,
        labels: &mut Vec<LabelId>,
        in_loop: bool,
    ) {
        if let Stmt::Block { label, .. } = stmt {
            labels.push(*label);
        }
        let in_loop = in_loop || matches!(stmt, Stmt::Loop { .. });
        for c in children(stmt) {
            for s in self.f.seqs[c].stmts.clone() {
                let inner = self.f.stmts[s].clone();
                self.release_on_exits(&inner, n, cell, labels, in_loop);
            }
            let leaves = match &self.f.seqs[c].term {
                Term::Return(_) | Term::Fail(_) | Term::Unwind | Term::Defect(..) => true,
                Term::Break { label, .. } => !labels.contains(label),
                Term::Recur(_) => !in_loop,
                Term::Yield(_) | Term::Unreachable => false,
            };
            if leaves {
                let s = self.release_stmt(n, cell);
                self.f.seqs[c].stmts.push(s);
            }
        }
    }
}
