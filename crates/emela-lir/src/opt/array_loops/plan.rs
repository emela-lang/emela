//! Which tests of a turn the new loop leaves out, and what has to hold before its first turn so
//! that it may.
//!
//! # The numbers
//!
//! The new loop counts from `start`, by `step`, while its counter is below `end`. All of this
//! module is about choosing `end`, and about the facts that make a wrapped number equal to its
//! exact value: `Int` arithmetic wraps, so `counter + n` is a position in an array only if the
//! exact sum is one. The checks before the loop use 64 bits, where the sums of a few 32-bit
//! numbers are exact, and each of them bounds the exact value of a sum for every counter from
//! `start` up to `end`:
//!
//! - [`Limit`]: `counter < high - low + extra`. It says that `counter + low`, taken exactly, stays
//!   below `high + extra`. The new loop ends at the least of them.
//! - [`Floor`]: `start + low >= min`. The counter only grows, so the sum stays at or above `min`.
//!
//! A sum that is between a floor of at least the least `Int` and a limit of at most the largest is
//! exact in 32 bits.

use emela_core::Builtin;
use rustc_hash::FxHashSet;

use super::poly::{ArrayId, Atom, Cond, Poly};
use super::turn::{Role, Sym, Turn};
use crate::ir::{Const, Function, Operand, SeqId, Stmt, StmtId, Term, Value, VarId};

/// `counter < high - low + extra` (or when `half`, `counter < ((high - low + extra) >> 1)`), in
/// exact 64-bit arithmetic on the 32-bit values of `high` and `low`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Limit {
    pub high: Poly,
    pub low: Poly,
    pub extra: i64,
    /// When true, encodes `2 * counter < high - low + extra - 1`, solved as
    /// `counter < ((high - low + extra) >> 1)` (exact floor division by 2 in 64-bit arithmetic).
    pub half: bool,
}

/// `start + low >= min + extra`, in exact arithmetic on the 32-bit values of `low` and `min`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Floor {
    pub low: Poly,
    pub min: Poly,
    pub extra: i64,
}

/// The positions `slope * counter + base + n` of one array, for `n` from `low` to `high`, that
/// every turn reads or writes. They all lie in the array.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Places {
    pub array: ArrayId,
    pub slope: Poly,
    /// Without a constant term.
    pub base: Poly,
    pub low: i32,
    pub high: i32,
}

/// What the new loop is entered with.
#[derive(Clone, Debug, Default)]
pub(super) struct Plan {
    /// What holds in every turn of the new loop, each a comparison.
    pub facts: Vec<Cond>,
    pub places: Vec<Places>,
    pub limits: Vec<Limit>,
    pub floors: Vec<Floor>,
    /// Numbers that the counter must not take: the new loop ends at one that is not below its
    /// start.
    pub stops: Vec<Poly>,
    /// Conditions that stay the same while the loop runs, to be tested before it.
    pub entry: Vec<Cond>,
    /// `(array, masked_idx)` pairs proven in bounds by `entry` (`0 <= mask < size(array)`).
    pub masked_arrays: FxHashSet<(ArrayId, VarId)>,
    /// Condition variables proven `true` by `entry` (masked bounds checks).
    pub known_true_vars: FxHashSet<VarId>,
    /// A number that the counter is known not to be below when the checks before the loop run. What
    /// those checks are there to make sure of is no reason to leave one of them out, so this is not
    /// the same as what [`Self::facts`] say.
    pub least: Option<i32>,
    /// Whether the way has a condition that none of the above can express.
    hopeless: bool,
}

/// How a condition on the way to a region goes on from one turn to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lasting {
    /// It holds up to a number of the counter that is known before the loop.
    Yes,
    /// It holds in at most one turn.
    Once,
    /// Nothing is known.
    No,
}

/// `1` or `-1` if the polynomial is that number times the counter plus something else, with that
/// something.
fn unit_slope(p: &Poly) -> Option<(i32, Poly)> {
    let (slope, rest) = p.split_counter()?;
    match slope.as_constant() {
        Some(s @ (1 | -1)) => Some((s, rest)),
        _ => None,
    }
}

