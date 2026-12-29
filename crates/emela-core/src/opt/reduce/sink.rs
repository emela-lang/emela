//! Sinking of an allocation into the one branch that reads it.
//!
//! ```text
//! let e = E(i); match o { Some(x) -> x; None -> fail e }   becomes
//! match o { Some(x) -> x; None -> { let e = E(i); fail e } }
//! ```
//!
//! # Contract
//!
//! ```text
//! Rule ID: sink
//! Theory: partial dead code elimination: a pure binding commutes with a branch that ignores it
//! Equation: let x = v; C[if c { a } else { b }] → C[if c { a } else { let x = v; b }]
//! Preconditions: `v` is a constructor, a tuple, a list or an interpolation that [`is_total`]
//!                accepts; C is a chain of `let`; of C, the condition and the branches, only one
//!                branch reads `x` (for a `match`, the scrutinee and the guards count as the
//!                condition); neither `v` nor a variable it reads may hold a finalizer.
//! Postconditions: `x` is bound at the start of the innermost such branch.
//! Preserves: evaluation order, effects, failures and suspension points, because `v` has none.
//!            Drop points of values with a finalizer.
//! Deopt: anything else stays where it is and is not counted.
//! Budget: `SCAN_BUDGET_PER_NODE` node visits per function node (plus a small floor), so the pass
//!         stays linear in function size even on deeply nested branch chains.
//! Measures: [`crate::opt::Stats::sink`]; the error that a check gets as an argument, which δ
//!           binds in front of the test.
//! ```
//!
//! The value is only moved into a branch of the same evaluation, never into a lambda, a loop or a
//! `with`.

use crate::ir::{BinOp, Expr, Lit, Local, Module, OpTy, StrPart, has_builtin_show};
use crate::opt::reduce::{may_hold_finalizer, subst};
use crate::opt::{RuleStats, each_body};

const SCAN_BUDGET_PER_NODE: usize = 8;
const MIN_SCAN_BUDGET: usize = 1024;

/// Moves every allocation that one branch reads into that branch.
pub(in crate::opt) fn sink(m: &mut Module) -> RuleStats {
    let mut stats = RuleStats::default();
    each_body(m, &mut |m, body| {
        let mut budget = (subst::size(body) as usize)
            .saturating_mul(SCAN_BUDGET_PER_NODE)
            .max(MIN_SCAN_BUDGET);
        rewrite(m, body, &mut budget, &mut stats);
    });
    stats
}

/// Children first, so that one walk moves a value together with the values made from it.
fn rewrite(m: &Module, e: &mut Expr, budget: &mut usize, stats: &mut RuleStats) {
    crate::tail::for_each_child_mut(e, &mut |child| rewrite(m, child, budget, stats));
    if *budget == 0 {
        return;
    }
    if let Expr::Let { var, value, .. } = e
        && matches!(
            **value,
            Expr::Ctor { .. } | Expr::Tuple(_) | Expr::List { .. } | Expr::Concat(_)
        )
        && is_total(value)
        && !may_hold_finalizer(m, m.locals[*var].ty)
        && !reads_finalizer(m, value)
        && sink_let(e, budget)
    {
        stats.applied += 1;
    }
}

