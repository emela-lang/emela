//! Leaf-loop scalar `Cell` promotion: keeps a mutable scalar `Cell` (`State[Int]`, `State[Float]`,
//! `State[Int64]`, `State[Bool]`) in a loop variable across iterations and flushes it back to the
//! cell once on every loop exit.
//!
//! Runs at [`Stage::Flow`] right before [`super::array_loops`], so loops driven by `Std.State`
//! become pure scalar loops and qualify for array bounds-check hoisting as well.

use emela_core::{Builtin, TypeId};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::heap::{builtin_call_may_defect, compact};
use crate::ir::{
    Callee, Const, FnId, Function, LabelId, Module, OnFail, Operand, PrimOp, PrimTy, RuntimeOp,
    SeqId, Stage, Stmt, StmtId, SwitchOn, Term, Value, VarData, VarId,
};
use crate::repr::Repr;

/// Promotes scalar `CellGet`/`CellSet` pairs inside leaf loops to loop variables.
pub(crate) fn run(m: &mut Module) -> u32 {
    assert_eq!(m.stage, Stage::Flow);
    let mut promoted = 0;
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    for id in ids {
        let f = &m.functions[id];
        let Some(body) = f.body else { continue };
        let has_loop_and_set = f.stmts.iter().any(|(_, s)| matches!(s, Stmt::Loop { .. }))
            && f.stmts.iter().any(|(_, s)| {
                matches!(
                    s,
                    Stmt::Let {
                        value: Value::Builtin {
                            op: Builtin::CellSet,
                            ..
                        },
                        ..
                    }
                )
            });
        if !has_loop_and_set {
            continue;
        }
        let mut f = f.clone();
        let count = promote_in_fn(&mut f, body);
        if count > 0 {
            m.functions[id] = compact(&f);
            super::check_function(m, id);
            promoted += count;
        }
    }
    promoted
}

#[derive(Clone, Copy)]
struct Candidate {
    cell: VarId,
    elem_ty: TypeId,
    elem_repr: Repr,
}

fn promote_in_fn(f: &mut Function, root: SeqId) -> u32 {
    let mut count = 0;
    walk_seq(f, root, &mut count);
    count
}

fn walk_seq(f: &mut Function, seq_id: SeqId, count: &mut u32) {
    let stmts = f.seqs[seq_id].stmts.clone();
    let mut new_stmts = Vec::with_capacity(stmts.len());
    let mut changed = false;
    for sid in stmts {
        match f.stmts[sid].clone() {
            Stmt::Loop {
                dst,
                vars,
                inits,
                body,
            } => {
                // Recurse into inner loops first.
                walk_seq(f, body, count);
                if let Some(cand) = find_candidate(f, &vars, body) {
                    let init_var = f.vars.alloc(VarData {
                        hint: "cell_init".to_owned(),
                        repr: cand.elem_repr,
                        ty: cand.elem_ty,
                    });
                    let init_stmt = f.stmts.alloc(Stmt::Let {
                        dst: Some(init_var),
                        value: Value::Builtin {
                            op: Builtin::CellGet,
                            args: vec![Operand::Var(cand.cell)],
                        },
                        on_defect: None,
                        on_suspend: None,
                    });
                    let cur_var = f.vars.alloc(VarData {
                        hint: "cell_cur".to_owned(),
                        repr: cand.elem_repr,
                        ty: cand.elem_ty,
                    });
                    let mut reaches = FxHashMap::default();
                    compute_reaches_recur(f, body, &mut reaches);
                    let mut subst = FxHashMap::default();
                    let mut cur = Operand::Var(cur_var);
                    rewrite_recur_seq(f, body, cand.cell, &reaches, &mut subst, &mut cur, true);

                    let mut new_vars = vars;
                    new_vars.push(cur_var);
                    let mut new_inits = inits;
                    new_inits.push(Operand::Var(init_var));
                    f.stmts[sid] = Stmt::Loop {
                        dst,
                        vars: new_vars,
                        inits: new_inits,
                        body,
                    };
                    new_stmts.push(init_stmt);
                    new_stmts.push(sid);
                    *count += 1;
                    changed = true;
                    continue;
                }
                new_stmts.push(sid);
            }
            Stmt::If { then, else_, .. } => {
                walk_seq(f, then, count);
                walk_seq(f, else_, count);
                new_stmts.push(sid);
            }
            Stmt::Switch { cases, default, .. } => {
                for c in cases {
                    walk_seq(f, c.body, count);
                }
                if let Some(d) = default {
                    walk_seq(f, d, count);
                }
                new_stmts.push(sid);
            }
            Stmt::Block { body, .. } => {
                walk_seq(f, body, count);
                new_stmts.push(sid);
            }
            Stmt::Let {
                value, on_defect, ..
            } => {
                if let Some(d) = on_defect {
                    walk_seq(f, d, count);
                }
                if let Value::Call {
                    on_fail: Some(crate::ir::OnFail::Handle { body, .. }),
                    ..
                }
                | Value::Fiber {
                    on_fail: Some(crate::ir::OnFail::Handle { body, .. }),
                    ..
                } = value
                {
                    walk_seq(f, body, count);
                }
                new_stmts.push(sid);
            }
            Stmt::Protect { body, cleanup, .. } => {
                walk_seq(f, body, count);
                walk_seq(f, cleanup, count);
                new_stmts.push(sid);
            }
            Stmt::Dup(_) | Stmt::Drop(_) => {
                new_stmts.push(sid);
            }
        }
    }
    if changed {
        f.seqs[seq_id].stmts = new_stmts;
    }
}

fn compute_reaches_recur(f: &Function, seq_id: SeqId, out: &mut FxHashMap<SeqId, bool>) -> bool {
    let seq = &f.seqs[seq_id];
    let mut r = matches!(seq.term, Term::Recur(_));
    for &sid in &seq.stmts {
        match &f.stmts[sid] {
            Stmt::If { then, else_, .. } => {
                let a = compute_reaches_recur(f, *then, out);
                let b = compute_reaches_recur(f, *else_, out);
                r |= a || b;
            }
            Stmt::Switch { cases, default, .. } => {
                for c in cases {
                    r |= compute_reaches_recur(f, c.body, out);
                }
                if let Some(d) = default {
                    r |= compute_reaches_recur(f, *d, out);
                }
            }
            Stmt::Block { body, .. } => {
                r |= compute_reaches_recur(f, *body, out);
            }
            // A nested loop's `recur` targets the nested loop, not this loop.
            Stmt::Loop { .. }
            | Stmt::Let { .. }
            | Stmt::Protect { .. }
            | Stmt::Dup(_)
            | Stmt::Drop(_) => {}
        }
    }
    out.insert(seq_id, r);
    r
}

