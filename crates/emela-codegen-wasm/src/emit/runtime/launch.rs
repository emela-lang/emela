//! The launch: running main or a test, and what the host completes meanwhile (spec 14.5).
//!
//! `run` starts a launch of the scheduler and then goes round until the main code has ended: it calls
//! what `Kernel.later` was given after a turn of the host, waits for a completion of the host, or tells
//! the scheduler that the host will complete nothing more.
//!
//! The only `@external suspend fn` of the target is `Std.Clock.sleep` on `SystemClock`, lowered to
//! `wasi:clocks/monotonic-clock.wait-for`. The canonical ABI's asynchronous lower returns the status of
//! a subtask in a packed word (`status | handle << 4`): `RETURNED` means that the wait has already
//! elapsed; otherwise the subtask is joined to a waitable set, and the code waits in `host_wait` of the
//! scheduler for a `HostCall`. The waitable set is waited on inside the async-lifted `run` export, so
//! the guest never spins while the host is idle. A cancelled wait stays in the set, and its event is
//! dropped when it comes.

use super::super::suspend::Plan;
use super::kernel::{
    alloc, call, call_on, cell, clear_cell, load, plan, scheduled, set_cell, store, store_zero,
};
use super::*;

pub(super) const FUNCS: &[Sig] = &[
    ("run", &[ValType::I32, ValType::I32], &[]),
    ("main_run", &[ValType::I32, ValType::I32], &[]),
    ("main_done", &[ValType::I32, ValType::I32], &[]),
    ("main_resume", &[ValType::I32], &[ValType::I64]),
    ("main_ended", &[], &[]),
    ("kernel_later", &[ValType::I32], &[]),
    ("run_laters", &[], &[]),
    ("sleep_start", &[ValType::I32], &[]),
    ("kernel_when_done", &[ValType::I32, ValType::I32], &[]),
    ("kernel_cancel", &[ValType::I32], &[]),
    ("host_unlink", &[ValType::I32], &[]),
    ("host_event", &[ValType::I32], &[ValType::I32]),
];

pub(super) fn locals(name: &str) -> Vec<(u32, ValType)> {
    match name {
        "run" => i32s(1),
        "kernel_later" => i32s(2),
        "run_laters" => i32s(2),
        "sleep_start" => i32s(4),
        "host_unlink" => i32s(2),
        "host_event" => i32s(5),
        "kernel_cancel" => i32s(1),
        _ => Vec::new(),
    }
}

pub(super) fn emit(b: &mut Builder, name: &str, ins: &mut InstructionSink) -> bool {
    match name {
        "run" => run(b, ins),
        "main_run" => main_run(b, ins),
        "main_done" => {
            call_on(b, ins, "drop", 1);
            set_cell(
                b,
                ins,
                |p| p.over,
                |_, ins| {
                    ins.i32_const(1);
                },
            );
        }
        "main_resume" => main_resume(b, ins),
        "main_ended" => main_ended(b, ins),
        "kernel_later" => later(b, ins),
        "run_laters" => run_laters(b, ins),
        "sleep_start" => sleep_start(b, ins),
        "kernel_when_done" => {
            call_on(b, ins, "dup", 1);
            store(ins, 0, CALL_DONE, 1);
        }
        "kernel_cancel" => cancel(b, ins),
        "host_unlink" => host_unlink(b, ins),
        "host_event" => host_event(b, ins),
        _ => return false,
    }
    true
}

/// The slots of a `HostCall`: the handle of the subtask, the function of `Kernel.when_done` or 0, and
/// the next call that the host has not completed.
const CALL_HANDLE: u32 = HDR;
const CALL_DONE: u32 = HDR + 8;
const CALL_NEXT: u32 = HDR + 16;

/// The slots of a function given to `Kernel.later`: it and the next one.
const LATER_FN: u32 = HDR;
const LATER_NEXT: u32 = HDR + 8;

/// The statuses of a subtask in which it will not go on.
const STATUS_RETURNED: i32 = 2;
const STATUS_CANCELLED: i32 = 4;

// ---- the run ----