/// Whether the condition can be tested before the loop.
fn can_test(c: &Cond) -> bool {
    match c {
        Cond::Other { .. } => false,
        Cond::And(cs) | Cond::Or(cs) => cs.iter().all(can_test),
        _ => c.is_fixed(),
    }
}

/// How long a condition that holds on the way to a region lasts. `in_region` as in
/// [`Start`](super::turn::Start): otherwise a condition that never changes has to be tested before
/// the loop.
pub(super) fn lasting(c: &Cond, in_region: bool) -> Lasting {
    if c.is_fixed() {
        return match c {
            Cond::Known(false) => Lasting::Once,
            _ if in_region || can_test(c) => Lasting::Yes,
            _ => Lasting::No,
        };
    }
    match c {
        Cond::And(cs) => {
            let each: Vec<Lasting> = cs.iter().map(|c| lasting(c, in_region)).collect();
            if each.contains(&Lasting::Once) {
                Lasting::Once
            } else if each.contains(&Lasting::No) {
                Lasting::No
            } else {
                Lasting::Yes
            }
        }
        Cond::Eq(a, b) => match unit_slope(&a.plus(b, -1)) {
            Some(_) => Lasting::Once,
            None => Lasting::No,
        },
        Cond::Ne(a, b) => match unit_slope(&a.plus(b, -1)) {
            Some(_) => Lasting::Yes,
            None => Lasting::No,
        },
        Cond::Lt(a, b) | Cond::Le(a, b) => match (a.has_counter(), b.has_counter()) {
            (true, false) if matches!(unit_slope(a), Some((1 | -1, _))) => Lasting::Yes,
            (false, true) if matches!(unit_slope(b), Some((1 | -1, _))) => Lasting::Yes,
            (true, true)
                if matches!(unit_slope(a), Some((1, _)))
                    && matches!(unit_slope(b), Some((-1, _))) =>
            {
                Lasting::Yes
            }
            _ => Lasting::No,
        },
        _ => Lasting::No,
    }
}

/// The largest number that the facts say the counter is not below.
fn least(facts: &[Cond]) -> Option<i32> {
    let counter = Poly::atom(Atom::Counter);
    let below = facts.iter().filter_map(|c| match c {
        Cond::Le(n, j) if *j == counter => n.as_constant(),
        _ => None,
    });
    below.max()
}

