# Blood friction: emela/codegen_wasm

What got in the way while porting `crates/emela-codegen-wasm` to Blood v0.0.19. Each entry has a
minimal example and the workaround used. Newest last.

## A table of function pointers has no counterpart

The Rust runtime registers its modules in `const MODULES: &[RuntimeModule]`, a struct of `fn`
pointers (`funcs`, `locals`, `setup`, `emit`, `used`). A Blood `const` cannot hold a struct with a
`fn` field (see `friction/driver.md`), and a closure cannot live in a field. Workaround:
`runtime.RuntimeModule` is an enum in the same order and each hook is a `match` with one arm per
module (`emit/runtime.blood`).

## A child namespace does not see its parent's names

```blood
namespace nst
pub const G_HEAP: u32 = 3

namespace nst.a.x
pub fn f() -> u32 { G_HEAP }   // unbound_name: G_HEAP is not bound; did you mean nst.G_HEAP?
```

The Rust runtime files start with `use super::*` and name `HDR`, `G_DEFECT`, `mem` and the
builder's helpers bare. Workaround: every runtime file writes `emela.codegen_wasm.emit.HDR` in
full.

## A trailing closure cannot be the condition of an `if`

```blood
if b.uses_std_host { h => h.is_fs() } {   // syntax_error
```

Workaround: `if b.uses_std_host({ h => h.is_fs() }) { .. }`.

## `.Ok(())` at the end of a `try` has no expected type

```blood
let loaded = try { r.push_str(path, src)?; .Ok(()) } catch { e => .Err("$e") }   // dot_call
```

Workaround: annotate the binding, `let loaded: Result<(), str> = try { .. }`.

## `bwasm.ValType` has no `Hash`

The Rust builder keys its type map by `(Vec<ValType>, Vec<ValType>)`. Workaround: the key is the
text of the signature (`emit.type_key`).

## An `assert` in a helper reports no values

`emela.core.tests.support.resolve_files` ends in `assert diagnostics == []`; when a test program
does not resolve, the test fails with `assertion_failed ... at support.blood:94` and a backtrace,
without the diagnostics (an `assert` in a test body prints both sides). Workaround: compile the
program with the oracle (`emela check`) to see the diagnostic.

## Lint does not count `std.r#test.fail_msg` as a check

```blood
test "t" { if x != 1 { std.r#test.fail_msg("bad") } }           // assertless_test
test "t" { let .Some(_) = wasmtime() else { return }; assert x }  // conditional_assert
```

The Rust tests return early without `wasmtime` and fail with `panic!` in a branch. Workarounds in
the ported tests: `std.r#test.assert_msg(cond, msg)` instead of `if !cond { fail_msg(msg) }`,
`if wasmtime().is_none() { return }` instead of the `let .. else`, and a helper whose name starts
with `check_` where the check is in another file.

## `std.sys.Command.env` replaces the whole environment, as text

Rust's `Command::env(k, v)` adds one variable to the inherited environment, and an `OsStr` value
can hold bytes that are not UTF-8. `Command.env: Option<Vec<str>>` replaces everything with
`KEY=VALUE` strings. Workarounds: copy `std.sys.Env.vars()` and append (`tests/wasi/hosts_tests`,
`tests/programs/memory_tests`); for a non-UTF-8 value, start wasmtime through
`/bin/sh -c 'X="$(printf '\377')"; export X; exec "$@"'`.

## A slice has no `get_view` or `contains`

`cases.get_view(i)` on `[(str, Vec<str>)]` and `ops.contains(op)` on `[bwasm.Instruction]` (which
derives `Eq`) are `dot_call` refusals; `Vec` has both. Workaround: a bounds test, a loop.

## Small surprises met while porting the tests

- `let lost = 0` then `lost += 1` is `untyped_literal`; write `let lost: u64 = 0`.
- `(a.stdout, a.stderr)` moves the fields into the tuple; clone them to use them again.
- `dbg(x)` as the last statement of a test body is a type mismatch (`dbg` returns `x`).
- `blood check <path>` run from a subdirectory silently makes a new store there
  (`tests/values/.blood/store-main`) instead of using the workspace's.
- With several people editing one checkout, a load error in someone's half-written file stops
  `blood check` of every other file (and the command still exits 0).

## The WASI runtime (`emit/runtime/wasi/**`)

- A `const` inside a function is a `syntax_error` ("inside a function a constant is a `let`").
  The Rust bodies name their locals with `const H: u32 = 2`; the port writes `let H: u32 = 2`
  (an upper-case `let` is accepted and not linted).
- `x.to_i32()` on a `u32` is a plain `cast` intrinsic whose docs do not say what happens at
  `>= 2^31`. Constants with the top bit set (FNV-1a's offset basis `0x811c9dc5` in `env_hash`)
  are written `.cast_signed()`, the documented bit reinterpretation of Rust's `as i32`.
- `ins.i32_const('/'.to_i32())` is `untyped_literal`: a character literal has no type before the
  call. Workaround: `priv const SLASH: u32 = '/'`.
- `for s in [1, 2] { ins.local_get(s) }` is `untyped_literal` though `local_get` takes a `u32`;
  write `[1u32, 2]`.
- `m.insert(KEY, v)` with `priv const KEY: str` is a `convention_mismatch` (the map keeps the
  key); write `KEY.clone()`.
- The Rust `replace(ins, drop, cell, |ins| { .. })` and the `count_loop` closure of
  `http_latin1` emit code around a closure's code. A closure cannot be a local, so each became a
  pair of helpers (`replace_start` + the caller's code + `i32.store`; `count_loop_start` /
  `count_loop_end`).