fn collect_local_defs(f: &Function, seq_id: SeqId, out: &mut FxHashSet<VarId>) {
    let seq = &f.seqs[seq_id];
    for &sid in &seq.stmts {
        let stmt = &f.stmts[sid];
        if let Some(d) = stmt.dst() {
            out.insert(d);
        }
        match stmt {
            Stmt::If { then, else_, .. } => {
                collect_local_defs(f, *then, out);
                collect_local_defs(f, *else_, out);
            }
            Stmt::Switch { cases, default, .. } => {
                for c in cases {
                    collect_local_defs(f, c.body, out);
                }
                if let Some(d) = default {
                    collect_local_defs(f, *d, out);
                }
            }
            Stmt::Block { body, .. } => collect_local_defs(f, *body, out),
            Stmt::Loop { vars, body, .. } => {
                out.extend(vars.iter().copied());
                collect_local_defs(f, *body, out);
            }
            Stmt::Protect { body, cleanup, .. } => {
                collect_local_defs(f, *body, out);
                collect_local_defs(f, *cleanup, out);
            }
            Stmt::Let {
                value, on_defect, ..
            } => {
                if let Some(d) = on_defect {
                    collect_local_defs(f, *d, out);
                }
                if let Value::Call {
                    on_fail: Some(crate::ir::OnFail::Handle { error, body }),
                    ..
                }
                | Value::Fiber {
                    on_fail: Some(crate::ir::OnFail::Handle { error, body }),
                    ..
                } = value
                {
                    out.insert(*error);
                    collect_local_defs(f, *body, out);
                }
            }
            Stmt::Dup(_) | Stmt::Drop(_) => {}
        }
    }
}

#[derive(Default)]
struct CheckState {
    target_cell: Option<VarId>,
    elem_ty: Option<(TypeId, Repr)>,
    saw_set: bool,
    deleted_gets: FxHashSet<VarId>,
    non_cell_vars: FxHashSet<VarId>,
}

fn find_candidate(f: &Function, loop_vars: &[VarId], body: SeqId) -> Option<Candidate> {
    let mut reaches = FxHashMap::default();
    if !compute_reaches_recur(f, body, &mut reaches) {
        return None;
    }
    let mut local_defs: FxHashSet<VarId> = loop_vars.iter().copied().collect();
    collect_local_defs(f, body, &mut local_defs);

    let mut state = CheckState::default();
    if !check_recur_seq(f, body, &reaches, &local_defs, &mut state, true) {
        return None;
    }
    let cell = state.target_cell?;
    let (ty, repr) = state.elem_ty?;
    if !state.saw_set || !matches!(repr, Repr::I32 | Repr::I64 | Repr::F64) {
        return None;
    }
    if state.non_cell_vars.contains(&cell) {
        return None;
    }
    // Reject if any closure anywhere in the loop body (including exit arms and nested closures)
    // captures a `CellGet` variable that promotion would delete.
    if seq_closure_captures_any(f, body, &state.deleted_gets) {
        return None;
    }
    Some(Candidate {
        cell,
        elem_ty: ty,
        elem_repr: repr,
    })
}

fn prim_may_defect(op: PrimOp, ty: PrimTy, args: &[Operand]) -> bool {
    if !matches!(op, PrimOp::Div | PrimOp::Rem) {
        return false;
    }
    match ty {
        PrimTy::I32 | PrimTy::Pos => {
            !matches!(args.get(1), Some(Operand::Const(Const::Int(n))) if *n != 0 && *n != -1)
        }
        PrimTy::I64 => {
            !matches!(args.get(1), Some(Operand::Const(Const::Int64(n))) if *n != 0 && *n != -1)
        }
        PrimTy::U8 | PrimTy::U32 => {
            !matches!(args.get(1), Some(Operand::Const(Const::Int(n))) if *n != 0)
        }
        PrimTy::U64 => !matches!(args.get(1), Some(Operand::Const(Const::Int64(n))) if *n != 0),
        PrimTy::F64 | PrimTy::String => false,
    }
}

/// Whether `value` (other than `CellGet`/`CellSet` on the promoted cell) is pure, non-defecting,
/// and cannot observe or mutate any `Cell`.
fn value_allowed_on_promoted_path(value: &Value) -> bool {
    match value {
        Value::Call { .. }
        | Value::Fiber { .. }
        | Value::Closure(_)
        | Value::MakeClosure { .. } => false,
        Value::Builtin { op, args } => {
            *op != Builtin::CellNew && op.info().pure && !builtin_call_may_defect(*op, args)
        }
        Value::Prim { op, ty, args } => !prim_may_defect(*op, *ty, args),
        Value::Runtime { op, .. } => matches!(op, RuntimeOp::ShowString | RuntimeOp::Concat),
        _ => true,
    }
}

