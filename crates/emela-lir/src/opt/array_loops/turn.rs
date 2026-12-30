//! One turn of a loop as [`array_loops`](super) reads it: the statements on the way to a region
//! that ends by starting the next turn, the region, and what each of their variables holds.

use emela_core::{Builtin, Type, TypeId};
use rustc_hash::{FxHashMap, FxHashSet};

use super::poly::{ArrayId, Atom, Cond, Poly};
use crate::heap::builtin_may_defect;
use crate::ir::{
    Callee, Const, Function, Module, OnFail, Operand, PrimOp, PrimTy, RuntimeOp, SeqId, Stmt,
    StmtId, SwitchOn, Term, Value, VarId,
};
use crate::repr::{Repr, repr_of};

/// The statement that defines each variable of the function.
pub(super) type Defs = FxHashMap<VarId, StmtId>;

pub(super) fn definitions(f: &Function) -> Defs {
    f.stmts
        .iter()
        .filter_map(|(id, s)| s.dst().map(|d| (d, id)))
        .collect()
}

/// A region of a loop's body, and the way to it from the start of the body.
///
/// The body of a loop made from a recursive function is a tree of `if`s in tail position. The way
/// is what a turn runs in the sequences above the region, and the side it takes of each `if` there.
#[derive(Clone, Debug)]
pub(super) struct Way {
    /// The statements of the sequences above the region, in order, without the `if`s in tail
    /// position.
    pub stmts: Vec<StmtId>,
    /// The condition of each of those `if`s, and the side taken.
    pub conds: Vec<(Operand, bool)>,
    pub region: SeqId,
}

/// What a variable of the loop does from one turn to the next, on every way out of the region that
/// starts the next turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    /// The next turn gets the same value.
    Same,
    /// It moves by `+step` each turn. The first such variable is the counter; the others differ
    /// from it by the same number in every turn.
    Steps,
    /// It moves by `-step` each turn (either paired with a positive counter as in `flip(lo+1,
    /// hi-1)`, or driven by a virtual 0-based trip counter as in `refill(r-1)`).
    Opposite,
    /// Anything else.
    Carried,
}

/// What a variable of the turn holds.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Sym {
    Int(Poly),
    Bool(Cond),
    Array(ArrayId),
    Other,
}

#[derive(Clone, Debug)]
pub(super) struct Info {
    pub sym: Sym,
    /// Whether the value is the same in every turn.
    pub steady: bool,
    /// Whether the value can be had before the first turn: it is defined outside of the turn, or
    /// it is a total function of values that can.
    pub ready: bool,
}

impl Info {
    fn unknown() -> Self {
        Info {
            sym: Sym::Other,
            steady: false,
            ready: false,
        }
    }

    fn ready(sym: Sym) -> Self {
        Info {
            sym,
            steady: true,
            ready: true,
        }
    }

    pub(super) fn int(&self) -> Option<&Poly> {
        match &self.sym {
            Sym::Int(p) => Some(p),
            _ => None,
        }
    }

    pub(super) fn cond(&self) -> Cond {
        match &self.sym {
            Sym::Bool(c) => c.clone(),
            _ => Cond::Other { fixed: self.steady },
        }
    }

    pub(super) fn array(&self) -> Option<ArrayId> {
        match self.sym {
            Sym::Array(a) => Some(a),
            _ => None,
        }
    }
}

/// Where the new loop starts, and with what.
#[derive(Clone, Debug)]
pub(super) struct Start {
    /// The variables of the loop.
    pub vars: Vec<VarId>,
    /// The value of each of them in the first turn of the new loop.
    pub values: Vec<Operand>,
    /// Whether the new loop stands in the region, where the statements of the way have run for its
    /// first turn and their variables are in scope. Otherwise it stands before the old loop.
    pub in_region: bool,
}

/// One turn, read.
#[derive(Clone, Debug)]
pub(super) struct Turn {
    pub way: Way,
    pub start: Start,
    pub roles: Vec<Role>,
    /// The slot of the positive-stepping counter in the loop's variables, or `None` when every
    /// stepping variable moves backwards and the new loop uses a virtual 0-based trip counter.
    pub counter: Option<usize>,
    pub step: i32,
    pub infos: FxHashMap<VarId, Info>,
    /// For variables computed as `Int.bit_and(x, mask)` (or `mask & x`) with a loop-invariant
    /// `mask`, records `mask` so `0 <= mask && mask < Array.size(a)` proves `0 <= v < Array.size(a)`.
    pub mask_bounds: FxHashMap<VarId, Poly>,
    /// For boolean conditions checking `v >= 0 && v < Array.size(a)` (or `v < Array.size(a)` when
    /// `v >= 0` was folded) on a masked variable `v`, maps the condition variable to `(a, v)`.
    pub masked_conds: FxHashMap<VarId, (ArrayId, VarId)>,
    /// The statements of the way that do the same in every turn, when they have run before the
    /// new loop starts ([`Start::in_region`]): the new loop does without them and uses their
    /// variables where they are.
    pub done: FxHashSet<StmtId>,
}

