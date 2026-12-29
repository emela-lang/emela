//! Enum deforestation, unboxed `Int.parse` fusion, and loop-tail phase merging on the mid-stage
//! LIR (`Stage::ClosuresConverted`).
//!
//! Three rewrites eliminate short-lived heap enum allocations before reference counting runs:
//!
//! 0. **Worker/Wrapper unboxed `Int.parse` fusion** (Peyton Jones & Launchbury 1991; Gill & Hutton
//!    JFP 2009): when `opt_var = Builtin::IntParse(s)` is consumed solely by `SwitchOn::Tag(opt_var)`
//!    and `Value::Field { base: opt_var, index: 0, .. }` inside the `Some` (variant 0) arm and never
//!    escapes, rewrite it to `raw_var: Int64 = Builtin::IntParseI64(s)`, replace each tag switch
//!    with `is_ok = (raw_var != i64::MIN); if is_ok { some_body } else { none_body }`, and replace
//!    every `Some` field read with `Builtin::Int64ToInt(raw_var)`. No `Option[Int]` cell is
//!    allocated.
//! 1. **Producer-to-switch deforestation**: when a compound statement (`If`, `Switch`, `Block`, or
//!    `Loop`) produces an enum value `v` solely via `Value::Make` leaves and `v` is immediately
//!    consumed only by `Stmt::Switch { on: SwitchOn::Tag(v), .. }` (and `Value::Field` reads inside
//!    its arms), each `Make` leaf is replaced directly by the matching switch arm with its field
//!    reads substituted by the `Make` arguments, wrapped in a `Stmt::Block`. No enum cell is
//!    allocated and no tag switch runs.
//! 2. **Loop-tail phase merge**: when an outer `Stmt::Loop` ends in an inner `Stmt::Loop` that
//!    produces such an enum `v` and an immediately following `SwitchOn::Tag(v)` whose arms `Recur`
//!    to the outer loop (the classic `next(perm, count, 1, n) match { Next(..) -> run(..); Done ->
//!    .. }` pattern), the two loops merge into a single `Stmt::Loop` with a `Bool` phase flag. Dead
//!    reference-typed slots of the outer loop are reused by the inner loop's reference variables so
//!    no extra reference slot or duplication is introduced, and every `Make` allocation disappears.
//!
//! # Contract
//!
//! - **Preconditions**: `m.stage == Stage::ClosuresConverted` (before `explicit_defects`,
//!   `state_machines`, and `insert_rc`).
//! - **Postconditions**: `m` remains at `Stage::ClosuresConverted` and passes `verify_function` on
//!   every rewritten function.
//! - **Preserves**: evaluation order, effects, failures, defects, `Protect` cleanups, evidence
//!   tables, and finalizer drop points (types that may hold a finalizer are excluded).

use emela_core::intrinsics::Builtin;
use emela_core::opt::reduce::may_hold_finalizer;
use emela_core::{CtorRef, EnumId, Type, TypeId};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::heap::{clone_seq, compact};
use crate::ir::{
    Callee, Case, CaseKey, Const, FnId, Function, LabelData, LabelId, Module, OnFail, Operand,
    PrimOp, PrimTy, Seq, SeqId, Stage, Stmt, StmtId, SwitchOn, Term, Value, VarData, VarId,
};
use crate::repr::Repr;

/// Maximum estimated statements cloned when splicing switch arms into `Make` exits.
const MAX_COPIED_STMTS: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
enum RewriteKind {
    None,
    IntParse,
    EnumDeforest,
}

/// Runs unboxed `Int.parse` fusion, enum deforestation, and loop-tail phase merging across every
/// function of `m`.
///
/// Returns the number of producer-switch pairs eliminated.
pub(crate) fn run(m: &mut Module) -> u32 {
    if m.stage != Stage::ClosuresConverted {
        return 0;
    }
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    let mut total = 0u32;
    let mut deforested_any = false;
    for id in ids {
        let f = &m.functions[id];
        if f.body.is_none()
            || !f.stmts.iter().any(|(_, s)| {
                matches!(
                    s,
                    Stmt::Switch {
                        on: SwitchOn::Tag(_),
                        ..
                    }
                )
            })
        {
            continue;
        }
        let mut f = f.clone();
        let mut changed = 0u32;
        loop {
            match rewrite_function(&m.core, &mut f) {
                RewriteKind::None => break,
                RewriteKind::IntParse => {
                    changed += 1;
                    f = compact(&f);
                }
                RewriteKind::EnumDeforest => {
                    changed += 1;
                    deforested_any = true;
                    f = compact(&f);
                }
            }
        }
        if changed > 0 {
            m.functions[id] = f;
            super::check_function(m, id);
            total += changed;
        }
    }
    if deforested_any {
        // Deforesting an enum wrapper such as `Option[(String, Int, Bool)]` can expose newly
        // non-escaping tuple/record allocations after the initial `sra::run` pass.
        let _ = super::sra::run(m, true);
    }
    total
}

/// Runs at most one rewrite pass over `f` (starting with unboxed `Int.parse` fusion, then
/// loop-tail merges, then direct producer-switch deforestation) so callers compact before
/// iterating again.
fn rewrite_function(core: &emela_core::Module, f: &mut Function) -> RewriteKind {
    let Some(body) = f.body else {
        return RewriteKind::None;
    };
    let seqs = reachable_seqs(f, body);
    let use_counts = count_var_uses(f, &seqs);

    // 0. Worker/Wrapper unboxed `Int.parse` fusion (`Builtin::IntParse` -> `Builtin::IntParseI64`).
    if try_fuse_int_parse(core, f, body, &seqs, &use_counts) {
        return RewriteKind::IntParse;
    }

    // 1. Try loop-tail phase merge (`outer_loop { prefix; v = inner_loop; switch tag v { ... } }`).
    for &seq_id in &seqs {
        let stmts = f.seqs[seq_id].stmts.clone();
        for &stmt_id in &stmts {
            if matches!(f.stmts[stmt_id], Stmt::Loop { .. })
                && try_merge_loop_tail(core, f, stmt_id, &use_counts)
            {
                return RewriteKind::EnumDeforest;
            }
        }
    }

    // 2. Try direct producer-to-switch deforestation (`v = If/Switch/Block/Loop; switch tag v`).
    for &seq_id in &seqs {
        let stmts = f.seqs[seq_id].stmts.clone();
        for i in 0..stmts.len().saturating_sub(1) {
            let prod_id = stmts[i];
            let sw_id = stmts[i + 1];
            if try_deforest_adjacent(core, f, seq_id, i, prod_id, sw_id, &use_counts) {
                return RewriteKind::EnumDeforest;
            }
        }
    }
    RewriteKind::None
}

// ---------------------------------------------------------------------------
// Rewrite 0: Worker/Wrapper unboxed `Int.parse` fusion
// ---------------------------------------------------------------------------

struct IntParseSwitch {
    parent_seq: SeqId,
    switch_stmt: StmtId,
    dst: Option<VarId>,
    some_seq: SeqId,
    none_seq: SeqId,
}

struct IntParsePlan {
    switches: Vec<IntParseSwitch>,
    field_reads: Vec<(SeqId, StmtId, Option<VarId>)>,
    valid_uses: usize,
}

/// Checks that `ty` is an `Option[Int]`-shaped non-external, non-error 2-variant enum with
/// variant 0 carrying a single `Int` payload and variant 1 carrying no payload.
fn is_option_int_enum(core: &emela_core::Module, ty: TypeId) -> Option<EnumId> {
    let Type::Enum(enum_id, ty_args) = core.ty(ty) else {
        return None;
    };
    let def = &core.enums[*enum_id];
    if def.external || def.error || def.variants.len() != 2 {
        return None;
    }
    if def.variants[0].tys.len() != 1 || !def.variants[1].tys.is_empty() {
        return None;
    }
    let field0 = match core.ty(def.variants[0].tys[0]) {
        Type::Param(i) => *ty_args.get(*i)?,
        _ => def.variants[0].tys[0],
    };
    if field0 != TypeId::INT {
        return None;
    }
    Some(*enum_id)
}

fn collect_int_parse_uses(
    f: &Function,
    seq_id: SeqId,
    opt_var: VarId,
    enum_id: EnumId,
    in_some_arm: bool,
    plan: &mut IntParsePlan,
) -> bool {
    let seq = &f.seqs[seq_id];
    for &sid in &seq.stmts {
        match &f.stmts[sid] {
            Stmt::Switch {
                dst,
                on: SwitchOn::Tag(v),
                cases,
                default,
            } if *v == opt_var => {
                let Some(some_seq) = find_arm(cases, *default, 0) else {
                    return false;
                };
                let Some(none_seq) = find_arm(cases, *default, 1) else {
                    return false;
                };
                plan.valid_uses += 1;
                plan.switches.push(IntParseSwitch {
                    parent_seq: seq_id,
                    switch_stmt: sid,
                    dst: *dst,
                    some_seq,
                    none_seq,
                });
                if some_seq == none_seq {
                    if !collect_int_parse_uses(f, some_seq, opt_var, enum_id, false, plan) {
                        return false;
                    }
                } else {
                    if !collect_int_parse_uses(f, some_seq, opt_var, enum_id, true, plan) {
                        return false;
                    }
                    if !collect_int_parse_uses(f, none_seq, opt_var, enum_id, false, plan) {
                        return false;
                    }
                }
            }
            Stmt::Let {
                dst,
                value: Value::Field { base, ctor, index },
                on_defect: None,
                on_suspend: None,
            } if *base == opt_var => {
                if !in_some_arm
                    || ctor.enum_id != enum_id
                    || ctor.variant != 0
                    || *index != 0
                    || dst
                        .is_some_and(|d| f.vars[d].ty != TypeId::INT || f.vars[d].repr != Repr::I32)
                {
                    return false;
                }
                plan.valid_uses += 1;
                plan.field_reads.push((seq_id, sid, *dst));
            }
            stmt => {
                let mut escapes = false;
                stmt_direct_vars(stmt, &mut |u| {
                    if u == opt_var {
                        escapes = true;
                    }
                });
                if escapes {
                    return false;
                }
                for child in stmt_child_seqs(stmt) {
                    if !collect_int_parse_uses(f, child, opt_var, enum_id, in_some_arm, plan) {
                        return false;
                    }
                }
            }
        }
    }
    let mut escapes = false;
    term_vars(&seq.term, &mut |u| {
        if u == opt_var {
            escapes = true;
        }
    });
    !escapes
}

