//! Strings, lists and UTF-8 helpers.

use super::*;

pub(in crate::emit::runtime) const FUNCS: &[Sig] = &[
    ("str_new", &[ValType::I64], &[ValType::I32]),
    ("str_eq", &[ValType::I32, ValType::I32], &[ValType::I32]),
    ("str_cmp", &[ValType::I32, ValType::I32], &[ValType::I32]),
    ("str_append", &[ValType::I32, ValType::I32], &[ValType::I32]),
    ("str_byte_size", &[ValType::I32], &[ValType::I32]),
    (
        "str_contains",
        &[ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    (
        "str_starts_with",
        &[ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    (
        "str_ends_with",
        &[ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    (
        "str_find",
        &[ValType::I32, ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    (
        "str_slice",
        &[ValType::I32, ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    ("str_split", &[ValType::I32, ValType::I32], &[ValType::I32]),
    ("str_join", &[ValType::I32, ValType::I32], &[ValType::I32]),
    ("str_trim", &[ValType::I32], &[ValType::I32]),
    ("str_code_points", &[ValType::I32], &[ValType::I32]),
    (
        "copy_range",
        &[
            ValType::I32,
            ValType::I32,
            ValType::I32,
            ValType::I32,
            ValType::I32,
        ],
        &[],
    ),
    (
        "cons",
        &[ValType::I32, ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    ("utf8_len", &[ValType::I32], &[ValType::I32]),
    ("utf8_cp", &[ValType::I32, ValType::I32], &[ValType::I32]),
    ("is_white_space", &[ValType::I32], &[ValType::I32]),
];

/// An append that consumes its first part (`Builder::owned_append`). A module of its own, appended
/// after every other one: a program without such an append keeps the function indices and the bytes
/// it had.
pub(in crate::emit::runtime) const OWNED_APPEND_FUNCS: &[Sig] = &[
    (
        "str_reserve_owned",
        &[ValType::I32, ValType::I64],
        &[ValType::I32],
    ),
    (
        "str_put",
        &[ValType::I32, ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    (
        "str_finish_owned",
        &[ValType::I32, ValType::I32, ValType::I32],
        &[],
    ),
];

/// Asks every function, because the state machine of an unreachable one is emitted too.
pub(in crate::emit::runtime) fn owned_append_used(b: &Builder) -> bool {
    b.m.functions.iter().any(|(_, f)| {
        f.seqs.iter().any(|(_, seq)| {
            (0..seq.stmts.len()).any(|i| owned_append(f, &seq.stmts[i..]).is_some())
        })
    })
}

pub(in crate::emit::runtime) fn locals(name: &str) -> Vec<(u32, ValType)> {
    match name {
        "str_new" => i32s(2),                           // p, n
        "str_eq" => i32s(3),                            // la, lb, i
        "str_cmp" => i32s(6),                           // la, lb, n, i, x, y
        "str_append" => i32s(4),                        // la, lb, p, off
        "str_reserve_owned" => i32s(3),                 // la, p, zero
        "str_put" => i32s(1),                           // len
        "str_starts_with" | "str_ends_with" => i32s(3), // n, m, i
        // n, m, i, j, first (i32) / spread, zero (i64)
        "str_find" => vec![(5, ValType::I32), (2, ValType::I64)],
        "str_slice" => i32s(1), // p
        // head, last, start, n, m, at, seg, cell, first (i32) / spread, zero (i64)
        "str_split" => vec![(9, ValType::I32), (2, ValType::I64)],
        // total (i64), p, first, out, pos, len, head, sep_len
        "str_join" => vec![(1, ValType::I64), (7, ValType::I32)],
        "str_trim" => i32s(6),        // n, start, end, at, cp, b
        "str_code_points" => i32s(6), // head, last, i, n, cp, cell
        "cons" => i32s(1),            // p
        "utf8_cp" => i32s(4),         // b0, b1, b2, b3
        "is_white_space" => i32s(1),  // acc
        _ => Vec::new(),
    }
}

pub(in crate::emit::runtime) fn emit(
    b: &mut Builder,
    name: &str,
    ins: &mut InstructionSink,
) -> bool {
    match name {
        "str_new" => str_new(b, ins),
        "str_eq" => str_eq(ins),
        "str_cmp" => str_cmp(ins),
        "str_append" => str_append(b, ins),
        "str_reserve_owned" => str_reserve_owned(b, ins),
        "str_put" => str_put(ins),
        "str_finish_owned" => str_finish_owned(b, ins),
        "str_byte_size" => str_byte_size(ins),
        "str_contains" => str_contains(b, ins),
        "str_starts_with" => str_starts_with(ins),
        "str_ends_with" => str_ends_with(ins),
        "str_find" => str_find(ins),
        "str_slice" => str_slice(b, ins),
        "str_split" => str_split(b, ins),
        "str_join" => str_join(b, ins),
        "str_trim" => str_trim(b, ins),
        "str_code_points" => str_code_points(b, ins),
        "copy_range" => copy_range(ins),
        "cons" => cons(b, ins),
        "utf8_len" => utf8_len(ins),
        "utf8_cp" => utf8_cp(ins),
        "is_white_space" => is_white_space(ins),
        _ => return false,
    }
    true
}

// ---- strings ----

/// The largest byte length a string can hold. The block `alloc` makes is
/// `((len + HDR + 4 + 7) >> 3) * 8 + HDR` bytes, and the allocator computes that in an i32: a
/// length near 2^32 would wrap the block size to a small value and let the copy write past it.
/// The bound leaves room for the header and the alignment the block size adds.
const MAX_STR_BYTES: i64 = u32::MAX as i64 - 64;

/// `str_new(len)`: a new string with room for `len` bytes.
///
/// `len` is an i64 because the sum of the parts of a concatenation or join can pass 2^32. A
/// length past [`MAX_STR_BYTES`] is out of memory, like a failed `heap_reserve`: the block size
/// would otherwise wrap in `alloc`, the header would hold a tiny length and the copy would write
/// past the block. The runtime writes the line and traps (issue #859). After the check the length
/// wraps to the i32 the header stores; a string length is always read back as unsigned.
fn str_new(b: &mut Builder, ins: &mut InstructionSink) {
    const P: u32 = 1;
    const N: u32 = 2;
    let empty = b.string_literal(b"");
    ins.local_get(0);
    ins.i64_eqz();
    ins.if_(BlockType::Empty);
    ins.i32_const(empty as i32);
    ins.return_();
    ins.end();
    ins.local_get(0);
    ins.i64_const(MAX_STR_BYTES);
    ins.i64_gt_u();
    ins.if_(BlockType::Empty);
    super::alloc::out_of_memory_loud(b, ins);
    ins.end();
    ins.local_get(0);
    ins.i32_wrap_i64();
    ins.local_set(N);
    // Payload after `HDR` is the 4-byte length plus `N` bytes, rounded up to 8-byte slots:
    // `(N + 4 + 7) >> 3`. `alloc` adds `HDR` bytes for the object header.
    ins.local_get(N);
    ins.i32_const(4 + 7);
    ins.i32_add();
    ins.i32_const(3);
    ins.i32_shr_u();
    ins.global_get(G_STRDESC);
    ins.call(rt(b, "alloc"));
    ins.local_tee(P);
    ins.local_get(N);
    ins.i32_store(mem(HDR, 4));
    // A reused object may still hold the free list's link in `aux`; a live string starts with no
    // self-reference marker (see `constant.rs`).
    ins.local_get(P);
    ins.i32_const(0);
    ins.i32_store(mem(4, 4));
    ins.local_get(P);
}

fn str_eq(ins: &mut InstructionSink) {
    const LA: u32 = 2;
    const LB: u32 = 3;
    const I: u32 = 4;
    ins.local_get(0);
    ins.local_get(1);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    ins.i32_const(1);
    ins.return_();
    ins.end();
    ins.local_get(0);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(LA);
    ins.local_get(1);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(LB);
    ins.local_get(LA);
    ins.local_get(LB);
    ins.i32_ne();
    ins.if_(BlockType::Empty);
    ins.i32_const(0);
    ins.return_();
    ins.end();
    ins.i32_const(0);
    ins.local_set(I);
    // Compare 8 bytes at a time, then 4, then byte tail.
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(I);
    ins.i32_const(8);
    ins.i32_add();
    ins.local_get(LA);
    ins.i32_gt_u();
    ins.br_if(1);
    ins.local_get(0);
    ins.local_get(I);
    ins.i32_add();
    ins.i64_load(mem(HDR + 4, 1));
    ins.local_get(1);
    ins.local_get(I);
    ins.i32_add();
    ins.i64_load(mem(HDR + 4, 1));
    ins.i64_ne();
    ins.if_(BlockType::Empty);
    ins.i32_const(0);
    ins.return_();
    ins.end();
    ins.local_get(I);
    ins.i32_const(8);
    ins.i32_add();
    ins.local_set(I);
    ins.br(0);
    ins.end();
    ins.end();
    ins.local_get(I);
    ins.i32_const(4);
    ins.i32_add();
    ins.local_get(LA);
    ins.i32_le_u();
    ins.if_(BlockType::Empty);
    ins.local_get(0);
    ins.local_get(I);
    ins.i32_add();
    ins.i32_load(mem(HDR + 4, 1));
    ins.local_get(1);
    ins.local_get(I);
    ins.i32_add();
    ins.i32_load(mem(HDR + 4, 1));
    ins.i32_ne();
    ins.if_(BlockType::Empty);
    ins.i32_const(0);
    ins.return_();
    ins.end();
    ins.local_get(I);
    ins.i32_const(4);
    ins.i32_add();
    ins.local_set(I);
    ins.end();
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(I);
    ins.local_get(LA);
    ins.i32_ge_u();
    ins.br_if(1);
    ins.local_get(0);
    ins.local_get(I);
    ins.i32_add();
    ins.i32_load8_u(mem(HDR + 4, 1));
    ins.local_get(1);
    ins.local_get(I);
    ins.i32_add();
    ins.i32_load8_u(mem(HDR + 4, 1));
    ins.i32_ne();
    ins.if_(BlockType::Empty);
    ins.i32_const(0);
    ins.return_();
    ins.end();
    ins.local_get(I);
    ins.i32_const(1);
    ins.i32_add();
    ins.local_set(I);
    ins.br(0);
    ins.end();
    ins.end();
    ins.i32_const(1);
}

fn str_cmp(ins: &mut InstructionSink) {
    const LA: u32 = 2;
    const LB: u32 = 3;
    const N: u32 = 4;
    const I: u32 = 5;
    const X: u32 = 6;
    const Y: u32 = 7;
    ins.local_get(0);
    ins.local_get(1);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    ins.i32_const(0);
    ins.return_();
    ins.end();
    ins.local_get(0);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(LA);
    ins.local_get(1);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(LB);
    ins.local_get(LA);
    ins.local_get(LB);
    ins.local_get(LA);
    ins.local_get(LB);
    ins.i32_lt_u();
    ins.select();
    ins.local_set(N);
    ins.i32_const(0);
    ins.local_set(I);
    // Skip matching 8-byte prefixes, then find the first differing byte in order.
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(I);
    ins.i32_const(8);
    ins.i32_add();
    ins.local_get(N);
    ins.i32_gt_u();
    ins.br_if(1);
    ins.local_get(0);
    ins.local_get(I);
    ins.i32_add();
    ins.i64_load(mem(HDR + 4, 1));
    ins.local_get(1);
    ins.local_get(I);
    ins.i32_add();
    ins.i64_load(mem(HDR + 4, 1));
    ins.i64_ne();
    ins.br_if(1);
    ins.local_get(I);
    ins.i32_const(8);
    ins.i32_add();
    ins.local_set(I);
    ins.br(0);
    ins.end();
    ins.end();
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(I);
    ins.local_get(N);
    ins.i32_ge_u();
    ins.br_if(1);
    ins.local_get(0);
    ins.local_get(I);
    ins.i32_add();
    ins.i32_load8_u(mem(HDR + 4, 1));
    ins.local_set(X);
    ins.local_get(1);
    ins.local_get(I);
    ins.i32_add();
    ins.i32_load8_u(mem(HDR + 4, 1));
    ins.local_set(Y);
    ins.local_get(X);
    ins.local_get(Y);
    ins.i32_ne();
    ins.if_(BlockType::Empty);
    ins.local_get(X);
    ins.local_get(Y);
    ins.i32_sub();
    ins.return_();
    ins.end();
    ins.local_get(I);
    ins.i32_const(1);
    ins.i32_add();
    ins.local_set(I);
    ins.br(0);
    ins.end();
    ins.end();
    ins.local_get(LA);
    ins.local_get(LB);
    ins.i32_sub();
}

fn str_append(b: &mut Builder, ins: &mut InstructionSink) {
    const LA: u32 = 2;
    const LB: u32 = 3;
    const P: u32 = 4;
    const OFF: u32 = 5;
    ins.local_get(0);
    ins.i32_load(mem(HDR, 4));
    ins.local_tee(LA);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.local_get(1);
    ins.call(rt(b, "dup"));
    ins.local_get(1);
    ins.return_();
    ins.end();
    ins.local_get(1);
    ins.i32_load(mem(HDR, 4));
    ins.local_tee(LB);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.local_get(0);
    ins.call(rt(b, "dup"));
    ins.local_get(0);
    ins.return_();
    ins.end();
    ins.local_get(LA);
    ins.i64_extend_i32_u();
    ins.local_get(LB);
    ins.i64_extend_i32_u();
    ins.i64_add();
    ins.call(rt(b, "str_new"));
    ins.local_set(P);
    ins.i32_const(0);
    ins.local_set(OFF);
    copy_bytes(ins, P, OFF, 0, LA);
    ins.local_get(LA);
    ins.local_set(OFF);
    copy_bytes(ins, P, OFF, 1, LB);
    ins.local_get(P);
}

/// `str_reserve_owned(a, total)`: a string that starts with the bytes of `a` and has room for
/// `total`. It is `a` when nothing else holds it and its block has room, and a new string otherwise.
///
/// A uniquely owned `a` moves to a block of at least twice its length, so a loop that appends to an
/// accumulator copies each byte a constant number of times. `str_new` refuses a doubled length past
/// `MAX_STR_BYTES`: `a` and any result would then take more than the whole memory.
fn str_reserve_owned(b: &mut Builder, ins: &mut InstructionSink) {
    const LA: u32 = 2;
    const P: u32 = 3;
    const ZERO: u32 = 4;
    let twice = |ins: &mut InstructionSink| {
        ins.local_get(LA);
        ins.i64_extend_i32_u();
        ins.i64_const(1);
        ins.i64_shl();
    };
    ins.local_get(0);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(LA);
    ins.local_get(0);
    ins.i32_load(mem(0, 4));
    ins.i32_const(1);
    ins.i32_eq();
    ins.if_(BlockType::Result(ValType::I64));
    super::alloc::block_size(b, ins, 0);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_sub();
    ins.i64_extend_i32_u();
    ins.local_get(1);
    ins.i64_ge_u();
    ins.if_(BlockType::Empty);
    ins.local_get(0);
    ins.return_();
    ins.end();
    ins.local_get(1);
    twice(ins);
    ins.local_get(1);
    twice(ins);
    ins.i64_gt_u();
    ins.select();
    ins.else_();
    ins.local_get(1);
    ins.end();
    ins.call(rt(b, "str_new"));
    ins.local_set(P);
    copy_bytes(ins, P, ZERO, 0, LA);
    ins.local_get(P);
}

/// `str_put(off, p, part)`: copies the bytes of `part` to `p` from the byte `off`, and returns the
/// offset after them.
fn str_put(ins: &mut InstructionSink) {
    const LEN: u32 = 3;
    ins.local_get(2);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(LEN);
    copy_bytes(ins, 1, 0, 2, LEN);
    ins.local_get(0);
    ins.local_get(LEN);
    ins.i32_add();
}

/// `str_finish_owned(total, p, a)`: gives `p` its length, and releases `a` unless it is `p`.
fn str_finish_owned(b: &mut Builder, ins: &mut InstructionSink) {
    ins.local_get(1);
    ins.local_get(0);
    ins.i32_store(mem(HDR, 4));
    ins.local_get(1);
    ins.local_get(2);
    ins.i32_ne();
    ins.if_(BlockType::Empty);
    ins.local_get(2);
    ins.call(rt(b, "drop"));
    ins.end();
}

/// Copies `len` bytes of the source string `src` (a local) to the string `dst` (a local) starting
/// at the byte offset in `off` (a local).
///
/// The destination range holds no live bytes in any caller, so the regions do not overlap;
/// `memory.copy` also has memmove semantics in case they ever do.
fn copy_bytes(ins: &mut InstructionSink, dst: u32, off: u32, src: u32, len: u32) {
    ins.local_get(dst);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
    ins.local_get(off);
    ins.i32_add();
    ins.local_get(src);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
    ins.local_get(len);
    ins.memory_copy(0, 0);
}

fn str_byte_size(ins: &mut InstructionSink) {
    ins.local_get(0);
    ins.i32_load(mem(HDR, 4));
}

/// `String.contains(s, sub)`: a substring (the same as matching code points, 16.2).
fn str_contains(b: &mut Builder, ins: &mut InstructionSink) {
    ins.local_get(0);
    ins.local_get(1);
    ins.i32_const(0);
    ins.call(rt(b, "str_find"));
    ins.i32_const(0);
    ins.i32_ge_s();
}

fn str_starts_with(ins: &mut InstructionSink) {
    const N: u32 = 2;
    const M: u32 = 3;
    const I: u32 = 4;
    ins.local_get(0);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(N);
    ins.local_get(1);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(M);
    ins.local_get(M);
    ins.local_get(N);
    ins.i32_gt_u();
    ins.if_(BlockType::Empty);
    ins.i32_const(0);
    ins.return_();
    ins.end();
    ins.i32_const(0);
    ins.local_set(I);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(I);
    ins.i32_const(8);
    ins.i32_add();
    ins.local_get(M);
    ins.i32_gt_u();
    ins.br_if(1);
    ins.local_get(0);
    ins.local_get(I);
    ins.i32_add();
    ins.i64_load(mem(HDR + 4, 1));
    ins.local_get(1);
    ins.local_get(I);
    ins.i32_add();
    ins.i64_load(mem(HDR + 4, 1));
    ins.i64_ne();
    ins.if_(BlockType::Empty);
    ins.i32_const(0);
    ins.return_();
    ins.end();
    ins.local_get(I);
    ins.i32_const(8);
    ins.i32_add();
    ins.local_set(I);
    ins.br(0);
    ins.end();
    ins.end();
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(I);
    ins.local_get(M);
    ins.i32_ge_u();
    ins.br_if(1);
    byte_at(ins, 0, I, 0);
    byte_at(ins, 1, I, 0);
    ins.i32_ne();
    ins.if_(BlockType::Empty);
    ins.i32_const(0);
    ins.return_();
    ins.end();
    ins.local_get(I);
    ins.i32_const(1);
    ins.i32_add();
    ins.local_set(I);
    ins.br(0);
    ins.end();
    ins.end();
    ins.i32_const(1);
}

fn str_ends_with(ins: &mut InstructionSink) {
    const N: u32 = 2;
    const M: u32 = 3;
    const I: u32 = 4;
    ins.local_get(0);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(N);
    ins.local_get(1);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(M);
    ins.local_get(M);
    ins.local_get(N);
    ins.i32_gt_u();
    ins.if_(BlockType::Empty);
    ins.i32_const(0);
    ins.return_();
    ins.end();
    // Reuse `N` as `s + (n - m)` so each load only adds `i` and folds `HDR + 4`.
    ins.local_get(0);
    ins.local_get(N);
    ins.local_get(M);
    ins.i32_sub();
    ins.i32_add();
    ins.local_set(N);
    ins.i32_const(0);
    ins.local_set(I);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(I);
    ins.i32_const(8);
    ins.i32_add();
    ins.local_get(M);
    ins.i32_gt_u();
    ins.br_if(1);
    ins.local_get(N);
    ins.local_get(I);
    ins.i32_add();
    ins.i64_load(mem(HDR + 4, 1));
    ins.local_get(1);
    ins.local_get(I);
    ins.i32_add();
    ins.i64_load(mem(HDR + 4, 1));
    ins.i64_ne();
    ins.if_(BlockType::Empty);
    ins.i32_const(0);
    ins.return_();
    ins.end();
    ins.local_get(I);
    ins.i32_const(8);
    ins.i32_add();
    ins.local_set(I);
    ins.br(0);
    ins.end();
    ins.end();
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(I);
    ins.local_get(M);
    ins.i32_ge_u();
    ins.br_if(1);
    byte_at(ins, N, I, 0);
    byte_at(ins, 1, I, 0);
    ins.i32_ne();
    ins.if_(BlockType::Empty);
    ins.i32_const(0);
    ins.return_();
    ins.end();
    ins.local_get(I);
    ins.i32_const(1);
    ins.i32_add();
    ins.local_set(I);
    ins.br(0);
    ins.end();
    ins.end();
    ins.i32_const(1);
}

/// Pushes the byte at byte offset `extra + local[i]` of the string in local `str` (bytes start at
/// offset 20).
fn byte_at(ins: &mut InstructionSink, str: u32, i: u32, extra: u32) {
    ins.local_get(str);
    ins.local_get(i);
    ins.i32_add();
    ins.i32_load8_u(mem(HDR + 4 + extra, 1));
}

/// `str_find(s, sub, from)`: the byte offset of the first `sub` at or after `from`, or -1.
///
/// The scan skips starts whose first byte differs from `sub[0]` eight bytes at a time via an `i64`
/// load and SWAR zero-byte detection, returning immediately for 1-byte needles and confirming from
/// `j = 1` for longer needles.
fn str_find(ins: &mut InstructionSink) {
    const N: u32 = 3;
    const M: u32 = 4;
    const I: u32 = 5;
    const J: u32 = 6;
    const FIRST: u32 = 7;
    const SPREAD: u32 = 8; // i64
    const ZERO: u32 = 9; // i64
    const ONES: i64 = 0x0101_0101_0101_0101u64 as i64;
    const HIGHS: i64 = 0x8080_8080_8080_8080u64 as i64;
    ins.local_get(0);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(N);
    ins.local_get(1);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(M);
    ins.local_get(M);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.local_get(2);
    ins.return_();
    ins.end();
    ins.local_get(M);
    ins.local_get(N);
    ins.i32_gt_u();
    ins.if_(BlockType::Empty);
    ins.i32_const(-1);
    ins.return_();
    ins.end();
    ins.local_get(1);
    ins.i32_load8_u(mem(HDR + 4, 1));
    ins.local_tee(FIRST);
    // `sub[0]` repeated in all eight bytes of an i64.
    ins.i64_extend_i32_u();
    ins.i64_const(ONES);
    ins.i64_mul();
    ins.local_set(SPREAD);
    ins.local_get(2);
    ins.local_set(I);
    ins.block(BlockType::Empty); // OUTER: the scan, left when no start is left
    ins.loop_(BlockType::Empty); // SCAN
    ins.local_get(I);
    ins.local_get(M);
    ins.i32_add();
    ins.local_get(N);
    ins.i32_gt_u();
    ins.br_if(1);
    ins.block(BlockType::Empty); // AFTER_SCAN: the candidate `i` is ready
    // 8-byte SWAR skip. Leaves at `i + 8 > n` for the byte-wise tail.
    ins.block(BlockType::Empty); // WORD_OUT
    ins.loop_(BlockType::Empty); // WORD
    ins.local_get(I);
    ins.i32_const(8);
    ins.i32_add();
    ins.local_get(N);
    ins.i32_gt_u();
    ins.br_if(1);
    ins.local_get(0);
    ins.local_get(I);
    ins.i32_add();
    ins.i64_load(mem(HDR + 4, 1));
    ins.local_get(SPREAD);
    ins.i64_xor();
    ins.local_tee(ZERO);
    ins.i64_const(ONES);
    ins.i64_sub();
    ins.local_get(ZERO);
    ins.i64_const(-1);
    ins.i64_xor();
    ins.i64_and();
    ins.i64_const(HIGHS);
    ins.i64_and();
    ins.local_tee(ZERO);
    ins.i64_eqz();
    ins.if_(BlockType::Empty);
    ins.local_get(I);
    ins.i32_const(8);
    ins.i32_add();
    ins.local_set(I);
    ins.br(1); // continue WORD
    ins.end();
    ins.local_get(I);
    ins.local_get(ZERO);
    ins.i64_ctz();
    ins.i32_wrap_i64();
    ins.i32_const(3);
    ins.i32_shr_u();
    ins.i32_add();
    ins.local_set(I);
    ins.br(2); // leave AFTER_SCAN: confirm the candidate
    ins.end(); // WORD
    ins.end(); // WORD_OUT
    // Byte-wise tail where an 8-byte load would leave the bytes of `s`.
    ins.block(BlockType::Empty); // TAIL_OUT
    ins.loop_(BlockType::Empty); // TAIL
    ins.local_get(I);
    ins.local_get(M);
    ins.i32_add();
    ins.local_get(N);
    ins.i32_gt_u();
    ins.br_if(1);
    byte_at(ins, 0, I, 0);
    ins.local_get(FIRST);
    ins.i32_ne();
    ins.if_(BlockType::Empty);
    ins.local_get(I);
    ins.i32_const(1);
    ins.i32_add();
    ins.local_set(I);
    ins.br(1); // continue TAIL
    ins.end();
    ins.br(1); // leave TAIL_OUT: confirm the candidate
    ins.end(); // TAIL
    ins.end(); // TAIL_OUT
    ins.end(); // AFTER_SCAN
    // Confirm `sub` at `i`. The candidate can be past the last start when the word scan found it.
    ins.local_get(I);
    ins.local_get(M);
    ins.i32_add();
    ins.local_get(N);
    ins.i32_gt_u();
    ins.br_if(1);
    // 1-byte needle already matched `first`.
    ins.local_get(M);
    ins.i32_const(1);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    ins.local_get(I);
    ins.return_();
    ins.end();
    ins.i32_const(1);
    ins.local_set(J);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(J);
    ins.local_get(M);
    ins.i32_ge_u();
    ins.if_(BlockType::Empty);
    ins.local_get(I);
    ins.return_();
    ins.end();
    ins.local_get(0);
    ins.local_get(I);
    ins.i32_add();
    ins.local_get(J);
    ins.i32_add();
    ins.i32_load8_u(mem(HDR + 4, 1));
    byte_at(ins, 1, J, 0);
    ins.i32_ne();
    ins.if_(BlockType::Empty);
    ins.br(2);
    ins.end();
    ins.local_get(J);
    ins.i32_const(1);
    ins.i32_add();
    ins.local_set(J);
    ins.br(0);
    ins.end();
    ins.end();
    ins.local_get(I);
    ins.i32_const(1);
    ins.i32_add();
    ins.local_set(I);
    ins.br(0);
    ins.end(); // SCAN
    ins.end(); // OUTER
    ins.i32_const(-1);
}

/// Copies `len` bytes from `src + 20 + src_off` to `dst + 20 + dst_off`.
///
/// `memory.copy` is memmove, so a source and destination range of the same string may overlap.
fn copy_range(ins: &mut InstructionSink) {
    ins.local_get(0);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
    ins.local_get(1);
    ins.i32_add();
    ins.local_get(2);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
    ins.local_get(3);
    ins.i32_add();
    ins.local_get(4);
    ins.memory_copy(0, 0);
}

/// `str_slice(s, off, len)`: a new string of `len` bytes of `s` from byte `off`.
fn str_slice(b: &mut Builder, ins: &mut InstructionSink) {
    const P: u32 = 3;
    ins.local_get(2);
    ins.i64_extend_i32_u();
    ins.call(rt(b, "str_new"));
    ins.local_set(P);
    ins.local_get(2);
    ins.if_(BlockType::Empty);
    ins.local_get(P);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
    ins.local_get(0);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
    ins.local_get(1);
    ins.i32_add();
    ins.local_get(2);
    ins.memory_copy(0, 0);
    ins.end();
    ins.local_get(P);
}

/// A list cell `{head, tail}` (the head as a word).
fn cons(b: &mut Builder, ins: &mut InstructionSink) {
    const P: u32 = 3;
    ins.i32_const(2);
    ins.local_get(2);
    ins.call(rt(b, "alloc"));
    ins.local_set(P);
    ins.local_get(P);
    ins.local_get(0);
    ins.i32_store(mem(HDR, 4));
    ins.local_get(P);
    ins.local_get(1);
    ins.i32_store(mem(HDR + 8, 4));
    ins.local_get(P);
}

/// `String.split(s, sep)`. An empty separator splits per grapheme cluster, like `String.chars`
/// (16.2). A 1-byte separator runs an inline 8-byte SWAR scan + direct slice copy to avoid calling
/// `str_find` and `str_slice` per segment.
fn str_split(b: &mut Builder, ins: &mut InstructionSink) {
    const HEAD: u32 = 2;
    const LAST: u32 = 3;
    const START: u32 = 4;
    const N: u32 = 5;
    const M: u32 = 6;
    const AT: u32 = 7;
    const SEG: u32 = 8;
    const CELL: u32 = 9;
    const FIRST: u32 = 10;
    const SPREAD: u32 = 11; // i64
    const ZERO: u32 = 12; // i64
    const ONES: i64 = 0x0101_0101_0101_0101u64 as i64;
    const HIGHS: i64 = 0x8080_8080_8080_8080u64 as i64;
    let cons_ref = b.cons_ref_desc;
    ins.local_get(0);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(N);
    ins.local_get(1);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(M);
    ins.local_get(M);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.local_get(0);
    ins.call(rt(b, "str_grapheme_chars"));
    ins.return_();
    ins.end();
    ins.i32_const(0);
    ins.local_set(HEAD);
    ins.i32_const(0);
    ins.local_set(LAST);
    ins.i32_const(0);
    ins.local_set(START);
    // Fast path for a 1-byte separator (e.g. " ", ",", "\n", "=").
    ins.local_get(M);
    ins.i32_const(1);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    ins.local_get(1);
    ins.i32_load8_u(mem(HDR + 4, 1));
    ins.local_tee(FIRST);
    ins.i64_extend_i32_u();
    ins.i64_const(ONES);
    ins.i64_mul();
    ins.local_set(SPREAD);
    ins.block(BlockType::Empty); // SPLIT_OUT
    ins.loop_(BlockType::Empty); // SPLIT
    ins.local_get(START);
    ins.local_set(AT);
    ins.block(BlockType::Empty); // FOUND
    // 8-byte SWAR scan for `FIRST`.
    ins.block(BlockType::Empty); // SWAR_OUT
    ins.loop_(BlockType::Empty); // SWAR
    ins.local_get(AT);
    ins.i32_const(8);
    ins.i32_add();
    ins.local_get(N);
    ins.i32_gt_u();
    ins.br_if(1);
    ins.local_get(0);
    ins.local_get(AT);
    ins.i32_add();
    ins.i64_load(mem(HDR + 4, 1));
    ins.local_get(SPREAD);
    ins.i64_xor();
    ins.local_tee(ZERO);
    ins.i64_const(ONES);
    ins.i64_sub();
    ins.local_get(ZERO);
    ins.i64_const(-1);
    ins.i64_xor();
    ins.i64_and();
    ins.i64_const(HIGHS);
    ins.i64_and();
    ins.local_tee(ZERO);
    ins.i64_eqz();
    ins.if_(BlockType::Empty);
    ins.local_get(AT);
    ins.i32_const(8);
    ins.i32_add();
    ins.local_set(AT);
    ins.br(1); // continue SWAR
    ins.end();
    ins.local_get(AT);
    ins.local_get(ZERO);
    ins.i64_ctz();
    ins.i32_wrap_i64();
    ins.i32_const(3);
    ins.i32_shr_u();
    ins.i32_add();
    ins.local_set(AT);
    ins.br(2); // break FOUND
    ins.end(); // SWAR
    ins.end(); // SWAR_OUT
    // Tail byte scan.
    ins.block(BlockType::Empty); // TAIL_OUT
    ins.loop_(BlockType::Empty); // TAIL
    ins.local_get(AT);
    ins.local_get(N);
    ins.i32_ge_u();
    ins.br_if(4); // break SPLIT_OUT: no more separators
    byte_at(ins, 0, AT, 0);
    ins.local_get(FIRST);
    ins.i32_eq();
    ins.br_if(1); // break TAIL_OUT -> FOUND
    ins.local_get(AT);
    ins.i32_const(1);
    ins.i32_add();
    ins.local_set(AT);
    ins.br(0);
    ins.end(); // TAIL
    ins.end(); // TAIL_OUT
    ins.end(); // FOUND
    // Allocate slice `[START, AT)` directly with `str_new` + `memory.copy`.
    ins.local_get(AT);
    ins.local_get(START);
    ins.i32_sub();
    ins.local_tee(M);
    ins.i64_extend_i32_u();
    ins.call(rt(b, "str_new"));
    ins.local_set(SEG);
    ins.local_get(M);
    ins.if_(BlockType::Empty);
    ins.local_get(SEG);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
    ins.local_get(0);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
    ins.local_get(START);
    ins.i32_add();
    ins.local_get(M);
    ins.memory_copy(0, 0);
    ins.end();
    ins.local_get(SEG);
    ins.i32_const(0);
    ins.i32_const(cons_ref as i32);
    ins.call(rt(b, "cons"));
    ins.local_set(CELL);
    append_cell(ins, HEAD, LAST, CELL);
    ins.local_get(CELL);
    ins.local_set(LAST);
    ins.local_get(AT);
    ins.i32_const(1);
    ins.i32_add();
    ins.local_set(START);
    ins.br(0);
    ins.end(); // SPLIT
    ins.end(); // SPLIT_OUT
    // Final segment `[START, N)`.
    ins.local_get(N);
    ins.local_get(START);
    ins.i32_sub();
    ins.local_tee(M);
    ins.i64_extend_i32_u();
    ins.call(rt(b, "str_new"));
    ins.local_set(SEG);
    ins.local_get(M);
    ins.if_(BlockType::Empty);
    ins.local_get(SEG);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
    ins.local_get(0);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
    ins.local_get(START);
    ins.i32_add();
    ins.local_get(M);
    ins.memory_copy(0, 0);
    ins.end();
    ins.local_get(SEG);
    ins.i32_const(0);
    ins.i32_const(cons_ref as i32);
    ins.call(rt(b, "cons"));
    ins.local_set(CELL);
    append_cell(ins, HEAD, LAST, CELL);
    ins.local_get(HEAD);
    ins.return_();
    ins.end();
    // General multi-byte separator path.
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(0);
    ins.local_get(1);
    ins.local_get(START);
    ins.call(rt(b, "str_find"));
    ins.local_set(AT);
    ins.local_get(AT);
    ins.i32_const(0);
    ins.i32_lt_s();
    ins.br_if(1);
    ins.local_get(0);
    ins.local_get(START);
    ins.local_get(AT);
    ins.local_get(START);
    ins.i32_sub();
    ins.call(rt(b, "str_slice"));
    ins.local_set(SEG);
    ins.local_get(SEG);
    ins.i32_const(0);
    ins.i32_const(cons_ref as i32);
    ins.call(rt(b, "cons"));
    ins.local_set(CELL);
    append_cell(ins, HEAD, LAST, CELL);
    ins.local_get(CELL);
    ins.local_set(LAST);
    ins.local_get(AT);
    ins.local_get(M);
    ins.i32_add();
    ins.local_set(START);
    ins.br(0);
    ins.end();
    ins.end();
    // The last segment.
    ins.local_get(0);
    ins.local_get(START);
    ins.local_get(N);
    ins.local_get(START);
    ins.i32_sub();
    ins.call(rt(b, "str_slice"));
    ins.local_set(SEG);
    ins.local_get(SEG);
    ins.i32_const(0);
    ins.i32_const(cons_ref as i32);
    ins.call(rt(b, "cons"));
    ins.local_set(CELL);
    append_cell(ins, HEAD, LAST, CELL);
    ins.local_get(HEAD);
}

/// Appends the cell in `cell` to the list whose head and last cells are `head` and `last`.
pub(in crate::emit::runtime) fn append_cell(
    ins: &mut InstructionSink,
    head: u32,
    last: u32,
    cell: u32,
) {
    ins.local_get(last);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.local_get(cell);
    ins.local_set(head);
    ins.else_();
    ins.local_get(last);
    ins.local_get(cell);
    ins.i32_store(mem(HDR + 8, 4));
    ins.end();
}

/// `String.join(parts, sep)`. The total is summed in i64: the parts of a join can add up past
/// 2^32, and `str_new` refuses a length no wasm32 string can hold (issue #859).
fn str_join(b: &mut Builder, ins: &mut InstructionSink) {
    const TOTAL: u32 = 2;
    const P: u32 = 3;
    const FIRST: u32 = 4;
    const OUT: u32 = 5;
    const POS: u32 = 6;
    const LEN: u32 = 7;
    const HEAD: u32 = 8;
    const SEP_LEN: u32 = 9;
    ins.local_get(1);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(SEP_LEN);
    // Pass 1: the total byte length.
    ins.i64_const(0);
    ins.local_set(TOTAL);
    ins.local_get(0);
    ins.local_set(P);
    ins.i32_const(1);
    ins.local_set(FIRST);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(P);
    ins.i32_eqz();
    ins.br_if(1);
    ins.local_get(P);
    ins.i32_load(mem(HDR, 4));
    ins.i32_load(mem(HDR, 4));
    ins.local_set(LEN);
    ins.local_get(TOTAL);
    ins.local_get(LEN);
    ins.i64_extend_i32_u();
    ins.i64_add();
    ins.local_set(TOTAL);
    ins.local_get(FIRST);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.local_get(TOTAL);
    ins.local_get(SEP_LEN);
    ins.i64_extend_i32_u();
    ins.i64_add();
    ins.local_set(TOTAL);
    ins.end();
    ins.i32_const(0);
    ins.local_set(FIRST);
    ins.local_get(P);
    ins.i32_load(mem(HDR + 8, 4));
    ins.local_set(P);
    ins.br(0);
    ins.end();
    ins.end();
    // Pass 2: allocate once and `memory.copy` directly.
    ins.local_get(TOTAL);
    ins.call(rt(b, "str_new"));
    ins.local_set(OUT);
    ins.local_get(TOTAL);
    ins.i64_eqz();
    ins.if_(BlockType::Empty);
    ins.local_get(OUT);
    ins.return_();
    ins.end();
    ins.i32_const(0);
    ins.local_set(POS);
    ins.local_get(0);
    ins.local_set(P);
    ins.i32_const(1);
    ins.local_set(FIRST);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(P);
    ins.i32_eqz();
    ins.br_if(1);
    ins.local_get(FIRST);
    ins.i32_eqz();
    ins.local_get(SEP_LEN);
    ins.i32_const(0);
    ins.i32_ne();
    ins.i32_and();
    ins.if_(BlockType::Empty);
    copy_bytes(ins, OUT, POS, 1, SEP_LEN);
    ins.local_get(POS);
    ins.local_get(SEP_LEN);
    ins.i32_add();
    ins.local_set(POS);
    ins.end();
    ins.local_get(P);
    ins.i32_load(mem(HDR, 4));
    ins.local_tee(HEAD);
    ins.i32_load(mem(HDR, 4));
    ins.local_tee(LEN);
    ins.if_(BlockType::Empty);
    copy_bytes(ins, OUT, POS, HEAD, LEN);
    ins.local_get(POS);
    ins.local_get(LEN);
    ins.i32_add();
    ins.local_set(POS);
    ins.end();
    ins.i32_const(0);
    ins.local_set(FIRST);
    ins.local_get(P);
    ins.i32_load(mem(HDR + 8, 4));
    ins.local_set(P);
    ins.br(0);
    ins.end();
    ins.end();
    ins.local_get(OUT);
}

/// `String.trim`: removes leading and trailing Unicode White_Space (16.2), with an inline ASCII
/// fast path before falling back to UTF-8 decoding.
fn str_trim(b: &mut Builder, ins: &mut InstructionSink) {
    const N: u32 = 1;
    const START: u32 = 2;
    const END: u32 = 3;
    const AT: u32 = 4;
    const CP: u32 = 5;
    const B: u32 = 6;
    ins.local_get(0);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(N);
    ins.i32_const(0);
    ins.local_set(START);
    // Leading white space.
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(START);
    ins.local_get(N);
    ins.i32_ge_u();
    ins.br_if(1);
    byte_at(ins, 0, START, 0);
    ins.local_tee(B);
    ins.i32_const(0x80);
    ins.i32_lt_u();
    ins.if_(BlockType::Empty);
    // ASCII fast path: space (0x20) or 0x09..=0x0D (`(b - 9) <=u 4`).
    ins.local_get(B);
    ins.i32_const(0x20);
    ins.i32_eq();
    ins.local_get(B);
    ins.i32_const(0x09);
    ins.i32_sub();
    ins.i32_const(4);
    ins.i32_le_u();
    ins.i32_or();
    ins.if_(BlockType::Empty);
    ins.local_get(START);
    ins.i32_const(1);
    ins.i32_add();
    ins.local_set(START);
    ins.br(2);
    ins.else_();
    ins.br(3);
    ins.end();
    ins.else_();
    ins.local_get(0);
    ins.local_get(START);
    ins.call(rt(b, "utf8_cp"));
    ins.local_set(CP);
    ins.local_get(CP);
    ins.call(rt(b, "is_white_space"));
    ins.i32_eqz();
    ins.br_if(2);
    ins.local_get(START);
    ins.local_get(B);
    ins.call(rt(b, "utf8_len"));
    ins.i32_add();
    ins.local_set(START);
    ins.br(1);
    ins.end();
    ins.end();
    ins.end();
    // Trailing white space.
    ins.local_get(N);
    ins.local_set(END);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(END);
    ins.local_get(START);
    ins.i32_le_u();
    ins.br_if(1);
    ins.local_get(END);
    ins.i32_const(1);
    ins.i32_sub();
    ins.local_set(AT);
    byte_at(ins, 0, AT, 0);
    ins.local_tee(B);
    ins.i32_const(0x80);
    ins.i32_lt_u();
    ins.if_(BlockType::Empty);
    ins.local_get(B);
    ins.i32_const(0x20);
    ins.i32_eq();
    ins.local_get(B);
    ins.i32_const(0x09);
    ins.i32_sub();
    ins.i32_const(4);
    ins.i32_le_u();
    ins.i32_or();
    ins.if_(BlockType::Empty);
    ins.local_get(AT);
    ins.local_set(END);
    ins.br(2);
    ins.else_();
    ins.br(3);
    ins.end();
    ins.else_();
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(AT);
    ins.local_get(START);
    ins.i32_le_u();
    ins.br_if(1);
    byte_at(ins, 0, AT, 0);
    ins.i32_const(-64);
    ins.i32_and();
    ins.i32_const(128);
    ins.i32_ne();
    ins.br_if(1);
    ins.local_get(AT);
    ins.i32_const(1);
    ins.i32_sub();
    ins.local_set(AT);
    ins.br(0);
    ins.end();
    ins.end();
    ins.local_get(0);
    ins.local_get(AT);
    ins.call(rt(b, "utf8_cp"));
    ins.local_set(CP);
    ins.local_get(CP);
    ins.call(rt(b, "is_white_space"));
    ins.i32_eqz();
    ins.br_if(2);
    ins.local_get(AT);
    ins.local_set(END);
    ins.br(1);
    ins.end();
    ins.end();
    ins.end();
    // Unchanged: give back the same string.
    ins.local_get(START);
    ins.i32_eqz();
    ins.local_get(END);
    ins.local_get(N);
    ins.i32_eq();
    ins.i32_and();
    ins.if_(BlockType::Empty);
    ins.local_get(0);
    ins.call(rt(b, "dup"));
    ins.local_get(0);
    ins.return_();
    ins.end();
    ins.local_get(0);
    ins.local_get(START);
    ins.local_get(END);
    ins.local_get(START);
    ins.i32_sub();
    ins.call(rt(b, "str_slice"));
}

/// `String.code_points`: a `List[Int]` of the code points.
fn str_code_points(b: &mut Builder, ins: &mut InstructionSink) {
    const HEAD: u32 = 1;
    const LAST: u32 = 2;
    const I: u32 = 3;
    const N: u32 = 4;
    const CP: u32 = 5;
    const CELL: u32 = 6;
    let cons_val = b.cons_val_desc;
    ins.i32_const(0);
    ins.local_set(HEAD);
    ins.i32_const(0);
    ins.local_set(LAST);
    ins.i32_const(0);
    ins.local_set(I);
    ins.local_get(0);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(N);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(I);
    ins.local_get(N);
    ins.i32_ge_u();
    ins.br_if(1);
    ins.local_get(0);
    ins.local_get(I);
    ins.call(rt(b, "utf8_cp"));
    ins.local_set(CP);
    ins.local_get(CP);
    ins.i32_const(0);
    ins.i32_const(cons_val as i32);
    ins.call(rt(b, "cons"));
    ins.local_set(CELL);
    append_cell(ins, HEAD, LAST, CELL);
    ins.local_get(CELL);
    ins.local_set(LAST);
    ins.local_get(I);
    ins.local_get(0);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
    ins.local_get(I);
    ins.i32_add();
    ins.i32_load8_u(mem(0, 1));
    ins.call(rt(b, "utf8_len"));
    ins.i32_add();
    ins.local_set(I);
    ins.br(0);
    ins.end();
    ins.end();
    ins.local_get(HEAD);
}

/// The length in bytes of the UTF-8 sequence whose first byte is the parameter.
fn utf8_len(ins: &mut InstructionSink) {
    ins.local_get(0);
    ins.i32_const(0x80);
    ins.i32_lt_u();
    ins.if_(BlockType::Result(ValType::I32));
    ins.i32_const(1);
    ins.else_();
    ins.local_get(0);
    ins.i32_const(0xE0);
    ins.i32_lt_u();
    ins.if_(BlockType::Result(ValType::I32));
    ins.i32_const(2);
    ins.else_();
    ins.local_get(0);
    ins.i32_const(0xF0);
    ins.i32_lt_u();
    ins.if_(BlockType::Result(ValType::I32));
    ins.i32_const(3);
    ins.else_();
    ins.i32_const(4);
    ins.end();
    ins.end();
    ins.end();
}

/// The code point of the UTF-8 sequence at byte offset `i` of the string.
fn utf8_cp(ins: &mut InstructionSink) {
    const B0: u32 = 2;
    const B1: u32 = 3;
    const B2: u32 = 4;
    const B3: u32 = 5;
    byte_at(ins, 0, 1, 0);
    ins.local_set(B0);
    ins.local_get(B0);
    ins.i32_const(0x80);
    ins.i32_lt_u();
    ins.if_(BlockType::Empty);
    ins.local_get(B0);
    ins.return_();
    ins.end();
    byte_at(ins, 0, 1, 1);
    ins.local_set(B1);
    ins.local_get(B0);
    ins.i32_const(0xE0);
    ins.i32_lt_u();
    ins.if_(BlockType::Empty);
    ins.local_get(B0);
    ins.i32_const(0x1F);
    ins.i32_and();
    ins.i32_const(6);
    ins.i32_shl();
    ins.local_get(B1);
    ins.i32_const(0x3F);
    ins.i32_and();
    ins.i32_or();
    ins.return_();
    ins.end();
    byte_at(ins, 0, 1, 2);
    ins.local_set(B2);
    ins.local_get(B0);
    ins.i32_const(0xF0);
    ins.i32_lt_u();
    ins.if_(BlockType::Empty);
    ins.local_get(B0);
    ins.i32_const(0x0F);
    ins.i32_and();
    ins.i32_const(12);
    ins.i32_shl();
    ins.local_get(B1);
    ins.i32_const(0x3F);
    ins.i32_and();
    ins.i32_const(6);
    ins.i32_shl();
    ins.i32_or();
    ins.local_get(B2);
    ins.i32_const(0x3F);
    ins.i32_and();
    ins.i32_or();
    ins.return_();
    ins.end();
    byte_at(ins, 0, 1, 3);
    ins.local_set(B3);
    ins.local_get(B0);
    ins.i32_const(0x07);
    ins.i32_and();
    ins.i32_const(18);
    ins.i32_shl();
    ins.local_get(B1);
    ins.i32_const(0x3F);
    ins.i32_and();
    ins.i32_const(12);
    ins.i32_shl();
    ins.i32_or();
    ins.local_get(B2);
    ins.i32_const(0x3F);
    ins.i32_and();
    ins.i32_const(6);
    ins.i32_shl();
    ins.i32_or();
    ins.local_get(B3);
    ins.i32_const(0x3F);
    ins.i32_and();
    ins.i32_or();
}

/// The Unicode White_Space property (the 25 characters of 16.2).
fn is_white_space(ins: &mut InstructionSink) {
    const ACC: u32 = 1;
    // 0x09..=0x0D
    ins.local_get(0);
    ins.i32_const(0x09);
    ins.i32_ge_u();
    ins.local_get(0);
    ins.i32_const(0x0D);
    ins.i32_le_u();
    ins.i32_and();
    ins.local_set(ACC);
    for k in [
        0x20, 0x85, 0xA0, 0x1680, 0x2028, 0x2029, 0x202F, 0x205F, 0x3000,
    ] {
        ins.local_get(ACC);
        ins.local_get(0);
        ins.i32_const(k);
        ins.i32_eq();
        ins.i32_or();
        ins.local_set(ACC);
    }
    // 0x2000..=0x200A
    ins.local_get(ACC);
    ins.local_get(0);
    ins.i32_const(0x2000);
    ins.i32_ge_u();
    ins.local_get(0);
    ins.i32_const(0x200A);
    ins.i32_le_u();
    ins.i32_and();
    ins.i32_or();
    ins.local_set(ACC);
    ins.local_get(ACC);
}
