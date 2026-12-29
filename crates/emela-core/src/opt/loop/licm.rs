//! Loop-invariant code motion (LICM): hoists pure, total, allocation-free computations whose
//! operands are bound outside a loop out in front of the loop.
//!
//! # Contract
//!
//! ```text
//! Rule ID: loop.licm
//! Theory: loop-invariant code motion of pure, total, non-allocating expressions
//! Equation: loop(v = init) { C[E] }  →  let t = E in loop(v = init) { C[t] }
//!           when every free variable of E is defined outside the loop at the same lambda depth,
//!           and E is pure, total (no effect, failure, suspension or defect) and allocates nothing
//! Preconditions: E is a non-trivial expression composed of outer variables, scalar literals,
//!                `Array.size`, `Bytes.size`, non-dividing scalar arithmetic/comparisons, or pure
//!                non-defecting scalar numeric builtins; E is not the `Array.size(a)` inside an
//!                `in_range` bounds guard `(i >= 0) && (i < Array.size(a))` (so `unswitch`,
//!                `bounds` and `in_range` continue to recognise that shape).
//! Postconditions: each distinct maximal invariant expression in a loop body is evaluated once
//!                 before the loop into a fresh local, and every occurrence of it in the loop body
//!                 (outside nested lambdas) reads that local. A second run changes nothing.
//! Preserves: evaluation order, effects, failures, suspension points, drop points, and memory use
//!            (zero allocations are added even if the loop executes zero iterations).
//! Deopt: allocations (`Ctor`, `Tuple`, `List`, `Array`, `String`, `Lambda`), division/remainder,
//!        calls, shifts, float-to-int conversions, expressions referencing loop-bound or outer-
//!        lambda variables (to avoid introducing closure captures).
//! Budget: at most [`MAX_HOISTED_PER_LOOP`] hoisted bindings per loop.
//! Measures: [`crate::opt::Stats::licm`].
//! ```

use rustc_hash::FxHashSet;

use crate::intrinsics::Builtin;
use crate::ir::{BinOp, Expr, Lit, Local, Module, OpTy, TypeId, UnOp};
use crate::opt::reduce::Owners;
use crate::opt::{PassStats, each_body};

use super::{bound_locals, in_range};

/// Maximum invariant expressions hoisted out of a single loop to keep register pressure bounded.
const MAX_HOISTED_PER_LOOP: usize = 16;

/// Hoists pure, total, allocation-free loop-invariant computations out of every `Expr::Loop`.
pub(in crate::opt) fn licm(m: &mut Module) -> PassStats {
    let mut stats = PassStats::default();
    each_body(m, &mut |m, body| {
        let owners = Owners::of(body);
        rewrite(m, body, &owners, 0, &mut stats);
    });
    stats
}

fn rewrite(m: &mut Module, e: &mut Expr, owners: &Owners, depth: u32, stats: &mut PassStats) {
    let inner_depth = if matches!(e, Expr::Lambda { .. }) {
        depth + 1
    } else {
        depth
    };
    // Bottom-up: hoist out of inner loops first, then outer loops can hoist those bindings further
    // if they are also invariant in the outer loop.
    crate::tail::for_each_child_mut(e, &mut |c| rewrite(m, c, owners, inner_depth, stats));

    if !matches!(e, Expr::Loop { .. }) {
        return;
    }

    let Expr::Loop { vars, body, .. } = e else {
        unreachable!()
    };
    let mut inside: FxHashSet<Local> = vars.iter().copied().collect();
    bound_locals(body, &mut inside);

    let mut hoisted: Vec<(Expr, Local)> = Vec::new();
    hoist_in_expr(m, body, &inside, owners, depth, &mut hoisted, false);
    if hoisted.is_empty() {
        return;
    }

    stats.licm += hoisted.len() as u32;
    let mut wrapped = std::mem::replace(e, Expr::Lit(Lit::Unit));
    for (expr, local) in hoisted.into_iter().rev() {
        wrapped = Expr::Let {
            var: local,
            value: Box::new(expr),
            body: Box::new(wrapped),
        };
    }
    *e = wrapped;
}

