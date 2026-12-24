//! Frames and in-place unwinding.
//!
//! The continuation scheduler, the fibers and the waits live in [`super`]; this module
//! holds what a captured frame needs (spec 8.4, 8.7, 14.5):
//!
//! - A frame is a heap object: the resume trampoline's table index, the resume point, the next
//!   frame and the saved variables. The frames of a captured continuation are a singly linked
//!   list, innermost first.
//! - The whole continuation and the fibers are run by `runtime::fiber`.
//!
//! All of the statics are allocated by `emit::suspend::prepare`; the module runs on one thread.

use super::*;

pub(in crate::emit::runtime) const FUNCS: &[Sig] = &[
    (
        "frame_new",
        &[ValType::I32, ValType::I32, ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    ("frame_push", &[ValType::I32], &[]),
    ("frame_take", &[ValType::I32], &[ValType::I32]),
    ("interrupted", &[], &[ValType::I32]),
    ("sync_enter", &[], &[]),
    ("sync_leave", &[], &[]),
    ("unwind_sync", &[ValType::I32], &[]),
];

pub(in crate::emit::runtime) fn locals(name: &str) -> Vec<(u32, ValType)> {
    match name {
        "frame_new" => i32s(1),
        "frame_push" => i32s(1),
        "frame_take" => i32s(2),
        "sync_leave" => i32s(3),
        "unwind_sync" => i32s(6),
        _ => Vec::new(),
    }
}

/// A frame's slots.
const F_RESUME: u32 = HDR;
pub(super) const F_STATE: u32 = HDR + 8;
pub(super) const F_NEXT: u32 = HDR + 16;

pub(in crate::emit::runtime) fn emit(
    b: &mut Builder<'_>,
    name: &str,
    ins: &mut InstructionSink,
) -> bool {
    match name {
        "frame_new" => frame_new(b, ins),
        "frame_push" => frame_push(b, ins),
        "frame_take" => frame_take(b, ins),
        "interrupted" => interrupted(b, ins),
        "sync_enter" => sync_enter(b, ins),
        "sync_leave" => sync_leave(b, ins),
        "unwind_sync" => unwind_sync(b, ins),
        _ => return false,
    }
    true
}

pub(super) fn cell(b: &Builder<'_>, f: impl Fn(&super::super::super::suspend::Plan) -> u32) -> u32 {
    f(b.sus.as_ref().expect("the suspend runtime"))
}

fn susp_wait_cell(b: &Builder<'_>) -> u32 {
    super::plan(b).susp_wait
}

// ---- frames ----

fn frame_new(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const P: u32 = 4;
    let alloc = b.rt("alloc");
    ins.local_get(3);
    ins.i32_const(3);
    ins.i32_add();
    ins.local_get(0);
    ins.call(alloc);
    ins.local_tee(P);
    ins.local_get(1);
    ins.i32_store(mem(F_RESUME, 4));
    ins.local_get(P);
    ins.local_get(2);
    ins.i32_store(mem(F_STATE, 4));
    ins.local_get(P);
    ins.i32_const(0);
    ins.i32_store(mem(F_NEXT, 4));
    ins.local_get(P);
}

fn frame_push(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    let head = cell(b, |p| p.chain_head);
    let tail = cell(b, |p| p.chain_tail);
    ins.i32_const(tail as i32);
    ins.i32_load(mem(0, 4));
    ins.local_tee(1);
    ins.if_(BlockType::Empty);
    ins.local_get(1);
    ins.local_get(0);
    ins.i32_store(mem(F_NEXT, 4));
    ins.else_();
    ins.i32_const(head as i32);
    ins.local_get(0);
    ins.i32_store(mem(0, 4));
    ins.end();
    ins.i32_const(tail as i32);
    ins.local_get(0);
    ins.i32_store(mem(0, 4));
}

fn frame_take(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    let head = cell(b, |p| p.chain_head);
    let tail = cell(b, |p| p.chain_tail);
    ins.i32_const(tail as i32);
    ins.i32_load(mem(0, 4));
    ins.local_tee(2);
    ins.if_(BlockType::Empty);
    ins.local_get(2);
    ins.local_get(0);
    ins.i32_store(mem(F_NEXT, 4));
    ins.i32_const(head as i32);
    ins.i32_load(mem(0, 4));
    ins.local_set(1);
    ins.else_();
    ins.local_get(0);
    ins.local_set(1);
    ins.end();
    ins.i32_const(0);
    ins.global_set(G_SUSPENDING);
    ins.i32_const(head as i32);
    ins.i32_const(0);
    ins.i32_store(mem(0, 4));
    ins.i32_const(tail as i32);
    ins.i32_const(0);
    ins.i32_store(mem(0, 4));
    ins.local_get(1);
}

fn interrupted(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    let value = cell(b, |p| p.interrupted);
    ins.i32_const(value as i32);
}

// ---- calls of suspending code from non-suspending functions (spec 8.7) ----

fn sync_enter(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    let depth = cell(b, |p| p.sync_depth);
    ins.i32_const(depth as i32);
    ins.i32_const(depth as i32);
    ins.i32_load(mem(0, 4));
    ins.i32_const(1);
    ins.i32_add();
    ins.i32_store(mem(0, 4));
}

fn sync_leave(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const CHAIN: u32 = 1;
    const W: u32 = 2;
    let depth = cell(b, |p| p.sync_depth);
    let susp_wait = susp_wait_cell(b);
    ins.i32_const(depth as i32);
    ins.i32_const(depth as i32);
    ins.i32_load(mem(0, 4));
    ins.i32_const(1);
    ins.i32_sub();
    ins.i32_store(mem(0, 4));
    ins.global_get(G_SUSPENDING);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.return_();
    ins.end();
    // A request that was never attached (it was made in this region): drop it.
    ins.i32_const(susp_wait as i32);
    ins.i32_load(mem(0, 4));
    ins.local_tee(W);
    ins.if_(BlockType::Empty);
    ins.i32_const(susp_wait as i32);
    ins.i32_const(0);
    ins.i32_store(mem(0, 4));
    ins.local_get(W);
    let unlink = b.rt("fb_unlink_wait");
    ins.call(unlink);
    let drop = b.rt("drop");
    ins.local_get(W);
    ins.call(drop);
    ins.end();
    ins.i32_const(0);
    let take = b.rt("frame_take");
    ins.call(take);
    ins.local_set(CHAIN);
    // The continuation is never resumed: unwind it as interrupted at once (spec 14.5). The
    // operations made in this region are unwound first, from the inside out.
    let unwind = b.rt("unwind_sync");
    ins.local_get(CHAIN);
    ins.call(unwind);
    let drain = b.rt("fb_drain");
    ins.call(drain);
    // A failure while unwinding is cut short by the interruption; a defect stays the result.
    ins.global_get(G_FAILURE);
    ins.if_(BlockType::Empty);
    ins.global_get(G_FAILURE);
    let drop = b.rt("drop");
    ins.call(drop);
    ins.i32_const(0);
    ins.global_set(G_FAILURE);
    ins.end();
    ins.global_get(G_DEFECT);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    let interrupted = b.rt("interrupted");
    ins.call(interrupted);
    ins.global_set(G_DEFECT);
    ins.end();
}

// ---- unwinding a sync region ----

/// `unwind_sync(extra)`: queue the continuations of the current fiber that wait inside a
/// non-suspending function, and the caller chain `extra`, to be resumed with an interruption
/// (spec 8.7, 14.5). Their releases run; the input they end with is the call's defect.
fn unwind_sync(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const F: u32 = 4;
    let cur = super::plan(b).cur_fiber;
    let dup = b.rt("dup");
    let push = b.rt("fb_queue_push");
    // The captured frames of this region are never resumed: unwind them in place as interrupted.
    ins.local_get(0);
    ins.if_(BlockType::Empty);
    ins.i32_const(cur as i32);
    ins.i32_load(mem(0, 4));
    ins.local_set(F);
    ins.i32_const(super::JK_INTERRUPT);
    ins.local_get(F);
    ins.call(dup);
    ins.local_get(F);
    ins.local_get(0);
    ins.i32_const(super::WE_SYNC);
    ins.i32_const(0);
    ins.i64_const(0);
    ins.i32_const(0);
    ins.call(push);
    ins.end();
}