/// `run(entry, counted)`: runs the function at the table index `entry`, `() -> ()`, as one launch, and
/// leaves the defect or the failure that it ended with pending. `counted`: the word that the function
/// goes on with when it was stopped is a reference to release.
fn run(b: &mut Builder, ins: &mut InstructionSink) {
    const STATE: u32 = 2;
    let (start, done) = b
        .sus
        .as_ref()
        .map(|p| (p.main_run, p.main_done))
        .unwrap_or_default();
    set_cell(
        b,
        ins,
        |p| p.entry,
        |_, ins| {
            ins.local_get(0);
        },
    );
    set_cell(
        b,
        ins,
        |p| p.entry_counted,
        |_, ins| {
            ins.local_get(1);
        },
    );
    clear_cell(b, ins, |p| p.over);
    // `scheduled` takes locals.
    ins.i32_const(start as i32);
    ins.local_set(0);
    ins.i32_const(done as i32);
    ins.local_set(1);
    scheduled(b, ins, "start", &[0, 1]);
    ins.local_set(STATE);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    cell(b, ins, |p| p.over);
    ins.br_if(1);
    cell(b, ins, |p| p.laters);
    ins.if_(BlockType::Empty);
    call(b, ins, "run_laters");
    ins.br(1);
    ins.end();
    cell(b, ins, |p| p.calls);
    ins.if_(BlockType::Empty);
    ins.i32_const(1);
    call(b, ins, "host_event");
    ins.drop();
    ins.br(1);
    ins.end();
    call_on(b, ins, "dup", STATE);
    scheduled(b, ins, "stalled", &[STATE]);
    cell(b, ins, |p| p.laters);
    cell(b, ins, |p| p.calls);
    ins.i32_or();
    ins.br_if(0);
    ins.end();
    ins.end();
    for f in [|p: &Plan| p.laters, |p: &Plan| p.calls] {
        cell(b, ins, f);
        call(b, ins, "drop");
        clear_cell(b, ins, f);
    }
    call_on(b, ins, "drop", STATE);
    for (global, f) in [
        (G_DEFECT, (|p| p.defect) as fn(&Plan) -> u32),
        (G_FAILURE, |p| p.failure),
    ] {
        cell(b, ins, f);
        ins.global_set(global);
        clear_cell(b, ins, f);
    }
}

/// The main code of the launch, a function value of Emela: it takes the evidence table.
fn main_run(b: &mut Builder, ins: &mut InstructionSink) {
    let ty = b.ty(Vec::new(), Vec::new());
    let desc = b.runtime_desc("frame", &[false, false, true]);
    let resume = plan(b, |p| p.main_table);
    call_on(b, ins, "drop", 1);
    cell(b, ins, |p| p.entry);
    ins.call_indirect(0, ty);
    ins.global_get(G_SUSPENDING);
    ins.if_(BlockType::Empty);
    ins.i32_const(desc as i32);
    ins.i32_const(resume as i32);
    ins.i32_const(0);
    ins.i32_const(0);
    call(b, ins, "frame_new");
    call(b, ins, "frame_push");
    ins.else_();
    call(b, ins, "main_ended");
    ins.end();
}

fn main_resume(b: &mut Builder, ins: &mut InstructionSink) {
    call_on(b, ins, "drop", 0);
    cell(b, ins, |p| p.entry_counted);
    ins.global_get(G_DEFECT);
    ins.global_get(G_FAILURE);
    ins.i32_or();
    ins.i32_eqz();
    ins.i32_and();
    ins.if_(BlockType::Empty);
    cell(b, ins, |p| p.in_word);
    call(b, ins, "drop");
    ins.end();
    call(b, ins, "main_ended");
    ins.i64_const(0);
}

/// Keeps the pending defect or failure as what the launch ended with, unless it ended before.
fn main_ended(b: &mut Builder, ins: &mut InstructionSink) {
    for (global, f) in [
        (G_DEFECT, (|p| p.defect) as fn(&Plan) -> u32),
        (G_FAILURE, |p| p.failure),
    ] {
        cell(b, ins, |p| p.over);
        ins.if_(BlockType::Empty);
        ins.global_get(global);
        call(b, ins, "drop");
        ins.else_();
        set_cell(b, ins, f, |_, ins| {
            ins.global_get(global);
        });
        ins.end();
        ins.i32_const(0);
        ins.global_set(global);
    }
}

fn later(b: &mut Builder, ins: &mut InstructionSink) {
    const L: u32 = 1;
    const LAST: u32 = 2;
    let desc = b.runtime_desc("later", &[true, true]);
    alloc(b, ins, desc, 2);
    ins.local_set(L);
    call_on(b, ins, "dup", 0);
    store(ins, L, LATER_FN, 0);
    store_zero(ins, L, LATER_NEXT);
    cell(b, ins, |p| p.laters);
    ins.local_tee(LAST);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    set_cell(
        b,
        ins,
        |p| p.laters,
        |_, ins| {
            ins.local_get(L);
        },
    );
    ins.return_();
    ins.end();
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    load(ins, LAST, LATER_NEXT);
    ins.i32_eqz();
    ins.br_if(1);
    load(ins, LAST, LATER_NEXT);
    ins.local_set(LAST);
    ins.br(0);
    ins.end();
    ins.end();
    store(ins, LAST, LATER_NEXT, L);
}

