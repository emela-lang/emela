//! Defects.
//!
//! The pending defect is an object of two slots, its message (a String) and what the scheduler notes
//! about it (`Kernel.marks`), or 0. Its `aux` word holds what else is known: bit 0 marks a const's
//! self-reference defect (spec 5.6), and the bits above it are the address of the location of a failed
//! assert (`raise_at`, spec 13.2), a static String, whose address is a multiple of 8. It is one object
//! from where it is raised until the program ends with it, so a note is seen wherever it goes.
//!
//! Code unwound by an interruption (11.4, 14.5) has a pending object of another descriptor, without a
//! message.

use super::kernel::{alloc, call, call_on, load, scheduled, store, store_zero};
use super::*;

pub(super) const FUNCS: &[Sig] = &[
    ("raise", &[ValType::I32], &[]),
    ("raise_at", &[ValType::I32, ValType::I32], &[]),
    ("defect_take", &[], &[ValType::I32]),
    ("throw", &[ValType::I32], &[]),
    ("defect_new", &[ValType::I32, ValType::I32], &[ValType::I32]),
    ("defect_copy", &[ValType::I32], &[ValType::I32]),
    (
        "defect_extend",
        &[ValType::I32, ValType::I32, ValType::I32],
        &[],
    ),
    ("interrupted_new", &[], &[ValType::I32]),
    ("is_interrupted", &[ValType::I32], &[ValType::I32]),
    ("release_failed", &[ValType::I32, ValType::I32], &[]),
];

pub(super) fn locals(name: &str) -> Vec<(u32, ValType)> {
    match name {
        "defect_take" => i32s(1),
        "defect_new" => i32s(1),
        "defect_extend" => i32s(2),
        "interrupted_new" => i32s(1),
        "release_failed" => i32s(3),
        _ => Vec::new(),
    }
}

pub(super) fn emit(b: &mut Builder, name: &str, ins: &mut InstructionSink) -> bool {
    match name {
        "raise" => {
            call_on(b, ins, "dup", 0);
            ins.local_get(0);
            ins.i32_const(0);
            call(b, ins, "defect_new");
            call(b, ins, "throw");
        }
        "raise_at" => {
            call_on(b, ins, "dup", 0);
            ins.local_get(0);
            call_on(b, ins, "defect_new", 1);
            call(b, ins, "throw");
        }
        "defect_take" => defect_take(b, ins),
        "throw" => throw(b, ins),
        "defect_new" => defect_new(b, ins),
        "defect_copy" => {
            load(ins, 0, DEFECT_MESSAGE);
            call(b, ins, "dup");
            load(ins, 0, DEFECT_MESSAGE);
            load(ins, 0, AUX);
            call(b, ins, "defect_new");
        }
        "defect_extend" => defect_extend(b, ins),
        "interrupted_new" => {
            const D: u32 = 0;
            let desc = interrupted_desc(b);
            alloc(b, ins, desc, 2);
            ins.local_set(D);
            store_zero(ins, D, AUX);
            store_zero(ins, D, DEFECT_MESSAGE);
            store_zero(ins, D, DEFECT_MARKS);
            ins.local_get(D);
        }
        "is_interrupted" => {
            let desc = interrupted_desc(b);
            ins.local_get(0);
            ins.if_(BlockType::Result(ValType::I32));
            load(ins, 0, 8);
            ins.i32_const(desc as i32);
            ins.i32_eq();
            ins.else_();
            ins.i32_const(0);
            ins.end();
        }
        "release_failed" => release_failed(b, ins),
        _ => return false,
    }
    true
}

/// The slots of a defect.
pub(super) const DEFECT_MESSAGE: u32 = HDR;
pub(super) const DEFECT_MARKS: u32 = HDR + 8;

fn interrupted_desc(b: &mut Builder) -> u32 {
    b.runtime_desc("interrupted", &[true, true])
}

/// `throw(d)`: makes the defect or the interruption `d`, taken, the pending one. None is pending: a
/// cleanup runs without one.
fn throw(b: &mut Builder, ins: &mut InstructionSink) {
    ins.global_get(G_DEFECT);
    call(b, ins, "drop");
    ins.local_get(0);
    ins.global_set(G_DEFECT);
}

