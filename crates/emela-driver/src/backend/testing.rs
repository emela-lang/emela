//! The `emela test` stage (spec chapter 13).
//!
//! Consists of collecting `@test` functions from source ([`crate::check::test_fns`]; called inside
//! the [`Typecheck`] type checker), a frontend lowering to Core IR with the test functions as roots
//! ([`LowerTests`]), and turning the Core IR test functions into JS and calling them one by one on
//! the JS host ([`TestBackend`], [`test`]).

mod report;

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Instant;

use emela_codegen_js::{
    Options, RUNTIME, RUNTIME_FILE, RuntimeMode, TEST_EVENT_PREFIX, TestEntry,
    emit_module_exporting, emit_test_main,
};
use emela_core::{FnId, Roots};
use emela_resolve::{BuiltinModules, ModuleId, NoBuiltins};
use emela_syntax::SyntaxFeatures;
use serde::Deserialize;

pub use report::{
    AGENT_ENV_VARS, Reporter, TEST_FAILURE_EXIT_CODE, TestOutcome, TestReport, TestResult,
    runs_in_agent,
};

use crate::backend::js::{CoreJs, JS_ENTRY_FILE, bundled_outputs};
use crate::check::analysis::Analysis;
use crate::diagnostic::Diagnostic;
use crate::frontend::{Typecheck, lower_typed};
use crate::library::Library;
use crate::output::lock::OutputLock;
use crate::output::{BuildOutput, OutputFile, write_output};
use crate::pipeline::{
    Backend, Checked, CoreSource, Frontend, NoJsBackend, Parsed, Runner, build_only_diagnostic,
    check,
};
use crate::profile::{Profiler, TestTime};
use crate::project::Input;
use crate::run::{Deadline, Output, exit_code, join_reader, read_to_end_on_thread, wait_child};
use crate::source::{FileId, FileSystem, SourceFile};
use crate::target::Target;

/// The default JS output directory for tests, relative to the project (or to the file's
/// directory for a single file). Kept apart from the normal build (`target/emela/js`) because the
/// output differs: it exports the test functions.
pub const JS_TEST_OUT_DIR: &str = "target/emela/test";
/// The default output directory of the native target for tests (`--target native`,
/// `[cmd.test.out-dir]`), relative like [`JS_TEST_OUT_DIR`].
pub const NATIVE_TEST_OUT_DIR: &str = "target/emela/test-native";
/// The default WASM output directory for tests (`--target wasm`), relative like
/// [`JS_TEST_OUT_DIR`].
pub const WASM_TEST_OUT_DIR: &str = "target/emela/test-wasm";

/// The file name of the test entry module, which node runs.
pub const JS_TEST_ENTRY_FILE: &str = "emela_test.mjs";

pub fn default_test_out_dir(input: &Input) -> PathBuf {
    input.base.join(JS_TEST_OUT_DIR)
}

/// The default output directory of `emela test` for the target.
pub fn default_test_out_dir_for(input: &Input, target: Target) -> PathBuf {
    match target {
        Target::Js => input.base.join(JS_TEST_OUT_DIR),
        Target::Native => input.base.join(NATIVE_TEST_OUT_DIR),
        Target::Wasm => input.base.join(WASM_TEST_OUT_DIR),
    }
}

/// A frontend that lowers to Core IR with the test functions as roots, after type checking
/// ([`Typecheck`]). The default for `emela test`. Lowering is skipped if name resolution or type
/// checking reported any error.
pub struct LowerTests<B = NoBuiltins> {
    typecheck: Typecheck<B>,
    target: Target,
    optimize: bool,
}

impl Default for LowerTests<NoBuiltins> {
    fn default() -> Self {
        LowerTests {
            typecheck: Typecheck::default(),
            target: Target::Js,
            optimize: true,
        }
    }
}

impl<B: BuiltinModules> LowerTests<B> {
    /// Reads the bundled core, std and their host files from `library` (`[cmd.lib-dir]`).
    pub fn with_library(mut self, library: &Library) -> Self {
        self.typecheck = self.typecheck.with_library(library);
        self
    }

    /// Checks external functions against `target` (spec 12.1) instead of JS.
    pub fn with_target(mut self, target: Target) -> Self {
        self.target = target;
        self
    }

