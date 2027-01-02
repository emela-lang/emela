//! The IR lowered to instructions: sequences, terminators, statements and switches, the fields,
//! constructors and reuse of a `let`'s value, primitive operations, calls and the fiber
//! operations. They call each other as the IR nests, so they are one module; `Builder::value`,
//! which the state machines of `suspend` lower values with too, stays in the parent.

use emela_lir::{DropKind, Unpack};

use super::*;

/// Below this many cases, the chain of comparing `if`s is shorter than the nested blocks and the
/// dispatch of a table.
pub(super) const SWITCH_TABLE_MIN_CASES: usize = 3;

/// How many table entries (bytes) a case of the chain may be worth. A chain case is a comparison
/// and its `if`, which is more than one byte, so the table may be this much wider than the switch
/// has cases.
pub(super) const SWITCH_TABLE_WIDTH_SCALE: usize = 8;

/// The number of references to release from which on the runtime takes a value apart.
const UNPACK_CALL: usize = 3;

/// Whether a `drop` that takes its value apart is a call of the runtime's `unpack`: it moves one slot
/// out, no constructor gets the cell, and there are [`UNPACK_CALL`] references to release. It is
/// written out otherwise, so that the common cells (a list cell, `Some`) cost no call.
pub(super) fn unpacked_by_call(unpack: &Unpack) -> bool {
    unpack.moved.len() == 1 && unpack.cell.is_none() && unpack.rest.len() >= UNPACK_CALL
}

/// A switch's scrutinee.
#[derive(Clone, Copy)]
pub(super) enum Scrutinee {
    /// An enum value with a heap representation: the tag is read with the `tag` runtime function.
    Tag(VarId),
    /// An enum value whose representation is its variant number.
    Variant(VarId),
    /// An enum value held by value in locals: its one constructor is 0.
    TagZero,
    /// A literal `i32` or `i64` value.
    Lit(VarId),
}