impl Plan {
    /// Adds what has to hold for a condition of the way to hold in every turn of the new loop.
    fn way(&mut self, c: Cond, in_region: bool) {
        if c == Cond::Known(true) {
            return;
        }
        if c.is_fixed() {
            // In the region it has been tested on the way here.
            if !in_region {
                self.entry.push(c.clone());
            }
            self.facts.push(c);
            return;
        }
        match &c {
            Cond::Lt(a, b) | Cond::Le(a, b) => {
                let strict = matches!(c, Cond::Lt(..));
                match (a.has_counter(), b.has_counter()) {
                    (true, false) => {
                        if let Some((1, low)) = unit_slope(a) {
                            // counter + low < b
                            self.floor(low.clone(), Poly::constant(i32::MIN));
                            self.limit(b.clone(), low, i64::from(!strict));
                        } else if let Some((-1, rest)) = unit_slope(a) {
                            // rest - counter < b: once it holds on turn 0, it keeps holding as
                            // counter grows, as long as `i32::MIN <= rest - counter <= i32::MAX`.
                            self.floor(Poly::constant(i32::MAX), rest.clone());
                            self.limit(rest.clone(), Poly::constant(i32::MIN), 1);
                            if !in_region {
                                // `rest - start < b` (or `<=`)  <=>  `start + b >= rest (+ 1)`.
                                self.floor_extra(b.clone(), rest, i64::from(strict));
                            }
                        }
                    }
                    (false, true) => {
                        if let Some((1, low)) = unit_slope(b) {
                            // a < counter + low: it goes on holding while the sum does not wrap.
                            if !(in_region && low.as_constant() == Some(0)) {
                                self.floor(low.clone(), a.clone());
                                // `a` itself is not enough, and a floor has no strict form.
                                self.hopeless |= strict;
                            }
                            // A sum with a number that is not positive stays in range with the counter.
                            if low.as_constant().is_none_or(|n| n > 0) {
                                self.limit(Poly::constant(i32::MAX), low, 1);
                            }
                        } else if let Some((-1, rest)) = unit_slope(b) {
                            // a < rest - counter  <=>  counter < rest - a (+ 1 if Le),
                            // while `i32::MIN <= rest - counter <= i32::MAX`.
                            self.floor(Poly::constant(i32::MAX), rest.clone());
                            self.limit(rest.clone(), Poly::constant(i32::MIN), 1);
                            self.limit(rest, a.clone(), i64::from(!strict));
                        }
                    }
                    (true, true) => {
                        if let (Some((1, a_rest)), Some((-1, b_rest))) =
                            (unit_slope(a), unit_slope(b))
                        {
                            // counter + a_rest < b_rest - counter  <=>  2*counter < b_rest - a_rest
                            self.floor(a_rest.clone(), Poly::constant(i32::MIN));
                            self.limit(Poly::constant(i32::MAX), a_rest.clone(), 1);
                            self.floor(Poly::constant(i32::MAX), b_rest.clone());
                            self.limit(b_rest.clone(), Poly::constant(i32::MIN), 1);
                            self.half_limit(b_rest, a_rest, if strict { 1 } else { 2 });
                        }
                    }
                    (false, false) => {}
                }
            }
            Cond::Ne(a, b) => {
                if let Some((slope, rest)) = unit_slope(&a.plus(b, -1)) {
                    self.stops.push(Poly::default().plus(&rest, -slope));
                }
            }
            _ => {}
        }
        self.facts.push(c);
    }

    fn limit(&mut self, high: Poly, low: Poly, extra: i64) {
        self.add_limit(high, low, extra, false);
    }

    fn half_limit(&mut self, high: Poly, low: Poly, extra: i64) {
        self.add_limit(high, low, extra, true);
    }

    fn add_limit(&mut self, high: Poly, low: Poly, mut extra: i64, half: bool) {
        // An exact constant can move to the constant side.
        let (mut high, mut low) = (high, low);
        if let Some(n) = high.as_constant() {
            extra += i64::from(n);
            high = Poly::default();
        }
        if let Some(n) = low.as_constant() {
            extra -= i64::from(n);
            low = Poly::default();
        }
        match self
            .limits
            .iter_mut()
            .find(|l| l.high == high && l.low == low && l.half == half)
        {
            Some(l) => l.extra = l.extra.min(extra),
            None => self.limits.push(Limit {
                high,
                low,
                extra,
                half,
            }),
        }
    }

    fn floor(&mut self, low: Poly, min: Poly) {
        self.floor_extra(low, min, 0);
    }

    fn floor_extra(&mut self, low: Poly, mut min: Poly, mut extra: i64) {
        if let Some(n) = min.as_constant() {
            extra += i64::from(n);
            min = Poly::default();
        }
        let least = i64::from(i32::MIN);
        // A sum with a number that is not negative is not below the least `Int`.
        if min.as_constant() == Some(0)
            && extra <= least
            && low.as_constant().is_some_and(|n| n >= 0)
        {
            return;
        }
        // The highest floor under the same sum.
        if let Some(f) = self
            .floors
            .iter_mut()
            .find(|f| f.low == low && f.min == min)
        {
            f.extra = f.extra.max(extra);
            return;
        }
        if min.as_constant() == Some(0)
            && extra <= least
            && self.floors.iter().any(|f| f.low == low)
        {
            return;
        }
        if min.as_constant() != Some(0) || extra > least {
            self.floors
                .retain(|f| !(f.low == low && f.min.as_constant() == Some(0) && f.extra <= least));
        }
        self.floors.push(Floor { low, min, extra });
    }

