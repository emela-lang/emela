//! Removal of an index test whose index counts a loop over an array of the same size.
//!
//! `Array.get(a, i)` in the function of an `ArrayMapRange(0, n, f)` tests `i` in every iteration,
//! although `i` runs from 0 up to `n` and the program checked before the loop that `a` has `n`
//! elements. The test stands in the way twice: it costs time, and its other branch usually panics,
//! so the element is not a total expression and no law may move it.
//!
//! # Contract
//!
//! ```text
//! Rule ID: in_range
//! Theory: a test that is known to be true (see the analysis `sizes`)
//! Equation: if (i >= 0) && (i < Array.size(a)) { e1 } else { e2 } → e1
//!           ArrayGetOr(a, i, d) → ArrayLoadUnchecked(a, i)
//! Preconditions: the analysis `sizes` proves 0 <= i < Array.size(a) for every value of i. In the
//!                second form d is total and the variables it reads hold no finalizer. The type of
//!                a holds no finalizer.
//! Postconditions: the test is gone. A second run changes nothing.
//! Preserves: evaluation order, effects, failures, defects and suspension points: the test only
//!            reads, and its other branch never ran.
//! Deopt: a test the analysis cannot prove stays; it is counted in `RuleStats::deopt` when i is a
//!        variable.
//! Budget: shrinks the expression.
//! Measures: [`crate::opt::Stats::in_range`].
//! ```
//!
//! [`super::bounds`] removes the same test with ranges of numbers. It serves the loops whose
//! bound and whose array have literal sizes; here both are only known to be equal.

use rustc_hash::FxHashSet;

use crate::intrinsics::Builtin;
use crate::ir::{Expr, Lit, Local, Module};
use crate::opt::RuleStats;
use crate::opt::analysis::sizes::{SizeFacts, counted_loop_parts_mut};
use crate::opt::elementwise::Context;

/// Removes the index tests in `e` that `facts` proves. The facts must be those of `e`.
pub(in crate::opt) fn in_range(
    m: &Module,
    cx: &mut Context,
    facts: &SizeFacts,
    e: &mut Expr,
) -> RuleStats {
    let mut stats = RuleStats::default();
    let mut active_step = FxHashSet::default();
    rewrite(m, cx, facts, &mut active_step, e, &mut stats);
    stats
}