impl Builder<'_> {
    pub(super) fn seq(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        id: SeqId,
        yield_dst: Option<VarId>,
    ) {
        let mark = cx.static_trail.len();
        let stmts = cx.f.seqs[id].stmts.clone();
        let mut done = None;
        for (i, &s) in stmts.iter().enumerate() {
            if done == Some(s) {
                continue;
            }
            if let Some(drop) = self.owned_append(cx, ins, &stmts[i..]) {
                done = Some(drop);
                continue;
            }
            self.stmt(cx, ins, s);
        }
        let term = cx.f.seqs[id].term.clone();
        self.term(cx, ins, &term, yield_dst);
        cx.pop_statics(mark);
    }

    /// Emits the append that [`owned_append`] finds at the start of `stmts`, and returns the drop it
    /// did. The length of the first part changes last, because a later part can be the same String.
    pub(super) fn owned_append(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        stmts: &[StmtId],
    ) -> Option<StmtId> {
        let f = cx.f;
        let append = owned_append(f, stmts)?;
        let (first, rest) = append.parts.split_first()?;
        let dst = cx.local(append.dst);
        self.operand(cx, ins, first);
        self.total_length(cx, ins, append.parts);
        let reserve = self.rt("str_reserve_owned");
        ins.call(reserve);
        ins.local_set(dst);
        // The number of bytes written so far stays on the stack.
        self.operand(cx, ins, first);
        ins.i32_load(mem(HDR, 4));
        let put = self.rt("str_put");
        for part in rest {
            ins.local_get(dst);
            self.operand(cx, ins, part);
            ins.call(put);
        }
        ins.local_get(dst);
        self.operand(cx, ins, first);
        let finish = self.rt("str_finish_owned");
        ins.call(finish);
        Some(append.drop)
    }

    pub(super) fn term(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        term: &Term,
        yield_dst: Option<VarId>,
    ) {
        match term {
            Term::Yield(v) => {
                if let (Some(d), Some(v)) = (yield_dst, v) {
                    self.operand(cx, ins, v);
                    let repr = Self::operand_repr(cx.f, v);
                    self.assign(cx, ins, Some(d), repr);
                } else if let (None, Some(_)) = (yield_dst, v) {
                    self.internal(format!("yield without a target in {}", cx.f.name));
                }
            }
            Term::Return(vs) => {
                // A flattened function's result is one wasm result per leaf, so the operand must
                // push exactly as many values as the signature declares.
                let width: usize = vs.iter().map(|o| Self::operand_width(cx, o)).sum();
                if width != cx.ret_leaves.len() {
                    self.internal(format!(
                        "return of {width} values from {} with {} results",
                        cx.f.name,
                        cx.ret_leaves.len()
                    ));
                    return;
                }
                for v in vs {
                    self.operand(cx, ins, v);
                }
                ins.return_();
            }
            Term::Fail(v) => {
                self.operand(cx, ins, v);
                ins.global_set(G_FAILURE);
                dummy_return_values(ins, &cx.ret_leaves);
            }
            Term::Break { label, value } => {
                let Some((depth, dst)) = cx.find_block(*label) else {
                    self.internal(format!("break to an unknown label in {}", cx.f.name));
                    return;
                };
                if let (Some(d), Some(v)) = (dst, value) {
                    self.operand(cx, ins, v);
                    let repr = Self::operand_repr(cx.f, v);
                    self.assign(cx, ins, Some(d), repr);
                }
                ins.br(depth);
            }
            Term::Recur(args) => {
                let Some((depth, vars)) = cx.find_loop() else {
                    self.internal(format!("recur outside a loop in {}", cx.f.name));
                    return;
                };
                // Parallel assignment through scratch locals. A value held by value contributes
                // one scratch slot per leaf, in field order; `recur_slots` made room for the
                // widest `recur`.
                let mut slot = 0u32;
                for (o, &v) in args.iter().zip(&vars) {
                    if matches!(o, Operand::Var(src) if *src == v) {
                        continue;
                    }
                    self.operand(cx, ins, o);
                    if let Some(n) = cx.aggregate(v) {
                        for i in (0..n).rev() {
                            let r = cx.leaf_repr(v, i);
                            ins.local_set(cx.scratch(r, (slot + i) as usize));
                        }
                        slot += n;
                    } else {
                        let r = cx.f.vars[v].repr;
                        ins.local_set(cx.scratch(r, slot as usize));
                        slot += 1;
                    }
                }
                let mut slot = 0u32;
                for (o, &v) in args.iter().zip(&vars) {
                    if matches!(o, Operand::Var(src) if *src == v) {
                        continue;
                    }
                    if let Some(n) = cx.aggregate(v) {
                        for i in 0..n {
                            let r = cx.leaf_repr(v, i);
                            ins.local_get(cx.scratch(r, (slot + i) as usize));
                            ins.local_set(cx.leaf(v, i));
                        }
                        slot += n;
                    } else {
                        let r = cx.f.vars[v].repr;
                        ins.local_get(cx.scratch(r, slot as usize));
                        ins.local_set(cx.local(v));
                        slot += 1;
                    }
                }
                ins.br(depth);
            }
            Term::Unwind => dummy_return_values(ins, &cx.ret_leaves),
            Term::Unreachable => {
                ins.unreachable();
            }
            Term::Defect(..) => self.internal(format!("defect left in {}", cx.f.name)),
        }
    }

    pub(super) fn stmt(&mut self, cx: &mut FnCtx, ins: &mut InstructionSink, id: StmtId) {
        let stmt = cx.f.stmts[id].clone();
        match stmt {
            Stmt::Let {
                dst,
                dsts,
                value,
                on_defect,
                on_suspend,
            } => {
                if on_suspend.is_some() {
                    // State machines have their own emitter (see `suspend`).
                    self.internal(format!("suspension edge left in {}", cx.f.name));
                }
                // Lowering gave the calls that may wait inside code that does not suspend to the
                // scheduler (`in_place`, `[dyn.suspend]`).
                debug_assert!(
                    cx.f.suspends || !emela_lir::may_suspend(&value),
                    "{} calls code that may suspend",
                    cx.f.name
                );
                cx.cell = cx.f.reuse.get(&id).copied();
                self.let_value(cx, ins, dst, &dsts, &value);
                if cx.cell.take().is_some() {
                    self.internal(format!("a value that takes no cell in {}", cx.f.name));
                }
                if let Some(landing) = on_defect {
                    ins.global_get(G_DEFECT);
                    ins.if_(BlockType::Empty);
                    cx.push(Lbl::Other);
                    self.seq(cx, ins, landing, None);
                    cx.pop();
                    ins.end();
                }
                if let Some(on_fail) = value_on_fail(&value) {
                    match on_fail {
                        OnFail::Handle { error, body } => {
                            ins.global_get(G_FAILURE);
                            ins.if_(BlockType::Empty);
                            cx.push(Lbl::Other);
                            ins.global_get(G_FAILURE);
                            ins.local_set(cx.local(*error));
                            ins.i32_const(0);
                            ins.global_set(G_FAILURE);
                            self.seq(cx, ins, *body, None);
                            cx.pop();
                            ins.end();
                        }
                        _ => self.internal(format!("Flow IR failure edge in {}", cx.f.name)),
                    }
                }
            }
            Stmt::If {
                dst,
                cond,
                then,
                else_,
            } => {
                self.operand(cx, ins, &cond);
                ins.if_(BlockType::Empty);
                cx.push(Lbl::Other);
                self.seq(cx, ins, then, dst);
                ins.else_();
                self.seq(cx, ins, else_, dst);
                cx.pop();
                ins.end();
            }
            Stmt::Switch {
                dst,
                on,
                cases,
                default,
            } => {
                let scrutinee = match on {
                    SwitchOn::Tag(v) => {
                        if cx.aggregate(v).is_some() {
                            // A value held by value has exactly one constructor, so its tag is 0
                            // (as the C backend does).
                            Scrutinee::TagZero
                        } else if cx.f.vars[v].repr == Repr::Ref {
                            Scrutinee::Tag(v)
                        } else {
                            Scrutinee::Variant(v)
                        }
                    }
                    SwitchOn::Lit(v) => Scrutinee::Lit(v),
                };
                self.switch(cx, ins, &cases, &default, dst, scrutinee);
            }
            Stmt::Loop {
                dst,
                vars,
                inits,
                body,
            } => {
                for (&v, init) in vars.iter().zip(&inits) {
                    self.operand(cx, ins, init);
                    let repr = Self::operand_repr(cx.f, init);
                    self.assign(cx, ins, Some(v), repr);
                }
                ins.loop_(BlockType::Empty);
                cx.push(Lbl::Loop(vars.clone()));
                self.seq(cx, ins, body, dst);
                cx.pop();
                ins.end();
            }
            Stmt::Block { dst, label, body } => {
                ins.block(BlockType::Empty);
                cx.push(Lbl::Block(label, dst));
                self.seq(cx, ins, body, dst);
                cx.pop();
                ins.end();
            }
            Stmt::Protect { .. } => self.internal(format!("protect left in {}", cx.f.name)),
            Stmt::Dup(v) => self.dup(cx, ins, v),
            Stmt::Drop(v) => {
                if let Some(n) = cx.aggregate(v) {
                    if let Some(unpack) = cx.f.unpacks.get(&id) {
                        self.unpack_aggregate(cx, ins, v, unpack);
                        return;
                    }
                    // All-scalar values have no `Ref` leaves; mixed-ref tuples drop each `Ref`
                    // leaf directly.
                    let mut drop_fn = None;
                    for i in 0..n {
                        if cx.leaf_repr(v, i) == Repr::Ref {
                            let f = *drop_fn.get_or_insert_with(|| self.rt("drop"));
                            ins.local_get(cx.leaf(v, i));
                            ins.call(f);
                        }
                    }
                    return;
                }
                if let Some(unpack) = cx.f.unpacks.get(&id) {
                    self.unpack(cx, ins, v, unpack);
                    return;
                }
                if cx.f.drop_kinds.get(&id) == Some(&DropKind::Static)
                    || cx.static_vars.contains_key(&v)
                {
                    return;
                }
                ins.local_get(cx.local(v));
                // Drop specialisation (C3/PR-027): a value whose payload holds no reference and
                // whose type has no finalizer gives its block back without walking it.
                let name = match cx.f.drop_kinds.get(&id) {
                    // A cell is null or held once, so its drop is that of a block.
                    Some(DropKind::Block | DropKind::Cell(_)) => "drop_block",
                    _ => "drop",
                };
                let drop = self.rt(name);
                ins.call(drop);
            }
        }
    }

    /// A switch on an enum tag whose variant keys are dense enough is dispatched with `br_table`;
    /// everything else (a sparse table, a switch on a literal, too few cases) stays the chain of
    /// comparing `if`s. A literal switch cannot use a table: its keys are arbitrary `i32`s, and
    /// an `i64` one is not the `i32` a `br_table` indexes with.
    ///
    /// The keys and their span come from the LIR ([`emela_lir::opt::switch::variant_keys`],
    /// [`emela_lir::opt::switch::variant_span`]); when the normalisation pass ran they are already
    /// sorted, the keys of a shared body are joined and duplicates are gone, and the emitter only
    /// decides whether a table is worth its bytes. The helpers also accept the un-normalised form
    /// of a `--no-opt` build.
    pub(super) fn switch(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        cases: &[emela_lir::Case],
        default: &Option<SeqId>,
        dst: Option<VarId>,
        scrutinee: Scrutinee,
    ) {
        if let Scrutinee::Lit(v) = scrutinee {
            if cx.f.vars[v].repr == Repr::I32
                && let Some((min, width)) = lit_i32_table_span(cases)
            {
                return self.switch_lit_table(cx, ins, cases, default, dst, v, min, width);
            }
            return self.switch_chain(cx, ins, cases, 0, default, dst, scrutinee);
        }
        // The verifier gives a tag switch only variant keys, in range of the enum, each once.
        let Some(keys) = emela_lir::opt::switch::variant_keys(cases) else {
            self.internal(format!("a literal case in a tag switch in {}", cx.f.name));
            return;
        };
        let Some(width) = emela_lir::opt::switch::variant_span(cases) else {
            return self.switch_chain(cx, ins, cases, 0, default, dst, scrutinee);
        };
        // A table entry costs a byte; a case of the chain costs a comparison and its `if`, which
        // is more. A table wider than that is not worth it, nor is one for a couple of cases,
        // where the dispatch is one more label than the comparison it replaces. The count is of
        // keys, not of bodies: a chain compares every key, a table has one block per body.
        if keys.len() < SWITCH_TABLE_MIN_CASES || width > SWITCH_TABLE_WIDTH_SCALE * keys.len() {
            return self.switch_chain(cx, ins, cases, 0, default, dst, scrutinee);
        }
        self.switch_table(cx, ins, cases, default, dst, scrutinee, width);
    }

    /// A dense `i32` literal switch dispatched with `br_table` on `scrutinee.wrapping_sub(min)`.
    /// Values outside `[min, min + width - 1]` wrap to `>= width` unsigned and take the default.
    #[allow(clippy::too_many_arguments)]
    fn switch_lit_table(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        cases: &[emela_lir::Case],
        default: &Option<SeqId>,
        dst: Option<VarId>,
        v: VarId,
        min: i32,
        width: usize,
    ) {
        let n = cases.len();
        ins.block(BlockType::Empty);
        cx.push(Lbl::Other);
        ins.block(BlockType::Empty);
        cx.push(Lbl::Other);
        for _ in 0..n {
            ins.block(BlockType::Empty);
            cx.push(Lbl::Other);
        }
        ins.local_get(cx.local(v));
        if min != 0 {
            ins.i32_const(min);
            ins.i32_sub();
        }
        let mut targets = vec![n as u32; width];
        for (i, case) in cases.iter().enumerate() {
            for key in &case.keys {
                if let CaseKey::Lit(Const::Int(k)) = key {
                    let off = (*k as i64 - min as i64) as usize;
                    // First matching case wins if a duplicate key ever survived `--no-opt`.
                    if targets[off] == n as u32 {
                        targets[off] = i as u32;
                    }
                }
            }
        }
        ins.br_table(targets, n as u32);
        for (i, case) in cases.iter().enumerate() {
            cx.pop();
            ins.end();
            let body = case.body;
            self.seq(cx, ins, body, dst);
            ins.br((n - i) as u32);
        }
        cx.pop();
        ins.end();
        match default {
            Some(d) => self.seq(cx, ins, *d, dst),
            None => {
                ins.unreachable();
            }
        }
        cx.pop();
        ins.end();
    }

    /// A switch as one nested block per case, dispatched by `br_table`, with a block around them
    /// for the end of the switch and a block inside it for the default.
    ///
    /// The blocks are pushed in case order, so the innermost (last pushed) block belongs to the
    /// first case: a `br_table` depth of `i` leaves the blocks of the cases before `i` and lands
    /// after the `end` of case `i`'s block, which is where case `i`'s body starts. A gap between
    /// variant numbers lands on the default block. A case body that falls through (`yield`) leaves
    /// the switch at the outer block, past the default, so no case can run the default's code.
    /// Every one of those blocks is on `cx.labels`, so the depth of a break or a recur out of a
    /// case body counts them exactly as any other `if` or `block` would be counted.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn switch_table(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        cases: &[emela_lir::Case],
        default: &Option<SeqId>,
        dst: Option<VarId>,
        scrutinee: Scrutinee,
        width: usize,
    ) {
        let n = cases.len();
        // The outer block is the switch's end; the next one is where a gap lands to run the
        // default.
        ins.block(BlockType::Empty);
        cx.push(Lbl::Other);
        ins.block(BlockType::Empty);
        cx.push(Lbl::Other);
        for _ in 0..n {
            ins.block(BlockType::Empty);
            cx.push(Lbl::Other);
        }
        self.push_scrutinee(cx, ins, scrutinee);
        // From the innermost case block, the `n` case blocks are at depths `0..n`, the default
        // block at `n` and the switch's end at `n + 1`.
        let mut targets = vec![n as u32; width];
        for (i, case) in cases.iter().enumerate() {
            for key in &case.keys {
                match key {
                    CaseKey::Variant(k) => targets[*k] = i as u32,
                    CaseKey::Lit(_) => {
                        self.internal(format!("a literal case in a tag switch in {}", cx.f.name));
                        return;
                    }
                }
            }
        }
        ins.br_table(targets, n as u32);
        for (i, case) in cases.iter().enumerate() {
            cx.pop();
            ins.end();
            let body = case.body;
            self.seq(cx, ins, body, dst);
            // The case may fall through (`yield`). The switch's end is `n - i` labels out: the
            // `n - 1 - i` case blocks left and the default block are above it.
            ins.br((n - i) as u32);
        }
        cx.pop();
        ins.end();
        match default {
            Some(d) => self.seq(cx, ins, *d, dst),
            // Exhaustive without a default, as the verifier requires: the entry is not taken.
            None => {
                ins.unreachable();
            }
        }
        cx.pop();
        ins.end();
    }

    /// A switch as a chain of comparing `if` / `else`, nested once per case.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn switch_chain(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        cases: &[emela_lir::Case],
        i: usize,
        default: &Option<SeqId>,
        dst: Option<VarId>,
        scrutinee: Scrutinee,
    ) {
        if i >= cases.len() {
            match default {
                Some(d) => {
                    self.seq(cx, ins, *d, dst);
                }
                None => {
                    ins.unreachable();
                }
            }
            return;
        }
        let case = &cases[i];
        self.push_case_match(cx, ins, case, scrutinee);
        ins.if_(BlockType::Empty);
        cx.push(Lbl::Other);
        let body = case.body;
        self.seq(cx, ins, body, dst);
        ins.else_();
        self.switch_chain(cx, ins, cases, i + 1, default, dst, scrutinee);
        cx.pop();
        ins.end();
    }

    /// Pushes whether the scrutinee matches one of the case's keys: the comparison of each key,
    /// combined with `i32_or`. A case has one key unless the LIR pass joined cases whose bodies
    /// are the same sequence.
    pub(super) fn push_case_match(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        case: &emela_lir::Case,
        scrutinee: Scrutinee,
    ) {
        let literal = matches!(scrutinee, Scrutinee::Lit(_));
        for (i, key) in case.keys.iter().enumerate() {
            self.push_scrutinee(cx, ins, scrutinee);
            match key {
                CaseKey::Variant(k) => {
                    ins.i32_const(*k as i32);
                }
                CaseKey::Lit(c) => {
                    self.const_val(ins, c);
                }
            }
            if literal {
                match scrutinee {
                    Scrutinee::Lit(v) if cx.f.vars[v].repr == Repr::I64 => ins.i64_eq(),
                    _ => ins.i32_eq(),
                };
            } else {
                ins.i32_eq();
            }
            if i > 0 {
                ins.i32_or();
            }
        }
        if case.keys.is_empty() {
            ins.i32_const(0);
        }
    }

    pub(super) fn push_scrutinee(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        s: Scrutinee,
    ) {
        match s {
            Scrutinee::Tag(v) => self.tag_value(cx, ins, v),
            Scrutinee::Variant(v) | Scrutinee::Lit(v) => {
                ins.local_get(cx.local(v));
            }
            Scrutinee::TagZero => {
                ins.i32_const(0);
            }
        }
    }

    /// The variant number of a heap enum value: the tag of its descriptor. The runtime's `tag` is
    /// these three instructions, so the emitter writes them where it reads a tag.
    pub(super) fn tag_value(&mut self, cx: &FnCtx, ins: &mut InstructionSink, v: VarId) {
        ins.local_get(cx.local(v));
        ins.i32_load(mem(8, 4));
        ins.i32_load(mem(DESC_TAG, 4));
    }

    /// Loads slot `index` of the object in local `base`, as `repr`.
    pub(super) fn load_field(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        base: VarId,
        index: usize,
        repr: Repr,
    ) {
        let off = HDR + index as u32 * 8;
        ins.local_get(cx.local(base));
        match repr {
            Repr::I32 | Repr::Ref => {
                ins.i32_load(mem(off, 4));
            }
            Repr::I64 => {
                ins.i64_load(mem(off, 8));
            }
            Repr::F64 => {
                ins.f64_load(mem(off, 8));
            }
            Repr::Void => {}
        }
    }

    pub(super) fn alloc_value(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        desc: u32,
        key: Option<&DescKey>,
        args: &[Operand],
    ) {
        let Some(d) = dst else {
            self.internal(format!("allocation without a destination in {}", cx.f.name));
            return;
        };
        if let Some(cell) = cx.cell.take() {
            let origin = cx.cell_origins.get(&cell);
            let same_desc = match (origin.and_then(|o| o.desc.as_ref()), key) {
                (Some(orig), Some(cur)) => orig == cur,
                _ => false,
            };
            let source = origin.map(|o| o.source);
            let unchanged: Vec<bool> = args
                .iter()
                .enumerate()
                .map(|(i, a)| {
                    matches!(
                        (source, a),
                        (Some(src), Operand::Var(v))
                            if cx.slot_views.get(v) == Some(&(src, i))
                    )
                })
                .collect();
            let any_unchanged = unchanged.iter().any(|&u| u);
            let alloc = self.rt("alloc");
            let cell_local = cx.local(cell);
            if any_unchanged {
                // Perceus reuse specialization (PLDI 2021 §3.3): when the recycled cell is
                // non-null, its rc is already 1, its descriptor already matches when `same_desc`,
                // and every unchanged slot already holds its value in place.
                ins.local_get(cell_local);
                ins.if_(BlockType::Empty);
                if !same_desc {
                    ins.local_get(cell_local);
                    ins.i32_const(desc as i32);
                    ins.i32_store(mem(8, 4));
                }
                for (i, a) in args.iter().enumerate() {
                    if !unchanged[i] {
                        self.store_slot(cx, ins, cell, i, a);
                    }
                }
                ins.local_get(cell_local);
                ins.local_set(cx.local(d));
                ins.else_();
                ins.i32_const(args.len() as i32);
                ins.i32_const(desc as i32);
                ins.call(alloc);
                ins.local_set(cx.local(d));
                for (i, a) in args.iter().enumerate() {
                    self.store_slot(cx, ins, d, i, a);
                }
                ins.end();
                return;
            }
            // No unchanged slots: share one slot-store loop after the branch, and skip rewriting
            // the descriptor word when it already matches.
            ins.local_get(cell_local);
            ins.if_(BlockType::Result(ValType::I32));
            if !same_desc {
                ins.local_get(cell_local);
                ins.i32_const(desc as i32);
                ins.i32_store(mem(8, 4));
            }
            ins.local_get(cell_local);
            ins.else_();
            ins.i32_const(args.len() as i32);
            ins.i32_const(desc as i32);
            ins.call(alloc);
            ins.end();
            ins.local_set(cx.local(d));
            for (i, a) in args.iter().enumerate() {
                self.store_slot(cx, ins, d, i, a);
            }
            return;
        }
        self.alloc(cx, ins, d, desc, args.len());
        for (i, a) in args.iter().enumerate() {
            self.store_slot(cx, ins, d, i, a);
        }
    }

    /// Inline `dup` on a reference already stored in local `obj`, using `rc` as scratch.
    pub(super) fn dup_local(ins: &mut InstructionSink, obj: u32, rc: u32) {
        ins.local_get(obj);
        ins.if_(BlockType::Empty);
        ins.local_get(obj);
        ins.i32_load(mem(0, 4));
        ins.local_tee(rc);
        ins.if_(BlockType::Empty);
        ins.local_get(obj);
        ins.local_get(rc);
        ins.i32_const(1);
        ins.i32_add();
        ins.i32_store(mem(0, 4));
        ins.end();
        ins.end();
    }

    /// Adds a reference to the value of `v`.
    pub(super) fn dup(&mut self, cx: &mut FnCtx, ins: &mut InstructionSink, v: VarId) {
        if let Some(n) = cx.aggregate(v) {
            // All-scalar values have no `Ref` leaves; mixed-ref tuples dup each `Ref` leaf.
            let rc = cx.scratch(Repr::I32, 0);
            for i in 0..n {
                if cx.leaf_repr(v, i) == Repr::Ref {
                    Self::dup_local(ins, cx.leaf(v, i), rc);
                }
            }
            return;
        }
        // Promoted static heap objects and string literals have `rc == 0` and need no check.
        if cx.static_vars.contains_key(&v) {
            return;
        }
        Self::dup_local(ins, cx.local(v), cx.scratch(Repr::I32, 0));
    }

    /// A `drop` that takes apart an unboxed mixed-ref tuple: every `moved` field transfers its
    /// reference to its view local with no work, every `rest` field drops its `Ref` leaves, and
    /// any reuse cell becomes null (`0`) because the tuple was never heap-allocated.
    fn unpack_aggregate(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        v: VarId,
        unpack: &Unpack,
    ) {
        let Some(layout_idx) = self.layout(cx.f.vars[v].ty) else {
            self.internal(format!(
                "unpacked aggregate without layout in {}",
                cx.f.name
            ));
            return;
        };
        let mut drop_fn = None;
        for &slot in &unpack.rest {
            let span = self.values.get(layout_idx).field(slot);
            for k in 0..span.len {
                let leaf_idx = (span.start + k) as u32;
                if cx.leaf_repr(v, leaf_idx) == Repr::Ref {
                    let f = *drop_fn.get_or_insert_with(|| self.rt("drop"));
                    ins.local_get(cx.leaf(v, leaf_idx));
                    ins.call(f);
                }
            }
        }
        if let Some(cell) = unpack.cell {
            ins.i32_const(0);
            ins.local_set(cx.local(cell));
        }
    }

    /// A `drop` that takes its value apart (`emela_lir::opt::reuse`, [`Unpack`]).
    fn unpack(&mut self, cx: &mut FnCtx, ins: &mut InstructionSink, v: VarId, unpack: &Unpack) {
        let v = cx.local(v);
        if unpacked_by_call(unpack) {
            let (slot, x) = unpack.moved[0];
            ins.local_get(v);
            if cx.aggregate(x).is_some() {
                // `x` is held by value and took nothing over: its box goes with the rest.
                ins.call(self.rt("drop"));
            } else {
                ins.i32_const(slot as i32 * 8);
                ins.call(self.rt("unpack"));
            }
            return;
        }
        ins.local_get(v);
        ins.i32_load(mem(0, 4));
        ins.i32_const(1);
        ins.i32_eq();
        ins.if_(BlockType::Empty);
        let drop = self.rt("drop");
        // A slot read into a value held by value holds a box of it, which nothing took over.
        let boxed = unpack
            .moved
            .iter()
            .filter(|&&(_, x)| cx.aggregate(x).is_some())
            .map(|&(slot, _)| slot);
        let mut rest: Vec<usize> = unpack.rest.iter().copied().chain(boxed).collect();
        rest.sort_unstable();
        for slot in rest {
            ins.local_get(v);
            ins.i32_load(mem(HDR + slot as u32 * 8, 4));
            ins.call(drop);
        }
        match unpack.cell {
            Some(cell) => {
                ins.local_get(v);
                ins.local_set(cx.local(cell));
            }
            None => {
                let free = self.rt("drop_block");
                ins.local_get(v);
                ins.call(free);
            }
        }
        ins.else_();
        for &(_, x) in &unpack.moved {
            self.dup(cx, ins, x);
        }
        // Not the last reference, so this only counts.
        ins.local_get(v);
        ins.call(drop);
        if let Some(cell) = unpack.cell {
            ins.i32_const(0);
            ins.local_set(cx.local(cell));
        }
        ins.end();
    }

    pub(super) fn prim(&mut self, ins: &mut InstructionSink, op: PrimOp, ty: PrimTy) {
        use PrimOp::*;
        match ty {
            // An unsigned value is its bits in an `i32` (`emela_lir::repr_of`): `+`, `-` and `*`
            // wrap as they do on `i32`, a UInt8 keeps its low 8 bits, and `/`, `%` and the
            // comparisons use the unsigned instructions (`[fn.operator]`). The divisor is not 0
            // (the Heap IR tests it first).
            PrimTy::U8 | PrimTy::U32 => {
                match op {
                    Add => {
                        ins.i32_add();
                    }
                    Sub => {
                        ins.i32_sub();
                    }
                    Mul => {
                        ins.i32_mul();
                    }
                    Div => {
                        ins.i32_div_u();
                    }
                    Rem => {
                        ins.i32_rem_u();
                    }
                    Neg => unreachable!("unary minus on an unsigned type is a compile error"),
                    Not => {
                        ins.i32_eqz();
                    }
                    Eq => {
                        ins.i32_eq();
                    }
                    Ne => {
                        ins.i32_ne();
                    }
                    Lt => {
                        ins.i32_lt_u();
                    }
                    Le => {
                        ins.i32_le_u();
                    }
                    Gt => {
                        ins.i32_gt_u();
                    }
                    Ge => {
                        ins.i32_ge_u();
                    }
                }
                if ty == PrimTy::U8 && matches!(op, Add | Sub | Mul) {
                    ins.i32_const(0xFF).i32_and();
                }
            }
            PrimTy::U64 => match op {
                Add => {
                    ins.i64_add();
                }
                Sub => {
                    ins.i64_sub();
                }
                Mul => {
                    ins.i64_mul();
                }
                Div => {
                    ins.i64_div_u();
                }
                Rem => {
                    ins.i64_rem_u();
                }
                Neg => unreachable!("unary minus on an unsigned type is a compile error"),
                Not => {
                    ins.i64_eqz();
                }
                Eq => {
                    ins.i64_eq();
                }
                Ne => {
                    ins.i64_ne();
                }
                Lt => {
                    ins.i64_lt_u();
                }
                Le => {
                    ins.i64_le_u();
                }
                Gt => {
                    ins.i64_gt_u();
                }
                Ge => {
                    ins.i64_ge_u();
                }
            },
            PrimTy::I32 | PrimTy::Pos => match op {
                Add => {
                    ins.i32_add();
                }
                Sub => {
                    ins.i32_sub();
                }
                Mul => {
                    ins.i32_mul();
                }
                Div => {
                    let f = self.rt("idiv");
                    ins.call(f);
                }
                Rem => {
                    let f = self.rt("irem");
                    ins.call(f);
                }
                Neg => {
                    let f = self.rt("ineg");
                    ins.call(f);
                }
                Not => {
                    ins.i32_eqz();
                }
                Eq => {
                    ins.i32_eq();
                }
                Ne => {
                    ins.i32_ne();
                }
                Lt => {
                    ins.i32_lt_s();
                }
                Le => {
                    ins.i32_le_s();
                }
                Gt => {
                    ins.i32_gt_s();
                }
                Ge => {
                    ins.i32_ge_s();
                }
            },
            PrimTy::I64 => match op {
                Add => {
                    ins.i64_add();
                }
                Sub => {
                    ins.i64_sub();
                }
                Mul => {
                    ins.i64_mul();
                }
                Div => {
                    let f = self.rt("ldiv");
                    ins.call(f);
                }
                Rem => {
                    let f = self.rt("lrem");
                    ins.call(f);
                }
                Neg => {
                    let f = self.rt("lneg");
                    ins.call(f);
                }
                Not => {
                    ins.i64_eqz();
                }
                Eq => {
                    ins.i64_eq();
                }
                Ne => {
                    ins.i64_ne();
                }
                Lt => {
                    ins.i64_lt_s();
                }
                Le => {
                    ins.i64_le_s();
                }
                Gt => {
                    ins.i64_gt_s();
                }
                Ge => {
                    ins.i64_ge_s();
                }
            },
            PrimTy::F64 => match op {
                Add => {
                    ins.f64_add();
                }
                Sub => {
                    ins.f64_sub();
                }
                Mul => {
                    ins.f64_mul();
                }
                Div => {
                    ins.f64_div();
                }
                Rem => {
                    let f = self.rt("fmod");
                    ins.call(f);
                }
                Neg => {
                    ins.f64_neg();
                }
                Not => {
                    ins.f64_const(0.0.into());
                    ins.f64_eq();
                }
                Eq => {
                    ins.f64_eq();
                }
                Ne => {
                    ins.f64_ne();
                }
                Lt => {
                    ins.f64_lt();
                }
                Le => {
                    ins.f64_le();
                }
                Gt => {
                    ins.f64_gt();
                }
                Ge => {
                    ins.f64_ge();
                }
            },
            PrimTy::String => match op {
                Eq => {
                    let f = self.rt("str_eq");
                    ins.call(f);
                }
                Ne => {
                    let f = self.rt("str_eq");
                    ins.call(f);
                    ins.i32_eqz();
                }
                _ => {
                    // Compare by code point (utf-8 byte order is the same).
                    let f = self.rt("str_cmp");
                    ins.call(f);
                    ins.i32_const(0);
                    match op {
                        Lt => {
                            ins.i32_lt_s();
                        }
                        Le => {
                            ins.i32_le_s();
                        }
                        Gt => {
                            ins.i32_gt_s();
                        }
                        Ge => {
                            ins.i32_ge_s();
                        }
                        _ => {}
                    }
                }
            },
        }
    }

    pub(super) fn call(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        callee: &Callee,
        args: &[Operand],
    ) {
        match callee {
            Callee::Direct(g) => {
                let f = &self.m.functions[*g];
                // The result of a flattened function is one wasm result per scalar leaf.
                let ret_leaves = self.leaves(f.ret).map(|l| l.to_vec());
                let ret = self.repr(f.ret);
                if self.direct_call(cx, ins, *g, args) {
                    self.assign_result(cx, ins, dst, ret, ret_leaves);
                }
            }
            Callee::Indirect(c) => {
                let fty = match self.core().ty(cx.f.vars[*c].ty) {
                    Type::Fn(fty) => fty.clone(),
                    _ => {
                        self.internal(format!(
                            "calling a value that is not a function in {}",
                            cx.f.name
                        ));
                        return;
                    }
                };
                self.indirect(cx, ins, dst, *c, args, fty.ret);
            }
            Callee::Op {
                handler,
                effect,
                op,
            } => {
                let def = self.core().effects[*effect].ops[*op].clone();
                let ret = self.repr(def.ret);
                self.op_call(cx, ins, dst, *handler, *op, args, ret, &def);
            }
        }
    }

    /// Calls `g` and leaves its results on the stack. Returns false after an internal error.
    fn direct_call(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        g: FnId,
        args: &[Operand],
    ) -> bool {
        let m = self.m;
        let f = &m.functions[g];
        // The arguments must push exactly the parameters the signature declares: one value per
        // scalar leaf of a by-value parameter, one for any other.
        let expected: usize = f
            .params
            .iter()
            .map(|&p| self.leaves(f.vars[p].ty).map_or(1, |l| l.len()))
            .sum();
        let pushed: usize = args.iter().map(|a| Self::operand_width(cx, a)).sum();
        if pushed != expected {
            let (callee, caller) = (f.name.clone(), cx.f.name.clone());
            self.internal(format!(
                "{callee} takes {expected} wasm arguments in {caller} but the call pushes {pushed}"
            ));
            return false;
        }
        for a in args {
            self.operand(cx, ins, a);
        }
        let index = self.fn_index(g);
        ins.call(index);
        true
    }

    /// The value of a `let` into its destination, or its destinations
    /// ([`Function::results`](emela_lir::Function::results)).
    pub(super) fn let_value(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        dsts: &[VarId],
        value: &Value,
    ) {
        match value {
            Value::Call {
                callee: Callee::Direct(g),
                args,
                ..
            } if !dsts.is_empty() => {
                if self.direct_call(cx, ins, *g, args) {
                    // The last result is on top of the stack.
                    for &d in dsts.iter().rev() {
                        let repr = cx.f.vars[d].repr;
                        self.assign(cx, ins, Some(d), repr);
                    }
                }
            }
            _ => self.value(cx, ins, dst, value),
        }
    }

    /// A `call_indirect` of a closure. The closure record is one reference parameter (the
    /// environment); each other parameter and the result follow the layouts of the function type,
    /// so an indirect call has the same signature as the function it enters.
    pub(super) fn indirect(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        closure: VarId,
        args: &[Operand],
        ret_ty: TypeId,
    ) {
        let mut params = vec![val(Repr::Ref)];
        params.extend(self.operand_val_types(cx, args));
        let (results, ret_leaves) = self.result_val_types(ret_ty);
        let ty = self.ty(params, results);
        ins.local_get(cx.local(closure));
        for a in args {
            self.operand(cx, ins, a);
        }
        ins.local_get(cx.local(closure));
        ins.i32_load(mem(HDR, 4));
        ins.call_indirect(0, ty);
        let ret = self.repr(ret_ty);
        self.assign_result(cx, ins, dst, ret, ret_leaves);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn op_call(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        handler: VarId,
        op: usize,
        args: &[Operand],
        ret: Repr,
        def: &emela_core::OpDef,
    ) {
        // The implementation is a lifted closure of the operation's function type, called like any
        // function value, whether the operation is a suspend fn or not.
        let mut params = vec![val(Repr::Ref)];
        params.extend(self.operand_val_types(cx, args));
        let (results, ret_leaves) = self.result_val_types(def.ret);
        let ty = self.ty(params, results);
        let op_off = HDR + 8 * (op as u32 + 2);
        ins.local_get(cx.local(handler));
        ins.i32_load(mem(op_off, 4));
        for a in args {
            self.operand(cx, ins, a);
        }
        ins.local_get(cx.local(handler));
        ins.i32_load(mem(op_off, 4));
        ins.i32_load(mem(HDR, 4));
        ins.call_indirect(0, ty);
        self.assign_result(cx, ins, dst, ret, ret_leaves);
    }

    /// An operation on a cause or of `Rootstock.Kernel`, a call of the runtime (`runtime/kernel.rs`,
    /// `runtime/launch.rs`).
    pub(super) fn fiber(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        op: FiberOp,
        args: &[Operand],
    ) {
        let (name, ret) = match op {
            FiberOp::CauseKind { kind } => {
                if enum_repr(self.core(), kind) != Repr::I32 {
                    self.internal("`CauseKind` is not an enum of plain variants");
                    return;
                }
                self.operand(cx, ins, &args[0]);
                ins.i32_load(mem(AUX, 4));
                self.assign(cx, ins, dst, Repr::I32);
                return;
            }
            FiberOp::Kernel(KernelOp::Capture { .. }) => {
                self.capture(cx, ins, dst, &args[0]);
                return;
            }
            FiberOp::CauseToString => ("cause_to_string", Repr::Ref),
            FiberOp::CauseRaise { .. } => ("cause_raise", Repr::Void),
            FiberOp::Kernel(op) => match op {
                KernelOp::Code => ("kernel_code", Repr::Ref),
                KernelOp::RunCode => ("kernel_run_code", Repr::Void),
                KernelOp::Stop => ("kernel_stop", Repr::Void),
                KernelOp::Launch => ("kernel_launch", Repr::Ref),
                KernelOp::Enter => ("kernel_enter", Repr::Void),
                KernelOp::Interruption { .. } => ("kernel_interruption", Repr::Ref),
                KernelOp::IsInterruption => ("kernel_is_interruption", Repr::I32),
                KernelOp::AddNote => ("kernel_add_note", Repr::Void),
                KernelOp::Copy => ("kernel_copy", Repr::Ref),
                KernelOp::Marks => ("kernel_marks", Repr::Ref),
                KernelOp::WhenDone => ("kernel_when_done", Repr::Void),
                KernelOp::Cancel => ("kernel_cancel", Repr::Void),
                KernelOp::Later => ("kernel_later", Repr::Void),
                KernelOp::Capture { .. } => unreachable!("emitted above"),
                KernelOp::Recast { .. } => unreachable!("not in the Flow IR"),
            },
        };
        for a in args {
            self.operand(cx, ins, a);
        }
        let f = self.rt(name);
        ins.call(f);
        self.assign(cx, ins, dst, ret);
    }

    /// `Kernel.capture(f)`: calls `f`, and the runtime makes the `Exit`.
    fn capture(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        f: &Operand,
    ) {
        let ret = self.operand_fn_ret(cx, f);
        let ret = self.repr(ret);
        let success = runtime::kernel::success_desc(self, ret);
        let ty = self.call_ty(&[Repr::Ref], ret);
        ins.i32_const(success as i32);
        self.operand(cx, ins, f);
        self.operand(cx, ins, f);
        ins.i32_load(mem(HDR, 4));
        ins.call_indirect(0, ty);
        to_word(ins, ret);
        let f = self.rt("kernel_capture");
        ins.call(f);
        self.assign(cx, ins, dst, Repr::Ref);
    }

    pub(super) fn operand_fn_ret(&self, cx: &FnCtx<'_>, op: &Operand) -> TypeId {
        match op {
            Operand::Var(v) => match self.core().ty(cx.f.vars[*v].ty) {
                Type::Fn(f) => f.ret,
                _ => TypeId::UNIT,
            },
            Operand::Const(_) => TypeId::UNIT,
        }
    }
}

