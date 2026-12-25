//! The kernel (`Std.Kernel`, experiment `docs/runtime-in-emela.md`).
//!
//! Code that can stop is the frames of its continuation, as for a fiber, without a scheduler: the
//! scheduler is written in Emela and calls `k_resume`. Two things differ from a fiber:
//!
//! - The implementation of a `suspend fn` operation is part of the code of its caller. When it
//!   suspends, `perform_end` pushes a frame, and the call goes on when the implementation has
//!   ended (`k_perform_resume`).
//! - A wait for the host is a sleeper (`sleep`). `k_host_wait` marks it, and the idle loop hands it
//!   to `k_host_done`, which calls the function given to `k_host_wait`.
//!
//! The module and its branches in the rest of the runtime are only part of a program that uses
//! `Std.Kernel`, so the bytes of the other programs do not change.

use super::*;

pub(in crate::emit::runtime) const FUNCS: &[Sig] = &[
    ("k_create", &[ValType::I32], &[ValType::I32]),
    ("k_resume", &[ValType::I32, ValType::I32], &[ValType::I32]),
    ("k_held", &[ValType::I32], &[ValType::I32]),
    ("k_stop", &[], &[]),
    ("k_host_wait", &[ValType::I32, ValType::I32], &[]),
    ("k_host_cancel", &[ValType::I32], &[]),
    ("k_host_done", &[ValType::I32], &[]),
    ("k_perform_resume", &[ValType::I32], &[]),
    ("k_pump", &[], &[]),
];

pub(in crate::emit::runtime) fn used(b: &Builder<'_>) -> bool {
    b.uses_kernel()
}

pub(in crate::emit::runtime) fn locals(name: &str) -> Vec<(u32, ValType)> {
    match name {
        "k_create" | "k_perform_resume" => i32s(1),
        "k_resume" => vec![(9, ValType::I32), (1, ValType::I64)],
        "k_host_cancel" => i32s(1),
        "k_host_done" => i32s(2),
        _ => Vec::new(),
    }
}

/// The cells and descriptors. All 0 in a program without `Std.Kernel`.
#[derive(Default)]
pub(crate) struct Plan {
    used: bool,
    /// raw: the code that runs, or 0.
    cur: u32,
    /// How many pieces of code wait for the host.
    waits: u32,
    desc: u32,
    frame_desc: u32,
    perform_table: u32,
    msg_wait: u32,
}

// ---- the code record ----

const K_FUNC: u32 = HDR; // Ref: the function, until it starts
const K_CHAIN: u32 = HDR + 8; // Ref: the frames while it is stopped
const K_HOST: u32 = HDR + 16; // Ref: the wait for the host
const K_WAKE: u32 = HDR + 24; // Ref: what to call when the host is done
const K_HOLDS: u32 = HDR + 32;
const K_SLOTS: i32 = 5;

/// The saved variable of the frame of an operation call: its `resume` value.
const F_RS: u32 = HDR + 24;

/// What `resume` returns (`Std.Kernel`).
const STOPPED: i32 = 0;
const HOST: i32 = 1;
const ENDED: i32 = 2;
const INTERRUPTED: i32 = 3;

pub(super) fn prepare(b: &mut Builder<'_>) -> Plan {
    if !used(b) {
        return Plan::default();
    }
    let cur = b.alloc_static(4);
    let waits = b.alloc_static(4);
    let mut desc = |name: &str, refs: Vec<bool>| {
        b.desc(DescKey {
            kind: 0,
            tag: 0,
            enum_id: -1,
            name: name.to_owned(),
            show: None,
            refs,
            stride: 0,
        })
    };
    let code = desc("Code", vec![true, true, true, true, false]);
    let frame_desc = desc("operation", vec![false, false, true, true]);
    let index = b.rt("k_perform_resume");
    b.table_funcs.push(index);
    Plan {
        used: true,
        cur,
        waits,
        desc: code,
        frame_desc,
        perform_table: b.table_funcs.len() as u32 - 1,
        msg_wait: b.string_literal(b"this operation cannot wait in the kernel"),
    }
}

