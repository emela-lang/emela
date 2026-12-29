//! Scoped Local Value Numbering (LVN), scalar constant/copy propagation, and constant-branch
//! folding on the mid-stage LIR (`Stage::ClosuresConverted`).
//!
//! Because LIR variables are immutable SSA definitions, any pure, total, allocation-free scalar
//! computation (`Prim`, `ArraySize`, `BytesSize`, scalar `Field`/`TupleGet`) dominates every later
//! statement in the same sequence and every nested sequence, even across calls and effects.
//!
//! This eliminates redundant computations produced by lowering (`build(n - 1), build(n - 1)`,
//! `refill(set(a, r - 1, r), r - 1)`, `velocities(attract(..., i + 1), i + 1)`, duplicate
//! `Array.size(a)`, duplicate scalar field reads of immutable records) and folds constant
//! arithmetic/branches exposed by `sra`, `enum_sra`, and `closure_sra`.
//!
//! # Contract
//!
//! - **Preconditions**: `m.stage == Stage::ClosuresConverted` (before `insert_rc` and
//!   `state_machines`).
//! - **Postconditions**: `m` remains at `Stage::ClosuresConverted` and passes `verify_function`.
//! - **Preserves**: evaluation order, effects, failures, defects, `Protect` cleanups, evidence
//!   tables, and reference lifetimes (only scalar `I32`/`I64`/`F64` values are numbered or folded;
//!   `Repr::Ref` definitions are never removed or merged).

use emela_core::{Builtin, CtorRef, Type, TypeId};
use rustc_hash::FxHashMap;

use crate::heap::compact;
use crate::ir::{
    Const, FnId, Function, LabelData, Module, OnFail, Operand, PrimOp, PrimTy, SeqId, Stage, Stmt,
    StmtId, SwitchOn, Term, Value, VarId,
};
use crate::repr::Repr;