/// Turns the value of `repr` on the stack into the word that a slot holds.
pub(super) fn to_word(ins: &mut InstructionSink, repr: Repr) {
    match repr {
        Repr::I32 | Repr::Ref => {
            ins.i64_extend_i32_u();
        }
        Repr::I64 => {}
        Repr::F64 => {
            ins.i64_reinterpret_f64();
        }
        Repr::Void => {
            ins.i64_const(0);
        }
    }
}

/// Maximum `br_table` size for an `i32` literal switch (keeps sparse tables compact).
const LIT_SWITCH_TABLE_MAX_WIDTH: u64 = 256;

/// `(min, width)` for an `i32` literal switch when dense enough for a `br_table`.
fn lit_i32_table_span(cases: &[emela_lir::Case]) -> Option<(i32, usize)> {
    let mut count = 0usize;
    let mut min = i32::MAX;
    let mut max = i32::MIN;
    for case in cases {
        for key in &case.keys {
            let CaseKey::Lit(Const::Int(k)) = key else {
                return None;
            };
            count += 1;
            min = min.min(*k);
            max = max.max(*k);
        }
    }
    if count < SWITCH_TABLE_MIN_CASES {
        return None;
    }
    let width = (max as i64 - min as i64 + 1) as u64;
    if width > LIT_SWITCH_TABLE_MAX_WIDTH || width > (SWITCH_TABLE_WIDTH_SCALE * count) as u64 {
        return None;
    }
    Some((min, width as usize))
}

