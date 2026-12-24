# emela.driver

The port of `crates/emela-driver`: the pipeline from sources to output (module collection,
parsing, name resolution, type checking, lowering and the JS backend), the collection and
rendering of diagnostics, the project and its `Pome.toml`, running programs and tests on the JS
host, the commands that are not a stage of the pipeline (`fmt`, `new`, `doc`, `doctor`), and the
queries of the language server (`ide/`).

```blood
provide { std.sys.Host, emela.driver.FileSystem.Os } {
    let input = emela.driver.Input.resolve("examples/hello")?.with_tests()
    let frontend = emela.driver.Typecheck.default()
    let out: emela.driver.Analyzed<emela.driver.TypedProgram> = emela.driver.check(input, mut frontend)
    std.sys.Stdio.eprintln(emela.driver.render(out.analysis.diagnostics, out.analysis.sources, false))
}
```

Not ported yet (milestone 2): the Wasm backend (`backend/wasm.rs`).

## The API the command line uses

Everything is in the namespace `emela.driver` (the Rust crate re-exports its API at its root);
codes are `emela.driver.code.X`.

### Files, projects and diagnostics

- The service `FileSystem` stands for the Rust `&dyn FileSystem` argument: provide
  `FileSystem.Os` (needs `std.sys.Fs`) or `FileSystem.Memory(MemoryFiles.new([(path, text), ..]))`.
  `IoError { message }` is the text of a failed operation as Rust's `io::Error` displays it.
- `Input.resolve(path) -> Input needs { FileSystem } fails { Diagnostic }`, then
  `.with_tests()` (check, test), `default_out_dir()`, `default_out_dir_for(target)`,
  `default_doc_out_dir()`. Fields as in Rust: `root`, `entry`, `library_only`, `base`,
  `single_file`, `dependencies`, `tests`, `experimental` (the `--experimental-<name>` flags,
  without the prefix).
- `project_dependencies(base, fetcher, tests: bool) -> Dependencies` (`project/pome.blood`; needs
  `FileSystem` and `emela.pome`'s `Transport`/`Progress` and `std.sys.Fs, Process, Env`, fails
  `emela.pome.project.PomeError`); `check_dependency_targets(dependencies, target)`;
  `project_target(input)` and `enclosing_project_target(path)` (`Option<Target>`, fail
  `Diagnostic`); `Target` (`parse`, `name`, `language`, `names()`).
- Experimental features: `FLAG_PREFIX`, `FEATURES`, `Feature`, `Stage`,
  `experimental_features()`, `dependency_features(settings)`, `Features`.
- `Diagnostic { severity, code: Option<str>, message, location: Option<Location>, labels, notes }`
  with the Rust builders (`error`, `warning`, `with_code`, `at`, `with_span`, `with_label`,
  `with_note`, `with_help`), `Location` (`Span`, `File`, `Path`), `Span`, `Label`, `Severity`,
  `error_count`, `HELP_PREFIX`; `SourceDb` (`add`, `set_base`, `display_path`, `file_id`, `file`,
  `ids`), `SourceFile` (`path`, `text`, `line_col`), `FileId`.
- `render(diagnostics, sources, color) -> str` (all diagnostics and the count summary),
  `render_one(diagnostic, sources, color)`, `summary(diagnostics) -> Option<str>`.

### Pipeline

- Frontends are structs implementing the trait `Frontend<P>`: `LexOnly {}` (`()`),
  `ParseOnly.new()` (`()`), `Resolve.default()` (`emela.resolve.hir.Program`),
  `Typecheck.default()` (`TypedProgram { hir, types, tests }`), `Lower.default()`
  (`emela.core.Module`; `.with_target(t)`, `.with_optimize(b)`), `LowerTests.default()`
  (`TestModule`). Blood does not infer `P` from the frontend at the call: annotate the result.
- `check(input, mut frontend) -> Analyzed<P> { analysis, program }` needs `FileSystem`.
  `Analysis` has the Rust fields (`sources`, `modules`, `files`, `graph`, `entry`,
  `library_only`, `diagnostics`, `host_roots`) and `has_errors()`, `error_count()`,
  `experimental(module)`, `bundled_sources()`, `bundled_path(file)`, `bundled_file(path)`.
