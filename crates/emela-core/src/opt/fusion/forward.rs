//! Forwarding a `let`-bound producer to its only use, so the fusion laws see the pipeline.
//!
//! The laws match a nested call (`List.fold(List.filter(xs, p), …)`), but a program often names
//! each stage: `ys = List.map(xs, f)` and then `List.filter(ys, p)`. This step moves the value of
//! such a binding into its use when nothing observable can tell the two apart.
//!
//! # Contract
//!
//! ```text
//! Rule ID: forward
//! Equation: let x = v in E[x] → E[v]
//! Preconditions: v is a direct call of a bundled collection function (any `CoreFn`); x occurs
//!                exactly once in the body; and that occurrence is the first evaluation of the
//!                body that is not inert: every expression the body evaluates before it is a
//!                literal, a variable, a function reference or a lambda (whose body does not run),
//!                and the path to it goes only through evaluation positions that run first (the
//!                value of a `let`, an argument after inert ones, the condition of an `if`, the
//!                scrutinee of a `match`, the left operand of an operator, …), never into a lambda,
//!                a branch, a loop or a handler.
//! Postconditions: the binding is gone and v is evaluated where x was read.
//! Preserves: evaluation order, effects, failures, suspension points and drop points. Between the
//!            binding and the read, the original evaluates only inert expressions, which have no
//!            effect, cannot fail, defect or diverge, and drop nothing; so v runs at the same point
//!            of every observable sequence. v is moved, not copied, so no local is bound twice.
//! Deopt: any other shape is left alone.
//! Budget: non-increasing: the `let` node and the variable read disappear.
//! ```

use crate::ir::{BinOp, Callee, Expr, Lit, Local, OpTy};
use crate::opt::CoreFns;

/// Forwards every eligible binding in `e` and returns how many it forwarded.
pub(super) fn forward(e: &mut Expr, core_fns: &CoreFns) -> u32 {
    let mut count = 0;
    walk(e, core_fns, &mut count);
    count
}

fn walk(e: &mut Expr, core_fns: &CoreFns, count: &mut u32) {
    while let Expr::Let { var, value, body } = e {
        if !is_core_call(value, core_fns)
            || crate::opt::reduce::subst::use_count(body, *var) != 1
            || !first_hole(body, *var)
        {
            break;
        }
        let var = *var;
        let value = std::mem::replace(value.as_mut(), Expr::Lit(Lit::Unit));
        let mut body = std::mem::replace(body.as_mut(), Expr::Lit(Lit::Unit));
        let mut value = Some(value);
        fill(&mut body, var, &mut value);
        debug_assert!(value.is_none(), "the use was found by first_hole");
        *e = body;
        *count += 1;
    }
    crate::tail::for_each_child_mut(e, &mut |c| walk(c, core_fns, count));
}

/// Whether `e` is a direct call of a bundled function the laws know.
fn is_core_call(e: &Expr, core_fns: &CoreFns) -> bool {
    matches!(
        e,
        Expr::Call { callee: Callee::Direct { f, .. }, .. } if core_fns.contains_key(f)
    )
}

/// Whether evaluating `e` is unobservable and cannot stop: no effect, failure, defect, divergence,
/// suspension or drop. A lambda only allocates; its body does not run.
fn inert(e: &Expr) -> bool {
    match e {
        Expr::Lit(_) | Expr::Var(_) | Expr::Fn { .. } | Expr::Lambda { .. } => true,
        Expr::Binary {
            op, ty, lhs, rhs, ..
        } => {
            // A string or structural operand may call an impl or allocate; only scalars are inert.
            let scalar = matches!(ty, OpTy::Int | OpTy::Int64 | OpTy::Float | OpTy::Bool);
            let divides = matches!(op, BinOp::Div | BinOp::Rem)
                && !matches!(rhs.as_ref(), Expr::Lit(Lit::Int(n)) if *n != 0)
                && !matches!(rhs.as_ref(), Expr::Lit(Lit::Int64(n)) if *n != 0)
                && !matches!(rhs.as_ref(), Expr::Lit(Lit::Float(_)));
            scalar && !divides && inert(lhs) && inert(rhs)
        }
        Expr::Unary { operand, .. } => inert(operand),
        _ => false,
    }
}

/// Whether the read of `var` in `e` is the first non-inert evaluation of `e` (see the contract).
fn first_hole(e: &Expr, var: Local) -> bool {
    match e {
        Expr::Var(v) => *v == var,
        Expr::Let { value, .. } => first_hole(value, var),
        Expr::Call { callee, args, .. } => {
            let mut seq: Vec<&Expr> = Vec::new();
            match callee {
                Callee::Direct { .. } => {}
                Callee::Indirect(c) => seq.push(c),
                Callee::Op { .. } => return false,
            }
            seq.extend(args.iter());
            first_in(&seq, var)
        }
        Expr::Builtin { args, .. } | Expr::Ctor { args, .. } | Expr::Tuple(args) => {
            first_in(&args.iter().collect::<Vec<_>>(), var)
        }
        Expr::Binary { lhs, rhs, .. } => first_in(&[lhs, rhs], var),
        Expr::Unary { operand, .. } => first_hole(operand, var),
        Expr::If { cond, .. } => first_hole(cond, var),
        Expr::Match { scrutinee, .. } => first_hole(scrutinee, var),
        Expr::Field { base, .. } => first_hole(base, var),
        _ => false,
    }
}

/// Whether, in the sequence `seq` evaluated left to right, every expression before the one that
/// reads `var` is inert, and that one reads it first.
fn first_in(seq: &[&Expr], var: Local) -> bool {
    for e in seq {
        if crate::opt::reduce::subst::use_count(e, var) > 0 {
            return first_hole(e, var);
        }
        if !inert(e) {
            return false;
        }
    }
    false
}

/// Replaces the one read of `var` in `e` with `value`.
fn fill(e: &mut Expr, var: Local, value: &mut Option<Expr>) {
    if value.is_none() {
        return;
    }
    if matches!(e, Expr::Var(v) if *v == var) {
        *e = value.take().expect("checked above");
        return;
    }
    crate::tail::for_each_child_mut(e, &mut |c| fill(c, var, value));
}