/// Replaces maximal hoistable subexpressions in `e` with fresh locals recorded in `hoisted`.
/// `skip_bounds_size` preserves `Array.size(a)` directly inside `(i >= 0) && (i < Array.size(a))`
/// so `unswitch`, `bounds`, and `in_range` still recognise that exact shape.
fn hoist_in_expr(
    m: &mut Module,
    e: &mut Expr,
    inside: &FxHashSet<Local>,
    owners: &Owners,
    depth: u32,
    hoisted: &mut Vec<(Expr, Local)>,
    skip_bounds_size: bool,
) {
    // Do not hoist out of nested lambdas (might evaluate expressions for uncalled closures).
    if matches!(e, Expr::Lambda { .. }) {
        return;
    }

    if let Some(ty) = hoistable_type(m, e, inside, owners, depth, skip_bounds_size) {
        if let Some((_, existing)) = hoisted.iter().find(|(prev, _)| prev == e) {
            *e = Expr::Var(*existing);
            return;
        }
        if hoisted.len() < MAX_HOISTED_PER_LOOP {
            let local = m.local("licm", ty);
            let expr = std::mem::replace(e, Expr::Var(local));
            hoisted.push((expr, local));
            return;
        }
    }

    // Preserve `(i >= 0) && (i < Array.size(a))` as an intact bounds-check condition.
    if let Expr::If { cond, then, else_ } = e {
        let is_bounds = in_range(cond).is_some();
        hoist_in_expr(m, cond, inside, owners, depth, hoisted, is_bounds);
        hoist_in_expr(m, then, inside, owners, depth, hoisted, false);
        hoist_in_expr(m, else_, inside, owners, depth, hoisted, false);
        return;
    }

    crate::tail::for_each_child_mut(e, &mut |child| {
        hoist_in_expr(m, child, inside, owners, depth, hoisted, skip_bounds_size);
    });
}

/// If `e` is a non-trivial, pure, total, zero-allocation expression whose free variables are all
/// bound outside the loop at `depth`, returns its Core type.
fn hoistable_type(
    m: &mut Module,
    e: &Expr,
    inside: &FxHashSet<Local>,
    owners: &Owners,
    depth: u32,
    skip_bounds_size: bool,
) -> Option<TypeId> {
    match e {
        Expr::Var(_) | Expr::Lit(_) => None,
        Expr::Builtin {
            op: Builtin::ArraySize,
            args,
            ..
        } => {
            if skip_bounds_size {
                return None;
            }
            let [Expr::Var(arr)] = args.as_slice() else {
                return None;
            };
            is_outer_local(*arr, inside, owners, depth).then_some(TypeId::INT)
        }
        Expr::Builtin {
            op: Builtin::BytesSize,
            args,
            ..
        } => {
            let [Expr::Var(b)] = args.as_slice() else {
                return None;
            };
            is_outer_local(*b, inside, owners, depth).then_some(TypeId::INT)
        }
        Expr::Binary { op, ty, lhs, rhs } => {
            if !is_hoistable_binop(*op, *ty) {
                return None;
            }
            if !is_hoistable_operand(m, lhs, inside, owners, depth, skip_bounds_size)
                || !is_hoistable_operand(m, rhs, inside, owners, depth, skip_bounds_size)
            {
                return None;
            }
            binop_result_ty(*op, *ty)
        }
        Expr::Unary { op, ty, operand } => {
            if !is_hoistable_unop(*op, *ty) {
                return None;
            }
            if !is_hoistable_operand(m, operand, inside, owners, depth, skip_bounds_size) {
                return None;
            }
            unop_result_ty(*op, *ty)
        }
        Expr::Builtin { op, args, .. } => {
            let res_ty = pure_scalar_builtin_ty(*op)?;
            if args
                .iter()
                .all(|a| is_hoistable_operand(m, a, inside, owners, depth, skip_bounds_size))
            {
                Some(res_ty)
            } else {
                None
            }
        }
        Expr::Field { base, ctor, index } => {
            let Expr::Var(b) = &**base else {
                return None;
            };
            if !is_outer_local(*b, inside, owners, depth) {
                return None;
            }
            let def = &m.enums[ctor.enum_id];
            if def.variants.len() != 1 || def.error || def.external {
                return None;
            }
            let variant = &def.variants[ctor.variant];
            let field_ty_raw = *variant.tys.get(*index)?;
            let field_ty = match m.ty(m.locals[*b].ty) {
                crate::ir::Type::Enum(_, type_args) if !type_args.is_empty() => {
                    let args = type_args.clone();
                    m.types.subst(field_ty_raw, &args)
                }
                _ => field_ty_raw,
            };
            if matches!(
                m.ty(field_ty),
                crate::ir::Type::Handler(..)
                    | crate::ir::Type::Evidence
                    | crate::ir::Type::Cell(_)
                    | crate::ir::Type::Any
            ) {
                return None;
            }
            Some(field_ty)
        }
        _ => None,
    }
}

