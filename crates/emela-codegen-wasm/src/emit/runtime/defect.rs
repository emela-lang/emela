//! Defects.
//!
//! A defect is a String. Its `aux` word holds what travels with it through `defect_take`, a note
//! and `defect_resume`: bit 0 marks a const's self-reference defect (spec 5.6), and the bits above
//! it are the address of the location of a failed assert (`raise_at`, spec 13.2), a static String,
//! whose address is a multiple of 8.

use super::*;

pub(super) const FUNCS: &[Sig] = &[
    ("raise", &[ValType::I32], &[]),
    ("raise_at", &[ValType::I32, ValType::I32], &[]),
    ("defect_take", &[], &[ValType::I32]),
    ("defect_resume", &[ValType::I32], &[]),
    ("release_failed", &[ValType::I32, ValType::I32], &[]),
];

pub(super) fn locals(name: &str) -> Vec<(u32, ValType)> {
    match name {
        "raise" => i32s(2),
        "raise_at" => i32s(1),
        "defect_take" => i32s(1),
        "defect_resume" => i32s(2),
        _ => Vec::new(),
    }
}

pub(super) fn emit(b: &mut Builder, name: &str, ins: &mut InstructionSink) -> bool {
    match name {
        "raise" => raise(b, ins),
        "raise_at" => raise_at(b, ins),
        "defect_take" => defect_take(b, ins),
        "defect_resume" => defect_resume(b, ins),
        "release_failed" => release_failed(b, ins),
        _ => return false,
    }
    true
}

// ---- defects ----

/// The static `interrupted` value of the suspend runtime, when the program has one.
///
/// The value is compared by pointer, like the C runtime's `em_is_interrupted`: the interruption
/// is not a string, so it must never take part in a defect note. A release that ends in a defect
/// while the run unwinds as interrupted replaces it (spec 14.4).
fn interrupted(b: &Builder<'_>) -> Option<u32> {
    b.sus.as_ref().map(|plan| plan.interrupted)
}

/// Emits `G_DEFECT` and a test of whether it is an interruption (a static one, or a scope's).
fn pending_interrupted(b: &mut Builder<'_>, ins: &mut InstructionSink) -> bool {
    if b.fiber_plan.is_some() {
        ins.global_get(G_DEFECT);
        let f = b.rt("fb_is_interrupted");
        ins.call(f);
        true
    } else if let Some(interrupted) = interrupted(b) {
        ins.global_get(G_DEFECT);
        ins.i32_const(interrupted as i32);
        ins.i32_eq();
        true
    } else {
        false
    }
}

/// Emits `local` and a test of whether it is an interruption.
fn local_interrupted(b: &mut Builder<'_>, ins: &mut InstructionSink, local: u32) -> bool {
    if b.fiber_plan.is_some() {
        ins.local_get(local);
        let f = b.rt("fb_is_interrupted");
        ins.call(f);
        true
    } else if let Some(interrupted) = interrupted(b) {
        ins.local_get(local);
        ins.i32_const(interrupted as i32);
        ins.i32_eq();
        true
    } else {
        false
    }
}

fn raise(b: &mut Builder, ins: &mut InstructionSink) {
    const FIRST: u32 = 1;
    const NOTE: u32 = 2;
    let dup = rt(b, "dup");
    let drop = rt(b, "drop");
    let note = rt(b, "note_release");
    ins.global_get(G_DEFECT);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.local_get(0);
    ins.call(dup);
    ins.local_get(0);
    ins.global_set(G_DEFECT);
    ins.else_();
    if pending_interrupted(b, ins) {
        // Unwinding as interrupted: the new defect replaces the interruption (spec 14.4).
        ins.if_(BlockType::Empty);
        // The interruption is a counted value since `suspend` records it; release it.
        ins.global_get(G_DEFECT);
        ins.call(drop);
        ins.local_get(0);
        ins.call(dup);
        ins.local_get(0);
        ins.global_set(G_DEFECT);
        ins.return_();
        ins.end();
    }
    // A defect raised while one is already pending (spec 14.4): the first stays the result and
    // the later one becomes a note of it. `local 0` stays the caller's. The note keeps the
    // first's self-reference marker (`aux`), so replacing the slot cannot lose it.
    ins.global_get(G_DEFECT);
    ins.local_set(FIRST);
    ins.local_get(FIRST);
    ins.local_get(0);
    ins.call(note);
    ins.local_set(NOTE);
    ins.local_get(NOTE);
    ins.global_set(G_DEFECT);
    ins.local_get(FIRST);
    ins.call(drop);
    ins.end();
}

