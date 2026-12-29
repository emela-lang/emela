//! Leaf-loop scalar `Cell` promotion: keeps a mutable scalar `Cell` (`State[Int]`, `State[Float]`,
//! `State[Int64]`, `State[Bool]`) in a loop variable across iterations and flushes it back to the
//! cell once on every loop exit.
//!
//! Runs at [`Stage::Flow`] right before [`super::array_loops`], so loops driven by `Std.State`
//! become pure scalar loops and qualify for array bounds-check hoisting as well.

use emela_core::{Builtin, TypeId};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::heap::compact;
use crate::ir::{
    FnId, Function, Module, Operand, SeqId, Stage, Stmt, SwitchOn, Term, Value, VarData, VarId,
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
                    rewrite_recur_seq(f, body, cand.cell, &reaches, &mut subst, &mut cur);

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

fn find_candidate(f: &Function, loop_vars: &[VarId], body: SeqId) -> Option<Candidate> {
    let mut reaches = FxHashMap::default();
    if !compute_reaches_recur(f, body, &mut reaches) {
        return None;
    }
    let mut local_defs: FxHashSet<VarId> = loop_vars.iter().copied().collect();
    collect_local_defs(f, body, &mut local_defs);

    let mut target_cell: Option<VarId> = None;
    let mut elem_ty: Option<(TypeId, Repr)> = None;
    let mut saw_set = false;

    if !check_recur_seq(
        f,
        body,
        &reaches,
        &local_defs,
        &mut target_cell,
        &mut elem_ty,
        &mut saw_set,
    ) {
        return None;
    }
    let cell = target_cell?;
    let (ty, repr) = elem_ty?;
    if !saw_set || !matches!(repr, Repr::I32 | Repr::I64 | Repr::F64) {
        return None;
    }
    Some(Candidate {
        cell,
        elem_ty: ty,
        elem_repr: repr,
    })
}

fn seq_has_cell_set(f: &Function, seq_id: SeqId, cell: Option<VarId>) -> bool {
    let seq = &f.seqs[seq_id];
    for &sid in &seq.stmts {
        match &f.stmts[sid] {
            Stmt::Let {
                value:
                    Value::Builtin {
                        op: Builtin::CellSet,
                        args,
                    },
                ..
            } if cell.is_none()
                || matches!(args.first(), Some(Operand::Var(c)) if Some(*c) == cell) =>
            {
                return true;
            }
            Stmt::If { then, else_, .. }
                if seq_has_cell_set(f, *then, cell) || seq_has_cell_set(f, *else_, cell) =>
            {
                return true;
            }
            Stmt::Switch { cases, default, .. }
                if cases.iter().any(|c| seq_has_cell_set(f, c.body, cell))
                    || default.is_some_and(|d| seq_has_cell_set(f, d, cell)) =>
            {
                return true;
            }
            Stmt::Block { body, .. } | Stmt::Loop { body, .. }
                if seq_has_cell_set(f, *body, cell) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Validates every sequence that can reach `Term::Recur` so that:
/// - Only one outer scalar `Cell` is ever read/written along recur paths.
/// - No calls, fibers, defects, suspensions, or other cells execute on any recur path.
/// - No non-tail `If` modifies the cell and then joins back into a recur path (keeping SSA
///   single-valued without phi insertion).
fn check_recur_seq(
    f: &Function,
    seq_id: SeqId,
    reaches: &FxHashMap<SeqId, bool>,
    local_defs: &FxHashSet<VarId>,
    target_cell: &mut Option<VarId>,
    elem_ty: &mut Option<(TypeId, Repr)>,
    saw_set: &mut bool,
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
                    let [Operand::Var(c)] = args.as_slice() else {
                        return false;
                    };
                    if local_defs.contains(c) {
                        return false;
                    }
                    if let Some(prev) = *target_cell {
                        if prev != *c {
                            return false;
                        }
                    } else {
                        *target_cell = Some(*c);
                    }
                    let Some(d) = dst else { return false };
                    let info = (f.vars[*d].ty, f.vars[*d].repr);
                    if let Some(prev) = *elem_ty {
                        if prev != info {
                            return false;
                        }
                    } else {
                        *elem_ty = Some(info);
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
                    if let Some(prev) = *target_cell {
                        if prev != *c {
                            return false;
                        }
                    } else {
                        *target_cell = Some(*c);
                    }
                    if let Operand::Var(v) = val {
                        let info = (f.vars[*v].ty, f.vars[*v].repr);
                        if let Some(prev) = *elem_ty {
                            if prev != info {
                                return false;
                            }
                        } else {
                            *elem_ty = Some(info);
                        }
                    }
                    *saw_set = true;
                }
                Value::Call { .. }
                | Value::Fiber { .. }
                | Value::Closure(_)
                | Value::MakeClosure { .. }
                | Value::Builtin {
                    op: Builtin::CellNew | Builtin::Panic | Builtin::Todo | Builtin::AssertFail,
                    ..
                } => return false,
                Value::Builtin { op, .. } if !op.info().pure => return false,
                _ => {
                    // Reject any value that may defect or escape the cell itself.
                    let mut touches_cell = false;
                    if let Some(c) = *target_cell {
                        value.for_each_var(|v| touches_cell |= v == c);
                    }
                    if touches_cell {
                        return false;
                    }
                }
            },
            Stmt::If {
                dst, then, else_, ..
            } => {
                let r_then = reaches[then];
                let r_else = reaches[else_];
                let tail_if = is_last
                    && match (&seq.term, dst) {
                        (Term::Unreachable, None) => true,
                        (Term::Yield(Some(Operand::Var(v))), Some(d)) => v == d,
                        (Term::Yield(None), None) => true,
                        _ => false,
                    };
                if !tail_if
                    && (seq_has_cell_set(f, *then, *target_cell)
                        || seq_has_cell_set(f, *else_, *target_cell))
                {
                    return false;
                }
                if r_then
                    && !check_recur_seq(
                        f,
                        *then,
                        reaches,
                        local_defs,
                        target_cell,
                        elem_ty,
                        saw_set,
                    )
                {
                    return false;
                }
                if r_else
                    && !check_recur_seq(
                        f,
                        *else_,
                        reaches,
                        local_defs,
                        target_cell,
                        elem_ty,
                        saw_set,
                    )
                {
                    return false;
                }
            }
            _ => return false,
        }
    }
    matches!(
        seq.term,
        Term::Recur(_) | Term::Yield(_) | Term::Unreachable
    )
}

fn rewrite_recur_seq(
    f: &mut Function,
    seq_id: SeqId,
    cell: VarId,
    reaches: &FxHashMap<SeqId, bool>,
    subst: &mut FxHashMap<VarId, Operand>,
    cur: &mut Operand,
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
                subst_value(&mut value, subst);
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
                for arm in [then, else_] {
                    if reaches[&arm] {
                        let mut arm_cur = cur.clone();
                        rewrite_recur_seq(f, arm, cell, reaches, subst, &mut arm_cur);
                    } else {
                        flush_exit_seq(f, arm, cell, cur, subst);
                    }
                }
                out.push(sid);
            }
            _ => out.push(sid),
        }
    }
    f.seqs[seq_id].stmts = out;
    let mut term = f.seqs[seq_id].term.clone();
    subst_term(&mut term, subst);
    if let Term::Recur(ref mut args) = term {
        args.push(cur.clone());
    }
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
    for sid in stmts {
        match f.stmts[sid].clone() {
            Stmt::Let {
                dst,
                mut value,
                on_defect,
                on_suspend,
            } => {
                subst_value(&mut value, subst);
                if let Some(d) = on_defect {
                    subst_seq_deep(f, d, subst);
                }
                if let Value::Call {
                    on_fail: Some(crate::ir::OnFail::Handle { body, .. }),
                    ..
                }
                | Value::Fiber {
                    on_fail: Some(crate::ir::OnFail::Handle { body, .. }),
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
            }
            Stmt::Switch {
                dst,
                on,
                cases,
                default,
            } => {
                let on = match on {
                    SwitchOn::Tag(v) => SwitchOn::Tag(subst_var(v, subst)),
                    SwitchOn::Lit(v) => SwitchOn::Lit(subst_var(v, subst)),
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
            }
            Stmt::Block { body, .. } => subst_seq_deep(f, body, subst),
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
            }
            Stmt::Protect { body, cleanup, .. } => {
                subst_seq_deep(f, body, subst);
                subst_seq_deep(f, cleanup, subst);
            }
            Stmt::Dup(_) | Stmt::Drop(_) => {}
        }
    }
    let mut term = f.seqs[seq_id].term.clone();
    subst_term(&mut term, subst);
    f.seqs[seq_id].term = term;
}

