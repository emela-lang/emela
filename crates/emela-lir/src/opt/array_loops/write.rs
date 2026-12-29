//! Writing the loop that [`array_loops`](super) puts beside the old one.
//!
//! The new loop is made from the statements of one turn ([`Turn`]), each copied once. What becomes
//! of a statement depends on what is known about it ([`Plan`]):
//!
//! - a condition that the plan decides is gone, and only the side that runs is copied;
//! - a position that the plan covers is counted along with the loop, in arithmetic that the plan
//!   has proved exact ([`PrimTy::Pos`]);
//! - a value that is the same in every turn and cannot raise a defect is computed once, in front
//!   of the loop, and so is an element at a covered position that never moves;
//! - an `Array.set` at a covered position of an array that the loop holds alone writes in place.
//!
//! What then has no use is left to `Sweep` in the parent module.

use emela_core::{Builtin, TypeId};
use rustc_hash::FxHashMap;

use super::plan::{Limit, Places, Plan, array_of, bytes_of, cond_of, poly_of};
use super::poly::{ArrayId, Atom, Cond, Poly};
use super::turn::{Defs, Info, Role, Sym, Turn, is_total};
use crate::ir::{
    Callee, Const, Function, Operand, PrimOp, PrimTy, Seq, SeqId, Stmt, StmtId, Term, Value,
    VarData, VarId,
};
use crate::repr::Repr;

pub(super) type Stmts = Vec<StmtId>;

/// The Core type of a variable and how it is held.
#[derive(Clone, Copy)]
pub(super) struct Held {
    pub ty: TypeId,
    pub repr: Repr,
}

pub(super) const INT: Held = Held {
    ty: TypeId::INT,
    repr: Repr::I32,
};
const INT64: Held = Held {
    ty: TypeId::INT64,
    repr: Repr::I64,
};
const BOOL: Held = Held {
    ty: TypeId::BOOL,
    repr: Repr::I32,
};

pub(super) fn held(f: &Function, v: VarId) -> Held {
    Held {
        ty: f.vars[v].ty,
        repr: f.vars[v].repr,
    }
}

pub(super) fn var(f: &mut Function, hint: &str, held: Held) -> VarId {
    f.vars.alloc(VarData {
        hint: hint.to_string(),
        repr: held.repr,
        ty: held.ty,
    })
}

/// A new variable like `v`.
pub(super) fn like(f: &mut Function, v: VarId) -> VarId {
    let data = f.vars[v].clone();
    f.vars.alloc(data)
}

pub(super) fn seq(f: &mut Function, stmts: Stmts, term: Term) -> SeqId {
    f.seqs.alloc(Seq { stmts, term })
}

/// Adds `hint = value` to the statements.
pub(super) fn define(
    f: &mut Function,
    out: &mut Stmts,
    hint: &str,
    held: Held,
    value: Value,
) -> Operand {
    let dst = var(f, hint, held);
    out.push(f.stmts.alloc(Stmt::Let {
        dst: Some(dst),
        value,
        on_defect: None,
        on_suspend: None,
    }));
    Operand::Var(dst)
}

pub(super) fn int(n: i32) -> Operand {
    Operand::Const(Const::Int(n))
}

fn int64(n: i64) -> Operand {
    Operand::Const(Const::Int64(n))
}

fn bool(b: bool) -> Operand {
    Operand::Const(Const::Bool(b))
}

/// `a op b` on `Int`s, `Int64`s or positions, worked out here if it can be.
pub(super) fn prim(
    f: &mut Function,
    out: &mut Stmts,
    op: PrimOp,
    ty: PrimTy,
    a: Operand,
    b: Operand,
) -> Operand {
    let number = |o: &Operand| match o {
        Operand::Const(Const::Int(n)) => Some(i64::from(*n)),
        Operand::Const(Const::Int64(n)) => Some(*n),
        _ => None,
    };
    let wrapped = |n: i64| match ty {
        PrimTy::I64 => int64(n),
        // The low 32 bits, as `Int` arithmetic keeps them.
        _ => int(n as i32),
    };
    match (op, number(&a), number(&b)) {
        (PrimOp::Add, Some(0), _) | (PrimOp::Mul, Some(1), _) => return b,
        (PrimOp::Add | PrimOp::Sub, _, Some(0)) | (PrimOp::Mul, _, Some(1)) => return a,
        (PrimOp::Add, Some(x), Some(y)) => return wrapped(x.wrapping_add(y)),
        (PrimOp::Sub, Some(x), Some(y)) => return wrapped(x.wrapping_sub(y)),
        (PrimOp::Mul, Some(x), Some(y)) => return wrapped(x.wrapping_mul(y)),
        (PrimOp::Lt, Some(x), Some(y)) => return bool(x < y),
        (PrimOp::Le, Some(x), Some(y)) => return bool(x <= y),
        (PrimOp::Eq, Some(x), Some(y)) => return bool(x == y),
        (PrimOp::Ne, Some(x), Some(y)) => return bool(x != y),
        _ => {}
    }
    let held = match ty {
        _ if op.is_comparison() => BOOL,
        PrimTy::I64 => INT64,
        _ => INT,
    };
    let args = vec![a, b];
    define(f, out, "t", held, Value::Prim { op, ty, args })
}