/// `(message, location) -> ()`: raises a failed assert's defect, a copy of the message whose
/// `aux` is the location, so that marking it cannot affect another use of the message.
fn raise_at(b: &mut Builder, ins: &mut InstructionSink) {
    const D: u32 = 2;
    let empty = b.string_literal(b"");
    ins.local_get(0);
    ins.i32_const(empty as i32);
    ins.call(rt(b, "str_append"));
    ins.local_set(D);
    ins.local_get(D);
    ins.local_get(1);
    ins.i32_store(mem(4, 4));
    ins.local_get(D);
    ins.call(rt(b, "raise"));
    ins.local_get(D);
    ins.call(rt(b, "drop"));
}

fn defect_take(b: &mut Builder, ins: &mut InstructionSink) {
    ins.global_get(G_DEFECT);
    ins.local_set(0);
    ins.i32_const(0);
    ins.global_set(G_DEFECT);
    // With nothing pending the result is an empty string, so `defect_resume` always gets a
    // defect to put back or to add a note to.
    ins.local_get(0);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.i64_const(0);
    ins.call(rt(b, "str_new"));
    ins.local_set(0);
    ins.end();
    ins.local_get(0);
}

fn defect_resume(b: &mut Builder, ins: &mut InstructionSink) {
    const LATER: u32 = 1;
    const NOTE: u32 = 2;
    let drop = rt(b, "drop");
    let note = rt(b, "note_release");
    ins.global_get(G_DEFECT);
    ins.local_set(LATER);
    ins.local_get(0);
    ins.global_set(G_DEFECT);
    ins.local_get(LATER);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    // Nothing was raised by the cleanup.
    ins.return_();
    ins.end();
    if local_interrupted(b, ins, 0) {
        // The pending defect was the interruption: whatever the cleanup raised replaces it
        // (spec 14.4). The interruption is a counted value and is released.
        ins.if_(BlockType::Empty);
        ins.local_get(0);
        ins.call(drop);
        ins.local_get(LATER);
        ins.global_set(G_DEFECT);
        ins.return_();
        ins.end();
    }
    if local_interrupted(b, ins, LATER) {
        // An interruption raised by the cleanup is no note of the first (spec 14.4), and is
        // released.
        ins.if_(BlockType::Empty);
        ins.local_get(LATER);
        ins.call(drop);
        ins.return_();
        ins.end();
    }
    // A defect raised while the first unwound (spec 14.4): the first (`local 0`) stays the
    // result, and the later one is appended to its message as a note. The note keeps the first's
    // self-reference marker (`aux`).
    ins.local_get(0);
    ins.local_get(LATER);
    ins.call(note);
    ins.local_set(NOTE);
    ins.local_get(NOTE);
    ins.global_set(G_DEFECT);
    ins.local_get(0);
    ins.call(drop);
    ins.local_get(LATER);
    ins.call(drop);
}

/// `(thrown, name) -> ()`: the release of handler `name` raised the pending defect while `thrown`
/// unwound.
fn release_failed(b: &mut Builder, ins: &mut InstructionSink) {
    let dup = rt(b, "dup");
    let drop = rt(b, "drop");
    // Remember the name for the note of a release that fails while another defect unwinds.
    ins.local_get(1);
    ins.call(dup);
    ins.global_get(G_LAST_RETIRED);
    ins.call(drop);
    ins.local_get(1);
    ins.global_set(G_LAST_RETIRED);
    ins.local_get(0);
    ins.call(rt(b, "defect_resume"));
}