#[derive(Clone, Copy)]
enum Step {
    LetBody,
    IfThen,
    IfElse,
    MatchArm(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    None,
    /// Used outside any single sinkable branch (or budget exhausted).
    Here,
    /// Used only inside the branch recorded in `path`.
    Below,
}

/// Moves the binding at `e` to the innermost single reading branch in one scan.
fn sink_let(e: &mut Expr, budget: &mut usize) -> bool {
    let Expr::Let { var, value, body } = e else {
        return false;
    };
    let mut path = Vec::new();
    if find_path(body, *var, budget, &mut path) != Use::Below {
        return false;
    }
    path.reverse();
    let branch = follow_path(body, &path);
    let unit = || Expr::Lit(Lit::Unit);
    let rest = std::mem::replace(branch, unit());
    *branch = Expr::Let {
        var: *var,
        value: std::mem::replace(value, Box::new(unit())),
        body: Box::new(rest),
    };
    *e = std::mem::replace(body, unit());
    true
}

/// Single-pass search for the innermost branch that alone reads `var`.
/// Records steps in reverse order (innermost first) when returning [`Use::Below`].
fn find_path(e: &Expr, var: Local, budget: &mut usize, path: &mut Vec<Step>) -> Use {
    if !spend(budget) {
        return Use::Here;
    }
    match e {
        Expr::Var(v) => {
            if *v == var {
                Use::Here
            } else {
                Use::None
            }
        }
        Expr::Let { value, body, .. } => {
            if contains_var(value, var, budget) {
                return Use::Here;
            }
            let r = find_path(body, var, budget, path);
            if r == Use::Below {
                path.push(Step::LetBody);
            }
            r
        }
        Expr::If { cond, then, else_ } => {
            if contains_var(cond, var, budget) {
                return Use::Here;
            }
            let saved = path.len();
            let t = find_path(then, var, budget, path);
            let after_t = path.len();
            let f = find_path(else_, var, budget, path);
            match (t, f) {
                (Use::None, Use::None) => Use::None,
                (Use::Here | Use::Below, Use::None) => {
                    path.truncate(after_t);
                    path.push(Step::IfThen);
                    Use::Below
                }
                (Use::None, Use::Here | Use::Below) => {
                    path.push(Step::IfElse);
                    Use::Below
                }
                _ => {
                    path.truncate(saved);
                    Use::Here
                }
            }
        }
        Expr::Match { scrutinee, arms } if arms.len() > 1 => {
            if contains_var(scrutinee, var, budget)
                || arms
                    .iter()
                    .filter_map(|arm| arm.guard.as_ref())
                    .any(|g| contains_var(g, var, budget))
            {
                return Use::Here;
            }
            let saved = path.len();
            let mut reading: Option<usize> = None;
            for (i, arm) in arms.iter().enumerate() {
                let r = find_path(&arm.body, var, budget, path);
                if r != Use::None {
                    if reading.is_some() {
                        path.truncate(saved);
                        return Use::Here;
                    }
                    reading = Some(i);
                }
            }
            match reading {
                None => Use::None,
                Some(i) => {
                    path.push(Step::MatchArm(i));
                    Use::Below
                }
            }
        }
        _ => {
            if contains_var_children(e, var, budget) {
                Use::Here
            } else {
                Use::None
            }
        }
    }
}

fn spend(budget: &mut usize) -> bool {
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    true
}

fn contains_var(e: &Expr, var: Local, budget: &mut usize) -> bool {
    if !spend(budget) {
        return true;
    }
    if let Expr::Var(v) = e {
        return *v == var;
    }
    contains_var_children(e, var, budget)
}

fn contains_var_children(e: &Expr, var: Local, budget: &mut usize) -> bool {
    let mut found = false;
    e.for_each_child(&mut |child| {
        if !found {
            found = contains_var(child, var, budget);
        }
    });
    found
}

fn follow_path<'a>(mut e: &'a mut Expr, path: &[Step]) -> &'a mut Expr {
    for &step in path {
        e = match (e, step) {
            (Expr::Let { body, .. }, Step::LetBody) => body,
            (Expr::If { then, .. }, Step::IfThen) => then,
            (Expr::If { else_, .. }, Step::IfElse) => else_,
            (Expr::Match { arms, .. }, Step::MatchArm(i)) => &mut arms[i].body,
            _ => unreachable!("path came from `find_path`"),
        };
    }
    e
}

/// Whether evaluating `e` always gives a value and does nothing else.
fn is_total(e: &Expr) -> bool {
    match e {
        Expr::Lit(_) | Expr::Var(_) => true,
        Expr::Ctor { args, .. } | Expr::Tuple(args) => args.iter().all(is_total),
        Expr::List { elems, tail, .. } => {
            elems.iter().all(is_total) && tail.as_deref().is_none_or(is_total)
        }
        // A division may be a defect, and a structural comparison calls the `Eq` of the type.
        Expr::Binary { op, ty, lhs, rhs } => {
            !matches!(op, BinOp::Div | BinOp::Rem)
                && *ty != OpTy::Structural
                && is_total(lhs)
                && is_total(rhs)
        }
        // Any other type is shown by its `Show`, which may be a defect or not return.
        Expr::Concat(parts) => parts.iter().all(|part| match part {
            StrPart::Lit(_) => true,
            StrPart::Value(value, ty) => has_builtin_show(*ty) && is_total(value),
        }),
        _ => false,
    }
}