- Backends are layers of the service `Backend` (the Rust `Backend<P>` trait: Blood traits cannot
  do IO): `Backend.Js` (the Rust `CoreJs`), `Backend.NoJs`, and `Backend.C(core_c)` for the
  native target (the Rust `CoreC`: `CoreC.default()`, `.with_cc(cc, flags)`,
  `.with_optimize(b)`, `.with_lir_options(o)`; the layer keeps the C sources between `emit` and
  `finish`, and needs `std.sys.Process, std.sys.Env`). `build_executable`, `run_native`,
  `cc_command`, `C_ENTRY_FILE`, `C_EXECUTABLE`. `build(input, mut frontend, out_dir)
  -> Built { analysis, entry: Option<str> }` needs `FileSystem, Backend, std.sys.Fs`.
- `run(input, mut frontend, RunOptions { out_dir, js_host, args, output }, before_start) -> Ran {
  analysis, output: Option<RunOutput> }`; `before_start` is a closure
  `(Analysis, Option<ProgramCommand>) -> ()` called once before the program starts. Needs
  `FileSystem, Backend, ProgramSettings, std.sys.Fs, std.sys.Env, std.sys.Process`.
  `Output.Inherit` / `.Capture`; `RunOutput { code, stdout, stderr }`; the exit codes
  `DEFECT_EXIT_CODE`, `ERROR_EXIT_CODE`, `INTERRUPTED_EXIT_CODE`.
- The Rust thread-local `with_program_cwd` / `with_program_timeout` are the service
  `ProgramSettings`: `ProgramSettings.Unset` (the default), `.Cwd(dir)`, `.Timeout(ns)`.
- `r#test(input, mut frontend, TestOptions { out_dir, js_host, filter, output, reporter, color },
  before_node) -> Tested { analysis, report: Option<TestReport> }` (`test` is a Blood keyword).
  Needs `TestBackend` (`TestBackend.Js`, `.NoJs`, `.C(core_c)`) and writes the report to `std.sys.Stdio` (the
  Rust `&mut dyn Write`). `Reporter` (`Plain`, `Pretty`, `Agent`, `Reporter.detect(ReporterContext { in_agent,
  stdout_is_terminal })`), `runs_in_agent()` (needs `std.sys.Env`), `AGENT_ENV_VARS`, `TestReport` (`passed`, `failed`, `is_ok`,
  `exit_code`), `TEST_FAILURE_EXIT_CODE`, `default_test_out_dir(input)`,
  `default_test_out_dir_for(input, target)`.
- The JS host: `js_host() -> JsHost { program, .. }` (from `EMELA_JS_HOST`, or the deprecated
  `EMELA_NODE` with W9101), `js_host_program()`, `JS_HOST_ENV`, `NODE_ENV`.
- Output: `BuildOutput { files, entry }`, `OutputFile`, `write_output`, `write_files`.

### Commands

- `fmt`: `fmt_targets(paths) -> FmtTargets { targets, failures }`, `fmt_write(paths, write)`
  (the Rust `fmt(fs, paths, Some(write))`; `write` is a closure `(str, str) -> Result<(),
  IoError>`), `fmt_check(paths)` (the Rust `fmt(.., None)`), `format_source(display, text) ->
  Option<str> fails { FmtFailure }`, `FmtReport` (`has_errors`, `render(color)`), `STDIN_PATH`,
  `STDIN_DISPLAY`.
- `new`: `NewPome.new(name, lib) -> NewPome { files: Vec<NewFile> } fails { Diagnostic }`.
- `doc`: `collect_docs(program, analysis, core) -> Vec<DocModule>`, `render_html(title,
  modules)`, `render_markdown(title, modules)` (both `-> Vec<OutputFile>`), `DOC_OUT_DIR`.
- `doctor(required: Option<Target>, version, DoctorFormat, color) -> (str, u8)`: the text or JSON
  report and the exit status.

## The API the language server uses

