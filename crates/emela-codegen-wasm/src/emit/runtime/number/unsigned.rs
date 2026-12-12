//! The runtime of the unsigned integer types (`[api.uint8]`, `[api.uint]`, `[api.uint64]`): the
//! `Option` of an `i32` or an `i64`, which the lowering builds after it computes whether the
//! result is in range, the reading of decimal digits, and the decimal digits of a UInt64.
//!
//! A value is held as its bits (`emela_lir::repr_of`). The module is part of the output only when
//! the program reaches one of [`implemented`] (`used`), so a program that uses none of them keeps
//! the bytes it had before the module was added.

use super::*;
use emela_core::Builtin;

pub(in crate::emit::runtime) const FUNCS: &[Sig] = &[
    (
        "opt_i32",
        &[ValType::I32, ValType::I32, ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    (
        "opt_i64",
        &[ValType::I32, ValType::I64, ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    (
        "uint_parse",
        &[
            ValType::I32,
            ValType::I64,
            ValType::I32,
            ValType::I32,
            ValType::I32,
        ],
        &[ValType::I32],
    ),
    ("uint64_to_string", &[ValType::I64], &[ValType::I32]),
];

pub(in crate::emit::runtime) fn locals(name: &str) -> Vec<(u32, ValType)> {
    match name {
        "opt_i32" | "opt_i64" => i32s(1),                           // p
        "uint_parse" => vec![(4, ValType::I32), (2, ValType::I64)], // p, n, i, b / v, d
        // The locals of `int64_to_string`, whose loop this shares: neg, i, p, len, j / u.
        "uint64_to_string" => vec![(5, ValType::I32), (1, ValType::I64)],
        _ => Vec::new(),
    }
}

pub(in crate::emit::runtime) fn used(b: &Builder) -> bool {
    b.reaches_builtin(implemented)
}

/// The builtins whose lowering calls a function of this module.
pub(crate) fn implemented(op: Builtin) -> bool {
    use Builtin::*;
    matches!(
        op,
        IntCheckedSub
            | Int64CheckedAdd
            | Int64CheckedSub
            | UInt8FromInt
            | UInt8Parse
            | UInt8CheckedAdd
            | UInt8CheckedSub
            | UIntFromInt64
            | UIntToString
            | UIntParse
            | UIntCheckedAdd
            | UIntCheckedSub
            | UInt64ToUInt
            | UInt64FromInt64
            | UInt64ToInt64
            | UInt64ToString
            | UInt64Parse
            | UInt64CheckedAdd
            | UInt64CheckedSub
    )
}

pub(in crate::emit::runtime) fn emit(
    b: &mut Builder,
    name: &str,
    ins: &mut InstructionSink,
) -> bool {
    match name {
        "opt_i32" => opt(b, ins, false),
        "opt_i64" => opt(b, ins, true),
        "uint_parse" => uint_parse(b, ins),
        "uint64_to_string" => super::super::text::show::int64_digits(b, ins, false),
        _ => return false,
    }
    true
}

/// `opt_i32(ok, v, some, none)` and `opt_i64`: `Some(v)` if `ok` is not 0, else `none`.
fn opt(b: &mut Builder, ins: &mut InstructionSink, wide: bool) {
    const P: u32 = 4;
    ins.local_get(0);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.local_get(3);
    ins.return_();
    ins.end();
    ins.i32_const(1);
    ins.local_get(2);
    ins.call(rt(b, "alloc"));
    ins.local_set(P);
    ins.local_get(P);
    ins.local_get(1);
    if wide {
        ins.i64_store(mem(HDR, 8));
    } else {
        ins.i32_store(mem(HDR, 4));
    }
    ins.local_get(P);
}

/// `uint_parse(s, max, wide, some, none)`: decimal digits with an optional leading `+`, read as
/// unsigned and at most `max` (as unsigned), in an `i64` if `wide` and an `i32` otherwise.
fn uint_parse(b: &mut Builder, ins: &mut InstructionSink) {
    const MAX: u32 = 1;
    const WIDE: u32 = 2;
    const SOME: u32 = 3;
    const NONE: u32 = 4;
    const P: u32 = 5;
    const N: u32 = 6;
    const I: u32 = 7;
    const B: u32 = 8;
    const V: u32 = 9;
    const D: u32 = 10;
    ins.local_get(0);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(N);
    ins.i32_const(0);
    ins.local_set(I);
    // An optional `+`.
    ins.local_get(N);
    ins.if_(BlockType::Empty);
    ins.local_get(0);
    ins.i32_load8_u(mem(HDR + 4, 1));
    ins.i32_const('+' as i32);
    ins.i32_eq();
    ins.local_set(I);
    ins.end();
    ins.local_get(I);
    ins.local_get(N);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    ins.local_get(NONE);
    ins.return_();
    ins.end();
    ins.i64_const(0);
    ins.local_set(V);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(I);
    ins.local_get(N);
    ins.i32_ge_u();
    ins.br_if(1);
    ins.local_get(0);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
    ins.local_get(I);
    ins.i32_add();
    ins.i32_load8_u(mem(0, 1));
    ins.local_set(B);
    ins.local_get(B);
    ins.i32_const('0' as i32);
    ins.i32_lt_u();
    ins.local_get(B);
    ins.i32_const('9' as i32);
    ins.i32_gt_u();
    ins.i32_or();
    ins.if_(BlockType::Empty);
    ins.local_get(NONE);
    ins.return_();
    ins.end();
    ins.local_get(B);
    ins.i32_const('0' as i32);
    ins.i32_sub();
    ins.i64_extend_i32_u();
    ins.local_set(D);
    // `v * 10 + d <= max` exactly when `v <= (max - d) / 10`, so the value never wraps.
    ins.local_get(V);
    ins.local_get(MAX);
    ins.local_get(D);
    ins.i64_sub();
    ins.i64_const(10);
    ins.i64_div_u();
    ins.i64_gt_u();
    ins.if_(BlockType::Empty);
    ins.local_get(NONE);
    ins.return_();
    ins.end();
    ins.local_get(V);
    ins.i64_const(10);
    ins.i64_mul();
    ins.local_get(D);
    ins.i64_add();
    ins.local_set(V);
    ins.local_get(I);
    ins.i32_const(1);
    ins.i32_add();
    ins.local_set(I);
    ins.br(0);
    ins.end();
    ins.end();
    ins.i32_const(1);
    ins.local_get(SOME);
    ins.call(rt(b, "alloc"));
    ins.local_set(P);
    // A block without parameters does not see the stack below it, so each arm pushes `p`.
    ins.local_get(WIDE);
    ins.if_(BlockType::Empty);
    ins.local_get(P);
    ins.local_get(V);
    ins.i64_store(mem(HDR, 8));
    ins.else_();
    ins.local_get(P);
    ins.local_get(V);
    ins.i32_wrap_i64();
    ins.i32_store(mem(HDR, 4));
    ins.end();
    ins.local_get(P);
}