pub(in crate::emit::runtime) fn emit(
    b: &mut Builder<'_>,
    name: &str,
    ins: &mut InstructionSink,
) -> bool {
    match name {
        "k_create" => create(b, ins),
        "k_resume" => resume(b, ins),
        "k_held" => held(ins),
        "k_stop" => stop(b, ins),
        "k_host_wait" => host_wait(b, ins),
        "k_host_cancel" => host_cancel(b, ins),
        "k_host_done" => host_done(b, ins),
        "k_perform_resume" => perform_resume(b, ins),
        "k_pump" => pump(b, ins),
        _ => return false,
    }
    true
}

fn load(ins: &mut InstructionSink, cell: u32) {
    c(ins, cell as i32);
    ins.i32_load(mem(0, 4));
}

fn store(ins: &mut InstructionSink, cell: u32, value: impl FnOnce(&mut InstructionSink)) {
    c(ins, cell as i32);
    value(ins);
    ins.i32_store(mem(0, 4));
}

fn add_waits(b: &Builder<'_>, ins: &mut InstructionSink, by: i32) {
    let waits = plan(b).kernel.waits;
    store(ins, waits, |ins| {
        load(ins, waits);
        c(ins, by);
        ins.i32_add();
    });
}

// ---- the branches in the rest of the runtime ----

/// Starts a block that runs only while code of the kernel runs. Returns false, and emits nothing,
/// in a program without the kernel; otherwise the caller closes the `if`.
fn if_running(b: &Builder<'_>, ins: &mut InstructionSink) -> bool {
    if !plan(b).kernel.used {
        return false;
    }
    load(ins, plan(b).kernel.cur);
    ins.if_(BlockType::Empty);
    true
}

/// At the start of a function of the scheduler of fibers that has nothing to do in the kernel
/// (yields and interruptions): returns, with `result` if there is one.
pub(super) fn leave(b: &Builder<'_>, ins: &mut InstructionSink, result: Option<i32>) {
    if if_running(b, ins) {
        if let Some(v) = result {
            c(ins, v);
        }
        ins.return_();
        ins.end();
    }
}

/// `fb_hold` and `fb_unhold`: a release holds back the interruptions of the code that runs it.
pub(super) fn hold(b: &Builder<'_>, ins: &mut InstructionSink, by: i32) {
    if if_running(b, ins) {
        let cur = plan(b).kernel.cur;
        load(ins, cur);
        load(ins, cur);
        ins.i32_load(mem(K_HOLDS, 4));
        c(ins, by);
        ins.i32_add();
        ins.i32_store(mem(K_HOLDS, 4));
        ins.return_();
        ins.end();
    }
}

/// `perform_end(rs)`, when the implementation suspended: the call goes on when it has ended.
pub(super) fn perform_suspended(b: &mut Builder<'_>, ins: &mut InstructionSink, frame: u32) {
    if !plan(b).kernel.used {
        return;
    }
    let (cur, desc, table) = {
        let k = &plan(b).kernel;
        (k.cur, k.frame_desc, k.perform_table)
    };
    ins.global_get(G_SUSPENDING);
    load(ins, cur);
    c(ins, 0);
    ins.i32_ne();
    ins.i32_and();
    ins.if_(BlockType::Empty);
    c(ins, desc as i32);
    c(ins, table as i32);
    c(ins, 0);
    c(ins, 1);
    call(b, ins, "frame_new");
    ins.local_set(frame);
    stl(ins, frame, F_RS, 0);
    g(ins, frame);
    call(b, ins, "frame_push");
    sic(b, ins, |p| p.out_mode);
    c(ins, 3);
    ins.i32_store(mem(0, 4));
    ins.return_();
    ins.end();
}

/// The idle loop took the sleeper in local `wait` off its list. When code of the kernel waits for
/// it, wakes that and returns 1.
pub(super) fn wake_sleeper(b: &mut Builder<'_>, ins: &mut InstructionSink, wait: u32) {
    if !plan(b).kernel.used {
        return;
    }
    ldl(ins, wait, W_KIND);
    c(ins, WK_KERNEL);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    g(ins, wait);
    call(b, ins, "k_host_done");
    c(ins, 1);
    ins.return_();
    ins.end();
}

