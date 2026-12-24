# emela.cli

The port of `crates/emela-cli`: the `emela` executable. It parses the command line as the Rust
binary's clap definition does (help, version, usage errors and exit codes, byte for byte) and runs
`new`, `check`, `build`, `run`, `test`, `fmt`, `doc`, `pome` and `doctor` on top of `emela.driver`,
`emela.pome` and `emela.pome.net`.

```sh
# from bloody/
blood build emela.cli.main -o target/emela
target/emela run ../examples/hello
```

Not ported yet (milestone 2):

- `--target wasm` checks and lowers the program as for any target, then fails with
  `error: target \`wasm\` is not ported to the Blood implementation yet`
  (`emela.cli.Backend.Unported`, `emela.cli.TestBackend.Unported`). `--target native` builds
  with the C backend of `emela.driver`, and `emela lsp` runs the language server of `emela.lsp`.

## Files

| Rust | Blood |
|---|---|
| `src/main.rs` (the clap derive) | `args.blood`, and `clap/` (the parts of clap it uses) |
| `src/main.rs` (the commands) | `main.blood` |
| `src/pome.rs` | `pome.blood` |
| `src/progress.rs` | `progress.blood` |
| `build.rs` (the `+<hash>` of `--version`) | `emela.cli.VERSION` |
| `tests/<name>.rs` | `tests/<name>_tests.blood`, helpers in `tests/common.blood` |

## Differences from the Rust code

- Stdio, the environment, the file system, processes and the clock are services; `main` provides
  the host and `std.tasks.PoolTasks`.
- The status line is the service `StatusLine` (layers `Hidden`, `To(width)`) writing through
  `std.sys.Stdio`, and the fetcher's progress is the layer `Progress.Command`; the tests read
  what they wrote with `std.sys.Stdio.Capture`. The ticker is a task forked beside the work
  (`tick_until`, `stop_ticker`); the native build's line (`Backend.Native`) has no ticker, since
  starting cc may not happen inside a `scope` (`friction/cli.md`).
- Files are written in place (`emela.pome.fs.write`), as Rust's `std::fs::write` does: a new file is
  `0o666` less the umask, an existing one keeps its mode, a read-only one fails.

## Tests

```sh
blood build emela.cli.main -o target/emela   # the executable under test
blood test emela/cli
```

The integration tests run the executable named by `EMELA_EXE`, else `target/emela` (the Rust
tests' `CARGO_BIN_EXE_emela`). When it is missing, the first test builds it; a stale one is not
rebuilt, so build again after changing the code. `tests/main_tests.blood` checks that every Rust
test file has its counterpart.

Left for milestone 2 (they need the Wasm backend):
`cli.rs`: `run_starts_the_server_of_an_http_service`;
`test_command.rs`: `const_memoisation_and_release_notes_agree_on_targets` (ported, skipped: it
compares js, native and wasm in one test). `process.rs` runs its JS and native parts
(`every_target()` is `js_and_native()`); its wasm part comes with the Wasm backend.

## Oracle comparison

`oracle/compare.py` runs the same command lines with `target/emela` and the oracle built from the
reference commit, on copies of the repository's `.emel` files and projects, and compares stdout,
stderr, the exit status and the files written with their permission bits (the case directory and
the cache of Pomes), under umask 022 or `--umask`. The `modes` cases put files and output with
other modes, read-only, or in read-only directories before `fmt`, `build` and `new`. See its
docstring; run it from `bloody/`:

```sh
python3 emela/cli/oracle/compare.py --jobs 8
```

`build`, `run` and `test` are compared on target `js` and, as `build-native`, `run-native` and
`test-native`, on target `native` too (the executables cc makes are compared as files).
