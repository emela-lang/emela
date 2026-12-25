//! Waits: what a fiber is parked on, the targets it watches and its wakeup.

use super::*;

// ---- waits ----

/// `fb_wait_new(kind, repr) -> Ref`: a new wait, not yet registered or suspended.
pub(super) fn wait_new(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const W: u32 = 2;
    let desc = plan(b).waiter_desc;
    c(ins, W_SLOTS);
    c(ins, desc as i32);
    call(b, ins, "alloc");
    ins.local_set(W);
    for off in [
        W_CHAIN, W_FIBER, W_TARGET, W_PREV, W_NEXT, W_LIVE, W_END, W_FLAGS, W_SEQ, W_HPREV,
        W_HNEXT, W_TPREV, W_TNEXT, W_OWNER,
    ] {
        st_const(ins, W, off, 0);
    }
    stl(ins, W, W_KIND, 0);
    stl(ins, W, W_VERB, 0);
    stl(ins, W, W_REPR, 1);
    ins.local_get(W);
    ins.i64_const(0);
    ins.i64_store(mem(W_AT, 8));
    g(ins, W);
}

/// `fb_watch_add(target, w)`: add a wait to a fiber's list of waiters.
pub(super) fn watch_add(_b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const T: u32 = 2;
    const TAILV: u32 = 5;
    g(ins, 0);
    ins.local_set(T);
    stl(ins, 1, W_TARGET, 0);
    ldl(ins, T, F_WTAIL);
    ins.local_set(TAILV);
    stl(ins, 1, W_TPREV, TAILV);
    st_const(ins, 1, W_TNEXT, 0);
    g(ins, TAILV);
    ins.if_(BlockType::Empty);
    stl(ins, TAILV, W_TNEXT, 1);
    ins.else_();
    stl(ins, T, F_WHEAD, 1);
    ins.end();
    stl(ins, T, F_WTAIL, 1);
    ldl(ins, 1, W_FLAGS);
    c(ins, WF_TARGET);
    ins.i32_or();
    ins.local_set(2);
    stl(ins, 1, W_FLAGS, 2);
}

/// `fb_watch_remove(w)`: take a wait out of its target's list.
pub(super) fn watch_remove(_b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const T: u32 = 2;
    const PREV: u32 = 5;
    const NEXT: u32 = 6;
    ldl(ins, 0, W_FLAGS);
    c(ins, WF_TARGET);
    ins.i32_and();
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.return_();
    ins.end();
    ldl(ins, 0, W_TARGET);
    ins.local_set(T);
    ldl(ins, 0, W_TPREV);
    ins.local_set(PREV);
    ldl(ins, 0, W_TNEXT);
    ins.local_set(NEXT);
    g(ins, PREV);
    ins.if_(BlockType::Empty);
    stl(ins, PREV, W_TNEXT, NEXT);
    ins.else_();
    stl(ins, T, F_WHEAD, NEXT);
    ins.end();
    g(ins, NEXT);
    ins.if_(BlockType::Empty);
    stl(ins, NEXT, W_TPREV, PREV);
    ins.else_();
    stl(ins, T, F_WTAIL, PREV);
    ins.end();
    ldl(ins, 0, W_FLAGS);
    c(ins, -1 - WF_TARGET);
    ins.i32_and();
    ins.local_set(2);
    stl(ins, 0, W_FLAGS, 2);
    st_const(ins, 0, W_TARGET, 0);
    st_const(ins, 0, W_TPREV, 0);
    st_const(ins, 0, W_TNEXT, 0);
}

