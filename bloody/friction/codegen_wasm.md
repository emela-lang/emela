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

## `scope` cannot name a function

```blood
priv fn scope(mut b: Builder, mut ins: bwasm.Sink) {}
pub fn emit(..) { scope(mut b, mut ins) }   // syntax_error: `mut` is an ownership keyword
```

The call `scope(...)` does not parse as a call. Workaround: the body of `fb_scope`
(`fiber/scope.rs`'s `scope`) is `scope_`, as Rust's `yield_`.

## A module split into files has no shared namespace

The fiber runtime is one Rust module whose submodules (`deferred`, `queue`, `strand`, ...) see
one another's private items through `use super::*`, and its layouts and helpers (`F_SCOPE`,
`W_KIND`, `c`, `ldl`) are named bare on every line. With no imports and no relative names, keeping
one namespace per file would write `emela.codegen_wasm.emit.runtime.fiber.` in front of most
names. Workaround: every file of `emit/runtime/fiber/` puts its bodies, layouts and helpers in the
namespace `emela.codegen_wasm.emit.runtime.fiber` (a file may switch namespace), and only the
registration hooks of `sched`, `line`, `attempt` and `async_bridge` stay in the namespace of their
file. Names two Rust modules both define get a prefix (`attempt_cause_new`,
`bridge_sleep_start`, `FIBER_P_REPR`).

## A closure that picks a field cannot be a parameter of a helper that keeps it

Rust writes `i32_const_cell(b, ins, |p| p.ftail)` and `sched::cell(b, |p| p.sync_depth)`: the
helper borrows the plan and applies the closure. In Blood the closure could be passed, but the
suspend plan holds a `Vec` and the helper would have to return a view into the builder.
Workaround: `fiber.plan(b)` returns a clone of the fiber plan and `fiber.sus(b)` a small `Copy`
record of the suspend plan's cells, and the call is `cu(mut ins, plan(b).ftail)`.

## A `const` array can be read but not handed out as a slice

The Rust grapheme runtime keeps its tables as `&'static [(u32, u32, u8)]` and passes them around
(`TABLES: [(&str, Ranges); 3]`). In Blood a slice is a view, and no form of it outlives the call:

```blood
pub const GCB: [(u32, u32, u8)] = [(0, 9, 3)]              // view_escapes in the const itself
pub const A: [(u32, u32, u8); 2] = [(0, 9, 3), (10, 10, 2)]
pub const B: [(u32, u32, u8); 1] = [(0, 9, 3)]
fn pick(b: bool) -> [(u32, u32, u8)] { if b { A } else { B } }           // view_escapes
fn pick(b: bool) -> view [(u32, u32, u8)] from {} { if b { A } else { B } } // type_mismatch:
                                                       // expected `[..; 2]`, found `[..; 1]`
```

`from {}` is accepted for a single const, but arms of different lengths do not unify to a slice.
Workaround (`emit/runtime/text/unicode.blood`): an enum of the tables with `Table.len()` and
`Table.range(i)`, each a `match` that indexes the const in its arm; the tests copy a table once with
`std.slice.to_vec(GCB)`.

## A character literal cannot take a method call, and `std.text.Char` has no `to_u32`

`'a'.to_i32() - 'A'.to_i32()` is `untyped_literal` (the literal has no type before the call).
Workarounds: pass the literal to a typed parameter (`fn ascii(c: u8) -> i32 { c.to_i32() }`,
`ascii('"')` for Rust's `b'"' as i32`; `protocol.blood` names it `ch`). `std.text.decode_char(s, at).c` is a refined `u32`
(`std.text.Char`) with no `to_u32()`; `let cp: u32 = d.c` widens it.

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

## Phase 2 (the IR lowering, values and state machines)

- A positional pattern has no rest: `.Defect(..)` is refused; write `.Defect(_, _)`.
- `let refs = [false, false, true]` is a `[bool; 3]` and has no `push`; annotate `Vec<bool>`.
- An `if` whose arms are tuple literals (`(0, 0)`, `([], .None)`) has no type from its arms
  (`untyped_literal`); annotate the binding.
- `for k in 0..6` makes `k` a `u64`, and `6.to_u32()` is `untyped_literal`; bind `let six: u32 = 6`.
- `bwasm.Instruction`, `bwasm.read.Body` and `emela.core.Builtin` have no `Show`, so a failing
  comparison of bodies cannot print them and the Rust `{other:?}` of a builtin needs a hand-written
  name function (`builtin_debug_name`).
- The Rust tests of a thousand suspension points run with a 16 MiB stack
  (`with_large_stack`); Blood has no way to choose the stack of a test, and the recursive walks of
  `emela.core` (`opt.analysis.effect.walk`, `opt.reduce.zeta.collect_binders`) overflow it on
  1,000 nested `let`s (SIGSEGV from the stack guard). Those two tests stay skipped.
- A test file removed with `rm` came back after a `blood test` (the store wrote it back); removing
  it again and running `blood check` made it stay removed.
- The first `blood test` of one file of this package takes about 5 minutes; later runs about 25 s.
