//! What the runtime written in Emela needs of the scheduler (`Rootstock.Kernel`): a wait that it
//! holds as a `Waiter` (`fb_wait_new` with `WK_KERNEL`), and waking it.
//!
//! The wait keeps the function `leave` in `W_LEAVE` while the fiber is stopped. It is called when
//! the wait is given up (`fb_drop_wait`, and the end of the run), and forgotten when the wait is
//! woken, which breaks the cycle through the line that holds the waiter.

use super::*;
use super::{W_LEAVE, W_LIVE, c, call, g, has_op, i32_const_cell, ldl, stl};

/// Whether the program has operations of `Rootstock.Kernel`.
pub(crate) fn used(b: &Builder<'_>) -> bool {
    super::super::super::suspend::used(b)
        && has_op(b, |op| {
            matches!(op, FiberOp::Waiter | FiberOp::Wait | FiberOp::Wake)
        })
}

pub(in crate::emit::runtime) const FUNCS: &[Sig] = &[
    ("fb_kernel_wait", &[ValType::I32, ValType::I32], &[]),
    ("fb_kernel_wake", &[ValType::I32], &[]),
    ("fb_kernel_leave", &[ValType::I32], &[]),
];

pub(in crate::emit::runtime) fn locals(name: &str) -> Vec<(u32, ValType)> {
    match name {
        "fb_kernel_leave" => i32s(SAVED.len() as u32),
        _ => Vec::new(),
    }
}

pub(in crate::emit::runtime) fn emit(
    b: &mut Builder<'_>,
    name: &str,
    ins: &mut InstructionSink,
) -> bool {
    match name {
        "fb_kernel_wait" => wait(b, ins),
        "fb_kernel_wake" => wake(b, ins),
        "fb_kernel_leave" => leave(b, ins),
        _ => return false,
    }
    true
}

/// `fb_kernel_wait(w, leave)`: suspend the current fiber with the wait `w` (both borrowed).
fn wait(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    g(ins, 1);
    call(b, ins, "dup");
    stl(ins, 0, W_LEAVE, 1);
    // The run's reference.
    g(ins, 0);
    call(b, ins, "dup");
    i32_const_cell(b, ins, |p| p.susp_wait);
    g(ins, 0);
    ins.i32_store(mem(0, 4));
    c(ins, 1);
    ins.global_set(G_SUSPENDING);
}

/// `fb_kernel_wake(w)`: wake the fiber (`w` is borrowed; the wake takes the run's reference).
fn wake(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    ldl(ins, 0, W_LIVE);
    ins.if_(BlockType::Empty);
    g(ins, 0);
    c(ins, 0);
    ins.i64_const(0);
    call(b, ins, "fb_wait_served");
    ins.end();
}

/// What the generated code looks at after a call.
const SAVED: [u32; 3] = [G_FAILURE, G_DEFECT, G_SUSPENDING];

/// `fb_kernel_leave(leave)`: call the function (borrowed). This happens in the middle of the
/// scheduler, so what is pending there is put aside.
fn leave(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    for (i, global) in SAVED.into_iter().enumerate() {
        ins.global_get(global);
        ins.local_set(1 + i as u32);
        c(ins, 0);
        ins.global_set(global);
    }
    g(ins, 0);
    call(b, ins, "fb_call_void");
    ins.drop();
    for (i, global) in SAVED.into_iter().enumerate() {
        g(ins, 1 + i as u32);
        ins.global_set(global);
    }
}