fn is_hoistable_operand(
    m: &mut Module,
    e: &Expr,
    inside: &FxHashSet<Local>,
    owners: &Owners,
    depth: u32,
    skip_bounds_size: bool,
) -> bool {
    match e {
        Expr::Var(v) => is_outer_local(*v, inside, owners, depth),
        Expr::Lit(
            Lit::Int(_)
            | Lit::Int64(_)
            | Lit::UInt8(_)
            | Lit::UInt(_)
            | Lit::UInt64(_)
            | Lit::Float(_)
            | Lit::Bool(_),
        ) => true,
        _ => hoistable_type(m, e, inside, owners, depth, skip_bounds_size).is_some(),
    }
}

fn is_outer_local(v: Local, inside: &FxHashSet<Local>, owners: &Owners, depth: u32) -> bool {
    !inside.contains(&v) && owners.of_local(v) == depth
}

fn is_hoistable_binop(op: BinOp, ty: OpTy) -> bool {
    let scalar_ty = matches!(
        ty,
        OpTy::Int
            | OpTy::Int64
            | OpTy::UInt8
            | OpTy::UInt
            | OpTy::UInt64
            | OpTy::Float
            | OpTy::Bool
    );
    if !scalar_ty {
        return false;
    }
    matches!(
        op,
        BinOp::Add
            | BinOp::Sub
            | BinOp::Mul
            | BinOp::Eq
            | BinOp::Ne
            | BinOp::Lt
            | BinOp::Le
            | BinOp::Gt
            | BinOp::Ge
    )
}

fn binop_result_ty(op: BinOp, ty: OpTy) -> Option<TypeId> {
    if matches!(
        op,
        BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
    ) {
        return Some(TypeId::BOOL);
    }
    match ty {
        OpTy::Int => Some(TypeId::INT),
        OpTy::Int64 => Some(TypeId::INT64),
        OpTy::UInt8 => Some(TypeId::UINT8),
        OpTy::UInt => Some(TypeId::UINT),
        OpTy::UInt64 => Some(TypeId::UINT64),
        OpTy::Float => Some(TypeId::FLOAT),
        OpTy::Bool => Some(TypeId::BOOL),
        OpTy::String | OpTy::Structural => None,
    }
}

fn is_hoistable_unop(op: UnOp, ty: OpTy) -> bool {
    match op {
        UnOp::Neg => matches!(ty, OpTy::Int | OpTy::Int64 | OpTy::Float),
        UnOp::Not => ty == OpTy::Bool,
    }
}

fn unop_result_ty(op: UnOp, ty: OpTy) -> Option<TypeId> {
    match (op, ty) {
        (UnOp::Not, OpTy::Bool) => Some(TypeId::BOOL),
        (UnOp::Neg, OpTy::Int) => Some(TypeId::INT),
        (UnOp::Neg, OpTy::Int64) => Some(TypeId::INT64),
        (UnOp::Neg, OpTy::Float) => Some(TypeId::FLOAT),
        _ => None,
    }
}

