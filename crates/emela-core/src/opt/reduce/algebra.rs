//! Algebraic reduction: the Bool laws that remove a constant side of `&&`, `||`, `if` and `!!`,
//! and the integer identity laws that remove a constant side of `+`, `-`, `*` and `/`.
//!
//! The rewrite is bottom-up: the children of a node are reduced first, so a literal a child
//! produced (a comparison folded by [`super::fold`], an arm taken by this rule) decides its
//! parent in the same sweep.
//!
//! A side this rule removes was either never evaluated (`false && e`, `true || e`: `&&` and `||`
//! short-circuit) or is a literal (the left side of `true && e`, the condition of an `if`). The
//! one remaining removal is the left side of `e && false` / `e || true`: it *is* evaluated today,
//! so it may only be dropped when it is trivial ([`subst::is_trivial`]) — otherwise its effect,
//! failure, suspension or defect would disappear with it.
//!
//! The integer laws are the same shape: the constant side is a literal, and the other side is
//! kept, so it is evaluated exactly once, at the same point. They apply only to the integer
//! types (`Int`, `Int64`, `UInt8`, `UInt`, `UInt64`), whose `+`, `-`, `*` and `/` wrap in two's
//! complement (spec `[target.number]`, as [`super::fold`] states), so no overflow defect is
//! lost, and a divisor of the literal `1` raises no defect. They do not apply to `Float`:
//! `x + 0.0` maps `-0.0` to `+0.0`, `x * 1.0` and `x / 1.0` may canonicalise a NaN payload on
//! a target, and a `Float` literal cannot tell `+0.0` from `-0.0` apart. [`super::fold`]
//! refuses Float arithmetic for the same reasons.
//!
//! # Contract
//!
//! ```text
//! Rule ID: algebra (algebraic reduction)
//! Theory: the algebraic laws of Bool and of wrapping integer arithmetic, restricted to the
//!         sides a short-circuit or a literal shows are not evaluated, or whose identity no
//!         defect or bit pattern depends on
//! Equation: true && e → e, false && e → false, e && true → e, e && false → false (e trivial),
//!           false || e → e, true || e → true, e || false → e, e || true → true (e trivial),
//!           if true then a else b → a, if false then a else b → b,
//!           if c then true else false → c, if c then false else true → !c,
//!           !!e → e,
//!           x + 0 → x, 0 + x → x, x - 0 → x, x * 1 → x, 1 * x → x, x / 1 → x
//!           (the integer laws over `Int`, `Int64`, `UInt8`, `UInt` and `UInt64` only)
//! Preconditions: `&&` and `||` are `OpTy::Bool` and evaluate their right side only when the left
//!                side does not decide the result. The left side of `e && false` or `e || true`
//!                is `subst::is_trivial`. An `if` condition is a Bool literal, or its arms are
//!                the Bool literals `true`/`false` in some order. Both nodes of `!!e` are
//!                `UnOp::Not` of `OpTy::Bool`. An integer operation's type is one of the integer
//!                `OpTy`s and its constant literal is of that type's variant: `0` for `+`/`-`,
//!                `1` for `*`/`/`. Integer arithmetic wraps (spec `[target.number]`), so an
//!                overflow is not a defect the rewrite could lose, and a divisor of `1` is not
//!                a defect either. No Float operation is a candidate: `x + 0.0` changes
//!                `-0.0` to `+0.0`, and `x * 1.0` / `x / 1.0` may canonicalise a NaN payload,
//!                which the bit-identical Float contract forbids ([`super::fold`] makes the
//!                same refusal).
//! Postconditions: the operation or `if` and its constant operand or literal condition are gone;
//!                 the remaining expression is the side that was already there, unchanged and of
//!                 the same type — or, for `if c then false else true`, that condition under a
//!                 single `OpTy::Bool` `Not`. The replacement is not reduced again in the
//!                 same sweep: for `if !x then false else true` it is `!!x`, which the next
//!                 sweep reduces to `x`. The pipeline runs sweeps to a fixed point, so its
//!                 output contains no such `!!e` built this way.
//! Preserves: evaluation order, effects, failures, suspension points, drop points. The removed
//!            side was either a literal, never evaluated because of the short-circuit, or trivial
//!            by the precondition. The kept side is evaluated exactly once, at the same point:
//!            for `0 + x` the literal before it had no effect, and the `Not` of
//!            `if c then false else true` is total and runs no code of the program.
//! Deopt: `e && false` and `e || true` whose left side is not trivial keep the evaluation of
//!        that side. Such sites are counted in `RuleStats::deopt`. A condition that is not a Bool literal, a `Not` whose type is not
//!        Bool, an `&&`/`||` whose operand type is not Bool, and a numeric identity shape over
//!        `Float` (or over a literal whose variant does not match the operation type) are not
//!        candidates.
//! Budget: strictly smaller: one operation or `if` node and its constant operand, literal
//!         condition or literal arm disappear, and no subexpression is copied.
//! Measures: [`crate::opt::Stats::algebra`].
//! ```
//!
//! # Status
//!
//! A7/PR-016 implements the Bool laws of the pipeline. The integer identity laws and the
//! `if c then true else false` laws keep the non-constant side, so they need no triviality
//! precondition. Laws that would drop the non-constant side (`x * 0`, `x % 1`, absorption)
//! are not part of this rule: dropping a side is only sound behind the `subst::is_trivial`
//! gate of `e && false`, and no site needs them yet.

