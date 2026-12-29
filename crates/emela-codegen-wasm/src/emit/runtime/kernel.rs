//! What the scheduler written in Emela needs of this target (`Rootstock.Kernel`): code that can stop
//! and go on, the state of the running launch, and causes with what is noted about them. The rules of
//! tasks, interruptions and exhaustion are in `Rootstock.Scheduler`. What concerns the host, and the
//! launch itself, is in [`super::launch`].
//!
//! Code that stopped is a list of frames, innermost first. A stop starts at `kernel_stop`, which sets
//! `G_SUSPENDING`; each function on the way out pushes a frame (`emit::suspend`), up to
//! `kernel_run_code`, which keeps them in the code object until it runs that code again. A frame is a
//! heap object: the table index of its resume function `(frame) -> i64`, the resume point, the next
//! frame, and what it saves. The resume function takes the frame, reads the value that it goes on with
//! from the cell `in_word` (a pending failure or defect goes on instead), and returns its own result
//! as a word.
//!
//! A `Cause` is an object of one slot, the error or the defect (see `super::defect`), with its kind in
//! the header's `aux` word: 0 `Fail`, 1 `Die` (the order of `CauseKind`), and 2 for an interruption,
//! which only the scheduler sees. The type's field (`raise`) only makes `E` an error set and is never
//! called; code that loads the field gets the reference in the slot, so counting it stays sound. An
//! `Exit` is the object that `Value::Make` builds for `Success` and `Failure`.

use super::super::suspend::Plan;
use super::*;