    /// Turns the Core IR optimisation passes on or off (`emela test --no-opt`).
    pub fn with_optimize(mut self, optimize: bool) -> Self {
        self.optimize = optimize;
        self
    }
}

impl<B: BuiltinModules> Frontend for LowerTests<B> {
    type Program = TestModule;

    fn parse(
        &mut self,
        module: ModuleId,
        file: FileId,
        source: &SourceFile,
        features: SyntaxFeatures,
    ) -> Parsed {
        self.typecheck.parse(module, file, source, features)
    }

    fn core_sources(&self) -> Vec<CoreSource> {
        self.typecheck.core_sources()
    }

    fn check(&mut self, analysis: &Analysis, order: &[ModuleId]) -> Checked<TestModule> {
        let checked = self.typecheck.check_to_lower(analysis, order);
        let mut diagnostics = checked.diagnostics;
        let program = checked.program.and_then(|typed| {
            let lowered = lower_typed(
                analysis,
                &typed,
                self.typecheck.library(),
                Roots::Tests,
                self.target,
                self.optimize,
                &mut diagnostics,
            )?;
            let tests = typed
                .tests
                .iter()
                .zip(lowered.tests)
                .map(|(t, function)| TestCase {
                    name: t.test.display_name.clone(),
                    function,
                })
                .collect();
            Some(TestModule {
                module: lowered.module,
                tests,
            })
        });
        Checked {
            program,
            diagnostics,
        }
    }
}

/// Core IR including test functions. Lowering builds it for tests (the normal build excludes
/// test functions).
#[derive(Debug, Clone, Default)]
pub struct TestModule {
    pub module: emela_core::Module,
    /// In declaration order.
    pub tests: Vec<TestCase>,
}

/// `function` must take no arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestCase {
    /// The name used for display and filtering ([`crate::check::test_fns::TestFn::display_name`]).
    pub name: String,
    pub function: FnId,
}

/// The plug-in point for test emission (JS, or C with [`crate::CoreC`]). Called only when there are no errors.
pub trait TestBackend<P> {
    /// In declaration order.
    fn test_names(&self, program: &P) -> Vec<String>;

    /// Emits an entry module that calls the `selected` tests (indices into
    /// [`TestBackend::test_names`], ascending) in order, plus the files it reads. `entry` is the
    /// entry module ([`TestBackend::finish`] turns it into what runs).
    fn emit_tests(
        &mut self,
        program: &P,
        selected: &[usize],
        analysis: &Analysis,
    ) -> Result<BuildOutput, Vec<Diagnostic>>;

    /// Called after the output is written; returns what runs (see [`Backend::finish`]).
    fn finish(&mut self, _out_dir: &Path, entry: PathBuf) -> Result<PathBuf, Vec<Diagnostic>> {
        Ok(entry)
    }

    /// How what [`TestBackend::finish`] returned runs.
    fn runner(&self) -> Runner {
        Runner::Node
    }

    /// The profiler to run the tests under (see [`Backend::profiler`]).
    fn profiler(&self) -> Option<Profiler> {
        None
    }
}

impl<P> TestBackend<P> for NoJsBackend {
    fn test_names(&self, _: &P) -> Vec<String> {
        Vec::new()
    }

    fn emit_tests(
        &mut self,
        program: &P,
        _: &[usize],
        analysis: &Analysis,
    ) -> Result<BuildOutput, Vec<Diagnostic>> {
        Backend::emit(self, program, analysis)
    }
}

impl TestBackend<TestModule> for CoreJs {
    fn test_names(&self, program: &TestModule) -> Vec<String> {
        program.tests.iter().map(|t| t.name.clone()).collect()
    }