use crate::ir::{BinOp, Expr, Lit, Module, OpTy, UnOp};
use crate::opt::{RuleStats, each_body};

use super::subst;

/// Applies the algebraic laws that remove a constant side of a Bool or integer operation.
pub(in crate::opt) fn algebra(m: &mut Module) -> RuleStats {
    let mut stats = RuleStats::default();
    each_body(m, &mut |_, e| rewrite(e, &mut stats));
    stats
}

/// Rewrites `e` bottom-up: children first, then the node they may have made constant.
fn rewrite(e: &mut Expr, stats: &mut RuleStats) {
    crate::tail::for_each_child_mut(e, &mut |child| rewrite(child, stats));
    match law(e) {
        Outcome::Rewritten(replacement) => {
            debug_assert!(
                subst::size(&replacement) < subst::size(e),
                "an algebraic law must not grow the expression"
            );
            *e = replacement;
            stats.applied += 1;
        }
        Outcome::Deopt => stats.deopt += 1,
        Outcome::Keep => {}
    }
}

/// What [`law`] decided about one node.
enum Outcome {
    /// The node is the expression the law gives.
    Rewritten(Expr),
    /// The node matches a law whose precondition is not met; it stays as it is.
    Deopt,
    /// The node is not one the laws rewrite.
    Keep,
}