/// `if cond { yes } else { no }`, each side with the statements that compute it.
pub(super) fn choose(
    f: &mut Function,
    out: &mut Stmts,
    hint: &str,
    held: Held,
    cond: Operand,
    yes: (Stmts, Operand),
    no: (Stmts, Operand),
) -> Operand {
    if let Operand::Const(Const::Bool(b)) = cond {
        let (stmts, value) = if b { yes } else { no };
        out.extend(stmts);
        return value;
    }
    let then = seq(f, yes.0, Term::Yield(Some(yes.1)));
    let else_ = seq(f, no.0, Term::Yield(Some(no.1)));
    let dst = var(f, hint, held);
    out.push(f.stmts.alloc(Stmt::If {
        dst: Some(dst),
        cond,
        then,
        else_,
    }));
    Operand::Var(dst)
}

fn both(f: &mut Function, out: &mut Stmts, a: Operand, b: Operand) -> Operand {
    match (a, b) {
        (Operand::Const(Const::Bool(true)), c) | (c, Operand::Const(Const::Bool(true))) => c,
        (a, b) => choose(f, out, "t", BOOL, a, (vec![], b), (vec![], bool(false))),
    }
}

/// Whether the new loop may be entered, and the number at which its counter then stops.
pub(super) struct Entry {
    pub ok: Operand,
    /// An `Int64`; an `Int` if `ok`.
    pub end: Operand,
}

/// The array that a loop fills, and the number at which its counter starts: a turn returns the
/// element for the position `counter - lo`.
pub(super) struct Fill {
    pub array: Operand,
    pub lo: i32,
}

pub(super) struct Writer<'a> {
    core: &'a emela_core::Module,
    pub f: &'a mut Function,
    defs: &'a Defs,
    turn: &'a Turn,
    plan: &'a Plan,
    /// The slots whose array the new loop writes in place.
    in_place: &'a [usize],
    /// The statements in front of the new loop.
    pub before: Stmts,
    /// The condition under which the plan holds, if the statements in front of the loop run when
    /// it does not hold too.
    pub guard: Option<Operand>,
    pub fill: Option<Fill>,
    /// The variables for `Role::Opposite` slots in the new loop, in slot order.
    opposites: Vec<(usize, VarId)>,
    counter: Operand,
    /// The statements at the start of a turn.
    top: Stmts,
    /// What each variable of the turn is in the new loop. That of a variable whose
    /// [`Info::ready`] is set is defined in front of the loop, or a constant.
    now: FxHashMap<VarId, Operand>,
    products: FxHashMap<Vec<Atom>, Operand>,
    numbers: FxHashMap<Poly, Operand>,
    wide: FxHashMap<VarId, Operand>,
    /// The first position of each [`Places`] in a turn.
    firsts: FxHashMap<usize, Operand>,
    positions: FxHashMap<(usize, i32), Operand>,
}

impl<'a> Writer<'a> {
    pub(super) fn new(
        core: &'a emela_core::Module,
        f: &'a mut Function,
        defs: &'a Defs,
        turn: &'a Turn,
        plan: &'a Plan,
        in_place: &'a [usize],
    ) -> Self {
        Writer {
            core,
            f,
            defs,
            turn,
            plan,
            in_place,
            before: Vec::new(),
            guard: None,
            fill: None,
            opposites: Vec::new(),
            counter: int(0),
            top: Vec::new(),
            now: FxHashMap::default(),
            products: FxHashMap::default(),
            numbers: FxHashMap::default(),
            wide: FxHashMap::default(),
            firsts: FxHashMap::default(),
            positions: FxHashMap::default(),
        }
    }

    // Numbers in front of the loop.

    fn early(&mut self, op: PrimOp, ty: PrimTy, a: Operand, b: Operand) -> Operand {
        prim(self.f, &mut self.before, op, ty, a, b)
    }

