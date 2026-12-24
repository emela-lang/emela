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