The IDE queries of `ide/` (the Rust `Frontend` methods and the free functions the crate
re-exports). Offsets are `u32` byte offsets and ranges `bcst.TextRange` (the Rust `TextSize` and
`TextRange`).

- Each query is a method of the trait `Frontend<P>` with a default that returns nothing (`.None`,
  `[]`, `.Err(.NotRenamable)`); only `Typecheck` answers. The Rust methods are static
  (`F::hover(&program, ..)`); here they take the frontend: `frontend.hover(program, analysis,
  file, offset)`. They are `hover`, `definition`, `type_definition`, `implementations`,
  `references(.., declaration)`, `document_highlights`, `prepare_rename`, `rename(.., new_name)`,
  `complete`, `signature_help`, `inlay_hints(.., range)`, `semantic_tokens(.., range)` and
  `code_actions(.., range)`.
- The same queries are free functions over a `TypedProgram`, with the arguments of the Rust
  functions in `ide/` (`emela.driver.hover(program, analysis, file, offset)`, ...).
- Without a program: `document_symbols(text)`, `workspace_symbols(analysis, query)`,
  `folding_ranges(text)`, `selection_ranges(text, offsets)`, and `document_links(path, text)`,
  which needs `FileSystem` (the Rust `&dyn FileSystem` argument).
- Results as in Rust: `HoverInfo { range, contents }`, `NavTarget { file, range }`,
  `RenameError` (`NotRenamable`, `InvalidName { name, class }`; `.message()` is the Rust
  `Display`), `Completion { label, kind, detail, insert_text, documentation }`, `CompletionKind`,
  `SignatureInfo { label, documentation, params, active }` (each of `params` is a byte range
  `(start, end)` of `label`, the Rust `Range<usize>`), `InlayHint { offset, label, kind }`,
  `HintKind`, `SemanticToken { range, kind }`, `TokenKind`, `CodeAction { title, kind,
  diagnostics, edits }` (each edit `(range, text)`), `CodeActionKind`, `DocumentSymbol`,
  `SymbolKind`, `WorkspaceSymbol`, `FoldRange`, `FoldKind`, `DocumentLink { range, target }`.

## Differences from the Rust code

The observable output (diagnostics as rendered, the generated JS, formatted sources, reports,
documentation, doctor's text and JSON) is the Rust crate's. The shape follows Blood:

- Paths are `str` with `/` (`emela.resolve.path`); pairs are structs (`Analyzed`, `Built`, `Ran`,
  `Tested`, `FmtTargets`); `Option<&'static str>` codes are `Option<str>`.
- File access, backends and the program settings are services rather than `&dyn` arguments and
  thread-locals.
- The environment is the service `std.sys.Env`, not a closure `&dyn Fn(&str) -> Option<OsString>`:
  `js_host()`, `wasmtime_program()`, `cc_command()`, `runs_in_agent()` and the steps of `doctor`
  (`doctor_report(required)`, `doctor_check(spec)`, `doctor_find_executable(program)`, ...) read
  it, and the tests provide `std.sys.Env.Fixed(std.sys.EnvMap.from([..])?)`. The Rust `_in`
  variants (`js_host_in`, `wasmtime_program_in`, `cc_command_in`) are the same functions.
- The bundled core is parsed again by each check (the Rust code caches its trees in a
  process-wide `Mutex`; Blood has no mutable globals).
- The debug-build check that lowering produced well-typed IR (`verify_monomorphic` under
  `debug_assertions`) is left to `emela.core`'s tests.

## Tests and oracle comparisons

```sh
blood test emela/driver
```

The Rust tests in `src/` are ported beside their modules (`source_tests.blood`, ...), the
integration tests of `crates/emela-driver/tests/` under `tests/` (`tests/main_tests.blood` checks
that every Rust test file has its counterpart, listing those of milestone 2). Snapshots are read
from the Rust crate's `.snap` files in place.

`oracle/` compares the driver with the oracle `emela` built from the reference commit, through
the public API: `compare.py` (`check`), `fmt_compare.py` (`fmt`), `doc_compare.py` (`doc`),
`run_compare.py` (`build --target js`, `run`, `test`). Each has a harness test that does nothing
unless its environment variables are set; run the scripts from `bloody/`.