/// `defect_new(message, aux) -> defect`: takes the message.
fn defect_new(b: &mut Builder, ins: &mut InstructionSink) {
    const D: u32 = 2;
    let desc = b.runtime_desc("defect", &[true, true]);
    alloc(b, ins, desc, 2);
    ins.local_set(D);
    store(ins, D, AUX, 1);
    store(ins, D, DEFECT_MESSAGE, 0);
    store_zero(ins, D, DEFECT_MARKS);
    ins.local_get(D);
}

/// `defect_extend(d, middle, rest)`: adds `middle` and `rest` to the message.
fn defect_extend(b: &mut Builder, ins: &mut InstructionSink) {
    const OLD: u32 = 3;
    const LINE: u32 = 4;
    load(ins, 0, DEFECT_MESSAGE);
    ins.local_tee(OLD);
    call_on(b, ins, "str_append", 1);
    ins.local_set(LINE);
    ins.local_get(0);
    ins.local_get(LINE);
    call_on(b, ins, "str_append", 2);
    ins.i32_store(mem(DEFECT_MESSAGE, 4));
    call_on(b, ins, "drop", LINE);
    call_on(b, ins, "drop", OLD);
}

fn defect_take(b: &mut Builder, ins: &mut InstructionSink) {
    const D: u32 = 0;
    let empty = b.string_literal(b"");
    ins.global_get(G_DEFECT);
    ins.local_set(D);
    ins.i32_const(0);
    ins.global_set(G_DEFECT);
    ins.local_get(D);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.i32_const(empty as i32);
    ins.i32_const(0);
    call(b, ins, "defect_new");
    ins.local_set(D);
    ins.end();
    ins.local_get(D);
}

/// `release_failed(d, name)`: the release of the handler `name` raised the pending defect, after the
/// code inside ended with `d` (taken), or returned (0). The with ends with what the scheduler says. A
/// program without one has no exhaustions: the first defect stays the result, and the later one becomes
/// a note on it (14.4).
fn release_failed(b: &mut Builder, ins: &mut InstructionSink) {
    const FAILURE: u32 = 2;
    const THROWN: u32 = 3;
    const CAUSE: u32 = 4;
    ins.global_get(G_DEFECT);
    ins.local_set(FAILURE);
    ins.i32_const(0);
    ins.global_set(G_DEFECT);
    if !b.scheduler.is_empty() {
        let (_, none) = b.option_consts(true);
        ins.i32_const(none as i32);
        ins.local_set(THROWN);
        ins.local_get(0);
        ins.if_(BlockType::Empty);
        call_on(b, ins, "thrown", 0);
        ins.local_set(THROWN);
        ins.end();
        call_on(b, ins, "cause_of", FAILURE);
        ins.local_set(FAILURE);
        call_on(b, ins, "dup", 1);
        scheduled(b, ins, "release_failed", &[THROWN, FAILURE, 1]);
        ins.local_set(CAUSE);
        call_on(b, ins, "cause_raise", CAUSE);
        call_on(b, ins, "drop", CAUSE);
        call_on(b, ins, "drop", 0);
        return;
    }
    let handler = b.string_literal(b"\nnote: the release of handler ");
    let failed = b.string_literal(b" also failed: ");
    ins.local_get(0);
    ins.i32_eqz();
    call_on(b, ins, "is_interrupted", 0);
    ins.i32_or();
    ins.if_(BlockType::Empty);
    call_on(b, ins, "drop", 0);
    call_on(b, ins, "throw", FAILURE);
    ins.return_();
    ins.end();
    call_on(b, ins, "is_interrupted", FAILURE);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.local_get(0);
    ins.i32_const(handler as i32);
    call_on(b, ins, "defect_extend", 1);
    ins.local_get(0);
    ins.i32_const(failed as i32);
    load(ins, FAILURE, DEFECT_MESSAGE);
    call(b, ins, "defect_extend");
    ins.end();
    call_on(b, ins, "drop", FAILURE);
    call_on(b, ins, "throw", 0);
}
