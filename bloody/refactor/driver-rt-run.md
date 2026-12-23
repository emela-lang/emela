# Refactoring ideas: driver (runtime/run integration tests)

Places in `emela/driver/tests/runtime/` where a Blood feature Rust lacks would make the tests
clearer. Not done during the port, since each one restructures more than the test it touches.

- `run/stdlib_tests.blood`, `start_local_server`: the Rust `LocalServer` stops its node child in
  `Drop`; the port keeps a bare `IoChild` and a `defer abort`. A stateful layer of a small
  `LocalServer` service (`let` the child, `defer` its abort, ops `port()` / `closed_port()`)
  would make "the server stops when the test leaves" part of the type, and a test would read
  `provide { LocalServer.Node(dir) } { .. LocalServer.port() .. }`.
- `run_tests.blood`, `run_with`: `before_start` is a closure whose only use in the tests is to
  record that it ran before node with the diagnostics so far. A `RunObserver` service with a
  recording layer (and a no-op default) would replace the captured `Option<u64>` and the manual
  check after the call.
- `run/mod.blood`, `assert_output`: the `(code, stdout, stderr)` triple that every test compares
  could be a `RunOutput.text()` returning a `@derive(Eq, Show)` struct of `i32` and two `str`, so
  that a plain `assert` shows the diff field by field instead of a hand-written message.
- `run/mod.blood`, `run_ir` / `run_source_in`: each run makes a real temporary directory because
  node reads the output. A `FileSystem`-backed output (`std.sys.MemFs`) cannot serve node, but the
  `build` tests (`js_exports_are_called_by_the_host` and the others) only need the files on disk
  for the harness; a `with_temp_dir { dir => .. }` helper taking the body as a closure would fold
  the repeated `TempDir.with_prefix` / `defer close_quiet` pairs.