    /// The value in front of the loop of a variable that has one there ([`Info::ready`]), or that
    /// comes from outside of the turn.
    fn outer(&mut self, v: VarId) -> Operand {
        if let Some(o) = self.now.get(&v) {
            return o.clone();
        }
        let inside = self.turn.infos.contains_key(&v)
            && self
                .defs
                .get(&v)
                .is_some_and(|s| !self.turn.done.contains(s));
        if !inside {
            return Operand::Var(v);
        }
        let Stmt::Let { value, .. } = self.f.stmts[self.defs[&v]].clone() else {
            unreachable!("only a `let` gives a value that is known by its name")
        };
        let (own, value) = self.value(&value);
        self.before.extend(own);
        let (hint, held) = (self.f.vars[v].hint.clone(), held(self.f, v));
        let o = define(self.f, &mut self.before, &hint, held, value);
        self.now.insert(v, o.clone());
        o
    }

    fn atom(&mut self, a: Atom) -> Operand {
        let (op, array) = match a {
            Atom::Counter => unreachable!("the counter has no value in front of the loop"),
            Atom::Start(slot) => return self.turn.start.values[slot].clone(),
            Atom::Var(v) => return self.outer(v),
            Atom::Size(ArrayId::Fixed(v)) => (Builtin::ArraySize, self.outer(v)),
            Atom::Size(ArrayId::Carried(slot)) => {
                (Builtin::ArraySize, self.turn.start.values[slot].clone())
            }
            Atom::Size(ArrayId::Bytes(v)) => (Builtin::BytesSize, self.outer(v)),
        };
        let value = Value::Builtin {
            op,
            args: vec![array],
        };
        define(self.f, &mut self.before, "size", INT, value)
    }

    fn product(&mut self, factors: &[Atom]) -> Operand {
        if let Some(o) = self.products.get(factors) {
            return o.clone();
        }
        let (last, rest) = factors.split_last().expect("the constant term is apart");
        let o = if rest.is_empty() {
            self.atom(*last)
        } else {
            let (a, b) = (self.product(rest), self.product(&[*last]));
            self.early(PrimOp::Mul, PrimTy::I32, a, b)
        };
        self.products.insert(factors.to_vec(), o.clone());
        o
    }

    /// The `Int` that the polynomial is, in front of the loop.
    fn number(&mut self, p: &Poly) -> Operand {
        if let Some(o) = self.numbers.get(p) {
            return o.clone();
        }
        let (rest, constant) = p.split_constant();
        let mut terms: Vec<(Vec<Atom>, i32)> = rest.terms().map(|(f, c)| (f.to_vec(), c)).collect();
        // One that is not subtracted first, so that nothing is subtracted from 0.
        terms.sort_by_key(|(_, c)| *c == -1);
        let mut sum = int(0);
        for (factors, c) in terms {
            let x = self.product(&factors);
            sum = if c == -1 {
                self.early(PrimOp::Sub, PrimTy::I32, sum, x)
            } else {
                let x = self.early(PrimOp::Mul, PrimTy::I32, x, int(c));
                self.early(PrimOp::Add, PrimTy::I32, sum, x)
            };
        }
        let o = self.early(PrimOp::Add, PrimTy::I32, sum, int(constant));
        self.numbers.insert(p.clone(), o.clone());
        o
    }

    /// The `Int` as an `Int64`.
    fn wide(&mut self, o: Operand) -> Operand {
        match o {
            Operand::Const(Const::Int(n)) => int64(i64::from(n)),
            Operand::Const(_) => unreachable!("an Int"),
            Operand::Var(v) => {
                if let Some(o) = self.wide.get(&v) {
                    return o.clone();
                }
                let value = Value::Builtin {
                    op: Builtin::Int64FromInt,
                    args: vec![Operand::Var(v)],
                };
                let o = define(self.f, &mut self.before, "wide", INT64, value);
                self.wide.insert(v, o.clone());
                o
            }
        }
    }

    fn wide_number(&mut self, p: &Poly) -> Operand {
        // Evaluate linear polynomials directly in 64-bit arithmetic so sums like `lo_0 + hi_0`
        // cannot wrap in 32 bits before widening.
        if p.terms().all(|(f, _)| f.len() <= 1) {
            let (rest, constant) = p.split_constant();
            let mut terms: Vec<(Atom, i32)> = rest.terms().map(|(f, c)| (f[0], c)).collect();
            terms.sort_by_key(|(_, c)| *c == -1);
            let mut sum = int64(0);
            for (atom, c) in terms {
                let x = self.atom(atom);
                let x = self.wide(x);
                sum = if c == -1 {
                    self.early(PrimOp::Sub, PrimTy::I64, sum, x)
                } else {
                    let x = self.early(PrimOp::Mul, PrimTy::I64, x, int64(i64::from(c)));
                    self.early(PrimOp::Add, PrimTy::I64, sum, x)
                };
            }
            return self.early(PrimOp::Add, PrimTy::I64, sum, int64(i64::from(constant)));
        }
        let n = self.number(p);
        self.wide(n)
    }