pub(super) fn reset(b: &Builder<'_>, ins: &mut InstructionSink) {
    if plan(b).kernel.used {
        for cell in [plan(b).kernel.cur, plan(b).kernel.waits] {
            store(ins, cell, |ins| c(ins, 0));
        }
    }
}

/// At the end of a run, before what is left of it is released.
pub(super) fn run_ended(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    if plan(b).kernel.used {
        call(b, ins, "k_pump");
    }
}

/// `k_pump()`: what the kernel runs goes on after `main`, as long as the host has something to
/// tell it. The result of the run is kept in its own cells (`Plan::run_mode`) meanwhile.
fn pump(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    let waits = plan(b).kernel.waits;
    i32_const_cell(b, ins, |p| p.cur_fiber);
    c(ins, 0);
    ins.i32_store(mem(0, 4));
    i32_const_cell(b, ins, |p| p.run_over);
    c(ins, 0);
    ins.i32_store(mem(0, 4));
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    load(ins, waits);
    ins.i32_eqz();
    ins.br_if(1);
    // A defect of the scheduler itself.
    ins.global_get(G_DEFECT);
    ins.br_if(1);
    call(b, ins, "fb_idle");
    ins.br_if(0);
    ins.end();
    ins.end();
    i32_const_cell(b, ins, |p| p.run_over);
    c(ins, 1);
    ins.i32_store(mem(0, 4));
}

// ---- the intrinsics ----

/// `k_create(f) -> Code`. Borrows the function.
fn create(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const K: u32 = 1;
    let desc = plan(b).kernel.desc;
    c(ins, K_SLOTS);
    c(ins, desc as i32);
    call(b, ins, "alloc");
    ins.local_set(K);
    st_dup(b, ins, K, K_FUNC, 0);
    for off in [K_CHAIN, K_HOST, K_WAKE, K_HOLDS] {
        st_const(ins, K, off, 0);
    }
    g(ins, K);
}

/// `k_held(code) -> Bool`.
fn held(ins: &mut InstructionSink) {
    ldl(ins, 0, K_HOLDS);
    c(ins, 0);
    ins.i32_gt_s();
}

/// `k_stop()`: suspends without a wait, which only `k_resume` takes for a stop.
fn stop(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    i32_const_cell(b, ins, |p| p.susp_wait);
    c(ins, 0);
    ins.i32_store(mem(0, 4));
    c(ins, 1);
    ins.global_set(G_SUSPENDING);
}