    /// Adds the position `at` of `array` to those that every turn uses.
    fn place(&mut self, array: ArrayId, at: &Poly) {
        let Some((slope, rest)) = at.split_counter() else {
            return;
        };
        let (base, n) = rest.split_constant();
        for p in &mut self.places {
            if p.array == array && p.slope == slope && p.base == base {
                let (low, high) = (p.low.min(n), p.high.max(n));
                // The distance is a number that the new loop adds to a position.
                if high.checked_sub(low).is_some() {
                    (p.low, p.high) = (low, high);
                    return;
                }
            }
        }
        self.places.push(Places {
            array,
            slope,
            base,
            low: n,
            high: n,
        });
    }

    /// The entry of [`Self::places`] that holds the position; `array` for a position known to be
    /// below the size of that one.
    pub(super) fn find(&self, array: Option<ArrayId>, at: &Poly) -> Option<(usize, i32)> {
        let (slope, rest) = at.split_counter()?;
        let (base, n) = rest.split_constant();
        self.places
            .iter()
            .position(|p| {
                array.is_none_or(|a| a == p.array)
                    && p.slope == slope
                    && p.base == base
                    && (p.low..=p.high).contains(&n)
            })
            .map(|i| (i, n))
    }

    /// Whether the condition holds, or does not, in every turn of the new loop.
    pub(super) fn truth(&self, c: &Cond) -> Option<bool> {
        match c {
            Cond::Known(b) => Some(*b),
            Cond::And(cs) => {
                let each: Vec<Option<bool>> = cs.iter().map(|c| self.truth(c)).collect();
                if each.contains(&Some(false)) {
                    Some(false)
                } else {
                    each.iter().all(|t| *t == Some(true)).then_some(true)
                }
            }
            Cond::Or(cs) => {
                let each: Vec<Option<bool>> = cs.iter().map(|c| self.truth(c)).collect();
                if each.contains(&Some(true)) {
                    Some(true)
                } else {
                    each.iter().all(|t| *t == Some(false)).then_some(false)
                }
            }
            Cond::Other { .. } => None,
            c if self.holds(c) => Some(true),
            c if self.holds(&c.clone().not()) => Some(false),
            _ => None,
        }
    }

    fn holds(&self, c: &Cond) -> bool {
        self.facts.iter().any(|f| f.implies(c))
            || match c {
                Cond::Le(zero, at) if zero.as_constant() == Some(0) => {
                    self.find(None, at).is_some()
                }
                Cond::Lt(at, size) => size
                    .as_size()
                    .is_some_and(|a| self.find(Some(a), at).is_some()),
                _ => false,
            }
    }
}

/// What the checks before the new loop are for, and whether they are worth it.
struct Gain<'a> {
    f: &'a Function,
    turn: &'a Turn,
    plan: Plan,
    /// The tests that every turn makes and the new loop does not.
    tests: usize,
}

/// The most places that the checks before a loop look at.
const MAX_PLACES: usize = 24;