    /// The smaller of two `Int64`s, or the larger.
    fn extreme(&mut self, least: bool, a: Operand, b: Operand) -> Operand {
        if a == b {
            return a;
        }
        let (x, y) = if least { (&a, &b) } else { (&b, &a) };
        let c = self.early(PrimOp::Lt, PrimTy::I64, x.clone(), y.clone());
        let (a, b) = ((vec![], a), (vec![], b));
        choose(self.f, &mut self.before, "t", INT64, c, a, b)
    }

    fn and(&mut self, a: Operand, b: Operand) -> Operand {
        both(self.f, &mut self.before, a, b)
    }

    // The checks.

    /// The number that the counter has to stay below.
    fn limit(&mut self, l: &Limit) -> Operand {
        let (high, low) = (self.wide_number(&l.high), self.wide_number(&l.low));
        let room = self.early(PrimOp::Sub, PrimTy::I64, high, low);
        let room = self.early(PrimOp::Add, PrimTy::I64, room, int64(l.extra));
        if l.half {
            define(
                self.f,
                &mut self.before,
                "half",
                INT64,
                Value::Builtin {
                    op: Builtin::Int64ShiftRight,
                    args: vec![room, int(1)],
                },
            )
        } else {
            room
        }
    }

    fn least_of(&mut self, end: Option<Operand>, x: Operand) -> Operand {
        match end {
            Some(e) => self.extreme(true, x, e),
            None => x,
        }
    }

    /// The most that the counter of the new loop may count to. The last turn adds the step to the
    /// counter once more, and the sum has to be exact.
    fn most(&self) -> i64 {
        i64::from(i32::MAX) + 1 - i64::from(self.turn.step)
    }

    /// The number at which the loop has to end so that its counter does not become this one. A
    /// counter that is above it already never does.
    fn stop(&mut self, stop: &Poly) -> Operand {
        let start = self.wide(self.turn.counter_start());
        let n = self.wide_number(stop);
        let ahead = self.early(PrimOp::Le, PrimTy::I64, start, n.clone());
        let (yes, no) = ((vec![], n), (vec![], int64(self.most())));
        choose(self.f, &mut self.before, "t", INT64, ahead, yes, no)
    }

    /// Decides in front of the loop how far the new loop can go, and whether it can start.
    pub(super) fn entry(&mut self) -> Entry {
        let (plan, step) = (self.plan, i64::from(self.turn.step));
        let first = self.wide(self.turn.counter_start());
        let mut end = None;
        for l in &plan.limits {
            let x = self.limit(l);
            end = Some(self.least_of(end, x));
        }
        for stop in &plan.stops {
            let x = self.stop(stop);
            end = Some(self.least_of(end, x));
        }
        // `high` is at most the largest Int.
        let capped = (plan.limits.iter())
            .any(|l| !l.half && l.low.as_constant() == Some(0) && l.extra <= 1 - step);
        let most = int64(self.most());
        let end = match end {
            Some(e) if capped => e,
            Some(e) => self.extreme(true, most, e),
            None => most,
        };
        let some = self.early(PrimOp::Lt, PrimTy::I64, first.clone(), end.clone());
        let ok = self.checks(some, first, end.clone());
        Entry { ok, end }
    }

    /// Whether every turn that counts from the start up to `hi` can run in the new loop. `known`
    /// is `hi` as the turn knows it.
    pub(super) fn whole(&mut self, hi: Operand, known: Option<&Poly>) -> Operand {
        let first = self.wide(self.turn.counter_start());
        let end = self.wide(hi);
        let mut ok = bool(true);
        for l in &self.plan.limits {
            let same = !l.half && Some(&l.high) == known && l.low.as_constant() == Some(0);
            if !(same && l.extra >= 0) {
                let x = self.limit(l);
                let enough = self.early(PrimOp::Le, PrimTy::I64, end.clone(), x);
                ok = self.and(ok, enough);
            }
        }
        self.checks(ok, first, end)
    }

    /// `ok` and the checks other than the limits, for a counter from `first` up to `end`.
    fn checks(&mut self, mut ok: Operand, first: Operand, end: Operand) -> Operand {
        let plan = self.plan;
        let least = plan.least.map(i64::from);
        for floor in &plan.floors {
            let low = floor.low.as_constant().map(i64::from);
            let min = floor.min.as_constant().map(i64::from);
            if let (Some(j), Some(low), Some(min)) = (least, low, min)
                && j + low >= min
            {
                continue;
            }
            let (low, min) = (self.wide_number(&floor.low), self.wide_number(&floor.min));
            let sum = self.early(PrimOp::Add, PrimTy::I64, first.clone(), low);
            let c = self.early(PrimOp::Le, PrimTy::I64, min, sum);
            ok = self.and(ok, c);
        }
        for p in &plan.places {
            if p.slope != Poly::constant(1) {
                ok = self.ends(ok, p, &first, &end);
            }
        }
        for c in &plan.entry {
            let c = self.test(c);
            ok = self.and(ok, c);
        }
        ok
    }

