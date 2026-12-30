//! Integer power-of-two strength reduction on Core IR.
//!
//! Replaces expensive division/remainder operations by constant powers of two with bit-exact
//! bitwise/shift operations across all backends (`native`, `wasm`, `js`, `asm`):
//!
//! - Signed `Int` / `Int64` divisibility test:
//!   `(x % 2^k) == 0`  →  `bit_and(x, 2^k - 1) == 0`  (for `k >= 1`, including negative `x` and `MIN`)
//!   `(x % 2^k) != 0`  →  `bit_and(x, 2^k - 1) != 0`
//! - Unsigned `UInt8` / `UInt` / `UInt64`:
//!   `x % 2^k`  →  `bit_and(x, 2^k - 1)`
//!   `x / 2^k`  →  `shift_right(x, k)`
//!
//! Every rewritten divisor is a non-zero power of two (`>= 2`), so neither division-by-zero nor
//! signed `MIN / -1` overflow can occur, and shift amounts satisfy `1 <= k < bit_width`.

use crate::intrinsics::Builtin;
use crate::ir::{BinOp, Expr, Lit, Module, OpTy};
use crate::opt::{RuleStats, each_body};

/// Applies power-of-two strength reduction across every function in `m`.
pub(in crate::opt) fn strength(m: &mut Module) -> RuleStats {
    let mut stats = RuleStats::default();
    each_body(m, &mut |_, body| rewrite(body, &mut stats));
    stats
}

fn rewrite(e: &mut Expr, stats: &mut RuleStats) {
    crate::tail::for_each_child_mut(e, &mut |child| rewrite(child, stats));
    if let Some(replacement) = reduce_node(e) {
        *e = replacement;
        stats.applied += 1;
    }
}

fn reduce_node(e: &Expr) -> Option<Expr> {
    let Expr::Binary { op, ty, lhs, rhs } = e else {
        return None;
    };
    // 1. `(x % 2^k) == 0`, `(x % 2^k) != 0`, `0 == (x % 2^k)`, `0 != (x % 2^k)` for signed ints.
    if matches!(op, BinOp::Eq | BinOp::Ne) && matches!(ty, OpTy::Int | OpTy::Int64) {
        if let Some(rem_masked) = match_signed_pow2_rem(lhs, *ty)
            && is_zero_lit(rhs, *ty)
        {
            return Some(Expr::Binary {
                op: *op,
                ty: *ty,
                lhs: Box::new(rem_masked),
                rhs: rhs.clone(),
            });
        }
        if let Some(rem_masked) = match_signed_pow2_rem(rhs, *ty)
            && is_zero_lit(lhs, *ty)
        {
            return Some(Expr::Binary {
                op: *op,
                ty: *ty,
                lhs: lhs.clone(),
                rhs: Box::new(rem_masked),
            });
        }
    }

    // 2. Unsigned `x % 2^k -> bit_and(x, 2^k - 1)` and `x / 2^k -> shift_right(x, k)`.
    match (op, ty, rhs.as_ref()) {
        (BinOp::Rem, OpTy::UInt8, Expr::Lit(Lit::UInt8(d))) if *d >= 2 && d.is_power_of_two() => {
            Some(Expr::Builtin {
                op: Builtin::UInt8BitAnd,
                ty_args: Vec::new(),
                args: vec![(**lhs).clone(), Expr::Lit(Lit::UInt8(d - 1))],
            })
        }
        (BinOp::Rem, OpTy::UInt, Expr::Lit(Lit::UInt(d))) if *d >= 2 && d.is_power_of_two() => {
            Some(Expr::Builtin {
                op: Builtin::UIntBitAnd,
                ty_args: Vec::new(),
                args: vec![(**lhs).clone(), Expr::Lit(Lit::UInt(d - 1))],
            })
        }
        (BinOp::Rem, OpTy::UInt64, Expr::Lit(Lit::UInt64(d))) if *d >= 2 && d.is_power_of_two() => {
            Some(Expr::Builtin {
                op: Builtin::UInt64BitAnd,
                ty_args: Vec::new(),
                args: vec![(**lhs).clone(), Expr::Lit(Lit::UInt64(d - 1))],
            })
        }
        (BinOp::Div, OpTy::UInt8, Expr::Lit(Lit::UInt8(d))) if *d >= 2 && d.is_power_of_two() => {
            Some(Expr::Builtin {
                op: Builtin::UInt8ShiftRight,
                ty_args: Vec::new(),
                args: vec![
                    (**lhs).clone(),
                    Expr::Lit(Lit::Int(d.trailing_zeros() as i32)),
                ],
            })
        }
        (BinOp::Div, OpTy::UInt, Expr::Lit(Lit::UInt(d))) if *d >= 2 && d.is_power_of_two() => {
            Some(Expr::Builtin {
                op: Builtin::UIntShiftRight,
                ty_args: Vec::new(),
                args: vec![
                    (**lhs).clone(),
                    Expr::Lit(Lit::Int(d.trailing_zeros() as i32)),
                ],
            })
        }
        (BinOp::Div, OpTy::UInt64, Expr::Lit(Lit::UInt64(d))) if *d >= 2 && d.is_power_of_two() => {
            Some(Expr::Builtin {
                op: Builtin::UInt64ShiftRight,
                ty_args: Vec::new(),
                args: vec![
                    (**lhs).clone(),
                    Expr::Lit(Lit::Int(d.trailing_zeros() as i32)),
                ],
            })
        }
        _ => None,
    }
}