/// Plans the new loop for the turn. `known` holds in every turn whatever the plan is. `in_place`
/// says of a slot whether the new loop writes the array the loop hands on there without asking who
/// holds it. `None` if a condition of the way does not last, or if the turn asks for too much.
///
/// `whole` for a loop that is known to run to the end of a range: it is not ended early, so it is
/// worth having even if it leaves out no test.
pub(super) fn plan(
    f: &Function,
    turn: &Turn,
    known: Vec<Cond>,
    in_place: &dyn Fn(usize) -> bool,
    whole: bool,
) -> Option<Plan> {
    let in_region = turn.start.in_region;
    let mut plan = Plan {
        least: least(&known),
        facts: known,
        ..Plan::default()
    };
    let mut tests = 0;
    for (cond, side) in &turn.way.conds {
        let c = cond_of(turn, cond);
        let c = if *side { c } else { c.not() };
        if lasting(&c, in_region) != Lasting::Yes {
            return None;
        }
        for c in c.conjuncts() {
            // A loop that goes on while its position is in the array.
            tests += usize::from(matches!(&c, Cond::Lt(at, size)
                if at.has_counter() && size.as_size().is_some()));
            plan.way(c, in_region);
        }
    }
    if plan.hopeless {
        return None;
    }
    if in_region {
        // The old loop has made the tests of the way before it comes to the region.
        plan.least = least(&plan.facts);
    }
    let mut gain = Gain {
        f,
        turn,
        plan,
        tests,
    };
    for &s in &turn.way.stmts {
        gain.always(s, in_place);
    }
    gain.always_seq(turn.way.region, in_place);
    let Gain {
        mut plan, tests, ..
    } = gain;
    if plan.places.len() > MAX_PLACES {
        return None;
    }
    let one = Poly::constant(1);
    for p in plan.places.clone() {
        if p.slope == one {
            let low = p.base.plus(&Poly::constant(p.low), 1);
            plan.floor(low.clone(), Poly::constant(0));
            let size = Poly::atom(Atom::Size(p.array));
            plan.limit(size, low, -(i64::from(p.high) - i64::from(p.low)));
        }
    }
    // Keep every opposite-stepping variable `rest - counter` from underflowing `i32::MIN` (even on
    // the final decrement that hands off to the fallback loop).
    for (slot, role) in turn.roles.iter().enumerate() {
        if *role == Role::Opposite
            && let Some(p) = turn.infos.get(&turn.start.vars[slot]).and_then(|i| i.int())
            && let Some((-1, rest)) = unit_slope(p)
        {
            plan.limit(rest, Poly::constant(i32::MIN), 1 - i64::from(turn.step));
        }
    }
    // Without a number to stop at, the new loop would try to run to the largest `Int`.
    let ends = !plan.limits.is_empty() || !plan.stops.is_empty();
    (whole || (tests > 0 && ends)).then_some(plan)
}

/// What a condition says in a turn.
pub(super) fn cond_of(turn: &Turn, o: &Operand) -> Cond {
    match o {
        Operand::Const(Const::Bool(b)) => Cond::Known(*b),
        Operand::Const(_) => Cond::Other { fixed: true },
        Operand::Var(v) => match turn.infos.get(v) {
            Some(i) => i.cond(),
            None => Cond::Other { fixed: true },
        },
    }
}

pub(super) fn poly_of(turn: &Turn, o: &Operand) -> Option<Poly> {
    match o {
        Operand::Const(Const::Int(n)) => Some(Poly::constant(*n)),
        Operand::Const(_) => None,
        Operand::Var(v) => match turn.infos.get(v) {
            Some(i) => i.int().cloned(),
            None => Some(Poly::atom(Atom::Var(*v))),
        },
    }
}

pub(super) fn array_of(turn: &Turn, o: &Operand) -> Option<ArrayId> {
    match o {
        Operand::Const(_) => None,
        Operand::Var(v) => match turn.infos.get(v) {
            Some(i) => i.array(),
            None => Some(ArrayId::Fixed(*v)),
        },
    }
}

pub(super) fn bytes_of(turn: &Turn, o: &Operand) -> Option<ArrayId> {
    match o {
        Operand::Const(_) => None,
        Operand::Var(v) => match turn.infos.get(v) {
            Some(i) => match i.array() {
                Some(b @ ArrayId::Bytes(_)) => Some(b),
                _ => None,
            },
            None => Some(ArrayId::Bytes(*v)),
        },
    }
}

