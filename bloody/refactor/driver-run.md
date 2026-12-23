# Refactoring notes: driver (running programs and tests)

Places in `js_host.blood`, `run.blood`, `backend/js.blood`, `backend/testing.blood`,
`backend/testing/report.blood`, `output/host_files.blood` and `pipeline.blood`'s `run` where a
Blood feature that Rust lacks would make the code clearer, with the same output.

Already used while porting:

- `ProgramSettings` is a service with stacked layers instead of thread-locals restored by a
  `Drop` guard.
- `js_host_check_version`, `Host.check_version` and `check_wasmtime_version` fail `Diagnostic`
  instead of returning `Result<(), Diagnostic>`; `run_child` fails `ChildError`.
- `std.sys.IoChild` is linear, so every path of `run_child` and `testing_run` closes, waits for or
  aborts the child (the Rust code relies on `Child`'s drop not killing it and on reading threads).

Left for the refactoring pass:

- `run.blood`, the timeout is a bare `u64` of nanoseconds; a refined `type Nanos = u64 where
  self > 0` would rule out a zero budget, which `std.sys.Command` reads as "no budget".
- `run.blood`, `exit_code` returns `i32`; a refined type (`0..=255` or `128 + signal`) would state
  what codes the runner reports.
- Done: `backend/testing/report.blood`, `TestDisplay` is a `linear struct` consumed by
  `finish(move d, report)`, or by `abandon(move d)` on the path where the run fails with a
  diagnostic (the Rust `Display` is dropped there without a summary). A path that forgets either
  does not compile. `start` is still a plain `mut` call: the display is made before
  `testing_run` spawns the child and started only once the child runs, so folding `start` into
  the constructor would mean returning the display from `testing_run` and consuming it before each
  of its `fail`s.
- `backend/testing/report.blood`, `Reporter.detect(in_agent: bool, stdout_is_terminal: bool)`
  keeps the Rust signature (the runtime tests call it with two literals); a struct of the two facts
  would satisfy the `bool_param_flag` lint advice.
- Done: `backend/testing.blood`, `TestEvent` derives `std.Json` with `@std.Json(tag: "event",
  rename_all: "lowercase")` and `message: str = ""`, and `test_event` is one `decode_bytes`. It
  reads what the hand-written reader read, and also refuses a member given twice, as serde's
  derive does (the hand-written reader took the last one). `backend/testing_tests.blood` pins the
  cases.
- `backend/testing.blood`, `TestBackend` and `Backend` share `finish` and `runner`; one service
  with the test emission as an extra op would remove the parallel layers `Js` / `NoJs`.
- `output/host_files.blood`, `place` keeps two sorted, deduplicated `Vec`s for the Rust
  `BTreeSet`s; an ordered set type (or `ensures` that they are sorted and unique) would say so.
