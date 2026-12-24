# emela.playground

The port of `crates/emela-playground`: the compiler for the browser. It checks, formats and
compiles one source file to JS, and runs the language server one message at a time, without a
file system or a process. Every function takes text and returns JSON text.

```blood
let checked = emela.playground.check("fn main() { x }\n")
// {"ok":false,"diagnostics":"error[E2101]: ..."}
let session = emela.playground.LspSession.new()
let replies = session.send("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"capabilities\":{}}}")
```

## Files

| Rust | Blood |
|---|---|
| `src/lib.rs` | `lib.blood` |
| `tests/main.rs` | `tests/main_tests.blood` |
| `tests/api.rs` | `tests/api_tests.blood` |
| `tests/lsp.rs` | `tests/lsp_tests.blood` |

## Differences from the Rust code

The JSON is the Rust crate's, byte for byte. The shape follows Blood:

- No `wasm-bindgen` glue: `check`, `format`, `compile` and `LspSession` are plain Blood
  functions and a struct.
- None of them needs a service. Where the driver or the language server asks for the machine,
  they provide `std`'s in-memory and empty layers (`std.sys.MemFs`, `Stdio.Null`, `Env.Empty`,
  `Process.Test`), which answer as the Rust `std` does on `wasm32-unknown-unknown`.
- `compile` calls `emela.driver.emit_js` (what `Backend.Js` emits) instead of the layer: a
  function may provide a layer only if it holds the services the layer needs, and
  `Backend.Js` needs `std.sys.Fs`.
- `LspSession` holds `emela.lsp.Session.new(.Typecheck)` and provides
  `emela.driver.FileSystem.Memory` with no files around each `Session.handle`; the opened files
  live in the server's overlay. `"jsonrpc"` comes last in each reply, as the Rust crate writes it
  (it inserts the member into an order-keeping map after serializing the message).

## Tests

```sh
blood test emela/playground
```

## The browser

`../playground_wasm` builds the package as a `wasm32-unknown-unknown` module with the JS API that
`wasm-bindgen` generates for the Rust crate, and `crates/emela-playground/smoke.mjs` runs against
it unchanged; see its README.

## Oracle comparison

`../playground_oracle/compare.py` sends the same commands (`check`, `format`, `compile`, and
language server sessions) to this package and to the Rust crate, and compares every result byte
for byte; see its docstring. The one known difference is the message of an `InvalidParams`
error, which comes from `emela.lsp` and `blsp`.