/// Whether the sequence ends with a defect whichever way it goes.
fn only_defects(f: &Function, id: SeqId) -> bool {
    let seq = &f.seqs[id];
    match &seq.term {
        Term::Defect(..) => true,
        Term::Unreachable => match seq.stmts.last().map(|&s| &f.stmts[s]) {
            Some(Stmt::If { then, else_, .. }) => only_defects(f, *then) && only_defects(f, *else_),
            Some(Stmt::Let {
                value: Value::Builtin {
                    op: Builtin::Panic, ..
                },
                ..
            }) => true,
            _ => false,
        },
        _ => false,
    }
}

/// Whether the sequence may leave the turn other than by a defect.
fn may_leave(f: &Function, id: SeqId) -> bool {
    let seq = &f.seqs[id];
    let left = match &seq.term {
        Term::Return(_) | Term::Fail(_) | Term::Break { .. } | Term::Recur(_) => true,
        Term::Yield(_) | Term::Defect(..) | Term::Unwind | Term::Unreachable => false,
    };
    left || seq.stmts.iter().any(|&s| match &f.stmts[s] {
        Stmt::If { then, else_, .. } => may_leave(f, *then) || may_leave(f, *else_),
        _ => false,
    })
}

impl Gain<'_> {
    /// Looks at the statements that every turn that comes to the sequence runs.
    fn always_seq(&mut self, id: SeqId, in_place: &dyn Fn(usize) -> bool) {
        let f = self.f;
        for &s in &f.seqs[id].stmts {
            if !self.always(s, in_place) {
                return;
            }
        }
    }

    /// Looks at a statement that every turn runs, and says whether the one after it runs in every
    /// turn too.
    ///
    /// A position is asked for before the loop only if a turn that has another one ends in a
    /// defect: then the checks fail only for a loop that is about to end that way, so running the
    /// tests of the old loop instead costs nothing that matters.
    fn always(&mut self, id: StmtId, in_place: &dyn Fn(usize) -> bool) -> bool {
        let f = self.f;
        match &f.stmts[id] {
            // The new loop does without it.
            _ if self.turn.done.contains(&id) => true,
            Stmt::Let {
                value:
                    Value::Builtin {
                        op: Builtin::ArraySet,
                        args,
                    },
                ..
            } => {
                if let (Some(a), Some(at)) =
                    (array_of(self.turn, &args[0]), poly_of(self.turn, &args[1]))
                    && let ArrayId::Carried(slot) = a
                    && in_place(slot)
                {
                    self.tests += 1;
                    self.plan.place(a, &at);
                }
                true
            }
            Stmt::Let {
                value:
                    Value::Builtin {
                        op: Builtin::ArrayGetOr,
                        args,
                    },
                ..
            } => {
                if let (Some(arr), Operand::Var(idx)) = (array_of(self.turn, &args[0]), &args[1])
                    && let Some(mask) = self.turn.mask_bounds.get(idx)
                {
                    self.plan
                        .entry
                        .push(Cond::le(Poly::constant(0), mask.clone()));
                    self.plan
                        .entry
                        .push(Cond::lt(mask.clone(), Poly::atom(Atom::Size(arr))));
                    self.plan.masked_arrays.insert((arr, *idx));
                    self.tests += 1;
                }
                true
            }
            Stmt::Let {
                value:
                    Value::Builtin {
                        op: Builtin::BytesGetOr,
                        args,
                    },
                ..
            } => {
                if let Some(b) = bytes_of(self.turn, &args[0]) {
                    if let Operand::Var(idx) = &args[1]
                        && let Some(mask) = self.turn.mask_bounds.get(idx)
                    {
                        self.plan
                            .entry
                            .push(Cond::le(Poly::constant(0), mask.clone()));
                        self.plan
                            .entry
                            .push(Cond::lt(mask.clone(), Poly::atom(Atom::Size(b))));
                        self.plan.masked_arrays.insert((b, *idx));
                        self.tests += 1;
                    } else if let Some(at) = poly_of(self.turn, &args[1])
                        && at
                            .split_counter()
                            .is_some_and(|(slope, _)| slope == Poly::constant(1))
                    {
                        self.plan.place(b, &at);
                        self.tests += 1;
                    }
                }
                true
            }
            Stmt::Let { .. } => true,
            Stmt::If {
                cond, then, else_, ..
            } => {
                let (then, else_) = (*then, *else_);
                if let Operand::Var(cv) = cond
                    && only_defects(f, else_)
                    && let Some(&(arr, idx)) = self.turn.masked_conds.get(cv)
                    && let Some(mask) = self.turn.mask_bounds.get(&idx)
                {
                    self.plan
                        .entry
                        .push(Cond::le(Poly::constant(0), mask.clone()));
                    self.plan
                        .entry
                        .push(Cond::lt(mask.clone(), Poly::atom(Atom::Size(arr))));
                    self.plan.known_true_vars.insert(*cv);
                    self.tests += 1;
                    self.always_seq(then, in_place);
                    return !may_leave(f, then);
                }
                let c = cond_of(self.turn, cond);
                let (c, side) = if only_defects(f, else_) {
                    (c, then)
                } else if only_defects(f, then) {
                    (c.not(), else_)
                } else {
                    return !may_leave(f, then) && !may_leave(f, else_);
                };
                for c in c.conjuncts() {
                    if let Cond::Lt(at, size) = &c
                        && let Some(a) = size.as_size()
                    {
                        self.tests += 1;
                        self.plan.place(a, at);
                    }
                }
                self.always_seq(side, in_place);
                !may_leave(f, side)
            }
            _ => false,
        }
    }
}