fn reads_finalizer(m: &Module, e: &Expr) -> bool {
    if let Expr::Var(v) = e {
        return may_hold_finalizer(m, m.locals[*v].ty);
    }
    let mut found = false;
    e.for_each_child(&mut |child| found |= reads_finalizer(m, child));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{bin, call, if_, int, lambda, let_, list, unit, value_part, var};
    use crate::ir::{FnType, TypeId};

    /// Runs the rule on `body` as the body of a function of `params` that returns `ret`.
    fn run(mut m: Module, params: Vec<Local>, ret: TypeId, body: Expr) -> (u32, Expr) {
        let f = m.declare("f", true);
        m.define(f, params, ret, body);
        let stats = sink(&mut m);
        crate::ir::verify(&m).expect("the rule made ill-formed IR");
        (stats.applied, m.functions[f].body.clone())
    }

    /// The value goes to the innermost branch, past the `let` of a call, and takes the value it is
    /// made from with it.
    #[test]
    fn a_chain_of_values_moves_to_the_innermost_branch() {
        let mut m = Module::new();
        let g = m.declare("g", false);
        m.define(g, vec![], TypeId::UNIT, unit());
        let c = m.local("c", TypeId::BOOL);
        let ints = m.list(TypeId::INT);
        let lists = m.list(ints);
        let (a, b) = (m.local("a", ints), m.local("b", lists));
        let u = m.local("u", TypeId::UNIT);
        let bind = |body| {
            let inner = list(
                TypeId::INT,
                vec![bin(BinOp::Mul, OpTy::Int, int(3), int(2))],
            );
            let_(a, inner, let_(b, list(ints, vec![var(a)]), body))
        };
        let choose = |b| {
            let none = || list(ints, vec![]);
            if_(var(c), if_(var(c), none(), b), none())
        };
        let before = bind(let_(u, call(g, vec![]), choose(var(b))));
        let (applied, after) = run(m, vec![c], lists, before);
        assert_eq!(applied, 2);
        assert_eq!(after, let_(u, call(g, vec![]), choose(bind(var(b)))));
    }

    #[test]
    fn a_value_that_more_than_one_branch_reads_stays() {
        let mut m = Module::new();
        let c = m.local("c", TypeId::BOOL);
        let ints = m.list(TypeId::INT);
        let a = m.local("a", ints);
        let read = if_(var(c), var(a), var(a));
        let before = let_(a, list(TypeId::INT, vec![int(1)]), read);
        assert_eq!(run(m, vec![c], ints, before.clone()), (0, before));
    }

    /// A division by zero, the `Show` of a user and a last drop that a program can observe happen
    /// also when the branch is not taken.
    #[test]
    fn a_value_whose_evaluation_can_be_observed_stays() {
        let mut m = Module::new();
        let c = m.local("c", TypeId::BOOL);
        let x = m.local("x", TypeId::INT);
        let ints = m.list(TypeId::INT);
        let f = m.func(FnType::pure(vec![], TypeId::INT));
        for (elem, value, applied) in [
            (TypeId::INT, bin(BinOp::Mul, OpTy::Int, int(1), var(x)), 1),
            (TypeId::INT, bin(BinOp::Div, OpTy::Int, int(1), var(x)), 0),
            (
                TypeId::STRING,
                Expr::Concat(vec![value_part(var(x), TypeId::INT)]),
                1,
            ),
            (
                TypeId::STRING,
                Expr::Concat(vec![value_part(list(TypeId::INT, vec![]), ints)]),
                0,
            ),
            (f, lambda(vec![], f, int(1)), 0),
        ] {
            let mut m = m.clone();
            let ty = m.list(elem);
            let t = m.local("t", ty);
            let read = if_(var(c), var(t), list(elem, vec![]));
            let before = let_(t, list(elem, vec![value]), read);
            let (sunk, _) = run(m, vec![c, x], ty, before.clone());
            assert_eq!(sunk, applied, "{before:?}");
        }
    }
}