/// The expression `e` reduces to, when one of the Bool laws applies.
fn law(e: &Expr) -> Outcome {
    match e {
        Expr::Binary {
            op: BinOp::And,
            ty: OpTy::Bool,
            lhs,
            rhs,
        } => match (bool_lit(lhs), bool_lit(rhs)) {
            // The right side is not evaluated, before or after.
            (Some(true), _) => Outcome::Rewritten((**rhs).clone()),
            (Some(false), _) => Outcome::Rewritten(bool_expr(false)),
            // `e` is evaluated either way; its value decides.
            (_, Some(true)) => Outcome::Rewritten((**lhs).clone()),
            // Dropping `e` must not drop an effect, a failure or a defect.
            (_, Some(false)) if subst::is_trivial(lhs) => Outcome::Rewritten(bool_expr(false)),
            (_, Some(false)) => Outcome::Deopt,
            _ => Outcome::Keep,
        },
        Expr::Binary {
            op: BinOp::Or,
            ty: OpTy::Bool,
            lhs,
            rhs,
        } => match (bool_lit(lhs), bool_lit(rhs)) {
            (Some(false), _) => Outcome::Rewritten((**rhs).clone()),
            (Some(true), _) => Outcome::Rewritten(bool_expr(true)),
            (_, Some(false)) => Outcome::Rewritten((**lhs).clone()),
            (_, Some(true)) if subst::is_trivial(lhs) => Outcome::Rewritten(bool_expr(true)),
            (_, Some(true)) => Outcome::Deopt,
            _ => Outcome::Keep,
        },
        Expr::If { cond, then, else_ } => match (bool_lit(cond), bool_lit(then), bool_lit(else_)) {
            (Some(true), _, _) => Outcome::Rewritten((**then).clone()),
            (Some(false), _, _) => Outcome::Rewritten((**else_).clone()),
            // `cond` is evaluated exactly once either way, and the literal arms do nothing.
            (None, Some(true), Some(false)) => Outcome::Rewritten((**cond).clone()),
            (None, Some(false), Some(true)) => Outcome::Rewritten(Expr::Unary {
                op: UnOp::Not,
                ty: OpTy::Bool,
                operand: cond.clone(),
            }),
            _ if subst::is_trivial(cond) && subst::expr_eq_exact(then, else_) => {
                Outcome::Rewritten((**then).clone())
            }
            _ => Outcome::Keep,
        },
        Expr::Binary {
            op: BinOp::Eq,
            ty: OpTy::Bool,
            lhs,
            rhs,
        } => match (bool_lit(lhs), bool_lit(rhs)) {
            (Some(true), _) => Outcome::Rewritten((**rhs).clone()),
            (_, Some(true)) => Outcome::Rewritten((**lhs).clone()),
            (Some(false), _) => Outcome::Rewritten(Expr::Unary {
                op: UnOp::Not,
                ty: OpTy::Bool,
                operand: rhs.clone(),
            }),
            (_, Some(false)) => Outcome::Rewritten(Expr::Unary {
                op: UnOp::Not,
                ty: OpTy::Bool,
                operand: lhs.clone(),
            }),
            _ if same_var(lhs, rhs) => Outcome::Rewritten(bool_expr(true)),
            _ => Outcome::Keep,
        },
        Expr::Binary {
            op: BinOp::Ne,
            ty: OpTy::Bool,
            lhs,
            rhs,
        } => match (bool_lit(lhs), bool_lit(rhs)) {
            (Some(false), _) => Outcome::Rewritten((**rhs).clone()),
            (_, Some(false)) => Outcome::Rewritten((**lhs).clone()),
            (Some(true), _) => Outcome::Rewritten(Expr::Unary {
                op: UnOp::Not,
                ty: OpTy::Bool,
                operand: rhs.clone(),
            }),
            (_, Some(true)) => Outcome::Rewritten(Expr::Unary {
                op: UnOp::Not,
                ty: OpTy::Bool,
                operand: lhs.clone(),
            }),
            _ if same_var(lhs, rhs) => Outcome::Rewritten(bool_expr(false)),
            _ => Outcome::Keep,
        },
        // Integer algebraic identities (never Float, because of -0.0 and NaN).
        Expr::Binary { op, ty, lhs, rhs } if is_int_ty(*ty) => match op {
            BinOp::Add => {
                if is_zero_lit(lhs, *ty) {
                    Outcome::Rewritten((**rhs).clone())
                } else if is_zero_lit(rhs, *ty) {
                    Outcome::Rewritten((**lhs).clone())
                } else {
                    Outcome::Keep
                }
            }
            BinOp::Sub => {
                if is_zero_lit(rhs, *ty) {
                    Outcome::Rewritten((**lhs).clone())
                } else if same_var(lhs, rhs) {
                    Outcome::Rewritten(zero_lit(*ty))
                } else {
                    Outcome::Keep
                }
            }
            BinOp::Mul => {
                if is_one_lit(lhs, *ty) {
                    Outcome::Rewritten((**rhs).clone())
                } else if is_one_lit(rhs, *ty) {
                    Outcome::Rewritten((**lhs).clone())
                } else if (is_zero_lit(lhs, *ty) && subst::is_trivial(rhs))
                    || (is_zero_lit(rhs, *ty) && subst::is_trivial(lhs))
                {
                    Outcome::Rewritten(zero_lit(*ty))
                } else {
                    Outcome::Keep
                }
            }
            BinOp::Div => {
                if is_one_lit(rhs, *ty) {
                    Outcome::Rewritten((**lhs).clone())
                } else {
                    Outcome::Keep
                }
            }
            BinOp::Rem => {
                if is_one_lit(rhs, *ty) && subst::is_trivial(lhs) {
                    Outcome::Rewritten(zero_lit(*ty))
                } else {
                    Outcome::Keep
                }
            }
            BinOp::Eq | BinOp::Le | BinOp::Ge if same_var(lhs, rhs) => {
                Outcome::Rewritten(bool_expr(true))
            }
            BinOp::Ne | BinOp::Lt | BinOp::Gt if same_var(lhs, rhs) => {
                Outcome::Rewritten(bool_expr(false))
            }
            _ => Outcome::Keep,
        },
        // `!!e` is `e`: both are Bool, and nothing is evaluated between the two `!`s.
        Expr::Unary {
            op: UnOp::Not,
            ty: OpTy::Bool,
            operand,
        } => match &**operand {
            Expr::Unary {
                op: UnOp::Not,
                ty: OpTy::Bool,
                operand,
            } => Outcome::Rewritten((**operand).clone()),
            _ => Outcome::Keep,
        },
        _ => Outcome::Keep,
    }
}

