# emela.lsp

The port of `crates/emela-lsp`: the language server of `emela lsp`. Analysis is left to
`emela.driver` (its IDE layer answers the queries); this package converts to and from LSP
messages with `pkg/blsp`. Unsaved contents of open files are overlaid on the file system, so
diagnostics match `emela check` and formatting matches `emela fmt`.

```blood
provide { std.sys.Host, emela.driver.FileSystem.Os } {
    emela.lsp.run_stdio("0.29.2+cc70949", .Typecheck)
}
```

## Files

| Rust | Blood |
|---|---|
| `src/lib.rs` (`run_stdio`) | `server.blood` (`run_stdio`) |
| `src/server.rs` | `server.blood`: `Server`, `Serve` (`serve`), `Session` |
| `src/server/navigation.rs` | `server/navigation.blood` |
| `src/convert.rs` | `convert.blood` |
| `src/overlay.rs` | `overlay.blood` |
| `src/cache.rs` | `cache.blood` |
| `src/bundled.rs` | `bundled.blood` |
| (`lsp-server`'s `{msg:?}`) | `debug.blood` |
| `tests/server/main.rs` | `tests/server/main.blood` (the harness) |
| `tests/server/<name>.rs` | `tests/server/<name>_tests.blood` |

## Differences from the Rust code

The JSON the server writes is the Rust server's, byte for byte (`emela/cli/oracle/lsp_compare.py`).
The shape follows Blood:

- No threads and no channels. `Server` is the state of the Rust `Server` without I/O: what it
  sends collects in an outbox. `Serve` is the lifecycle of `lsp-server`'s `Connection` plus the
  Rust `serve` and `Server::run`, driven by the messages pushed into it: `Serve.run` handles
  every message pushed so far, as messages that arrived together (the Rust server drains what
  it has received, then analyzes once), and returns when it would wait. `run_stdio` feeds it
  from standard input; the tests' `Client` feeds it what the test sent before each wait.
- The frontend is the enum `Frontend` (`ParseOnly`, `Typecheck`) instead of a closure that
  makes one: a closure cannot be kept in a field. The program of a check is `Program`, which
  holds the `TypedProgram` of `Typecheck`.
- The file system is the service `emela.driver.FileSystem` in scope instead of a type parameter.
  `OverlayFs(overlay)` provides the buffers over it, and `normalize` uses it as it is (the Rust
  `Overlay::normalize` asks the inner file system).
- `CheckCache` cannot take the check as a closure: a Blood closure keeps the services of the
  place it is written, so it would not read through the recording layer. The caller asks
  `reuse`, and otherwise runs the check under `Recorder(log)` and `insert`s it.
- The copies of the bundled sources are written through `std.sys.Fs`; failures to write go to
  standard error once, as in Rust.
- `WorkspaceEdit.changes` keeps the order in which files first appear in a rename; the Rust
  `HashMap` writes them in an order that varies from run to run.
- The errors that end the server are strings, as the Rust `Box<dyn Error>` displays them. A
  framing error ends `run_stdio` with `malformed LSP payload`.

## Tests and oracle comparisons

```sh
blood test emela/lsp
```

`convert_tests.blood`, `overlay_tests.blood` and `cache_tests.blood` are the unit tests of the
Rust modules; `tests/server/` the integration tests, on the harness of `tests/server/main.blood`.

`../cli/oracle/lsp_compare.py` runs scripted sessions against `target/emela lsp` and the oracle
and compares every message byte for byte; see its docstring.