/// Origin of a Perceus reuse cell (`Unpack::cell`): the unpacked variable and, when statically
/// known from enclosing branches or field projections, the descriptor key of its heap object.
pub(super) struct CellOrigin {
    pub(super) source: VarId,
    pub(super) desc: Option<DescKey>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReuseShape {
    Ctor(emela_core::CtorRef),
    Tuple,
    Cons,
}

/// Inspects `f` before lowering to map each reuse cell variable (`unpack.cell == Some(cell)`) to
/// its unpacked source and original descriptor key, and each non-aggregate single-slot view
/// (`Field`, `TupleGet`, `ListHead`, `ListTail`) to `(source, slot_index)`.
pub(super) fn analyze_reuse(
    f: &Function,
    core: &emela_core::Module,
    is_aggregate: impl Fn(VarId) -> bool,
) -> (
    FxHashMap<VarId, CellOrigin>,
    FxHashMap<VarId, (VarId, usize)>,
) {
    if f.unpacks.is_empty() || f.reuse.is_empty() {
        return (FxHashMap::default(), FxHashMap::default());
    }
    let Some(body) = f.body else {
        return (FxHashMap::default(), FxHashMap::default());
    };
    let mut slot_views = FxHashMap::default();
    for (_, stmt) in f.stmts.iter() {
        let Stmt::Let {
            dst: Some(d),
            value,
            ..
        } = stmt
        else {
            continue;
        };
        // A view held by value in locals was unboxed and its box was released by `unpack`,
        // so a reuse site must re-box it rather than treating the slot as unchanged.
        if is_aggregate(*d) || f.vars[*d].repr == Repr::Void {
            continue;
        }
        let origin = match value {
            Value::Field { base, index, .. } | Value::TupleGet { base, index } => (*base, *index),
            Value::ListHead(base) => (*base, 0),
            Value::ListTail(base) => (*base, 1),
            _ => continue,
        };
        slot_views.insert(*d, origin);
    }
    let mut cell_origins = FxHashMap::default();
    let mut walker = ReuseOriginWalker {
        core,
        f,
        is_aggregate: &is_aggregate,
        shapes: FxHashMap::default(),
        trail: Vec::new(),
        empty_tests: FxHashMap::default(),
        cell_origins: &mut cell_origins,
    };
    walker.seq(body);
    (cell_origins, slot_views)
}

struct ReuseOriginWalker<'a, F: Fn(VarId) -> bool> {
    core: &'a emela_core::Module,
    f: &'a Function,
    is_aggregate: &'a F,
    shapes: FxHashMap<VarId, ReuseShape>,
    trail: Vec<(VarId, Option<ReuseShape>)>,
    empty_tests: FxHashMap<VarId, VarId>,
    cell_origins: &'a mut FxHashMap<VarId, CellOrigin>,
}

