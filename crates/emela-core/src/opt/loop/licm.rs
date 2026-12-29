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

use rustc_hash::{FxHashMap, FxHashSet};

use crate::intrinsics::Builtin;
use crate::ir::{BinOp, Expr, FnId, Lit, Local, Module, OpTy, TypeId, UnOp};
use crate::opt::PassStats;
use crate::opt::reduce::{Owners, may_hold_finalizer, subst};

use super::{bound_locals, in_range};

/// Maximum invariant expressions hoisted out of a single loop to keep register pressure bounded.
const MAX_HOISTED_PER_LOOP: usize = 16;

/// Tracks per-loop hoisted counts across fixed-point sweeps of [`crate::opt::run_with`] so a loop
/// with more than [`MAX_HOISTED_PER_LOOP`] distinct invariant expressions stops hoisting after
/// reaching its budget instead of hoisting 16 more on every sweep.
#[derive(Default)]
pub(in crate::opt) struct LicmBudget {
    hoisted_by_var: FxHashMap<Local, usize>,
    hoisted_empty: FxHashMap<FnId, usize>,
}

impl LicmBudget {
    fn already_hoisted(&self, fn_id: FnId, vars: &[Local]) -> usize {
        if vars.is_empty() {
            self.hoisted_empty.get(&fn_id).copied().unwrap_or(0)
        } else {
            vars.iter()
                .filter_map(|v| self.hoisted_by_var.get(v).copied())
                .max()
                .unwrap_or(0)
        }
    }

    fn record(&mut self, fn_id: FnId, vars: &[Local], total: usize) {
        if vars.is_empty() {
            self.hoisted_empty.insert(fn_id, total);
        } else {
            for &v in vars {
                self.hoisted_by_var.insert(v, total);
            }
        }
    }
}

/// Hoists pure, total, allocation-free loop-invariant computations out of every `Expr::Loop`.
pub(in crate::opt) fn licm(m: &mut Module) -> PassStats {
    licm_with_budget(m, &mut LicmBudget::default())
}

/// Like [`licm`], sharing per-loop hoist budgets across sweeps via `budget`.
pub(in crate::opt) fn licm_with_budget(m: &mut Module, budget: &mut LicmBudget) -> PassStats {
    let mut stats = PassStats::default();
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    for id in ids {
        let mut body = std::mem::replace(&mut m.functions[id].body, Expr::Lit(Lit::Unit));
        let owners = Owners::of(&body);
        rewrite(m, id, &mut body, &owners, 0, budget, &mut stats);
        m.functions[id].body = body;
    }
    stats
}

