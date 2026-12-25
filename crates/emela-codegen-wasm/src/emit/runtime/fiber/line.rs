//! Semaphores (`[task.semaphore]`), on the scheduler of `runtime::fiber`.
//!
//! This is the WASM counterpart of the section "Semaphore" of the C runtime
//! (`crates/emela-codegen-c/src/emela_runtime.c`), so that all targets wake fibers in the same
//! order:
//!
//! - Fibers wait in first-in first-out lines. A line is a chain of entry records (a head that
//!   counts the first entry, each entry counting the next, and a raw tail). An entry counts the
//!   wait of its fiber.
//! - A fiber given what it waits for is taken out of the line and woken with `fb_wait_served`: an
//!   interruption that arrives after that takes effect at its next suspension point.
//! - A fiber interrupted while it waits leaves its line when its wait is dropped (`fb_drop_wait`
//!   calls `fb_line_leave` with the wait's `W_OWNER`), and the semaphore then serves its line again.
//! - A Semaphore belongs to no scope: the with of its built-in handler bounds its lifetime, and a
//!   fiber that can use it is in a scope inside that with, so none waits on it when the with ends
//!   (`[task.semaphore]`).
//! - A wait in a line counts its owner, so the record lives while a fiber waits on it. The wait
//!   forgets it when woken or dropped, which breaks the cycle through the line.
//!
//! Queue is written in Emela (`Rootstock.Runtime`), on `runtime::fiber::kernel`.

use super::*;
use super::{
    W_LIVE, W_OWNER, WK_LINE, c, call, dropv, g, has_op, i32_const_cell, ldl, plan, st_const, stl,
};

// ---- the Semaphore record ----

/// The number of permits.
const C_A: u32 = HDR;
/// The free permits.
const C_B: u32 = HDR + 8;
/// The line: the head (Ref) and the tail (raw, at +8).
const C_LINE: u32 = HDR + 16;
const SEM_SLOTS: i32 = 4;

// ---- the entries of a line ----

const E_NEXT: u32 = HDR; // Ref
const E_WAIT: u32 = HDR + 8; // Ref: the fiber's wait
const E_N: u32 = HDR + 16; // the permits the fiber waits for
const E_SLOTS: i32 = 3;

/// The descriptors and messages of Semaphores.
#[derive(Default)]
pub(crate) struct Plan {
    /// Whether the program has Semaphore operations; without them none of this is emitted.
    pub(crate) used: bool,
    semaphore_desc: u32,
    entry_desc: u32,
    msg_semaphore_permits: u32,
    msg_needs: [u32; 2],
    msg_asked: [u32; 2],
    msg_permits_of: u32,
}

/// Whether the program has Semaphore operations.
pub(crate) fn used(b: &Builder<'_>) -> bool {
    super::super::super::suspend::used(b)
        && has_op(b, |op| {
            matches!(
                op,
                FiberOp::Semaphore
                    | FiberOp::Acquire
                    | FiberOp::TryAcquire
                    | FiberOp::Release
                    | FiberOp::Available
            )
        })
}

/// Called by `fiber::prepare`.
pub(super) fn prepare(b: &mut Builder<'_>) -> Plan {
    if !used(b) {
        return Plan::default();
    }
    let record = |b: &mut Builder<'_>, name: &str, refs: Vec<bool>| {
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
    let semaphore_desc = record(b, "Semaphore", vec![false, false, true, false]);
    let entry_desc = record(b, "line", vec![true, true, false]);
    let msg = |b: &mut Builder<'_>, s: &[u8]| b.string_literal(s);
    Plan {
        used: true,
        semaphore_desc,
        entry_desc,
        msg_semaphore_permits: msg(b, b"semaphore needs at least 1 permit, but got "),
        msg_needs: [
            msg(b, b"`Permits` needs at least 1 permit, but got "),
            msg(b, b"`TryPermits` needs at least 1 permit, but got "),
        ],
        msg_asked: [
            msg(b, b"`Permits` asked for "),
            msg(b, b"`TryPermits` asked for "),
        ],
        msg_permits_of: msg(b, b" permits of a semaphore with "),
    }
}

