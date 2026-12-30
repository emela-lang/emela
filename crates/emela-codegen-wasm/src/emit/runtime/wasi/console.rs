//! `Std.Console` and the writes of SystemStdout and SystemStderr (`Std.Process`) on WASI 0.3: text
//! to stdout/stderr, on the one stream the runtime holds for each (`runtime/wasi/host.rs`).
//!
//! `print_line` and `print_error_line` write the text, then a newline; `print_stdout` and
//! `print_stderr` write the text as is (SystemStdout and SystemStderr add the newline of their
//! `print_line` to the text). The p3 writes are synchronous (the runtime waits for the stream's
//! future), so stdout written before a write to stderr has already been consumed and the order is
//! kept without an explicit flush. A write error is ignored.

use super::super::kernel::{call, call_on, cell, scheduled};
use super::*;

pub(in crate::emit::runtime) const FUNCS: &[Sig] = &[
    ("print_line", &[ValType::I32], &[]),
    ("print_error_line", &[ValType::I32], &[]),
    ("print_stdout", &[ValType::I32], &[]),
    ("print_stderr", &[ValType::I32], &[]),
    ("stdout_lost", &[], &[]),
];

pub(in crate::emit::runtime) fn locals(name: &str) -> Vec<(u32, ValType)> {
    match name {
        "stdout_lost" => i32s(1), // the state of the launch
        _ => Vec::new(),
    }
}

pub(in crate::emit::runtime) fn used(b: &Builder) -> bool {
    b.uses_console()
}

pub(in crate::emit::runtime) fn emit(
    b: &mut Builder,
    name: &str,
    ins: &mut InstructionSink,
) -> bool {
    if name == "stdout_lost" {
        stdout_lost(b, ins);
        return true;
    }
    let (write, newline) = match name {
        "print_line" => (rt(b, "write_stdout"), true),
        "print_error_line" => (rt(b, "write_stderr"), true),
        "print_stdout" => (rt(b, "write_stdout"), false),
        "print_stderr" => (rt(b, "write_stderr"), false),
        _ => return false,
    };
    text(ins, write);
    if newline {
        ins.i32_const(NEWLINE as i32);
        ins.i32_const(10);
        ins.i32_store8(mem(0, 1));
        ins.i32_const(NEWLINE as i32);
        ins.i32_const(1);
        ins.call(write);
    }
    true
}

/// `text(s)`: write the string object's bytes to `write`.
fn text(ins: &mut InstructionSink, write: u32) {
    ins.local_get(0);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
    ins.local_get(0);
    ins.i32_load(mem(HDR, 4));
    ins.call(write);
}

/// `stdout_lost()`: a write to standard output found its reader gone (`[api.std.process]`). The
/// write does not return normally: the scheduler interrupts every other fiber (11.4), and the code that
/// wrote unwinds as interrupted from here. `G_STDOUT` is `STDOUT_LOST`, so later writes to standard
/// output are dropped, and the program ends with 141 and writes nothing (`finish`).
fn stdout_lost(b: &mut Builder, ins: &mut InstructionSink) {
    const STATE: u32 = 0;
    if b.sus.is_some() {
        cell(b, ins, |p| p.state);
        ins.local_tee(STATE);
        ins.if_(BlockType::Empty);
        call_on(b, ins, "dup", STATE);
        scheduled(b, ins, "interrupt_launch", &[STATE]);
        ins.end();
    }
    call(b, ins, "interrupted_new");
    call(b, ins, "throw");
}