    /// `ok` and that the positions are in the array in the first turn and in the last one. Those
    /// of the turns between them then are too, because a position is a straight line over the
    /// counter.
    fn ends(&mut self, mut ok: Operand, p: &Places, first: &Operand, end: &Operand) -> Operand {
        let size = self.wide_number(&Poly::atom(Atom::Size(p.array)));
        let low = self.wide_number(&p.base.plus(&Poly::constant(p.low), 1));
        let (mut low, mut high) = (low.clone(), low);
        if p.slope != Poly::default() {
            let slope = self.wide_number(&p.slope);
            let last = self.early(PrimOp::Sub, PrimTy::I64, end.clone(), int64(1));
            let mut at = |j: Operand| {
                let x = self.early(PrimOp::Mul, PrimTy::I64, slope.clone(), j);
                self.early(PrimOp::Add, PrimTy::I64, x, low.clone())
            };
            let (a, b) = (at(first.clone()), at(last));
            (low, high) = match p.slope.as_constant() {
                Some(1..) => (a, b),
                Some(_) => (b, a),
                None => (
                    self.extreme(true, a.clone(), b.clone()),
                    self.extreme(false, a, b),
                ),
            };
        }
        let spread = int64(i64::from(p.high) - i64::from(p.low));
        let high = self.early(PrimOp::Add, PrimTy::I64, high, spread);
        let c = self.early(PrimOp::Le, PrimTy::I64, int64(0), low);
        ok = self.and(ok, c);
        let c = self.early(PrimOp::Lt, PrimTy::I64, high, size);
        self.and(ok, c)
    }

    /// A condition that never changes, in front of the loop.
    fn test(&mut self, c: &Cond) -> Operand {
        let mut compare = |op, a: &Poly, b: &Poly| {
            let (a, b) = (self.number(a), self.number(b));
            self.early(op, PrimTy::I32, a, b)
        };
        match c {
            Cond::Known(b) => bool(*b),
            Cond::Lt(a, b) => compare(PrimOp::Lt, a, b),
            Cond::Le(a, b) => compare(PrimOp::Le, a, b),
            Cond::Eq(a, b) => compare(PrimOp::Eq, a, b),
            Cond::Ne(a, b) => compare(PrimOp::Ne, a, b),
            Cond::And(cs) => cs.iter().fold(bool(true), |ok, c| {
                let c = self.test(c);
                self.and(ok, c)
            }),
            Cond::Or(cs) => cs.iter().fold(bool(false), |ok, c| {
                let c = self.test(c);
                let (yes, no) = ((vec![], bool(true)), (vec![], c));
                choose(self.f, &mut self.before, "t", BOOL, ok, yes, no)
            }),
            Cond::Other { .. } => unreachable!("`lasting` does not let it through"),
        }
    }

    // The loop's variables.

    /// Makes the variables of the new loop: the counter, and then one for each `Carried` or
    /// `Opposite` slot (in slot order).
    pub(super) fn variables(&mut self) -> Vec<VarId> {
        let turn = self.turn;
        let counter = match turn.counter {
            Some(c) => like(self.f, turn.start.vars[c]),
            None => var(self.f, "k", INT),
        };
        self.counter = Operand::Var(counter);
        let mut vars = vec![counter];
        for (slot, &old) in turn.start.vars.iter().enumerate() {
            match turn.roles[slot] {
                // In the region the old loop's variable is there to use.
                Role::Same if turn.start.in_region => {}
                Role::Same => {
                    self.now.insert(old, turn.start.values[slot].clone());
                }
                Role::Steps => {
                    let mut top = std::mem::take(&mut self.top);
                    let o = self.moved(slot, self.counter.clone(), &mut top);
                    self.top = top;
                    self.now.insert(old, o);
                }
                Role::Opposite => {
                    let new = like(self.f, old);
                    self.now.insert(old, Operand::Var(new));
                    self.opposites.push((slot, new));
                    vars.push(new);
                }
                Role::Carried => {
                    let new = like(self.f, old);
                    self.now.insert(old, Operand::Var(new));
                    vars.push(new);
                }
            }
        }
        vars
    }