fn is_int_ty(ty: OpTy) -> bool {
    matches!(
        ty,
        OpTy::Int | OpTy::Int64 | OpTy::UInt8 | OpTy::UInt | OpTy::UInt64
    )
}

fn is_zero_lit(e: &Expr, ty: OpTy) -> bool {
    matches!(
        (ty, e),
        (OpTy::Int, Expr::Lit(Lit::Int(0)))
            | (OpTy::Int64, Expr::Lit(Lit::Int64(0)))
            | (OpTy::UInt8, Expr::Lit(Lit::UInt8(0)))
            | (OpTy::UInt, Expr::Lit(Lit::UInt(0)))
            | (OpTy::UInt64, Expr::Lit(Lit::UInt64(0)))
    )
}

fn is_one_lit(e: &Expr, ty: OpTy) -> bool {
    matches!(
        (ty, e),
        (OpTy::Int, Expr::Lit(Lit::Int(1)))
            | (OpTy::Int64, Expr::Lit(Lit::Int64(1)))
            | (OpTy::UInt8, Expr::Lit(Lit::UInt8(1)))
            | (OpTy::UInt, Expr::Lit(Lit::UInt(1)))
            | (OpTy::UInt64, Expr::Lit(Lit::UInt64(1)))
    )
}

fn zero_lit(ty: OpTy) -> Expr {
    Expr::Lit(match ty {
        OpTy::Int => Lit::Int(0),
        OpTy::Int64 => Lit::Int64(0),
        OpTy::UInt8 => Lit::UInt8(0),
        OpTy::UInt => Lit::UInt(0),
        OpTy::UInt64 => Lit::UInt64(0),
        _ => unreachable!(),
    })
}

fn same_var(lhs: &Expr, rhs: &Expr) -> bool {
    matches!((lhs, rhs), (Expr::Var(a), Expr::Var(b)) if a == b)
}

/// A Bool literal expression.
fn bool_expr(value: bool) -> Expr {
    Expr::Lit(Lit::Bool(value))
}

/// The Bool literal `e` is, if it is one.
fn bool_lit(e: &Expr) -> Option<bool> {
    match e {
        Expr::Lit(Lit::Bool(b)) => Some(*b),
        _ => None,
    }
}