/// Whether the new loop can write the array of the slot without asking who holds it.
///
/// Before its first turn it takes the array for itself ([`RuntimeOp::ArrayOwn`](crate::ir::RuntimeOp::ArrayOwn)); from then on nothing else may come to hold it, and nothing may
/// look at an old state of it. So in a turn, on every way through it:
///
/// - the array is only read, measured, written and handed on: it is put into nothing;
/// - after a write only the new name is used, since the old one names the same memory;
/// - the turn ends by handing on the last name.
///
/// And every way out of the turn other than a defect has written it. The loop would have copied an
/// array that something else holds at that write; taking it before the loop then costs no copy
/// that was not made before.
pub(super) fn written_in_place(f: &Function, turn: &Turn, slot: usize) -> bool {
    let first = Names {
        current: vec![turn.start.vars[slot]],
        written: false,
    };
    let names = NameCheck { f, turn, slot };
    let mut now = first;
    for &s in &turn.way.stmts {
        match names.stmt(s, now) {
            Ok(Some(next)) => now = next,
            _ => return false,
        }
    }
    names.seq(turn.way.region, now, true).is_ok()
}

/// The variables that hold the present state of the array, and whether the turn has written it.
#[derive(Clone, Debug, PartialEq)]
struct Names {
    current: Vec<VarId>,
    written: bool,
}

/// The array is used in a way that the new loop could not follow.
struct Misused;

struct NameCheck<'a> {
    f: &'a Function,
    turn: &'a Turn,
    slot: usize,
}