fn subst_var(v: VarId, subst: &FxHashMap<VarId, Operand>) -> VarId {
    match subst.get(&v) {
        Some(Operand::Var(x)) => *x,
        _ => v,
    }
}

fn subst_op(op: &Operand, subst: &FxHashMap<VarId, Operand>) -> Operand {
    match op {
        Operand::Var(v) => subst.get(v).cloned().unwrap_or_else(|| op.clone()),
        Operand::Const(_) => op.clone(),
    }
}

fn subst_value(v: &mut Value, subst: &FxHashMap<VarId, Operand>) {
    let ops = |xs: &mut Vec<Operand>| {
        for o in xs.iter_mut() {
            *o = subst_op(o, subst);
        }
    };
    match v {
        Value::Prim { args, .. }
        | Value::Builtin { args, .. }
        | Value::Call { args, .. }
        | Value::Make { args, .. }
        | Value::Tuple(args)
        | Value::Runtime { args, .. }
        | Value::Fiber { args, .. } => ops(args),
        Value::List { elems, tail } => {
            ops(elems);
            if let Some(t) = tail {
                *t = subst_op(t, subst);
            }
        }
        Value::Closure(c) => {
            for x in &mut c.captures {
                *x = subst_var(*x, subst);
            }
        }
        Value::MakeClosure { captures, .. } => {
            for x in captures {
                *x = subst_var(*x, subst);
            }
        }
        Value::Const(_)
        | Value::FnRef(_)
        | Value::Field { .. }
        | Value::Tag(_)
        | Value::TupleGet { .. }
        | Value::ListIsEmpty(_)
        | Value::ListHead(_)
        | Value::ListTail(_)
        | Value::EnvGet { .. }
        | Value::EvExtend { .. }
        | Value::EvLookup { .. }
        | Value::Handler { .. }
        | Value::IsError { .. }
        | Value::AsError { .. }
        | Value::Coerce(_) => {}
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