    fn emit_tests(
        &mut self,
        program: &TestModule,
        selected: &[usize],
        analysis: &Analysis,
    ) -> Result<BuildOutput, Vec<Diagnostic>> {
        // Files `@external` points to are copied into the output and imported relatively.
        let (module, host_files) =
            crate::output::host_files::place(&program.module, &analysis.host_roots, "js")?;
        let module = &module;
        // Export the selected test functions under their Emela names so the entry module can call
        // them.
        let exports: Vec<_> = selected
            .iter()
            .map(|&i| program.tests[i].function)
            .collect();
        let options = Options {
            runtime: RuntimeMode::Import(None),
        };
        let entries: Vec<TestEntry> = selected
            .iter()
            .map(|&i| {
                let test = &program.tests[i];
                TestEntry {
                    name: &test.name,
                    export: &module.functions[test.function].name,
                }
            })
            .collect();
        let main = emit_test_main(&format!("./{JS_ENTRY_FILE}"), &entries);
        let mut files = vec![
            OutputFile::new(
                JS_ENTRY_FILE,
                emit_module_exporting(module, &options, &exports),
            ),
            OutputFile::new(RUNTIME_FILE, RUNTIME),
            OutputFile::new(JS_TEST_ENTRY_FILE, main),
        ];
        files.extend(bundled_outputs(module));
        files.extend(host_files);
        Ok(BuildOutput {
            files,
            entry: JS_TEST_ENTRY_FILE.into(),
        })
    }
}

/// How `emela test` runs.
#[derive(Debug, Clone)]
pub struct TestOptions {
    pub out_dir: PathBuf,
    /// The command of the JS host ([`crate::js_host`]).
    pub js_host: PathBuf,
    /// A substring of test names; `None` runs all.
    pub filter: Option<String>,
    /// How node's stderr is handled. Stdout is always captured to read results.
    pub output: Output,
    /// How results are displayed (`[cmd.test.reporter]`).
    pub reporter: Reporter,
    /// Whether [`Reporter::Pretty`] uses color. The caller decides it (`[cmd.test.output]`: only
    /// when stdout is a terminal and `NO_COLOR` is empty or unset); other reporters never do.
    pub color: bool,
}

/// The `emela test` stage: checks, writes the tests out as JS, and runs them one by one on the JS
/// host.
///
/// Results are written to `out` as they arrive, in the form of [`TestOptions::reporter`]. `before_node`
/// is called once after emission and before node starts (even if checking or emission failed);
/// the CLI prints diagnostics there. The result is `None` if diagnostics had errors or node could
/// not start. A diagnostic about failing to start node is appended to `Analysis` after
/// `before_node`.
pub fn test<F: Frontend, B: TestBackend<F::Program>>(
    fs: &dyn FileSystem,
    input: &Input,
    frontend: &mut F,
    backend: &mut B,
    options: &TestOptions,
    before_node: impl FnOnce(&Analysis),
    out: &mut dyn Write,
) -> (Analysis, Option<TestReport>) {
    let (mut analysis, program) = check(fs, input, frontend);
    if backend.runner() == Runner::BuildOnly {
        analysis.diagnostics.push(build_only_diagnostic("test"));
        before_node(&analysis);
        return (analysis, None);
    }
    let filter = options.filter.as_deref();
    let prepared = emit_selected(&mut analysis, program, backend, filter, &options.out_dir)
        .and_then(
            |emitted| match backend.finish(&options.out_dir, emitted.entry) {
                Ok(entry) => Some((entry, emitted.selected, emitted.filtered_out, emitted.lock)),
                Err(diagnostics) => {
                    analysis.diagnostics.extend(diagnostics);
                    None
                }
            },
        );
    before_node(&analysis);
    // The lock is held until the tests have run: the host reads the output while they do.
    let Some((entry, selected, filtered_out, _lock)) = prepared else {
        return (analysis, None);
    };
    let (program, command, spawn_error): (
        PathBuf,
        Command,
        fn(&Path, &std::io::Error) -> Diagnostic,
    ) = match backend.runner() {
        Runner::BuildOnly => {
            analysis.diagnostics.push(build_only_diagnostic("test"));
            return (analysis, None);
        }
        Runner::Node => {
            if let Err(diagnostic) = crate::js_host::check_version(&options.js_host) {
                analysis.diagnostics.push(diagnostic);
                return (analysis, None);
            }
            let mut command = Command::new(&options.js_host);
            command.arg(crate::run::entry_for_child(&entry));
            crate::run::apply_program_cwd(&mut command);
            (options.js_host.clone(), command, crate::run::spawn_error)
        }
        Runner::Native => {
            let mut command = Command::new(crate::run::entry_for_child(&entry));
            crate::run::apply_program_cwd(&mut command);
            (entry.clone(), command, crate::run::native_spawn_error)
        }
        Runner::Wasmtime => {
            let wasmtime = crate::run::wasmtime_program();
            if let Err(diagnostic) = crate::run::check_wasmtime_version(&wasmtime) {
                analysis.diagnostics.push(diagnostic);
                return (analysis, None);
            }
            let command = crate::run::wasmtime_run_command(&wasmtime, &entry);
            (wasmtime, command, crate::run::wasmtime_spawn_error)
        }
    };
    let profiler = backend.profiler();
    if let Some(Err(diagnostic)) = profiler.as_ref().map(Profiler::check) {
        analysis.diagnostics.push(diagnostic);
        return (analysis, None);
    }
    let mut display = report::Display::new(options.reporter, options.color, out);
    let ran = run_tests(
        &program,
        spawn_error,
        command,
        &selected,
        options.output,
        profiler,
        &mut display,
    );
    match ran {
        Ok((results, stderr, profile)) => {
            let report = TestReport {
                results,
                filtered_out,
                stderr,
                profile: profile.as_ref().and_then(|p| p.as_ref().ok()).cloned(),
            };
            display.finish(&report);
            if let Some(Err(diagnostic)) = profile {
                analysis.diagnostics.push(diagnostic);
                return (analysis, None);
            }
            (analysis, Some(report))
        }
        Err(diagnostic) => {
            analysis.diagnostics.push(diagnostic);
            (analysis, None)
        }
    }
}