impl Turn {
    /// The initial value of the new loop's counter (`0` for a virtual trip counter).
    pub(super) fn counter_start(&self) -> Operand {
        match self.counter {
            Some(c) => self.start.values[c].clone(),
            None => Operand::Const(Const::Int(0)),
        }
    }

    /// The slots of the variables that the new loop carries as loop variables besides the counter
    /// (both `Carried` and `Opposite`, in slot order).
    pub(super) fn loop_vars(&self) -> impl Iterator<Item = usize> + '_ {
        self.roles
            .iter()
            .enumerate()
            .filter(|(_, r)| matches!(r, Role::Carried | Role::Opposite))
            .map(|(i, _)| i)
    }

    /// The slots of the variables that the new loop has besides the counter (excluding stepping
    /// and opposite-stepping counters).
    pub(super) fn carried(&self) -> impl Iterator<Item = usize> + '_ {
        self.roles
            .iter()
            .enumerate()
            .filter(|(_, r)| **r == Role::Carried)
            .map(|(i, _)| i)
    }
}

/// Reads what the variables of a turn hold.
pub(super) struct Reader<'a> {
    core: &'a emela_core::Module,
    f: &'a Function,
    defs: &'a Defs,
    /// The variables the turn's statements use. The size of an array that is not among them is not
    /// looked up: the array may be out of reach (not captured by the closure that holds the loop).
    used: FxHashSet<VarId>,
    infos: FxHashMap<VarId, Info>,
    mask_bounds: FxHashMap<VarId, Poly>,
    nonneg_masked: FxHashMap<VarId, VarId>,
    lt_size_masked: FxHashMap<VarId, (ArrayId, VarId)>,
    masked_conds: FxHashMap<VarId, (ArrayId, VarId)>,
    done: FxHashSet<StmtId>,
}

impl<'a> Reader<'a> {
    fn new(core: &'a emela_core::Module, f: &'a Function, defs: &'a Defs) -> Self {
        Reader {
            core,
            f,
            defs,
            used: FxHashSet::default(),
            infos: FxHashMap::default(),
            mask_bounds: FxHashMap::default(),
            nonneg_masked: FxHashMap::default(),
            lt_size_masked: FxHashMap::default(),
            masked_conds: FxHashMap::default(),
            done: FxHashSet::default(),
        }
    }

    /// The value of a variable that is defined outside of the turn, or that can be had there.
    fn outside(&self, v: VarId) -> Sym {
        match self.core.ty(self.f.vars[v].ty) {
            Type::Int => Sym::Int(Poly::atom(self.size_of(v).unwrap_or(Atom::Var(v)))),
            Type::Bool => Sym::Bool(Cond::Other { fixed: true }),
            Type::Array(_) => Sym::Array(ArrayId::Fixed(v)),
            Type::Bytes => Sym::Array(ArrayId::Bytes(v)),
            _ => Sym::Other,
        }
    }

    /// The array whose size a variable from outside of the turn is.
    fn size_of(&self, v: VarId) -> Option<Atom> {
        if self.infos.contains_key(&v) {
            return None;
        }
        match &self.f.stmts[*self.defs.get(&v)?] {
            Stmt::Let {
                value:
                    Value::Builtin {
                        op: Builtin::ArraySize,
                        args,
                    },
                ..
            } => match args.as_slice() {
                [Operand::Var(a)] if self.used.contains(a) => Some(Atom::Size(ArrayId::Fixed(*a))),
                _ => None,
            },
            Stmt::Let {
                value:
                    Value::Builtin {
                        op: Builtin::BytesSize,
                        args,
                    },
                ..
            } => match args.as_slice() {
                [Operand::Var(b)] if self.used.contains(b) => Some(Atom::Size(ArrayId::Bytes(*b))),
                _ => None,
            },
            _ => None,
        }
    }

    fn info(&self, o: &Operand) -> Info {
        match o {
            Operand::Const(Const::Int(n)) => Info::ready(Sym::Int(Poly::constant(*n))),
            Operand::Const(Const::Bool(b)) => Info::ready(Sym::Bool(Cond::Known(*b))),
            Operand::Const(_) => Info::ready(Sym::Other),
            Operand::Var(v) => match self.infos.get(v) {
                Some(i) => i.clone(),
                None => Info::ready(self.outside(*v)),
            },
        }
    }