/// Runs scoped LVN, scalar constant folding, and constant-condition `If` folding across `m`.
///
/// Returns the number of statements eliminated or folded.
pub(crate) fn run(m: &mut Module) -> u32 {
    if m.stage != Stage::ClosuresConverted {
        return 0;
    }
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    let mut total = 0u32;
    for id in ids {
        let Some(body) = m.functions[id].body else {
            continue;
        };
        let mut f = m.functions[id].clone();
        let mut env = Env::default();
        let mut changed = 0u32;
        visit_seq(&m.core, &mut f, body, &mut env, &mut changed);
        if changed > 0 {
            m.functions[id] = compact(&f);
            super::check_function(m, id);
            total += changed;
        }
    }
    total
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum OpKey {
    Var(VarId),
    Int(i32),
    Int64(i64),
    Float(u64),
    Bool(bool),
}

impl OpKey {
    fn of(o: &Operand) -> Option<Self> {
        match o {
            Operand::Var(v) => Some(OpKey::Var(*v)),
            Operand::Const(Const::Int(n)) => Some(OpKey::Int(*n)),
            Operand::Const(Const::Int64(n)) => Some(OpKey::Int64(*n)),
            Operand::Const(Const::Float(x)) => Some(OpKey::Float(x.to_bits())),
            Operand::Const(Const::Bool(b)) => Some(OpKey::Bool(*b)),
            Operand::Const(Const::String(_) | Const::Unit) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ExprKey {
    Prim(TypeId, u8, u8, Vec<OpKey>),
    ArraySize(VarId),
    BytesSize(VarId),
    ScalarField(TypeId, VarId, CtorRef, usize),
    ScalarTupleGet(TypeId, VarId, usize),
}

#[derive(Default, Clone)]
struct Env {
    /// Scalar variable -> equivalent earlier scalar variable of the exact same `TypeId`.
    var_alias: FxHashMap<VarId, VarId>,
    /// Scalar variable -> known scalar constant of matching `TypeId`.
    var_const: FxHashMap<VarId, Const>,
    /// Bool variable `d = !x` -> `x` (when `x` has `Type::Bool`), for flipping `If(!x)`.
    negated_of: FxHashMap<VarId, VarId>,
    /// Canonical expression key -> earlier variable holding its value.
    table: FxHashMap<ExprKey, VarId>,
}

impl Env {
    fn resolve_var(&self, v: VarId) -> VarId {
        self.var_alias.get(&v).copied().unwrap_or(v)
    }

    fn resolve_operand(&self, o: &Operand) -> Operand {
        match o {
            Operand::Var(v) => {
                let v = self.resolve_var(*v);
                if let Some(c) = self.var_const.get(&v) {
                    Operand::Const(c.clone())
                } else {
                    Operand::Var(v)
                }
            }
            Operand::Const(c) => Operand::Const(c.clone()),
        }
    }
}

fn visit_seq(
    core: &emela_core::Module,
    f: &mut Function,
    seq_id: SeqId,
    env: &mut Env,
    changed: &mut u32,
) {
    let stmts = f.seqs[seq_id].stmts.clone();
    let mut kept: Vec<StmtId> = Vec::with_capacity(stmts.len());

    for sid in stmts {
        // Rewrite operands / variable uses in this statement using current `env`.
        rewrite_stmt_uses(&mut f.stmts[sid], env);

        match f.stmts[sid].clone() {
            Stmt::Let {
                dst: Some(d),
                value,
                on_defect: None,
                on_suspend: None,
            } => {
                let d_ty = f.vars[d].ty;
                let d_repr = f.vars[d].repr;
                if is_scalar_repr(d_repr) {
                    // 1. Check constant / algebraic folding first.
                    if let Some(folded) = simplify_scalar_value(core, f, d_ty, &value) {
                        match folded {
                            Simplified::Const(c) => {
                                if const_matches_ty(core, d_ty, &c) {
                                    env.var_const.insert(d, c.clone());
                                    if let Stmt::Let { value: slot, .. } = &mut f.stmts[sid] {
                                        *slot = Value::Const(c);
                                    }
                                    *changed += 1;
                                    kept.push(sid);
                                    continue;
                                }
                            }
                            Simplified::Alias(existing) => {
                                if f.vars[existing].ty == d_ty && f.vars[existing].repr == d_repr {
                                    env.var_alias.insert(d, existing);
                                    *changed += 1;
                                    continue;
                                }
                            }
                            Simplified::Value(new_val) => {
                                if let Stmt::Let { value: slot, .. } = &mut f.stmts[sid] {
                                    *slot = new_val.clone();
                                }
                                *changed += 1;
                                // Fall through to LVN table with the simplified value.
                                if let Some(key) = expr_key(d_ty, &new_val) {
                                    if let Some(&prev) = env.table.get(&key) {
                                        if f.vars[prev].ty == d_ty && f.vars[prev].repr == d_repr {
                                            env.var_alias.insert(d, prev);
                                            continue;
                                        }
                                    } else {
                                        env.table.insert(key, d);
                                    }
                                }
                                kept.push(sid);
                                continue;
                            }
                        }
                    }

                    // 2. Record `let d = Const(c)` for propagation.
                    if let Value::Const(c) = &value {
                        if const_matches_ty(core, d_ty, c) {
                            env.var_const.insert(d, c.clone());
                        }
                        kept.push(sid);
                        continue;
                    }

                    // 2b. Record `d = !x` (Bool) so `If(d, A, B)` can flip to `If(x, B, A)` and
                    // `!!x` simplifies back to `x`.
                    if let Value::Prim {
                        op: PrimOp::Not,
                        ty: PrimTy::I32,
                        args,
                    } = &value
                        && let [Operand::Var(x)] = args.as_slice()
                        && matches!(core.ty(d_ty), Type::Bool)
                        && matches!(core.ty(f.vars[*x].ty), Type::Bool)
                    {
                        if let Some(&orig) = env.negated_of.get(x) {
                            env.var_alias.insert(d, orig);
                            *changed += 1;
                            continue;
                        }
                        env.negated_of.insert(d, *x);
                    }

                    // 3. Local Value Numbering for pure, total, scalar-producing values.
                    if let Some(key) = expr_key(d_ty, &value) {
                        if let Some(&prev) = env.table.get(&key) {
                            if f.vars[prev].ty == d_ty && f.vars[prev].repr == d_repr {
                                env.var_alias.insert(d, prev);
                                *changed += 1;
                                continue;
                            }
                        } else {
                            env.table.insert(key, d);
                        }
                    }
                }
                kept.push(sid);
            }
            Stmt::If {
                dst,
                cond: Operand::Const(Const::Bool(b)),
                then,
                else_,
            } => {
                let taken = if b { then } else { else_ };
                let label = f.labels.alloc(LabelData {
                    hint: "lvn_if".to_owned(),
                });
                let mut child_env = env.clone();
                visit_seq(core, f, taken, &mut child_env, changed);
                f.stmts[sid] = Stmt::Block {
                    dst,
                    label,
                    body: taken,
                };
                *changed += 1;
                kept.push(sid);
            }
            Stmt::If {
                dst,
                cond: Operand::Var(c),
                then,
                else_,
            } => {
                // Flip `if !x { then } else { else_ }` -> `if x { else_ } else { then }` so the
                // negation can be dropped by DCE.
                let (cond_var, then_seq, else_seq) = if let Some(&orig) = env.negated_of.get(&c) {
                    f.stmts[sid] = Stmt::If {
                        dst,
                        cond: Operand::Var(orig),
                        then: else_,
                        else_: then,
                    };
                    *changed += 1;
                    (orig, else_, then)
                } else {
                    (c, then, else_)
                };
                let is_bool = matches!(core.ty(f.vars[cond_var].ty), Type::Bool);
                let mut e1 = env.clone();
                if is_bool {
                    e1.var_const.insert(cond_var, Const::Bool(true));
                }
                visit_seq(core, f, then_seq, &mut e1, changed);
                let mut e2 = env.clone();
                if is_bool {
                    e2.var_const.insert(cond_var, Const::Bool(false));
                }
                visit_seq(core, f, else_seq, &mut e2, changed);
                kept.push(sid);
            }
            Stmt::If { then, else_, .. } => {
                let mut e1 = env.clone();
                visit_seq(core, f, then, &mut e1, changed);
                let mut e2 = env.clone();
                visit_seq(core, f, else_, &mut e2, changed);
                kept.push(sid);
            }
            Stmt::Switch { cases, default, .. } => {
                for c in cases {
                    let mut ce = env.clone();
                    visit_seq(core, f, c.body, &mut ce, changed);
                }
                if let Some(d) = default {
                    let mut de = env.clone();
                    visit_seq(core, f, d, &mut de, changed);
                }
                kept.push(sid);
            }
            Stmt::Loop { body, .. } | Stmt::Block { body, .. } => {
                let mut be = env.clone();
                visit_seq(core, f, body, &mut be, changed);
                kept.push(sid);
            }
            Stmt::Protect { body, cleanup, .. } => {
                let mut be = env.clone();
                visit_seq(core, f, body, &mut be, changed);
                let mut ce = env.clone();
                visit_seq(core, f, cleanup, &mut ce, changed);
                kept.push(sid);
            }
            Stmt::Let {
                value, on_defect, ..
            } => {
                if let Some(d) = on_defect {
                    let mut de = env.clone();
                    visit_seq(core, f, d, &mut de, changed);
                }
                if let Value::Call { on_fail, .. } | Value::Fiber { on_fail, .. } = value
                    && let Some(OnFail::Handle { body, .. }) = on_fail
                {
                    let mut he = env.clone();
                    visit_seq(core, f, body, &mut he, changed);
                }
                kept.push(sid);
            }
            Stmt::Dup(_) | Stmt::Drop(_) => {
                kept.push(sid);
            }
        }
    }

    f.seqs[seq_id].stmts = kept;
    rewrite_term_uses(&mut f.seqs[seq_id].term, env);
}

enum Simplified {
    Const(Const),
    Alias(VarId),
    Value(Value),
}

fn simplify_scalar_value(
    core: &emela_core::Module,
    f: &Function,
    dst_ty: TypeId,
    value: &Value,
) -> Option<Simplified> {
    let Value::Prim { op, ty, args } = value else {
        return None;
    };
    match (op, ty, args.as_slice()) {
        // Unary constant folding on I32/Pos/I64/Bool
        (PrimOp::Not, PrimTy::I32, [Operand::Const(Const::Bool(b))]) => {
            Some(Simplified::Const(Const::Bool(!b)))
        }
        (PrimOp::Neg, PrimTy::I32 | PrimTy::Pos, [Operand::Const(Const::Int(n))]) => {
            Some(Simplified::Const(Const::Int(n.wrapping_neg())))
        }
        (PrimOp::Neg, PrimTy::I64, [Operand::Const(Const::Int64(n))]) => {
            Some(Simplified::Const(Const::Int64(n.wrapping_neg())))
        }
        // Binary constant folding on signed I32 / Pos
        (
            op,
            PrimTy::I32 | PrimTy::Pos,
            [Operand::Const(Const::Int(a)), Operand::Const(Const::Int(b))],
        ) => fold_i32(*op, *a, *b, core, dst_ty).map(Simplified::Const),
        (
            op,
            PrimTy::I32,
            [
                Operand::Const(Const::Bool(a)),
                Operand::Const(Const::Bool(b)),
            ],
        ) => match op {
            PrimOp::Eq => Some(Simplified::Const(Const::Bool(a == b))),
            PrimOp::Ne => Some(Simplified::Const(Const::Bool(a != b))),
            _ => None,
        },
        (
            op,
            PrimTy::I64,
            [
                Operand::Const(Const::Int64(a)),
                Operand::Const(Const::Int64(b)),
            ],
        ) => fold_i64(*op, *a, *b).map(Simplified::Const),

        // Safe integer identities (never on Float because of -0.0 / NaN)
        (
            PrimOp::Add,
            PrimTy::I32 | PrimTy::Pos | PrimTy::U8 | PrimTy::U32,
            [Operand::Var(v), Operand::Const(Const::Int(0))],
        )
        | (
            PrimOp::Add,
            PrimTy::I32 | PrimTy::Pos | PrimTy::U8 | PrimTy::U32,
            [Operand::Const(Const::Int(0)), Operand::Var(v)],
        )
        | (
            PrimOp::Sub,
            PrimTy::I32 | PrimTy::Pos | PrimTy::U8 | PrimTy::U32,
            [Operand::Var(v), Operand::Const(Const::Int(0))],
        )
        | (
            PrimOp::Mul,
            PrimTy::I32 | PrimTy::Pos | PrimTy::U8 | PrimTy::U32,
            [Operand::Var(v), Operand::Const(Const::Int(1))],
        )
        | (
            PrimOp::Mul,
            PrimTy::I32 | PrimTy::Pos | PrimTy::U8 | PrimTy::U32,
            [Operand::Const(Const::Int(1)), Operand::Var(v)],
        )
        | (
            PrimOp::Div,
            PrimTy::I32 | PrimTy::Pos | PrimTy::U8 | PrimTy::U32,
            [Operand::Var(v), Operand::Const(Const::Int(1))],
        ) => Some(Simplified::Alias(*v)),

        (
            PrimOp::Add,
            PrimTy::I64 | PrimTy::U64,
            [Operand::Var(v), Operand::Const(Const::Int64(0))],
        )
        | (
            PrimOp::Add,
            PrimTy::I64 | PrimTy::U64,
            [Operand::Const(Const::Int64(0)), Operand::Var(v)],
        )
        | (
            PrimOp::Sub,
            PrimTy::I64 | PrimTy::U64,
            [Operand::Var(v), Operand::Const(Const::Int64(0))],
        )
        | (
            PrimOp::Mul,
            PrimTy::I64 | PrimTy::U64,
            [Operand::Var(v), Operand::Const(Const::Int64(1))],
        )
        | (
            PrimOp::Mul,
            PrimTy::I64 | PrimTy::U64,
            [Operand::Const(Const::Int64(1)), Operand::Var(v)],
        )
        | (
            PrimOp::Div,
            PrimTy::I64 | PrimTy::U64,
            [Operand::Var(v), Operand::Const(Const::Int64(1))],
        ) => Some(Simplified::Alias(*v)),

        (
            PrimOp::Mul,
            PrimTy::I32 | PrimTy::Pos,
            [Operand::Var(_), Operand::Const(Const::Int(0))]
            | [Operand::Const(Const::Int(0)), Operand::Var(_)],
        ) if matches!(core.ty(dst_ty), Type::Int) => Some(Simplified::Const(Const::Int(0))),
        (
            PrimOp::Mul,
            PrimTy::I64,
            [Operand::Var(_), Operand::Const(Const::Int64(0))]
            | [Operand::Const(Const::Int64(0)), Operand::Var(_)],
        ) if matches!(core.ty(dst_ty), Type::Int64) => Some(Simplified::Const(Const::Int64(0))),
        (PrimOp::Sub, PrimTy::I32 | PrimTy::Pos, [Operand::Var(a), Operand::Var(b)])
            if a == b && matches!(core.ty(dst_ty), Type::Int) =>
        {
            Some(Simplified::Const(Const::Int(0)))
        }
        (PrimOp::Sub, PrimTy::I64, [Operand::Var(a), Operand::Var(b)])
            if a == b && matches!(core.ty(dst_ty), Type::Int64) =>
        {
            Some(Simplified::Const(Const::Int64(0)))
        }
        (
            PrimOp::Mul,
            PrimTy::I32 | PrimTy::Pos,
            [Operand::Var(v), Operand::Const(Const::Int(-1))]
            | [Operand::Const(Const::Int(-1)), Operand::Var(v)],
        )
        | (
            PrimOp::Sub,
            PrimTy::I32 | PrimTy::Pos,
            [Operand::Const(Const::Int(0)), Operand::Var(v)],
        ) if matches!(core.ty(dst_ty), Type::Int) => Some(Simplified::Value(Value::Prim {
            op: PrimOp::Neg,
            ty: PrimTy::I32,
            args: vec![Operand::Var(*v)],
        })),
        (
            PrimOp::Mul,
            PrimTy::I64,
            [Operand::Var(v), Operand::Const(Const::Int64(-1))]
            | [Operand::Const(Const::Int64(-1)), Operand::Var(v)],
        )
        | (PrimOp::Sub, PrimTy::I64, [Operand::Const(Const::Int64(0)), Operand::Var(v)])
            if matches!(core.ty(dst_ty), Type::Int64) =>
        {
            Some(Simplified::Value(Value::Prim {
                op: PrimOp::Neg,
                ty: PrimTy::I64,
                args: vec![Operand::Var(*v)],
            }))
        }
        (
            PrimOp::Eq | PrimOp::Le | PrimOp::Ge,
            PrimTy::I32 | PrimTy::Pos | PrimTy::I64 | PrimTy::U8 | PrimTy::U32 | PrimTy::U64,
            [Operand::Var(a), Operand::Var(b)],
        ) if a == b && f.vars[*a].repr != Repr::F64 => Some(Simplified::Const(Const::Bool(true))),
        (
            PrimOp::Ne | PrimOp::Lt | PrimOp::Gt,
            PrimTy::I32 | PrimTy::Pos | PrimTy::I64 | PrimTy::U8 | PrimTy::U32 | PrimTy::U64,
            [Operand::Var(a), Operand::Var(b)],
        ) if a == b && f.vars[*a].repr != Repr::F64 => Some(Simplified::Const(Const::Bool(false))),
        _ => None,
    }
}

fn fold_i32(
    op: PrimOp,
    a: i32,
    b: i32,
    core: &emela_core::Module,
    dst_ty: TypeId,
) -> Option<Const> {
    match op {
        PrimOp::Add if matches!(core.ty(dst_ty), Type::Int) => Some(Const::Int(a.wrapping_add(b))),
        PrimOp::Sub if matches!(core.ty(dst_ty), Type::Int) => Some(Const::Int(a.wrapping_sub(b))),
        PrimOp::Mul if matches!(core.ty(dst_ty), Type::Int) => Some(Const::Int(a.wrapping_mul(b))),
        PrimOp::Div if b != 0 && matches!(core.ty(dst_ty), Type::Int) => {
            Some(Const::Int(a.wrapping_div(b)))
        }
        PrimOp::Rem if b != 0 && matches!(core.ty(dst_ty), Type::Int) => {
            Some(Const::Int(a.wrapping_rem(b)))
        }
        PrimOp::Eq => Some(Const::Bool(a == b)),
        PrimOp::Ne => Some(Const::Bool(a != b)),
        PrimOp::Lt => Some(Const::Bool(a < b)),
        PrimOp::Le => Some(Const::Bool(a <= b)),
        PrimOp::Gt => Some(Const::Bool(a > b)),
        PrimOp::Ge => Some(Const::Bool(a >= b)),
        _ => None,
    }
}

fn fold_i64(op: PrimOp, a: i64, b: i64) -> Option<Const> {
    match op {
        PrimOp::Add => Some(Const::Int64(a.wrapping_add(b))),
        PrimOp::Sub => Some(Const::Int64(a.wrapping_sub(b))),
        PrimOp::Mul => Some(Const::Int64(a.wrapping_mul(b))),
        PrimOp::Div if b != 0 => Some(Const::Int64(a.wrapping_div(b))),
        PrimOp::Rem if b != 0 => Some(Const::Int64(a.wrapping_rem(b))),
        PrimOp::Eq => Some(Const::Bool(a == b)),
        PrimOp::Ne => Some(Const::Bool(a != b)),
        PrimOp::Lt => Some(Const::Bool(a < b)),
        PrimOp::Le => Some(Const::Bool(a <= b)),
        PrimOp::Gt => Some(Const::Bool(a > b)),
        PrimOp::Ge => Some(Const::Bool(a >= b)),
        _ => None,
    }
}

fn expr_key(dst_ty: TypeId, value: &Value) -> Option<ExprKey> {
    match value {
        Value::Prim { op, ty, args }
            if !matches!(op, PrimOp::Div | PrimOp::Rem) && *ty != PrimTy::String =>
        {
            let mut keys: Vec<OpKey> = args.iter().map(OpKey::of).collect::<Option<_>>()?;
            // Canonicalize commutative integer/bool ops (never Float, to preserve NaN payloads).
            if keys.len() == 2
                && *ty != PrimTy::F64
                && matches!(op, PrimOp::Add | PrimOp::Mul | PrimOp::Eq | PrimOp::Ne)
                && op_key_order(&keys[1], &keys[0])
            {
                keys.swap(0, 1);
            }
            Some(ExprKey::Prim(dst_ty, *op as u8, *ty as u8, keys))
        }
        Value::Builtin {
            op: Builtin::ArraySize,
            args,
        } => match args.as_slice() {
            [Operand::Var(a)] => Some(ExprKey::ArraySize(*a)),
            _ => None,
        },
        Value::Builtin {
            op: Builtin::BytesSize,
            args,
        } => match args.as_slice() {
            [Operand::Var(b)] => Some(ExprKey::BytesSize(*b)),
            _ => None,
        },
        Value::Field { base, ctor, index } => {
            Some(ExprKey::ScalarField(dst_ty, *base, *ctor, *index))
        }
        Value::TupleGet { base, index } => Some(ExprKey::ScalarTupleGet(dst_ty, *base, *index)),
        _ => None,
    }
}

fn op_key_order(a: &OpKey, b: &OpKey) -> bool {
    let rank = |k: &OpKey| match k {
        OpKey::Var(v) => (0u8, u64::from(v.into_raw().into_u32())),
        OpKey::Int(n) => (1, *n as u32 as u64),
        OpKey::Int64(n) => (2, *n as u64),
        OpKey::Float(bits) => (3, *bits),
        OpKey::Bool(b) => (4, u64::from(*b)),
    };
    rank(a) < rank(b)
}

fn is_scalar_repr(repr: Repr) -> bool {
    matches!(repr, Repr::I32 | Repr::I64 | Repr::F64)
}

fn const_matches_ty(core: &emela_core::Module, ty: TypeId, c: &Const) -> bool {
    matches!(
        (core.ty(ty), c),
        (Type::Int, Const::Int(_))
            | (Type::Bool, Const::Bool(_))
            | (Type::Int64, Const::Int64(_))
            | (Type::Float, Const::Float(_))
    )
}

fn rewrite_stmt_uses(stmt: &mut Stmt, env: &Env) {
    let rw_op = |o: &mut Operand| {
        *o = env.resolve_operand(o);
    };
    let rw_var = |v: &mut VarId| {
        *v = env.resolve_var(*v);
    };
    match stmt {
        Stmt::Let { value, .. } => match value {
            Value::Prim { args, .. }
            | Value::Builtin { args, .. }
            | Value::Runtime { args, .. }
            | Value::Make { args, .. }
            | Value::Tuple(args)
            | Value::Fiber { args, .. } => args.iter_mut().for_each(rw_op),
            Value::Call { callee, args, .. } => {
                match callee {
                    crate::ir::Callee::Direct(_) => {}
                    crate::ir::Callee::Indirect(v) | crate::ir::Callee::Op { handler: v, .. } => {
                        rw_var(v);
                    }
                }
                args.iter_mut().for_each(rw_op);
            }
            Value::List { elems, tail } => {
                elems.iter_mut().for_each(rw_op);
                if let Some(t) = tail {
                    rw_op(t);
                }
            }
            // Var-only value forms (bases, closures, tags, etc.)
            other => other.for_each_var_mut(rw_var),
        },
        Stmt::If { cond, .. } => rw_op(cond),
        Stmt::Switch { on, .. } => {
            let (SwitchOn::Tag(v) | SwitchOn::Lit(v)) = on;
            rw_var(v);
        }
        Stmt::Loop { inits, .. } => inits.iter_mut().for_each(rw_op),
        Stmt::Block { .. } | Stmt::Protect { .. } => {}
        Stmt::Dup(v) | Stmt::Drop(v) => rw_var(v),
    }
}

fn rewrite_term_uses(term: &mut Term, env: &Env) {
    let rw_op = |o: &mut Operand| {
        *o = env.resolve_operand(o);
    };
    match term {
        Term::Yield(Some(o))
        | Term::Return(Some(o))
        | Term::Break { value: Some(o), .. }
        | Term::Fail(o)
        | Term::Defect(o, _) => rw_op(o),
        Term::Recur(args) => args.iter_mut().for_each(rw_op),
        Term::Yield(None)
        | Term::Return(None)
        | Term::Break { value: None, .. }
        | Term::Unwind
        | Term::Unreachable => {}
    }
}

#[cfg(test)]
mod tests {
    use emela_core::{Builtin, Type, TypeId};

    use crate::ir::{Callee, Const, Module, PrimOp, PrimTy, Term, Value};
    use crate::{FnBuilder, to_heap_with};

    #[test]
    fn eliminates_duplicate_sub_across_call_like_binary_trees_build() {
        let core = emela_core::Module::new();
        let mut m = Module::new(core);
        let id = m.declare("build_like");
        let mut b = FnBuilder::new(&m.core, "build_like");
        let n = b.param("n", TypeId::INT);
        let d1 = b.assign(
            "d1",
            TypeId::INT,
            Value::Prim {
                op: PrimOp::Sub,
                ty: PrimTy::I32,
                args: vec![n.into(), Const::Int(1).into()],
            },
        );
        let r1 = b.assign(
            "r1",
            TypeId::INT,
            Value::Call {
                callee: Callee::Direct(id),
                args: vec![d1.into()],
                on_fail: None,
                suspends: false,
            },
        );
        let d2 = b.assign(
            "d2",
            TypeId::INT,
            Value::Prim {
                op: PrimOp::Sub,
                ty: PrimTy::I32,
                args: vec![n.into(), Const::Int(1).into()],
            },
        );
        let r2 = b.assign(
            "r2",
            TypeId::INT,
            Value::Call {
                callee: Callee::Direct(id),
                args: vec![d2.into()],
                on_fail: None,
                suspends: false,
            },
        );
        let sum = b.assign(
            "sum",
            TypeId::INT,
            Value::Prim {
                op: PrimOp::Add,
                ty: PrimTy::I32,
                args: vec![r1.into(), r2.into()],
            },
        );
        b.term(Term::Return(Some(sum.into())));
        let mut func = b.finish();
        func.ret = TypeId::INT;
        m.define(id, func);

        let stats = to_heap_with(&mut m, true);
        assert!(
            stats.lvn >= 1,
            "expected duplicate n - 1 eliminated: {stats:?}"
        );
        let dumped = crate::dump(&m);
        assert_eq!(
            dumped.matches("-[i32]").count(),
            1,
            "only one -[i32] should remain:\n{dumped}"
        );
    }

    #[test]
    fn eliminates_duplicate_array_size_into_nested_if() {
        let mut core = emela_core::Module::new();
        let arr_ty = core.types.intern(Type::Array(TypeId::INT));
        let mut b = FnBuilder::new(&core, "sizes");
        let a = b.param("a", arr_ty);
        let i = b.param("i", TypeId::INT);
        let s1 = b.assign(
            "s1",
            TypeId::INT,
            Value::Builtin {
                op: Builtin::ArraySize,
                args: vec![a.into()],
            },
        );
        let c = b.assign(
            "c",
            TypeId::BOOL,
            Value::Prim {
                op: PrimOp::Lt,
                ty: PrimTy::I32,
                args: vec![i.into(), s1.into()],
            },
        );
        let out = b.var("out", TypeId::INT);
        b.if_(
            Some(out),
            c,
            |b| {
                let s2 = b.assign(
                    "s2",
                    TypeId::INT,
                    Value::Builtin {
                        op: Builtin::ArraySize,
                        args: vec![a.into()],
                    },
                );
                let diff = b.assign(
                    "diff",
                    TypeId::INT,
                    Value::Prim {
                        op: PrimOp::Sub,
                        ty: PrimTy::I32,
                        args: vec![s2.into(), i.into()],
                    },
                );
                b.term(Term::Yield(Some(diff.into())));
            },
            |b| {
                b.term(Term::Yield(Some(Const::Int(0).into())));
            },
        );
        b.term(Term::Return(Some(out.into())));
        let mut func = b.finish();
        func.ret = TypeId::INT;
        let mut m = Module::new(core);
        m.add(func);

        let stats = to_heap_with(&mut m, true);
        assert!(
            stats.lvn >= 1,
            "expected duplicate ArraySize eliminated: {stats:?}"
        );
        let dumped = crate::dump(&m);
        assert_eq!(
            dumped.matches("Array.size").count(),
            1,
            "only one Array.size should remain:\n{dumped}"
        );
    }
}