fn is_zero_lit(e: &Expr, ty: OpTy) -> bool {
    matches!(
        (ty, e),
        (OpTy::Int, Expr::Lit(Lit::Int(0))) | (OpTy::Int64, Expr::Lit(Lit::Int64(0)))
    )
}

fn match_signed_pow2_rem(e: &Expr, expected_ty: OpTy) -> Option<Expr> {
    let Expr::Binary {
        op: BinOp::Rem,
        ty,
        lhs,
        rhs,
    } = e
    else {
        return None;
    };
    if *ty != expected_ty {
        return None;
    }
    match (ty, rhs.as_ref()) {
        (OpTy::Int, Expr::Lit(Lit::Int(d))) if *d >= 2 && (*d as u32).is_power_of_two() => {
            Some(Expr::Builtin {
                op: Builtin::IntBitAnd,
                ty_args: Vec::new(),
                args: vec![(**lhs).clone(), Expr::Lit(Lit::Int(d - 1))],
            })
        }
        (OpTy::Int64, Expr::Lit(Lit::Int64(d))) if *d >= 2 && (*d as u64).is_power_of_two() => {
            Some(Expr::Builtin {
                op: Builtin::Int64BitAnd,
                ty_args: Vec::new(),
                args: vec![(**lhs).clone(), Expr::Lit(Lit::Int64(d - 1))],
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::strength;
    use crate::build::*;
    use crate::intrinsics::Builtin;
    use crate::ir::{BinOp, Expr, Lit, Module, OpTy, TypeId};
    use crate::verify;

    #[test]
    fn reduces_signed_rem_pow2_eq_zero_to_bit_and() {
        let mut m = Module::new();
        let f = m.declare("is_even", true);
        let x = m.local("x", TypeId::INT);
        let body = Expr::Binary {
            op: BinOp::Eq,
            ty: OpTy::Int,
            lhs: Box::new(Expr::Binary {
                op: BinOp::Rem,
                ty: OpTy::Int,
                lhs: Box::new(Expr::Var(x)),
                rhs: Box::new(int(2)),
            }),
            rhs: Box::new(int(0)),
        };
        m.define(f, vec![x], TypeId::BOOL, body);

        let stats = strength(&mut m);
        assert_eq!(stats.applied, 1);
        assert!(verify(&m).is_ok());
        assert!(matches!(
            &m.functions[f].body,
            Expr::Binary {
                op: BinOp::Eq,
                ty: OpTy::Int,
                lhs,
                rhs,
            } if matches!(
                lhs.as_ref(),
                Expr::Builtin { op: Builtin::IntBitAnd, args, .. }
                if args.len() == 2 && args[1] == Expr::Lit(Lit::Int(1))
            ) && **rhs == Expr::Lit(Lit::Int(0))
        ));
    }

    #[test]
    fn leaves_signed_rem_pow2_eq_nonzero_alone() {
        // `(-3) % 2 == -1`, whereas `(-3) & 1 == 1`, so only `== 0` / `!= 0` is reduced.
        let mut m = Module::new();
        let f = m.declare("rem_one", true);
        let x = m.local("x", TypeId::INT);
        let body = Expr::Binary {
            op: BinOp::Eq,
            ty: OpTy::Int,
            lhs: Box::new(Expr::Binary {
                op: BinOp::Rem,
                ty: OpTy::Int,
                lhs: Box::new(Expr::Var(x)),
                rhs: Box::new(int(2)),
            }),
            rhs: Box::new(int(1)),
        };
        m.define(f, vec![x], TypeId::BOOL, body);

        let stats = strength(&mut m);
        assert_eq!(stats.applied, 0);
    }

    #[test]
    fn reduces_unsigned_div_and_rem_by_pow2() {
        let mut m = Module::new();
        let f = m.declare("uops", true);
        let x = m.local("x", TypeId::UINT);
        let body = Expr::Binary {
            op: BinOp::Add,
            ty: OpTy::UInt,
            lhs: Box::new(Expr::Binary {
                op: BinOp::Div,
                ty: OpTy::UInt,
                lhs: Box::new(Expr::Var(x)),
                rhs: Box::new(Expr::Lit(Lit::UInt(8))),
            }),
            rhs: Box::new(Expr::Binary {
                op: BinOp::Rem,
                ty: OpTy::UInt,
                lhs: Box::new(Expr::Var(x)),
                rhs: Box::new(Expr::Lit(Lit::UInt(16))),
            }),
        };
        m.define(f, vec![x], TypeId::UINT, body);

        let stats = strength(&mut m);
        assert_eq!(stats.applied, 2);
        assert!(verify(&m).is_ok());
    }
}
