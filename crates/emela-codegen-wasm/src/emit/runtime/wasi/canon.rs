//! The canonical ABI helpers of the host calls that return a `list` or a `string`
//! (`get-environment`, `get-arguments`, `get-directories`, `read-directory`): the exported `cabi_realloc` the host
//! allocates them with, and `str_from_raw`, which copies the host's bytes into a string object.
//! `Std.Env`, `Std.Process` and `Std.FileSystem` share them.

use super::*;

pub(in crate::emit::runtime) const FUNCS: &[Sig] = &[
    (
        "str_from_raw",
        &[ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
    (
        "cabi_realloc",
        &[ValType::I32, ValType::I32, ValType::I32, ValType::I32],
        &[ValType::I32],
    ),
];

pub(in crate::emit::runtime) fn locals(name: &str) -> Vec<(u32, ValType)> {
    match name {
        // the new string
        "str_from_raw" => i32s(1),
        // pointer, copy length
        "cabi_realloc" => i32s(2),
        _ => Vec::new(),
    }
}

pub(in crate::emit::runtime) fn used(b: &Builder) -> bool {
    b.uses_env()
        || b.uses_std_host(StdHost::is_args)
        || b.uses_std_host(StdHost::is_fs)
        || b.uses_std_host(StdHost::is_http)
}

pub(in crate::emit::runtime) fn emit(
    b: &mut Builder,
    name: &str,
    ins: &mut InstructionSink,
) -> bool {
    match name {
        "str_from_raw" => str_from_raw(b, ins),
        "cabi_realloc" => cabi_realloc(b, ins),
        _ => return false,
    }
    true
}

/// `str_from_raw(ptr, len)`: a new string object holding the host's bytes.
fn str_from_raw(b: &mut Builder, ins: &mut InstructionSink) {
    const DST: u32 = 2;
    ins.local_get(1);
    ins.i64_extend_i32_u();
    ins.call(rt(b, "str_new"));
    ins.local_set(DST);
    ins.local_get(DST);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
    ins.local_get(0);
    ins.local_get(1);
    ins.memory_copy(0, 0);
    ins.local_get(DST);
}

/// The canonical ABI's `cabi_realloc(old_ptr, old_size, align, new_size)`.
///
/// The run is bumped from the heap end rounded up to `align` only, so short host strings stay
/// packed; `alloc` rounds the heap end back up to 8 before the next object. Reallocation with a
/// live `old_ptr` copies the common bytes.
fn cabi_realloc(b: &mut Builder, ins: &mut InstructionSink) {
    const P: u32 = 4;
    const COPY: u32 = 5;

    // `realloc(_, _, _, 0)` frees.
    ins.local_get(3);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.i32_const(0);
    ins.return_();
    ins.end();
    // Shrinking in place.
    ins.local_get(0);
    ins.i32_eqz();
    ins.i32_eqz();
    ins.local_get(1);
    ins.local_get(3);
    ins.i32_ge_u();
    ins.i32_and();
    ins.if_(BlockType::Empty);
    ins.local_get(0);
    ins.return_();
    ins.end();
    // While the HTTP runtime reads a request, the host's strings go to its arena
    // (`runtime/wasi/http.rs`), as long as they fit.
    if let Some(http) = b.http_plan {
        ins.i32_const(http.arena_cur as i32);
        ins.i32_load(mem(0, 4));
        ins.if_(BlockType::Empty);
        ins.i32_const(http.arena_cur as i32);
        ins.i32_load(mem(0, 4));
        ins.local_get(2);
        ins.i32_add();
        ins.i32_const(1);
        ins.i32_sub();
        ins.i32_const(0);
        ins.local_get(2);
        ins.i32_sub();
        ins.i32_and();
        ins.local_set(P);
        ins.local_get(P);
        ins.local_get(3);
        ins.i32_add();
        ins.i32_const(http.arena_end as i32);
        ins.i32_load(mem(0, 4));
        ins.i32_le_u();
        ins.if_(BlockType::Empty);
        ins.i32_const(http.arena_cur as i32);
        ins.local_get(P);
        ins.local_get(3);
        ins.i32_add();
        ins.i32_store(mem(0, 4));
        copy_old(ins, P, COPY);
        ins.local_get(P);
        ins.return_();
        ins.end();
        ins.end();
    }
    // While the file system runtime lists a directory (`runtime/wasi/fs/ops.rs`), each string is a
    // block of its own, which that runtime drops once it has copied the name. A result of another
    // host call that arrives during the wait gets one too, and nothing drops it.
    if let Some(fs) = b.fs_plan {
        ins.i32_const(fs.listing as i32);
        ins.i32_load(mem(0, 4));
        ins.if_(BlockType::Empty);
        ins.local_get(3);
        ins.call(rt(b, "fs_alloc_raw"));
        ins.local_set(P);
        copy_old(ins, P, COPY);
        ins.local_get(P);
        ins.return_();
        ins.end();
    }
    // P = align_up(G_HEAP, align); `align` is a power of two.
    ins.global_get(G_HEAP);
    ins.local_get(2);
    ins.i32_add();
    ins.i32_const(1);
    ins.i32_sub();
    ins.i32_const(0);
    ins.local_get(2);
    ins.i32_sub();
    ins.i32_and();
    ins.local_set(P);
    // This runs inside the host's `cabi_realloc` callback, where the host can forbid a blocking
    // call, so a failed reservation traps without writing its line (`alloc.rs`).
    ins.local_get(P);
    ins.i64_extend_i32_u();
    ins.local_get(3);
    ins.i64_extend_i32_u();
    ins.i64_add();
    ins.i32_const(1);
    ins.call(rt(b, "heap_reserve"));
    copy_old(ins, P, COPY);
    ins.local_get(P);
}

/// Copies the common bytes of the old run (`old_ptr`, `old_size`) to `P`, when there was one.
fn copy_old(ins: &mut InstructionSink, p: u32, copy: u32) {
    ins.local_get(0);
    ins.i32_eqz();
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.local_get(1);
    ins.local_get(3);
    ins.local_get(1);
    ins.local_get(3);
    ins.i32_lt_u();
    ins.select();
    ins.local_set(copy);
    ins.local_get(p);
    ins.local_get(0);
    ins.local_get(copy);
    ins.memory_copy(0, 0);
    ins.end();
}