fn lp<'a>(b: &'a Builder<'_>) -> &'a Plan {
    &plan(b).line
}

pub(in crate::emit::runtime) const FUNCS: &[Sig] = &[
    ("fb_semaphore", &[ValType::I32], &[ValType::I32]),
    ("fb_acquire", &[ValType::I32, ValType::I32], &[]),
    (
        "fb_try_acquire",
        &[ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    ("fb_release", &[ValType::I32, ValType::I32], &[]),
    ("fb_available", &[ValType::I32], &[ValType::I32]),
    (
        "fb_line_leave",
        &[ValType::I32, ValType::I32, ValType::I32],
        &[],
    ),
    ("fb_line_push", &[ValType::I32, ValType::I32], &[]),
    ("fb_line_shift", &[ValType::I32], &[ValType::I32]),
    (
        "fb_line_remove",
        &[ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    (
        "fb_line_wait",
        &[ValType::I32, ValType::I32, ValType::I32],
        &[],
    ),
    ("fb_line_wake", &[ValType::I32], &[]),
    (
        "fb_entry_new",
        &[ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    (
        "fb_sem_check",
        &[ValType::I32, ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    ("fb_sem_serve", &[ValType::I32], &[]),
    (
        "fb_raise_count",
        &[ValType::I32, ValType::I32, ValType::I32, ValType::I32],
        &[],
    ),
];

pub(in crate::emit::runtime) fn locals(name: &str) -> Vec<(u32, ValType)> {
    match name {
        "fb_semaphore" => i32s(1),
        "fb_line_push" => i32s(1),
        "fb_line_shift" => i32s(2),
        "fb_line_remove" => i32s(3),
        "fb_line_wait" => i32s(2),
        "fb_entry_new" => i32s(1),
        "fb_sem_serve" => i32s(3),
        "fb_raise_count" => i32s(3),
        _ => Vec::new(),
    }
}

pub(in crate::emit::runtime) fn emit(
    b: &mut Builder<'_>,
    name: &str,
    ins: &mut InstructionSink,
) -> bool {
    match name {
        "fb_semaphore" => semaphore(b, ins),
        "fb_acquire" => acquire(b, ins),
        "fb_try_acquire" => try_acquire(b, ins),
        "fb_release" => release(b, ins),
        "fb_available" => available(b, ins),
        "fb_line_leave" => line_leave(b, ins),
        "fb_line_push" => line_push(b, ins),
        "fb_line_shift" => line_shift(b, ins),
        "fb_line_remove" => line_remove(b, ins),
        "fb_line_wait" => line_wait(b, ins),
        "fb_line_wake" => line_wake(b, ins),
        "fb_entry_new" => entry_new(b, ins),
        "fb_sem_check" => sem_check(b, ins),
        "fb_sem_serve" => sem_serve(b, ins),
        "fb_raise_count" => raise_count(b, ins),
        _ => return false,
    }
    true
}

// ---- small helpers ----

/// Pushes the address of the line at `off` of the record in local `l`.
fn line_at(ins: &mut InstructionSink, l: u32, off: u32) {
    g(ins, l);
    c(ins, off as i32);
    ins.i32_add();
}

/// Takes the wait out of the entry in local `e` into local `w`, and releases the entry.
fn take_wait(b: &mut Builder<'_>, ins: &mut InstructionSink, e: u32, w: u32) {
    ldl(ins, e, E_WAIT);
    ins.local_set(w);
    st_const(ins, e, E_WAIT, 0);
    dropv(b, ins, e);
}

// ---- lines ----

/// `fb_line_push(line, entry)`: append the entry (its reference) at the end of the line.
fn line_push(_b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const T: u32 = 2;
    st_const(ins, 1, E_NEXT, 0);
    g(ins, 0);
    ins.i32_load(mem(8, 4));
    ins.local_tee(T);
    ins.if_(BlockType::Empty);
    stl(ins, T, E_NEXT, 1);
    ins.else_();
    g(ins, 0);
    g(ins, 1);
    ins.i32_store(mem(0, 4));
    ins.end();
    g(ins, 0);
    g(ins, 1);
    ins.i32_store(mem(8, 4));
}

/// `fb_line_shift(line) -> entry`: take the first entry out of the line (its reference), or 0.
fn line_shift(_b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const E: u32 = 1;
    const N: u32 = 2;
    g(ins, 0);
    ins.i32_load(mem(0, 4));
    ins.local_tee(E);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    c(ins, 0);
    ins.return_();
    ins.end();
    ldl(ins, E, E_NEXT);
    ins.local_set(N);
    g(ins, 0);
    g(ins, N);
    ins.i32_store(mem(0, 4));
    g(ins, N);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    g(ins, 0);
    c(ins, 0);
    ins.i32_store(mem(8, 4));
    ins.end();
    st_const(ins, E, E_NEXT, 0);
    g(ins, E);
}

/// `fb_line_remove(line, w) -> i32`: take the entry of the wait out of the line and release it;
/// 0 if the wait is not in the line.
fn line_remove(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const PREV: u32 = 2;
    const E: u32 = 3;
    const N: u32 = 4;
    c(ins, 0);
    ins.local_set(PREV);
    g(ins, 0);
    ins.i32_load(mem(0, 4));
    ins.local_set(E);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    g(ins, E);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    c(ins, 0);
    ins.return_();
    ins.end();
    ldl(ins, E, E_WAIT);
    g(ins, 1);
    ins.i32_eq();
    ins.br_if(1);
    g(ins, E);
    ins.local_set(PREV);
    ldl(ins, E, E_NEXT);
    ins.local_set(E);
    ins.br(0);
    ins.end();
    ins.end();
    ldl(ins, E, E_NEXT);
    ins.local_set(N);
    g(ins, PREV);
    ins.if_(BlockType::Empty);
    stl(ins, PREV, E_NEXT, N);
    ins.else_();
    g(ins, 0);
    g(ins, N);
    ins.i32_store(mem(0, 4));
    ins.end();
    g(ins, N);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    g(ins, 0);
    g(ins, PREV);
    ins.i32_store(mem(8, 4));
    ins.end();
    st_const(ins, E, E_NEXT, 0);
    dropv(b, ins, E);
    c(ins, 1);
}

/// `fb_entry_new(w, n) -> entry`: an entry for the wait `w` (counted) waiting for `n` permits.
fn entry_new(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const E: u32 = 2;
    let desc = lp(b).entry_desc;
    c(ins, E_SLOTS);
    c(ins, desc as i32);
    call(b, ins, "alloc");
    ins.local_set(E);
    st_const(ins, E, E_NEXT, 0);
    stl(ins, E, E_WAIT, 0);
    g(ins, 0);
    call(b, ins, "dup");
    stl(ins, E, E_N, 1);
    g(ins, E);
}

/// `fb_line_wait(owner, line, n)`: suspend the current fiber at the end of the line of `owner`
/// (borrowed).
fn line_wait(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const W: u32 = 3;
    const E: u32 = 4;
    c(ins, WK_LINE);
    c(ins, 0);
    call(b, ins, "fb_wait_new");
    ins.local_set(W);
    g(ins, 0);
    call(b, ins, "dup");
    stl(ins, W, W_OWNER, 0);
    g(ins, W);
    g(ins, 2);
    call(b, ins, "fb_entry_new");
    ins.local_set(E);
    g(ins, 1);
    g(ins, E);
    call(b, ins, "fb_line_push");
    i32_const_cell(b, ins, |p| p.susp_wait);
    g(ins, W);
    ins.i32_store(mem(0, 4));
    c(ins, 1);
    ins.global_set(G_SUSPENDING);
}

/// `fb_line_wake(w)`: wake the wait of an entry taken out of a line, and release the entry's
/// reference to the wait. A wait that is no longer live is not woken.
fn line_wake(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    ldl(ins, 0, W_LIVE);
    ins.if_(BlockType::Empty);
    // The wake takes the run's reference to the wait.
    g(ins, 0);
    c(ins, 0);
    ins.i64_const(0);
    call(b, ins, "fb_wait_served");
    ins.end();
    dropv(b, ins, 0);
}

/// `fb_line_leave(w, owner, serve)`: the wait was dropped while it waited in the line of `owner`
/// (borrowed): take it out, and when `serve`, let the semaphore serve its line again.
fn line_leave(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    line_at(ins, 1, C_LINE);
    g(ins, 0);
    call(b, ins, "fb_line_remove");
    g(ins, 2);
    ins.i32_and();
    ins.if_(BlockType::Empty);
    g(ins, 1);
    call(b, ins, "fb_sem_serve");
    ins.end();
}

// ---- records ----

/// `fb_raise_count(prefix, n, middle, m)`: raise the defect `prefix` `n`, followed by `middle`
/// `m` when `middle` is not 0.
fn raise_count(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const S: u32 = 4;
    const T: u32 = 5;
    const U: u32 = 6;
    g(ins, 1);
    call(b, ins, "int_to_string");
    ins.local_set(T);
    g(ins, 0);
    g(ins, T);
    call(b, ins, "str_append");
    ins.local_set(S);
    dropv(b, ins, T);
    g(ins, 2);
    ins.if_(BlockType::Empty);
    g(ins, S);
    g(ins, 2);
    call(b, ins, "str_append");
    ins.local_set(U);
    dropv(b, ins, S);
    g(ins, 3);
    call(b, ins, "int_to_string");
    ins.local_set(T);
    g(ins, U);
    g(ins, T);
    call(b, ins, "str_append");
    ins.local_set(S);
    dropv(b, ins, U);
    dropv(b, ins, T);
    ins.end();
    g(ins, S);
    call(b, ins, "raise");
    dropv(b, ins, S);
}

/// `fb_semaphore(permits)`: the init of the built-in handler `Semaphore(permits:)`
/// (`[task.semaphore]`).
fn semaphore(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const C: u32 = 1;
    let p = lp(b);
    let (small, desc) = (p.msg_semaphore_permits, p.semaphore_desc);
    g(ins, 0);
    c(ins, 1);
    ins.i32_lt_s();
    ins.if_(BlockType::Empty);
    c(ins, small as i32);
    g(ins, 0);
    c(ins, 0);
    c(ins, 0);
    call(b, ins, "fb_raise_count");
    c(ins, 0);
    ins.return_();
    ins.end();
    c(ins, SEM_SLOTS);
    c(ins, desc as i32);
    call(b, ins, "alloc");
    ins.local_set(C);
    stl(ins, C, C_A, 0);
    stl(ins, C, C_B, 0);
    st_const(ins, C, C_LINE, 0);
    st_const(ins, C, C_LINE + 8, 0);
    g(ins, C);
}

// ---- Semaphore ----

/// `fb_sem_check(s, n, try) -> i32`: raise the defect of a Semaphore asked for a bad number of
/// permits by `Permits` (`try` 0) or `TryPermits` (1); 1 if it did.
fn sem_check(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    let p = lp(b);
    let (needs, asked, of) = (p.msg_needs, p.msg_asked, p.msg_permits_of);
    g(ins, 1);
    c(ins, 1);
    ins.i32_lt_s();
    ins.if_(BlockType::Empty);
    c(ins, needs[1] as i32);
    c(ins, needs[0] as i32);
    g(ins, 2);
    ins.select();
    g(ins, 1);
    c(ins, 0);
    c(ins, 0);
    call(b, ins, "fb_raise_count");
    c(ins, 1);
    ins.return_();
    ins.end();
    g(ins, 1);
    ldl(ins, 0, C_A);
    ins.i32_gt_s();
    ins.if_(BlockType::Empty);
    c(ins, asked[1] as i32);
    c(ins, asked[0] as i32);
    g(ins, 2);
    ins.select();
    g(ins, 1);
    c(ins, of as i32);
    ldl(ins, 0, C_A);
    call(b, ins, "fb_raise_count");
    c(ins, 1);
    ins.return_();
    ins.end();
    c(ins, 0);
}

/// `fb_sem_serve(s)`: give permits to the fibers at the front of the line while enough are free
/// for the first. The semaphore is held meanwhile, since a woken wait drops its reference to it.
fn sem_serve(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const E: u32 = 1;
    const W: u32 = 2;
    g(ins, 0);
    call(b, ins, "dup");
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ldl(ins, 0, C_LINE);
    ins.local_tee(E);
    ins.i32_eqz();
    ins.br_if(1);
    ldl(ins, E, E_N);
    ldl(ins, 0, C_B);
    ins.i32_gt_s();
    ins.br_if(1);
    line_at(ins, 0, C_LINE);
    call(b, ins, "fb_line_shift");
    ins.local_set(E);
    g(ins, 0);
    ldl(ins, 0, C_B);
    ldl(ins, E, E_N);
    ins.i32_sub();
    ins.i32_store(mem(C_B, 4));
    take_wait(b, ins, E, W);
    g(ins, W);
    call(b, ins, "fb_line_wake");
    ins.br(0);
    ins.end();
    ins.end();
    dropv(b, ins, 0);
}

/// `fb_acquire(s, n)`: the init of the handler member `Permits` (`[task.semaphore]`). Waits until `n` permits
/// are free and no fiber is ahead in the line.
fn acquire(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    call(b, ins, "fb_interrupt_here");
    ins.if_(BlockType::Empty);
    ins.return_();
    ins.end();
    g(ins, 0);
    g(ins, 1);
    c(ins, 0);
    call(b, ins, "fb_sem_check");
    ins.if_(BlockType::Empty);
    ins.return_();
    ins.end();
    ldl(ins, 0, C_LINE);
    ins.i32_eqz();
    ldl(ins, 0, C_B);
    g(ins, 1);
    ins.i32_ge_s();
    ins.i32_and();
    ins.if_(BlockType::Empty);
    sub_slot_local(ins, 0, C_B, 1);
    ins.return_();
    ins.end();
    g(ins, 0);
    line_at(ins, 0, C_LINE);
    g(ins, 1);
    call(b, ins, "fb_line_wait");
}

/// Subtracts local `n` from the i32 slot `off` of the record in local `l`.
fn sub_slot_local(ins: &mut InstructionSink, l: u32, off: u32, n: u32) {
    g(ins, l);
    ldl(ins, l, off);
    g(ins, n);
    ins.i32_sub();
    ins.i32_store(mem(off, 4));
}

/// `fb_try_acquire(s, n) -> Bool`: the init of the handler member `TryPermits` takes the permits
/// only if no fiber waits and enough are free (`[task.semaphore]`).
fn try_acquire(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    g(ins, 0);
    g(ins, 1);
    c(ins, 1);
    call(b, ins, "fb_sem_check");
    ins.if_(BlockType::Empty);
    c(ins, 0);
    ins.return_();
    ins.end();
    ldl(ins, 0, C_LINE);
    ldl(ins, 0, C_B);
    g(ins, 1);
    ins.i32_lt_s();
    ins.i32_or();
    ins.if_(BlockType::Empty);
    c(ins, 0);
    ins.return_();
    ins.end();
    sub_slot_local(ins, 0, C_B, 1);
    c(ins, 1);
}

/// `fb_release(s, n)`: the release of the handler members `Permits` and `TryPermits`.
fn release(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    g(ins, 0);
    ldl(ins, 0, C_B);
    g(ins, 1);
    ins.i32_add();
    ins.i32_store(mem(C_B, 4));
    g(ins, 0);
    call(b, ins, "fb_sem_serve");
}

/// `fb_available(s) -> Int`: `available()` of a Semaphore.
fn available(_: &mut Builder<'_>, ins: &mut InstructionSink) {
    ldl(ins, 0, C_B);
}
