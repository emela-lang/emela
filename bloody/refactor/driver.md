# Refactoring notes: driver

Places in `emela/driver` where a Blood feature that Rust lacks makes (or would make) the code easier
to follow, with the same output. Items marked Done were carried out in the refactoring pass at the
end of milestone 1; the rest are left for later, one section per area of the port.

## Diagnostics

Places in `emela/driver/diagnostic/` where a Blood feature that Rust lacks would make the code
easier to follow. Same output, same tests.

### Help as a variant, not a prefixed note

`Diagnostic.notes` keeps help as a note that starts with `HELP_PREFIX` (as in Rust), and
`render.blood`, `drop_bound_item_helps` and the tests strip the prefix again. An enum
`Note { Note(str), Help(str) }` would say what each entry is; the order of notes and helps is
kept by the vector. The temporary copy in `emela/types/oracle` kept help in a field of its own
for the same reason.

### Codes as a refined type

Codes are `str` constants (`emela.driver.code.X`). A refined `type Code = str where` (one of
`E`/`W` and four digits) would put the shape that `code.rs` states in a comment into the type,
and `Diagnostic.with_code` would take a `Code`. `Severity` could be derived from the letter,
and a test could check that every warning code starts with `W`.

### Building with labels, notes and help

`from_type` and `resolve_name_resolution` set `label`, `note` and `help` in `let` slots and
attach them at the end, in the order the Rust code gives (label, note, help). Each arm could
return the finished `Diagnostic` through the builder instead; the order would then be
checked by a `requires` on `with_help` (no note after a help), which Rust keeps only by
convention.

## Project

Places in `emela/driver/project*.blood` where a Blood feature that Rust lacks would make the code
easier to follow. Not done during the port, to keep it a port.

- Done (`Dependencies.refs_in_range()`, ensured by `project_dependencies` and required by
  `add_dependencies`; `root_names` requires `dependency_refs_below(refs, pomes.len())`;
  `check_dependency_targets` only compares the indices, so it needs no contract):
  `DependencyRef.pome` is an index into `Dependencies.pomes`, and `root_names` and
  `check_dependency_targets` indexed with it unchecked. A `requires` on the functions that take both
  (every `r.pome < pomes.len()`), checked once where `project_dependencies` builds them, would state
  the invariant the Rust code keeps in a doc comment.