/// `fb_unlink_wait(w)`: take a wait out of every list it is in and forget the links to it.
pub(super) fn unlink_wait(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const F: u32 = 2;
    const P: u32 = 3;
    const PREV: u32 = 4;
    const NEXT: u32 = 5;
    ldl(ins, 0, W_FLAGS);
    c(ins, WF_TARGET);
    ins.i32_and();
    ins.if_(BlockType::Empty);
    g(ins, 0);
    call(b, ins, "fb_watch_remove");
    ins.end();
    // The run's list, then the sleepers' list: both use their own pair of links.
    ldl(ins, 0, W_FLAGS);
    c(ins, WF_ROOT);
    ins.i32_and();
    ins.if_(BlockType::Empty);
    ldl(ins, 0, W_PREV);
    ins.local_set(PREV);
    ldl(ins, 0, W_NEXT);
    ins.local_set(NEXT);
    g(ins, PREV);
    ins.if_(BlockType::Empty);
    stl(ins, PREV, W_NEXT, NEXT);
    ins.else_();
    c(ins, cell(b, |p| p.whead) as i32);
    g(ins, NEXT);
    ins.i32_store(mem(0, 4));
    ins.end();
    g(ins, NEXT);
    ins.if_(BlockType::Empty);
    stl(ins, NEXT, W_PREV, PREV);
    ins.else_();
    c(ins, cell(b, |p| p.wtail) as i32);
    g(ins, PREV);
    ins.i32_store(mem(0, 4));
    ins.end();
    ldl(ins, 0, W_FLAGS);
    c(ins, -1 - WF_ROOT);
    ins.i32_and();
    ins.local_set(P);
    stl(ins, 0, W_FLAGS, P);
    c(ins, cell(b, |p| p.live_waits) as i32);
    c(ins, cell(b, |p| p.live_waits) as i32);
    ins.i32_load(mem(0, 4));
    c(ins, 1);
    ins.i32_sub();
    ins.i32_store(mem(0, 4));
    ins.end();
    for (flag, head, tail) in [
        (WF_HOST, cell(b, |p| p.host_head), cell(b, |p| p.host_tail)),
        (WF_TEST, cell(b, |p| p.test_head), cell(b, |p| p.test_tail)),
    ] {
        ldl(ins, 0, W_FLAGS);
        c(ins, flag);
        ins.i32_and();
        ins.if_(BlockType::Empty);
        ldl(ins, 0, W_HPREV);
        ins.local_set(PREV);
        ldl(ins, 0, W_HNEXT);
        ins.local_set(NEXT);
        g(ins, PREV);
        ins.if_(BlockType::Empty);
        stl(ins, PREV, W_HNEXT, NEXT);
        ins.else_();
        c(ins, head as i32);
        g(ins, NEXT);
        ins.i32_store(mem(0, 4));
        ins.end();
        g(ins, NEXT);
        ins.if_(BlockType::Empty);
        stl(ins, NEXT, W_HPREV, PREV);
        ins.else_();
        c(ins, tail as i32);
        g(ins, PREV);
        ins.i32_store(mem(0, 4));
        ins.end();
        ldl(ins, 0, W_FLAGS);
        c(ins, -1 - flag);
        ins.i32_and();
        ins.local_set(P);
        stl(ins, 0, W_FLAGS, P);
        ins.end();
    }
    st_const(ins, 0, W_LIVE, 0);
    // The fiber parked on it.
    ldl(ins, 0, W_FIBER);
    ins.local_set(F);
    g(ins, F);
    ins.if_(BlockType::Empty);
    ldl(ins, F, F_WAITER);
    g(ins, 0);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    st_const(ins, F, F_WAITER, 0);
    ins.end();
    ins.end();
    // The owner of a line: a woken wait was taken out of the line by whoever served
    // it (`fb_drop_wait` takes the owner before it gets here, to leave the line).
    ldl(ins, 0, W_OWNER);
    ins.local_set(P);
    g(ins, P);
    ins.if_(BlockType::Empty);
    st_const(ins, 0, W_OWNER, 0);
    g(ins, P);
    call(b, ins, "drop");
    ins.end();
    let _ = F;
}

/// `fb_drop_wait(w)`: a waiting continuation is abandoned (the run stalled, or its fiber is
/// interrupted) (`em_drop_wait` of the C runtime).
pub(super) fn drop_wait(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const OWNER: u32 = 1;
    ldl(ins, 0, W_LIVE);
    ins.if_(BlockType::Empty);
    ins.else_();
    ins.return_();
    ins.end();
    st_const(ins, 0, W_LIVE, 0);
    ldl(ins, 0, W_OWNER);
    ins.local_set(OWNER);
    st_const(ins, 0, W_OWNER, 0);
    g(ins, 0);
    call(b, ins, "fb_unlink_wait");
    // A fiber interrupted while it waits in a line leaves the line now (`wait.onDrop`; the C
    // runtime's `w->leave`).
    leave_line(b, ins, 0, OWNER, true);
    if has_lines(b) {
        dropv(b, ins, OWNER);
    }
}

/// Whether a wait of the program can have a `W_OWNER`.
pub(super) fn has_lines(b: &Builder<'_>) -> bool {
    plan(b).line.used || kernel::used(b)
}