/// `k_resume(code, interrupt) -> i32`: runs the code until it stops or ends.
fn resume(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const PREV: u32 = 2;
    const PREVM: u32 = 3;
    const PREVI: u32 = 4;
    const CHAIN: u32 = 5;
    const MODE: u32 = 6;
    const TMP: u32 = 7;
    const KIND: u32 = 8;
    const STATUS: u32 = 9;
    const FRESH: u32 = 10;
    const WORD: u32 = 11; // i64
    let cur = plan(b).kernel.cur;
    let msg_wait = plan(b).kernel.msg_wait;
    dup(b, ins, 0);
    load(ins, cur);
    ins.local_set(PREV);
    store(ins, cur, |ins| g(ins, 0));
    // No interruption of a fiber is delivered inside the code.
    for (cell, saved) in [(plan(b).cur_main, PREVM), (plan(b).cur_impl, PREVI)] {
        load(ins, cell);
        ins.local_set(saved);
        store(ins, cell, |ins| c(ins, 0));
    }
    ldl(ins, 0, K_CHAIN);
    ins.local_set(CHAIN);
    st_const(ins, 0, K_CHAIN, 0);
    ldl(ins, 0, K_FUNC);
    ins.local_set(FRESH);
    st_const(ins, 0, K_FUNC, 0);
    // The end of the outer block is the return.
    ins.block(BlockType::Empty);
    g(ins, 1);
    ins.if_(BlockType::Empty);
    g(ins, FRESH);
    ins.if_(BlockType::Empty);
    dropv(b, ins, FRESH);
    c(ins, INTERRUPTED);
    ins.local_set(STATUS);
    ins.br(2);
    ins.end();
    c(ins, 0);
    call(b, ins, "fb_interrupted_new");
    ins.i64_extend_i32_u();
    ins.local_set(WORD);
    c(ins, 2);
    ins.local_set(MODE);
    ins.end();
    ins.loop_(BlockType::Empty);
    g(ins, FRESH);
    ins.if_(BlockType::Empty);
    // The first part of the code: what it left is the input of the frames after it (none).
    g(ins, FRESH);
    call(b, ins, "fb_call_void");
    ins.drop();
    dropv(b, ins, FRESH);
    c(ins, 0);
    ins.local_set(FRESH);
    for (global, mode) in [(G_DEFECT, 2), (G_FAILURE, 1)] {
        ins.global_get(global);
        ins.if_(BlockType::Empty);
        ins.global_get(global);
        ins.i64_extend_i32_u();
        ins.local_set(WORD);
        c(ins, 0);
        ins.global_set(global);
        c(ins, mode);
        ins.local_set(MODE);
        ins.end();
    }
    ins.else_();
    g(ins, CHAIN);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    // It ended. An interruption is only a status; a failure or another defect stays pending.
    c(ins, ENDED);
    ins.local_set(STATUS);
    g(ins, MODE);
    ins.if_(BlockType::Empty);
    ins.local_get(WORD);
    ins.i32_wrap_i64();
    ins.local_set(TMP);
    g(ins, MODE);
    c(ins, 1);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    g(ins, TMP);
    ins.global_set(G_FAILURE);
    ins.else_();
    g(ins, TMP);
    call(b, ins, "fb_is_interrupted");
    ins.if_(BlockType::Empty);
    dropv(b, ins, TMP);
    c(ins, INTERRUPTED);
    ins.local_set(STATUS);
    ins.else_();
    g(ins, TMP);
    ins.global_set(G_DEFECT);
    ins.end();
    ins.end();
    ins.end();
    // 0: this `if`, 1: the one on `FRESH`, 2: the loop, 3: the block.
    ins.br(3);
    ins.end();
    g(ins, CHAIN);
    ins.local_set(TMP);
    ldl(ins, TMP, F_NEXT);
    ins.local_set(CHAIN);
    st_const(ins, TMP, F_NEXT, 0);
    sic(b, ins, |p| p.in_mode);
    g(ins, MODE);
    ins.i32_store(mem(0, 4));
    sic(b, ins, |p| p.in_word);
    ins.local_get(WORD);
    ins.i64_store(mem(0, 8));
    // The frame's resume function takes the frame, and reports the input of the next one.
    let ty = b.call_ty(&[Repr::Ref], Repr::Void);
    g(ins, TMP);
    g(ins, TMP);
    ins.i32_load(mem(HDR, 4));
    ins.call_indirect(0, ty);
    sic(b, ins, |p| p.out_mode);
    ins.i32_load(mem(0, 4));
    ins.local_set(MODE);
    sic(b, ins, |p| p.out_word);
    ins.i64_load(mem(0, 8));
    ins.local_set(WORD);
    ins.end();
    ins.global_get(G_SUSPENDING);
    ins.i32_eqz();
    ins.br_if(0);
    g(ins, CHAIN);
    call(b, ins, "frame_take");
    ins.local_set(CHAIN);
    c(ins, 0);
    ins.local_set(MODE);
    ins.i64_const(0);
    ins.local_set(WORD);
    i32_const_cell(b, ins, |p| p.susp_wait);
    ins.i32_load(mem(0, 4));
    ins.local_set(TMP);
    i32_const_cell(b, ins, |p| p.susp_wait);
    c(ins, 0);
    ins.i32_store(mem(0, 4));
    g(ins, TMP);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    stl(ins, 0, K_CHAIN, CHAIN);
    c(ins, STOPPED);
    ins.local_set(STATUS);
    ins.br(2);
    ins.end();
    ldl(ins, TMP, W_KIND);
    ins.local_set(KIND);
    g(ins, KIND);
    c(ins, WK_HOST);
    ins.i32_eq();
    g(ins, KIND);
    c(ins, WK_TEST);
    ins.i32_eq();
    ins.i32_or();
    ins.if_(BlockType::Empty);
    stl(ins, 0, K_CHAIN, CHAIN);
    stl(ins, 0, K_HOST, TMP);
    c(ins, HOST);
    ins.local_set(STATUS);
    ins.br(2);
    ins.end();
    // A wait of the scheduler of fibers.
    g(ins, TMP);
    call(b, ins, "fb_unlink_wait");
    dropv(b, ins, TMP);
    c(ins, 2);
    ins.local_set(MODE);
    ins.i64_const(i64::from(msg_wait));
    ins.local_set(WORD);
    ins.br(0);
    ins.end();
    ins.end();
    store(ins, cur, |ins| g(ins, PREV));
    for (cell, saved) in [(plan(b).cur_main, PREVM), (plan(b).cur_impl, PREVI)] {
        store(ins, cell, |ins| g(ins, saved));
    }
    dropv(b, ins, 0);
    g(ins, STATUS);
}