/// The tests [`emit_selected`] wrote.
pub(crate) struct EmittedTests {
    pub(crate) output: BuildOutput,
    /// The path of the entry of `output`.
    pub(crate) entry: PathBuf,
    /// The names of the tests the entry runs, in order.
    pub(crate) selected: Vec<String>,
    pub(crate) filtered_out: usize,
    /// Keeps another `emela test` from writing over the output.
    pub(crate) lock: OutputLock,
}

/// Writes the tests whose name contains `filter` under `out_dir`, without
/// [`TestBackend::finish`]. Waits while another `emela test` uses `out_dir`.
pub(crate) fn emit_selected<P, B: TestBackend<P>>(
    analysis: &mut Analysis,
    program: Option<P>,
    backend: &mut B,
    filter: Option<&str>,
    out_dir: &Path,
) -> Option<EmittedTests> {
    if analysis.has_errors() {
        return None;
    }
    let Some(program) = program else {
        analysis.diagnostics.push(Diagnostic::error(
            "internal error: the type checker returned no program",
        ));
        return None;
    };
    let names = backend.test_names(&program);
    let selected: Vec<usize> = names
        .iter()
        .enumerate()
        .filter(|(_, name)| filter.is_none_or(|filter| name.contains(filter)))
        .map(|(i, _)| i)
        .collect();
    let output = match backend.emit_tests(&program, &selected, analysis) {
        Ok(output) => output,
        Err(diagnostics) => {
            analysis.diagnostics.extend(diagnostics);
            return None;
        }
    };
    let lock = OutputLock::take(out_dir, || {
        eprintln!(
            "waiting for another `emela` that uses `{}`",
            out_dir.display()
        );
    });
    let entry = match write_output(out_dir, &output) {
        Ok(entry) => entry,
        Err(diagnostic) => {
            analysis.diagnostics.push(diagnostic);
            return None;
        }
    };
    let filtered_out = names.len() - selected.len();
    let selected = selected.into_iter().map(|i| names[i].clone()).collect();
    Some(EmittedTests {
        output,
        entry,
        selected,
        filtered_out,
        lock,
    })
}