impl<F: Fn(VarId) -> bool> ReuseOriginWalker<'_, F> {
    fn set(&mut self, v: VarId, shape: ReuseShape) {
        if self.shapes.get(&v) != Some(&shape) {
            let before = self.shapes.insert(v, shape);
            self.trail.push((v, before));
        }
    }

    fn undo(&mut self, mark: usize) {
        for (v, before) in self.trail.drain(mark..).rev() {
            match before {
                Some(shape) => self.shapes.insert(v, shape),
                None => self.shapes.remove(&v),
            };
        }
    }

    fn seq(&mut self, id: SeqId) {
        let start = self.trail.len();
        for &stmt_id in &self.f.seqs[id].stmts {
            match &self.f.stmts[stmt_id] {
                Stmt::Let {
                    dst,
                    value,
                    on_defect,
                    ..
                } => {
                    match value {
                        Value::Field { base, ctor, .. } => {
                            self.set(*base, ReuseShape::Ctor(*ctor));
                        }
                        Value::TupleGet { base, .. } => {
                            self.set(*base, ReuseShape::Tuple);
                        }
                        Value::ListHead(v) | Value::ListTail(v) => {
                            self.set(*v, ReuseShape::Cons);
                        }
                        _ => {}
                    }
                    if let Some(d) = *dst {
                        match value {
                            Value::Make { ctor, .. } => {
                                self.set(d, ReuseShape::Ctor(*ctor));
                            }
                            Value::Tuple(_) => {
                                self.set(d, ReuseShape::Tuple);
                            }
                            Value::List { elems, .. } if !elems.is_empty() => {
                                self.set(d, ReuseShape::Cons);
                            }
                            Value::ListIsEmpty(v) => {
                                self.empty_tests.insert(d, *v);
                            }
                            _ => {}
                        }
                    }
                    if let Some(landing) = on_defect {
                        self.seq(*landing);
                    }
                    if let Some(OnFail::Handle { body, .. }) = value_on_fail(value) {
                        self.seq(*body);
                    }
                }
                Stmt::Drop(v) => {
                    if let Some(unpack) = self.f.unpacks.get(&stmt_id)
                        && let Some(cell) = unpack.cell
                        && !(self.is_aggregate)(*v)
                    {
                        let desc = self.shapes.get(v).and_then(|&shape| {
                            shape_desc_key(self.core, self.f.vars[*v].ty, shape)
                        });
                        self.cell_origins
                            .insert(cell, CellOrigin { source: *v, desc });
                    }
                }
                Stmt::If {
                    cond, then, else_, ..
                } => {
                    if let Operand::Var(c) = cond
                        && let Some(&list) = self.empty_tests.get(c)
                    {
                        self.seq(*then);
                        let mark = self.trail.len();
                        self.set(list, ReuseShape::Cons);
                        self.seq(*else_);
                        self.undo(mark);
                    } else {
                        self.seq(*then);
                        self.seq(*else_);
                    }
                }
                Stmt::Switch {
                    on, cases, default, ..
                } => {
                    let enum_scrutinee = match on {
                        SwitchOn::Tag(v) => match self.core.ty(self.f.vars[*v].ty) {
                            Type::Enum(enum_id, _) => Some((*v, *enum_id)),
                            _ => None,
                        },
                        SwitchOn::Lit(_) => None,
                    };
                    for case in cases {
                        let mark = self.trail.len();
                        if let (Some((v, enum_id)), &[CaseKey::Variant(variant)]) =
                            (enum_scrutinee, case.keys.as_slice())
                        {
                            self.set(
                                v,
                                ReuseShape::Ctor(emela_core::CtorRef { enum_id, variant }),
                            );
                        }
                        self.seq(case.body);
                        self.undo(mark);
                    }
                    if let Some(d) = default {
                        self.seq(*d);
                    }
                }
                Stmt::Loop { body, .. } | Stmt::Block { body, .. } => {
                    self.seq(*body);
                }
                Stmt::Dup(_) | Stmt::Protect { .. } => {}
            }
        }
        self.undo(start);
    }
}