fn try_fuse_int_parse(
    core: &emela_core::Module,
    f: &mut Function,
    body: SeqId,
    seqs: &[SeqId],
    use_counts: &FxHashMap<VarId, usize>,
) -> bool {
    for &seq_id in seqs {
        let stmts = f.seqs[seq_id].stmts.clone();
        for let_id in stmts {
            let Stmt::Let {
                dst: Some(opt_var),
                value:
                    Value::Builtin {
                        op: Builtin::IntParse,
                        args,
                    },
                on_defect: None,
                on_suspend: None,
            } = &f.stmts[let_id]
            else {
                continue;
            };
            if args.len() != 1 {
                continue;
            }
            let opt_var = *opt_var;
            let Some(enum_id) = is_option_int_enum(core, f.vars[opt_var].ty) else {
                continue;
            };
            let total_uses = use_counts.get(&opt_var).copied().unwrap_or(0);
            if total_uses == 0 {
                continue;
            }
            let mut plan = IntParsePlan {
                switches: Vec::new(),
                field_reads: Vec::new(),
                valid_uses: 0,
            };
            if !collect_int_parse_uses(f, body, opt_var, enum_id, false, &mut plan)
                || plan.switches.is_empty()
                || plan.valid_uses != total_uses
            {
                continue;
            }

            // All preconditions hold: rewrite `IntParse` -> `IntParseI64` and tag switches -> `If`.
            let raw_var = f.vars.alloc(VarData {
                hint: format!("{}_i64", f.vars[opt_var].hint),
                repr: Repr::I64,
                ty: TypeId::INT64,
            });
            if let Stmt::Let {
                dst,
                value: Value::Builtin { op, .. },
                ..
            } = &mut f.stmts[let_id]
            {
                *dst = Some(raw_var);
                *op = Builtin::IntParseI64;
            }
            for (field_seq, field_stmt, field_dst) in plan.field_reads {
                if field_dst.is_some() {
                    if let Stmt::Let { value, .. } = &mut f.stmts[field_stmt] {
                        *value = Value::Builtin {
                            op: Builtin::Int64ToInt,
                            args: vec![Operand::Var(raw_var)],
                        };
                    }
                } else {
                    f.seqs[field_seq].stmts.retain(|&s| s != field_stmt);
                }
            }
            for sw in plan.switches {
                let else_seq = if sw.some_seq == sw.none_seq {
                    clone_seq(f, sw.none_seq)
                } else {
                    sw.none_seq
                };
                let is_ok = f.vars.alloc(VarData {
                    hint: "parse_ok".to_owned(),
                    repr: Repr::I32,
                    ty: TypeId::BOOL,
                });
                let check_stmt = f.stmts.alloc(Stmt::Let {
                    dst: Some(is_ok),
                    value: Value::Prim {
                        op: PrimOp::Ne,
                        ty: PrimTy::I64,
                        args: vec![
                            Operand::Var(raw_var),
                            Operand::Const(Const::Int64(i64::MIN)),
                        ],
                    },
                    on_defect: None,
                    on_suspend: None,
                });
                let if_stmt = f.stmts.alloc(Stmt::If {
                    dst: sw.dst,
                    cond: Operand::Var(is_ok),
                    then: sw.some_seq,
                    else_: else_seq,
                });
                let parent_stmts = &mut f.seqs[sw.parent_seq].stmts;
                let pos = parent_stmts
                    .iter()
                    .position(|&s| s == sw.switch_stmt)
                    .expect("switch statement in parent seq");
                parent_stmts.splice(pos..=pos, [check_stmt, if_stmt]);
            }
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Candidate analysis
// ---------------------------------------------------------------------------

struct MakeExit {
    seq_id: SeqId,
    make_stmt: StmtId,
    ctor: CtorRef,
    args: Vec<Operand>,
    /// If this exit originally ended in `Term::Break { label, value }`, the target block label;
    /// `None` if it ended in `Term::Yield(value)`.
    break_label: Option<LabelId>,
}

struct ProducerInfo {
    exits: Vec<MakeExit>,
    /// Intermediate tail-forwarding compound statements (their `dst`s were only forwarded upward).
    forwarding: Vec<(SeqId, StmtId)>,
}

fn eligible_enum(core: &emela_core::Module, ty: TypeId) -> Option<EnumId> {
    let Type::Enum(enum_id, _) = core.ty(ty) else {
        return None;
    };
    let def = &core.enums[*enum_id];
    if def.external || def.error || may_hold_finalizer(core, ty) {
        return None;
    }
    Some(*enum_id)
}

/// A tag switch consumer, either a bare `Stmt::Switch { on: SwitchOn::Tag(v), .. }` or the
/// `Stmt::Block { dst, label, body: [Stmt::Switch { dst: None, on: SwitchOn::Tag(v), .. }] }`
/// wrapper that `from_core` emits for every Core IR `Expr::Match`.
struct TagSwitch {
    switch_stmt: StmtId,
    dst: Option<VarId>,
    scrutinee: VarId,
    block_label: Option<LabelId>,
    cases: Vec<Case>,
    default: Option<SeqId>,
}

fn unwrap_tag_switch(f: &Function, consumer_id: StmtId) -> Option<TagSwitch> {
    match &f.stmts[consumer_id] {
        Stmt::Switch {
            dst,
            on: SwitchOn::Tag(v),
            cases,
            default,
        } => Some(TagSwitch {
            switch_stmt: consumer_id,
            dst: *dst,
            scrutinee: *v,
            block_label: None,
            cases: cases.clone(),
            default: *default,
        }),
        Stmt::Block { dst, label, body } => {
            let seq = &f.seqs[*body];
            if seq.stmts.len() != 1 || !matches!(seq.term, Term::Unreachable) {
                return None;
            }
            let sw_id = seq.stmts[0];
            let Stmt::Switch {
                dst: None,
                on: SwitchOn::Tag(v),
                cases,
                default,
            } = &f.stmts[sw_id]
            else {
                return None;
            };
            if seq_has_on_fail_break(f, *body, *label) {
                return None;
            }
            Some(TagSwitch {
                switch_stmt: sw_id,
                dst: *dst,
                scrutinee: *v,
                block_label: Some(*label),
                cases: cases.clone(),
                default: *default,
            })
        }
        _ => None,
    }
}

/// Verifies `v` is used ONLY by `sw_id` (`SwitchOn::Tag(v)`) and `Value::Field { base: v, .. }`
/// inside `sw_id`'s arms (with no `on_defect` / `on_suspend`).
fn scrutinee_only_in_switch(
    f: &Function,
    v: VarId,
    sw_id: StmtId,
    use_counts: &FxHashMap<VarId, usize>,
) -> bool {
    let Stmt::Switch {
        on: SwitchOn::Tag(on_v),
        cases,
        default,
        ..
    } = &f.stmts[sw_id]
    else {
        return false;
    };
    if *on_v != v {
        return false;
    }
    let mut inside_uses = 1usize; // `SwitchOn::Tag(v)` itself
    let mut valid = true;
    for case in cases {
        check_switch_arm_uses(f, case.body, v, &mut inside_uses, &mut valid);
    }
    if let Some(d) = default {
        check_switch_arm_uses(f, *d, v, &mut inside_uses, &mut valid);
    }
    valid && use_counts.get(&v).copied().unwrap_or(0) == inside_uses
}

fn check_switch_arm_uses(
    f: &Function,
    seq_id: SeqId,
    v: VarId,
    count: &mut usize,
    valid: &mut bool,
) {
    if !*valid {
        return;
    }
    let seq = &f.seqs[seq_id];
    for &sid in &seq.stmts {
        match &f.stmts[sid] {
            Stmt::Let {
                value: Value::Field { base, .. },
                on_defect: None,
                on_suspend: None,
                ..
            } if *base == v => {
                *count += 1;
            }
            stmt => {
                stmt_direct_vars(stmt, &mut |u| {
                    if u == v {
                        *valid = false;
                    }
                });
                for child in stmt_child_seqs(stmt) {
                    check_switch_arm_uses(f, child, v, count, valid);
                }
            }
        }
    }
    term_vars(&seq.term, &mut |u| {
        if u == v {
            *valid = false;
        }
    });
}

/// Collects all value-producing exits of a compound producer statement (`If`, `Switch`, `Block`, or
/// `Loop`), ensuring every value-producing path constructs `enum_id` via a single-use `Value::Make`.
fn collect_producer_exits(
    f: &Function,
    prod_id: StmtId,
    enum_id: EnumId,
    use_counts: &FxHashMap<VarId, usize>,
    allow_nested_label_breaks: bool,
) -> Option<ProducerInfo> {
    let mut info = ProducerInfo {
        exits: Vec::new(),
        forwarding: Vec::new(),
    };
    match &f.stmts[prod_id] {
        Stmt::If { then, else_, .. } => {
            collect_seq_exits(
                f,
                *then,
                None,
                enum_id,
                use_counts,
                allow_nested_label_breaks,
                &mut info,
            )?;
            collect_seq_exits(
                f,
                *else_,
                None,
                enum_id,
                use_counts,
                allow_nested_label_breaks,
                &mut info,
            )?;
        }
        Stmt::Switch { cases, default, .. } => {
            for case in cases {
                collect_seq_exits(
                    f,
                    case.body,
                    None,
                    enum_id,
                    use_counts,
                    allow_nested_label_breaks,
                    &mut info,
                )?;
            }
            if let Some(d) = default {
                collect_seq_exits(
                    f,
                    *d,
                    None,
                    enum_id,
                    use_counts,
                    allow_nested_label_breaks,
                    &mut info,
                )?;
            }
        }
        Stmt::Block { label, body, .. } => {
            if seq_has_on_fail_break(f, *body, *label) {
                return None;
            }
            collect_seq_exits(
                f,
                *body,
                Some(*label),
                enum_id,
                use_counts,
                allow_nested_label_breaks,
                &mut info,
            )?;
        }
        Stmt::Loop { body, .. } => {
            collect_seq_exits(
                f,
                *body,
                None,
                enum_id,
                use_counts,
                allow_nested_label_breaks,
                &mut info,
            )?;
        }
        _ => return None,
    }
    if info.exits.is_empty() {
        return None;
    }
    Some(info)
}

fn collect_label_breaks(
    f: &Function,
    seq_id: SeqId,
    lbl: LabelId,
    enum_id: EnumId,
    use_counts: &FxHashMap<VarId, usize>,
    info: &mut ProducerInfo,
) -> Option<()> {
    let seq = &f.seqs[seq_id];
    for &sid in &seq.stmts {
        if !stmt_breaks_to(f, sid, lbl) {
            continue;
        }
        match &f.stmts[sid] {
            Stmt::Switch { cases, default, .. } => {
                for case in cases {
                    collect_label_breaks(f, case.body, lbl, enum_id, use_counts, info)?;
                }
                if let Some(def) = default {
                    collect_label_breaks(f, *def, lbl, enum_id, use_counts, info)?;
                }
            }
            Stmt::If { then, else_, .. } => {
                collect_label_breaks(f, *then, lbl, enum_id, use_counts, info)?;
                collect_label_breaks(f, *else_, lbl, enum_id, use_counts, info)?;
            }
            Stmt::Block { body, .. } => {
                collect_label_breaks(f, *body, lbl, enum_id, use_counts, info)?;
            }
            _ => return None,
        }
    }
    if let Term::Break { label, value } = &seq.term
        && *label == lbl
    {
        let Some(Operand::Var(yv)) = value else {
            return None;
        };
        return resolve_yielded_var(f, seq_id, *yv, enum_id, use_counts, true, Some(lbl), info);
    }
    Some(())
}

fn collect_seq_exits(
    f: &Function,
    seq_id: SeqId,
    target_label: Option<LabelId>,
    enum_id: EnumId,
    use_counts: &FxHashMap<VarId, usize>,
    allow_nested_label_breaks: bool,
    info: &mut ProducerInfo,
) -> Option<()> {
    let seq = &f.seqs[seq_id];
    // Any nested statement could break to `target_label`; for direct deforestation, allow arbitrary
    // nested `Block`/`If`/`Switch` constructs (such as `from_core`'s `block 'next` decision trees),
    // never crossing `Protect` or `Loop`.
    if let Some(lbl) = target_label {
        let n = seq.stmts.len();
        for (idx, &sid) in seq.stmts.iter().enumerate() {
            if !stmt_breaks_to(f, sid, lbl) {
                continue;
            }
            if allow_nested_label_breaks {
                match &f.stmts[sid] {
                    Stmt::Switch { cases, default, .. } => {
                        for case in cases {
                            collect_label_breaks(f, case.body, lbl, enum_id, use_counts, info)?;
                        }
                        if let Some(def) = default {
                            collect_label_breaks(f, *def, lbl, enum_id, use_counts, info)?;
                        }
                        continue;
                    }
                    Stmt::If { then, else_, .. } => {
                        collect_label_breaks(f, *then, lbl, enum_id, use_counts, info)?;
                        collect_label_breaks(f, *else_, lbl, enum_id, use_counts, info)?;
                        continue;
                    }
                    Stmt::Block { body, .. } => {
                        collect_label_breaks(f, *body, lbl, enum_id, use_counts, info)?;
                        continue;
                    }
                    _ => return None,
                }
            }
            if idx + 1 == n && matches!(seq.term, Term::Unreachable) {
                match &f.stmts[sid] {
                    Stmt::Switch {
                        dst: None,
                        cases,
                        default,
                        ..
                    } => {
                        for case in cases {
                            collect_seq_exits(
                                f,
                                case.body,
                                Some(lbl),
                                enum_id,
                                use_counts,
                                false,
                                info,
                            )?;
                        }
                        if let Some(def) = default {
                            collect_seq_exits(
                                f,
                                *def,
                                Some(lbl),
                                enum_id,
                                use_counts,
                                false,
                                info,
                            )?;
                        }
                        return Some(());
                    }
                    Stmt::If {
                        dst: None,
                        then,
                        else_,
                        ..
                    } => {
                        collect_seq_exits(f, *then, Some(lbl), enum_id, use_counts, false, info)?;
                        collect_seq_exits(f, *else_, Some(lbl), enum_id, use_counts, false, info)?;
                        return Some(());
                    }
                    _ => return None,
                }
            }
            return None;
        }
    }
    match &seq.term {
        Term::Return(_)
        | Term::Fail(_)
        | Term::Recur(_)
        | Term::Defect(..)
        | Term::Unwind
        | Term::Unreachable => Some(()),
        Term::Break { label, value } => {
            if Some(*label) != target_label {
                return Some(());
            }
            let Some(Operand::Var(yv)) = value else {
                return None;
            };
            resolve_yielded_var(
                f,
                seq_id,
                *yv,
                enum_id,
                use_counts,
                allow_nested_label_breaks,
                Some(*label),
                info,
            )
        }
        Term::Yield(Some(Operand::Var(yv))) => resolve_yielded_var(
            f,
            seq_id,
            *yv,
            enum_id,
            use_counts,
            allow_nested_label_breaks,
            None,
            info,
        ),
        Term::Yield(_) => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_yielded_var(
    f: &Function,
    seq_id: SeqId,
    yv: VarId,
    enum_id: EnumId,
    use_counts: &FxHashMap<VarId, usize>,
    allow_nested_label_breaks: bool,
    exit_break_label: Option<LabelId>,
    info: &mut ProducerInfo,
) -> Option<()> {
    if use_counts.get(&yv).copied().unwrap_or(0) != 1 {
        return None;
    }
    let &last_id = f.seqs[seq_id].stmts.last()?;
    match &f.stmts[last_id] {
        Stmt::Let {
            dst: Some(d),
            value: Value::Make { ctor, args },
            on_defect: None,
            on_suspend: None,
        } if *d == yv && ctor.enum_id == enum_id => {
            info.exits.push(MakeExit {
                seq_id,
                make_stmt: last_id,
                ctor: *ctor,
                args: args.clone(),
                break_label: exit_break_label,
            });
            Some(())
        }
        Stmt::If {
            dst: Some(d),
            then,
            else_,
            ..
        } if *d == yv => {
            info.forwarding.push((seq_id, last_id));
            collect_seq_exits(
                f,
                *then,
                None,
                enum_id,
                use_counts,
                allow_nested_label_breaks,
                info,
            )?;
            collect_seq_exits(
                f,
                *else_,
                None,
                enum_id,
                use_counts,
                allow_nested_label_breaks,
                info,
            )?;
            Some(())
        }
        Stmt::Switch {
            dst: Some(d),
            cases,
            default,
            ..
        } if *d == yv => {
            info.forwarding.push((seq_id, last_id));
            for case in cases {
                collect_seq_exits(
                    f,
                    case.body,
                    None,
                    enum_id,
                    use_counts,
                    allow_nested_label_breaks,
                    info,
                )?;
            }
            if let Some(def) = default {
                collect_seq_exits(
                    f,
                    *def,
                    None,
                    enum_id,
                    use_counts,
                    allow_nested_label_breaks,
                    info,
                )?;
            }
            Some(())
        }
        Stmt::Block {
            dst: Some(d),
            label,
            body,
        } if *d == yv => {
            if seq_has_on_fail_break(f, *body, *label) {
                return None;
            }
            info.forwarding.push((seq_id, last_id));
            collect_seq_exits(
                f,
                *body,
                Some(*label),
                enum_id,
                use_counts,
                allow_nested_label_breaks,
                info,
            )?;
            Some(())
        }
        _ => None,
    }
}

fn find_arm(cases: &[Case], default: Option<SeqId>, variant: usize) -> Option<SeqId> {
    for case in cases {
        if case.keys.contains(&CaseKey::Variant(variant)) {
            return Some(case.body);
        }
    }
    default
}

/// Checks that every `Make` exit has a matching arm, every `Field` read on `v` in that arm matches
/// the `Make` argument type, and the total copied statement count fits `MAX_COPIED_STMTS`.
fn validate_arms_for_exits(
    f: &Function,
    v: VarId,
    exits: &[MakeExit],
    cases: &[Case],
    default: Option<SeqId>,
) -> Option<()> {
    let mut copied = 0usize;
    for exit in exits {
        let arm_seq = find_arm(cases, default, exit.ctor.variant)?;
        copied += count_seq_stmts(f, arm_seq);
        if copied > MAX_COPIED_STMTS {
            return None;
        }
        if !arm_fields_compatible(f, arm_seq, v, &exit.args) {
            return None;
        }
    }
    Some(())
}

fn arm_fields_compatible(f: &Function, seq_id: SeqId, v: VarId, args: &[Operand]) -> bool {
    let seq = &f.seqs[seq_id];
    for &sid in &seq.stmts {
        if let Stmt::Let {
            dst,
            value: Value::Field { base, index, .. },
            ..
        } = &f.stmts[sid]
            && *base == v
        {
            let Some(arg) = args.get(*index) else {
                return false;
            };
            if let Some(d) = dst {
                match arg {
                    Operand::Var(av) => {
                        if f.vars[*d].ty != f.vars[*av].ty || f.vars[*d].repr != f.vars[*av].repr {
                            return false;
                        }
                    }
                    Operand::Const(c) => {
                        if const_repr(c) != f.vars[*d].repr {
                            return false;
                        }
                    }
                }
            }
        }
        for child in stmt_child_seqs(&f.stmts[sid]) {
            if !arm_fields_compatible(f, child, v, args) {
                return false;
            }
        }
    }
    true
}

// ---------------------------------------------------------------------------
// Rewrite 1: Direct producer -> SwitchOn::Tag deforestation
// ---------------------------------------------------------------------------

fn try_deforest_adjacent(
    core: &emela_core::Module,
    f: &mut Function,
    parent_seq: SeqId,
    prod_pos: usize,
    prod_id: StmtId,
    sw_id: StmtId,
    use_counts: &FxHashMap<VarId, usize>,
) -> bool {
    let Some(v) = f.stmts[prod_id].dst() else {
        return false;
    };
    if !matches!(
        f.stmts[prod_id],
        Stmt::If { .. } | Stmt::Switch { .. } | Stmt::Block { .. } | Stmt::Loop { .. }
    ) {
        return false;
    }
    let Some(ts) = unwrap_tag_switch(f, sw_id) else {
        return false;
    };
    if ts.scrutinee != v {
        return false;
    }
    let Some(enum_id) = eligible_enum(core, f.vars[v].ty) else {
        return false;
    };
    if !scrutinee_only_in_switch(f, v, ts.switch_stmt, use_counts) {
        return false;
    }
    let Some(info) = collect_producer_exits(f, prod_id, enum_id, use_counts, true) else {
        return false;
    };
    // If the producer is a `Loop`, never splice an arm containing a free `Recur` (which targets an
    // enclosing loop; Rewrite 2 handles that case safely).
    if matches!(f.stmts[prod_id], Stmt::Loop { .. }) {
        for exit in &info.exits {
            let Some(arm) = find_arm(&ts.cases, ts.default, exit.ctor.variant) else {
                return false;
            };
            if seq_has_free_recur(f, arm) {
                return false;
            }
        }
    }
    if validate_arms_for_exits(f, v, &info.exits, &ts.cases, ts.default).is_none() {
        return false;
    }

    // All preconditions hold; perform the rewrite.
    let done_label = f.labels.alloc(LabelData {
        hint: "enum_sra".to_owned(),
    });
    clear_stmt_dst(&mut f.stmts[prod_id]);
    for &(fwd_seq, fwd_stmt) in &info.forwarding {
        clear_stmt_dst(&mut f.stmts[fwd_stmt]);
        f.seqs[fwd_seq].term = Term::Unreachable;
    }

    for exit in info.exits {
        let arm_seq = find_arm(&ts.cases, ts.default, exit.ctor.variant).expect("validated arm");
        let cloned = clone_seq(f, arm_seq);
        substitute_field_reads(f, cloned, v, &exit.args);
        if let Some(blk_lbl) = ts.block_label {
            rename_break_label_in_seq(f, cloned, blk_lbl, done_label);
        } else {
            rewrite_top_yield_to_break(f, cloned, done_label);
        }

        let cloned_data = f.seqs[cloned].clone();
        let target = &mut f.seqs[exit.seq_id];
        debug_assert_eq!(target.stmts.last(), Some(&exit.make_stmt));
        target.stmts.pop();
        target.stmts.extend(cloned_data.stmts);
        target.term = cloned_data.term;
    }

    let block_body = f.seqs.alloc(Seq {
        stmts: vec![prod_id],
        term: Term::Unreachable,
    });
    let block_stmt = f.stmts.alloc(Stmt::Block {
        dst: ts.dst,
        label: done_label,
        body: block_body,
    });
    // Replace `[prod_id, sw_id]` with `[block_stmt]`.
    f.seqs[parent_seq]
        .stmts
        .splice(prod_pos..=prod_pos + 1, [block_stmt]);
    true
}

// ---------------------------------------------------------------------------
// Rewrite 2: Outer loop tail `inner_loop` + `SwitchOn::Tag` phase merge
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum MergedSlot {
    /// Reuses an existing slot of the merged loop (`1 + outer_idx`).
    Slot(usize),
}

fn try_merge_loop_tail(
    core: &emela_core::Module,
    f: &mut Function,
    outer_id: StmtId,
    use_counts: &FxHashMap<VarId, usize>,
) -> bool {
    let Stmt::Loop {
        dst: outer_dst,
        vars: outer_vars,
        inits: outer_inits,
        body: outer_body,
    } = f.stmts[outer_id].clone()
    else {
        return false;
    };
    let outer_seq = f.seqs[outer_body].clone();
    if outer_seq.stmts.len() < 2 {
        return false;
    }
    let inner_id = outer_seq.stmts[outer_seq.stmts.len() - 2];
    let sw_id = outer_seq.stmts[outer_seq.stmts.len() - 1];
    let prefix = &outer_seq.stmts[..outer_seq.stmts.len() - 2];

    // The outer body must yield the switch's destination directly (tail position).
    let Some(ts) = unwrap_tag_switch(f, sw_id) else {
        return false;
    };
    let v = ts.scrutinee;
    let tail_matches = match (&outer_seq.term, ts.dst) {
        (Term::Yield(Some(Operand::Var(yv))), Some(sd)) => *yv == sd,
        (Term::Yield(None), None) => true,
        _ => false,
    };
    if !tail_matches {
        return false;
    }

    let Stmt::Loop {
        dst: Some(inner_dst),
        vars: inner_vars,
        inits: inner_inits,
        body: inner_body,
    } = f.stmts[inner_id].clone()
    else {
        return false;
    };
    if inner_dst != v {
        return false;
    }
    // Keep prefix simple: no `Protect` and no direct `Recur` to `outer` inside `prefix`.
    if prefix
        .iter()
        .any(|&s| stmt_has_protect(f, s) || stmt_has_free_recur(f, s))
    {
        return false;
    }

    let Some(enum_id) = eligible_enum(core, f.vars[v].ty) else {
        return false;
    };
    if !scrutinee_only_in_switch(f, v, ts.switch_stmt, use_counts) {
        return false;
    }
    let Some(info) = collect_producer_exits(f, inner_id, enum_id, use_counts, false) else {
        return false;
    };
    // Only merge loops when at least one reachable switch arm actually recurs to the outer loop;
    // otherwise Rewrite 1 handles it without needing a phase flag.
    let mut has_outer_recur = false;
    for exit in &info.exits {
        let Some(arm) = find_arm(&ts.cases, ts.default, exit.ctor.variant) else {
            return false;
        };
        has_outer_recur |= seq_has_free_recur(f, arm);
    }
    if !has_outer_recur {
        return false;
    }
    if validate_arms_for_exits(f, v, &info.exits, &ts.cases, ts.default).is_none() {
        return false;
    }

    // Collect variables used inside the switch arms AND free variables used inside `inner_body`
    // (anything live across the `phase = false -> true` boundary), plus variables defined inside
    // `prefix`.
    let mut used_in_phase1 = FxHashSet::default();
    for case in &ts.cases {
        collect_used_vars_in_seq(f, case.body, &mut used_in_phase1);
    }
    if let Some(d) = ts.default {
        collect_used_vars_in_seq(f, d, &mut used_in_phase1);
    }
    used_in_phase1.remove(&v);

    let mut inner_used = FxHashSet::default();
    collect_used_vars_in_seq(f, inner_body, &mut inner_used);
    let mut inner_defs: FxHashSet<VarId> = inner_vars.iter().copied().collect();
    for &sid in &f.seqs[inner_body].stmts {
        collect_defined_vars_in_stmt(f, sid, &mut inner_defs);
    }
    for u in inner_used {
        if !inner_defs.contains(&u) {
            used_in_phase1.insert(u);
        }
    }

    let mut defs_in_prefix = FxHashSet::default();
    for &sid in prefix {
        collect_defined_vars_in_stmt(f, sid, &mut defs_in_prefix);
    }
    let mut live_prefix: Vec<VarId> = defs_in_prefix
        .iter()
        .copied()
        .filter(|x| used_in_phase1.contains(x))
        .collect();
    live_prefix.sort_by_key(|x| x.into_raw().into_u32());

    // Live prefix variables carried into the inner loop must be scalars so outer entry init is
    // zero-cost (no dummy reference allocations).
    if live_prefix
        .iter()
        .any(|&x| zero_const_for_type(core, f.vars[x].ty).is_none())
    {
        return false;
    }

    // Build slot mapping:
    //   slot 0: `phase: Bool`
    //   slots 1 ..= outer_vars.len(): `outer_vars`
    //   slots (1 + outer_vars.len()) .. : extra scalar slots
    let mut dead_outer_available: Vec<usize> = (0..outer_vars.len())
        .filter(|&idx| !used_in_phase1.contains(&outer_vars[idx]))
        .collect();
    let mut merged_vars: Vec<VarId> = Vec::with_capacity(1 + outer_vars.len() + inner_vars.len());
    let mut merged_inits: Vec<Operand> =
        Vec::with_capacity(1 + outer_vars.len() + inner_vars.len());
    let mut extra_zeros: Vec<Operand> = Vec::new();

    let phase_var = f.vars.alloc(VarData {
        hint: "phase".to_owned(),
        repr: Repr::I32,
        ty: TypeId::BOOL,
    });
    merged_vars.push(phase_var);
    merged_inits.push(Operand::Const(Const::Bool(false)));
    for (&ov, init) in outer_vars.iter().zip(outer_inits.iter()) {
        merged_vars.push(ov);
        merged_inits.push(init.clone());
    }

    // Map each inner loop variable to either a dead outer slot of the exact same type, or a fresh
    // scalar slot.
    let mut inner_slots: Vec<MergedSlot> = Vec::with_capacity(inner_vars.len());
    let mut used_outer_slots: FxHashSet<usize> = FxHashSet::default();
    for &iv in &inner_vars {
        let iv_ty = f.vars[iv].ty;
        let iv_repr = f.vars[iv].repr;
        if let Some(pos) = dead_outer_available.iter().position(|&idx| {
            f.vars[outer_vars[idx]].ty == iv_ty && f.vars[outer_vars[idx]].repr == iv_repr
        }) {
            let outer_idx = dead_outer_available.remove(pos);
            used_outer_slots.insert(outer_idx);
            inner_slots.push(MergedSlot::Slot(1 + outer_idx));
        } else if let Some(z) = zero_const_for_type(core, iv_ty) {
            let slot = merged_vars.len();
            let nv = f.vars.alloc(f.vars[iv].clone());
            merged_vars.push(nv);
            merged_inits.push(Operand::Const(z.clone()));
            extra_zeros.push(Operand::Const(z));
            inner_slots.push(MergedSlot::Slot(slot));
        } else {
            return false;
        }
    }

    // Never keep an unused dead `Repr::Ref` outer variable live across the inner loop: that could
    // keep an array's refcount at 2 and turn in-place `Array.set` inside `inner` into a copy.
    for &remaining_idx in &dead_outer_available {
        if f.vars[outer_vars[remaining_idx]].repr == Repr::Ref {
            return false;
        }
    }

    // Map each scalar `live_prefix` variable to either a remaining dead outer scalar slot of the
    // exact same type, or a fresh scalar slot.
    let mut prefix_slots: FxHashMap<VarId, MergedSlot> = FxHashMap::default();
    for &px in &live_prefix {
        let px_ty = f.vars[px].ty;
        let px_repr = f.vars[px].repr;
        if let Some(pos) = dead_outer_available.iter().position(|&idx| {
            f.vars[outer_vars[idx]].ty == px_ty && f.vars[outer_vars[idx]].repr == px_repr
        }) {
            let outer_idx = dead_outer_available.remove(pos);
            prefix_slots.insert(px, MergedSlot::Slot(1 + outer_idx));
        } else {
            let z = zero_const_for_type(core, px_ty).expect("scalar live_prefix checked");
            let slot = merged_vars.len();
            let nv = f.vars.alloc(f.vars[px].clone());
            merged_vars.push(nv);
            merged_inits.push(Operand::Const(z.clone()));
            extra_zeros.push(Operand::Const(z));
            prefix_slots.insert(px, MergedSlot::Slot(slot));
        }
    }

    // Build transition `Recur` args for `phase = false` -> `phase = true`:
    //   slot 0 = true
    //   each slot assigned to `inner_slots[j]` gets `inner_inits[j]`
    //   each slot assigned to `prefix_slots[px]` gets `Operand::Var(px)`
    //   every other slot keeps `Operand::Var(merged_vars[slot])`
    let mut to_inner_args: Vec<Operand> = merged_vars.iter().map(|&mv| Operand::Var(mv)).collect();
    to_inner_args[0] = Operand::Const(Const::Bool(true));
    for (j, MergedSlot::Slot(slot)) in inner_slots.iter().enumerate() {
        to_inner_args[*slot] = inner_inits[j].clone();
    }
    for (&px, MergedSlot::Slot(slot)) in &prefix_slots {
        to_inner_args[*slot] = Operand::Var(px);
    }

    // Rename `inner_vars[j]` -> `merged_vars[inner_slots[j]]` AND any `prefix`-defined vars read
    // inside `inner_body` -> `merged_vars[prefix_slots[px]]` across `inner_body` FIRST.
    let mut inner_rename: FxHashMap<VarId, VarId> = FxHashMap::default();
    for (j, &iv) in inner_vars.iter().enumerate() {
        let MergedSlot::Slot(slot) = inner_slots[j];
        inner_rename.insert(iv, merged_vars[slot]);
    }
    for (&px, &MergedSlot::Slot(slot)) in &prefix_slots {
        inner_rename.insert(px, merged_vars[slot]);
    }
    rename_vars_in_seq(f, inner_body, &inner_rename);

    // Rewrite every free `Term::Recur` inside `inner_body` (originally targeting `inner_id`) to
    // recur on the merged loop with `phase = true`, updating `inner_slots` and preserving all
    // other slots.
    rewrite_inner_recurs(f, inner_body, &merged_vars, &inner_slots);

    // Retype or clear intermediate tail-forwarding compound statements inside `inner_body` so they
    // match `outer_dst` instead of the eliminated enum `v`.
    for &(fwd_seq, fwd_stmt) in &info.forwarding {
        match outer_dst {
            Some(od) => {
                if let Some(fd) = f.stmts[fwd_stmt].dst() {
                    f.vars[fd].repr = f.vars[od].repr;
                    f.vars[fd].ty = f.vars[od].ty;
                }
            }
            None => {
                clear_stmt_dst(&mut f.stmts[fwd_stmt]);
                match &mut f.seqs[fwd_seq].term {
                    Term::Break { value, .. } => *value = None,
                    term => *term = Term::Yield(None),
                }
            }
        }
    }

    // Prepare prefix-var -> merged-var rename map for cloned switch arms.
    let prefix_rename: FxHashMap<VarId, VarId> = prefix_slots
        .iter()
        .map(|(&px, &MergedSlot::Slot(slot))| (px, merged_vars[slot]))
        .collect();

    // Splice each `Make` exit of `inner_body` with the matching cloned switch arm.
    for mut exit in info.exits {
        // Apply `inner_rename` to the captured `exit.args` as well!
        for arg in &mut exit.args {
            if let Operand::Var(av) = arg
                && let Some(&nv) = inner_rename.get(av)
            {
                *av = nv;
            }
        }
        let arm_seq = find_arm(&ts.cases, ts.default, exit.ctor.variant).expect("validated arm");
        let cloned = clone_seq(f, arm_seq);
        substitute_field_reads(f, cloned, v, &exit.args);
        if !prefix_rename.is_empty() {
            rename_vars_in_seq(f, cloned, &prefix_rename);
        }
        rewrite_outer_recurs(f, cloned, &extra_zeros);
        if let Some(blk_lbl) = ts.block_label {
            if matches!(f.seqs[cloned].term, Term::Yield(None)) {
                f.seqs[cloned].term = Term::Unreachable;
            }
            if let Some(exit_lbl) = exit.break_label {
                rename_break_label_in_seq(f, cloned, blk_lbl, exit_lbl);
            } else {
                convert_block_breaks_to_yield(f, cloned, blk_lbl, outer_dst);
            }
        } else if let Some(exit_lbl) = exit.break_label {
            rewrite_top_yield_to_break(f, cloned, exit_lbl);
        }

        let cloned_data = f.seqs[cloned].clone();
        let target = &mut f.seqs[exit.seq_id];
        debug_assert_eq!(target.stmts.last(), Some(&exit.make_stmt));
        target.stmts.pop();
        target.stmts.extend(cloned_data.stmts);
        target.term = cloned_data.term;
    }

    let phase_false_seq = f.seqs.alloc(Seq {
        stmts: prefix.to_vec(),
        term: Term::Recur(to_inner_args),
    });
    let if_dst = outer_dst.map(|od| f.vars.alloc(f.vars[od].clone()));
    let dispatch_if = f.stmts.alloc(Stmt::If {
        dst: if_dst,
        cond: Operand::Var(phase_var),
        then: inner_body,
        else_: phase_false_seq,
    });
    let new_body = f.seqs.alloc(Seq {
        stmts: vec![dispatch_if],
        term: Term::Yield(if_dst.map(Operand::Var)),
    });
    f.stmts[outer_id] = Stmt::Loop {
        dst: outer_dst,
        vars: merged_vars,
        inits: merged_inits,
        body: new_body,
    };
    true
}

// ---------------------------------------------------------------------------
// Rewriting helpers
// ---------------------------------------------------------------------------

fn substitute_field_reads(f: &mut Function, root: SeqId, scrutinee: VarId, args: &[Operand]) {
    let mut subst: FxHashMap<VarId, VarId> = FxHashMap::default();
    replace_fields_in_seq(f, root, scrutinee, args, &mut subst);
    if !subst.is_empty() {
        rename_vars_in_seq(f, root, &subst);
    }
}

fn replace_fields_in_seq(
    f: &mut Function,
    seq_id: SeqId,
    scrutinee: VarId,
    args: &[Operand],
    subst: &mut FxHashMap<VarId, VarId>,
) {
    let stmts = f.seqs[seq_id].stmts.clone();
    let mut kept = Vec::with_capacity(stmts.len());
    for sid in stmts {
        let mut remove = false;
        if let Stmt::Let {
            dst,
            value: Value::Field { base, index, .. },
            ..
        } = &f.stmts[sid]
            && *base == scrutinee
        {
            let arg = args[*index].clone();
            match (*dst, arg) {
                (None, _) => {
                    remove = true;
                }
                (Some(d), Operand::Var(av)) => {
                    subst.insert(d, av);
                    remove = true;
                }
                (Some(_), Operand::Const(c)) => {
                    if let Stmt::Let { value, .. } = &mut f.stmts[sid] {
                        *value = Value::Const(c);
                    }
                }
            }
        } else {
            for child in stmt_child_seqs(&f.stmts[sid]) {
                replace_fields_in_seq(f, child, scrutinee, args, subst);
            }
        }
        if !remove {
            kept.push(sid);
        }
    }
    f.seqs[seq_id].stmts = kept;
}

fn rewrite_top_yield_to_break(f: &mut Function, seq_id: SeqId, label: LabelId) {
    if let Term::Yield(value) = f.seqs[seq_id].term.clone() {
        f.seqs[seq_id].term = Term::Break { label, value };
    }
}

fn rename_break_label_in_seq(f: &mut Function, seq_id: SeqId, from: LabelId, to: LabelId) {
    let stmts = f.seqs[seq_id].stmts.clone();
    for sid in stmts {
        for child in stmt_child_seqs(&f.stmts[sid]) {
            rename_break_label_in_seq(f, child, from, to);
        }
    }
    if let Term::Break { label, .. } = &mut f.seqs[seq_id].term
        && *label == from
    {
        *label = to;
    }
}

/// Converts breaks targeting the unwrapped match `Block` label `blk_lbl` into a tail `Yield` of
/// `seq_id`. When only the top-level terminator breaks to `blk_lbl`, it becomes `Term::Yield`
/// directly; if nested statements also break to `blk_lbl`, the sequence is wrapped in a fresh
/// `Stmt::Block` whose result is yielded.
fn convert_block_breaks_to_yield(
    f: &mut Function,
    seq_id: SeqId,
    blk_lbl: LabelId,
    outer_dst: Option<VarId>,
) {
    let nested_breaks = f.seqs[seq_id]
        .stmts
        .iter()
        .any(|&sid| stmt_breaks_to(f, sid, blk_lbl));
    if !nested_breaks {
        if let Term::Break { label, value } = f.seqs[seq_id].term.clone()
            && label == blk_lbl
        {
            f.seqs[seq_id].term = Term::Yield(value);
        }
        return;
    }
    let fresh_lbl = f.labels.alloc(LabelData {
        hint: "enum_sra_arm".to_owned(),
    });
    rename_break_label_in_seq(f, seq_id, blk_lbl, fresh_lbl);
    let inner = f.seqs.alloc(f.seqs[seq_id].clone());
    let blk_dst = outer_dst.map(|od| f.vars.alloc(f.vars[od].clone()));
    let blk = f.stmts.alloc(Stmt::Block {
        dst: blk_dst,
        label: fresh_lbl,
        body: inner,
    });
    f.seqs[seq_id].stmts = vec![blk];
    f.seqs[seq_id].term = Term::Yield(blk_dst.map(Operand::Var));
}

fn rewrite_inner_recurs(
    f: &mut Function,
    seq_id: SeqId,
    merged_vars: &[VarId],
    inner_slots: &[MergedSlot],
) {
    let stmts = f.seqs[seq_id].stmts.clone();
    for sid in stmts {
        // Do NOT descend into nested loops (their `Recur` targets the nested loop, not `inner`).
        if matches!(f.stmts[sid], Stmt::Loop { .. }) {
            continue;
        }
        for child in stmt_child_seqs(&f.stmts[sid]) {
            rewrite_inner_recurs(f, child, merged_vars, inner_slots);
        }
    }
    if let Term::Recur(old_args) = f.seqs[seq_id].term.clone() {
        let mut new_args: Vec<Operand> = merged_vars.iter().map(|&mv| Operand::Var(mv)).collect();
        new_args[0] = Operand::Const(Const::Bool(true));
        for (j, MergedSlot::Slot(slot)) in inner_slots.iter().enumerate() {
            new_args[*slot] = old_args[j].clone();
        }
        f.seqs[seq_id].term = Term::Recur(new_args);
    }
}

fn rewrite_outer_recurs(f: &mut Function, seq_id: SeqId, extra_zeros: &[Operand]) {
    let stmts = f.seqs[seq_id].stmts.clone();
    for sid in stmts {
        if matches!(f.stmts[sid], Stmt::Loop { .. }) {
            continue;
        }
        for child in stmt_child_seqs(&f.stmts[sid]) {
            rewrite_outer_recurs(f, child, extra_zeros);
        }
    }
    if let Term::Recur(old_args) = f.seqs[seq_id].term.clone() {
        let mut new_args = Vec::with_capacity(1 + old_args.len() + extra_zeros.len());
        new_args.push(Operand::Const(Const::Bool(false)));
        new_args.extend(old_args);
        new_args.extend(extra_zeros.iter().cloned());
        f.seqs[seq_id].term = Term::Recur(new_args);
    }
}

fn rename_vars_in_seq(f: &mut Function, seq_id: SeqId, map: &FxHashMap<VarId, VarId>) {
    let stmts = f.seqs[seq_id].stmts.clone();
    for sid in stmts {
        rename_vars_in_stmt(&mut f.stmts[sid], map);
        for child in stmt_child_seqs(&f.stmts[sid]) {
            rename_vars_in_seq(f, child, map);
        }
    }
    rename_vars_in_term(&mut f.seqs[seq_id].term, map);
}

fn rename_vars_in_stmt(stmt: &mut Stmt, map: &FxHashMap<VarId, VarId>) {
    let ren = |v: &mut VarId| {
        if let Some(&to) = map.get(v) {
            *v = to;
        }
    };
    let ren_op = |o: &mut Operand| {
        if let Operand::Var(v) = o {
            ren(v);
        }
    };
    match stmt {
        Stmt::Let { value, .. } => value.for_each_var_mut(ren),
        Stmt::If { cond, .. } => ren_op(cond),
        Stmt::Switch { on, .. } => {
            let (SwitchOn::Tag(v) | SwitchOn::Lit(v)) = on;
            ren(v);
        }
        Stmt::Loop { inits, .. } => inits.iter_mut().for_each(ren_op),
        Stmt::Block { .. } | Stmt::Protect { .. } => {}
        Stmt::Dup(v) | Stmt::Drop(v) => ren(v),
    }
}

fn rename_vars_in_term(term: &mut Term, map: &FxHashMap<VarId, VarId>) {
    let ren_op = |o: &mut Operand| {
        if let Operand::Var(v) = o
            && let Some(&to) = map.get(v)
        {
            *v = to;
        }
    };
    match term {
        Term::Yield(Some(o))
        | Term::Return(Some(o))
        | Term::Break { value: Some(o), .. }
        | Term::Fail(o)
        | Term::Defect(o, _) => ren_op(o),
        Term::Recur(args) => args.iter_mut().for_each(ren_op),
        Term::Yield(None)
        | Term::Return(None)
        | Term::Break { value: None, .. }
        | Term::Unwind
        | Term::Unreachable => {}
    }
}

fn clear_stmt_dst(stmt: &mut Stmt) {
    match stmt {
        Stmt::Let { dst, .. }
        | Stmt::If { dst, .. }
        | Stmt::Switch { dst, .. }
        | Stmt::Loop { dst, .. }
        | Stmt::Block { dst, .. }
        | Stmt::Protect { dst, .. } => *dst = None,
        Stmt::Dup(_) | Stmt::Drop(_) => {}
    }
}

// ---------------------------------------------------------------------------
// Inspection helpers
// ---------------------------------------------------------------------------

fn reachable_seqs(f: &Function, root: SeqId) -> Vec<SeqId> {
    let mut seen = FxHashSet::default();
    let mut out = Vec::new();
    fn visit(f: &Function, id: SeqId, seen: &mut FxHashSet<SeqId>, out: &mut Vec<SeqId>) {
        if !seen.insert(id) {
            return;
        }
        out.push(id);
        for &sid in &f.seqs[id].stmts {
            for child in stmt_child_seqs(&f.stmts[sid]) {
                visit(f, child, seen, out);
            }
        }
    }
    visit(f, root, &mut seen, &mut out);
    out
}

fn stmt_child_seqs(stmt: &Stmt) -> Vec<SeqId> {
    let mut out = Vec::new();
    match stmt {
        Stmt::Let {
            value, on_defect, ..
        } => {
            if let Some(d) = on_defect {
                out.push(*d);
            }
            if let Value::Call { on_fail, .. } | Value::Fiber { on_fail, .. } = value
                && let Some(OnFail::Handle { body, .. }) = on_fail
            {
                out.push(*body);
            }
        }
        Stmt::If { then, else_, .. } => {
            out.push(*then);
            out.push(*else_);
        }
        Stmt::Switch { cases, default, .. } => {
            for c in cases {
                out.push(c.body);
            }
            if let Some(d) = default {
                out.push(*d);
            }
        }
        Stmt::Loop { body, .. } | Stmt::Block { body, .. } => out.push(*body),
        Stmt::Protect { body, cleanup, .. } => {
            out.push(*body);
            out.push(*cleanup);
        }
        Stmt::Dup(_) | Stmt::Drop(_) => {}
    }
    out
}

fn stmt_direct_vars(stmt: &Stmt, f: &mut impl FnMut(VarId)) {
    match stmt {
        Stmt::Let { value, .. } => value.for_each_var(f),
        Stmt::If { cond, .. } => {
            if let Operand::Var(v) = cond {
                f(*v);
            }
        }
        Stmt::Switch { on, .. } => {
            let (SwitchOn::Tag(v) | SwitchOn::Lit(v)) = on;
            f(*v);
        }
        Stmt::Loop { inits, .. } => {
            for o in inits {
                if let Operand::Var(v) = o {
                    f(*v);
                }
            }
        }
        Stmt::Block { .. } | Stmt::Protect { .. } => {}
        Stmt::Dup(v) | Stmt::Drop(v) => f(*v),
    }
}

fn term_vars(term: &Term, f: &mut impl FnMut(VarId)) {
    match term {
        Term::Yield(Some(Operand::Var(v)))
        | Term::Return(Some(Operand::Var(v)))
        | Term::Break {
            value: Some(Operand::Var(v)),
            ..
        }
        | Term::Fail(Operand::Var(v))
        | Term::Defect(Operand::Var(v), _) => f(*v),
        Term::Recur(args) => {
            for o in args {
                if let Operand::Var(v) = o {
                    f(*v);
                }
            }
        }
        _ => {}
    }
}

fn count_var_uses(f: &Function, seqs: &[SeqId]) -> FxHashMap<VarId, usize> {
    let mut counts = FxHashMap::default();
    for &seq_id in seqs {
        let seq = &f.seqs[seq_id];
        for &sid in &seq.stmts {
            stmt_direct_vars(&f.stmts[sid], &mut |v| {
                *counts.entry(v).or_insert(0) += 1;
            });
        }
        term_vars(&seq.term, &mut |v| {
            *counts.entry(v).or_insert(0) += 1;
        });
    }
    counts
}

fn collect_used_vars_in_seq(f: &Function, seq_id: SeqId, out: &mut FxHashSet<VarId>) {
    let seq = &f.seqs[seq_id];
    for &sid in &seq.stmts {
        stmt_direct_vars(&f.stmts[sid], &mut |v| {
            out.insert(v);
        });
        for child in stmt_child_seqs(&f.stmts[sid]) {
            collect_used_vars_in_seq(f, child, out);
        }
    }
    term_vars(&seq.term, &mut |v| {
        out.insert(v);
    });
}

fn collect_defined_vars_in_stmt(f: &Function, sid: StmtId, out: &mut FxHashSet<VarId>) {
    if let Some(d) = f.stmts[sid].dst() {
        out.insert(d);
    }
    if let Stmt::Loop { vars, .. } = &f.stmts[sid] {
        out.extend(vars.iter().copied());
    }
    for child in stmt_child_seqs(&f.stmts[sid]) {
        for &csid in &f.seqs[child].stmts {
            collect_defined_vars_in_stmt(f, csid, out);
        }
    }
}

fn count_seq_stmts(f: &Function, seq_id: SeqId) -> usize {
    let seq = &f.seqs[seq_id];
    let mut n = seq.stmts.len();
    for &sid in &seq.stmts {
        for child in stmt_child_seqs(&f.stmts[sid]) {
            n += count_seq_stmts(f, child);
        }
    }
    n
}

fn seq_has_free_recur(f: &Function, seq_id: SeqId) -> bool {
    let seq = &f.seqs[seq_id];
    if matches!(seq.term, Term::Recur(_)) {
        return true;
    }
    seq.stmts.iter().any(|&sid| stmt_has_free_recur(f, sid))
}

fn stmt_has_free_recur(f: &Function, sid: StmtId) -> bool {
    if matches!(f.stmts[sid], Stmt::Loop { .. }) {
        return false;
    }
    stmt_child_seqs(&f.stmts[sid])
        .into_iter()
        .any(|c| seq_has_free_recur(f, c))
}

fn stmt_has_protect(f: &Function, sid: StmtId) -> bool {
    matches!(f.stmts[sid], Stmt::Protect { .. })
        || stmt_child_seqs(&f.stmts[sid])
            .into_iter()
            .any(|c| f.seqs[c].stmts.iter().any(|&s| stmt_has_protect(f, s)))
}

fn stmt_breaks_to(f: &Function, sid: StmtId, lbl: LabelId) -> bool {
    if let Stmt::Let {
        value: Value::Call { on_fail, .. } | Value::Fiber { on_fail, .. },
        ..
    } = &f.stmts[sid]
        && matches!(on_fail, Some(OnFail::Break(l)) if *l == lbl)
    {
        return true;
    }
    stmt_child_seqs(&f.stmts[sid]).into_iter().any(|c| {
        matches!(f.seqs[c].term, Term::Break { label, .. } if label == lbl)
            || f.seqs[c].stmts.iter().any(|&s| stmt_breaks_to(f, s, lbl))
    })
}

fn seq_has_on_fail_break(f: &Function, seq_id: SeqId, lbl: LabelId) -> bool {
    f.seqs[seq_id].stmts.iter().any(|&sid| {
        let direct = matches!(
            &f.stmts[sid],
            Stmt::Let {
                value: Value::Call { on_fail: Some(OnFail::Break(l)), .. }
                    | Value::Fiber { on_fail: Some(OnFail::Break(l)), .. },
                ..
            } if *l == lbl
        );
        direct
            || stmt_child_seqs(&f.stmts[sid])
                .into_iter()
                .any(|c| seq_has_on_fail_break(f, c, lbl))
    })
}

fn const_repr(c: &Const) -> Repr {
    match c {
        Const::Int(_) | Const::Bool(_) => Repr::I32,
        Const::Int64(_) => Repr::I64,
        Const::Float(_) => Repr::F64,
        Const::String(_) => Repr::Ref,
        Const::Unit => Repr::Void,
    }
}

fn zero_const_for_type(core: &emela_core::Module, ty: TypeId) -> Option<Const> {
    match core.ty(ty) {
        Type::Int | Type::UInt8 | Type::UInt => Some(Const::Int(0)),
        Type::Bool => Some(Const::Bool(false)),
        Type::Int64 | Type::UInt64 => Some(Const::Int64(0)),
        Type::Float => Some(Const::Float(0.0)),
        _ => None,
    }
}

#[allow(dead_code)]
fn _assert_callee_used(_: &Callee) {}

#[cfg(test)]
mod tests {
    use emela_core::{CtorRef, EnumDef, TypeId, VariantDef, VariantFields};

    use crate::ir::{Case, CaseKey, Const, Module, PrimOp, PrimTy, SwitchOn, Term, Value};
    use crate::{FnBuilder, to_heap_with};

    fn core_with_step_enum() -> (emela_core::Module, TypeId, CtorRef, CtorRef) {
        let mut core = emela_core::Module::new();
        let enum_id = core.enums.alloc(EnumDef {
            name: "Step".to_owned(),
            params: 0,
            variants: vec![
                VariantDef {
                    name: "Next".to_owned(),
                    fields: VariantFields::Positional(2),
                    tys: vec![TypeId::INT, TypeId::INT],
                },
                VariantDef::unit("Done"),
            ],
            error: false,
            external: false,
        });
        let step_ty = core.types.intern(emela_core::Type::Enum(enum_id, vec![]));
        let next = CtorRef {
            enum_id,
            variant: 0,
        };
        let done = CtorRef {
            enum_id,
            variant: 1,
        };
        (core, step_ty, next, done)
    }

    #[test]
    fn deforests_if_make_switch_completely() {
        let (core, step_ty, next, done) = core_with_step_enum();
        let mut b = FnBuilder::new(&core, "choose");
        let n = b.param("n", TypeId::INT);
        let zero = b.assign(
            "cond",
            TypeId::BOOL,
            Value::Prim {
                op: PrimOp::Gt,
                ty: PrimTy::I32,
                args: vec![n.into(), Const::Int(0).into()],
            },
        );
        let s = b.var("step", step_ty);
        b.if_(
            Some(s),
            zero,
            |b| {
                let m = b.assign(
                    "mk",
                    step_ty,
                    Value::Make {
                        ctor: next,
                        args: vec![n.into(), Const::Int(7).into()],
                    },
                );
                b.term(Term::Yield(Some(m.into())));
            },
            |b| {
                let m = b.assign(
                    "mk_done",
                    step_ty,
                    Value::Make {
                        ctor: done,
                        args: vec![],
                    },
                );
                b.term(Term::Yield(Some(m.into())));
            },
        );
        let out = b.var("out", TypeId::INT);
        let arm0 = b.seq(|b| {
            let a = b.assign(
                "a",
                TypeId::INT,
                Value::Field {
                    base: s,
                    ctor: next,
                    index: 0,
                },
            );
            let c = b.assign(
                "c",
                TypeId::INT,
                Value::Field {
                    base: s,
                    ctor: next,
                    index: 1,
                },
            );
            let sum = b.assign(
                "sum",
                TypeId::INT,
                Value::Prim {
                    op: PrimOp::Add,
                    ty: PrimTy::I32,
                    args: vec![a.into(), c.into()],
                },
            );
            b.term(Term::Yield(Some(sum.into())));
        });
        let arm1 = b.seq(|b| {
            b.term(Term::Yield(Some(Const::Int(-1).into())));
        });
        b.switch(
            Some(out),
            SwitchOn::Tag(s),
            vec![(CaseKey::Variant(0), arm0), (CaseKey::Variant(1), arm1)],
            None,
        );
        b.term(Term::Return(Some(out.into())));

        let mut func = b.finish();
        func.ret = TypeId::INT;
        let mut m = Module::new(core);
        m.add(func);
        let stats = to_heap_with(&mut m, true);
        assert!(stats.enum_sra >= 1, "expected enum_sra to fire: {stats:?}");
        let dumped = crate::dump(&m);
        assert!(!dumped.contains("make "), "Make should be gone:\n{dumped}");
        assert!(
            !dumped.contains("switch tag"),
            "Switch should be gone:\n{dumped}"
        );
    }

    #[test]
    fn merges_outer_loop_tail_inner_loop_switch() {
        let (core, step_ty, next, done) = core_with_step_enum();
        let mut b = FnBuilder::new(&core, "driver");
        let init_n = b.param("init_n", TypeId::INT);
        let res = b.var("res", TypeId::INT);
        let v_n = b.var("n", TypeId::INT);
        let v_acc = b.var("acc", TypeId::INT);
        b.loop_(
            Some(res),
            vec![(v_n, init_n.into()), (v_acc, Const::Int(0).into())],
            |b| {
                let new_acc = b.assign(
                    "new_acc",
                    TypeId::INT,
                    Value::Prim {
                        op: PrimOp::Add,
                        ty: PrimTy::I32,
                        args: vec![v_acc.into(), v_n.into()],
                    },
                );
                let step = b.var("step", step_ty);
                let iv = b.var("k", TypeId::INT);
                b.loop_(Some(step), vec![(iv, v_n.into())], |b| {
                    let is_zero = b.assign(
                        "is_zero",
                        TypeId::BOOL,
                        Value::Prim {
                            op: PrimOp::Le,
                            ty: PrimTy::I32,
                            args: vec![iv.into(), Const::Int(0).into()],
                        },
                    );
                    let r1 = b.var("r1", step_ty);
                    b.if_(
                        Some(r1),
                        is_zero,
                        |b| {
                            let d = b.assign(
                                "d",
                                step_ty,
                                Value::Make {
                                    ctor: done,
                                    args: vec![],
                                },
                            );
                            b.term(Term::Yield(Some(d.into())));
                        },
                        |b| {
                            let dec = b.assign(
                                "dec",
                                TypeId::INT,
                                Value::Prim {
                                    op: PrimOp::Sub,
                                    ty: PrimTy::I32,
                                    args: vec![iv.into(), Const::Int(1).into()],
                                },
                            );
                            let odd = b.assign(
                                "odd",
                                TypeId::BOOL,
                                Value::Prim {
                                    op: PrimOp::Gt,
                                    ty: PrimTy::I32,
                                    args: vec![dec.into(), Const::Int(0).into()],
                                },
                            );
                            let r2 = b.var("r2", step_ty);
                            b.if_(
                                Some(r2),
                                odd,
                                |b| {
                                    let mk = b.assign(
                                        "mk",
                                        step_ty,
                                        Value::Make {
                                            ctor: next,
                                            args: vec![dec.into(), Const::Int(1).into()],
                                        },
                                    );
                                    b.term(Term::Yield(Some(mk.into())));
                                },
                                |b| {
                                    b.term(Term::Recur(vec![dec.into()]));
                                },
                            );
                            b.term(Term::Yield(Some(r2.into())));
                        },
                    );
                    b.term(Term::Yield(Some(r1.into())));
                });
                let sw_out = b.var("sw_out", TypeId::INT);
                let arm0 = b.seq(|b| {
                    let next_n = b.assign(
                        "next_n",
                        TypeId::INT,
                        Value::Field {
                            base: step,
                            ctor: next,
                            index: 0,
                        },
                    );
                    b.term(Term::Recur(vec![next_n.into(), new_acc.into()]));
                });
                let arm1 = b.seq(|b| {
                    b.term(Term::Yield(Some(new_acc.into())));
                });
                b.switch(
                    Some(sw_out),
                    SwitchOn::Tag(step),
                    vec![(CaseKey::Variant(0), arm0), (CaseKey::Variant(1), arm1)],
                    None,
                );
                b.term(Term::Yield(Some(sw_out.into())));
            },
        );
        b.term(Term::Return(Some(res.into())));

        let mut func = b.finish();
        func.ret = TypeId::INT;
        let mut m = Module::new(core);
        m.add(func);
        let stats = to_heap_with(&mut m, true);
        assert!(stats.enum_sra >= 1, "expected loop merge: {stats:?}");
        let dumped = crate::dump(&m);
        assert!(
            !dumped.contains("make "),
            "Step::Next allocation must vanish:\n{dumped}"
        );
        assert!(
            !dumped.contains("switch tag"),
            "Step switch must vanish:\n{dumped}"
        );
    }

    #[test]
    fn merges_outer_loop_reusing_ref_slots_for_inner_loop() {
        let mut core = emela_core::Module::new();
        let arr_ty = core.types.intern(emela_core::Type::Array(TypeId::INT));
        let enum_id = core.enums.alloc(EnumDef {
            name: "Step".to_owned(),
            params: 0,
            variants: vec![
                VariantDef {
                    name: "Next".to_owned(),
                    fields: VariantFields::Positional(2),
                    tys: vec![arr_ty, TypeId::INT],
                },
                VariantDef::unit("Done"),
            ],
            error: false,
            external: false,
        });
        let step_ty = core.types.intern(emela_core::Type::Enum(enum_id, vec![]));
        let next = CtorRef {
            enum_id,
            variant: 0,
        };
        let done = CtorRef {
            enum_id,
            variant: 1,
        };

        let mut b = FnBuilder::new(&core, "fannkuch_shape");
        let init_arr = b.param("init_arr", arr_ty);
        let limit = b.param("limit", TypeId::INT);
        let res = b.var("res", TypeId::INT);
        let o_arr = b.var("perm", arr_ty);
        let o_r = b.var("r", TypeId::INT);
        let o_idx = b.var("idx", TypeId::INT);
        let o_sum = b.var("sum", TypeId::INT);
        b.loop_(
            Some(res),
            vec![
                (o_arr, init_arr.into()),
                (o_r, limit.into()),
                (o_idx, Const::Int(0).into()),
                (o_sum, Const::Int(0).into()),
            ],
            |b| {
                let new_sum = b.assign(
                    "new_sum",
                    TypeId::INT,
                    Value::Prim {
                        op: PrimOp::Add,
                        ty: PrimTy::I32,
                        args: vec![o_sum.into(), o_r.into()],
                    },
                );
                let step = b.var("step", step_ty);
                let i_arr = b.var("i_arr", arr_ty);
                let i_r = b.var("i_r", TypeId::INT);
                b.loop_(
                    Some(step),
                    vec![(i_arr, o_arr.into()), (i_r, Const::Int(1).into())],
                    |b| {
                        let at_end = b.assign(
                            "at_end",
                            TypeId::BOOL,
                            Value::Prim {
                                op: PrimOp::Eq,
                                ty: PrimTy::I32,
                                args: vec![i_r.into(), limit.into()],
                            },
                        );
                        let r1 = b.var("r1", step_ty);
                        b.if_(
                            Some(r1),
                            at_end,
                            |b| {
                                let d = b.assign(
                                    "d",
                                    step_ty,
                                    Value::Make {
                                        ctor: done,
                                        args: vec![],
                                    },
                                );
                                b.term(Term::Yield(Some(d.into())));
                            },
                            |b| {
                                let go_next = b.assign(
                                    "go_next",
                                    TypeId::BOOL,
                                    Value::Prim {
                                        op: PrimOp::Gt,
                                        ty: PrimTy::I32,
                                        args: vec![i_r.into(), Const::Int(2).into()],
                                    },
                                );
                                let r2 = b.var("r2", step_ty);
                                b.if_(
                                    Some(r2),
                                    go_next,
                                    |b| {
                                        let mk = b.assign(
                                            "mk",
                                            step_ty,
                                            Value::Make {
                                                ctor: next,
                                                args: vec![i_arr.into(), i_r.into()],
                                            },
                                        );
                                        b.term(Term::Yield(Some(mk.into())));
                                    },
                                    |b| {
                                        let next_r = b.assign(
                                            "next_r",
                                            TypeId::INT,
                                            Value::Prim {
                                                op: PrimOp::Add,
                                                ty: PrimTy::I32,
                                                args: vec![i_r.into(), Const::Int(1).into()],
                                            },
                                        );
                                        b.term(Term::Recur(vec![i_arr.into(), next_r.into()]));
                                    },
                                );
                                b.term(Term::Yield(Some(r2.into())));
                            },
                        );
                        b.term(Term::Yield(Some(r1.into())));
                    },
                );
                let sw_out = b.var("sw_out", TypeId::INT);
                let arm0 = b.seq(|b| {
                    let p = b.assign(
                        "p",
                        arr_ty,
                        Value::Field {
                            base: step,
                            ctor: next,
                            index: 0,
                        },
                    );
                    let r = b.assign(
                        "r",
                        TypeId::INT,
                        Value::Field {
                            base: step,
                            ctor: next,
                            index: 1,
                        },
                    );
                    let next_idx = b.assign(
                        "next_idx",
                        TypeId::INT,
                        Value::Prim {
                            op: PrimOp::Add,
                            ty: PrimTy::I32,
                            args: vec![o_idx.into(), Const::Int(1).into()],
                        },
                    );
                    b.term(Term::Recur(vec![
                        p.into(),
                        r.into(),
                        next_idx.into(),
                        new_sum.into(),
                    ]));
                });
                let arm1 = b.seq(|b| {
                    b.term(Term::Yield(Some(new_sum.into())));
                });
                b.switch(
                    Some(sw_out),
                    SwitchOn::Tag(step),
                    vec![(CaseKey::Variant(0), arm0), (CaseKey::Variant(1), arm1)],
                    None,
                );
                b.term(Term::Yield(Some(sw_out.into())));
            },
        );
        b.term(Term::Return(Some(res.into())));

        let mut func = b.finish();
        func.ret = TypeId::INT;
        let mut m = Module::new(core);
        m.add(func);
        let stats = to_heap_with(&mut m, true);
        assert!(
            stats.enum_sra >= 1,
            "expected ref-slot loop merge: {stats:?}"
        );
        let dumped = crate::dump(&m);
        assert!(!dumped.contains("make "), "Make must vanish:\n{dumped}");
        assert!(
            !dumped.contains("dup "),
            "Ref slot reuse must not dup:\n{dumped}"
        );
    }

    #[test]
    fn fuses_std_int_parse_to_unboxed_i64() {
        let mut core = emela_core::Module::new();
        let some = core.some_ctor();
        let option_int = core.enum_type(some.enum_id, vec![TypeId::INT]);
        let parse_err_enum = core.add_enum(EnumDef {
            name: "ParseError".to_owned(),
            params: 0,
            variants: vec![VariantDef::named(
                "ParseError",
                vec![("input", TypeId::STRING)],
            )],
            error: true,
            external: false,
        });
        let parse_err_ty = core.enum_type(parse_err_enum, vec![]);
        let parse_err_ctor = CtorRef {
            enum_id: parse_err_enum,
            variant: 0,
        };

        let mut b = FnBuilder::new(&core, "Std.Int.parse");
        let s = b.param("s", TypeId::STRING);
        let opt = b.assign(
            "opt",
            option_int,
            Value::Builtin {
                op: emela_core::intrinsics::Builtin::IntParse,
                args: vec![s.into()],
            },
        );
        let res = b.var("res", TypeId::INT);
        b.block(Some(res), "match", |b, lbl| {
            let arm_some = b.seq(|b| {
                let n = b.assign(
                    "n",
                    TypeId::INT,
                    Value::Field {
                        base: opt,
                        ctor: some,
                        index: 0,
                    },
                );
                b.term(Term::Break {
                    label: lbl,
                    value: Some(n.into()),
                });
            });
            let arm_none = b.seq(|b| {
                let err = b.assign(
                    "err",
                    parse_err_ty,
                    Value::Make {
                        ctor: parse_err_ctor,
                        args: vec![s.into()],
                    },
                );
                b.term(Term::Fail(err.into()));
            });
            b.switch(
                None,
                SwitchOn::Tag(opt),
                vec![
                    (CaseKey::Variant(0), arm_some),
                    (CaseKey::Variant(1), arm_none),
                ],
                None,
            );
            b.term(Term::Unreachable);
        });
        b.term(Term::Return(Some(res.into())));

        let mut func = b.finish();
        func.ret = TypeId::INT;
        func.fails = true;
        let mut m = Module::new(core);
        m.add(func);
        crate::convert_closures(&mut m);
        let first = super::run(&mut m);
        assert_eq!(first, 1, "expected IntParse fusion to fire once");
        let mid_dump = crate::dump(&m);
        assert!(
            mid_dump.contains("$Int.parse_i64"),
            "expected IntParseI64:\n{mid_dump}"
        );
        assert!(
            !mid_dump.contains("Int.parse_or_none"),
            "IntParse should vanish:\n{mid_dump}"
        );
        assert!(
            !mid_dump.contains("switch tag"),
            "Option tag switch should vanish:\n{mid_dump}"
        );
        assert!(
            mid_dump.contains("-9223372036854775808i64"),
            "expected i64::MIN sentinel check:\n{mid_dump}"
        );
        assert!(
            mid_dump.contains("Int64.to_int"),
            "expected Int64ToInt conversion:\n{mid_dump}"
        );
        // Pass must be idempotent at `Stage::ClosuresConverted`.
        let second = super::run(&mut m);
        assert_eq!(second, 0, "IntParse fusion must be idempotent");
        assert_eq!(crate::dump(&m), mid_dump);

        // Full lowering to Heap IR (defects, state machines, borrow, RC, heap opts) must verify.
        crate::explicit_defects(&mut m);
        crate::state_machines(&mut m);
        let _ = crate::opt::borrow_signature::insert_borrow_signature_with(&mut m, true);
        crate::insert_rc(&mut m);
        crate::opt::run_heap(&mut m, true);
        crate::verify(&m).expect("Heap IR after IntParse fusion must verify");
    }

    #[test]
    fn fuses_int_parse_with_wildcard_default_arm() {
        let mut core = emela_core::Module::new();
        let some = core.some_ctor();
        let option_int = core.enum_type(some.enum_id, vec![TypeId::INT]);

        let mut b = FnBuilder::new(&core, "parse_or_zero");
        let s = b.param("s", TypeId::STRING);
        let opt = b.assign(
            "opt",
            option_int,
            Value::Builtin {
                op: emela_core::intrinsics::Builtin::IntParse,
                args: vec![s.into()],
            },
        );
        let res = b.var("res", TypeId::INT);
        b.block(Some(res), "match", |b, match_lbl| {
            b.block(None, "next", |b, next_lbl| {
                let arm_some = b.seq(|b| {
                    let n = b.assign(
                        "n",
                        TypeId::INT,
                        Value::Field {
                            base: opt,
                            ctor: some,
                            index: 0,
                        },
                    );
                    b.term(Term::Break {
                        label: match_lbl,
                        value: Some(n.into()),
                    });
                });
                let arm_def = b.seq(|b| {
                    b.term(Term::Break {
                        label: next_lbl,
                        value: None,
                    });
                });
                b.switch(
                    None,
                    SwitchOn::Tag(opt),
                    vec![(CaseKey::Variant(0), arm_some)],
                    Some(arm_def),
                );
                b.term(Term::Unreachable);
            });
            b.term(Term::Break {
                label: match_lbl,
                value: Some(Const::Int(0).into()),
            });
        });
        b.term(Term::Return(Some(res.into())));

        let mut func = b.finish();
        func.ret = TypeId::INT;
        let mut m = Module::new(core);
        m.add(func);
        let stats = to_heap_with(&mut m, true);
        assert!(
            stats.enum_sra >= 1,
            "expected fusion on wildcard match: {stats:?}"
        );
        let dumped = crate::dump(&m);
        assert!(dumped.contains("$Int.parse_i64"), "{dumped}");
        assert!(!dumped.contains("Int.parse_or_none"), "{dumped}");
        assert!(!dumped.contains("switch tag"), "{dumped}");
    }

    #[test]
    fn escaping_int_parse_option_is_not_rewritten() {
        let mut core = emela_core::Module::new();
        let some = core.some_ctor();
        let option_int = core.enum_type(some.enum_id, vec![TypeId::INT]);

        let mut b = FnBuilder::new(&core, "escape_opt");
        let s = b.param("s", TypeId::STRING);
        let opt = b.assign(
            "opt",
            option_int,
            Value::Builtin {
                op: emela_core::intrinsics::Builtin::IntParse,
                args: vec![s.into()],
            },
        );
        // Inspect tag, then return `opt` itself — it escapes so must NOT be unboxed.
        let arm0 = b.seq(|b| {
            let _n = b.assign(
                "n",
                TypeId::INT,
                Value::Field {
                    base: opt,
                    ctor: some,
                    index: 0,
                },
            );
            b.term(Term::Yield(None));
        });
        let arm1 = b.seq(|b| {
            b.term(Term::Yield(None));
        });
        b.switch(
            None,
            SwitchOn::Tag(opt),
            vec![(CaseKey::Variant(0), arm0), (CaseKey::Variant(1), arm1)],
            None,
        );
        b.term(Term::Return(Some(opt.into())));

        let mut func = b.finish();
        func.ret = option_int;
        let mut m = Module::new(core);
        m.add(func);
        let stats = to_heap_with(&mut m, true);
        assert_eq!(
            stats.enum_sra, 0,
            "escaping Option[Int] must not fuse: {stats:?}"
        );
        let dumped = crate::dump(&m);
        assert!(dumped.contains("Int.parse_or_none"), "{dumped}");
        assert!(!dumped.contains("$Int.parse_i64"), "{dumped}");
    }

    /// Lowers a single-file Emela program through full Core optimization + monomorphization +
    /// post-mono optimization + LIR conversion + `to_heap_with`.
    fn lower_emela_to_heap(src: &str) -> (Module, crate::opt::Stats) {
        use emela_core::{LowerInput, Roots, lower_with};
        use emela_resolve::{
            MemoryFs, ModuleId, ModuleName, NoBuiltins, build_import_graph, collect_modules,
            imports, resolve,
        };
        use emela_types::{CheckOptions, check_program_with};
        use la_arena::ArenaMap;
        use std::path::Path;

        let files = [("main.emel", src)];
        let fs = MemoryFs::new(files.iter().map(|(path, _)| format!("src/{path}")));
        let (mut modules, diagnostics) = collect_modules(&fs, Path::new("src"), false);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let mut texts: ArenaMap<ModuleId, &str> = ArenaMap::default();
        let entry = modules
            .iter()
            .find(|(_, m)| m.file == Path::new("src/main.emel"))
            .unwrap()
            .0;
        texts.insert(entry, src);
        for (name, text) in emela_core::core_sources() {
            let (id, shadowed) =
                modules.add_core(ModuleName::parse(name), Path::new("<core>").join(name));
            assert_eq!(shadowed, None);
            texts.insert(id, text);
        }
        let mut trees = ArenaMap::default();
        let mut import_lists = ArenaMap::default();
        for (id, text) in texts.iter() {
            let parse = if modules.is_core(id) {
                emela_syntax::parse_with(text, emela_syntax::SyntaxFeatures::new(|_| true))
            } else {
                emela_syntax::parse_with(text, modules.syntax_features(id))
            };
            assert!(parse.diagnostics().is_empty(), "{:?}", parse.diagnostics());
            import_lists.insert(id, imports(&parse.tree()));
            trees.insert(id, parse.tree());
        }
        let (_, graph_diags) = build_import_graph(&modules, &import_lists);
        assert!(graph_diags.is_empty(), "{graph_diags:?}");
        let (program, res_diags) = resolve(&modules, &trees, &NoBuiltins);
        let res_diags: Vec<_> = res_diags
            .iter()
            .filter(|d| !d.to_string().contains("E1204"))
            .collect();
        assert!(res_diags.is_empty(), "{res_diags:?}");
        let main = program.modules[entry].items.iter().copied().find(|&def| {
            let data = &program.defs[def];
            data.name == "main" && data.kind == emela_resolve::hir::DefKind::Fn
        });
        let types = check_program_with(
            &program,
            &CheckOptions {
                main,
                ..CheckOptions::default()
            },
        );
        let diags: Vec<_> = types
            .diags
            .iter()
            .filter(|d| {
                !matches!(
                    d.kind,
                    emela_types::DiagnosticKind::UnusedTypeParam { .. }
                        | emela_types::DiagnosticKind::MainValueDiscarded { .. }
                        | emela_types::DiagnosticKind::UnreachableArm
                        | emela_types::DiagnosticKind::UnraisedError { .. }
                )
            })
            .collect();
        assert!(diags.is_empty(), "{diags:?}");
        let shown_paths = modules
            .iter()
            .filter(|(_, m)| m.file.starts_with("src"))
            .map(|(id, m)| (id, emela_resolve::shown_path(&m.file)))
            .collect();
        let input = LowerInput {
            hir: &program,
            types: &types,
            modules: &modules,
            sources: texts,
            entry: Some(entry),
            tests: Vec::new(),
            paths: Default::default(),
            shown_paths,
            bundled_files: emela_core::bundled_files(),
            language: Some("c"),
        };
        let lowered = lower_with(&input, Roots::Exported, true).expect("lower");
        emela_core::verify(&lowered.module).expect("core verify");
        emela_core::verify_monomorphic(&lowered.module).expect("mono verify");
        let mut lir = crate::from_core(lowered.module).expect("from_core");
        let stats = to_heap_with(&mut lir, true);
        crate::verify(&lir).expect("heap verify");
        (lir, stats)
    }

    #[test]
    fn lowered_std_int_parse_handles_bounds_overflow_and_invalid_without_option_alloc() {
        let src = r#"
fn try_parse(s: String) -> Int {
  Int.parse(s) escape {
    ParseError(_) -> -999
  }
}

fn main() {
  inputs = [
    "-2147483648",
    "2147483647",
    "2147483648",
    "-2147483649",
    "abc",
    "",
  ]
  dbg(List.map(inputs, |s| try_parse(s)))
}
"#;
        let (lir, stats) = lower_emela_to_heap(src);
        assert!(stats.enum_sra >= 1, "expected Int.parse fusion: {stats:?}");
        let int_parse = lir
            .functions
            .iter()
            .find(|(_, f)| f.name == "Int.parse")
            .map(|(_, f)| crate::dump_function(&lir, f))
            .expect("Int.parse in LIR");
        assert!(int_parse.contains("$Int.parse_i64"), "{int_parse}");
        assert!(int_parse.contains("-9223372036854775808i64"), "{int_parse}");
        assert!(int_parse.contains("Int64.to_int"), "{int_parse}");
        assert!(!int_parse.contains("Int.parse_or_none"), "{int_parse}");
        assert!(!int_parse.contains("switch tag"), "{int_parse}");
    }

    #[test]
    fn log_analytics_parse_line_eliminates_option_and_tuple_allocations() {
        let src = r#"
fn parse_line(line: String) -> Option[(String, Int, Bool)] {
  String.split(String.trim(line), " ") match {
    [_, _, path, status_s, lat_s] -> {
      status = Int.parse(status_s) escape { _ -> 0 }
      lat = Int.parse(lat_s) escape { _ -> 0 }
      Some((path, lat, status >= 500))
    }
    _ -> None
  }
}

fn summarize(lines: List[String], total_lat: Int, errs: Int, last: String) -> (Int, Int, String) {
  lines match {
    [] -> (total_lat, errs, last)
    [line, ..rest] -> {
      parse_line(line) match {
        Some((path, lat, is_err)) -> {
          next_errs = if is_err { errs + 1 } else { errs }
          summarize(rest, total_lat + lat, next_errs, path)
        }
        None -> summarize(rest, total_lat, errs, last)
      }
    }
  }
}

fn main() {
  lines = [
    "2026-01-01 GET /home 200 15",
    "2026-01-01 GET /fail 503 42",
    "malformed",
  ]
  dbg(summarize(lines, 0, 0, ""))
}
"#;
        let (lir, stats) = lower_emela_to_heap(src);
        assert!(
            stats.enum_sra >= 2,
            "expected Int.parse + Option deforestation: {stats:?}"
        );
        let summarize = lir
            .functions
            .iter()
            .find(|(_, f)| f.name == "summarize")
            .map(|(_, f)| crate::dump_function(&lir, f))
            .expect("summarize in LIR");
        assert!(
            !summarize.contains("call parse_line"),
            "parse_line should be inlined into summarize:\n{summarize}"
        );
        assert!(
            !summarize.contains("Option.Some"),
            "Some wrapper must be deforested in summarize:\n{summarize}"
        );
        assert!(
            !summarize.contains("make Option"),
            "Option allocation must vanish in summarize:\n{summarize}"
        );
        // The only tuple remaining in summarize should be its return tuple `(total_lat, errs, last)`
        // (1 tuple in the `[]` base case), NOT the per-line `(path, lat, is_err)` tuple.
        assert_eq!(
            summarize.matches("tuple(").count(),
            1,
            "per-line (String, Int, Bool) tuple must be SRA-eliminated:\n{summarize}"
        );
    }

    /// CodeRabbit #10: when an inner producer loop inside `Block(dst=r)` exits via
    /// `Break(label, enum_val)` from inside a nested `If(dst=None)`, loop-tail merge must rewrite
    /// a consumer `Yield(7)` (or wrapped `Block` break) to `Break(label, 7)` instead of emitting
    /// `Yield(Some(7))` inside the `dst=None` `If` branch.
    #[test]
    fn merges_loop_with_block_break_from_void_if() {
        for wrapped_consumer in [false, true] {
            let (core, step_ty, next, done) = core_with_step_enum();
            let mut b = FnBuilder::new(&core, "block_break_merge");
            let init_n = b.param("init_n", TypeId::INT);
            let res = b.var("res", TypeId::INT);
            let v_n = b.var("n", TypeId::INT);
            b.loop_(Some(res), vec![(v_n, init_n.into())], |b| {
                let step = b.var("step", step_ty);
                let iv = b.var("k", TypeId::INT);
                b.loop_(Some(step), vec![(iv, v_n.into())], |b| {
                    let blk_r = b.var("blk_r", step_ty);
                    b.block(Some(blk_r), "prod", |b, prod_lbl| {
                        let is_done = b.assign(
                            "is_done",
                            TypeId::BOOL,
                            Value::Prim {
                                op: PrimOp::Le,
                                ty: PrimTy::I32,
                                args: vec![iv.into(), Const::Int(0).into()],
                            },
                        );
                        // `dst: None` branch inside `Block(dst=Some(blk_r))` breaking with `Make`!
                        b.if_(
                            None,
                            is_done,
                            |b| {
                                let mk = b.assign(
                                    "mk_done",
                                    step_ty,
                                    Value::Make {
                                        ctor: done,
                                        args: vec![],
                                    },
                                );
                                b.term(Term::Break {
                                    label: prod_lbl,
                                    value: Some(mk.into()),
                                });
                            },
                            |b| {
                                let dec = b.assign(
                                    "dec",
                                    TypeId::INT,
                                    Value::Prim {
                                        op: PrimOp::Sub,
                                        ty: PrimTy::I32,
                                        args: vec![iv.into(), Const::Int(1).into()],
                                    },
                                );
                                let mk = b.assign(
                                    "mk_next",
                                    step_ty,
                                    Value::Make {
                                        ctor: next,
                                        args: vec![dec.into(), Const::Int(1).into()],
                                    },
                                );
                                b.term(Term::Break {
                                    label: prod_lbl,
                                    value: Some(mk.into()),
                                });
                            },
                        );
                        b.term(Term::Unreachable);
                    });
                    b.term(Term::Yield(Some(blk_r.into())));
                });
                let sw_out = b.var("sw_out", TypeId::INT);
                if wrapped_consumer {
                    b.block(Some(sw_out), "match", |b, match_lbl| {
                        let arm0 = b.seq(|b| {
                            let next_n = b.assign(
                                "next_n",
                                TypeId::INT,
                                Value::Field {
                                    base: step,
                                    ctor: next,
                                    index: 0,
                                },
                            );
                            b.term(Term::Recur(vec![next_n.into()]));
                        });
                        let arm1 = b.seq(|b| {
                            b.term(Term::Break {
                                label: match_lbl,
                                value: Some(Const::Int(7).into()),
                            });
                        });
                        b.switch(
                            None,
                            SwitchOn::Tag(step),
                            vec![(CaseKey::Variant(0), arm0), (CaseKey::Variant(1), arm1)],
                            None,
                        );
                        b.term(Term::Unreachable);
                    });
                } else {
                    let arm0 = b.seq(|b| {
                        let next_n = b.assign(
                            "next_n",
                            TypeId::INT,
                            Value::Field {
                                base: step,
                                ctor: next,
                                index: 0,
                            },
                        );
                        b.term(Term::Recur(vec![next_n.into()]));
                    });
                    let arm1 = b.seq(|b| {
                        b.term(Term::Yield(Some(Const::Int(7).into())));
                    });
                    b.switch(
                        Some(sw_out),
                        SwitchOn::Tag(step),
                        vec![(CaseKey::Variant(0), arm0), (CaseKey::Variant(1), arm1)],
                        None,
                    );
                }
                b.term(Term::Yield(Some(sw_out.into())));
            });
            b.term(Term::Return(Some(res.into())));

            let mut func = b.finish();
            func.ret = TypeId::INT;
            let mut m = Module::new(core);
            m.add(func);
            let stats = to_heap_with(&mut m, true);
            assert!(
                stats.enum_sra >= 1,
                "expected loop merge (wrapped={wrapped_consumer}): {stats:?}"
            );
            crate::verify(&m).expect("Heap IR after loop merge must verify");
            let dumped = crate::dump(&m);
            assert!(!dumped.contains("make "), "Make must vanish:\n{dumped}");
            assert!(
                !dumped.contains("switch tag"),
                "Switch must vanish:\n{dumped}"
            );
            assert!(
                dumped.contains("break 'prod%0(7)"),
                "consumer yield(7) must become break 'prod%0(7):\n{dumped}"
            );
        }
    }

    #[allow(dead_code)]
    fn _keep_case_import(_: Case) {}
}