fn rewrite(
    m: &mut Module,
    fn_id: FnId,
    e: &mut Expr,
    owners: &Owners,
    depth: u32,
    budget: &mut LicmBudget,
    stats: &mut PassStats,
) {
    let inner_depth = if matches!(e, Expr::Lambda { .. }) {
        depth + 1
    } else {
        depth
    };
    // Bottom-up: hoist out of inner loops first, then outer loops can hoist those bindings further
    // if they are also invariant in the outer loop.
    crate::tail::for_each_child_mut(e, &mut |c| {
        rewrite(m, fn_id, c, owners, inner_depth, budget, stats)
    });

    if !matches!(e, Expr::Loop { .. }) {
        return;
    }

    let Expr::Loop { vars, body, .. } = e else {
        unreachable!()
    };
    let already = budget.already_hoisted(fn_id, vars);
    let remaining = MAX_HOISTED_PER_LOOP.saturating_sub(already);
    if remaining == 0 {
        return;
    }

    let mut inside: FxHashSet<Local> = vars.iter().copied().collect();
    bound_locals(body, &mut inside);

    let mut hoisted: Vec<(Expr, Local)> = Vec::new();
    hoist_in_expr(
        m,
        body,
        &inside,
        owners,
        depth,
        remaining,
        &mut hoisted,
        false,
    );
    if hoisted.is_empty() {
        return;
    }

    budget.record(fn_id, vars, already + hoisted.len());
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
#[allow(clippy::too_many_arguments)]
fn hoist_in_expr(
    m: &mut Module,
    e: &mut Expr,
    inside: &FxHashSet<Local>,
    owners: &Owners,
    depth: u32,
    remaining: usize,
    hoisted: &mut Vec<(Expr, Local)>,
    skip_bounds_size: bool,
) {
    // Do not hoist out of nested lambdas (might evaluate expressions for uncalled closures).
    if matches!(e, Expr::Lambda { .. }) {
        return;
    }

    if let Some(ty) = hoistable_type(m, e, inside, owners, depth, skip_bounds_size) {
        if let Some((_, existing)) = hoisted
            .iter()
            .find(|(prev, _)| subst::expr_eq_exact(prev, e))
        {
            *e = Expr::Var(*existing);
            return;
        }
        if hoisted.len() < remaining {
            let local = m.local("licm", ty);
            let expr = std::mem::replace(e, Expr::Var(local));
            hoisted.push((expr, local));
            return;
        }
    }

    // Preserve `(i >= 0) && (i < Array.size(a))` as an intact bounds-check condition.
    if let Expr::If { cond, then, else_ } = e {
        let is_bounds = in_range(cond).is_some();
        hoist_in_expr(
            m, cond, inside, owners, depth, remaining, hoisted, is_bounds,
        );
        hoist_in_expr(m, then, inside, owners, depth, remaining, hoisted, false);
        hoist_in_expr(m, else_, inside, owners, depth, remaining, hoisted, false);
        return;
    }

    crate::tail::for_each_child_mut(e, &mut |child| {
        hoist_in_expr(
            m,
            child,
            inside,
            owners,
            depth,
            remaining,
            hoisted,
            skip_bounds_size,
        );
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
            is_outer_local(m, *arr, inside, owners, depth).then_some(TypeId::INT)
        }
        Expr::Builtin {
            op: Builtin::BytesSize,
            args,
            ..
        } => {
            let [Expr::Var(b)] = args.as_slice() else {
                return None;
            };
            is_outer_local(m, *b, inside, owners, depth).then_some(TypeId::INT)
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
            if !is_outer_local(m, *b, inside, owners, depth) {
                return None;
            }
            let base_ty = m.locals[*b].ty;
            // Never move the last read of a record that may hold a finalizer before the loop:
            // Perceus RC would drop the record and run its finalizer before loop side effects.
            if may_hold_finalizer(m, base_ty) {
                return None;
            }
            let def = &m.enums[ctor.enum_id];
            if def.variants.len() != 1 || def.error || def.external {
                return None;
            }
            let variant = &def.variants[ctor.variant];
            let field_ty_raw = *variant.tys.get(*index)?;
            let field_ty = match m.ty(base_ty) {
                crate::ir::Type::Enum(_, type_args) if !type_args.is_empty() => {
                    let args = type_args.clone();
                    m.types.subst(field_ty_raw, &args)
                }
                _ => field_ty_raw,
            };
            if may_hold_finalizer(m, field_ty) {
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
        Expr::Var(v) => is_outer_local(m, *v, inside, owners, depth),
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

fn is_outer_local(
    m: &Module,
    v: Local,
    inside: &FxHashSet<Local>,
    owners: &Owners,
    depth: u32,
) -> bool {
    !inside.contains(&v) && owners.of_local(v) == depth && !may_hold_finalizer(m, m.locals[v].ty)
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

    /// Field reads from a base record whose type may hold a finalizer (external handle, closure,
    /// `Any`, handler, cell) must NOT be hoisted, whereas scalar fields of plain-data records are.
    #[test]
    fn skips_field_hoist_when_base_record_may_hold_finalizer() {
        use crate::ir::{CtorRef, EffectDef, EnumDef, FnType, VariantDef};

        let make_and_run = |second_field: fn(&mut Module) -> TypeId| -> u32 {
            let mut m = Module::new();
            let extra_ty = second_field(&mut m);
            let rec_enum = m.add_enum(EnumDef {
                name: "Rec".to_owned(),
                params: 0,
                variants: vec![VariantDef::named(
                    "Rec",
                    vec![("x", TypeId::INT), ("other", extra_ty)],
                )],
                error: false,
                external: false,
            });
            let rec_ty = m.enum_type(rec_enum, Vec::new());
            let ctor = CtorRef {
                enum_id: rec_enum,
                variant: 0,
            };
            let f = m.declare("run", true);
            let r = m.local("r", rec_ty);
            let n = m.local("n", TypeId::INT);
            let i = m.local("i", TypeId::INT);
            let acc = m.local("acc", TypeId::INT);

            let field_x = Expr::Field {
                base: Box::new(Expr::Var(r)),
                ctor,
                index: 0,
            };
            let loop_expr = Expr::Loop {
                vars: vec![i, acc],
                inits: vec![int(0), int(0)],
                body: Box::new(Expr::If {
                    cond: Box::new(bin(BinOp::Ge, OpTy::Int, var(i), var(n))),
                    then: Box::new(var(acc)),
                    else_: Box::new(Expr::Recur(vec![
                        bin(BinOp::Add, OpTy::Int, var(i), int(1)),
                        bin(BinOp::Add, OpTy::Int, var(acc), field_x),
                    ])),
                }),
            };
            m.define(f, vec![r, n], TypeId::INT, loop_expr);
            assert!(verify(&m).is_ok());
            let stats = licm(&mut m);
            assert!(verify(&m).is_ok());
            stats.licm
        };

        // Plain-data record: hoisting `r.x` is safe.
        assert_eq!(make_and_run(|_| TypeId::FLOAT), 1);
        assert_eq!(make_and_run(|_| TypeId::STRING), 1);

        // External handle field: base record may hold a finalizer -> must NOT hoist `r.x`.
        assert_eq!(
            make_and_run(|m| {
                let ext = m.add_enum(EnumDef {
                    name: "Handle".to_owned(),
                    params: 0,
                    variants: Vec::new(),
                    error: false,
                    external: true,
                });
                m.enum_type(ext, Vec::new())
            }),
            0
        );
        // Closure field: may capture a finalizer -> must NOT hoist `r.x`.
        assert_eq!(
            make_and_run(|m| m.func(FnType::pure(vec![TypeId::INT], TypeId::INT))),
            0
        );
        // `Any` field -> must NOT hoist `r.x`.
        assert_eq!(make_and_run(|_| TypeId::ANY), 0);
        // Handler capability field -> must NOT hoist `r.x`.
        assert_eq!(
            make_and_run(|m| {
                let eff = m.add_effect(EffectDef::new("Res", Vec::new()));
                m.handler(eff)
            }),
            0
        );
        // Mutable cell field -> must NOT hoist `r.x`.
        assert_eq!(make_and_run(|m| m.cell(TypeId::INT)), 0);
    }

    /// A loop with 120 (> 8 * 16) distinct hoistable expressions must stop at
    /// `MAX_HOISTED_PER_LOOP` across sweeps and converge cleanly inside `opt::run` without
    /// tripping the debug convergence assertion.
    #[test]
    fn many_hoistable_expressions_converge_within_budget() {
        let mut m = Module::new();
        let f = m.declare("many", true);
        let k = m.local("k", TypeId::INT);
        let n = m.local("n", TypeId::INT);
        let i = m.local("i", TypeId::INT);
        let acc = m.local("acc", TypeId::INT);

        let mut sum = var(acc);
        for c in 1..=120 {
            let term = bin(BinOp::Mul, OpTy::Int, var(k), int(c));
            sum = bin(BinOp::Add, OpTy::Int, sum, term);
        }
        let loop_expr = Expr::Loop {
            vars: vec![i, acc],
            inits: vec![int(0), int(0)],
            body: Box::new(Expr::If {
                cond: Box::new(bin(BinOp::Ge, OpTy::Int, var(i), var(n))),
                then: Box::new(var(acc)),
                else_: Box::new(Expr::Recur(vec![
                    bin(BinOp::Add, OpTy::Int, var(i), int(1)),
                    sum,
                ])),
            }),
        };
        m.define(f, vec![k, n], TypeId::INT, loop_expr);
        assert!(verify(&m).is_ok());

        let stats = crate::opt::run(&mut m, &crate::opt::CoreFns::default(), true);
        assert_eq!(
            stats.licm,
            super::MAX_HOISTED_PER_LOOP as u32,
            "budget must cap total hoisted bindings per loop across sweeps"
        );
        assert!(verify(&m).is_ok());
    }

    /// `x * 0.0` and `x * -0.0` must NOT be merged by LICM deduplication, while identical
    /// `x * 0.0` occurrences are still merged.
    #[test]
    fn does_not_merge_signed_zeros() {
        let mut m = Module::new();
        let f = m.declare("signed_zero", true);
        let x = m.local("x", TypeId::FLOAT);
        let n = m.local("n", TypeId::INT);
        let i = m.local("i", TypeId::INT);
        let acc = m.local("acc", TypeId::FLOAT);

        let pos_mul = bin(BinOp::Mul, OpTy::Float, var(x), float(0.0));
        let neg_mul = bin(BinOp::Mul, OpTy::Float, var(x), float(-0.0));
        // Interleave with loop-varying `acc` so `x * 0.0` and `x * -0.0` are each maximal
        // invariant subexpressions rather than part of a single larger invariant sum.
        let combined = bin(
            BinOp::Add,
            OpTy::Float,
            bin(
                BinOp::Add,
                OpTy::Float,
                bin(BinOp::Add, OpTy::Float, var(acc), pos_mul.clone()),
                neg_mul,
            ),
            pos_mul,
        );
        let loop_expr = Expr::Loop {
            vars: vec![i, acc],
            inits: vec![int(0), float(0.0)],
            body: Box::new(Expr::If {
                cond: Box::new(bin(BinOp::Ge, OpTy::Int, var(i), var(n))),
                then: Box::new(var(acc)),
                else_: Box::new(Expr::Recur(vec![
                    bin(BinOp::Add, OpTy::Int, var(i), int(1)),
                    combined,
                ])),
            }),
        };
        m.define(f, vec![x, n], TypeId::FLOAT, loop_expr);
        assert!(verify(&m).is_ok());

        let stats = licm(&mut m);
        assert_eq!(
            stats.licm, 2,
            "x * 0.0 and x * -0.0 must be hoisted as 2 distinct locals (duplicate x * 0.0 merged)"
        );
        assert!(verify(&m).is_ok());

        // Inspect the two hoisted `let` values to confirm both +0.0 and -0.0 are preserved.
        let mut bits = Vec::new();
        let mut cur = &m.functions[f].body;
        while let Expr::Let { value, body, .. } = cur {
            if let Expr::Binary { rhs, .. } = value.as_ref()
                && let Expr::Lit(crate::ir::Lit::Float(v)) = rhs.as_ref()
            {
                bits.push(v.to_bits());
            }
            cur = body;
        }
        assert_eq!(bits, vec![0.0f64.to_bits(), (-0.0f64).to_bits()]);
    }
}