/// A result line written by the test runner (`test_runner.mjs`). The C and WASM test programs
/// write the same lines to stdout, so reading and showing results is shared by every target.
#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
enum Event {
    /// The first test starts. Only a profiling build writes it (`[cmd.profile]`), so that the
    /// time of the first test does not include the start of the process.
    Start,
    Result {
        name: String,
        outcome: Outcome,
        #[serde(default)]
        message: String,
        /// The location of a failed assert's defect (`[test.assert]`).
        #[serde(default)]
        location: Option<String>,
    },
    Done,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Outcome {
    Ok,
    Defect,
    Error,
    Interrupted,
}

/// Runs the tests with `command` (node on the entry module, or the test executable; `program`
/// names it in diagnostics), passing results to `display` as they are collected, with the stdout
/// lines that are not result lines. With `profiler`, the tests run under it, and the last value is
/// the summary of the profile or why there is none.
#[allow(clippy::type_complexity)]
fn run_tests(
    program: &Path,
    spawn_error: fn(&Path, &std::io::Error) -> Diagnostic,
    mut command: Command,
    selected: &[String],
    output: Output,
    profiler: Option<Profiler>,
    display: &mut report::Display,
) -> Result<(Vec<TestResult>, Vec<u8>, Option<Result<String, Diagnostic>>), Diagnostic> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(match output {
            Output::Inherit => Stdio::inherit(),
            Output::Capture => Stdio::piped(),
        });
    let deadline = Deadline::start();
    let mut child = command.spawn().map_err(|err| spawn_error(program, &err))?;
    let session = profiler.map(|p| p.attach(child.id()));
    // Read stderr on another thread so a full pipe cannot stall node.
    let stderr = child.stderr.take().map(read_to_end_on_thread);
    // Read stdout on another thread too, so a deadline can stop a child that writes nothing.
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout is piped"));
    let (send_line, lines) = mpsc::channel();
    std::thread::spawn(move || {
        loop {
            let mut line = Vec::new();
            match stdout.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) if send_line.send((line, Instant::now())).is_err() => break,
                Ok(_) => {}
            }
        }
    });

    display.start(selected);
    let mut results = Vec::new();
    let mut times = Vec::new();
    let mut test_start = Instant::now();
    let mut finished = false;
    loop {
        let (line, at_time) = match deadline {
            None => match lines.recv() {
                Ok(line) => line,
                Err(_) => break,
            },
            Some(deadline) => match lines.recv_timeout(deadline.remaining()) {
                Ok(line) => line,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(spawn_error(program, &deadline.stop(&mut child)));
                }
            },
        };
        // What the program wrote without a line ending (`print` of Stdout) comes before the
        // marker of a result on the same line: it is output, and the rest is the result.
        let prefix = TEST_EVENT_PREFIX.as_bytes();
        let at = line
            .windows(prefix.len())
            .position(|w| w == prefix)
            .unwrap_or(line.len());
        let (written, line) = line.split_at(at);
        if !written.is_empty() {
            display.output(written);
        }
        if line.is_empty() {
            continue;
        }
        let event = line
            .strip_prefix(prefix)
            .and_then(|json| serde_json::from_slice::<Event>(json).ok());
        match event {
            Some(Event::Result {
                name,
                outcome,
                message,
                location,
            }) => {
                let outcome = match outcome {
                    Outcome::Ok => TestOutcome::Passed,
                    Outcome::Defect => TestOutcome::Defect(message),
                    Outcome::Error => TestOutcome::Error(message),
                    Outcome::Interrupted => TestOutcome::Interrupted,
                };
                // Only a defect has a location (`[cmd.test.outcome]`).
                let location = location.filter(|_| matches!(outcome, TestOutcome::Defect(_)));
                let result = TestResult {
                    name,
                    outcome,
                    location,
                };
                display.result(&result);
                times.push(TestTime {
                    name: result.name.clone(),
                    elapsed: at_time.saturating_duration_since(test_start),
                });
                test_start = at_time;
                results.push(result);
            }
            Some(Event::Start) => test_start = at_time,
            Some(Event::Done) => finished = true,
            None => display.output(line),
        }
    }
    let status = wait_child(&mut child, deadline).map_err(|err| spawn_error(program, &err))?;
    let ended = Instant::now();
    let stderr = join_reader(stderr);
    if !finished || results.len() < selected.len() {
        // node exited midway (`process.exit` from an external function, or an output error). The
        // test that was running fails, and the rest are reported as not run.
        let code = exit_code(status);
        if let Some(name) = selected.get(results.len()) {
            let result = TestResult {
                name: name.clone(),
                outcome: TestOutcome::Aborted {
                    code,
                    not_run: selected.len() - results.len() - 1,
                },
                location: None,
            };
            display.result(&result);
            times.push(TestTime {
                name: result.name.clone(),
                elapsed: ended.saturating_duration_since(test_start),
            });
            results.push(result);
        }
    }
    let profile = session.map(|s| s.finish(Some(&times)));
    Ok((results, stderr, profile))
}