    /// What the variable of a slot that moves with the counter holds when the counter is `at`.
    pub(super) fn moved(&mut self, slot: usize, at: Operand, out: &mut Stmts) -> Operand {
        let turn = self.turn;
        let Some(c) = turn.counter else {
            unreachable!("`Role::Steps` only exists with a real counter");
        };
        if slot == c {
            return at;
        }
        let of = |slot: usize| turn.start.values[slot].clone();
        let apart = self.early(PrimOp::Sub, PrimTy::I32, of(slot), of(c));
        prim(self.f, out, PrimOp::Add, PrimTy::I32, at, apart)
    }

    // A turn.

    fn operand(&mut self, o: &Operand) -> Operand {
        match o {
            Operand::Var(v) => self.outer(*v),
            Operand::Const(c) => Operand::Const(c.clone()),
        }
    }

    /// The value with the variables of the new loop, and the statements it needs in front of it.
    fn value(&mut self, value: &Value) -> (Stmts, Value) {
        let mut value = value.clone();
        let mut own = Vec::new();
        match &mut value {
            Value::Prim { args, .. }
            | Value::Builtin { args, .. }
            | Value::Make { args, .. }
            | Value::Runtime { args, .. }
            | Value::Tuple(args)
            | Value::Call {
                callee: Callee::Direct(_),
                args,
                ..
            } => {
                for a in args {
                    *a = self.operand(a);
                }
            }
            Value::List { elems, tail } => {
                for a in elems.iter_mut().chain(tail) {
                    *a = self.operand(a);
                }
            }
            // Here only a variable can stand, so a constant gets one.
            v => v.for_each_var_mut(|v| {
                let o = match self.outer(*v) {
                    Operand::Const(c) => {
                        let (hint, held) = (self.f.vars[*v].hint.clone(), held(self.f, *v));
                        define(self.f, &mut own, &hint, held, Value::Const(c))
                    }
                    o => o,
                };
                if let Operand::Var(new) = o {
                    *v = new;
                }
            }),
        }
        (own, value)
    }

    /// Where the position is in a turn, if it moves by one with the counter and the plan covers
    /// it.
    fn position(&mut self, p: &Poly) -> Option<Operand> {
        let (i, n) = self.plan.find(None, p)?;
        let places = &self.plan.places[i];
        if places.slope != Poly::constant(1) {
            return None;
        }
        if let Some(o) = self.positions.get(&(i, n)) {
            return Some(o.clone());
        }
        let first = match self.firsts.get(&i) {
            Some(o) => o.clone(),
            None => {
                let low = self.number(&places.base.plus(&Poly::constant(places.low), 1));
                let j = self.counter.clone();
                let o = prim(self.f, &mut self.top, PrimOp::Add, PrimTy::Pos, low, j);
                self.firsts.insert(i, o.clone());
                o
            }
        };
        let n_up = int(n - places.low);
        let o = prim(self.f, &mut self.top, PrimOp::Add, PrimTy::Pos, first, n_up);
        self.positions.insert((i, n), o.clone());
        Some(o)
    }

    /// The value of a variable that is known without its statement, if it is: a condition that the
    /// plan decides, a value that can be had in front of the loop, or a position.
    fn known(&mut self, v: VarId, info: &Info) -> Option<Operand> {
        match &info.sym {
            Sym::Bool(c) => self.plan.truth(c).map(bool),
            Sym::Int(p) if info.ready && *p != Poly::atom(Atom::Var(v)) => Some(self.number(p)),
            Sym::Int(p) if !info.ready => self.position(p),
            Sym::Array(ArrayId::Fixed(a) | ArrayId::Bytes(a)) if info.ready && *a != v => {
                Some(self.outer(*a))
            }
            _ => None,
        }
    }

    /// An element that is the same in every turn, read in front of the loop.
    fn element(&mut self, d: VarId, value: &Value) -> Option<Operand> {
        let Value::Builtin {
            op: Builtin::ArrayLoadUnchecked,
            args,
        } = value
        else {
            return None;
        };
        let held = held(self.f, d);
        let zero = match held.repr {
            Repr::I32 => Const::Int(0),
            Repr::I64 => Const::Int64(0),
            Repr::F64 => Const::Float(0.0),
            _ => return None,
        };
        let array = array_of(self.turn, &args[0])?;
        let at = poly_of(self.turn, &args[1])?;
        let ArrayId::Fixed(a) = array else {
            return None;
        };
        if at.has_counter() || self.plan.find(Some(array), &at).is_none() {
            return None;
        }
        let args = vec![self.outer(a), self.number(&at)];
        let load = Value::Builtin {
            op: Builtin::ArrayLoadUnchecked,
            args,
        };
        let hint = self.f.vars[d].hint.clone();
        Some(match self.guard.clone() {
            None => define(self.f, &mut self.before, &hint, held, load),
            Some(ok) => {
                let mut yes = Vec::new();
                let x = define(self.f, &mut yes, &hint, held, load);
                let no = (vec![], Operand::Const(zero));
                choose(self.f, &mut self.before, &hint, held, ok, (yes, x), no)
            }
        })
    }