fn dup(b: &mut Builder<'_>, ins: &mut InstructionSink, l: u32) {
    g(ins, l);
    call(b, ins, "dup");
}

/// `k_perform_resume(frame)`: the implementation of an operation ended. Its input is what a call
/// of the implementation leaves, and its output is what `perform_end` gives the caller.
fn perform_resume(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const RS: u32 = 1;
    ldl(ins, 0, F_RS);
    ins.local_set(RS);
    dup(b, ins, RS);
    dropv(b, ins, 0);
    for (mode, global) in [(2, G_DEFECT), (1, G_FAILURE)] {
        sic(b, ins, |p| p.in_mode);
        ins.i32_load(mem(0, 4));
        c(ins, mode);
        ins.i32_eq();
        ins.if_(BlockType::Empty);
        sic(b, ins, |p| p.in_word);
        ins.i32_load(mem(0, 4));
        ins.global_set(global);
        ins.end();
    }
    g(ins, RS);
    call(b, ins, "perform_end");
    // The driver reads the output from the cells, not from the pending globals.
    for global in [G_DEFECT, G_FAILURE] {
        c(ins, 0);
        ins.global_set(global);
    }
}

/// `k_host_wait(code, wake)`. Borrows both. The code is kept by what `wake` holds.
fn host_wait(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    st_dup(b, ins, 0, K_WAKE, 1);
    ldl(ins, 0, K_HOST);
    ins.local_set(1);
    st_const(ins, 1, W_KIND, WK_KERNEL);
    stl(ins, 1, W_TARGET, 0);
    add_waits(b, ins, 1);
}

/// `k_host_cancel(code)`: takes the sleeper off its list, as for an interrupted fiber.
fn host_cancel(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const W: u32 = 1;
    ldl(ins, 0, K_HOST);
    ins.local_tee(W);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.return_();
    ins.end();
    st_const(ins, 0, K_HOST, 0);
    ldl(ins, W, W_KIND);
    c(ins, WK_KERNEL);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    add_waits(b, ins, -1);
    ins.end();
    g(ins, W);
    call(b, ins, "fb_unlink_wait");
    dropv(b, ins, W);
    ldl(ins, 0, K_WAKE);
    ins.local_set(W);
    st_const(ins, 0, K_WAKE, 0);
    dropv(b, ins, W);
}

/// `k_host_done(wait)`: the host is done, with no value (the only operations of the host that
/// wait are sleeps).
fn host_done(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const K: u32 = 1;
    const WAKE: u32 = 2;
    ldl(ins, 0, W_TARGET);
    ins.local_set(K);
    ldl(ins, K, K_WAKE);
    ins.local_set(WAKE);
    st_const(ins, K, K_WAKE, 0);
    st_const(ins, K, K_HOST, 0);
    add_waits(b, ins, -1);
    dropv(b, ins, 0);
    g(ins, WAKE);
    call(b, ins, "fb_call_void");
    ins.drop();
    dropv(b, ins, WAKE);
}
