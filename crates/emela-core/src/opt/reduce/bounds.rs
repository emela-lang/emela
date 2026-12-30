//! Bounds-check elimination on a fused `Array.get`.
//!
//! The Option fusion turns `match Array.get(a, i) { Some(x) -> …; None -> … }` into a bounds test
//! that guards the load (`super::super::option`, law `array_get_match`):
//!
//! ```text
//! if (i >= 0) && (i < Array.size(a)) {
//!   let x = ArrayLoadUnchecked(a, i)
//!   …
//! } else {
//!   …
//! }
//! ```
//!
//! When the index is provably in `0 .. Array.size(a)`, the test is redundant: this rule replaces
//! the `if` by its then branch, the load, and the check is gone.
//!
//! # What survives the other passes
//!
//! The loop unswitch ([`crate::opt::r#loop`]) moves a bounds test out of a loop only when the array
//! and the index are invariant in the loop. A test whose index is the loop counter cannot leave the
//! loop. The range fusion builds exactly that shape for a fold over a range, and the default
//! pipeline leaves the test in the loop:
//!
//! ```text
//! let a: Array[Int] = Array.from_list([10, 20, 30])
//! loop(i: Int = 0, acc: Int = 0) {
//!   if i < 3 {
//!     recur(i + 1, acc + if (i >= 0) && (i < Array.size(a)) {
//!       let x = ArrayLoadUnchecked(a, i)
//!       x
//!     } else {
//!       0
//!     })
//!   } else {
//!     acc
//!   }
//! }
//! ```
//!
//! `i` is in `0 ..= 2` inside the guard and `a` has three elements, so the inner test always
//! holds. The unswitch cannot remove it (the index changes each iteration) and the Option fusion
//! has already done its part. That is this rule's residual case. The straight-line case is the same
//! shape with a literal index: `match Array.get(Array.from_list([10, 20, 30]), 1) { … }` leaves a
//! test the constant folder cannot settle, because `Array.size` is not a constant it folds.
//!
//! # Contract
//!
//! ```text
//! Rule ID: reduce.bounds
//! Theory: interval analysis (B5) on the index and a statically known array length
//! Equation: if (i >= 0) && (i < Array.size(a)) { let x = ArrayLoadUnchecked(a, i); e } else { d }
//!           → let x = ArrayLoadUnchecked(a, i); e      when [lo, hi](i) ⊆ [0, len(a))
//! Preconditions: the test is the bounds test the Option fusion builds for one array and one
//!                index, the index is a variable or a scalar literal, and the then branch begins
//!                with the matching `ArrayLoadUnchecked`. The interval of the index, from the
//!                ranges of the enclosing loop's induction variable and of the `let` bindings on
//!                the path, is a subset of `0 .. len(a)`. `len(a)` is known because `a` is bound,
//!                possibly through copies, to `Array.from_list` of a list literal without a tail,
//!                or to `ArrayMapRange(lo, hi, f)` with constant `lo` and `hi`.
//! Postconditions: the test and its else branch are gone; the load and the then branch stay in
//!                 place. The value of the expression is the then branch's value.
//! Preserves: evaluation order, effects, failures, suspension points, and the order and count of
//!            the releases of `with`. The removed condition is a comparison, an `Array.size` and a
//!            conjunction of pure operations, so it has no effect and no defect to lose: it was
//!            evaluated before the then branch and only reads values the load also uses. The else
//!            branch did not run on an index the interval proves is in bounds. No drop point moves.
//! Deopt: an index whose interval is `Top` or `Bottom` (an `Unknown` answer, a parameter, a value
//!        the transfer does not model), whose lower bound is below 0, or whose upper bound is
//!        `len(a)` or above; an array whose length is not known from its binding (`Array.size` of
//!        a parameter, a `let`-bound array produced by anything but the two shapes above, an array
//!        a loop carries); a test the `ArrayGetOr` fusion built, which has no unchecked form that
//!        keeps its default argument's evaluation.
//! Budget: none: the rule only removes expressions.
//! Measures: [`crate::opt::Stats::bounds`]; the array loops whose index is a loop counter over a
//!           known number of iterations and whose array is built from a literal list or a
//!           constant `ArrayMapRange`.
//! ```
//!
//! # Why the interval comes from the path, not from [`ranges::FnRanges::ranges`]
//!
//! [`ranges::FnRanges::ranges`] is the hull of every interval the analysis recorded for a local,
//! including
//! the narrowed intervals of branch conditions on both sides. A local narrowed to `[0, 1]` under
//! one guard and to `[2, 3]` under its negation has the hull `[0, 3]`, which is not what a consumer
//! needs at a `let` binding outside the branch. This rule therefore walks the function with its own
//! environment: a `let` binds the interval of its value, an `if` narrows a copy of the environment
//! for each branch, and an enclosing loop binds its induction variable to the interval its trip
//! count proves. The transfer itself is B5's ([`ranges::of_expr`]).
//!
//! # Why the loop variable's interval covers the exit value
//!
//! [`Induction::iterations`] counts the back edges the guard allows. The loop body still runs once
//! with the counter at the value that fails the guard, so the interval bound from the induction is
//! `init ..= init + iterations * step`, not `init ..= init + (iterations - 1) * step`. A body that
//! reads the counter only inside the guard's then branch narrows it back to the smaller interval;
//! a body that reads it in the else branch keeps the wider one and deopts.
//!
//! A loop nested in another is visited once per round of the outer loop's fixed point. The
//! analysis publishes only the entry from the last visit, whose environment is that fixed point; a
//! variable it cannot bound there has no entry. This rule therefore reads Top rather than an
//! interval from an early round that is narrower than the values the program can reach.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::intrinsics::Builtin;
use crate::ir::{BinOp, Expr, FnId, Lit, Local, Module, OpTy};