fn rewrite(
    m: &Module,
    cx: &mut Context,
    facts: &SizeFacts,
    active_step: &mut FxHashSet<Local>,
    e: &mut Expr,
    stats: &mut RuleStats,
) {
    let is_in_range = |active: &FxHashSet<Local>, a: Local, i: Local| {
        facts.in_range(a, i) || (active.contains(&i) && facts.in_step_range(a, i))
    };
    while let Expr::If { cond, then, .. } = e {
        let Some((Expr::Var(i), a)) = crate::opt::r#loop::in_range(cond) else {
            break;
        };
        if !is_in_range(active_step, a, i) || cx.holds_finalizer(m, m.locals[a].ty) {
            stats.deopt += 1;
            break;
        }
        *e = std::mem::replace(then, Expr::Lit(Lit::Unit));
        stats.applied += 1;
    }
    if let Expr::Builtin {
        op: op @ Builtin::ArrayGetOr,
        args,
        ..
    } = e
        && let [Expr::Var(a), Expr::Var(i), default] = args.as_slice()
    {
        if is_in_range(active_step, *a, *i)
            && !cx.holds_finalizer(m, m.locals[*a].ty)
            && cx.is_total(m, default)
            && cx.reads_plain_data(m, default)
        {
            args.truncate(2);
            *op = Builtin::ArrayLoadUnchecked;
            stats.applied += 1;
        } else {
            stats.deopt += 1;
        }
    }
    if let Expr::Loop { vars, inits, body } = e {
        for init in inits.iter_mut() {
            rewrite(m, cx, facts, active_step, init, stats);
        }
        if let Some((counter, cond, step_branch, exit_branch)) =
            counted_loop_parts_mut(vars, inits, body)
        {
            rewrite(m, cx, facts, active_step, cond, stats);
            let inserted = active_step.insert(counter);
            rewrite(m, cx, facts, active_step, step_branch, stats);
            if inserted {
                active_step.remove(&counter);
            }
            rewrite(m, cx, facts, active_step, exit_branch, stats);
        } else {
            rewrite(m, cx, facts, active_step, body, stats);
        }
        return;
    }
    crate::tail::for_each_child_mut(e, &mut |c| {
        rewrite(m, cx, facts, active_step, c, stats);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::*;
    use crate::intrinsics::Builtin;
    use crate::ir::{Local, TypeId};
    use crate::opt::analysis::sizes;
    use crate::opt::testing::{Arrays, add, panic, require};

    fn run(a: &mut Arrays, params: Vec<Local>, body: Expr) -> (RuleStats, Expr) {
        let ret = a.floats();
        a.run(params, ret, body, |m, cx, e| {
            let facts = sizes::of_body(m, e);
            in_range(m, cx, &facts, e)
        })
    }

    /// `ArrayGetOr(x, i, default)`.
    fn get_or(x: Local, i: Local, default: Expr) -> Expr {
        builtin_ty(
            Builtin::ArrayGetOr,
            vec![TypeId::FLOAT],
            vec![var(x), var(i), default],
        )
    }

    /// Both forms of a read whose index counts the array itself lose the test.
    #[test]
    fn a_read_at_the_counter_has_no_test() {
        let mut a = Arrays::new();
        let (x, i) = (a.array("x"), a.int("i"));
        let hi = a.size(var(x));
        let test = a.test(x, i);
        let load = a.load(x, i);
        let checked = if_(test, load.clone(), panic("no"));
        for read in [checked, get_or(x, i, float(0.0))] {
            let mut a = Arrays {
                m: a.m.clone(),
                ..a
            };
            let before = a.map_range(int(0), hi.clone(), i, read);
            let (stats, body) = run(&mut a, vec![x], before);
            assert_eq!((stats.applied, stats.deopt), (1, 0));
            assert_eq!(body, a.map_range(int(0), hi.clone(), i, load.clone()));
        }
    }

    /// How many bounds tests at a counter of `e` remain.
    fn tests_left(e: &Expr) -> u32 {
        let mut found = 0;
        if let Expr::If { cond, .. } = e
            && crate::opt::r#loop::in_range(cond).is_some()
        {
            found += 1;
        }
        e.for_each_child(&mut |c| found += tests_left(c));
        found
    }

    /// A loop that counts up to `size(x)` under its guard loses the tests of `x` and of a `y`
    /// checked to be at least as long, and keeps the second test without the check.
    #[test]
    fn a_read_in_a_counting_loop_has_no_test() {
        use crate::ir::BinOp;
        for checked in [true, false] {
            let mut a = Arrays::new();
            let (x, y, i, acc) = (a.array("x"), a.array("y"), a.int("i"), a.number("acc"));
            let guard = bin(BinOp::Lt, crate::ir::OpTy::Int, var(i), a.size(var(x)));
            let step = bin(BinOp::Add, crate::ir::OpTy::Int, var(i), int(1));
            let element = add(a.get(x, i), a.get(y, i));
            let body = Expr::Loop {
                vars: vec![i, acc],
                inits: vec![int(0), float(0.0)],
                body: Box::new(if_(
                    guard,
                    Expr::Recur(vec![step, add(var(acc), element)]),
                    var(acc),
                )),
            };
            let body = if checked {
                a.then(
                    require(bin(
                        BinOp::Le,
                        crate::ir::OpTy::Int,
                        a.size(var(x)),
                        a.size(var(y)),
                    )),
                    body,
                )
            } else {
                body
            };
            let f = a.define("f", vec![x, y], TypeId::FLOAT, body);
            let mut body = std::mem::replace(&mut a.m.functions[f].body, unit());
            let mut cx = crate::opt::elementwise::Context::new(&a.m);
            let stats = {
                let facts = sizes::of_body(&a.m, &body);
                in_range(&a.m, &mut cx, &facts, &mut body)
            };
            crate::ir::verify_body(&a.m, f, &body).expect("ill-formed IR");
            let once = body.clone();
            let again = {
                let facts = sizes::of_body(&a.m, &body);
                in_range(&a.m, &mut cx, &facts, &mut body)
            };
            assert_eq!(again.applied, 0, "a second run changed something");
            assert_eq!(body, once);
            if checked {
                assert_eq!((stats.applied, stats.deopt), (2, 0), "{stats:?}");
                assert_eq!(tests_left(&body), 0, "both tests are gone");
            } else {
                assert_eq!((stats.applied, stats.deopt), (1, 1), "{stats:?}");
                assert_eq!(tests_left(&body), 1, "the test of y stays");
            }
        }
    }

    /// The size of another array, and a default that would have stopped the program.
    #[test]
    fn a_read_that_is_not_proved_keeps_its_test() {
        let mut a = Arrays::new();
        let (x, y, i) = (a.array("x"), a.array("y"), a.int("i"));
        let test = a.test(y, i);
        let other = if_(test, a.load(y, i), panic("no"));
        for read in [other, get_or(x, i, panic("no"))] {
            let mut a = Arrays {
                m: a.m.clone(),
                ..a
            };
            let hi = a.size(var(x));
            let before = a.map_range(int(0), hi, i, read);
            let (stats, body) = run(&mut a, vec![x, y], before.clone());
            assert_eq!((stats.applied, stats.deopt), (0, 1));
            assert_eq!(body, before);
        }
    }

    /// In a counted `Expr::Loop`, `ArrayGetOr(a, i, 0.0)` inside the step branch (`i < size`) is
    /// rewritten to `ArrayLoadUnchecked`, while `ArrayGetOr(a, i, 99.0)` in the exit branch
    /// (`i == size`) must NOT be rewritten and still evaluates to `99.0` on an empty array `[]`.
    #[test]
    fn counted_loop_exit_branch_is_not_rewritten_and_returns_default_on_empty() {
        use crate::ir::{BinOp, Callee, OpTy};

        let mut a = Arrays::new();
        let (x, i, acc) = (a.array("x"), a.int("i"), a.m.local("acc", TypeId::FLOAT));
        let cond = bin(BinOp::Lt, OpTy::Int, var(i), a.size(var(x)));
        let next_i = bin(BinOp::Add, OpTy::Int, var(i), int(1));
        let step_read = get_or(x, i, float(0.0));
        let exit_read = get_or(x, i, float(99.0));
        let loop_expr = Expr::Loop {
            vars: vec![i, acc],
            inits: vec![int(0), float(0.0)],
            body: Box::new(if_(
                cond.clone(),
                Expr::Recur(vec![
                    next_i.clone(),
                    bin(BinOp::Add, OpTy::Float, var(acc), step_read),
                ]),
                exit_read.clone(),
            )),
        };

        let (stats, body) = a.run(vec![x], TypeId::FLOAT, loop_expr, |m, cx, e| {
            let facts = sizes::of_body(m, e);
            in_range(m, cx, &facts, e)
        });
        assert_eq!(
            (stats.applied, stats.deopt),
            (1, 1),
            "step branch rewritten, exit branch kept"
        );
        let expected = Expr::Loop {
            vars: vec![i, acc],
            inits: vec![int(0), float(0.0)],
            body: Box::new(if_(
                cond,
                Expr::Recur(vec![
                    next_i,
                    bin(BinOp::Add, OpTy::Float, var(acc), a.load(x, i)),
                ]),
                exit_read,
            )),
        };
        assert_eq!(body, expected);

        // Also evaluate the optimized function on an empty array `[]` via `ceval` to verify
        // it evaluates cleanly to `99.0` (not an out-of-bounds `ArrayLoadUnchecked`).
        let (f_id, _) =
            a.m.functions
                .iter()
                .find(|(_, f)| f.name == "f")
                .expect("test function f");
        a.m.functions[f_id].body = body;
        let empty = builtin_ty(
            Builtin::ArrayFromList,
            vec![TypeId::FLOAT],
            vec![Expr::List {
                elem: TypeId::FLOAT,
                elems: Vec::new(),
                tail: None,
            }],
        );
        let call_empty = Expr::Call {
            callee: Callee::Direct {
                f: f_id,
                ty_args: Vec::new(),
            },
            args: vec![empty],
            fails: false,
            suspends: false,
        };
        let main = a.define("main", Vec::new(), TypeId::FLOAT, call_empty);
        assert_eq!(crate::ir::verify(&a.m), Ok(()));
        crate::opt::ceval::ceval(&mut a.m, 10_000);
        assert_eq!(a.m.functions[main].body, float(99.0));
    }

    /// An explicit bounds check `if (i >= 0) && (i < Array.size(x))` in a counted loop's exit
    /// branch must also stay untouched.
    #[test]
    fn counted_loop_exit_branch_if_guard_is_not_rewritten() {
        use crate::ir::{BinOp, OpTy};

        let mut a = Arrays::new();
        let (x, i, acc) = (a.array("x"), a.int("i"), a.m.local("acc", TypeId::FLOAT));
        let cond = bin(BinOp::Lt, OpTy::Int, var(i), a.size(var(x)));
        let next_i = bin(BinOp::Add, OpTy::Int, var(i), int(1));
        let step_guard = if_(a.test(x, i), a.load(x, i), float(0.0));
        let exit_guard = if_(a.test(x, i), a.load(x, i), float(99.0));
        let loop_expr = Expr::Loop {
            vars: vec![i, acc],
            inits: vec![int(0), float(0.0)],
            body: Box::new(if_(
                cond.clone(),
                Expr::Recur(vec![
                    next_i.clone(),
                    bin(BinOp::Add, OpTy::Float, var(acc), step_guard),
                ]),
                exit_guard.clone(),
            )),
        };

        let (stats, body) = a.run(vec![x], TypeId::FLOAT, loop_expr, |m, cx, e| {
            let facts = sizes::of_body(m, e);
            in_range(m, cx, &facts, e)
        });
        assert_eq!((stats.applied, stats.deopt), (1, 1));
        let expected = Expr::Loop {
            vars: vec![i, acc],
            inits: vec![int(0), float(0.0)],
            body: Box::new(if_(
                cond,
                Expr::Recur(vec![
                    next_i,
                    bin(BinOp::Add, OpTy::Float, var(acc), a.load(x, i)),
                ]),
                exit_guard,
            )),
        };
        assert_eq!(body, expected);
    }
}