    /// Whether the value writes, at a position that the plan covers, into an array that the new
    /// loop holds alone.
    fn writes_in_place(&self, value: &Value) -> bool {
        let Value::Builtin {
            op: Builtin::ArraySet,
            args,
        } = value
        else {
            return false;
        };
        let array = array_of(self.turn, &args[0]);
        matches!(array, Some(ArrayId::Carried(slot)) if self.in_place.contains(&slot))
            && poly_of(self.turn, &args[1]).is_some_and(|at| self.plan.find(array, &at).is_some())
    }

    fn let_(&mut self, dst: Option<VarId>, value: &Value, out: &mut Stmts) {
        if let Some(d) = dst {
            if self.now.contains_key(&d) {
                // It was needed in front of the loop already.
                return;
            }
            let turn = self.turn;
            let info = &turn.infos[&d];
            let known = match self.known(d, info) {
                None if info.ready && is_total(self.core, value) => Some(self.outer(d)),
                None => self.element(d, value),
                known => known,
            };
            if let Some(o) = known {
                self.now.insert(d, o);
                return;
            }
        }
        if let Value::Builtin {
            op: Builtin::ArrayGetOr,
            args,
        } = value
            && let (Some(arr), Operand::Var(idx)) = (array_of(self.turn, &args[0]), &args[1])
            && self.plan.masked_arrays.contains(&(arr, *idx))
        {
            let load = Value::Builtin {
                op: Builtin::ArrayLoadUnchecked,
                args: vec![self.operand(&args[0]), self.operand(&args[1])],
            };
            let dst = dst.map(|d| self.renamed(d));
            out.push(self.f.stmts.alloc(Stmt::Let {
                dst,
                value: load,
                on_defect: None,
                on_suspend: None,
            }));
            return;
        }
        if let Value::Builtin {
            op: Builtin::BytesGetOr,
            args,
        } = value
            && let Some(b) = bytes_of(self.turn, &args[0])
            && (matches!(&args[1], Operand::Var(idx) if self.plan.masked_arrays.contains(&(b, *idx)))
                || poly_of(self.turn, &args[1]).is_some_and(|at| {
                    at.split_counter()
                        .is_some_and(|(slope, _)| slope == Poly::constant(1))
                        && self.plan.find(Some(b), &at).is_some()
                }))
        {
            let load = Value::Builtin {
                op: Builtin::BytesLoadUnchecked,
                args: vec![self.operand(&args[0]), self.operand(&args[1])],
            };
            let dst = dst.map(|d| self.renamed(d));
            out.push(self.f.stmts.alloc(Stmt::Let {
                dst,
                value: load,
                on_defect: None,
                on_suspend: None,
            }));
            return;
        }
        let in_place = self.writes_in_place(value);
        let (own, mut value) = self.value(value);
        out.extend(own);
        if let (true, Value::Builtin { op, .. }) = (in_place, &mut value) {
            *op = Builtin::ArrayStoreUnchecked;
        }
        let dst = dst.map(|d| self.renamed(d));
        out.push(self.f.stmts.alloc(Stmt::Let {
            dst,
            value,
            on_defect: None,
            on_suspend: None,
        }));
    }

    /// The variable of the new loop for one that a copied statement defines.
    fn renamed(&mut self, d: VarId) -> VarId {
        let new = like(self.f, d);
        self.now.insert(d, Operand::Var(new));
        new
    }

    /// Copies the statement to `out`. If control does not go on after it, how it leaves.
    fn stmt(&mut self, id: StmtId, out: &mut Stmts) -> Option<Term> {
        if self.turn.done.contains(&id) {
            return None;
        }
        let (dst, cond, then, else_) = match self.f.stmts[id].clone() {
            Stmt::Let { dst, value, .. } => {
                self.let_(dst, &value, out);
                return None;
            }
            Stmt::If {
                dst,
                cond,
                then,
                else_,
            } => (dst, cond, then, else_),
            _ => unreachable!("`copies` leaves only `let` and `if`"),
        };
        let known = match self.operand(&cond) {
            Operand::Const(Const::Bool(b)) => Some(b),
            _ if matches!(cond, Operand::Var(c) if self.plan.known_true_vars.contains(&c)) => {
                Some(true)
            }
            _ => self.plan.truth(&cond_of(self.turn, &cond)),
        };
        let left = if let Some(b) = known {
            self.side(if b { then } else { else_ }, dst, out)
        } else {
            let cond = self.operand(&cond);
            let (then, else_) = (self.nested(then), self.nested(else_));
            let dst = dst.map(|d| self.renamed(d));
            out.push(self.f.stmts.alloc(Stmt::If {
                dst,
                cond,
                then,
                else_,
            }));
            None
        };
        // What is known of the value whichever side ran. For a value that is ready it is not only
        // better: a statement in front of the loop may need it.
        if let Some(d) = dst
            && let Some(info) = self.turn.infos.get(&d)
            && let Some(o) = self.known(d, info)
        {
            self.now.insert(d, o);
        }
        left
    }