use super::super::RuleStats;
use super::super::analysis::Fact;
use super::super::analysis::ranges::{self, Env, Induction, Interval};

/// Removes the bounds test of a fused `Array.get` when the index is provably in the array.
///
/// See the module documentation for the contract.
pub(in crate::opt) fn bounds(m: &mut Module) -> RuleStats {
    let mut applied = 0;
    let mut deopt = 0;
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    for id in ids {
        // The lengths of the array locals and the induction variables are facts about the body as
        // it is now. The pass only removes `if`s, so the lengths stay the same while it walks.
        let (lengths, inductions) = {
            let body = &m.functions[id].body;
            let bindings = bindings_of(body);
            let mut lengths = FxHashMap::default();
            let mut constants = FxHashMap::default();
            let mut visiting = FxHashSet::default();
            // Constants first: an `ArrayMapRange`'s length is read from its `lo` and `hi`, which
            // the range fusion binds to fresh locals.
            for &var in bindings.keys() {
                local_constant(m, &bindings, &mut constants, &mut visiting, var);
            }
            for &var in bindings.keys() {
                local_length(m, &bindings, &mut lengths, &constants, &mut visiting, var);
            }
            let inductions = match ranges::inductions(m, id) {
                Fact::Known(inductions) => inductions,
                Fact::Unknown => Vec::new(),
            };
            (lengths, inductions)
        };
        let mut body = std::mem::replace(&mut m.functions[id].body, Expr::Lit(Lit::Unit));
        let context = Context {
            m,
            lengths: &lengths,
            inductions: &inductions,
        };
        let mut env = Env::new();
        for &param in &m.functions[id].params {
            env.set(param, Interval::Top);
        }
        let mut sym = SymEnv::default();
        context.explore(&mut body, &mut env, &mut sym, &mut applied, &mut deopt);
        m.functions[id].body = body;
    }
    RuleStats { applied, deopt }
}

/// Path-sensitive symbolic size facts: which locals hold `Array.size(a)` and which indices are
/// already proved strictly less than `Array.size(a)`.
#[derive(Clone, Default)]
struct SymEnv {
    size_of: FxHashMap<Local, Local>,
    lt_size: FxHashSet<(Local, Local)>,
    lit_lt_size: FxHashSet<(i32, Local)>,
}

impl SymEnv {
    fn array_of_size(&self, e: &Expr) -> Option<Local> {
        match e {
            Expr::Builtin {
                op: Builtin::ArraySize,
                args,
                ..
            } => match args.as_slice() {
                [Expr::Var(arr)] => Some(*arr),
                _ => None,
            },
            Expr::Var(v) => self.size_of.get(v).copied(),
            _ => None,
        }
    }

    fn record_lt(&mut self, idx: &Expr, arr: Local) {
        match idx {
            Expr::Var(v) => {
                self.lt_size.insert((*v, arr));
            }
            Expr::Lit(Lit::Int(k)) => {
                self.lit_lt_size.insert((*k, arr));
            }
            _ => {}
        }
    }

    fn is_lt_size(&self, idx: &Expr, arr: Local) -> bool {
        match idx {
            Expr::Var(v) => self.lt_size.contains(&(*v, arr)),
            Expr::Lit(Lit::Int(k)) => self.lit_lt_size.contains(&(*k, arr)),
            _ => false,
        }
    }

    fn record_let(&mut self, var: Local, value: &Expr) {
        if let Some(arr) = self.array_of_size(value) {
            self.size_of.insert(var, arr);
        }
        if let Expr::Var(src) = value {
            let extra: Vec<Local> = self
                .lt_size
                .iter()
                .filter_map(|&(v, a)| (v == *src).then_some(a))
                .collect();
            for arr in extra {
                self.lt_size.insert((var, arr));
            }
        }
    }