    /// Reads a statement and says whether it does the same in every turn. `on_way` for a statement
    /// of the way (not one nested in it) that has run where the new loop starts.
    fn stmt(&mut self, id: StmtId, on_way: bool) -> bool {
        let f = self.f;
        let (dst, info, repeats) = match &f.stmts[id] {
            Stmt::Let { dst, value, .. } => {
                let info = self.value(value);
                if let Some(d) = *dst {
                    self.record_masked(d, value);
                }
                let repeats = info.steady;
                (*dst, info, repeats)
            }
            Stmt::If {
                dst,
                cond,
                then,
                else_,
            } => {
                let cond_info = self.info(cond);
                let (a, same_a) = self.seq(*then);
                let (b, same_b) = self.seq(*else_);
                if let Some(d) = *dst
                    && let Operand::Var(cv) = cond
                    && let Some(&idx_var) = self.nonneg_masked.get(cv)
                    && matches!(b, Some(Some(Operand::Const(Const::Bool(false)))))
                    && let Some(Some(Operand::Var(tv))) = a
                    && let Some(&(arr, idx2)) = self.lt_size_masked.get(&tv)
                    && idx_var == idx2
                {
                    self.masked_conds.insert(d, (arr, idx_var));
                }
                let info = self.joined(&cond_info, a, b);
                (*dst, info, cond_info.steady && same_a && same_b)
            }
            _ => unreachable!("`copies` leaves only `let` and `if`"),
        };
        let done = on_way && repeats;
        if done {
            self.done.insert(id);
        }
        if let Some(d) = dst {
            let info = match info.sym {
                // Known by nothing but its name, which stands for it from here on.
                Sym::Other if done || info.ready => Info::ready(self.outside(d)),
                sym if done => Info::ready(sym),
                sym => Info { sym, ..info },
            };
            self.infos.insert(d, info);
        }
        repeats
    }

    /// Reads a sequence: the value it comes back with, if it does (`Some(None)` for no value), and
    /// whether it does the same in every turn.
    fn seq(&mut self, id: SeqId) -> (Option<Option<Operand>>, bool) {
        let f = self.f;
        let mut same = true;
        for &s in &f.seqs[id].stmts {
            same &= self.stmt(s, false);
        }
        match &f.seqs[id].term {
            Term::Yield(v) => {
                same &= v.as_ref().is_none_or(|v| self.info(v).steady);
                (Some(v.clone()), same)
            }
            t => {
                let mut steady = true;
                each_operand(t, |o| steady &= self.info(o).steady);
                (None, same && steady)
            }
        }
    }

    /// The value of an `if` whose sides come back with these values.
    fn joined(&self, cond: &Info, a: Option<Option<Operand>>, b: Option<Option<Operand>>) -> Info {
        match (a.flatten(), b.flatten()) {
            (None, None) => Info::unknown(),
            (Some(x), None) | (None, Some(x)) => self.info(&x),
            (Some(x), Some(y)) => {
                let (x, y) = (self.info(&x), self.info(&y));
                let steady = cond.steady && x.steady && y.steady;
                let sym = match (&x.sym, &y.sym) {
                    (Sym::Bool(x), Sym::Bool(y)) => {
                        Sym::Bool(chosen(cond.cond(), x.clone(), y.clone(), steady))
                    }
                    (a, b) if a == b => a.clone(),
                    _ => Sym::Other,
                };
                Info {
                    // The number or the array is known, whichever side is taken.
                    ready: x.ready && y.ready && matches!(sym, Sym::Int(_) | Sym::Array(_)),
                    steady,
                    sym,
                }
            }
        }
    }