pub(super) const FUNCS: &[Sig] = &[
    (
        "frame_new",
        &[ValType::I32, ValType::I32, ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    ("frame_push", &[ValType::I32], &[]),
    ("frames_take", &[ValType::I32], &[ValType::I32]),
    ("call_ref", &[ValType::I32], &[ValType::I32]),
    ("call_void", &[ValType::I32], &[]),
    ("kernel_code", &[ValType::I32], &[ValType::I32]),
    ("kernel_run_code", &[ValType::I32], &[]),
    ("kernel_stop", &[], &[]),
    ("kernel_launch", &[ValType::I32], &[ValType::I32]),
    ("kernel_enter", &[ValType::I32], &[]),
    (
        "kernel_capture",
        &[ValType::I32, ValType::I64],
        &[ValType::I32],
    ),
    ("captured", &[ValType::I32, ValType::I64], &[ValType::I32]),
    ("capture_resume", &[ValType::I32], &[ValType::I64]),
    ("cause_new", &[ValType::I32, ValType::I32], &[ValType::I32]),
    ("cause_of", &[ValType::I32], &[ValType::I32]),
    ("cause_to_string", &[ValType::I32], &[ValType::I32]),
    ("cause_raise", &[ValType::I32], &[]),
    ("kernel_interruption", &[], &[ValType::I32]),
    ("kernel_is_interruption", &[ValType::I32], &[ValType::I32]),
    ("kernel_add_note", &[ValType::I32, ValType::I32], &[]),
    ("kernel_copy", &[ValType::I32], &[ValType::I32]),
    (
        "kernel_marks",
        &[ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    ("notes_of", &[ValType::I32], &[ValType::I32]),
    ("notes_add", &[ValType::I32, ValType::I32], &[]),
    ("noted", &[ValType::I32, ValType::I32], &[ValType::I32]),
    ("notes_clear", &[], &[]),
    ("thrown", &[ValType::I32], &[ValType::I32]),
    ("point", &[], &[]),
    ("hold", &[], &[]),
    ("unhold", &[], &[]),
    ("released", &[ValType::I32, ValType::I32], &[]),
];

pub(super) fn locals(name: &str) -> Vec<(u32, ValType)> {
    match name {
        "frame_new" | "frame_push" | "frames_take" | "kernel_code" | "captured" | "cause_new"
        | "capture_resume" | "thrown" | "kernel_marks" | "unhold" | "released" => i32s(2),
        "kernel_run_code" => vec![(3, ValType::I32), (1, ValType::I64)], // run, chain, frame, word
        "cause_to_string" => i32s(2),
        "notes_of" | "kernel_copy" => i32s(1),
        "notes_add" => i32s(4),
        "noted" => i32s(3),
        _ => Vec::new(),
    }
}

pub(super) fn emit(b: &mut Builder, name: &str, ins: &mut InstructionSink) -> bool {
    match name {
        "frame_new" => frame_new(b, ins),
        "frame_push" => frame_push(b, ins),
        "frames_take" => frames_take(b, ins),
        "call_ref" => call_closure(b, ins, Repr::Ref),
        "call_void" => call_closure(b, ins, Repr::Void),
        "kernel_code" => code(b, ins),
        "kernel_run_code" => run_code(b, ins),
        "kernel_stop" => stop(b, ins),
        "kernel_launch" => launch(b, ins),
        "kernel_enter" => enter(b, ins),
        "kernel_capture" => capture(b, ins),
        "captured" => captured(b, ins),
        "capture_resume" => capture_resume(b, ins),
        "cause_new" => cause_new(b, ins),
        "cause_of" => cause_of(b, ins),
        "cause_to_string" => cause_to_string(b, ins),
        "cause_raise" => cause_raise(b, ins),
        "kernel_interruption" => {
            call(b, ins, "interrupted_new");
            call(b, ins, "cause_of");
        }
        "kernel_is_interruption" => {
            load(ins, 0, AUX);
            ins.i32_const(CAUSE_INTERRUPT);
            ins.i32_eq();
        }
        "kernel_add_note" => add_note(b, ins),
        "kernel_copy" => copy(b, ins),
        "kernel_marks" => marks(b, ins),
        "notes_of" => notes_of(b, ins),
        "notes_add" => notes_add(b, ins),
        "noted" => noted(b, ins),
        "notes_clear" => notes_clear(b, ins),
        "thrown" => thrown(b, ins),
        "point" => point(b, ins),
        "hold" => scheduled(b, ins, "hold", &[]),
        "unhold" => unhold(b, ins),
        "released" => released(b, ins),
        _ => return false,
    }
    true
}

/// The kinds of a cause.
pub(crate) const CAUSE_FAIL: i32 = 0;
const CAUSE_DIE: i32 = 1;
const CAUSE_INTERRUPT: i32 = 2;

/// The slots of a frame that every frame has.
const F_RESUME: u32 = HDR;
const F_STATE: u32 = HDR + 8;
const F_NEXT: u32 = HDR + 16;

/// The slots of code: the function that starts it, or 0 once it began, and the frames where it
/// stopped, or 0.
const CODE_RUN: u32 = HDR;
const CODE_FRAMES: u32 = HDR + 8;

/// The slots of a note: the error, its lines, and the next note.
const NOTE_ERROR: u32 = HDR;
const NOTE_LINES: u32 = HDR + 8;
const NOTE_NEXT: u32 = HDR + 16;

// ---- helpers of the modules of the runtime ----

/// Loads the word at `off` of the object in `local`.
pub(super) fn load(ins: &mut InstructionSink, local: u32, off: u32) {
    ins.local_get(local);
    ins.i32_load(mem(off, 4));
}

/// Stores `value` at `off` of the object in `local`.
pub(super) fn store(ins: &mut InstructionSink, local: u32, off: u32, value: u32) {
    ins.local_get(local);
    ins.local_get(value);
    ins.i32_store(mem(off, 4));
}

pub(super) fn store_zero(ins: &mut InstructionSink, local: u32, off: u32) {
    ins.local_get(local);
    ins.i32_const(0);
    ins.i32_store(mem(off, 4));
}

/// Loads a cell of the suspend runtime.
pub(super) fn cell(b: &Builder, ins: &mut InstructionSink, f: impl Fn(&Plan) -> u32) {
    ins.i32_const(plan(b, f) as i32);
    ins.i32_load(mem(0, 4));
}

/// Stores what `value` leaves on the stack in a cell of the suspend runtime.
pub(super) fn set_cell(
    b: &mut Builder,
    ins: &mut InstructionSink,
    f: impl Fn(&Plan) -> u32,
    value: impl FnOnce(&mut Builder, &mut InstructionSink),
) {
    ins.i32_const(plan(b, f) as i32);
    value(b, ins);
    ins.i32_store(mem(0, 4));
}

pub(super) fn clear_cell(b: &mut Builder, ins: &mut InstructionSink, f: impl Fn(&Plan) -> u32) {
    set_cell(b, ins, f, |_, ins| {
        ins.i32_const(0);
    });
}

pub(super) fn call(b: &mut Builder, ins: &mut InstructionSink, name: &'static str) {
    let f = b.rt(name);
    ins.call(f);
}

/// Calls the runtime function `name` with the reference in `local`.
pub(super) fn call_on(b: &mut Builder, ins: &mut InstructionSink, name: &'static str, local: u32) {
    ins.local_get(local);
    call(b, ins, name);
}

/// Allocates an object of `desc` with `slots` slots.
pub(super) fn alloc(b: &mut Builder, ins: &mut InstructionSink, desc: u32, slots: u32) {
    ins.i32_const(slots as i32);
    ins.i32_const(desc as i32);
    call(b, ins, "alloc");
}

/// Calls the function `name` of the scheduler with the locals `args`, and an empty evidence table
/// where it takes one. The scheduler takes its arguments. A program without a scheduler has no code
/// that reaches this.
pub(super) fn scheduled(
    b: &mut Builder,
    ins: &mut InstructionSink,
    name: &'static str,
    args: &[u32],
) {
    let index = emela_core::Scheduler::NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a function of the scheduler");
    let Some(&id) = b.scheduler.get(index) else {
        ins.unreachable();
        return;
    };
    let f = &b.m.functions[id];
    let mut args = args.iter();
    for &p in &f.params {
        if matches!(b.core().ty(f.vars[p].ty), Type::Evidence) {
            ins.i32_const(0);
        } else {
            ins.local_get(*args.next().expect("an argument for each parameter"));
        }
    }
    ins.call(b.fn_index(id));
}

pub(super) fn plan(b: &Builder, f: impl Fn(&Plan) -> u32) -> u32 {
    f(b.sus.as_ref().expect("the suspend runtime"))
}

// ---- frames ----

/// `frame_new(desc, resume, state, saved) -> frame`: with `saved` slots after those of every frame.
fn frame_new(b: &mut Builder, ins: &mut InstructionSink) {
    const P: u32 = 4;
    ins.local_get(3);
    ins.i32_const(3);
    ins.i32_add();
    call_on(b, ins, "alloc", 0);
    ins.local_set(P);
    store(ins, P, F_RESUME, 1);
    store(ins, P, F_STATE, 2);
    store_zero(ins, P, F_NEXT);
    ins.local_get(P);
}

fn frame_push(b: &mut Builder, ins: &mut InstructionSink) {
    const TAIL: u32 = 1;
    cell(b, ins, |p| p.chain_tail);
    ins.local_tee(TAIL);
    ins.if_(BlockType::Empty);
    store(ins, TAIL, F_NEXT, 0);
    ins.else_();
    set_cell(
        b,
        ins,
        |p| p.chain_head,
        |_, ins| {
            ins.local_get(0);
        },
    );
    ins.end();
    set_cell(
        b,
        ins,
        |p| p.chain_tail,
        |_, ins| {
            ins.local_get(0);
        },
    );
}

/// `frames_take(rest) -> frames`: takes the frames that were pushed, with `rest` around them.
fn frames_take(b: &mut Builder, ins: &mut InstructionSink) {
    const TAIL: u32 = 1;
    const HEAD: u32 = 2;
    ins.local_get(0);
    ins.local_set(HEAD);
    cell(b, ins, |p| p.chain_tail);
    ins.local_tee(TAIL);
    ins.if_(BlockType::Empty);
    store(ins, TAIL, F_NEXT, 0);
    cell(b, ins, |p| p.chain_head);
    ins.local_set(HEAD);
    ins.end();
    ins.i32_const(0);
    ins.global_set(G_SUSPENDING);
    clear_cell(b, ins, |p| p.chain_head);
    clear_cell(b, ins, |p| p.chain_tail);
    ins.local_get(HEAD);
}

// ---- code ----

/// Calls the function value `f` without arguments.
fn call_closure(b: &mut Builder, ins: &mut InstructionSink, ret: Repr) {
    let ty = b.call_ty(&[Repr::Ref], ret);
    ins.local_get(0);
    load(ins, 0, HDR);
    ins.call_indirect(0, ty);
}

fn code(b: &mut Builder, ins: &mut InstructionSink) {
    const CODE: u32 = 1;
    let desc = b.runtime_desc("Code", &[true, true]);
    alloc(b, ins, desc, 2);
    ins.local_set(CODE);
    call_on(b, ins, "dup", 0);
    store(ins, CODE, CODE_RUN, 0);
    store_zero(ins, CODE, CODE_FRAMES);
    ins.local_get(CODE);
}

fn run_code(b: &mut Builder, ins: &mut InstructionSink) {
    const RUN: u32 = 1;
    const CHAIN: u32 = 2;
    const FRAME: u32 = 3;
    const WORD: u32 = 4;
    let in_word = plan(b, |p| p.in_word);
    let resume = b.ty(vec![ValType::I32], vec![ValType::I64]);
    // Leaves the function with what stopped in the code object, if something did.
    let stopped = |b: &mut Builder, ins: &mut InstructionSink| {
        ins.global_get(G_SUSPENDING);
        ins.if_(BlockType::Empty);
        ins.local_get(0);
        call_on(b, ins, "frames_take", CHAIN);
        ins.i32_store(mem(CODE_FRAMES, 4));
        ins.return_();
        ins.end();
    };
    load(ins, 0, CODE_RUN);
    ins.local_set(RUN);
    load(ins, 0, CODE_FRAMES);
    ins.local_set(CHAIN);
    store_zero(ins, 0, CODE_RUN);
    store_zero(ins, 0, CODE_FRAMES);
    ins.local_get(RUN);
    ins.if_(BlockType::Empty);
    call_on(b, ins, "call_void", RUN);
    call_on(b, ins, "drop", RUN);
    stopped(b, ins);
    ins.return_();
    ins.end();
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(CHAIN);
    ins.i32_eqz();
    ins.br_if(1);
    ins.local_get(CHAIN);
    ins.local_set(FRAME);
    load(ins, FRAME, F_NEXT);
    ins.local_set(CHAIN);
    store_zero(ins, FRAME, F_NEXT);
    ins.i32_const(in_word as i32);
    ins.local_get(WORD);
    ins.i64_store(mem(0, 8));
    ins.local_get(FRAME);
    load(ins, FRAME, F_RESUME);
    ins.call_indirect(0, resume);
    ins.local_set(WORD);
    stopped(b, ins);
    ins.br(0);
    ins.end();
    ins.end();
}

fn stop(b: &mut Builder, ins: &mut InstructionSink) {
    ins.i32_const(1);
    ins.global_set(G_SUSPENDING);
    clear_cell(b, ins, |p| p.chain_head);
    clear_cell(b, ins, |p| p.chain_tail);
}

// ---- the state of the running launch ----

fn launch(b: &mut Builder, ins: &mut InstructionSink) {
    cell(b, ins, |p| p.state);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    set_cell(
        b,
        ins,
        |p| p.state,
        |b, ins| {
            call_on(b, ins, "call_ref", 0);
        },
    );
    ins.end();
    cell(b, ins, |p| p.state);
    call(b, ins, "dup");
    cell(b, ins, |p| p.state);
}

fn enter(b: &mut Builder, ins: &mut InstructionSink) {
    call_on(b, ins, "dup", 0);
    cell(b, ins, |p| p.state);
    call(b, ins, "drop");
    set_cell(
        b,
        ins,
        |p| p.state,
        |_, ins| {
            ins.local_get(0);
        },
    );
}

// ---- causes and Exit ----

/// The descriptor of `Success(value)` for a value of `repr`, the one `Value::Make` uses.
pub(crate) fn success_desc(b: &mut Builder, repr: Repr) -> u32 {
    b.runtime_desc("Success", &[repr == Repr::Ref])
}

/// The descriptor of `Failure(cause)`, the one `Value::Make` uses (`Exit` is not an error enum).
fn failure_desc(b: &mut Builder) -> u32 {
    b.desc(DescKey {
        kind: 0,
        tag: 1,
        enum_id: -1,
        name: "Failure".to_owned(),
        show: None,
        refs: vec![true],
        stride: 0,
    })
}

/// `kernel_capture(success, word) -> Exit`: after the function of a capture returned `word`. If it
/// stopped, a frame turns its result into the `Exit` later.
fn capture(b: &mut Builder, ins: &mut InstructionSink) {
    let frame = b.runtime_desc("frame", &[false, false, true]);
    let resume = plan(b, |p| p.capture_table);
    ins.global_get(G_SUSPENDING);
    ins.if_(BlockType::Result(ValType::I32));
    ins.i32_const(frame as i32);
    ins.i32_const(resume as i32);
    ins.local_get(0);
    ins.i32_const(0);
    call(b, ins, "frame_new");
    call(b, ins, "frame_push");
    ins.i32_const(0);
    ins.else_();
    ins.local_get(0);
    ins.local_get(1);
    call(b, ins, "captured");
    ins.end();
}

/// `captured(success, word) -> Exit`: of the pending defect or failure, taken, or of `word`.
fn captured(b: &mut Builder, ins: &mut InstructionSink) {
    const CAUSE: u32 = 2;
    const EXIT: u32 = 3;
    let failure = failure_desc(b);
    ins.global_get(G_DEFECT);
    ins.if_(BlockType::Empty);
    ins.global_get(G_DEFECT);
    call(b, ins, "cause_of");
    ins.local_set(CAUSE);
    ins.i32_const(0);
    ins.global_set(G_DEFECT);
    ins.else_();
    ins.global_get(G_FAILURE);
    ins.if_(BlockType::Empty);
    ins.i32_const(CAUSE_FAIL);
    ins.global_get(G_FAILURE);
    call(b, ins, "cause_new");
    ins.local_set(CAUSE);
    ins.i32_const(0);
    ins.global_set(G_FAILURE);
    ins.end();
    ins.end();
    ins.i32_const(1);
    ins.i32_const(failure as i32);
    ins.local_get(0);
    ins.local_get(CAUSE);
    ins.select();
    call(b, ins, "alloc");
    ins.local_tee(EXIT);
    ins.local_get(CAUSE);
    ins.i64_extend_i32_u();
    ins.local_get(1);
    ins.local_get(CAUSE);
    ins.select();
    ins.i64_store(mem(HDR, 8));
    ins.local_get(EXIT);
}

fn capture_resume(b: &mut Builder, ins: &mut InstructionSink) {
    const DESC: u32 = 1;
    let in_word = plan(b, |p| p.in_word);
    load(ins, 0, F_STATE);
    ins.local_set(DESC);
    call_on(b, ins, "drop", 0);
    ins.local_get(DESC);
    ins.i32_const(in_word as i32);
    ins.i64_load(mem(0, 8));
    call(b, ins, "captured");
    ins.i64_extend_i32_u();
}

/// `cause_new(kind, value) -> Cause`: takes `value`.
fn cause_new(b: &mut Builder, ins: &mut InstructionSink) {
    const C: u32 = 2;
    let desc = b.runtime_desc("Cause", &[true]);
    alloc(b, ins, desc, 1);
    ins.local_set(C);
    store(ins, C, AUX, 0);
    store(ins, C, HDR, 1);
    ins.local_get(C);
}

/// `cause_of(d) -> Cause`: of a defect or an interruption, taken.
fn cause_of(b: &mut Builder, ins: &mut InstructionSink) {
    ins.i32_const(CAUSE_INTERRUPT);
    ins.i32_const(CAUSE_DIE);
    call_on(b, ins, "is_interrupted", 0);
    ins.select();
    call_on(b, ins, "cause_new", 0);
}

/// `cause_to_string(cause) -> String`: `error: ...` or `defect: ...`. Borrows the cause.
fn cause_to_string(b: &mut Builder, ins: &mut InstructionSink) {
    const SHOWN: u32 = 1;
    const RESULT: u32 = 2;
    let error = b.string_literal(b"error: ");
    let defect = b.string_literal(b"defect: ");
    load(ins, 0, AUX);
    ins.i32_const(CAUSE_FAIL);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    // `show_failure` borrows the error; the cause keeps its own reference.
    load(ins, 0, HDR);
    call(b, ins, "show_failure");
    ins.local_tee(SHOWN);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    // `show_failure` is null only when showing raised a defect; the cause then shows as `error: ` and
    // the defect stays pending, so the program reports it at the end.
    ins.i32_const(error as i32);
    ins.return_();
    ins.end();
    ins.i32_const(error as i32);
    call_on(b, ins, "str_append", SHOWN);
    ins.local_set(RESULT);
    call_on(b, ins, "drop", SHOWN);
    ins.local_get(RESULT);
    ins.return_();
    ins.end();
    ins.i32_const(defect as i32);
    load(ins, 0, HDR);
    ins.i32_load(mem(DEFECT_MESSAGE, 4));
    call(b, ins, "str_append");
}

/// `cause_raise(cause)`: the error becomes the pending failure, or the defect the pending one, the
/// same object as before. Borrows the cause.
fn cause_raise(b: &mut Builder, ins: &mut InstructionSink) {
    load(ins, 0, HDR);
    call(b, ins, "dup");
    load(ins, 0, AUX);
    ins.i32_const(CAUSE_FAIL);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    load(ins, 0, HDR);
    ins.global_set(G_FAILURE);
    ins.else_();
    load(ins, 0, HDR);
    call(b, ins, "throw");
    ins.end();
}

fn add_note(b: &mut Builder, ins: &mut InstructionSink) {
    let newline = b.string_literal(b"\n");
    load(ins, 0, AUX);
    ins.i32_const(CAUSE_FAIL);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    ins.local_get(0);
    call_on(b, ins, "notes_add", 1);
    ins.else_();
    load(ins, 0, HDR);
    ins.i32_const(newline as i32);
    call_on(b, ins, "defect_extend", 1);
    ins.end();
}

/// `kernel_copy(cause) -> cause`: with a copy of the defect. An error is copied when one of the two
/// gets a note (`notes_add`).
fn copy(b: &mut Builder, ins: &mut InstructionSink) {
    const V: u32 = 1;
    load(ins, 0, HDR);
    ins.local_set(V);
    load(ins, 0, AUX);
    ins.i32_const(CAUSE_FAIL);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    call_on(b, ins, "dup", V);
    ins.else_();
    call_on(b, ins, "defect_copy", V);
    ins.local_set(V);
    ins.end();
    load(ins, 0, AUX);
    call_on(b, ins, "cause_new", V);
}

/// `kernel_marks(cause, make) -> marks`: they stay with the defect or the interruption.
fn marks(b: &mut Builder, ins: &mut InstructionSink) {
    const D: u32 = 2;
    const M: u32 = 3;
    load(ins, 0, HDR);
    ins.local_set(D);
    load(ins, D, DEFECT_MARKS);
    ins.local_tee(M);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    call_on(b, ins, "call_ref", 1);
    ins.local_set(M);
    store(ins, D, DEFECT_MARKS, M);
    ins.end();
    call_on(b, ins, "dup", M);
    ins.local_get(M);
}

// ---- the notes of errors ----
//
// An error has no place for the lines noted about it, so a list keeps them until the next launch.

/// `notes_of(error) -> String`: the lines noted about it (a new reference), or 0.
fn notes_of(b: &mut Builder, ins: &mut InstructionSink) {
    const N: u32 = 1;
    each_note(b, ins, N, 0, |b, ins| {
        load(ins, N, NOTE_LINES);
        call(b, ins, "dup");
        load(ins, N, NOTE_LINES);
        ins.return_();
    });
    ins.i32_const(0);
}

/// Runs `body` for the note `n` of the error in the local `error`, if it has one.
fn each_note(
    b: &mut Builder,
    ins: &mut InstructionSink,
    n: u32,
    error: u32,
    body: impl FnOnce(&mut Builder, &mut InstructionSink),
) {
    cell(b, ins, |p| p.notes);
    ins.local_set(n);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(n);
    ins.i32_eqz();
    ins.br_if(1);
    load(ins, n, NOTE_ERROR);
    ins.local_get(error);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    body(b, ins);
    ins.end();
    load(ins, n, NOTE_NEXT);
    ins.local_set(n);
    ins.br(0);
    ins.end();
    ins.end();
}

/// `notes_add(cause, note)`: notes a line about the error of a cause. The notes stay with this failure,
/// so the error is replaced by another object if another failure may have the same one: the program may
/// fail with the same value again, and `kernel_copy` gives the error of a cause to another.
fn notes_add(b: &mut Builder, ins: &mut InstructionSink) {
    const E: u32 = 2;
    const N: u32 = 3;
    const OLD: u32 = 4;
    const LINE: u32 = 5;
    let newline = b.string_literal(b"\n");
    load(ins, 0, HDR);
    ins.local_set(E);
    each_note(b, ins, N, E, |b, ins| {
        load(ins, N, NOTE_LINES);
        ins.local_tee(OLD);
        ins.i32_const(newline as i32);
        call(b, ins, "str_append");
        ins.local_tee(LINE);
        call_on(b, ins, "str_append", 1);
        call_on(b, ins, "drop", LINE);
        ins.local_set(LINE);
        // Only the cause and this list have the error.
        load(ins, E, 0);
        ins.i32_const(2);
        ins.i32_eq();
        ins.if_(BlockType::Empty);
        store(ins, N, NOTE_LINES, LINE);
        call_on(b, ins, "drop", OLD);
        ins.else_();
        ins.local_get(0);
        ins.local_get(E);
        call_on(b, ins, "noted", LINE);
        ins.i32_store(mem(HDR, 4));
        ins.end();
        ins.return_();
    });
    ins.local_get(0);
    call_on(b, ins, "dup", 1);
    ins.local_get(E);
    call_on(b, ins, "noted", 1);
    ins.i32_store(mem(HDR, 4));
}

/// `noted(error, lines) -> error`: another object for the error, with the lines noted about it. Takes
/// both.
fn noted(b: &mut Builder, ins: &mut InstructionSink) {
    const COPY: u32 = 2;
    const I: u32 = 3;
    const N: u32 = 4;
    let desc = b.runtime_desc("notes", &[true, true, true]);
    // The address of slot `I` of `object`, less the header.
    let slot = |ins: &mut InstructionSink, object: u32| {
        ins.local_get(object);
        ins.local_get(I);
        ins.i32_const(8);
        ins.i32_mul();
        ins.i32_add();
    };
    load(ins, 0, 8);
    ins.i32_load(mem(DESC_NSLOTS, 4));
    ins.local_tee(I);
    load(ins, 0, 8);
    call(b, ins, "alloc");
    ins.local_set(COPY);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(I);
    ins.i32_eqz();
    ins.br_if(1);
    ins.local_get(I);
    ins.i32_const(1);
    ins.i32_sub();
    ins.local_set(I);
    slot(ins, COPY);
    slot(ins, 0);
    ins.i64_load(mem(HDR, 8));
    ins.i64_store(mem(HDR, 8));
    load(ins, 0, 8);
    ins.i32_load(mem(DESC_REFS, 4));
    ins.local_get(I);
    ins.i32_add();
    ins.i32_load8_u(mem(0, 1));
    ins.if_(BlockType::Empty);
    slot(ins, 0);
    ins.i32_load(mem(HDR, 4));
    call(b, ins, "dup");
    ins.end();
    ins.br(0);
    ins.end();
    ins.end();
    call_on(b, ins, "drop", 0);
    alloc(b, ins, desc, 3);
    ins.local_set(N);
    call_on(b, ins, "dup", COPY);
    store(ins, N, NOTE_ERROR, COPY);
    store(ins, N, NOTE_LINES, 1);
    ins.local_get(N);
    cell(b, ins, |p| p.notes);
    ins.i32_store(mem(NOTE_NEXT, 4));
    set_cell(
        b,
        ins,
        |p| p.notes,
        |_, ins| {
            ins.local_get(N);
        },
    );
    ins.local_get(COPY);
}

fn notes_clear(b: &mut Builder, ins: &mut InstructionSink) {
    cell(b, ins, |p| p.notes);
    call(b, ins, "drop");
    clear_cell(b, ins, |p| p.notes);
}

// ---- releases and suspension points ----

/// `thrown(d) -> Option[Cause]`: of the defect or the interruption that the code inside a with ended
/// with. Borrows it.
fn thrown(b: &mut Builder, ins: &mut InstructionSink) {
    const SOME: u32 = 1;
    let (some, _) = b.option_consts(true);
    alloc(b, ins, some, 1);
    ins.local_set(SOME);
    call_on(b, ins, "dup", 0);
    ins.local_get(SOME);
    call_on(b, ins, "cause_of", 0);
    ins.i32_store(mem(HDR, 4));
    ins.local_get(SOME);
}

/// An interruption that has arrived takes effect here.
fn point(b: &mut Builder, ins: &mut InstructionSink) {
    if b.scheduler.is_empty() {
        return;
    }
    scheduled(b, ins, "is_interrupting", &[]);
    ins.if_(BlockType::Empty);
    scheduled(b, ins, "checkpoint", &[]);
    ins.end();
}

/// The release of a with whose code returned has ended.
fn unhold(b: &mut Builder, ins: &mut InstructionSink) {
    const NONE: u32 = 0;
    const NAME: u32 = 1;
    let (_, none) = b.option_consts(true);
    let empty = b.string_literal(b"");
    ins.i32_const(none as i32);
    ins.local_set(NONE);
    ins.i32_const(empty as i32);
    ins.local_set(NAME);
    scheduled(b, ins, "released", &[NONE, NAME]);
}

/// `released(d, name)`: the release of `name` has ended, after the code inside ended with `d`.
fn released(b: &mut Builder, ins: &mut InstructionSink) {
    const THROWN: u32 = 2;
    call_on(b, ins, "thrown", 0);
    ins.local_set(THROWN);
    call_on(b, ins, "dup", 1);
    scheduled(b, ins, "released", &[THROWN, 1]);
}