/// Takes the wait in local `w` out of the line it is in, if any. `owner` is its `W_OWNER`
/// (borrowed). With `serve`, a semaphore serves its line again.
pub(super) fn leave_line(
    b: &mut Builder<'_>,
    ins: &mut InstructionSink,
    w: u32,
    owner: u32,
    serve: bool,
) {
    for (used, kind) in [(plan(b).line.used, WK_LINE), (kernel::used(b), WK_KERNEL)] {
        if !used {
            continue;
        }
        g(ins, owner);
        c(ins, 0);
        ins.i32_ne();
        ldl(ins, w, W_KIND);
        c(ins, kind);
        ins.i32_eq();
        ins.i32_and();
        ins.if_(BlockType::Empty);
        if kind == WK_LINE {
            g(ins, w);
            g(ins, owner);
            c(ins, i32::from(serve));
            call(b, ins, "fb_line_leave");
        } else {
            g(ins, owner);
            call(b, ins, "fb_kernel_leave");
        }
        ins.end();
    }
}

/// `fb_wait_chain(w) -> Ref`: take the suspended continuation out of the wait.
pub(super) fn wait_chain(_b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const C: u32 = 1;
    ldl(ins, 0, W_CHAIN);
    ins.local_set(C);
    st_const(ins, 0, W_CHAIN, 0);
    g(ins, C);
}

/// `fb_wait_wake(w, mode, word)`: continue the wait with the input. The wait is consumed.
///
/// It resumes as a queued job (the C runtime's `em_cont`).
///
/// `fb_wait_served(w, mode, word)` is the same for a fiber given what it waited for in a line
/// (`served`): its queued job is a `JK_SERVED`, which does not deliver a pending interruption
/// (the C runtime's `em_cont_served`).
pub(super) fn wait_wake(b: &mut Builder<'_>, ins: &mut InstructionSink, served: bool) {
    const F: u32 = 3;
    const CHAIN: u32 = 4;
    const END: u32 = 5;
    const LIVE: u32 = 6;
    // A value that is unused (a second wakeup, an interruption of a finished fiber) is released.
    ldl(ins, 0, W_LIVE);
    ins.local_set(LIVE);
    g(ins, LIVE);
    ins.if_(BlockType::Empty);
    ins.else_();
    // Drop the input when the wait was already woken or unwound.
    g(ins, 1);
    ins.i32_eqz();
    ldl(ins, 0, W_REPR);
    c(ins, R_REF);
    ins.i32_eq();
    ins.i32_and();
    ins.if_(BlockType::Empty);
    ins.local_get(2);
    ins.i32_wrap_i64();
    call(b, ins, "drop");
    ins.end();
    // The caller still owns this wait: the wake consumes it even when it was already dead.
    dropv(b, ins, 0);
    ins.return_();
    ins.end();
    ldl(ins, 0, W_FIBER);
    ins.local_set(F);
    g(ins, F);
    ins.if_(BlockType::Empty);
    ins.else_();
    // A live wait always names its fiber, so this is defensive; consume the wake like the dead
    // case so the caller's reference is not leaked.
    g(ins, 1);
    ins.i32_eqz();
    ldl(ins, 0, W_REPR);
    c(ins, R_REF);
    ins.i32_eq();
    ins.i32_and();
    ins.if_(BlockType::Empty);
    ins.local_get(2);
    ins.i32_wrap_i64();
    call(b, ins, "drop");
    ins.end();
    dropv(b, ins, 0);
    ins.return_();
    ins.end();
    g(ins, F);
    call(b, ins, "dup");
    ldl(ins, 0, W_CHAIN);
    ins.local_set(CHAIN);
    st_const(ins, 0, W_CHAIN, 0);
    ldl(ins, 0, W_END);
    ins.local_set(END);
    g(ins, 0);
    call(b, ins, "fb_unlink_wait");
    dropv(b, ins, 0);
    g(ins, CHAIN);
    ins.if_(BlockType::Empty);
    ins.else_();
    dropv(b, ins, F);
    g(ins, 1);
    ins.if_(BlockType::Empty);
    ins.local_get(2);
    ins.i32_wrap_i64();
    ins.drop();
    ins.end();
    ins.return_();
    ins.end();
    c(ins, if served { JK_SERVED } else { JK_RESUME });
    g(ins, F);
    g(ins, CHAIN);
    g(ins, END);
    g(ins, 1);
    ins.local_get(2);
    ldl(ins, 0, W_REPR);
    call(b, ins, "fb_queue_push");
}