fn seq_breaks_to(f: &Function, seq_id: SeqId, target: LabelId) -> bool {
    let seq = &f.seqs[seq_id];
    if matches!(seq.term, Term::Break { label, .. } if label == target) {
        return true;
    }
    for &sid in &seq.stmts {
        match &f.stmts[sid] {
            Stmt::Let {
                value, on_defect, ..
            } => {
                if on_defect.is_some_and(|d| seq_breaks_to(f, d, target)) {
                    return true;
                }
                if let Value::Call { on_fail, .. } | Value::Fiber { on_fail, .. } = value {
                    match on_fail {
                        Some(OnFail::Break(l)) if *l == target => return true,
                        Some(OnFail::Handle { body, .. }) if seq_breaks_to(f, *body, target) => {
                            return true;
                        }
                        _ => {}
                    }
                }
            }
            Stmt::If { then, else_, .. }
                if seq_breaks_to(f, *then, target) || seq_breaks_to(f, *else_, target) =>
            {
                return true;
            }
            Stmt::Switch { cases, default, .. }
                if cases.iter().any(|c| seq_breaks_to(f, c.body, target))
                    || default.is_some_and(|d| seq_breaks_to(f, d, target)) =>
            {
                return true;
            }
            Stmt::Block { body, .. } | Stmt::Loop { body, .. }
                if seq_breaks_to(f, *body, target) =>
            {
                return true;
            }
            Stmt::Protect { body, cleanup, .. }
                if seq_breaks_to(f, *body, target) || seq_breaks_to(f, *cleanup, target) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Whether control entering `seq_id` can reach `seq_id`'s own `Term::Yield`.
fn seq_may_yield(f: &Function, seq_id: SeqId) -> bool {
    let seq = &f.seqs[seq_id];
    if !matches!(seq.term, Term::Yield(_)) {
        return false;
    }
    for &sid in &seq.stmts {
        match &f.stmts[sid] {
            Stmt::If { then, else_, .. } => {
                if !seq_may_yield(f, *then) && !seq_may_yield(f, *else_) {
                    return false;
                }
            }
            Stmt::Switch { cases, default, .. } => {
                let any_yields = cases.iter().any(|c| seq_may_yield(f, c.body))
                    || default.is_some_and(|d| seq_may_yield(f, d));
                if !any_yields {
                    return false;
                }
            }
            Stmt::Block { label, body, .. } => {
                if !seq_may_yield(f, *body) && !seq_breaks_to(f, *body, *label) {
                    return false;
                }
            }
            Stmt::Loop { body, .. } | Stmt::Protect { body, .. } => {
                if !seq_may_yield(f, *body) {
                    return false;
                }
            }
            Stmt::Let { .. } | Stmt::Dup(_) | Stmt::Drop(_) => {}
        }
    }
    true
}

fn seq_closure_captures_any(f: &Function, seq_id: SeqId, vars: &FxHashSet<VarId>) -> bool {
    if vars.is_empty() {
        return false;
    }
    for &sid in &f.seqs[seq_id].stmts {
        match &f.stmts[sid] {
            Stmt::Let {
                value, on_defect, ..
            } => {
                match value {
                    Value::Closure(c)
                        if c.captures.iter().any(|v| vars.contains(v))
                            || seq_closure_captures_any(f, c.body, vars) =>
                    {
                        return true;
                    }
                    Value::MakeClosure { captures, .. }
                        if captures.iter().any(|v| vars.contains(v)) =>
                    {
                        return true;
                    }
                    Value::Call {
                        on_fail: Some(OnFail::Handle { body, .. }),
                        ..
                    }
                    | Value::Fiber {
                        on_fail: Some(OnFail::Handle { body, .. }),
                        ..
                    } if seq_closure_captures_any(f, *body, vars) => {
                        return true;
                    }
                    _ => {}
                }
                if on_defect.is_some_and(|d| seq_closure_captures_any(f, d, vars)) {
                    return true;
                }
            }
            Stmt::If { then, else_, .. }
                if seq_closure_captures_any(f, *then, vars)
                    || seq_closure_captures_any(f, *else_, vars) =>
            {
                return true;
            }
            Stmt::Switch { cases, default, .. }
                if cases
                    .iter()
                    .any(|c| seq_closure_captures_any(f, c.body, vars))
                    || default.is_some_and(|d| seq_closure_captures_any(f, d, vars)) =>
            {
                return true;
            }
            Stmt::Block { body, .. } | Stmt::Loop { body, .. }
                if seq_closure_captures_any(f, *body, vars) =>
            {
                return true;
            }
            Stmt::Protect { body, cleanup, .. }
                if seq_closure_captures_any(f, *body, vars)
                    || seq_closure_captures_any(f, *cleanup, vars) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn record_term_vars(term: &Term, out: &mut FxHashSet<VarId>) {
    let mut rec = |o: &Operand| {
        if let Operand::Var(v) = o {
            out.insert(*v);
        }
    };
    match term {
        Term::Yield(v) | Term::Return(v) | Term::Break { value: v, .. } => {
            if let Some(o) = v {
                rec(o);
            }
        }
        Term::Fail(o) | Term::Defect(o, _) => rec(o),
        Term::Recur(args) => args.iter().for_each(rec),
        Term::Unwind | Term::Unreachable => {}
    }
}

fn is_tail_if_stmt(
    term: &Term,
    dst: Option<VarId>,
    is_last: bool,
    can_yield_to_loop: bool,
) -> bool {
    is_last
        && match (term, dst) {
            (Term::Unreachable, None) => true,
            (Term::Yield(Some(Operand::Var(v))), Some(d)) if can_yield_to_loop => *v == d,
            (Term::Yield(None), None) if can_yield_to_loop => true,
            _ => false,
        }
}

fn check_cell_get(
    f: &Function,
    dst: Option<VarId>,
    args: &[Operand],
    local_defs: &FxHashSet<VarId>,
    state: &mut CheckState,
) -> bool {
    let [Operand::Var(c)] = args else {
        return false;
    };
    if local_defs.contains(c) {
        return false;
    }
    if let Some(prev) = state.target_cell {
        if prev != *c {
            return false;
        }
    } else {
        state.target_cell = Some(*c);
    }
    let Some(d) = dst else { return false };
    let info = (f.vars[d].ty, f.vars[d].repr);
    if let Some(prev) = state.elem_ty {
        if prev != info {
            return false;
        }
    } else {
        state.elem_ty = Some(info);
    }
    state.deleted_gets.insert(d);
    true
}

/// Validates a non-tail `If` arm that rejoins the enclosing recur path (`Term::Yield`): it must
/// be pure, non-defecting, never mutate the cell (directly or through calls/effects), and always
/// exit via `Term::Yield`.
fn check_rejoin_seq(
    f: &Function,
    seq_id: SeqId,
    local_defs: &FxHashSet<VarId>,
    state: &mut CheckState,
) -> bool {
    let seq = &f.seqs[seq_id];
    for &sid in &seq.stmts {
        match &f.stmts[sid] {
            Stmt::Let {
                dst,
                value,
                on_defect: None,
                on_suspend: None,
            } => match value {
                Value::Builtin {
                    op: Builtin::CellGet,
                    args,
                } => {
                    if !check_cell_get(f, *dst, args, local_defs, state) {
                        return false;
                    }
                }
                Value::Builtin {
                    op: Builtin::CellSet,
                    ..
                } => return false,
                _ => {
                    if !value_allowed_on_promoted_path(value) {
                        return false;
                    }
                    value.for_each_var(|v| {
                        state.non_cell_vars.insert(v);
                    });
                }
            },
            Stmt::If {
                cond, then, else_, ..
            } => {
                if let Operand::Var(v) = cond {
                    state.non_cell_vars.insert(*v);
                }
                if !check_rejoin_seq(f, *then, local_defs, state)
                    || !check_rejoin_seq(f, *else_, local_defs, state)
                {
                    return false;
                }
            }
            Stmt::Switch {
                on, cases, default, ..
            } => {
                let (SwitchOn::Tag(v) | SwitchOn::Lit(v)) = on;
                state.non_cell_vars.insert(*v);
                for c in cases {
                    if !check_rejoin_seq(f, c.body, local_defs, state) {
                        return false;
                    }
                }
                if let Some(d) = default
                    && !check_rejoin_seq(f, *d, local_defs, state)
                {
                    return false;
                }
            }
            _ => return false,
        }
    }
    record_term_vars(&seq.term, &mut state.non_cell_vars);
    matches!(seq.term, Term::Yield(_))
}

/// Validates every sequence that can reach `Term::Recur` so that:
/// - Only one outer scalar `Cell` is ever read/written along recur paths.
/// - No calls, fibers, defecting operations, suspensions, closures, or other cells execute on any
///   recur or rejoining path.
/// - No non-tail `If` modifies the cell (directly or via a call) and then joins back into a recur
///   path (keeping SSA single-valued without phi insertion).
fn check_recur_seq(
    f: &Function,
    seq_id: SeqId,
    reaches: &FxHashMap<SeqId, bool>,
    local_defs: &FxHashSet<VarId>,
    state: &mut CheckState,
    can_yield_to_loop: bool,
) -> bool {
    let seq = &f.seqs[seq_id];
    let n = seq.stmts.len();
    for (idx, &sid) in seq.stmts.iter().enumerate() {
        let is_last = idx + 1 == n;
        match &f.stmts[sid] {
            Stmt::Let {
                dst,
                value,
                on_defect: None,
                on_suspend: None,
            } => match value {
                Value::Builtin {
                    op: Builtin::CellGet,
                    args,
                } => {
                    if !check_cell_get(f, *dst, args, local_defs, state) {
                        return false;
                    }
                }
                Value::Builtin {
                    op: Builtin::CellSet,
                    args,
                } => {
                    let [Operand::Var(c), val] = args.as_slice() else {
                        return false;
                    };
                    if local_defs.contains(c) {
                        return false;
                    }
                    if let Some(prev) = state.target_cell {
                        if prev != *c {
                            return false;
                        }
                    } else {
                        state.target_cell = Some(*c);
                    }
                    if let Operand::Var(v) = val {
                        let info = (f.vars[*v].ty, f.vars[*v].repr);
                        if let Some(prev) = state.elem_ty {
                            if prev != info {
                                return false;
                            }
                        } else {
                            state.elem_ty = Some(info);
                        }
                        state.non_cell_vars.insert(*v);
                    }
                    state.saw_set = true;
                }
                _ => {
                    if !value_allowed_on_promoted_path(value) {
                        return false;
                    }
                    value.for_each_var(|v| {
                        state.non_cell_vars.insert(v);
                    });
                }
            },
            Stmt::If {
                dst,
                cond,
                then,
                else_,
            } => {
                if let Operand::Var(v) = cond {
                    state.non_cell_vars.insert(*v);
                }
                let r_then = reaches[then];
                let r_else = reaches[else_];
                let tail_if = is_tail_if_stmt(&seq.term, *dst, is_last, can_yield_to_loop);
                for (arm, r) in [(*then, r_then), (*else_, r_else)] {
                    if tail_if {
                        if r && !check_recur_seq(f, arm, reaches, local_defs, state, true) {
                            return false;
                        }
                    } else if r {
                        // A non-tail arm that can both recur and rejoin could diverge `cur`.
                        if seq_may_yield(f, arm) {
                            return false;
                        }
                        if !check_recur_seq(f, arm, reaches, local_defs, state, false) {
                            return false;
                        }
                    } else if seq_may_yield(f, arm) && !check_rejoin_seq(f, arm, local_defs, state)
                    {
                        return false;
                    }
                }
            }
            _ => return false,
        }
    }
    record_term_vars(&seq.term, &mut state.non_cell_vars);
    if can_yield_to_loop {
        matches!(
            seq.term,
            Term::Recur(_) | Term::Yield(_) | Term::Unreachable
        )
    } else {
        matches!(seq.term, Term::Recur(_) | Term::Unreachable)
    }
}

fn rewrite_recur_seq(
    f: &mut Function,
    seq_id: SeqId,
    cell: VarId,
    reaches: &FxHashMap<SeqId, bool>,
    subst: &mut FxHashMap<VarId, Operand>,
    cur: &mut Operand,
    can_yield_to_loop: bool,
) {
    let stmts = f.seqs[seq_id].stmts.clone();
    let orig_term = f.seqs[seq_id].term.clone();
    let n = stmts.len();
    let mut out = Vec::with_capacity(n);
    let mut ended_with_tail_if = false;
    for (idx, sid) in stmts.into_iter().enumerate() {
        let is_last = idx + 1 == n;
        match f.stmts[sid].clone() {
            Stmt::Let {
                dst: Some(d),
                value:
                    Value::Builtin {
                        op: Builtin::CellGet,
                        args,
                    },
                ..
            } if matches!(args.as_slice(), [Operand::Var(c)] if *c == cell) => {
                subst.insert(d, cur.clone());
            }
            Stmt::Let {
                dst: None,
                value:
                    Value::Builtin {
                        op: Builtin::CellSet,
                        args,
                    },
                ..
            } if matches!(args.as_slice(), [Operand::Var(c), _] if *c == cell) => {
                *cur = subst_op(&args[1], subst);
            }
            Stmt::Let {
                dst,
                mut value,
                on_defect,
                on_suspend,
            } => {
                subst_value(f, &mut value, subst, &mut out);
                f.stmts[sid] = Stmt::Let {
                    dst,
                    value,
                    on_defect,
                    on_suspend,
                };
                out.push(sid);
            }
            Stmt::If {
                dst,
                cond,
                then,
                else_,
            } => {
                let tail_if = is_tail_if_stmt(&orig_term, dst, is_last, can_yield_to_loop);
                if tail_if {
                    ended_with_tail_if = true;
                }
                let cond = subst_op(&cond, subst);
                f.stmts[sid] = Stmt::If {
                    dst,
                    cond,
                    then,
                    else_,
                };
                for arm in [then, else_] {
                    if reaches[&arm] {
                        let mut arm_cur = cur.clone();
                        let mut arm_subst = subst.clone();
                        rewrite_recur_seq(
                            f,
                            arm,
                            cell,
                            reaches,
                            &mut arm_subst,
                            &mut arm_cur,
                            tail_if,
                        );
                    } else if !tail_if && seq_may_yield(f, arm) {
                        let mut arm_subst = subst.clone();
                        rewrite_rejoin_seq(f, arm, cell, &mut arm_subst, cur);
                    } else {
                        flush_exit_seq(f, arm, cell, cur, subst);
                    }
                }
                out.push(sid);
            }
            _ => out.push(sid),
        }
    }
    let mut term = orig_term;
    subst_term(&mut term, subst);
    if let Term::Recur(ref mut args) = term {
        args.push(cur.clone());
    } else if can_yield_to_loop && !ended_with_tail_if && matches!(term, Term::Yield(_)) {
        let flush = f.stmts.alloc(Stmt::Let {
            dst: None,
            value: Value::Builtin {
                op: Builtin::CellSet,
                args: vec![Operand::Var(cell), cur.clone()],
            },
            on_defect: None,
            on_suspend: None,
        });
        out.push(flush);
    }
    f.seqs[seq_id].stmts = out;
    f.seqs[seq_id].term = term;
}

/// Rewrites a pure rejoining arm of a non-tail `If`: replaces any `CellGet(cell)` with `cur` and
/// applies `subst` without emitting a `CellSet` flush.
fn rewrite_rejoin_seq(
    f: &mut Function,
    seq_id: SeqId,
    cell: VarId,
    subst: &mut FxHashMap<VarId, Operand>,
    cur: &Operand,
) {
    let stmts = f.seqs[seq_id].stmts.clone();
    let mut out = Vec::with_capacity(stmts.len());
    for sid in stmts {
        match f.stmts[sid].clone() {
            Stmt::Let {
                dst: Some(d),
                value:
                    Value::Builtin {
                        op: Builtin::CellGet,
                        args,
                    },
                ..
            } if matches!(args.as_slice(), [Operand::Var(c)] if *c == cell) => {
                subst.insert(d, cur.clone());
            }
            Stmt::Let {
                dst,
                mut value,
                on_defect,
                on_suspend,
            } => {
                subst_value(f, &mut value, subst, &mut out);
                f.stmts[sid] = Stmt::Let {
                    dst,
                    value,
                    on_defect,
                    on_suspend,
                };
                out.push(sid);
            }
            Stmt::If {
                dst,
                cond,
                then,
                else_,
            } => {
                let cond = subst_op(&cond, subst);
                f.stmts[sid] = Stmt::If {
                    dst,
                    cond,
                    then,
                    else_,
                };
                let mut then_subst = subst.clone();
                rewrite_rejoin_seq(f, then, cell, &mut then_subst, cur);
                let mut else_subst = subst.clone();
                rewrite_rejoin_seq(f, else_, cell, &mut else_subst, cur);
                out.push(sid);
            }
            Stmt::Switch {
                dst,
                on,
                cases,
                default,
            } => {
                let on = match on {
                    SwitchOn::Tag(v) => SwitchOn::Tag(subst_var_materialize(f, v, subst, &mut out)),
                    SwitchOn::Lit(v) => SwitchOn::Lit(subst_var_materialize(f, v, subst, &mut out)),
                };
                for c in &cases {
                    let mut case_subst = subst.clone();
                    rewrite_rejoin_seq(f, c.body, cell, &mut case_subst, cur);
                }
                if let Some(d) = default {
                    let mut def_subst = subst.clone();
                    rewrite_rejoin_seq(f, d, cell, &mut def_subst, cur);
                }
                f.stmts[sid] = Stmt::Switch {
                    dst,
                    on,
                    cases,
                    default,
                };
                out.push(sid);
            }
            _ => out.push(sid),
        }
    }
    f.seqs[seq_id].stmts = out;
    let mut term = f.seqs[seq_id].term.clone();
    subst_term(&mut term, subst);
    f.seqs[seq_id].term = term;
}

/// Flushes `cur` back into `cell` at the entry of a non-recur exit sequence, and applies any
/// pending `CellGet` substitutions throughout the exit sequence.
fn flush_exit_seq(
    f: &mut Function,
    seq_id: SeqId,
    cell: VarId,
    cur: &Operand,
    subst: &FxHashMap<VarId, Operand>,
) {
    subst_seq_deep(f, seq_id, subst);
    let flush = f.stmts.alloc(Stmt::Let {
        dst: None,
        value: Value::Builtin {
            op: Builtin::CellSet,
            args: vec![Operand::Var(cell), cur.clone()],
        },
        on_defect: None,
        on_suspend: None,
    });
    f.seqs[seq_id].stmts.insert(0, flush);
}

fn subst_seq_deep(f: &mut Function, seq_id: SeqId, subst: &FxHashMap<VarId, Operand>) {
    if subst.is_empty() {
        return;
    }
    let stmts = f.seqs[seq_id].stmts.clone();
    let mut out = Vec::with_capacity(stmts.len());
    for sid in stmts {
        match f.stmts[sid].clone() {
            Stmt::Let {
                dst,
                mut value,
                on_defect,
                on_suspend,
            } => {
                subst_value(f, &mut value, subst, &mut out);
                if let Some(d) = on_defect {
                    subst_seq_deep(f, d, subst);
                }
                if let Value::Call {
                    on_fail: Some(OnFail::Handle { body, .. }),
                    ..
                }
                | Value::Fiber {
                    on_fail: Some(OnFail::Handle { body, .. }),
                    ..
                } = &value
                {
                    subst_seq_deep(f, *body, subst);
                }
                f.stmts[sid] = Stmt::Let {
                    dst,
                    value,
                    on_defect,
                    on_suspend,
                };
                out.push(sid);
            }
            Stmt::If {
                dst,
                cond,
                then,
                else_,
            } => {
                let cond = subst_op(&cond, subst);
                f.stmts[sid] = Stmt::If {
                    dst,
                    cond,
                    then,
                    else_,
                };
                subst_seq_deep(f, then, subst);
                subst_seq_deep(f, else_, subst);
                out.push(sid);
            }
            Stmt::Switch {
                dst,
                on,
                cases,
                default,
            } => {
                let on = match on {
                    SwitchOn::Tag(v) => SwitchOn::Tag(subst_var_materialize(f, v, subst, &mut out)),
                    SwitchOn::Lit(v) => SwitchOn::Lit(subst_var_materialize(f, v, subst, &mut out)),
                };
                for c in &cases {
                    subst_seq_deep(f, c.body, subst);
                }
                if let Some(d) = default {
                    subst_seq_deep(f, d, subst);
                }
                f.stmts[sid] = Stmt::Switch {
                    dst,
                    on,
                    cases,
                    default,
                };
                out.push(sid);
            }
            Stmt::Block { body, .. } => {
                subst_seq_deep(f, body, subst);
                out.push(sid);
            }
            Stmt::Loop {
                dst,
                vars,
                mut inits,
                body,
            } => {
                for o in &mut inits {
                    *o = subst_op(o, subst);
                }
                subst_seq_deep(f, body, subst);
                f.stmts[sid] = Stmt::Loop {
                    dst,
                    vars,
                    inits,
                    body,
                };
                out.push(sid);
            }
            Stmt::Protect { body, cleanup, .. } => {
                subst_seq_deep(f, body, subst);
                subst_seq_deep(f, cleanup, subst);
                out.push(sid);
            }
            Stmt::Dup(v) => {
                let v = subst_var_materialize(f, v, subst, &mut out);
                f.stmts[sid] = Stmt::Dup(v);
                out.push(sid);
            }
            Stmt::Drop(v) => {
                let v = subst_var_materialize(f, v, subst, &mut out);
                f.stmts[sid] = Stmt::Drop(v);
                out.push(sid);
            }
        }
    }
    f.seqs[seq_id].stmts = out;
    let mut term = f.seqs[seq_id].term.clone();
    subst_term(&mut term, subst);
    f.seqs[seq_id].term = term;
}

/// Substitutes `v` in a `VarId`-only position. If `v` was a deleted `CellGet` mapped to a
/// constant, materializes a fresh `Stmt::Let` holding `Value::Const(k)` into `prefix` immediately
/// before the using statement.
fn subst_var_materialize(
    f: &mut Function,
    v: VarId,
    subst: &FxHashMap<VarId, Operand>,
    prefix: &mut Vec<StmtId>,
) -> VarId {
    match subst.get(&v) {
        Some(Operand::Var(x)) => *x,
        Some(Operand::Const(k)) => {
            let tmp = f.vars.alloc(f.vars[v].clone());
            let stmt = f.stmts.alloc(Stmt::Let {
                dst: Some(tmp),
                value: Value::Const(k.clone()),
                on_defect: None,
                on_suspend: None,
            });
            prefix.push(stmt);
            tmp
        }
        None => v,
    }
}

fn subst_op(op: &Operand, subst: &FxHashMap<VarId, Operand>) -> Operand {
    match op {
        Operand::Var(v) => subst.get(v).cloned().unwrap_or_else(|| op.clone()),
        Operand::Const(_) => op.clone(),
    }
}

fn subst_value(
    f: &mut Function,
    v: &mut Value,
    subst: &FxHashMap<VarId, Operand>,
    prefix: &mut Vec<StmtId>,
) {
    let ops = |xs: &mut Vec<Operand>| {
        for o in xs.iter_mut() {
            *o = subst_op(o, subst);
        }
    };
    match v {
        Value::Const(_) | Value::FnRef(_) => {}
        Value::Prim { args, .. }
        | Value::Builtin { args, .. }
        | Value::Make { args, .. }
        | Value::Tuple(args)
        | Value::Runtime { args, .. }
        | Value::Fiber { args, .. } => ops(args),
        Value::Call { callee, args, .. } => {
            match callee {
                Callee::Direct(_) => {}
                Callee::Indirect(u) | Callee::Op { handler: u, .. } => {
                    *u = subst_var_materialize(f, *u, subst, prefix);
                }
            }
            ops(args);
        }
        Value::List { elems, tail } => {
            ops(elems);
            if let Some(t) = tail {
                *t = subst_op(t, subst);
            }
        }
        Value::Field { base: u, .. }
        | Value::Tag(u)
        | Value::TupleGet { base: u, .. }
        | Value::ListIsEmpty(u)
        | Value::ListHead(u)
        | Value::ListTail(u)
        | Value::EnvGet { env: u, .. }
        | Value::EvLookup { ev: u, .. }
        | Value::IsError { error: u, .. }
        | Value::AsError { error: u, .. }
        | Value::Coerce(u) => {
            *u = subst_var_materialize(f, *u, subst, prefix);
        }
        Value::EvExtend { base, bindings } => {
            if let Some(b) = base {
                *b = subst_var_materialize(f, *b, subst, prefix);
            }
            for (_, h) in bindings {
                *h = subst_var_materialize(f, *h, subst, prefix);
            }
        }
        Value::Handler { ops: hs, .. } => {
            for h in hs {
                *h = subst_var_materialize(f, *h, subst, prefix);
            }
        }
        Value::Closure(c) => {
            for x in &mut c.captures {
                *x = subst_var_materialize(f, *x, subst, prefix);
            }
        }
        Value::MakeClosure { captures, .. } => {
            for x in captures {
                *x = subst_var_materialize(f, *x, subst, prefix);
            }
        }
    }
}

fn subst_term(t: &mut Term, subst: &FxHashMap<VarId, Operand>) {
    match t {
        Term::Yield(v) | Term::Return(v) | Term::Break { value: v, .. } => {
            if let Some(o) = v {
                *o = subst_op(o, subst);
            }
        }
        Term::Fail(o) | Term::Defect(o, _) => *o = subst_op(o, subst),
        Term::Recur(args) => {
            for o in args.iter_mut() {
                *o = subst_op(o, subst);
            }
        }
        Term::Unwind | Term::Unreachable => {}
    }
}

#[cfg(test)]
mod tests {
    use emela_core::{Builtin, FnType, Type, TypeId};

    use crate::ir::{CaseKey, Const, Module, PrimOp, PrimTy, SwitchOn, Term, Value};
    use crate::{FnBuilder, to_heap_with, verify};

    /// CodeRabbit #5: operations that may defect (integer `Div`/`Rem` by a non-constant divisor,
    /// or `IntShiftLeft` by a variable shift amount) must NOT be allowed inside a promoted cell
    /// loop, because an outer `Protect` cleanup reading the cell would observe a stale value if
    /// `CellSet` was elided before the defect.
    #[test]
    fn rejects_defecting_div_and_shift_in_cell_loop() {
        for use_shift in [false, true] {
            let mut core = emela_core::Module::new();
            let cell_int = core.intern(Type::Cell(TypeId::INT));
            let mut b = FnBuilder::new(
                &core,
                if use_shift {
                    "shift_defect"
                } else {
                    "div_defect"
                },
            );
            b.set_ret(TypeId::INT);
            let n = b.param("n", TypeId::INT);
            let d = b.param("d", TypeId::INT);
            let c = b.assign(
                "c",
                cell_int,
                Value::Builtin {
                    op: Builtin::CellNew,
                    args: vec![Const::Int(0).into()],
                },
            );
            let out = b.var("out", TypeId::INT);
            b.protect(
                Some(out),
                |b| {
                    let loop_out = b.var("loop_out", TypeId::INT);
                    let i = b.var("i", TypeId::INT);
                    b.loop_(Some(loop_out), vec![(i, Const::Int(0).into())], |b| {
                        let more = b.assign(
                            "more",
                            TypeId::BOOL,
                            Value::Prim {
                                op: PrimOp::Lt,
                                ty: PrimTy::I32,
                                args: vec![i.into(), n.into()],
                            },
                        );
                        let arm_out = b.var("arm_out", TypeId::INT);
                        b.if_(
                            Some(arm_out),
                            more,
                            |b| {
                                let cur = b.assign(
                                    "cur",
                                    TypeId::INT,
                                    Value::Builtin {
                                        op: Builtin::CellGet,
                                        args: vec![c.into()],
                                    },
                                );
                                let next = b.assign(
                                    "next",
                                    TypeId::INT,
                                    Value::Prim {
                                        op: PrimOp::Add,
                                        ty: PrimTy::I32,
                                        args: vec![cur.into(), Const::Int(1).into()],
                                    },
                                );
                                b.let_(
                                    None,
                                    Value::Builtin {
                                        op: Builtin::CellSet,
                                        args: vec![c.into(), next.into()],
                                    },
                                );
                                let risky = if use_shift {
                                    b.assign(
                                        "risky",
                                        TypeId::INT,
                                        Value::Builtin {
                                            op: Builtin::IntShiftLeft,
                                            args: vec![next.into(), d.into()],
                                        },
                                    )
                                } else {
                                    b.assign(
                                        "risky",
                                        TypeId::INT,
                                        Value::Prim {
                                            op: PrimOp::Div,
                                            ty: PrimTy::I32,
                                            args: vec![next.into(), d.into()],
                                        },
                                    )
                                };
                                let next_i = b.assign(
                                    "next_i",
                                    TypeId::INT,
                                    Value::Prim {
                                        op: PrimOp::Add,
                                        ty: PrimTy::I32,
                                        args: vec![i.into(), risky.into()],
                                    },
                                );
                                b.term(Term::Recur(vec![next_i.into()]));
                            },
                            |b| b.term(Term::Yield(Some(i.into()))),
                        );
                        b.term(Term::Yield(Some(arm_out.into())));
                    });
                    b.term(Term::Yield(Some(loop_out.into())));
                },
                |b| {
                    let _seen = b.assign(
                        "seen",
                        TypeId::INT,
                        Value::Builtin {
                            op: Builtin::CellGet,
                            args: vec![c.into()],
                        },
                    );
                    b.term(Term::Yield(None));
                },
            );
            b.term(Term::Return(Some(out.into())));

            let func = b.finish();
            let mut m = Module::new(core);
            m.add(func);
            assert_eq!(
                super::run(&mut m),
                0,
                "loop with defecting op must not be promoted:\n{}",
                crate::dump(&m)
            );
            verify(&m).expect("Flow IR must verify");
            to_heap_with(&mut m, true);
            verify(&m).expect("Heap IR must verify");
        }
    }

    /// CodeRabbit #6: a non-tail `If` arm that calls a helper mutating `c` and rejoins the loop
    /// must reject promotion (otherwise `cur` is stale after the join). A pure rejoining `If` arm
    /// still promotes cleanly.
    #[test]
    fn rejects_rejoining_non_tail_if_calling_cell_mutator() {
        let mut core = emela_core::Module::new();
        let cell_int = core.intern(Type::Cell(TypeId::INT));
        let mut m = Module::new(core);

        let mut mutate = FnBuilder::new(&m.core, "mutate_cell");
        let mc = mutate.param("c", cell_int);
        mutate.let_(
            None,
            Value::Builtin {
                op: Builtin::CellSet,
                args: vec![mc.into(), Const::Int(99).into()],
            },
        );
        mutate.term(Term::Return(None));
        let mutate_id = m.add(mutate.finish());

        let mut b = FnBuilder::new(&m.core, "rejoin_call");
        b.set_ret(TypeId::INT);
        let n = b.param("n", TypeId::INT);
        let flag = b.param("flag", TypeId::BOOL);
        let c = b.assign(
            "c",
            cell_int,
            Value::Builtin {
                op: Builtin::CellNew,
                args: vec![Const::Int(0).into()],
            },
        );
        let out = b.var("out", TypeId::INT);
        let i = b.var("i", TypeId::INT);
        b.loop_(Some(out), vec![(i, Const::Int(0).into())], |b| {
            // Non-tail `if` whose `then` arm mutates `c` via a call and rejoins.
            b.if_(
                None,
                flag,
                |b| {
                    b.let_(
                        None,
                        Value::Call {
                            callee: crate::ir::Callee::Direct(mutate_id),
                            args: vec![c.into()],
                            suspends: false,
                            on_fail: None,
                        },
                    );
                    b.term(Term::Yield(None));
                },
                |b| b.term(Term::Yield(None)),
            );
            let cur = b.assign(
                "cur",
                TypeId::INT,
                Value::Builtin {
                    op: Builtin::CellGet,
                    args: vec![c.into()],
                },
            );
            let more = b.assign(
                "more",
                TypeId::BOOL,
                Value::Prim {
                    op: PrimOp::Lt,
                    ty: PrimTy::I32,
                    args: vec![i.into(), n.into()],
                },
            );
            let arm_out = b.var("arm_out", TypeId::INT);
            b.if_(
                Some(arm_out),
                more,
                |b| {
                    let next = b.assign(
                        "next",
                        TypeId::INT,
                        Value::Prim {
                            op: PrimOp::Add,
                            ty: PrimTy::I32,
                            args: vec![cur.into(), Const::Int(1).into()],
                        },
                    );
                    b.let_(
                        None,
                        Value::Builtin {
                            op: Builtin::CellSet,
                            args: vec![c.into(), next.into()],
                        },
                    );
                    let next_i = b.assign(
                        "next_i",
                        TypeId::INT,
                        Value::Prim {
                            op: PrimOp::Add,
                            ty: PrimTy::I32,
                            args: vec![i.into(), Const::Int(1).into()],
                        },
                    );
                    b.term(Term::Recur(vec![next_i.into()]));
                },
                |b| b.term(Term::Yield(Some(cur.into()))),
            );
            b.term(Term::Yield(Some(arm_out.into())));
        });
        b.term(Term::Return(Some(out.into())));
        m.add(b.finish());

        assert_eq!(
            super::run(&mut m),
            0,
            "rejoining arm with call must reject promotion:\n{}",
            crate::dump(&m)
        );
        verify(&m).expect("Flow IR must verify");
        to_heap_with(&mut m, true);
        verify(&m).expect("Heap IR must verify");
    }

    /// A non-tail `If` whose rejoining arms are pure value computations still promotes cleanly
    /// without emitting redundant `CellSet` flushes inside the `If` arms.
    #[test]
    fn promotes_pure_rejoining_non_tail_if() {
        let mut core = emela_core::Module::new();
        let cell_int = core.intern(Type::Cell(TypeId::INT));
        let mut b = FnBuilder::new(&core, "rejoin_pure");
        b.set_ret(TypeId::INT);
        let n = b.param("n", TypeId::INT);
        let flag = b.param("flag", TypeId::BOOL);
        let c = b.assign(
            "c",
            cell_int,
            Value::Builtin {
                op: Builtin::CellNew,
                args: vec![Const::Int(0).into()],
            },
        );
        let out = b.var("out", TypeId::INT);
        let i = b.var("i", TypeId::INT);
        b.loop_(Some(out), vec![(i, Const::Int(0).into())], |b| {
            let delta = b.var("delta", TypeId::INT);
            b.if_(
                Some(delta),
                flag,
                |b| b.term(Term::Yield(Some(Const::Int(2).into()))),
                |b| b.term(Term::Yield(Some(Const::Int(1).into()))),
            );
            let cur = b.assign(
                "cur",
                TypeId::INT,
                Value::Builtin {
                    op: Builtin::CellGet,
                    args: vec![c.into()],
                },
            );
            let more = b.assign(
                "more",
                TypeId::BOOL,
                Value::Prim {
                    op: PrimOp::Lt,
                    ty: PrimTy::I32,
                    args: vec![i.into(), n.into()],
                },
            );
            let arm_out = b.var("arm_out", TypeId::INT);
            b.if_(
                Some(arm_out),
                more,
                |b| {
                    let next = b.assign(
                        "next",
                        TypeId::INT,
                        Value::Prim {
                            op: PrimOp::Add,
                            ty: PrimTy::I32,
                            args: vec![cur.into(), delta.into()],
                        },
                    );
                    b.let_(
                        None,
                        Value::Builtin {
                            op: Builtin::CellSet,
                            args: vec![c.into(), next.into()],
                        },
                    );
                    let next_i = b.assign(
                        "next_i",
                        TypeId::INT,
                        Value::Prim {
                            op: PrimOp::Add,
                            ty: PrimTy::I32,
                            args: vec![i.into(), Const::Int(1).into()],
                        },
                    );
                    b.term(Term::Recur(vec![next_i.into()]));
                },
                |b| b.term(Term::Yield(Some(cur.into()))),
            );
            b.term(Term::Yield(Some(arm_out.into())));
        });
        b.term(Term::Return(Some(out.into())));

        let func = b.finish();
        let mut m = Module::new(core);
        m.add(func);
        assert_eq!(
            super::run(&mut m),
            1,
            "expected promotion:\n{}",
            crate::dump(&m)
        );
        let dumped = crate::dump(&m);
        // Only the single exit arm flush should remain (not inside the pure non-tail `If`).
        assert_eq!(dumped.matches("Cell.set").count(), 1, "{dumped}");
        verify(&m).expect("Flow IR must verify");
        to_heap_with(&mut m, true);
        verify(&m).expect("Heap IR must verify");
    }

    /// CodeRabbit #7: when `CellSet(c, Const::Int(1))` is followed by `x = CellGet(c)` and a
    /// literal `Switch` on `x` in an exit arm, `cell_sra` must materialize a temporary `Let` for
    /// the constant instead of leaving the deleted `x` in `SwitchOn::Lit`.
    #[test]
    fn materializes_const_in_exit_literal_switch() {
        let mut core = emela_core::Module::new();
        let cell_int = core.intern(Type::Cell(TypeId::INT));
        let mut b = FnBuilder::new(&core, "const_switch");
        b.set_ret(TypeId::INT);
        let n = b.param("n", TypeId::INT);
        let c = b.assign(
            "c",
            cell_int,
            Value::Builtin {
                op: Builtin::CellNew,
                args: vec![Const::Int(0).into()],
            },
        );
        let out = b.var("out", TypeId::INT);
        let i = b.var("i", TypeId::INT);
        b.loop_(Some(out), vec![(i, Const::Int(0).into())], |b| {
            b.let_(
                None,
                Value::Builtin {
                    op: Builtin::CellSet,
                    args: vec![c.into(), Const::Int(1).into()],
                },
            );
            let x = b.assign(
                "x",
                TypeId::INT,
                Value::Builtin {
                    op: Builtin::CellGet,
                    args: vec![c.into()],
                },
            );
            let more = b.assign(
                "more",
                TypeId::BOOL,
                Value::Prim {
                    op: PrimOp::Lt,
                    ty: PrimTy::I32,
                    args: vec![i.into(), n.into()],
                },
            );
            let arm_out = b.var("arm_out", TypeId::INT);
            b.if_(
                Some(arm_out),
                more,
                |b| {
                    let next_i = b.assign(
                        "next_i",
                        TypeId::INT,
                        Value::Prim {
                            op: PrimOp::Add,
                            ty: PrimTy::I32,
                            args: vec![i.into(), x.into()],
                        },
                    );
                    b.term(Term::Recur(vec![next_i.into()]));
                },
                |b| {
                    let sw_out = b.var("sw_out", TypeId::INT);
                    let case1 = b.seq(|b| b.term(Term::Yield(Some(Const::Int(42).into()))));
                    let def = b.seq(|b| b.term(Term::Yield(Some(Const::Int(0).into()))));
                    b.switch(
                        Some(sw_out),
                        SwitchOn::Lit(x),
                        vec![(CaseKey::Lit(Const::Int(1)), case1)],
                        Some(def),
                    );
                    b.term(Term::Yield(Some(sw_out.into())));
                },
            );
            b.term(Term::Yield(Some(arm_out.into())));
        });
        b.term(Term::Return(Some(out.into())));

        let func = b.finish();
        let mut m = Module::new(core);
        m.add(func);
        assert_eq!(
            super::run(&mut m),
            1,
            "expected promotion:\n{}",
            crate::dump(&m)
        );
        verify(&m).expect("Flow IR with materialized SwitchOn::Lit const must verify");
        to_heap_with(&mut m, true);
        verify(&m).expect("Heap IR must verify");
    }

    /// CodeRabbit #8: if a closure in an exit arm captures a deleted `CellGet` variable, promotion
    /// must be rejected so closure bodies never reference an undefined variable.
    #[test]
    fn rejects_closure_in_exit_arm_capturing_deleted_cell_get() {
        let mut core = emela_core::Module::new();
        let cell_int = core.intern(Type::Cell(TypeId::INT));
        let thunk_ty = core.func(FnType {
            params: vec![],
            ret: TypeId::INT,
            fails: false,
            suspends: false,
            ev: false,
            uses: false,
            sets: None,
        });
        let mut b = FnBuilder::new(&core, "exit_closure");
        b.set_ret(thunk_ty);
        let n = b.param("n", TypeId::INT);
        let c = b.assign(
            "c",
            cell_int,
            Value::Builtin {
                op: Builtin::CellNew,
                args: vec![Const::Int(0).into()],
            },
        );
        let out = b.var("out", thunk_ty);
        let i = b.var("i", TypeId::INT);
        b.loop_(Some(out), vec![(i, Const::Int(0).into())], |b| {
            let x = b.assign(
                "x",
                TypeId::INT,
                Value::Builtin {
                    op: Builtin::CellGet,
                    args: vec![c.into()],
                },
            );
            let more = b.assign(
                "more",
                TypeId::BOOL,
                Value::Prim {
                    op: PrimOp::Lt,
                    ty: PrimTy::I32,
                    args: vec![i.into(), n.into()],
                },
            );
            let arm_out = b.var("arm_out", thunk_ty);
            b.if_(
                Some(arm_out),
                more,
                |b| {
                    let next = b.assign(
                        "next",
                        TypeId::INT,
                        Value::Prim {
                            op: PrimOp::Add,
                            ty: PrimTy::I32,
                            args: vec![x.into(), Const::Int(1).into()],
                        },
                    );
                    b.let_(
                        None,
                        Value::Builtin {
                            op: Builtin::CellSet,
                            args: vec![c.into(), next.into()],
                        },
                    );
                    let next_i = b.assign(
                        "next_i",
                        TypeId::INT,
                        Value::Prim {
                            op: PrimOp::Add,
                            ty: PrimTy::I32,
                            args: vec![i.into(), Const::Int(1).into()],
                        },
                    );
                    b.term(Term::Recur(vec![next_i.into()]));
                },
                |b| {
                    let clo = b.var("clo", thunk_ty);
                    b.closure(clo, vec![], vec![x], false, |b| {
                        b.term(Term::Return(Some(x.into())));
                    });
                    b.term(Term::Yield(Some(clo.into())));
                },
            );
            b.term(Term::Yield(Some(arm_out.into())));
        });
        b.term(Term::Return(Some(out.into())));

        let func = b.finish();
        let mut m = Module::new(core);
        m.add(func);
        assert_eq!(
            super::run(&mut m),
            0,
            "closure capturing deleted CellGet var must reject promotion:\n{}",
            crate::dump(&m)
        );
        verify(&m).expect("Flow IR must verify");
        to_heap_with(&mut m, true);
        verify(&m).expect("Heap IR must verify");
    }

    /// CodeRabbit #9: `Value::Coerce(x)` on a deleted `CellGet` variable must substitute `x` (both
    /// when mapped to a loop variable and when mapped to a constant via materialization).
    #[test]
    fn substitutes_value_coerce_of_deleted_cell_get() {
        for const_cur in [false, true] {
            let mut core = emela_core::Module::new();
            let cell_int = core.intern(Type::Cell(TypeId::INT));
            let mut b = FnBuilder::new(
                &core,
                if const_cur {
                    "coerce_const"
                } else {
                    "coerce_var"
                },
            );
            b.set_ret(TypeId::ANY);
            let n = b.param("n", TypeId::INT);
            let c = b.assign(
                "c",
                cell_int,
                Value::Builtin {
                    op: Builtin::CellNew,
                    args: vec![Const::Int(0).into()],
                },
            );
            let out = b.var("out", TypeId::ANY);
            let i = b.var("i", TypeId::INT);
            b.loop_(Some(out), vec![(i, Const::Int(0).into())], |b| {
                if const_cur {
                    b.let_(
                        None,
                        Value::Builtin {
                            op: Builtin::CellSet,
                            args: vec![c.into(), Const::Int(1).into()],
                        },
                    );
                }
                let x = b.assign(
                    "x",
                    TypeId::INT,
                    Value::Builtin {
                        op: Builtin::CellGet,
                        args: vec![c.into()],
                    },
                );
                let more = b.assign(
                    "more",
                    TypeId::BOOL,
                    Value::Prim {
                        op: PrimOp::Lt,
                        ty: PrimTy::I32,
                        args: vec![i.into(), n.into()],
                    },
                );
                let arm_out = b.var("arm_out", TypeId::ANY);
                b.if_(
                    Some(arm_out),
                    more,
                    |b| {
                        let next = b.assign(
                            "next",
                            TypeId::INT,
                            Value::Prim {
                                op: PrimOp::Add,
                                ty: PrimTy::I32,
                                args: vec![x.into(), Const::Int(1).into()],
                            },
                        );
                        b.let_(
                            None,
                            Value::Builtin {
                                op: Builtin::CellSet,
                                args: vec![c.into(), next.into()],
                            },
                        );
                        let next_i = b.assign(
                            "next_i",
                            TypeId::INT,
                            Value::Prim {
                                op: PrimOp::Add,
                                ty: PrimTy::I32,
                                args: vec![i.into(), Const::Int(1).into()],
                            },
                        );
                        b.term(Term::Recur(vec![next_i.into()]));
                    },
                    |b| {
                        let boxed = b.assign("boxed", TypeId::ANY, Value::Coerce(x));
                        b.term(Term::Yield(Some(boxed.into())));
                    },
                );
                b.term(Term::Yield(Some(arm_out.into())));
            });
            b.term(Term::Return(Some(out.into())));

            let func = b.finish();
            let mut m = Module::new(core);
            m.add(func);
            assert_eq!(
                super::run(&mut m),
                1,
                "expected promotion with Value::Coerce:\n{}",
                crate::dump(&m)
            );
            verify(&m).expect("Flow IR with substituted Value::Coerce must verify");
            to_heap_with(&mut m, true);
            verify(&m).expect("Heap IR must verify");
        }
    }
}