- `check_compiler_version` compares `(u64, u64, u64)` tuples parsed by hand, with a copy of Rust's
  `str::parse::<u64>` (`dependencies_parse_u64`, for the leading `+`). A refined
  `CompilerVersion` with `Ord` and a `parse` that fails would name the rule ("missing parts are 0,
  parts after the third are ignored") in one place.
- `project_features_in` threads `mut sources` and a `mut file: Option<FileId>` cache through
  `experimental_at` to add `Pome.toml` to the sources only once and only when a diagnostic points
  into it. A small `ManifestSource { text, path, file }` value, or a service the pipeline provides,
  would replace the two out-parameters, and `check_license` could share it.
- `root_names` keeps a sorted `Vec<(str, u64)>` to imitate the Rust `BTreeMap` and searches it
  linearly for a duplicate. A sorted map type (or `std.OrderedMap` plus a sort) would say "unique
  names, in name order" directly.
- The `PomeError` messages of `project_dependencies` are built as strings at each failure (`"$file:
  $message"`). A `fails { ManifestAt { file, error } , LockMissing, .. }` row with the formatting
  in one `Show` would let the language server tell the failures apart without parsing messages.
- `Features` hides its `Vec<str>` and sorts it in `Features.new`. A refined type
  (`where` sorted and unique) would let `features_enabled_in` and the flag loop of
  `project_features_in` build it without a second sort.

## Fmt, new, doc

Places in `command/fmt.blood`, `command/new.blood`, `command/doc*.blood` and the IDE helpers they
use where a Blood feature Rust lacks would make the code easier to follow, with the same output.

### fmt: writing as a service

`fmt_write(paths, write)` takes the write as a closure returning `Result`, and `fmt_check` passes
one that always succeeds. A service `FmtWriter { fn write(path: str, text: str) fails { IoError } }`
with the layers `FmtWriter.Os` (`std.sys.Fs`), `FmtWriter.Check` (writes nothing) and, in tests,
`std.sys.MemFs` under `FmtWriter.Os` would give one function `fmt(paths) needs { FileSystem,
FmtWriter }` and a real `fails` row instead of the `Result`. The test that records the order of
the writes would read the order from a recording layer.

### fmt: failures as a sink

`fmt_targets` and `fmt_write` thread a `Vec<FmtFailure>` and push to it at five places. A
diagnostics sink service (`needs { FmtFailures }`) would let each step report and go on, and the
report would be built once at the end.

### fmt: display paths as a refined type

`FmtTarget.display` is "relative to the project, `/` between components". A refined
`type ShownPath = str where !self.starts_with("/") && !self.contains("\\")` (for project files)
would state it where the paths are made (`fmt_display_path`).

### new: the Pome name as a refined type

`new_check_name` checks the last segment and then the caller trusts it. A
`type PomeName = str where emela.driver.is_pome_name(self)` returned by
`PomeName.check(last)` would carry the result of the check into `new_pome_toml` and `NewPome.dir`.
The reasons for a rejection (not snake case, a core root, the `emela` prefix) would still need the
`fails { Diagnostic }` path for the messages.

### doc: the definition index

`doc_defs` builds a `Map<Span, DefId>` once instead of the Rust `def_at` scan per name. An
`ensures` on `doc_def_at` (`r is .Some(d) => program.hir.def(d).span == .Some(span)`) would state
what the index guarantees.

### doc: `DocKind` facts in one table

`kind_label` (HTML), the test's `kind_name` and `is_type` are three switches over `DocKind`.
A `const` table of
`(DocKind, label, is_type)` would state the rest once.

## Checks

Places in `check/attributes.blood`, `check/internal.blood` and `ide/actions/impls.blood` where a
Blood feature that Rust lacks would make the code clearer, with the same output.

- All four checks (`check_key_tag`, `check_internal`, `check_external_in_dependencies`,
  `incomplete_impl_diagnostics`) return a `Vec<Diagnostic>` that `typecheck_check` appends in a
  fixed order and then sorts. A diagnostics service (`needs { Diagnostics }`, with a collecting
  layer in `typecheck_check`) would drop the vectors and the `append_move` chain; the sort by
  location stays where it is.
- Done (`Analysis.for_each_read_module(parses) { module, file, parse => .. }`, used by the
  three checks and `collect_tests`): the first three opened with the same loop: every read module with its file and its tree
  (`analysis.files.get(module)`, `parses.get_view(module)`). One function taking a closure
  (`for_each_read_module(analysis, parses) { module, file, parse => ... }`) would state that
  rule once; today it is written three times (four with `collect_tests`).
- `attributes_repeated` returns `(key, first, second, node)` tuples, read as `r.0`..`r.3`. A
  struct (`Repeat { key, first, second, node }`) names them.
- `impls_header_range` guards `start > end` before `bcst.TextRange.new`, whose `requires
  start <= end` would trap. The guard can never fire (the `impl` keyword starts the node); with a
  refined `TextRange` built from a node's own children it would go away.

## Check tests

- `tests/check/diagnostics/mod.blood`'s `check_files<F, P>` needs the program type `P` named at
  every call (`check_files<emela.driver.Typecheck, emela.driver.TypedProgram>(..)`) because
  `Frontend<P>` is a trait with a type parameter rather than an associated type. A frontend-specific
  wrapper per frontend (`check_typed`, `check_parsed`) or a service for the frontend would drop the
  annotations from every test.
- The tests compare lists of diagnostic codes and lines with `assert a == b` and a hand-written
  message (`traits_expect`). A derived `std.Show` on `Diagnostic` and an `assert_eq`-style helper in
  `snapshot` that prints both sides would replace the per-file helpers.
- `SourceDb.file(id)` traps on an ID from another table. A refined `FileId` tied to its table is not
  expressible, but `requires id.index().to_u64() < db.len()` on `SourceDb.file` would name the rule
  where Rust leaves it to the panic of `Index`.

## Running programs and tests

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

## Doctor

- Done (`needs { std.sys.Env }`; the tests provide `std.sys.Env.Fixed`, and `js_host_in`,
  `wasmtime_program_in` and `cc_command_in` became `js_host()`, `wasmtime_program()` and
  `cc_command()`): the environment was threaded as `env: str -> Option<str>` through every function (Rust's
  `&dyn Fn(&str) -> Option<OsString>`). A layer of `std.sys.Env` built from a `Map` would let the
  functions say `needs { std.sys.Env }` and the tests `provide` the variables, without the extra
  parameter on 15 functions. `js_host_in` and `wasmtime_program_in` (run) take the same parameter,
  so the change spans the three files.
- `ProgramCheck` keeps `status`, `message` and `help` side by side, and `message` is present exactly
  when `status != Ok`. An enum `Outcome { Ok { version }, Missing { message, help }, TooOld { .. },
  Failed { message } }` would make that rule a type, and `doctor_program_result` a plain `match`.
- Done: `DoctorJson` and its printer reproduced serde_json's pretty output by hand; now four
  `@derive(std.Json)` structs (`DoctorReportJson` and the ones it holds) are written with
  `std.json.encode_pretty`, which keeps field order, writes `[]` and `null`, and escapes strings as
  serde_json does (every ASCII byte, non-ASCII text and U+2028 compared with the serde-compatible
  printer before the change).
- `VersionParser` (doctor) and `VersionFormat` (run) are the same idea, a stand-in for Rust's
  `fn(&str) -> Option<Version>`; one enum with `Wasmtime`, `Git` and `Cc` would do for both.
- `doctor_status` takes `Option<Result<Option<DoctorFound>, IoError>>`, which mirrors Rust's
  `Option<&io::Result<Option<Found>>>`; an enum `Probed { NotFound, CannotStart(IoError),
  Started(Option<DoctorFound>) }` would name the three cases.

## Runtime tests: run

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

## Runtime tests: test runner

### `Tested` and `Ran` as a sum instead of a report beside the diagnostics

`Tested { analysis, report: Option<TestReport> }` keeps in a comment that the report is `.None`
exactly when the diagnostics have errors or node did not start, and every test unwraps it
(`expect_report`). An enum (`Tested.Ran { analysis, report }` / `Tested.Stopped { analysis }`)
or a `fails { Stopped }` row on `r#test` would state it in the type; the same holds for `Ran`
and `RunOutput`.

### `runs_in_agent` through the `std.sys.Env` service (done)

`runs_in_agent(var: str -> Option<str>)` takes the environment as a closure, which the tests
build by hand for each case (`env_of([("AI_AGENT", "1")], name)`). Reading `std.sys.Env` and
letting a test provide a fixed environment layer would drop the parameter and make the CLI call
site `runs_in_agent()`.

### One helper for "run on every target"

`run_everywhere` (test runner) and `stderr_of` / `failure_of` (trait calls) each loop over the
targets and compare the outputs with the first. Once the C and Wasm backends exist, a single
helper taking the targets and a backend layer per target (`provide { TestBackend.Js }`,
`provide { TestBackend.C }`) would replace the three Rust copies.

## Runtime tests: tasks, stdlib, targets

Places in `tests/runtime/task_tests.blood`, `tests/stdlib/{file_system,tcp}_tests.blood` and
`tests/targets/{backends,http_service,suspend_parity}_tests.blood` where a Blood feature Rust lacks
would make the code clearer. None of them is done yet.

- One service for "a project in memory, built into a temporary directory": every file repeats
  `TempDir.with_prefix` + `MemoryFiles.new([("app/Pome.toml", ""), ("app/src/main.emel", main)])`
  + `provide { ProgramSettings.Unset, FileSystem.Memory(..), Backend.Js }` + `Input.resolve("app")`.
  A layer `TestProject(main)` providing `FileSystem` and the out dir (and closing the temp dir on
  release) would leave each helper with only the `run`/`r#test` call and its assertions.
- `std.sys.MemFs` for the out dir: the JS output is written to a real temp dir only because node
  must read it; the build-only tests (`no_serve_mjs_without_a_service`, `spec_examples_check`)
  could write into `std.sys.MemFs` and drop the temp dir.
- The servers (`HttpServer`, `HttpServed`, `TcpChild`) are linear because they hold a
  `std.sys.IoChild`; Rust stops them in `Drop`. A `linear` wrapper with a `stop` consumer, as here,
  already makes "every started server is stopped" a checked rule; a shared `tests/common` module
  could hold one `NodeChild` type instead of three.
- The exit code of a run is an `i32` that is one of 0, 1, 101, 130 or 141 in these tests: a refined
  `type ExitCode = i32 where ..` (or an enum with `Other(i32)`) would name what each assertion
  expects (`.Interrupted` instead of `130`).
- The ports line of `TCP_SERVERS` is split by spaces and indexed: `@derive(std.Json)` on a
  `Ports { echo, hello, split, early, watch, refused }` struct would name each port.