/// The integer literal `e` is, when its variant is the one `ty` names: `Some(0)` and `Some(1)`
/// are the identities of the integer laws. A Float, Bool or String literal, and a literal of
/// another integer type, are `None` here — never a candidate. The value is widened to `i128`,
/// which holds every literal of the five integer types.
fn integer_const(e: &Expr, ty: OpTy) -> Option<i128> {
    match (ty, e) {
        (OpTy::Int, Expr::Lit(Lit::Int(v))) => Some(i128::from(*v)),
        (OpTy::Int64, Expr::Lit(Lit::Int64(v))) => Some(i128::from(*v)),
        (OpTy::UInt8, Expr::Lit(Lit::UInt8(v))) => Some(i128::from(*v)),
        (OpTy::UInt, Expr::Lit(Lit::UInt(v))) => Some(i128::from(*v)),
        (OpTy::UInt64, Expr::Lit(Lit::UInt64(v))) => Some(i128::from(*v)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{bool, int};

    fn binary(op: BinOp, ty: OpTy, lhs: Expr, rhs: Expr) -> Expr {
        Expr::Binary {
            op,
            ty,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        }
    }

    fn unary(op: UnOp, ty: OpTy, operand: Expr) -> Expr {
        Expr::Unary {
            op,
            ty,
            operand: Box::new(operand),
        }
    }

    fn if_(cond: Expr, then: Expr, else_: Expr) -> Expr {
        Expr::If {
            cond: Box::new(cond),
            then: Box::new(then),
            else_: Box::new(else_),
        }
    }

    fn string(s: &str) -> Expr {
        Expr::Lit(Lit::String(s.to_owned()))
    }

    /// A literal condition selects its arm whatever the arm is, the empty string included.
    #[test]
    fn a_literal_condition_selects_any_arm() {
        assert!(matches!(
            law(&if_(bool(true), string(""), string(","))),
            Outcome::Rewritten(Expr::Lit(Lit::String(s))) if s.is_empty()
        ));
        assert!(matches!(
            law(&if_(bool(false), string(","), string(""))),
            Outcome::Rewritten(Expr::Lit(Lit::String(s))) if s.is_empty()
        ));
        assert!(matches!(
            law(&if_(bool(true), string("a"), string(""))),
            Outcome::Rewritten(Expr::Lit(Lit::String(s))) if s == "a"
        ));
        assert!(matches!(
            law(&if_(bool(false), string(""), string("b"))),
            Outcome::Rewritten(Expr::Lit(Lit::String(s))) if s == "b"
        ));
    }

    /// Both `!`s must be the Bool one; a double negation of anything else is left alone.
    #[test]
    fn only_a_bool_double_negation_is_its_operand() {
        let e = unary(UnOp::Not, OpTy::Bool, unary(UnOp::Not, OpTy::Int, int(1)));
        assert!(matches!(law(&e), Outcome::Keep));
        let e = unary(UnOp::Not, OpTy::Int, unary(UnOp::Not, OpTy::Int, int(1)));
        assert!(matches!(law(&e), Outcome::Keep));
    }

    /// A constant on both sides is decided by the left side, as the short-circuit does.
    #[test]
    fn a_constant_left_side_decides() {
        assert!(matches!(
            law(&binary(BinOp::And, OpTy::Bool, bool(true), bool(false))),
            Outcome::Rewritten(Expr::Lit(Lit::Bool(false)))
        ));
        assert!(matches!(
            law(&binary(BinOp::Or, OpTy::Bool, bool(true), bool(false))),
            Outcome::Rewritten(Expr::Lit(Lit::Bool(true)))
        ));
    }

    /// A variable read to stand for the side a law keeps.
    fn read(m: &mut Module, hint: &str, ty: crate::ir::TypeId) -> Expr {
        Expr::Var(m.local(hint, ty))
    }

    /// Under wrapping arithmetic `0` and `1` are identities on every integer type: the kept
    /// side is the expression itself, smaller by the operation and the literal.
    #[test]
    fn integer_identities_keep_the_other_side() {
        use crate::build::{int64, uint, uint8, uint64};
        let mut m = Module::new();
        let x = read(&mut m, "x", crate::ir::TypeId::INT);
        let types: [(OpTy, Expr, Expr); 5] = [
            (OpTy::Int, int(0), int(1)),
            (OpTy::Int64, int64(0), int64(1)),
            (OpTy::UInt8, uint8(0), uint8(1)),
            (OpTy::UInt, uint(0), uint(1)),
            (OpTy::UInt64, uint64(0), uint64(1)),
        ];
        for (ty, zero, one) in types {
            let cases = [
                binary(BinOp::Add, ty, x.clone(), zero.clone()),
                binary(BinOp::Add, ty, zero.clone(), x.clone()),
                binary(BinOp::Sub, ty, x.clone(), zero.clone()),
                binary(BinOp::Mul, ty, x.clone(), one.clone()),
                binary(BinOp::Mul, ty, one.clone(), x.clone()),
                binary(BinOp::Div, ty, x.clone(), one.clone()),
            ];
            for e in cases {
                assert!(
                    matches!(law(&e), Outcome::Rewritten(ref r) if *r == x),
                    "{e:?} over {ty:?}"
                );
            }
        }
    }

    /// The shapes next to the identities are not identities: `0 - x` is a negation, effectful
    /// `call() * 0` would drop `call()`, and no other constant is an identity.
    #[test]
    fn non_identity_integer_shapes_are_kept() {
        let mut m = Module::new();
        let x = read(&mut m, "x", crate::ir::TypeId::INT);
        let f = m.declare("f", false);
        let call = Expr::Call {
            callee: crate::ir::Callee::Direct {
                f,
                ty_args: Vec::new(),
            },
            args: Vec::new(),
            fails: true,
            suspends: false,
        };
        for e in [
            binary(BinOp::Sub, OpTy::Int, int(0), x.clone()),
            binary(BinOp::Add, OpTy::Int, x.clone(), int(1)),
            binary(BinOp::Add, OpTy::Int, int(1), x.clone()),
            binary(BinOp::Mul, OpTy::Int, call, int(0)),
            binary(BinOp::Mul, OpTy::Int, x.clone(), int(2)),
            binary(BinOp::Div, OpTy::Int, x.clone(), int(2)),
            binary(BinOp::Div, OpTy::Int, int(1), x.clone()),
            // A literal of another integer type is not this operation's constant.
            binary(BinOp::Add, OpTy::Int, x.clone(), crate::build::int64(0)),
        ] {
            assert!(matches!(law(&e), Outcome::Keep), "{e:?}");
        }
        // A trivial `x * 0` reduces to `0`.
        assert!(matches!(
            law(&binary(BinOp::Mul, OpTy::Int, x, int(0))),
            Outcome::Rewritten(Expr::Lit(Lit::Int(0)))
        ));
    }

    /// Float identities are not identities on the bit pattern: `-0.0 + 0.0` is `+0.0`, and
    /// `x * 1.0` / `x / 1.0` may canonicalise a NaN payload. A `Float` literal cannot tell
    /// `+0.0` from `-0.0`, so no Float shape is a candidate, `-0.0` included.
    #[test]
    fn float_identity_shapes_are_not_candidates() {
        use crate::build::float;
        let mut m = Module::new();
        let x = read(&mut m, "x", crate::ir::TypeId::FLOAT);
        for e in [
            binary(BinOp::Add, OpTy::Float, x.clone(), float(0.0)),
            binary(BinOp::Add, OpTy::Float, x.clone(), float(-0.0)),
            binary(BinOp::Add, OpTy::Float, float(0.0), x.clone()),
            binary(BinOp::Sub, OpTy::Float, x.clone(), float(0.0)),
            binary(BinOp::Mul, OpTy::Float, x.clone(), float(1.0)),
            binary(BinOp::Mul, OpTy::Float, float(1.0), x.clone()),
            binary(BinOp::Div, OpTy::Float, x.clone(), float(1.0)),
        ] {
            assert!(matches!(law(&e), Outcome::Keep), "{e:?}");
        }
    }

    /// A side that may do something is the replacement itself: one copy of the call, at the
    /// same point, evaluated once — for the integer laws and for the `if` law alike.
    #[test]
    fn an_effectful_side_is_kept_exactly_once() {
        let mut m = Module::new();
        let f = m.declare("f", false);
        let call = Expr::Call {
            callee: crate::ir::Callee::Direct {
                f,
                ty_args: Vec::new(),
            },
            args: Vec::new(),
            fails: true,
            suspends: false,
        };
        for e in [
            binary(BinOp::Add, OpTy::Int, call.clone(), int(0)),
            binary(BinOp::Mul, OpTy::Int, int(1), call.clone()),
            if_(call.clone(), bool(true), bool(false)),
        ] {
            assert!(
                matches!(law(&e), Outcome::Rewritten(ref r) if *r == call),
                "{e:?}"
            );
        }
        // The negated form keeps the one call under a single `!`.
        let e = if_(call.clone(), bool(false), bool(true));
        assert!(matches!(
            law(&e),
            Outcome::Rewritten(Expr::Unary {
                op: UnOp::Not,
                ty: OpTy::Bool,
                operand,
            }) if *operand == call
        ));
    }

    /// `if c then true else false` is `c` and `if c then false else true` is `!c`; an `if`
    /// with an effectful condition whose arms are equal keeps the condition, while a trivial
    /// condition collapses to the common arm.
    #[test]
    fn a_bool_if_is_its_condition_or_its_negation() {
        let mut m = Module::new();
        let c = read(&mut m, "c", crate::ir::TypeId::BOOL);
        let f = m.declare("f", false);
        let call = Expr::Call {
            callee: crate::ir::Callee::Direct {
                f,
                ty_args: Vec::new(),
            },
            args: Vec::new(),
            fails: true,
            suspends: false,
        };
        assert!(matches!(
            law(&if_(c.clone(), bool(true), bool(false))),
            Outcome::Rewritten(ref r) if *r == c
        ));
        assert!(matches!(
            law(&if_(c.clone(), bool(false), bool(true))),
            Outcome::Rewritten(Expr::Unary {
                op: UnOp::Not,
                ty: OpTy::Bool,
                operand,
            }) if *operand == c
        ));
        for e in [
            if_(call.clone(), bool(true), bool(true)),
            if_(call, bool(false), bool(false)),
        ] {
            assert!(matches!(law(&e), Outcome::Keep), "{e:?}");
        }
        assert!(matches!(
            law(&if_(c.clone(), bool(true), bool(true))),
            Outcome::Rewritten(Expr::Lit(Lit::Bool(true)))
        ));
        assert!(matches!(
            law(&if_(c, bool(false), bool(false))),
            Outcome::Rewritten(Expr::Lit(Lit::Bool(false)))
        ));
    }

    /// `if c { 0.0 } else { -0.0 }` must NOT collapse: signed zeros have distinct bit patterns.
    #[test]
    fn if_preserves_distinct_signed_zeros() {
        let mut m = Module::new();
        let c = m.local("c", crate::ir::TypeId::BOOL);
        let e = if_(
            Expr::Var(c),
            Expr::Lit(Lit::Float(0.0)),
            Expr::Lit(Lit::Float(-0.0)),
        );
        assert!(
            matches!(law(&e), Outcome::Keep),
            "if c {{ 0.0 }} else {{ -0.0 }} must be preserved"
        );

        let same_pos = if_(
            Expr::Var(c),
            Expr::Lit(Lit::Float(0.0)),
            Expr::Lit(Lit::Float(0.0)),
        );
        assert!(matches!(
            law(&same_pos),
            Outcome::Rewritten(Expr::Lit(Lit::Float(v))) if v.to_bits() == 0.0f64.to_bits()
        ));

        let same_neg = if_(
            Expr::Var(c),
            Expr::Lit(Lit::Float(-0.0)),
            Expr::Lit(Lit::Float(-0.0)),
        );
        assert!(matches!(
            law(&same_neg),
            Outcome::Rewritten(Expr::Lit(Lit::Float(v))) if v.to_bits() == (-0.0f64).to_bits()
        ));
    }
}