fn pure_scalar_builtin_ty(op: Builtin) -> Option<TypeId> {
    match op {
        Builtin::IntBitAnd | Builtin::IntBitOr | Builtin::IntBitXor | Builtin::IntBitNot => {
            Some(TypeId::INT)
        }
        Builtin::Int64BitAnd
        | Builtin::Int64BitOr
        | Builtin::Int64BitXor
        | Builtin::Int64BitNot
        | Builtin::Int64FromInt => Some(TypeId::INT64),
        Builtin::FloatFromInt | Builtin::FloatSqrt => Some(TypeId::FLOAT),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::licm;
    use crate::build::*;
    use crate::intrinsics::Builtin;
    use crate::ir::{BinOp, Expr, Module, OpTy, Type, TypeId};
    use crate::verify;

    #[test]
    fn hoists_invariant_array_size_and_scalar_arith() {
        let mut m = Module::new();
        let f = m.declare("sum", true);
        let arr_ty = m.types.intern(Type::Array(TypeId::INT));
        let a = m.local("a", arr_ty);
        let k = m.local("k", TypeId::INT);
        let i = m.local("i", TypeId::INT);
        let acc = m.local("acc", TypeId::INT);

        let arr_size = Expr::Builtin {
            op: Builtin::ArraySize,
            ty_args: vec![TypeId::INT],
            args: vec![Expr::Var(a)],
        };
        let scale = Expr::Binary {
            op: BinOp::Mul,
            ty: OpTy::Int,
            lhs: Box::new(Expr::Var(k)),
            rhs: Box::new(int(3)),
        };
        let cond = Expr::Binary {
            op: BinOp::Ge,
            ty: OpTy::Int,
            lhs: Box::new(Expr::Var(i)),
            rhs: Box::new(arr_size),
        };
        let next_i = Expr::Binary {
            op: BinOp::Add,
            ty: OpTy::Int,
            lhs: Box::new(Expr::Var(i)),
            rhs: Box::new(int(1)),
        };
        let next_acc = Expr::Binary {
            op: BinOp::Add,
            ty: OpTy::Int,
            lhs: Box::new(Expr::Var(acc)),
            rhs: Box::new(scale),
        };
        let loop_expr = Expr::Loop {
            vars: vec![i, acc],
            inits: vec![int(0), int(0)],
            body: Box::new(Expr::If {
                cond: Box::new(cond),
                then: Box::new(Expr::Var(acc)),
                else_: Box::new(Expr::Recur(vec![next_i, next_acc])),
            }),
        };
        m.define(f, vec![a, k], TypeId::INT, loop_expr);

        assert!(verify(&m).is_ok());
        let stats = licm(&mut m);
        assert_eq!(stats.licm, 2, "expected Array.size(a) and k * 3 hoisted");
        assert!(verify(&m).is_ok());
        // Second run is idempotent.
        let again = licm(&mut m);
        assert_eq!(again.licm, 0);
    }

    #[test]
    fn preserves_in_range_bounds_guard_array_size() {
        let mut m = Module::new();
        let f = m.declare("read", true);
        let arr_ty = m.types.intern(Type::Array(TypeId::INT));
        let a = m.local("a", arr_ty);
        let i = m.local("i", TypeId::INT);
        let x = m.local("x", TypeId::INT);

        let guard = Expr::Binary {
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
        };
        let load = Expr::Let {
            var: x,
            value: Box::new(Expr::Builtin {
                op: Builtin::ArrayLoadUnchecked,
                ty_args: vec![TypeId::INT],
                args: vec![Expr::Var(a), Expr::Var(i)],
            }),
            body: Box::new(Expr::Var(x)),
        };
        let loop_expr = Expr::Loop {
            vars: vec![i],
            inits: vec![int(0)],
            body: Box::new(Expr::If {
                cond: Box::new(guard),
                then: Box::new(load),
                else_: Box::new(int(0)),
            }),
        };
        m.define(f, vec![a], TypeId::INT, loop_expr);

        let stats = licm(&mut m);
        assert_eq!(stats.licm, 0, "must leave in_range bounds guard intact");
        assert!(verify(&m).is_ok());
    }
}