/// Calls what `Kernel.later` was given, after the host has had a turn to deliver its completions.
fn run_laters(b: &mut Builder, ins: &mut InstructionSink) {
    const ALL: u32 = 0;
    const L: u32 = 1;
    cell(b, ins, |p| p.laters);
    ins.local_tee(ALL);
    ins.local_set(L);
    clear_cell(b, ins, |p| p.laters);
    if b.uses_std_host(StdHost::is_monotonic) {
        cell(b, ins, |p| p.calls);
        ins.if_(BlockType::Empty);
        // Without this the host does not go on, and the poll finds nothing.
        let thread_yield = b.thread_yield();
        ins.call(thread_yield);
        ins.drop();
        ins.loop_(BlockType::Empty);
        ins.i32_const(0);
        call(b, ins, "host_event");
        ins.br_if(0);
        ins.end();
        ins.end();
    }
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(L);
    ins.i32_eqz();
    cell(b, ins, |p| p.over);
    ins.i32_or();
    ins.br_if(1);
    load(ins, L, LATER_FN);
    call(b, ins, "call_void");
    load(ins, L, LATER_NEXT);
    ins.local_set(L);
    ins.br(0);
    ins.end();
    ins.end();
    call_on(b, ins, "drop", ALL);
}

// ---- the operations of the host ----

/// `sleep_start(ms)`: starts `wait-for(ms * 1_000_000)` and waits for it. Zero and negative
/// milliseconds are 0.
fn sleep_start(b: &mut Builder, ins: &mut InstructionSink) {
    const PACKED: u32 = 1;
    const HANDLE: u32 = 2;
    const CALL: u32 = 3;
    const NAME: u32 = 4;
    let sleep = b.std_hosts.iter().find(|(_, host)| host.is_monotonic());
    let name = sleep.map(|&(id, _)| check::display_name(&b.m.functions[id].name).to_owned());
    let name = b.string_literal(name.unwrap_or_default().as_bytes());
    if !b.uses_std_host(StdHost::is_monotonic) {
        ins.unreachable();
        return;
    }
    let desc = b.runtime_desc("HostCall", &[false, true, true]);
    let wait_for = b.monotonic_wait_for();
    let set_new = b.waitable_set_new();
    let join = b.waitable_join();
    ins.local_get(0);
    ins.i32_const(0);
    ins.local_get(0);
    ins.i32_const(0);
    ins.i32_gt_s();
    ins.select();
    ins.i64_extend_i32_u();
    ins.i64_const(1_000_000);
    ins.i64_mul();
    ins.call(wait_for);
    ins.local_set(PACKED);
    ins.local_get(PACKED);
    ins.i32_const(4);
    ins.i32_shr_u();
    ins.local_set(HANDLE);
    ins.local_get(PACKED);
    ins.i32_const(0xF);
    ins.i32_and();
    ins.i32_const(STATUS_RETURNED);
    ins.i32_ge_u();
    ins.if_(BlockType::Empty);
    // It has already elapsed, which is a suspension point all the same.
    call(b, ins, "point");
    ins.return_();
    ins.end();
    cell(b, ins, |p| p.wait_set);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    set_cell(
        b,
        ins,
        |p| p.wait_set,
        |_, ins| {
            ins.call(set_new);
        },
    );
    ins.end();
    ins.local_get(HANDLE);
    cell(b, ins, |p| p.wait_set);
    ins.call(join);
    alloc(b, ins, desc, 3);
    ins.local_set(CALL);
    store(ins, CALL, CALL_HANDLE, HANDLE);
    store_zero(ins, CALL, CALL_DONE);
    ins.local_get(CALL);
    cell(b, ins, |p| p.calls);
    ins.i32_store(mem(CALL_NEXT, 4));
    // The list has a reference of its own, and so has this function.
    set_cell(
        b,
        ins,
        |p| p.calls,
        |_, ins| {
            ins.local_get(CALL);
        },
    );
    call_on(b, ins, "dup", CALL);
    call_on(b, ins, "dup", CALL);
    ins.i32_const(name as i32);
    ins.local_set(NAME);
    scheduled(b, ins, "host_wait", &[CALL, NAME]);
    ins.global_get(G_SUSPENDING);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    // Interrupted before it waited.
    call_on(b, ins, "kernel_cancel", CALL);
    ins.end();
    call_on(b, ins, "drop", CALL);
}

fn cancel(b: &mut Builder, ins: &mut InstructionSink) {
    const DONE: u32 = 1;
    load(ins, 0, CALL_DONE);
    ins.local_set(DONE);
    store_zero(ins, 0, CALL_DONE);
    call_on(b, ins, "host_unlink", 0);
    call_on(b, ins, "drop", DONE);
}