    fn narrow(&mut self, cond: &Expr, truth: bool) {
        match cond {
            Expr::Binary {
                op: BinOp::And,
                ty: OpTy::Bool,
                lhs,
                rhs,
            } if truth => {
                self.narrow(lhs, true);
                self.narrow(rhs, true);
            }
            Expr::Binary {
                op,
                ty: OpTy::Int,
                lhs,
                rhs,
            } => {
                let op = if truth { *op } else { negate(*op) };
                match op {
                    BinOp::Lt => {
                        if let Some(arr) = self.array_of_size(rhs) {
                            self.record_lt(lhs, arr);
                        }
                    }
                    BinOp::Gt => {
                        if let Some(arr) = self.array_of_size(lhs) {
                            self.record_lt(rhs, arr);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

/// The facts one function's walk needs.
struct Context<'a> {
    m: &'a Module,
    /// The length of every array local the walk could prove, from its binding.
    lengths: &'a FxHashMap<Local, usize>,
    /// The induction variables of the function, from [`ranges::inductions`].
    inductions: &'a [Induction],
}

impl Context<'_> {
    /// Walks `e` with `env`, rewrites the sites it can prove, and counts both.
    fn explore(
        &self,
        e: &mut Expr,
        env: &mut Env,
        sym: &mut SymEnv,
        applied: &mut u32,
        deopt: &mut u32,
    ) {
        match e {
            Expr::Let { .. } => {
                // Walk linear `Let` chains iteratively so deeply nested blocks (e.g. generated
                // test tables) use O(1) stack frames and one `Env`/`SymEnv` snapshot instead of
                // O(depth) stack frames and O(depth^2) clones.
                let base = env.clone();
                let base_sym = sym.clone();
                let mut cur = e;
                while let Expr::Let { var, value, body } = cur {
                    self.explore(value, env, sym, applied, deopt);
                    let interval = ranges::of_expr(self.m, value, env);
                    env.set(*var, interval);
                    sym.record_let(*var, value);
                    cur = body;
                }
                self.explore(cur, env, sym, applied, deopt);
                *env = base;
                *sym = base_sym;
            }
            Expr::If { .. } => {
                if self.rewrite_if(e, env, sym, applied, deopt) {
                    return;
                }
                let Expr::If { cond, then, else_ } = e else {
                    unreachable!("the match is on an `if`")
                };
                self.explore(cond, env, sym, applied, deopt);
                let base = env.clone();
                let base_sym = sym.clone();
                self.narrow(cond, true, env, sym);
                sym.narrow(cond, true);
                self.explore(then, env, sym, applied, deopt);
                *env = base.clone();
                *sym = base_sym.clone();
                self.narrow(cond, false, env, sym);
                sym.narrow(cond, false);
                self.explore(else_, env, sym, applied, deopt);
                *env = base;
                *sym = base_sym;
            }
            Expr::Match { scrutinee, arms } => {
                let base = env.clone();
                let base_sym = sym.clone();
                self.explore(scrutinee, env, sym, applied, deopt);
                for arm in arms {
                    *env = base.clone();
                    *sym = base_sym.clone();
                    self.bind_pattern(&arm.pat, env);
                    if let Some(guard) = &mut arm.guard {
                        self.explore(guard, env, sym, applied, deopt);
                    }
                    self.explore(&mut arm.body, env, sym, applied, deopt);
                }
                *env = base;
                *sym = base_sym;
            }
            Expr::Escape { body, arms } => {
                let base = env.clone();
                let base_sym = sym.clone();
                self.explore(body, env, sym, applied, deopt);
                for arm in arms {
                    *env = base.clone();
                    *sym = base_sym.clone();
                    self.bind_pattern(&arm.pat, env);
                    if let Some(guard) = &mut arm.guard {
                        self.explore(guard, env, sym, applied, deopt);
                    }
                    self.explore(&mut arm.body, env, sym, applied, deopt);
                }
                *env = base;
                *sym = base_sym;
            }
            Expr::Loop { vars, inits, body } => {
                let base = env.clone();
                let base_sym = sym.clone();
                for init in inits.iter_mut() {
                    self.explore(init, env, sym, applied, deopt);
                }
                let init_intervals: Vec<Interval> = inits
                    .iter()
                    .map(|init| ranges::of_expr(self.m, init, env))
                    .collect();
                for (slot, &var) in vars.iter().enumerate() {
                    let mut iv = self.loop_interval(var);
                    if matches!(iv, Interval::Top)
                        && self.m.locals[var].ty == crate::ir::TypeId::INT
                        && init_intervals[slot].lo().is_some_and(|lo| lo >= 0)
                        && is_nonneg_unit_step_loop_var(var, slot, body)
                    {
                        iv = Interval::range(0, i32::MAX as i128);
                    }
                    env.set(var, iv);
                }
                self.explore(body, env, sym, applied, deopt);
                *env = base;
                *sym = base_sym;
            }
            Expr::Lambda { params, body, .. } => {
                let base = env.clone();
                let base_sym = sym.clone();
                for &param in params.iter() {
                    env.set(param, Interval::Top);
                }
                self.explore(body, env, sym, applied, deopt);
                *env = base;
                *sym = base_sym;
            }
            Expr::With { binds, body } => {
                let base = env.clone();
                let base_sym = sym.clone();
                for bind in binds {
                    self.explore(&mut bind.value, env, sym, applied, deopt);
                    let interval = ranges::of_expr(self.m, &bind.value, env);
                    env.set(bind.var, interval);
                    sym.record_let(bind.var, &bind.value);
                    if let Some(release) = &mut bind.release {
                        self.explore(&mut release.body, env, sym, applied, deopt);
                    }
                }
                self.explore(body, env, sym, applied, deopt);
                *env = base;
                *sym = base_sym;
            }
            // No other constructor binds a local. Its children are evaluated with the current
            // environment, and a child that does not bind cannot narrow what its siblings see.
            _ => crate::tail::for_each_child_mut(e, &mut |child| {
                self.explore(child, env, sym, applied, deopt);
            }),
        }
    }

    /// Rewrites the `if` at `e` when it is a provable bounds test, and returns whether it did.
    ///
    /// On a deopt the site is counted here and `e` is left for the caller to walk normally.
    fn rewrite_if(
        &self,
        e: &mut Expr,
        env: &mut Env,
        sym: &mut SymEnv,
        applied: &mut u32,
        deopt: &mut u32,
    ) -> bool {
        // The proof only borrows the expression; the condition is copied before the `if` is
        // replaced, so the replacement does not hold a borrow of what it overwrites.
        let (index, array, cond) = {
            let Expr::If { cond, then, .. } = &*e else {
                return false;
            };
            let Some((index, array)) = checked_test(cond, then) else {
                return false;
            };
            (index, array, (**cond).clone())
        };
        let interval = ranges::of_expr(self.m, &index, env);
        let const_provable = self
            .length(array)
            .is_some_and(|len| in_bounds(interval, len));
        let sym_provable = interval.lo().is_some_and(|lo| lo >= 0) && sym.is_lt_size(&index, array);
        if !const_provable && !sym_provable {
            *deopt += 1;
            return false;
        }
        let Expr::If { then, .. } = std::mem::replace(e, Expr::Lit(Lit::Unit)) else {
            unreachable!("the caller matched an `if`")
        };
        *e = *then;
        *applied += 1;
        // The then branch runs only under the condition, so its nested sites may use its
        // narrowing. The narrowing is not needed for the proof of this site.
        let base = env.clone();
        let base_sym = sym.clone();
        self.narrow(&cond, true, env, sym);
        sym.narrow(&cond, true);
        self.explore(e, env, sym, applied, deopt);
        *env = base;
        *sym = base_sym;
        true
    }

    /// The known length of the array a bounds test reads, or `None`.
    fn length(&self, array: Local) -> Option<usize> {
        self.lengths.get(&array).copied()
    }

    /// The interval of a loop variable over the whole body of its loop, from its induction
    /// entries.
    ///
    /// `Top` when the loop has no recognised induction variable, or no fixed trip count. See the
    /// module documentation for why the interval includes the value that fails the guard.
    ///
    /// [`ranges`] keeps only the entry from the last visit of a loop, so a nested loop's earlier
    /// rounds are not present. The join below is a defensive union: the current analysis publishes
    /// at most one entry per variable, and an entry without a trip count makes the variable Top.
    fn loop_interval(&self, var: Local) -> Interval {
        let mut interval = Interval::Bottom;
        let mut found = false;
        for induction in self.inductions.iter().filter(|i| i.var == var) {
            found = true;
            let Some(entry) = entry_interval(induction) else {
                return Interval::Top;
            };
            interval = interval.join(entry);
        }
        if found { interval } else { Interval::Top }
    }

    /// Binds the locals a pattern binds. Their intervals are `Top`: a field or element of a value
    /// the analysis does not split is not bounded by the scrutinee's interval.
    fn bind_pattern(&self, pat: &crate::ir::Pat, env: &mut Env) {
        use crate::ir::Pat;
        match pat {
            Pat::Wild | Pat::Lit(_) => {}
            Pat::Bind(local) => env.set(*local, Interval::Top),
            Pat::Ctor { fields, .. } | Pat::Tuple(fields) => {
                for field in fields {
                    self.bind_pattern(field, env);
                }
            }
            Pat::List { elems, rest } => {
                for elem in elems {
                    self.bind_pattern(elem, env);
                }
                if let Some(rest) = rest {
                    self.bind_pattern(rest, env);
                }
            }
        }
    }

    /// Narrows `env` with the comparison `cond` for the branch where it is `truth`.
    ///
    /// This is the consumer's copy of the narrowing [`ranges`] does for an `if`: only a comparison
    /// on `Int` or `Int64`, only an operand that is a plain variable, and only when the other
    /// operand has a bound. A narrowing that is not provable does nothing.
    fn narrow(&self, cond: &Expr, truth: bool, env: &mut Env, sym: &SymEnv) {
        let Expr::Binary { op, ty, lhs, rhs } = cond else {
            return;
        };
        if truth && *op == BinOp::And && *ty == OpTy::Bool {
            self.narrow(lhs, true, env, sym);
            self.narrow(rhs, true, env, sym);
            return;
        }
        if !matches!(
            op,
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
        ) {
            return;
        }
        let (type_lo, type_hi) = match ty {
            OpTy::Int => (i32::MIN as i128, i32::MAX as i128),
            OpTy::Int64 => (i64::MIN as i128, i64::MAX as i128),
            OpTy::UInt8
            | OpTy::UInt
            | OpTy::UInt64
            | OpTy::Float
            | OpTy::Bool
            | OpTy::String
            | OpTy::Structural => return,
        };
        let op = if truth { *op } else { negate(*op) };
        let left = ranges::of_expr(self.m, lhs, env);
        let right = ranges::of_expr(self.m, rhs, env);
        // Any `Int` operand is at most `i32::MAX`, so `x < y` (for any `Int` `y`, including
        // `Array.size(a)`) guarantees `x <= i32::MAX - 1`, which in turn proves `x + 1` cannot
        // wrap negative.
        let right_hi = right.hi().or((*ty == OpTy::Int).then_some(type_hi));
        let left_hi = left.hi().or((*ty == OpTy::Int).then_some(type_hi));
        let right_lo = right.lo().or_else(|| sym.array_of_size(rhs).map(|_| 0i128));
        let left_lo = left.lo().or_else(|| sym.array_of_size(lhs).map(|_| 0i128));
        match op {
            BinOp::Lt => {
                narrow_hi(env, lhs, right_hi.map(|v| v - 1), type_lo, type_hi);
                narrow_lo(env, rhs, left_lo.map(|v| v + 1), type_lo, type_hi);
            }
            BinOp::Le => {
                narrow_hi(env, lhs, right_hi, type_lo, type_hi);
                narrow_lo(env, rhs, left_lo, type_lo, type_hi);
            }
            BinOp::Gt => {
                narrow_lo(env, lhs, right_lo.map(|v| v + 1), type_lo, type_hi);
                narrow_hi(env, rhs, left_hi.map(|v| v - 1), type_lo, type_hi);
            }
            BinOp::Ge => {
                narrow_lo(env, lhs, right_lo, type_lo, type_hi);
                narrow_hi(env, rhs, left_hi, type_lo, type_hi);
            }
            BinOp::Eq => {
                narrow_meet(env, lhs, right, type_lo, type_hi);
                narrow_meet(env, rhs, left, type_lo, type_hi);
            }
            BinOp::Ne
            | BinOp::And
            | BinOp::Or
            | BinOp::Add
            | BinOp::Sub
            | BinOp::Mul
            | BinOp::Div
            | BinOp::Rem => {}
        }
    }
}

/// Restricts `e` (a variable) to a largest value of `hi`.
fn narrow_hi(env: &mut Env, e: &Expr, hi: Option<i128>, type_lo: i128, type_hi: i128) {
    let (Expr::Var(local), Some(hi)) = (e, hi) else {
        return;
    };
    let value = env
        .get(*local)
        .meet(Interval::range(type_lo, hi.min(type_hi)));
    env.set(*local, value);
}

/// Restricts `e` (a variable) to a smallest value of `lo`.
fn narrow_lo(env: &mut Env, e: &Expr, lo: Option<i128>, type_lo: i128, type_hi: i128) {
    let (Expr::Var(local), Some(lo)) = (e, lo) else {
        return;
    };
    let value = env
        .get(*local)
        .meet(Interval::range(lo.max(type_lo), type_hi));
    env.set(*local, value);
}

/// Restricts `e` (a variable) to the intersection with `with`.
fn narrow_meet(env: &mut Env, e: &Expr, with: Interval, type_lo: i128, type_hi: i128) {
    let Expr::Var(local) = e else {
        return;
    };
    let value = env
        .get(*local)
        .meet(with)
        .meet(Interval::range(type_lo, type_hi));
    env.set(*local, value);
}

/// The comparison that holds when `op` does not.
fn negate(op: BinOp) -> BinOp {
    match op {
        BinOp::Lt => BinOp::Ge,
        BinOp::Le => BinOp::Gt,
        BinOp::Gt => BinOp::Le,
        BinOp::Ge => BinOp::Lt,
        BinOp::Eq => BinOp::Ne,
        BinOp::Ne => BinOp::Eq,
        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem | BinOp::And | BinOp::Or => {
            op
        }
    }
}

/// The interval an induction entry covers over the loop body, or `None` when it proves no bound.
///
/// The body runs with the counter at `init` and after every back edge; `iterations` counts the
/// back edges the guard allows, so the last value is `init + iterations * step`.
fn entry_interval(induction: &Induction) -> Option<Interval> {
    let iterations = induction.iterations?;
    let start = induction.init.as_point()?;
    let delta = i128::from(iterations).checked_mul(induction.step)?;
    let end = start.checked_add(delta)?;
    Some(Interval::range(start.min(end), start.max(end)))
}

/// Whether `interval` is a bounded range inside `0 .. len`.
fn in_bounds(interval: Interval, len: usize) -> bool {
    match interval {
        Interval::Range { lo, hi } => lo >= 0 && hi < len as i128,
        Interval::Bottom | Interval::Top => false,
    }
}

/// The `(index, array)` of a checked access, when `cond` and `then` are the shape the Option
/// fusion builds.
///
/// The condition must be exactly `(i >= 0) && (i < Array.size(a))`, and the then branch must start
/// with `let x = ArrayLoadUnchecked(a, i)` for the same `a` and `i`. `a` is a variable: the length
/// lookup is per local.
fn checked_test(cond: &Expr, then: &Expr) -> Option<(Expr, Local)> {
    let Expr::Binary {
        op: BinOp::And,
        ty: OpTy::Bool,
        lhs,
        rhs,
    } = cond
    else {
        return None;
    };
    let Expr::Binary {
        op: BinOp::Ge,
        ty: OpTy::Int,
        lhs: lower,
        rhs: zero,
    } = &**lhs
    else {
        return None;
    };
    let Expr::Lit(Lit::Int(0)) = &**zero else {
        return None;
    };
    let Expr::Binary {
        op: BinOp::Lt,
        ty: OpTy::Int,
        lhs: upper,
        rhs: size,
    } = &**rhs
    else {
        return None;
    };
    if upper != lower {
        return None;
    }
    // The index of the fused test is a variable the fusion bound (a copy ζ may have replaced by
    // another variable or a scalar literal). Requiring that shape keeps the dropped condition
    // free of effects and defects: only the comparison, the conjunction and the length read go.
    if !matches!(&**upper, Expr::Var(_) | Expr::Lit(_)) {
        return None;
    }
    let Expr::Builtin {
        op: Builtin::ArraySize,
        args: size_args,
        ..
    } = &**size
    else {
        return None;
    };
    let [Expr::Var(array)] = &size_args[..] else {
        return None;
    };
    let Expr::Let { value, .. } = then else {
        return None;
    };
    let Expr::Builtin {
        op: Builtin::ArrayLoadUnchecked,
        args: load_args,
        ..
    } = &**value
    else {
        return None;
    };
    let [Expr::Var(load_array), load_index] = &load_args[..] else {
        return None;
    };
    if load_array != array || *load_index != **upper {
        return None;
    }
    Some(((**upper).clone(), *array))
}

/// The `let` bindings of a function body, by the local they bind. A local is bound at most once in
/// a module, so the map has one value per key.
fn bindings_of(e: &Expr) -> FxHashMap<Local, &Expr> {
    let mut bindings = FxHashMap::default();
    collect_bindings(e, &mut bindings);
    bindings
}

/// Collects the `let` bindings in `e` into `bindings`.
fn collect_bindings<'a>(e: &'a Expr, bindings: &mut FxHashMap<Local, &'a Expr>) {
    if let Expr::Let { var, value, .. } = e {
        bindings.insert(*var, value);
    }
    e.for_each_child(&mut |child| collect_bindings(child, bindings));
}

/// The length of the array `var` is bound to, through copies, or `None`.
fn local_length(
    m: &Module,
    bindings: &FxHashMap<Local, &Expr>,
    lengths: &mut FxHashMap<Local, usize>,
    constants: &FxHashMap<Local, i128>,
    visiting: &mut FxHashSet<Local>,
    var: Local,
) -> Option<usize> {
    if let Some(&len) = lengths.get(&var) {
        return Some(len);
    }
    if !visiting.insert(var) {
        // A cycle of copies: no binding produces an array.
        return None;
    }
    let value = bindings.get(&var).copied();
    let length =
        value.and_then(|value| expr_length(m, bindings, lengths, constants, visiting, value));
    visiting.remove(&var);
    if let Some(len) = length {
        lengths.insert(var, len);
    }
    length
}

/// The constant value of the array's `lo` or `hi`, through copies, or `None`.
fn local_constant(
    m: &Module,
    bindings: &FxHashMap<Local, &Expr>,
    constants: &mut FxHashMap<Local, i128>,
    visiting: &mut FxHashSet<Local>,
    var: Local,
) -> Option<i128> {
    if let Some(&value) = constants.get(&var) {
        return Some(value);
    }
    if !visiting.insert(var) {
        return None;
    }
    let value = bindings.get(&var).copied();
    let constant = value.and_then(|value| match value {
        Expr::Var(inner) => local_constant(m, bindings, constants, visiting, *inner),
        other => ranges::of_expr(m, other, &Env::new()).as_point(),
    });
    visiting.remove(&var);
    if let Some(value) = constant {
        constants.insert(var, value);
    }
    constant
}

/// The length of the array an expression makes, when its shape gives it.
///
/// Only the two shapes whose element count is written in the expression: `Array.from_list` of a
/// list literal without a tail, and `ArrayMapRange(lo, hi, f)` with constant bounds (its length is
/// `max(0, hi - lo)`).
fn expr_length(
    m: &Module,
    bindings: &FxHashMap<Local, &Expr>,
    lengths: &mut FxHashMap<Local, usize>,
    constants: &FxHashMap<Local, i128>,
    visiting: &mut FxHashSet<Local>,
    e: &Expr,
) -> Option<usize> {
    match e {
        Expr::Var(var) => local_length(m, bindings, lengths, constants, visiting, *var),
        Expr::Builtin {
            op: Builtin::ArrayFromList,
            args,
            ..
        } => match &args[..] {
            [
                Expr::List {
                    elems, tail: None, ..
                },
            ] => Some(elems.len()),
            _ => None,
        },
        Expr::Builtin {
            op: Builtin::ArrayMapRange,
            args,
            ..
        } => {
            let lo = constant_of(m, constants, args.first()?)?;
            let hi = constant_of(m, constants, args.get(1)?)?;
            let len = hi.checked_sub(lo)?;
            if len <= 0 {
                Some(0)
            } else {
                usize::try_from(len).ok()
            }
        }
        _ => None,
    }
}

/// The constant value of `e`, when its `let` bindings resolve it, or B5's point interval.
fn constant_of(m: &Module, constants: &FxHashMap<Local, i128>, e: &Expr) -> Option<i128> {
    match e {
        Expr::Var(var) => constants.get(var).copied(),
        other => ranges::of_expr(m, other, &Env::new()).as_point(),
    }
}

/// Proves that an `Int` loop variable `var` starting at `>= 0` never wraps negative: every `Recur`
/// of the loop either keeps `var` unchanged or updates it to `var + 1` under a guard that proves
/// `var < some_int` (hence `var <= i32::MAX - 1`, so `var + 1` cannot overflow).
fn is_nonneg_unit_step_loop_var(var: Local, slot: usize, body: &Expr) -> bool {
    let mut step_locals = FxHashSet::default();
    let mut saw_recur = false;
    let ok = check_nonneg_recurs(var, slot, body, false, &mut step_locals, &mut saw_recur);
    ok && saw_recur
}

fn is_var_plus_one(e: &Expr, var: Local, step_locals: &FxHashSet<Local>) -> bool {
    match e {
        Expr::Var(v) => step_locals.contains(v),
        Expr::Binary {
            op: BinOp::Add,
            ty: OpTy::Int,
            lhs,
            rhs,
        } => {
            matches!((&**lhs, &**rhs), (Expr::Var(v), Expr::Lit(Lit::Int(1))) if *v == var)
                || matches!((&**lhs, &**rhs), (Expr::Lit(Lit::Int(1)), Expr::Var(v)) if *v == var)
        }
        _ => false,
    }
}

fn cond_proves_lt_max(cond: &Expr, truth: bool, var: Local) -> bool {
    match cond {
        Expr::Binary {
            op: BinOp::And,
            ty: OpTy::Bool,
            lhs,
            rhs,
        } if truth => cond_proves_lt_max(lhs, true, var) || cond_proves_lt_max(rhs, true, var),
        Expr::Binary {
            op,
            ty: OpTy::Int,
            lhs,
            rhs,
        } => {
            let op = if truth { *op } else { negate(*op) };
            match op {
                BinOp::Lt => matches!(&**lhs, Expr::Var(v) if *v == var),
                BinOp::Gt => matches!(&**rhs, Expr::Var(v) if *v == var),
                _ => false,
            }
        }
        _ => false,
    }
}

fn check_nonneg_recurs(
    var: Local,
    slot: usize,
    e: &Expr,
    lt_max: bool,
    step_locals: &mut FxHashSet<Local>,
    saw_recur: &mut bool,
) -> bool {
    match e {
        Expr::Loop { .. } | Expr::Lambda { .. } => true,
        Expr::Recur(args) => {
            *saw_recur = true;
            let Some(arg) = args.get(slot) else {
                return false;
            };
            matches!(arg, Expr::Var(v) if *v == var)
                || (lt_max && is_var_plus_one(arg, var, step_locals))
        }
        Expr::Let {
            var: lv,
            value,
            body,
        } => {
            if !check_nonneg_recurs(var, slot, value, lt_max, step_locals, saw_recur) {
                return false;
            }
            let added = is_var_plus_one(value, var, step_locals) && step_locals.insert(*lv);
            let ok = check_nonneg_recurs(var, slot, body, lt_max, step_locals, saw_recur);
            if added {
                step_locals.remove(lv);
            }
            ok
        }
        Expr::If { cond, then, else_ } => {
            if !check_nonneg_recurs(var, slot, cond, lt_max, step_locals, saw_recur) {
                return false;
            }
            let then_lt = lt_max || cond_proves_lt_max(cond, true, var);
            let else_lt = lt_max || cond_proves_lt_max(cond, false, var);
            check_nonneg_recurs(var, slot, then, then_lt, step_locals, saw_recur)
                && check_nonneg_recurs(var, slot, else_, else_lt, step_locals, saw_recur)
        }
        _ => {
            let mut ok = true;
            e.for_each_child(&mut |child| {
                if ok {
                    ok = check_nonneg_recurs(var, slot, child, lt_max, step_locals, saw_recur);
                }
            });
            ok
        }
    }
}

#[cfg(test)]
mod tests {
    use super::bounds;
    use crate::build::*;
    use crate::intrinsics::Builtin;
    use crate::ir::{BinOp, Expr, Module, OpTy, Type, TypeId};
    use crate::verify;

    fn bounds_checked_load(a: crate::ir::Local, i: crate::ir::Local, x: crate::ir::Local) -> Expr {
        Expr::If {
            cond: Box::new(Expr::Binary {
                op: BinOp::And,
                ty: OpTy::Bool,
                lhs: Box::new(Expr::Binary {
                    op: BinOp::Ge,
                    ty: OpTy::Int,
                    lhs: Box::new(Expr::Var(i)),
                    rhs: Box::new(int(0)),
                }),
                rhs: Box::new(Expr::Binary {
                    op: BinOp::Lt,
                    ty: OpTy::Int,
                    lhs: Box::new(Expr::Var(i)),
                    rhs: Box::new(Expr::Builtin {
                        op: Builtin::ArraySize,
                        ty_args: vec![TypeId::INT],
                        args: vec![Expr::Var(a)],
                    }),
                }),
            }),
            then: Box::new(Expr::Let {
                var: x,
                value: Box::new(Expr::Builtin {
                    op: Builtin::ArrayLoadUnchecked,
                    ty_args: vec![TypeId::INT],
                    args: vec![Expr::Var(a), Expr::Var(i)],
                }),
                body: Box::new(Expr::Var(x)),
            }),
            else_: Box::new(int(0)),
        }
    }

    #[test]
    fn eliminates_symbolic_bounds_check_under_size_guard_loop() {
        let mut m = Module::new();
        let f = m.declare("sum_dyn", true);
        let arr_ty = m.types.intern(Type::Array(TypeId::INT));
        let a = m.local("a", arr_ty);
        let n = m.local("n", TypeId::INT);
        let i = m.local("i", TypeId::INT);
        let acc = m.local("acc", TypeId::INT);
        let x = m.local("x", TypeId::INT);

        let body = Expr::Let {
            var: n,
            value: Box::new(Expr::Builtin {
                op: Builtin::ArraySize,
                ty_args: vec![TypeId::INT],
                args: vec![Expr::Var(a)],
            }),
            body: Box::new(Expr::Loop {
                vars: vec![i, acc],
                inits: vec![int(0), int(0)],
                body: Box::new(Expr::If {
                    cond: Box::new(Expr::Binary {
                        op: BinOp::Ge,
                        ty: OpTy::Int,
                        lhs: Box::new(Expr::Var(i)),
                        rhs: Box::new(Expr::Var(n)),
                    }),
                    then: Box::new(Expr::Var(acc)),
                    else_: Box::new(Expr::Recur(vec![
                        Expr::Binary {
                            op: BinOp::Add,
                            ty: OpTy::Int,
                            lhs: Box::new(Expr::Var(i)),
                            rhs: Box::new(int(1)),
                        },
                        Expr::Binary {
                            op: BinOp::Add,
                            ty: OpTy::Int,
                            lhs: Box::new(Expr::Var(acc)),
                            rhs: Box::new(bounds_checked_load(a, i, x)),
                        },
                    ])),
                }),
            }),
        };
        m.define(f, vec![a], TypeId::INT, body);

        assert!(verify(&m).is_ok());
        let stats = bounds(&mut m);
        assert_eq!(stats.applied, 1, "symbolic bounds check should be removed");
        assert!(verify(&m).is_ok());
    }

    #[test]
    fn negative_init_in_symbolic_loop_still_deopts() {
        let mut m = Module::new();
        let f = m.declare("neg_start", true);
        let arr_ty = m.types.intern(Type::Array(TypeId::INT));
        let a = m.local("a", arr_ty);
        let i = m.local("i", TypeId::INT);
        let x = m.local("x", TypeId::INT);

        let body = Expr::Loop {
            vars: vec![i],
            inits: vec![int(-1)],
            body: Box::new(Expr::If {
                cond: Box::new(Expr::Binary {
                    op: BinOp::Ge,
                    ty: OpTy::Int,
                    lhs: Box::new(Expr::Var(i)),
                    rhs: Box::new(Expr::Builtin {
                        op: Builtin::ArraySize,
                        ty_args: vec![TypeId::INT],
                        args: vec![Expr::Var(a)],
                    }),
                }),
                then: Box::new(int(0)),
                else_: Box::new(bounds_checked_load(a, i, x)),
            }),
        };
        m.define(f, vec![a], TypeId::INT, body);

        let stats = bounds(&mut m);
        assert_eq!(stats.applied, 0, "negative start must keep bounds check");
        assert_eq!(stats.deopt, 1);
    }

    /// Regression for PR #1604 review #1: narrowing `n` inside `if n == 3` must not leak into the
    /// `+ n` after the join, so the bounds check on `i = (if n == 3 { 1 } else { 2 }) + n` stays.
    #[test]
    fn bounds_keeps_check_when_param_narrowed_in_one_branch() {
        let mut m = Module::new();
        let f = m.declare("pick", true);
        let n = m.local("n", TypeId::INT);
        let i = m.local("i", TypeId::INT);
        let arr_ty = m.types.intern(Type::Array(TypeId::INT));
        let a = m.local("a", arr_ty);
        let x = m.local("x", TypeId::INT);
        let list_ty = m.types.intern(Type::List(TypeId::INT));
        let elems = (1..=6).map(|k| int(k * 10)).collect();
        let arr_expr = Expr::Builtin {
            op: Builtin::ArrayFromList,
            ty_args: vec![TypeId::INT],
            args: vec![Expr::List {
                elems,
                tail: None,
                elem: TypeId::INT,
            }],
        };
        let _ = list_ty;
        let idx_expr = Expr::Binary {
            op: BinOp::Add,
            ty: OpTy::Int,
            lhs: Box::new(Expr::If {
                cond: Box::new(Expr::Binary {
                    op: BinOp::Eq,
                    ty: OpTy::Int,
                    lhs: Box::new(Expr::Var(n)),
                    rhs: Box::new(int(3)),
                }),
                then: Box::new(int(1)),
                else_: Box::new(int(2)),
            }),
            rhs: Box::new(Expr::Var(n)),
        };
        let body = Expr::Let {
            var: i,
            value: Box::new(idx_expr),
            body: Box::new(Expr::Let {
                var: a,
                value: Box::new(arr_expr),
                body: Box::new(bounds_checked_load(a, i, x)),
            }),
        };
        m.define(f, vec![n], TypeId::INT, body);

        let stats = bounds(&mut m);
        assert_eq!(
            stats.applied, 0,
            "narrowed branch range must not leak across if-join"
        );
        assert_eq!(stats.deopt, 1);
    }

    /// Regression for PR #1604 review #2: `if b || { fail } { 50 } else { 0 }` is NOT Bottom, so
    /// the outer `if` must include `50` in `i`'s interval and keep the bounds check on a 3-element
    /// array.
    #[test]
    fn bounds_keeps_check_when_short_circuit_or_has_failing_rhs() {
        let mut m = Module::new();
        let f = m.declare("pick_or", true);
        let n = m.local("n", TypeId::INT);
        let b = m.local("b", TypeId::BOOL);
        let i = m.local("i", TypeId::INT);
        let arr_ty = m.types.intern(Type::Array(TypeId::INT));
        let a = m.local("a", arr_ty);
        let x = m.local("x", TypeId::INT);

        let arr_expr = Expr::Builtin {
            op: Builtin::ArrayFromList,
            ty_args: vec![TypeId::INT],
            args: vec![Expr::List {
                elems: vec![int(10), int(20), int(30)],
                tail: None,
                elem: TypeId::INT,
            }],
        };
        let inner_if = Expr::If {
            cond: Box::new(Expr::Binary {
                op: BinOp::Or,
                ty: OpTy::Bool,
                lhs: Box::new(Expr::Var(b)),
                rhs: Box::new(Expr::Fail(Box::new(Expr::Lit(crate::ir::Lit::Unit)))),
            }),
            then: Box::new(int(50)),
            else_: Box::new(int(0)),
        };
        let outer_if = Expr::If {
            cond: Box::new(Expr::Binary {
                op: BinOp::Gt,
                ty: OpTy::Int,
                lhs: Box::new(Expr::Var(n)),
                rhs: Box::new(int(0)),
            }),
            then: Box::new(inner_if),
            else_: Box::new(int(1)),
        };
        let body = Expr::Let {
            var: i,
            value: Box::new(outer_if),
            body: Box::new(Expr::Let {
                var: a,
                value: Box::new(arr_expr),
                body: Box::new(bounds_checked_load(a, i, x)),
            }),
        };
        m.define(f, vec![n, b], TypeId::INT, body);

        let stats = bounds(&mut m);
        assert_eq!(
            stats.applied, 0,
            "`b || fail` can return true -> 50, so bounds check on 3-element array must stay"
        );
        assert_eq!(stats.deopt, 1);
    }

    /// Regression for Astra review finding: `Int.bit_and(loop_to_k, 0) + k` must keep its bounds
    /// check on a 20-element array because `k` is an unbounded parameter.
    #[test]
    fn bounds_keeps_check_when_outer_bound_used_after_widened_loop() {
        let mut m = Module::new();
        let f = m.declare("pick_loop_k", true);
        let k = m.local("k", TypeId::INT);
        let j = m.local("j", TypeId::INT);
        let acc = m.local("acc", TypeId::INT);
        let idx = m.local("idx", TypeId::INT);
        let arr_ty = m.types.intern(Type::Array(TypeId::INT));
        let a = m.local("a", arr_ty);
        let x = m.local("x", TypeId::INT);

        let arr_expr = Expr::Builtin {
            op: Builtin::ArrayFromList,
            ty_args: vec![TypeId::INT],
            args: vec![Expr::List {
                elems: (0..20).map(int).collect(),
                tail: None,
                elem: TypeId::INT,
            }],
        };
        let loop_expr = Expr::Loop {
            vars: vec![j, acc],
            inits: vec![int(0), int(0)],
            body: Box::new(Expr::If {
                cond: Box::new(Expr::Binary {
                    op: BinOp::Lt,
                    ty: OpTy::Int,
                    lhs: Box::new(Expr::Var(j)),
                    rhs: Box::new(Expr::Var(k)),
                }),
                then: Box::new(Expr::Recur(vec![
                    Expr::Binary {
                        op: BinOp::Add,
                        ty: OpTy::Int,
                        lhs: Box::new(Expr::Var(j)),
                        rhs: Box::new(int(1)),
                    },
                    Expr::Binary {
                        op: BinOp::Add,
                        ty: OpTy::Int,
                        lhs: Box::new(Expr::Var(acc)),
                        rhs: Box::new(Expr::Var(j)),
                    },
                ])),
                else_: Box::new(Expr::Var(acc)),
            }),
        };
        let idx_expr = Expr::Binary {
            op: BinOp::Add,
            ty: OpTy::Int,
            lhs: Box::new(Expr::Builtin {
                op: Builtin::IntBitAnd,
                ty_args: Vec::new(),
                args: vec![loop_expr, int(0)],
            }),
            rhs: Box::new(Expr::Var(k)),
        };
        let body = Expr::Let {
            var: idx,
            value: Box::new(idx_expr),
            body: Box::new(Expr::Let {
                var: a,
                value: Box::new(arr_expr),
                body: Box::new(bounds_checked_load(a, idx, x)),
            }),
        };
        m.define(f, vec![k], TypeId::INT, body);

        let stats = bounds(&mut m);
        assert_eq!(
            stats.applied, 0,
            "widened loop exit narrowing of `k` must not eliminate bounds check"
        );
        assert_eq!(stats.deopt, 1);
    }
}