    fn record_masked(&mut self, d: VarId, value: &Value) {
        match value {
            Value::Builtin {
                op: Builtin::IntBitAnd,
                args,
            } => {
                if let [a, b] = args.as_slice() {
                    if let Some(m) = self.info(b).int().filter(|p| !p.has_counter()) {
                        self.mask_bounds.insert(d, m.clone());
                    } else if let Some(m) = self.info(a).int().filter(|p| !p.has_counter()) {
                        self.mask_bounds.insert(d, m.clone());
                    }
                }
            }
            Value::Prim {
                op,
                ty: PrimTy::I32,
                args,
            } => match (op, args.as_slice()) {
                (PrimOp::Ge, [Operand::Var(idx), Operand::Const(Const::Int(0))])
                | (PrimOp::Le, [Operand::Const(Const::Int(0)), Operand::Var(idx)])
                    if self.mask_bounds.contains_key(idx) =>
                {
                    self.nonneg_masked.insert(d, *idx);
                }
                (PrimOp::Lt, [Operand::Var(idx), hi]) if self.mask_bounds.contains_key(idx) => {
                    if let Some(arr) = self.info(hi).int().and_then(Poly::as_size) {
                        self.lt_size_masked.insert(d, (arr, *idx));
                        self.masked_conds.insert(d, (arr, *idx));
                    }
                }
                (PrimOp::Gt, [hi, Operand::Var(idx)]) if self.mask_bounds.contains_key(idx) => {
                    if let Some(arr) = self.info(hi).int().and_then(Poly::as_size) {
                        self.lt_size_masked.insert(d, (arr, *idx));
                        self.masked_conds.insert(d, (arr, *idx));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// The value of a `let`.
    fn value(&self, value: &Value) -> Info {
        let mut operands = Vec::new();
        value.for_each_var(|v| operands.push(self.info(&Operand::Var(v))));
        let steady = operands.iter().all(|i| i.steady);
        let ready = operands.iter().all(|i| i.ready) && is_total(self.core, value);
        let other = Info {
            sym: Sym::Other,
            steady,
            ready,
        };
        match value {
            Value::Const(c) => self.info(&Operand::Const(c.clone())),
            Value::Prim { op, ty, args } => {
                let args: Vec<Info> = args.iter().map(|a| self.info(a)).collect();
                let sym = match ty {
                    PrimTy::I32 | PrimTy::Pos => int_prim(*op, &args),
                    _ => None,
                };
                let sym = sym.unwrap_or(if op.is_comparison() || *op == PrimOp::Not {
                    Sym::Bool(Cond::Other { fixed: steady })
                } else {
                    Sym::Other
                });
                Info { sym, ..other }
            }
            Value::Builtin { op, args } => match (op, args.as_slice()) {
                (Builtin::ArraySize | Builtin::BytesSize, [a]) => match self.info(a).array() {
                    // Also of the array that the loop hands on, whose contents change.
                    Some(a) => Info::ready(Sym::Int(Poly::atom(Atom::Size(a)))),
                    None => other,
                },
                (Builtin::ArraySet | Builtin::ArrayStoreUnchecked, [a, ..]) => {
                    match self.info(a).array() {
                        Some(a @ ArrayId::Carried(_)) => Info {
                            sym: Sym::Array(a),
                            steady: false,
                            ready: false,
                        },
                        _ => Info {
                            sym: Sym::Other,
                            ..other
                        },
                    }
                }
                _ => other,
            },
            _ => other,
        }
    }
}

/// `op` on `Int`s (or on a `Bool`), if the pass follows it.
fn int_prim(op: PrimOp, args: &[Info]) -> Option<Sym> {
    if let (PrimOp::Not, [a]) = (op, args) {
        return Some(Sym::Bool(a.cond().not()));
    }
    let numbers: Option<Vec<&Poly>> = args.iter().map(Info::int).collect();
    Some(match (op, numbers?.as_slice()) {
        (PrimOp::Neg, [a]) => Sym::Int(Poly::default().plus(a, -1)),
        (PrimOp::Add, [a, b]) => Sym::Int(Some(a.plus(b, 1)).filter(Poly::fits)?),
        (PrimOp::Sub, [a, b]) => Sym::Int(Some(a.plus(b, -1)).filter(Poly::fits)?),
        (PrimOp::Mul, [a, b]) => Sym::Int(a.times(b)?),
        (PrimOp::Lt, [a, b]) => Sym::Bool(Cond::lt((*a).clone(), (*b).clone())),
        (PrimOp::Gt, [a, b]) => Sym::Bool(Cond::lt((*b).clone(), (*a).clone())),
        (PrimOp::Le, [a, b]) => Sym::Bool(Cond::le((*a).clone(), (*b).clone())),
        (PrimOp::Ge, [a, b]) => Sym::Bool(Cond::le((*b).clone(), (*a).clone())),
        (PrimOp::Eq, [a, b]) => Sym::Bool(Cond::eq((*a).clone(), (*b).clone())),
        (PrimOp::Ne, [a, b]) => Sym::Bool(Cond::eq((*a).clone(), (*b).clone()).not()),
        _ => return None,
    })
}

/// `if c { a } else { b }`.
fn chosen(c: Cond, a: Cond, b: Cond, fixed: bool) -> Cond {
    match (a, b) {
        (a, Cond::Known(false)) => c.and(a),
        (Cond::Known(true), b) => c.or(b),
        (Cond::Known(false), b) => c.not().and(b),
        (a, Cond::Known(true)) => c.not().or(a),
        (a, b) if a == b && !matches!(a, Cond::Other { .. }) => a,
        _ => Cond::Other { fixed },
    }
}

/// Whether the value can be computed anywhere its operands are known, at the cost of a few
/// instructions: it raises no defect and allocates nothing.
pub(super) fn is_total(core: &emela_core::Module, value: &Value) -> bool {
    match value {
        Value::Const(_) | Value::TupleGet { .. } => true,
        Value::Prim { op, ty, .. } => match op {
            PrimOp::Div | PrimOp::Rem => *ty == PrimTy::F64 && *op == PrimOp::Div,
            _ => *ty != PrimTy::String,
        },
        // Reading a field needs the value to be one of the constructor.
        Value::Field { ctor, .. } => core.enums[ctor.enum_id].variants.len() == 1,
        Value::Builtin { op, .. } => matches!(
            op,
            Builtin::ArraySize
                | Builtin::BytesSize
                | Builtin::BytesGetOr
                | Builtin::BytesLoadUnchecked
                | Builtin::FloatFromInt
                | Builtin::Int64FromInt
                | Builtin::Int64ToInt
                | Builtin::IntBitAnd
                | Builtin::IntBitOr
                | Builtin::IntBitXor
                | Builtin::IntBitNot
        ),
        _ => false,
    }
}

/// Whether a value can be left out when nothing uses it.
pub(super) fn is_removable(value: &Value) -> bool {
    match value {
        Value::Prim { op, ty, .. } => match op {
            PrimOp::Div | PrimOp::Rem => *ty == PrimTy::F64,
            _ => true,
        },
        Value::Const(_)
        | Value::Make { .. }
        | Value::Field { .. }
        | Value::Tag(_)
        | Value::Tuple(_)
        | Value::TupleGet { .. }
        | Value::List { .. }
        | Value::ListIsEmpty(_)
        | Value::ListHead(_)
        | Value::ListTail(_)
        | Value::IsError { .. }
        | Value::AsError { .. }
        | Value::Coerce(_) => true,
        Value::Builtin { op, .. } => {
            op.info().pure && !builtin_may_defect(*op) && *op != Builtin::ArrayStoreUnchecked
        }
        Value::Runtime { op, .. } => {
            matches!(op, RuntimeOp::Concat | RuntimeOp::ShowString)
        }
        _ => false,
    }
}

/// Precomputes which functions in `m` are `pure fn` external functions (`[ext.decl]`) that are
/// non-failing, non-suspending, and have a pure scalar signature (`I32 | I64 | F64` params and
/// return), such as `sqrt(Float) -> Float`. Non-`pure` externals may observe or mutate host state
/// (counters, I/O) and must never be duplicated or reused across turns.
pub(super) fn pure_scalar_externals(m: &Module) -> Vec<bool> {
    let is_num = |r: Repr| matches!(r, Repr::I32 | Repr::I64 | Repr::F64);
    m.functions
        .iter()
        .map(|(_, f)| {
            f.external.as_ref().is_some_and(|e| e.pure)
                && !f.fails
                && !f.suspends
                && is_num(repr_of(&m.core, f.ret))
                && f.params.iter().all(|&p| is_num(f.vars[p].repr))
        })
        .collect()
}

/// Whether a value may be copied into the new loop. Ordinary calls are not: they cost more than
/// the tests the pass removes, and may do anything; pure scalar external calls (such as `sqrt`)
/// are allowed.
fn is_copied(value: &Value, pure_externals: &[bool]) -> bool {
    match value {
        Value::Const(_)
        | Value::Prim { .. }
        | Value::Make { .. }
        | Value::Field { .. }
        | Value::Tag(_)
        | Value::Tuple(_)
        | Value::TupleGet { .. }
        | Value::List { .. }
        | Value::ListIsEmpty(_)
        | Value::ListHead(_)
        | Value::ListTail(_)
        | Value::IsError { .. }
        | Value::AsError { .. }
        | Value::Coerce(_) => true,
        Value::Call {
            callee: Callee::Direct(f),
            on_fail: None,
            suspends: false,
            ..
        } => pure_externals
            .get(f.into_raw().into_u32() as usize)
            .copied()
            .unwrap_or(false),
        Value::Builtin { op, .. } => {
            op.info().pure
                && !matches!(
                    op,
                    Builtin::ArrayMapRange
                        | Builtin::Dbg
                        | Builtin::Inspect
                        | Builtin::ShowNested
                        | Builtin::Todo
                )
        }
        Value::Runtime { op, .. } => {
            matches!(op, RuntimeOp::Concat | RuntimeOp::ShowString)
        }
        _ => false,
    }
}

/// Whether the statement may be copied into the new loop; subtracts its size from `budget`.
pub(super) fn copies(
    f: &Function,
    id: StmtId,
    pure_externals: &[bool],
    budget: &mut usize,
) -> bool {
    let Some(left) = budget.checked_sub(1) else {
        return false;
    };
    *budget = left;
    match &f.stmts[id] {
        Stmt::Let {
            value,
            on_defect: None,
            on_suspend: None,
            ..
        } => is_copied(value, pure_externals),
        Stmt::If { then, else_, .. } => {
            copies_seq(f, *then, pure_externals, budget)
                && copies_seq(f, *else_, pure_externals, budget)
        }
        _ => false,
    }
}

pub(super) fn copies_seq(
    f: &Function,
    id: SeqId,
    pure_externals: &[bool],
    budget: &mut usize,
) -> bool {
    f.seqs[id]
        .stmts
        .iter()
        .all(|&s| copies(f, s, pure_externals, budget))
}

pub(super) fn each_operand(t: &Term, mut f: impl FnMut(&Operand)) {
    match t {
        Term::Yield(v) | Term::Return(v) | Term::Break { value: v, .. } => v.iter().for_each(f),
        Term::Fail(v) | Term::Defect(v, _) => f(v),
        Term::Recur(args) => args.iter().for_each(f),
        Term::Unwind | Term::Unreachable => {}
    }
}

/// The condition and the sides of the `if` that the sequence ends with, if the way through the
/// sequence always ends there.
pub(super) fn tail_if(f: &Function, id: SeqId) -> Option<(Operand, SeqId, SeqId)> {
    let seq = &f.seqs[id];
    let Stmt::If {
        dst,
        cond,
        then,
        else_,
    } = &f.stmts[*seq.stmts.last()?]
    else {
        return None;
    };
    let ends = match (&seq.term, dst) {
        (Term::Unreachable, None) => true,
        (Term::Yield(Some(Operand::Var(v))), Some(d)) => v == d,
        (Term::Yield(None), None) => true,
        _ => false,
    };
    ends.then(|| (cond.clone(), *then, *else_))
}

/// The arguments of each `recur` of the loop whose body holds the sequence.
pub(super) fn recurs(f: &Function, id: SeqId, out: &mut Vec<Vec<Operand>>) {
    for &s in &f.seqs[id].stmts {
        recurs_of(f, s, out);
    }
    if let Term::Recur(args) = &f.seqs[id].term {
        out.push(args.clone());
    }
}

fn recurs_of(f: &Function, id: StmtId, out: &mut Vec<Vec<Operand>>) {
    match &f.stmts[id] {
        // A `recur` in a loop is that loop's; one in a closure or a `protect` cannot be ours.
        Stmt::Let { .. } | Stmt::Loop { .. } | Stmt::Protect { .. } => {}
        s => nested(s).into_iter().for_each(|q| recurs(f, q, out)),
    }
}

/// The largest step of a counter: a loop that takes several elements in a turn.
const MAX_STEP: i32 = 1 << 12;

/// By how much every `recur` moves the variable `v`, in this slot of its arguments (positive or
/// negative, within `1..=MAX_STEP` in magnitude).
fn step(f: &Function, defs: &Defs, v: VarId, slot: usize, recurs: &[Vec<Operand>]) -> Option<i32> {
    let one = |args: &Vec<Operand>| {
        let Some(Operand::Var(next)) = args.get(slot) else {
            return None;
        };
        let Stmt::Let {
            value:
                Value::Prim {
                    op,
                    ty: PrimTy::I32 | PrimTy::Pos,
                    args,
                },
            ..
        } = &f.stmts[*defs.get(next)?]
        else {
            return None;
        };
        match (op, args.as_slice()) {
            (
                PrimOp::Add,
                [Operand::Var(a), Operand::Const(Const::Int(n))]
                | [Operand::Const(Const::Int(n)), Operand::Var(a)],
            ) if *a == v && (1..=MAX_STEP.unsigned_abs()).contains(&n.unsigned_abs()) => Some(*n),
            (PrimOp::Sub, [Operand::Var(a), Operand::Const(Const::Int(n))])
                if *a == v && (1..=MAX_STEP).contains(n) =>
            {
                Some(-*n)
            }
            _ => None,
        }
    };
    let first = one(recurs.first()?)?;
    recurs[1..]
        .iter()
        .all(|r| one(r) == Some(first))
        .then_some(first)
}

/// Reads the turn that goes this way. `None` if no variable counts the turns.
pub(super) fn read(
    core: &emela_core::Module,
    f: &Function,
    defs: &Defs,
    way: &Way,
    start: &Start,
) -> Option<Turn> {
    let mut args = Vec::new();
    for &s in &way.stmts {
        recurs_of(f, s, &mut args);
    }
    if !args.is_empty() {
        // The new loop copies the way, and these would start a turn of it.
        return None;
    }
    recurs(f, way.region, &mut args);
    let steps: Vec<Option<i32>> = start
        .vars
        .iter()
        .enumerate()
        .map(|(slot, &v)| step(f, defs, v, slot, &args))
        .collect();
    let (counter, step) = if let Some(c) = steps.iter().position(|s| s.is_some_and(|n| n > 0)) {
        (Some(c), steps[c]?)
    } else {
        let neg = steps.iter().flatten().find(|&&n| n < 0).copied()?;
        (None, -neg)
    };
    let roles: Vec<Role> = start
        .vars
        .iter()
        .enumerate()
        .map(|(slot, &v)| {
            if args.iter().all(|a| a.get(slot) == Some(&Operand::Var(v))) {
                Role::Same
            } else if steps[slot] == Some(step) {
                Role::Steps
            } else if steps[slot] == Some(-step) {
                Role::Opposite
            } else {
                Role::Carried
            }
        })
        .collect();
    // An array that the loop hands on: assumed, and then checked at each `recur`.
    let mut handed: Vec<bool> = start
        .vars
        .iter()
        .zip(&roles)
        .map(|(&v, r)| *r == Role::Carried && matches!(core.ty(f.vars[v].ty), Type::Array(_)))
        .collect();
    loop {
        let reader = read_with(core, f, defs, way, start, &roles, counter, &handed);
        let mut stable = true;
        for (slot, handed) in handed.iter_mut().enumerate() {
            let kept = args
                .iter()
                .all(|a| reader.info(&a[slot]).array() == Some(ArrayId::Carried(slot)));
            if *handed && !kept {
                *handed = false;
                stable = false;
            }
        }
        if stable {
            return Some(Turn {
                way: way.clone(),
                start: start.clone(),
                roles,
                counter,
                step,
                infos: reader.infos,
                mask_bounds: reader.mask_bounds,
                masked_conds: reader.masked_conds,
                done: reader.done,
            });
        }
    }
}

/// Reads the body of the function that `Array.map_range` calls with each number from `lo` on as one
/// turn of a loop that counts them. With it the end of the range, as the turn knows it.
pub(super) fn read_call(
    core: &emela_core::Module,
    f: &Function,
    defs: &Defs,
    param: VarId,
    body: SeqId,
    (lo, hi): (&Operand, &Operand),
) -> (Turn, Option<Poly>) {
    let way = Way {
        stmts: Vec::new(),
        conds: Vec::new(),
        region: body,
    };
    let start = Start {
        vars: vec![param],
        values: vec![lo.clone()],
        in_region: false,
    };
    let roles = vec![Role::Steps];
    let reader = read_with(core, f, defs, &way, &start, &roles, Some(0), &[false]);
    let hi = reader.info(hi).int().cloned();
    let turn = Turn {
        way,
        start,
        roles,
        counter: Some(0),
        step: 1,
        infos: reader.infos,
        mask_bounds: reader.mask_bounds,
        masked_conds: reader.masked_conds,
        done: reader.done,
    };
    (turn, hi)
}

#[allow(clippy::too_many_arguments)]
fn read_with<'a>(
    core: &'a emela_core::Module,
    f: &'a Function,
    defs: &'a Defs,
    way: &Way,
    start: &Start,
    roles: &[Role],
    counter: Option<usize>,
    handed: &[bool],
) -> Reader<'a> {
    let mut r = Reader::new(core, f, defs);
    for &s in way.stmts.iter().chain(&f.seqs[way.region].stmts) {
        used_vars(f, s, &mut r.used);
    }
    let first = r.infos_of_start(start, roles, counter, handed);
    r.infos.extend(first);
    for &s in &way.stmts {
        r.stmt(s, start.in_region);
    }
    r.seq(way.region);
    r
}

impl Reader<'_> {
    /// What the variables of the loop hold in a turn.
    fn infos_of_start(
        &self,
        start: &Start,
        roles: &[Role],
        counter: Option<usize>,
        handed: &[bool],
    ) -> Vec<(VarId, Info)> {
        let first = |slot: usize| match self.info(&start.values[slot]).sym {
            // In the region the values are the old loop's variables. A turn of the new loop holds
            // something else in them, so their names cannot stand for what they started with.
            Sym::Int(p) if !start.in_region => p,
            _ => Poly::atom(Atom::Start(slot)),
        };
        let count = |slot: usize| {
            let mut p = Poly::atom(Atom::Counter);
            if let Some(c) = counter
                && slot != c
            {
                p = p.plus(&first(slot), 1).plus(&first(c), -1);
            }
            Info {
                sym: Sym::Int(p),
                steady: false,
                ready: false,
            }
        };
        let opposite = |slot: usize| {
            let mut p = first(slot).plus(&Poly::atom(Atom::Counter), -1);
            if let Some(c) = counter {
                p = p.plus(&first(c), 1);
            }
            Info {
                sym: Sym::Int(p),
                steady: false,
                ready: false,
            }
        };
        let mut out = Vec::new();
        for (slot, &v) in start.vars.iter().enumerate() {
            let info = match roles[slot] {
                // In the region the variable itself is there to use, like one from outside.
                Role::Same if start.in_region => continue,
                Role::Same => self.info(&start.values[slot]),
                Role::Steps => count(slot),
                Role::Opposite => opposite(slot),
                Role::Carried if handed[slot] => Info {
                    sym: Sym::Array(ArrayId::Carried(slot)),
                    steady: false,
                    ready: false,
                },
                Role::Carried => Info::unknown(),
            };
            out.push((v, info));
        }
        out
    }
}

/// The sequences directly in the statement.
pub(super) fn nested(s: &Stmt) -> Vec<SeqId> {
    match s {
        Stmt::Let {
            value, on_defect, ..
        } => {
            let mut out: Vec<SeqId> = on_defect.iter().copied().collect();
            match value {
                Value::Closure(c) => out.push(c.body),
                Value::Call {
                    on_fail: Some(OnFail::Handle { body, .. }),
                    ..
                }
                | Value::Fiber {
                    on_fail: Some(OnFail::Handle { body, .. }),
                    ..
                } => out.push(*body),
                _ => {}
            }
            out
        }
        Stmt::If { then, else_, .. } => vec![*then, *else_],
        Stmt::Switch { cases, default, .. } => {
            cases.iter().map(|c| c.body).chain(*default).collect()
        }
        Stmt::Loop { body, .. } | Stmt::Block { body, .. } => vec![*body],
        Stmt::Protect { body, cleanup, .. } => vec![*body, *cleanup],
        Stmt::Dup(_) | Stmt::Drop(_) => Vec::new(),
    }
}

/// The variables that the statement uses, without those that only its nested sequences use.
pub(super) fn each_use(s: &Stmt, mut f: impl FnMut(VarId)) {
    let mut operand = |o: &Operand| {
        if let Operand::Var(v) = o {
            f(*v);
        }
    };
    match s {
        Stmt::Let {
            value, on_suspend, ..
        } => {
            value.for_each_var(|v| operand(&Operand::Var(v)));
            let saved = on_suspend.iter().flat_map(|s| &s.saved);
            saved.for_each(|v| operand(&Operand::Var(*v)));
        }
        Stmt::If { cond, .. } => operand(cond),
        Stmt::Switch { on, .. } => {
            let (SwitchOn::Tag(v) | SwitchOn::Lit(v)) = on;
            operand(&Operand::Var(*v));
        }
        Stmt::Loop { inits, .. } => inits.iter().for_each(operand),
        Stmt::Block { .. } | Stmt::Protect { .. } => {}
        Stmt::Dup(v) | Stmt::Drop(v) => operand(&Operand::Var(*v)),
    }
}

/// Every variable that the statement uses, in nested sequences too.
fn used_vars(f: &Function, id: StmtId, out: &mut FxHashSet<VarId>) {
    each_use(&f.stmts[id], |v| {
        out.insert(v);
    });
    for q in nested(&f.stmts[id]) {
        for &s in &f.seqs[q].stmts {
            used_vars(f, s, out);
        }
        each_operand(&f.seqs[q].term, |o| {
            if let Operand::Var(v) = o {
                out.insert(*v);
            }
        });
    }
}

/// Whether the elements of the array are numbers held in one word (for `ArrayMapRange` fills).
pub(super) fn holds_numbers(core: &emela_core::Module, ty: TypeId) -> bool {
    match core.ty(ty) {
        Type::Array(t) => matches!(repr_of(core, *t), Repr::I32 | Repr::I64 | Repr::F64),
        _ => false,
    }
}

/// Whether the elements of the array are either 1-word numbers or reference-free value aggregates
/// (records / tuples whose fields recursively hold only numbers/Bools, such as `Body` in `n-body`),
/// which `ArrayStoreUnchecked` can overwrite in place without leaking or touching reference counts.
pub(super) fn holds_inline_values(core: &emela_core::Module, ty: TypeId) -> bool {
    match core.ty(ty) {
        Type::Array(t) => is_ref_free_value(core, *t, 0),
        _ => false,
    }
}

fn is_ref_free_value(core: &emela_core::Module, ty: TypeId, depth: usize) -> bool {
    if matches!(repr_of(core, ty), Repr::I32 | Repr::I64 | Repr::F64) {
        return true;
    }
    if depth >= 4 {
        return false;
    }
    match core.ty(ty) {
        Type::Tuple(tys) => {
            !tys.is_empty()
                && tys.len() <= 16
                && tys.iter().all(|&t| is_ref_free_value(core, t, depth + 1))
        }
        Type::Enum(id, _) => {
            let def = &core.enums[*id];
            !def.external
                && !def.error
                && def.variants.len() == 1
                && !def.variants[0].tys.is_empty()
                && def.variants[0].tys.len() <= 16
                && def.variants[0]
                    .tys
                    .iter()
                    .all(|&t| is_ref_free_value(core, t, depth + 1))
        }
        _ => false,
    }
}