/// `host_unlink(call)`: takes the call out of the list of those that the host has not completed.
fn host_unlink(b: &mut Builder, ins: &mut InstructionSink) {
    const PREV: u32 = 1;
    const C: u32 = 2;
    cell(b, ins, |p| p.calls);
    ins.local_set(C);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(C);
    ins.i32_eqz();
    ins.br_if(1);
    ins.local_get(C);
    ins.local_get(0);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    ins.local_get(PREV);
    ins.if_(BlockType::Empty);
    ins.local_get(PREV);
    load(ins, C, CALL_NEXT);
    ins.i32_store(mem(CALL_NEXT, 4));
    ins.else_();
    set_cell(
        b,
        ins,
        |p| p.calls,
        |_, ins| {
            load(ins, C, CALL_NEXT);
        },
    );
    ins.end();
    store_zero(ins, C, CALL_NEXT);
    call_on(b, ins, "drop", C);
    ins.return_();
    ins.end();
    ins.local_get(C);
    ins.local_set(PREV);
    load(ins, C, CALL_NEXT);
    ins.local_set(C);
    ins.br(0);
    ins.end();
    ins.end();
}

/// `host_event(wait) -> i32`: takes one completion of the host, calls the function that waits for it,
/// and returns 1. Without `wait`, 0 when none has arrived.
fn host_event(b: &mut Builder, ins: &mut InstructionSink) {
    const EVENT: u32 = 1;
    const HANDLE: u32 = 2;
    const STATUS: u32 = 3;
    const CALL: u32 = 4;
    const DONE: u32 = 5;
    if !b.uses_std_host(StdHost::is_monotonic) {
        ins.i32_const(0);
        return;
    }
    let (set_wait, set_poll) = (b.waitable_set_wait(), b.waitable_set_poll());
    let (join, drop_subtask) = (b.waitable_join(), b.subtask_drop());
    let done_ty = b.call_ty(&[Repr::Ref, Repr::I32], Repr::Void);
    ins.local_get(0);
    ins.if_(BlockType::Result(ValType::I32));
    cell(b, ins, |p| p.wait_set);
    ins.i32_const(WAITBUF as i32);
    ins.call(set_wait);
    ins.else_();
    cell(b, ins, |p| p.wait_set);
    ins.i32_const(WAITBUF as i32);
    ins.call(set_poll);
    ins.end();
    ins.local_set(EVENT);
    // Only the events of subtasks (1) are asked for; 0 is none.
    ins.local_get(EVENT);
    ins.i32_const(1);
    ins.i32_ne();
    ins.if_(BlockType::Empty);
    ins.i32_const(0);
    ins.return_();
    ins.end();
    ins.i32_const(WAITBUF as i32);
    ins.i32_load(mem(0, 4));
    ins.local_set(HANDLE);
    ins.i32_const(WAITBUF as i32);
    ins.i32_load(mem(4, 4));
    ins.local_set(STATUS);
    ins.local_get(STATUS);
    ins.i32_const(STATUS_RETURNED);
    ins.i32_eq();
    ins.local_get(STATUS);
    ins.i32_const(STATUS_CANCELLED);
    ins.i32_eq();
    ins.i32_or();
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    // It goes on: join it again.
    ins.local_get(HANDLE);
    cell(b, ins, |p| p.wait_set);
    ins.call(join);
    ins.i32_const(1);
    ins.return_();
    ins.end();
    ins.local_get(HANDLE);
    ins.call(drop_subtask);
    // The call with this handle, unless it was cancelled.
    cell(b, ins, |p| p.calls);
    ins.local_set(CALL);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(CALL);
    ins.i32_eqz();
    ins.br_if(1);
    load(ins, CALL, CALL_HANDLE);
    ins.local_get(HANDLE);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    load(ins, CALL, CALL_DONE);
    ins.local_set(DONE);
    store_zero(ins, CALL, CALL_DONE);
    call_on(b, ins, "host_unlink", CALL);
    ins.local_get(DONE);
    ins.if_(BlockType::Empty);
    ins.local_get(DONE);
    // It did not end with an exception.
    ins.i32_const(0);
    load(ins, DONE, HDR);
    ins.call_indirect(0, done_ty);
    call_on(b, ins, "drop", DONE);
    ins.end();
    ins.i32_const(1);
    ins.return_();
    ins.end();
    load(ins, CALL, CALL_NEXT);
    ins.local_set(CALL);
    ins.br(0);
    ins.end();
    ins.end();
    ins.i32_const(1);
}