fn shape_desc_key(core: &emela_core::Module, ty: TypeId, shape: ReuseShape) -> Option<DescKey> {
    match (core.ty(ty), shape) {
        (Type::List(elem), ReuseShape::Cons) => {
            Some(Builder::list_desc_key(repr_of(core, *elem) == Repr::Ref))
        }
        (Type::Tuple(fields), ReuseShape::Tuple) => Some(DescKey {
            kind: 0,
            tag: 0,
            enum_id: -1,
            name: "tuple".to_owned(),
            show: None,
            refs: fields
                .iter()
                .map(|&t| repr_of(core, t) == Repr::Ref)
                .collect(),
            stride: 0,
        }),
        (Type::Enum(id, args), ReuseShape::Ctor(ctor)) if *id == ctor.enum_id => {
            let def = &core.enums[*id];
            if def.error || def.external || enum_repr(core, *id) != Repr::Ref {
                return None;
            }
            let variant = def.variants.get(ctor.variant)?;
            let refs = variant
                .tys
                .iter()
                .map(|&t| emela_lir::repr_of_subst(core, t, args) == Repr::Ref)
                .collect();
            Some(DescKey {
                kind: 0,
                tag: ctor.variant as u32,
                enum_id: -1,
                name: variant.name.clone(),
                show: None,
                refs,
                stride: 0,
            })
        }
        _ => None,
    }
}