impl NameCheck<'_> {
    fn is_name(&self, o: &Operand) -> bool {
        matches!(o, Operand::Var(v) if self
            .turn
            .infos
            .get(v)
            .is_some_and(|i| i.sym == Sym::Array(ArrayId::Carried(self.slot))))
    }

    fn is_current(&self, o: &Operand, now: &Names) -> bool {
        matches!(o, Operand::Var(v) if now.current.contains(v))
    }

    /// The state after the statement, or `None` if control does not come back from it.
    fn stmt(&self, id: StmtId, mut now: Names) -> Result<Option<Names>, Misused> {
        match &self.f.stmts[id] {
            Stmt::Let { dst, value, .. } => {
                let args: &[Operand] = match value {
                    Value::Builtin { args, .. } => args,
                    _ => &[],
                };
                let mut names = 0;
                value.for_each_var(|v| names += usize::from(self.is_name(&Operand::Var(v))));
                if names == 0 {
                    return Ok(Some(now));
                }
                // The array is the first argument, and only that.
                if names > 1 || !args.first().is_some_and(|a| self.is_current(a, &now)) {
                    return Err(Misused);
                }
                match value {
                    Value::Builtin {
                        op:
                            Builtin::ArrayLoadUnchecked
                            | Builtin::ArrayGetOr
                            | Builtin::ArrayGet
                            | Builtin::ArraySize,
                        ..
                    } => {}
                    Value::Builtin {
                        op: Builtin::ArraySet | Builtin::ArrayStoreUnchecked,
                        ..
                    } => {
                        now = Names {
                            current: dst.iter().copied().collect(),
                            written: true,
                        }
                    }
                    _ => return Err(Misused),
                }
                Ok(Some(now))
            }
            Stmt::If {
                dst, then, else_, ..
            } => {
                let a = self.seq(*then, now.clone(), false)?;
                let b = self.seq(*else_, now.clone(), false)?;
                Ok(match (a, b) {
                    (None, None) => None,
                    (Some(x), None) | (None, Some(x)) => Some(self.back(*dst, x, &now)),
                    (Some((x, v)), Some((y, w))) => {
                        let written = x.written && y.written;
                        let (x, y) = (self.back(*dst, (x, v), &now), self.back(*dst, (y, w), &now));
                        Some(Names {
                            current: x
                                .current
                                .into_iter()
                                .filter(|v| y.current.contains(v))
                                .collect(),
                            written,
                        })
                    }
                })
            }
            _ => Err(Misused),
        }
    }

    /// The state after an `if` one side of which came back with this state and value.
    fn back(
        &self,
        dst: Option<VarId>,
        (end, value): (Names, Option<Operand>),
        before: &Names,
    ) -> Names {
        // The names given in the side are out of scope after it; the ones from before it are still
        // good if it did not write.
        let mut current: Vec<_> = end
            .current
            .iter()
            .copied()
            .filter(|v| before.current.contains(v))
            .collect();
        if let (Some(d), Some(v)) = (dst, &value)
            && self.is_current(v, &end)
        {
            current.push(d);
        }
        Names {
            current,
            written: end.written,
        }
    }

    /// The state and the value that the sequence comes back with. `outermost` for the region, whose
    /// `yield` leaves the loop.
    fn seq(
        &self,
        id: SeqId,
        mut now: Names,
        outermost: bool,
    ) -> Result<Option<(Names, Option<Operand>)>, Misused> {
        let seq = &self.f.seqs[id];
        for &s in &seq.stmts {
            match self.stmt(s, now)? {
                Some(next) => now = next,
                None => return Ok(None),
            }
        }
        let good = |o: &Operand| !self.is_name(o) || self.is_current(o, &now);
        match &seq.term {
            Term::Yield(v) if !outermost => {
                if !v.iter().all(good) {
                    return Err(Misused);
                }
                Ok(Some((now, v.clone())))
            }
            Term::Recur(args) => {
                let handed = args.iter().enumerate().all(|(slot, a)| {
                    if slot == self.slot {
                        self.is_current(a, &now)
                    } else {
                        !self.is_name(a)
                    }
                });
                if handed && now.written {
                    Ok(None)
                } else {
                    Err(Misused)
                }
            }
            Term::Yield(_) | Term::Return(_) | Term::Break { .. } => {
                if now.written && seq.term.operands().iter().all(good) {
                    Ok(None)
                } else {
                    Err(Misused)
                }
            }
            Term::Fail(v) => {
                if now.written && good(v) {
                    Ok(None)
                } else {
                    Err(Misused)
                }
            }
            Term::Defect(..) | Term::Unwind | Term::Unreachable => Ok(None),
        }
    }
}

/// Whether the loop hands on the array of the slot.
pub(super) fn hands_on(turn: &Turn, slot: usize) -> bool {
    turn.roles[slot] == Role::Carried
        && turn
            .infos
            .get(&turn.start.vars[slot])
            .is_some_and(|i| i.sym == Sym::Array(ArrayId::Carried(slot)))
}