    /// Copies the side that an `if` with the destination always takes in place of the `if`.
    fn side(&mut self, id: SeqId, dst: Option<VarId>, out: &mut Stmts) -> Option<Term> {
        let side = self.f.seqs[id].clone();
        for s in side.stmts {
            if let Some(left) = self.stmt(s, out) {
                return Some(left);
            }
        }
        match side.term {
            Term::Yield(v) => {
                if let (Some(d), Some(v)) = (dst, v) {
                    let o = self.operand(&v);
                    self.now.insert(d, o);
                }
                None
            }
            t => Some(self.term(&t, out)),
        }
    }

    fn nested(&mut self, id: SeqId) -> SeqId {
        let mut out = Vec::new();
        let term = self.sequence(id, &mut out);
        seq(self.f, out, term)
    }

    fn sequence(&mut self, id: SeqId, out: &mut Stmts) -> Term {
        let old = self.f.seqs[id].clone();
        for s in old.stmts {
            if let Some(left) = self.stmt(s, out) {
                return left;
            }
        }
        self.term(&old.term, out)
    }

    fn term(&mut self, t: &Term, out: &mut Stmts) -> Term {
        let given = |w: &mut Self, v: &Option<Operand>| v.as_ref().map(|v| w.operand(v));
        match t {
            Term::Recur(args) => {
                let turn = self.turn;
                let step = int(turn.step);
                let mut next_vals = Vec::new();
                for slot in turn.loop_vars() {
                    match turn.roles[slot] {
                        Role::Carried => next_vals.push(self.operand(&args[slot])),
                        Role::Opposite => {
                            let cur = self
                                .opposites
                                .iter()
                                .find(|&&(s, _)| s == slot)
                                .expect("opposite loop var")
                                .1;
                            let dec = prim(
                                self.f,
                                out,
                                PrimOp::Sub,
                                PrimTy::I32,
                                Operand::Var(cur),
                                step.clone(),
                            );
                            next_vals.push(dec);
                        }
                        _ => unreachable!(),
                    }
                }
                self.next(next_vals, out)
            }
            Term::Return(Some(v)) if self.fill.is_some() => {
                let v = self.operand(v);
                let fill = self.fill.as_ref().expect("just seen");
                let (array, lo) = (fill.array.clone(), int(fill.lo));
                let j = self.counter.clone();
                let at = prim(self.f, out, PrimOp::Sub, PrimTy::Pos, j, lo);
                let Operand::Var(a) = array else {
                    unreachable!("an array is in a variable")
                };
                let (hint, held) = (self.f.vars[a].hint.clone(), held(self.f, a));
                let value = Value::Builtin {
                    op: Builtin::ArrayStoreUnchecked,
                    args: vec![array, at, v],
                };
                let array = define(self.f, out, &hint, held, value);
                self.next(vec![array], out)
            }
            Term::Yield(v) => Term::Yield(given(self, v)),
            Term::Return(v) => Term::Return(given(self, v)),
            Term::Fail(v) => Term::Fail(self.operand(v)),
            Term::Break { label, value } => Term::Break {
                label: *label,
                value: given(self, value),
            },
            Term::Defect(message, at) => Term::Defect(self.operand(message), at.clone()),
            Term::Unwind => Term::Unwind,
            Term::Unreachable => Term::Unreachable,
        }
    }

    /// Starts the next turn, with these values in the variables other than the counter.
    fn next(&mut self, mut values: Vec<Operand>, out: &mut Stmts) -> Term {
        let (j, step) = (self.counter.clone(), int(self.turn.step));
        let j = prim(self.f, out, PrimOp::Add, PrimTy::Pos, j, step);
        values.insert(0, j);
        Term::Recur(values)
    }

    /// Copies one turn: the way and the region, for a counter that the plan holds for.
    pub(super) fn turn(&mut self) -> SeqId {
        let turn = self.turn;
        let mut out = Vec::new();
        let left = turn.way.stmts.iter().find_map(|&s| self.stmt(s, &mut out));
        let term = match left {
            Some(left) => left,
            None => self.sequence(turn.way.region, &mut out),
        };
        let mut stmts = std::mem::take(&mut self.top);
        stmts.extend(out);
        seq(self.f, stmts, term)
    }
}
