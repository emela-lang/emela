//! The `emela test` path (spec chapter 13). Hand-built Core IR test functions stand in for the
//! type checking results, and results and exit codes are checked through codegen-js and node.

use std::path::{Path, PathBuf};

use emela_core::build::*;
use emela_core::{Assert, BinOp, Builtin, Expr, Module, OpTy, TypeId, WithBind};
use emela_driver::{
    AGENT_ENV_VARS, Analysis, BuildOutput, Checked, CoreJs, CoreWasm, Dependencies, DependencyPome,
    DependencyRef, Diagnostic, FileId, Frontend, Input, LowerTests, MemoryFiles, Output,
    OutputFile, ParseOnly, Parsed, Reporter, SourceFile, Target, TestBackend, TestCase, TestModule,
    TestOptions, TestOutcome, TestReport, Typecheck, cc_command, check, runs_in_agent, test,
    wasmtime_program,
};
use emela_resolve::ModuleId;
use emela_syntax::SyntaxFeatures;

use crate::runtime::{scheduled, suspend};

/// A frontend that returns hand-built test IR in place of the type checking results.
struct HandBuiltTests(TestModule);

impl Frontend for HandBuiltTests {
    type Program = TestModule;

    fn parse(&mut self, _: ModuleId, _: FileId, _: &SourceFile, _: SyntaxFeatures) -> Parsed {
        Parsed::default()
    }

    fn check(&mut self, _: &Analysis, _: &[ModuleId]) -> Checked<TestModule> {
        Checked {
            program: Some(self.0.clone()),
            diagnostics: Vec::new(),
        }
    }
}

const PROJECT: &[(&str, &str)] = &[("app/Pome.toml", ""), ("app/src/main.emel", "")];

/// A per-test output directory. Leftovers from earlier runs are removed.
fn out_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("emela-driver-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Runs the `emela test` stage with the `plain` reporter. Returns (diagnostics, report, what was
/// written to stdout).
fn run_tests<P, F: Frontend<Program = P>, B: TestBackend<P>>(
    name: &str,
    sources: &[(&str, &str)],
    frontend: &mut F,
    backend: &mut B,
    filter: Option<&str>,
) -> (Analysis, Option<TestReport>, String) {
    run_tests_with(
        name,
        sources,
        frontend,
        backend,
        filter,
        Reporter::Plain,
        false,
    )
}

/// [`run_tests`] with another reporter, and color for `pretty`.
fn run_tests_with<P, F: Frontend<Program = P>, B: TestBackend<P>>(
    name: &str,
    sources: &[(&str, &str)],
    frontend: &mut F,
    backend: &mut B,
    filter: Option<&str>,
    reporter: Reporter,
    color: bool,
) -> (Analysis, Option<TestReport>, String) {
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let options = TestOptions {
        out_dir: out_dir(name),
        js_host: emela_driver::js_host_program(),
        filter: filter.map(Into::into),
        output: Output::Capture,
        reporter,
        color,
    };
    let mut called = 0;
    let mut out = Vec::new();
    let (analysis, report) = test(
        &fs,
        &input,
        frontend,
        backend,
        &options,
        |_| called += 1,
        &mut out,
    );
    assert_eq!(called, 1);
    let _ = std::fs::remove_dir_all(&options.out_dir);
    (analysis, report, String::from_utf8(out).unwrap())
}

fn run_ir(name: &str, tests: TestModule, filter: Option<&str>) -> (TestReport, String) {
    run_ir_with(name, tests, filter, Reporter::Plain, false)
}

fn run_ir_with(
    name: &str,
    tests: TestModule,
    filter: Option<&str>,
    reporter: Reporter,
    color: bool,
) -> (TestReport, String) {
    let (analysis, report, out) = run_tests_with(
        name,
        PROJECT,
        &mut HandBuiltTests(tests),
        &mut CoreJs,
        filter,
        reporter,
        color,
    );
    assert!(
        analysis.diagnostics.is_empty(),
        "{:?}",
        analysis.diagnostics
    );
    (report.unwrap(), out)
}

/// `fn add(a, b) = a + b` and tests using it (success, a failing assert, panic, division by zero,
/// a non-comparison assert, and a function named after a JS reserved word).
fn sample() -> TestModule {
    let mut m = Module::new();
    let add = m.declare("add", false);
    let (a, b) = (m.local("a", TypeId::INT), m.local("b", TypeId::INT));
    m.define(
        add,
        vec![a, b],
        TypeId::INT,
        bin(BinOp::Add, OpTy::Int, var(a), var(b)),
    );
    let mut tests = Vec::new();
    let mut case = |m: &mut Module, fn_name: &str, name: &str, body: Expr| {
        // Test functions return `()` (spec 13.1).
        let f = m.declare(fn_name, false);
        m.define(f, vec![], TypeId::UNIT, body);
        tests.push(TestCase {
            name: name.to_owned(),
            function: f,
        });
    };
    let add_eq = |n: i32, expected: i32| {
        Assert::compare(
            BinOp::Eq,
            OpTy::Int,
            TypeId::INT,
            call(add, vec![int(1), int(n)]),
            int(expected),
            &format!("add(1, {n}) == {expected}"),
        )
    };
    case(&mut m, "adds", "adds", add_eq(2, 3));
    case(&mut m, "adds_wrong", "adds_wrong", add_eq(2, 4));
    case(
        &mut m,
        "panics",
        "panics",
        builtin(Builtin::Panic, vec![string("boom")]),
    );
    case(
        &mut m,
        "divides_by_zero",
        "divides_by_zero",
        bin(BinOp::Div, OpTy::Int, int(1), int(0)),
    );
    case(
        &mut m,
        "contains",
        "Util.contains",
        Assert::bool(
            builtin(Builtin::StringContains, vec![string("abc"), string("b")]),
            "String.contains(\"abc\", \"b\")",
        ),
    );
    // A name clashing with a JS reserved word is emitted as `new$` and exported as `new`.
    case(
        &mut m,
        "new",
        "Util.new",
        Assert::compare(
            BinOp::Ne,
            OpTy::String,
            TypeId::STRING,
            string("a"),
            string("a"),
            "",
        ),
    );
    TestModule { module: m, tests }
}

#[test]
fn reports_each_test_and_keeps_going_after_failures() {
    let (report, out) = run_ir("sample", sample(), None);
    insta::assert_snapshot!(out);
    assert_eq!((report.passed(), report.failed()), (2, 4));
    assert_eq!(report.exit_code(), 1);
    assert_eq!(
        report.results[1].outcome,
        TestOutcome::Defect("assertion failed: add(1, 2) == 4\n  left: 3\n right: 4".into())
    );
}

#[test]
fn filter_selects_by_substring() {
    let (report, out) = run_ir("filter", sample(), Some("Util."));
    assert_eq!(
        out,
        "running 2 tests\n\
         test Util.contains ... ok\n\
         test Util.new ... FAILED\n\
         \n\
         failures:\n\
         \n\
         ---- Util.new ----\n\
         defect: assertion failed: left != right\n  left: \"a\"\n right: \"a\"\n\
         \n\
         failures:\n    Util.new\n\
         \n\
         test result: FAILED. 1 passed; 1 failed; 4 filtered out\n"
    );
    assert_eq!(report.filtered_out, 4);

    let (report, out) = run_ir("filter-ok", sample(), Some("adds"));
    assert_eq!(report.results.len(), 2);
    assert!(out.ends_with("test result: FAILED. 1 passed; 1 failed; 4 filtered out\n"));

    let (report, out) = run_ir("filter-one", sample(), Some("contains"));
    assert_eq!(
        out,
        "running 1 test\ntest Util.contains ... ok\n\ntest result: ok. 1 passed; 0 failed; 5 filtered out\n"
    );
    assert_eq!(report.exit_code(), 0);
}

#[test]
fn passing_tests_exit_with_zero() {
    let mut tests = sample();
    tests
        .tests
        .retain(|t| t.name == "adds" || t.name == "Util.contains");
    let (report, out) = run_ir("ok", tests, None);
    assert_eq!(
        out,
        "running 2 tests\ntest adds ... ok\ntest Util.contains ... ok\n\ntest result: ok. 2 passed; 0 failed; 0 filtered out\n"
    );
    assert!(report.is_ok());
    assert_eq!(report.exit_code(), 0);
}

#[test]
fn no_tests() {
    let (report, out) = run_ir("none", TestModule::default(), None);
    assert_eq!(
        out,
        "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 filtered out\n"
    );
    assert_eq!(report.exit_code(), 0);
}

#[test]
fn stderr_of_tests_is_captured() {
    let mut m = Module::new();
    let f = m.declare("shows", false);
    let ints = m.list(TypeId::INT);
    m.define(
        f,
        vec![],
        ints,
        builtin_ty(
            Builtin::Dbg,
            vec![ints],
            vec![list(TypeId::INT, vec![int(1)])],
        ),
    );
    let tests = TestModule {
        module: m,
        tests: vec![TestCase {
            name: "shows".into(),
            function: f,
        }],
    };
    let (report, _) = run_ir("stderr", tests, None);
    assert!(report.is_ok());
    assert_eq!(String::from_utf8(report.stderr).unwrap(), "[1]\n");
}

/// An output stage emitting hand-written JS tests.
struct HandWrittenTests {
    names: Vec<&'static str>,
    js: &'static str,
}

impl TestBackend<()> for HandWrittenTests {
    fn test_names(&self, _: &()) -> Vec<String> {
        self.names.iter().map(|n| n.to_string()).collect()
    }

    fn emit_tests(
        &mut self,
        _: &(),
        selected: &[usize],
        _: &Analysis,
    ) -> Result<BuildOutput, Vec<Diagnostic>> {
        let entries: Vec<_> = selected
            .iter()
            .map(|&i| emela_codegen_js::TestEntry {
                name: self.names[i],
                export: self.names[i],
            })
            .collect();
        Ok(BuildOutput {
            files: vec![
                OutputFile::new("main.mjs", self.js),
                OutputFile::new(
                    "test.mjs",
                    emela_codegen_js::emit_test_main("./main.mjs", &entries),
                ),
            ],
            entry: "test.mjs".into(),
        })
    }
}

#[test]
fn foreign_exceptions_are_defects() {
    let (_, report, out) = run_tests(
        "foreign",
        PROJECT,
        &mut ParseOnly::new(),
        &mut HandWrittenTests {
            names: vec!["throws", "prints"],
            js: "export function throws() { null.x; }\nexport function prints() { console.log(\"from the test\"); }\n",
        },
        None,
    );
    let report = report.unwrap();
    assert!(matches!(
        &report.results[0].outcome,
        TestOutcome::Defect(m) if m.starts_with("TypeError: ")
    ));
    assert!(report.results[1].outcome.is_passed());
    // Stdout lines that are not result lines pass through.
    assert!(out.contains("from the test\ntest prints ... ok\n"), "{out}");
}

#[test]
fn runner_exiting_midway_fails_the_running_test() {
    let (_, report, out) = run_tests(
        "abort",
        PROJECT,
        &mut ParseOnly::new(),
        &mut HandWrittenTests {
            names: vec!["first", "exits", "third", "fourth"],
            js: "export function first() {}\nexport function exits() { process.exit(3); }\nexport function third() {}\nexport function fourth() {}\n",
        },
        None,
    );
    let report = report.unwrap();
    assert_eq!(
        report.results[1].outcome,
        TestOutcome::Aborted {
            code: 3,
            not_run: 2
        }
    );
    assert_eq!(report.exit_code(), 1);
    assert!(
        out.contains(
            "---- exits ----\nthe test runner exited with code 3 while running this test; 2 tests after it did not run\n"
        ),
        "{out}"
    );
}

/// `[cmd.test.output]` agent: no header and nothing for passed tests; `FAIL <name>` and the
/// details for each failure in run order, separated by blank lines; a blank line, then the summary
/// line of `plain`.
#[test]
fn agent_reporter_prints_only_failures_and_the_summary() {
    let (report, out) = run_ir_with("agent", sample(), None, Reporter::Agent, false);
    assert_eq!(report.exit_code(), 1);
    insta::assert_snapshot!(out);
    assert!(!out.contains("running"), "{out}");
    assert!(!out.contains("adds ..."), "{out}");
    // The name of a failure is printed once.
    assert_eq!(out.matches("adds_wrong").count(), 1, "{out}");
    assert!(
        out.ends_with("\n\ntest result: FAILED. 2 passed; 4 failed; 0 filtered out\n"),
        "{out}"
    );
}

/// `[cmd.test.output]` agent: the summary line is printed even when every test passed, with no
/// blank line before it.
#[test]
fn agent_reporter_prints_the_summary_when_all_pass() {
    let mut tests = sample();
    tests
        .tests
        .retain(|t| t.name == "adds" || t.name == "Util.contains");
    let (report, out) = run_ir_with("agent-ok", tests, None, Reporter::Agent, false);
    assert!(report.is_ok());
    assert_eq!(out, "test result: ok. 2 passed; 0 failed; 0 filtered out\n");

    let (_, out) = run_ir_with(
        "agent-none",
        TestModule::default(),
        None,
        Reporter::Agent,
        false,
    );
    assert_eq!(out, "test result: ok. 0 passed; 0 failed; 0 filtered out\n");

    let (_, out) = run_ir_with(
        "agent-filter",
        sample(),
        Some("contains"),
        Reporter::Agent,
        false,
    );
    assert_eq!(out, "test result: ok. 1 passed; 0 failed; 5 filtered out\n");
}

/// `[cmd.test.output]` agent: what a failed test wrote to stdout follows its details in full; what
/// a passed test wrote is not printed.
#[test]
fn agent_reporter_prints_the_output_of_failed_tests_only() {
    let (_, report, out) = run_tests_with(
        "agent-output",
        PROJECT,
        &mut ParseOnly::new(),
        &mut HandWrittenTests {
            names: vec!["quiet", "noisy_pass", "noisy_fail", "last"],
            js: "export function quiet() {}\n\
                 export function noisy_pass() { console.log(\"from the passed test\"); }\n\
                 export function noisy_fail() { for (let i = 0; i < 50; i++) console.log(`line ${i}`); null.x; }\n\
                 export function last() {}\n",
        },
        None,
        Reporter::Agent,
        false,
    );
    assert_eq!(report.unwrap().exit_code(), 1);
    assert!(!out.contains("from the passed test"), "{out}");
    let lines: String = (0..50).map(|i| format!("line {i}\n")).collect();
    let (head, rest) = out.split_once('\n').unwrap();
    assert_eq!(head, "FAIL noisy_fail");
    assert!(rest.starts_with("defect: TypeError: "), "{out}");
    assert!(
        out.ends_with(&format!(
            "\n{lines}\ntest result: FAILED. 3 passed; 1 failed; 0 filtered out\n"
        )),
        "{out}"
    );
}

/// `[cmd.test.output]` agent: a test during which the runner exited is a failure, and what it wrote
/// before exiting is its output.
#[test]
fn agent_reporter_prints_a_runner_exit() {
    let (_, _, out) = run_tests_with(
        "agent-abort",
        PROJECT,
        &mut ParseOnly::new(),
        &mut HandWrittenTests {
            names: vec!["first", "exits", "third"],
            js: "export function first() { console.log(\"first\"); }\nexport function exits() { console.log(\"bye\"); process.exit(3); }\nexport function third() {}\n",
        },
        None,
        Reporter::Agent,
        false,
    );
    assert_eq!(
        out,
        "FAIL exits\n\
         the test runner exited with code 3 while running this test; 1 test after it did not run\n\
         bye\n\
         \n\
         test result: FAILED. 1 passed; 1 failed; 0 filtered out\n"
    );
}

/// `[cmd.test.output]` agent and plain: the same input gives the same output (no elapsed time).
#[test]
fn agent_and_plain_reporters_are_deterministic() {
    for reporter in [Reporter::Agent, Reporter::Plain] {
        let (_, first) = run_ir_with("same-1", sample(), None, reporter, false);
        let (_, second) = run_ir_with("same-2", sample(), None, reporter, false);
        assert_eq!(first, second, "{reporter:?}");
    }
}

/// `[cmd.test.output]` pretty: every failed test is shown with its details. Without color, no
/// escape sequence is written.
#[test]
fn pretty_reporter_shows_every_failure() {
    let (report, out) = run_ir_with("pretty", sample(), None, Reporter::Pretty, false);
    assert_eq!(report.exit_code(), 1);
    assert!(!out.contains('\x1b'), "{out}");
    for result in report.results.iter().filter(|r| !r.outcome.is_passed()) {
        let details = match &result.outcome {
            TestOutcome::Defect(message) => format!("defect: {message}"),
            TestOutcome::Error(message) => format!("error: {message}"),
            outcome => panic!("{outcome:?}"),
        };
        // A comparison assert may be laid out differently; its first line is kept.
        let first = details.lines().next().unwrap();
        assert!(out.contains(&result.name), "{out}");
        assert!(out.contains(first), "{first}\n{out}");
    }
    // Passed tests are listed too.
    assert!(out.contains("Util.contains"), "{out}");

    let (_, out) = run_ir_with("pretty-color", sample(), None, Reporter::Pretty, true);
    assert!(out.contains('\x1b'), "{out}");
}

/// `[cmd.test.reporter]`: `agent` inside a coding agent, else `pretty` at a terminal, else
/// `plain`.
#[test]
fn reporter_is_detected_from_the_environment() {
    assert_eq!(Reporter::detect(true, true), Reporter::Agent);
    assert_eq!(Reporter::detect(true, false), Reporter::Agent);
    assert_eq!(Reporter::detect(false, true), Reporter::Pretty);
    assert_eq!(Reporter::detect(false, false), Reporter::Plain);
}

/// `[cmd.test.reporter]`: the command runs inside a coding agent when `AI_AGENT` is set and not
/// empty.
#[test]
fn ai_agent_means_a_coding_agent() {
    use std::ffi::OsString;
    let env = |vars: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            vars.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| OsString::from(v))
        }
    };
    assert!(AGENT_ENV_VARS.contains(&"AI_AGENT"));
    assert!(runs_in_agent(env(&[("AI_AGENT", "1")])));
    assert!(runs_in_agent(env(&[("AI_AGENT", "some-agent")])));
    assert!(!runs_in_agent(env(&[("AI_AGENT", "")])));
    assert!(!runs_in_agent(env(&[])));
    assert!(!runs_in_agent(env(&[("PATH", "/bin")])));
    // Each of the other variables means the same.
    for var in AGENT_ENV_VARS {
        assert!(
            runs_in_agent(|name| (name == *var).then(|| "1".into())),
            "{var}"
        );
        assert!(
            !runs_in_agent(|name| (name == *var).then(OsString::new)),
            "{var}"
        );
    }
}

#[test]
fn missing_node_is_a_diagnostic() {
    let fs = MemoryFiles::new(PROJECT.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let options = TestOptions {
        out_dir: out_dir("no-node"),
        js_host: PathBuf::from("/nonexistent/node"),
        filter: None,
        output: Output::Capture,
        reporter: Reporter::Plain,
        color: false,
    };
    let mut out = Vec::new();
    let (analysis, report) = test(
        &fs,
        &input,
        &mut HandBuiltTests(sample()),
        &mut CoreJs,
        &options,
        |_| {},
        &mut out,
    );
    let _ = std::fs::remove_dir_all(&options.out_dir);
    assert!(report.is_none());
    assert_eq!(analysis.diagnostics.len(), 1);
    assert_eq!(
        analysis.diagnostics[0].message,
        "`/nonexistent/node` not found"
    );
}

const SOURCE_TESTS: &[(&str, &str)] = &[
    ("app/Pome.toml", ""),
    (
        "app/src/main.emel",
        "fn add(a: Int, b: Int) -> Int { a + b }\n\n@test\nfn adds() {\n  assert add(1, 2) == 3\n}\n\n@test\nfn takes(x: Int) {\n  assert x == 1\n}\n\n@test\ntype Item(x: Int)\n\n@test()\nfn with_args() {}\n",
    ),
    (
        "app/src/http/client.emel",
        "@test\nfn gets() {\n  assert True\n}\n\n@test\n@external(js, \"x\")\nfn foreign()\n",
    ),
];

#[test]
fn collects_test_functions_from_source() {
    let fs = MemoryFiles::new(SOURCE_TESTS.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let (analysis, program) = check(&fs, &input, &mut Typecheck::default());
    let tests: Vec<_> = program
        .unwrap()
        .tests
        .iter()
        .map(|t| t.test.display_name.clone())
        .collect();
    // Just the function name in the entry module; other modules get the module name.
    assert_eq!(tests, ["Http.Client.gets", "adds"]);
    let rendered = emela_driver::render(&analysis.diagnostics, &analysis.sources, false);
    insta::assert_snapshot!(rendered);
}

#[test]
fn source_tests_run_through_lowering() {
    // `@test` functions in source are lowered (`LowerTests`) and run on node.
    let sources = &[
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            "\
fn add(a: Int, b: Int) -> Int { a + b }

@test
fn adds() {
  assert add(1, 2) == 3
}

@test
fn fails() {
  assert add(1, 2) == 4
}
",
        ),
        (
            "app/src/util.emel",
            "@test\nfn in_util() {\n  assert List.map([1], |x| x + 1) == [2]\n}\n",
        ),
    ];
    let (analysis, report, out) = run_tests(
        "source",
        sources,
        &mut LowerTests::default(),
        &mut CoreJs,
        None,
    );
    assert!(
        analysis.diagnostics.is_empty(),
        "{:?}",
        analysis.diagnostics
    );
    let report = report.unwrap();
    let results: Vec<_> = report
        .results
        .iter()
        .map(|r| (r.name.as_str(), matches!(r.outcome, TestOutcome::Passed)))
        .collect();
    assert_eq!(
        results,
        [("adds", true), ("fails", false), ("Util.in_util", true)]
    );
    insta::assert_snapshot!(out);
}

#[test]
fn test_functions_cannot_be_used_outside_tests() {
    let sources = &[
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            "fn main() {\n  adds()\n}\n\n@test\nfn adds() {\n  assert True\n}\n\n@test\nfn calls_adds() {\n  adds()\n}\n",
        ),
    ];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let (analysis, _) = check(&fs, &input, &mut Typecheck::default());
    // References between test functions (`calls_adds`) are allowed.
    let codes: Vec<_> = analysis.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, [Some("E2204")]);
}

#[test]
fn unhandled_errors_fail_only_that_test() {
    // An unhandled error fails that test, and the other tests continue (spec 13.3). A test
    // function's E need not be empty.
    let sources = &[
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            "\
error NotFound(id: Int) derive Show

fn find(id: Int) -> Int fails NotFound {
  if id > 0 { id } else { fail NotFound(id:) }
}

@test
fn finds() {
  assert find(1) == 1
}

@test
fn not_found() {
  assert find(0) == 0
}

@test
fn escapes() {
  assert (find(0) escape { NotFound(id:) -> id - 1 }) == -1
}
",
        ),
    ];
    let (analysis, report, out) = run_tests(
        "unhandled",
        sources,
        &mut LowerTests::default(),
        &mut CoreJs,
        None,
    );
    assert!(
        analysis.diagnostics.is_empty(),
        "{:?}",
        analysis.diagnostics
    );
    let report = report.unwrap();
    let results: Vec<_> = report
        .results
        .iter()
        .map(|r| (r.name.as_str(), r.outcome.clone()))
        .collect();
    assert_eq!(
        results,
        [
            ("finds", TestOutcome::Passed),
            ("not_found", TestOutcome::Error("NotFound(id: 0)".into())),
            ("escapes", TestOutcome::Passed),
        ]
    );
    insta::assert_snapshot!(out);
}

/// Declares `$check` as one test per target: `$check::js`, `$check::native` and `$check::wasm`.
///
/// The run on Bun in `.github/workflows/ci-rust.yml` leaves out
/// `runtime::test_runner::.*::(native|wasm)$`, which start no JS host.
macro_rules! on_targets {
    ($check:ident, $($target:ident),+) => {
        mod $check {
            $(
                #[test]
                fn $target() {
                    let target = match stringify!($target) {
                        "js" => super::Target::Js,
                        "native" => super::Target::Native,
                        "wasm" => super::Target::Wasm,
                        other => panic!("unknown target `{other}`"),
                    };
                    super::$check(target);
                }
            )+
        }
    };
}

on_targets!(
    an_error_without_show_is_named_in_a_test_result,
    js,
    native,
    wasm
);

fn an_error_without_show_is_named_in_a_test_result(target: Target) {
    // The display of an error in a test result is the same as for an error reaching main
    // (`[cmd.test.outcome]`, `[dyn.error]`): the name only when the type does not satisfy Show.
    // Every target shows the same.
    let sources = &[
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            "\
error Nope

@test
fn fails() {
  fail Nope
}

@test
fn passes() {
  assert 1 + 1 == 2
}
",
        ),
    ];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let Some((out, _)) = run_on_target("error-name", &fs, &input, target, Reporter::Plain) else {
        return;
    };
    assert!(
        out.contains("---- fails ----\nerror: Nope\n"),
        "{target}: {out}"
    );
    assert!(
        out.contains("test result: FAILED. 1 passed; 1 failed"),
        "{target}: {out}"
    );
}

on_targets!(
    a_test_that_another_test_calls_returns_a_value,
    js,
    native,
    wasm
);

/// The runner calls `pair` and `unit` for one value, whatever `calls` does with the parts of it.
/// The counts keep the Core IR optimiser from running the tests.
fn a_test_that_another_test_calls_returns_a_value(target: Target) {
    let sources = &[
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            "\
fn count(i: Int, n: Int) -> Int {
  if i == n { i } else { count(i + 1, n) }
}

@test
fn pair() -> (Int, String) {
  if count(0, 50000) == 0 { pair() } else { (1, \"a#{2}\") }
}

@test
fn unit() -> Option[()] {
  if count(0, 50000) == 0 { unit() } else { Some(()) }
}

@test
fn calls() {
  (n, s) = pair()
  assert \"#{n}#{s}\" == \"1a2\"
  found = unit() match {
    Some(_) -> True
    None -> False
  }
  assert found
}
",
        ),
    ];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let Some((out, _)) = run_on_target("test-value", &fs, &input, target, Reporter::Plain) else {
        return;
    };
    assert!(
        out.contains("test result: ok. 3 passed; 0 failed"),
        "{target}: {out}"
    );
}

#[test]
fn tests_provide_effects_with_handlers() {
    // A test function's R is empty, so handlers are provided with `with` (spec 13.3). A failure in
    // the body of a swapped-in handler's operation propagates to the operation's caller.
    let sources = &[
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            "\
import Std.Console.{Console, SystemConsole}\n\nerror Down(reason: String)

effect Store {
  fn get(key: String) -> Int fails Down
}

handler FixedStore: Store {
  fn get(key) { String.length(key) }
}

handler DownStore: Store {
  fn get(key) { fail Down(reason: key) }
}

fn total(keys: List[String]) -> Int fails Down {
  with store = Store {
    List.fold(keys, 0, |acc, k| acc + store.get(k))\n  }
}

@test
fn fixed() {
  with FixedStore { assert total([\"ab\", \"c\"]) == 3 }
}

@test
fn down() {
  r = with DownStore { total([\"x\"]) } escape { Down(reason:) -> String.length(reason) * 10 }
  assert r == 10
}

@test
fn printed() {
  console <- Console\n  with SystemConsole { console.print_line(\"from test\") }
}
",
        ),
    ];
    let (analysis, report, _) = run_tests(
        "effects",
        sources,
        &mut LowerTests::default(),
        &mut CoreJs,
        None,
    );
    assert!(
        analysis.diagnostics.is_empty(),
        "{:?}",
        analysis.diagnostics
    );
    let report = report.unwrap();
    let results: Vec<_> = report
        .results
        .iter()
        .map(|r| (r.name.as_str(), matches!(r.outcome, TestOutcome::Passed)))
        .collect();
    assert_eq!(
        results,
        [("fixed", true), ("down", true), ("printed", true)]
    );
}

#[test]
fn suspended_tests_are_awaited_or_exhausted() {
    // A suspending test function is awaited. A test whose wait never ends, or that
    // hits a defect inside a host callback, is reported as failed and the rest continue
    // (spec 14.5).
    let mut m = scheduled::module();
    let resolve = suspend::resolve(&mut m);
    let set_timeout = suspend::set_timeout(&mut m);
    let (never, wait) = suspend::never(&mut m);
    let callback = m.fn_type(vec![], TypeId::UNIT);
    let mut tests = Vec::new();
    let mut case = |m: &mut Module, name: &str, suspends: bool, body: Expr| {
        let f = m.declare(name, false);
        m.functions[f].suspends = suspends;
        m.define(f, vec![], TypeId::UNIT, body);
        tests.push(TestCase {
            name: name.to_owned(),
            function: f,
        });
    };
    let awaited = Assert::compare(
        BinOp::Eq,
        OpTy::Int,
        TypeId::INT,
        call_suspends(resolve, vec![int(1)]),
        int(1),
        "resolve(1) == 1",
    );
    case(&mut m, "awaits", true, awaited);
    let h = m.local("h", m.handler_type(wait));
    let forever = Expr::With {
        binds: vec![WithBind::new(h, call(never, vec![]))],
        body: Box::new(suspend::forever(wait, h)),
    };
    case(&mut m, "waits_forever", true, forever);
    let (h, x) = (
        m.local("h", m.handler_type(wait)),
        m.local("_", TypeId::UNIT),
    );
    let late = Expr::With {
        binds: vec![WithBind::new(h, call(never, vec![]))],
        body: Box::new(let_(
            x,
            call(
                set_timeout,
                vec![
                    lambda(
                        vec![],
                        callback,
                        builtin(Builtin::Panic, vec![string("late")]),
                    ),
                    int(0),
                ],
            ),
            suspend::forever(wait, h),
        )),
    };
    case(&mut m, "panics_later", true, late);
    case(&mut m, "plain", false, unit());
    let log = suspend::log(&mut m);
    let (h, r) = (
        m.local("h", m.handler_type(wait)),
        m.local("r", m.handler_type(wait)),
    );
    let pool = suspend::released(&mut m, log, r, "Pool", "released");
    let releasing = Expr::With {
        binds: vec![pool, WithBind::new(h, call(never, vec![]))],
        body: Box::new(suspend::forever(wait, h)),
    };
    case(&mut m, "releases_when_exhausted", true, releasing);

    let functions: Vec<_> = tests.iter().map(|t| t.function).collect();
    let (m, functions) = scheduled::reached_from(&m, &functions);
    for (test, function) in tests.iter_mut().zip(functions) {
        test.function = function;
    }
    let (report, out) = run_ir("suspend", TestModule { module: m, tests }, None);
    let outcomes: Vec<_> = report
        .results
        .iter()
        .map(|r| (r.name.as_str(), r.outcome.clone()))
        .collect();
    assert_eq!(
        outcomes,
        [
            ("awaits", TestOutcome::Passed),
            (
                "waits_forever",
                TestOutcome::Defect(
                    "the host will not complete `pending`\nnote: a task waits for `pending`".into()
                )
            ),
            ("panics_later", TestOutcome::Defect("late".into())),
            ("plain", TestOutcome::Passed),
            (
                "releases_when_exhausted",
                TestOutcome::Defect(
                    "the host will not complete `pending`\nnote: a task waits for `pending`".into()
                )
            ),
        ]
    );
    assert!(
        out.contains("released\ntest releases_when_exhausted ... FAILED\n"),
        "{out}"
    );
    assert!(
        out.contains("---- waits_forever ----\ndefect: the host will not complete `pending`\n"),
        "{out}"
    );
}

#[test]
fn tests_can_use_js_clock() {
    // The bundled Clock's `.mjs` is written into the test output too (under `emela_core/`). A test
    // that sleeps waits to be resumed.
    let sources = &[
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            "import Std.Clock.{Clock, SystemClock}\nimport Std.Instant.{Instant}\nimport Std.Duration.{Duration}\n\nfn main() {}\n\n@test\nfn clock_moves_forward() {\n  with SystemClock {\n    clock <- Clock\n    start = clock.now()\n    clock.sleep(20)\n    d = clock.now() |> Instant.since(start)\n    assert Duration.to_milliseconds(d) >= 15\n  }\n}\n",
        ),
    ];
    let (analysis, report, _) = run_tests(
        "js-clock",
        sources,
        &mut LowerTests::default(),
        &mut CoreJs,
        None,
    );
    assert!(
        analysis.diagnostics.is_empty(),
        "{:?}",
        analysis.diagnostics
    );
    let report = report.unwrap();
    assert!(
        matches!(report.results[0].outcome, TestOutcome::Passed),
        "{report:?}"
    );
}

#[test]
fn tests_run_stateful_handlers() {
    // A stateful handler inside a test function also runs its release however it ends: value,
    // error (init failure), or interruption (spec 14.2, 14.5). Its output comes before the test's
    // result line.
    let sources = &[
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            r##"import Std.Console.{Console, SystemConsole}
import Std.Queue.{Queue, QueueClosed}

error Down

effect Users {
  fn find(id: Int) -> String
}

effect Wait {
  suspend fn forever() -> ()
}

handler Pool(name: String): Users {
  init {
    console <- Console
    console.print_line("open")
    Self(name: "pool")
  }
  release {
    console <- Console
    console.print_line("close #{self.name}")
  }
  fn find(id) { "#{self.name} #{id}" }
}

handler Broken: Wait {
  init { fail Down }
  fn forever() { () }
}

handler Stuck: Wait {
  fn forever() {
    queue <- Queue[()]
    queue.take() escape { QueueClosed -> panic("closed") }
  }
}

fn main() {}

@test
fn finds() {
  users <- Users
  with SystemConsole, Pool() { assert users.find(1) == "pool 1" }
}

@test
fn init_fails() {
  users <- Users
  with SystemConsole, Pool(), Broken() { users.find(1) }
}

@test
fn stuck() {
  wait <- Wait
  with SystemConsole, Pool(), Queue[()](capacity: 1), Stuck { wait.forever() }
}
"##,
        ),
    ];
    let (analysis, report, out) = run_tests(
        "stateful",
        sources,
        &mut LowerTests::default(),
        &mut CoreJs,
        None,
    );
    assert!(
        crate::only_deprecations(&analysis),
        "{:?}",
        analysis.diagnostics
    );
    let outcomes: Vec<_> = report
        .unwrap()
        .results
        .iter()
        .map(|r| (r.name.clone(), r.outcome.clone()))
        .collect();
    assert_eq!(
        outcomes,
        [
            ("finds".to_owned(), TestOutcome::Passed),
            ("init_fails".to_owned(), TestOutcome::Error("Down".into())),
            (
                "stuck".to_owned(),
                TestOutcome::Defect(
                    "deadlock\nnote: the body waits in `take` of `Queue[()]`".into()
                )
            ),
        ]
    );
    assert!(
        out.contains("open\nclose pool\ntest finds ... ok\n"),
        "{out}"
    );
    assert!(
        out.contains("open\nclose pool\ntest init_fails ... FAILED\n"),
        "{out}"
    );
    assert!(
        out.contains("open\nclose pool\ntest stuck ... FAILED\n"),
        "{out}"
    );
}

#[test]
fn state_and_test_handlers_in_tests() {
    // Tests use State.run and the bundled TestConsole and TestClock (spec 8.8, chapter 13, 15.2).
    // TestClock runs on virtual time and depends on Async, so the test function may suspend.
    let sources = &[
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            r##"import Std.Console.{Console, TestConsole}
import Std.Clock.{Clock, TestClock}
import Std.State.{State}
import Std.Instant.{Instant}
import Std.Duration.{Duration}

error Boom

fn greet(id: Int) -> () uses { Console } {
  console <- Console
  console.print_line("Hello, #{id}!")
}

fn wait_twice() -> Duration uses { Clock } {
  clock <- Clock
  start = clock.now()
  clock.sleep(250)
  clock.sleep(750)
  clock.now() |> Instant.since(start)
}

@test
fn greets() {
  (_, lines) = State.run([], || with TestConsole { greet(1) })
  assert lines == ["Hello, 1!"]
}

@test
fn clock_moves() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  (d, end) = State.run(start, || with TestClock { wait_twice() })
  assert Duration.to_milliseconds(d) == Int64.from_int(1000)
  assert Instant.to_unix_milliseconds(end) == Int64.from_int(1000)
}

@test
fn two_states() {
  ((_, s), n) = State.run(1, || {
    State.run("a", || {
      state <- State[Int]
      state.update(|n| n + 41)
      state2 <- State[String]
      state2.update(|s| String.append(s, "b"))
    })
  })
  assert n == 42
  assert s == "ab"
}

@test
fn failure_drops_the_state() {
  State.run(0, || {
    state <- State[Int]
    state.set(1)
    fail Boom
  })
}
"##,
        ),
    ];
    let (analysis, report, _) = run_tests(
        "state",
        sources,
        &mut LowerTests::default(),
        &mut CoreJs,
        None,
    );
    assert!(
        analysis.diagnostics.is_empty(),
        "{:?}",
        analysis.diagnostics
    );
    let outcomes: Vec<_> = report
        .unwrap()
        .results
        .iter()
        .map(|r| (r.name.clone(), r.outcome.clone()))
        .collect();
    assert_eq!(
        outcomes,
        [
            ("greets".to_owned(), TestOutcome::Passed),
            ("clock_moves".to_owned(), TestOutcome::Passed),
            ("two_states".to_owned(), TestOutcome::Passed),
            (
                "failure_drops_the_state".to_owned(),
                TestOutcome::Error("Boom".into())
            ),
        ]
    );
}

/// Whether `program --version` starts; prints why a target is skipped otherwise.
fn starts(program: &Path, args: &[String]) -> bool {
    let ok = std::process::Command::new(program)
        .args(args)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("skipping a target: cannot start `{}`", program.display());
    }
    ok
}

/// Runs the tests of `sources` on `target` with the `emela test` frontend. `None` when the
/// target's tool (the C compiler, wasmtime) cannot start.
fn run_on(
    name: &str,
    fs: &MemoryFiles,
    input: &Input,
    target: Target,
    reporter: Reporter,
) -> Option<(Analysis, Option<TestReport>, String)> {
    let mut frontend = LowerTests::default().with_target(target);
    let options = TestOptions {
        out_dir: out_dir(&format!("{name}-{target}")),
        js_host: emela_driver::js_host_program(),
        filter: None,
        output: Output::Capture,
        reporter,
        color: false,
    };
    let mut out = Vec::new();
    let (analysis, report) = match target {
        Target::Js => test(
            fs,
            input,
            &mut frontend,
            &mut CoreJs,
            &options,
            |_| {},
            &mut out,
        ),
        Target::Native => {
            let (cc, flags) = cc_command();
            if !starts(&cc, &flags) {
                return None;
            }
            let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
            test(
                fs,
                input,
                &mut frontend,
                &mut crate::c_common::with_cached_runtime(&cc, &flags),
                &options,
                |_| {},
                &mut out,
            )
        }
        Target::Wasm => {
            if !starts(&wasmtime_program(), &[]) {
                return None;
            }
            test(
                fs,
                input,
                &mut frontend,
                &mut CoreWasm::default(),
                &options,
                |_| {},
                &mut out,
            )
        }
    };
    let _ = std::fs::remove_dir_all(&options.out_dir);
    Some((analysis, report, String::from_utf8(out).unwrap()))
}

type TargetOutput = (String, Vec<(String, Option<String>)>);

/// Runs the tests on `target` and returns its output and each result's (name, location), or
/// `None` when the target's tool (the C compiler, wasmtime) cannot start.
fn run_on_target(
    name: &str,
    fs: &MemoryFiles,
    input: &Input,
    target: Target,
    reporter: Reporter,
) -> Option<TargetOutput> {
    let (analysis, report, out) = run_on(name, fs, input, target, reporter)?;
    assert!(
        !analysis.has_errors(),
        "{target}: {:?}",
        analysis.diagnostics
    );
    let locations: Vec<_> = report
        .unwrap()
        .results
        .into_iter()
        .map(|r| (r.name, r.location))
        .collect();
    Some((out, locations))
}

const CLOSED_CALLS: &str = "\
fn count(i: Int, n: Int) -> Int {
  if i == n { i } else { count(i + 1, n) }
}

@test
fn counts() {
  assert count(0, 3) == count(0, 50000)
}

@test
fn after() {
  assert count(0, 50000) == 50000
}
";

/// The small call still folds. The other fits the normal build budget even in
/// debug, but exceeds the budget for a test module.
#[test]
fn test_lowering_leaves_expensive_calls_for_the_target() {
    use emela_core::{AssertCond, Lit};

    let fs = MemoryFiles::new([("app/Pome.toml", ""), ("app/src/main.emel", CLOSED_CALLS)]);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let (analysis, program) = check(&fs, &input, &mut LowerTests::default());
    assert!(
        analysis.diagnostics.is_empty(),
        "{:?}",
        analysis.diagnostics
    );
    let program = program.unwrap();
    let body = &program.module.functions[program.tests[0].function].body;
    let Expr::Assert(assertion) = body else {
        panic!("{body:?}");
    };
    assert!(
        matches!(
            &assertion.cond,
            AssertCond::Compare {
                lhs: Expr::Lit(Lit::Int(3)),
                rhs: Expr::Call { .. },
                ..
            }
        ),
        "{body:?}"
    );
}

on_targets!(closed_calls_keep_the_assert_location, js, native, wasm);

/// [cmd.test.outcome] and [test.assert]: after ceval stops, the target
/// computes the other operand and reports both values at the original site.
fn closed_calls_keep_the_assert_location(target: Target) {
    let fs = MemoryFiles::new([("app/Pome.toml", ""), ("app/src/main.emel", CLOSED_CALLS)]);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let Some((out, _)) = run_on_target("closed-calls", &fs, &input, target, Reporter::Agent) else {
        return;
    };
    assert_eq!(
        out,
        "FAIL counts src/main.emel:7:3\n\
         defect: assertion failed: count(0, 3) == count(0, 50000)\n  left: 3\n right: 50000\n\
         \n\
         test result: FAILED. 1 passed; 1 failed; 0 filtered out\n",
        "{target}"
    );
}

on_targets!(failures_show_where_the_assert_is, js, native, wasm);

/// A defect from a failed assert has the location of the assert expression, and the test runner
/// shows it after the name of the failed test (`[test.assert]`, `[cmd.test.outcome]`,
/// `[cmd.test.output]`). Every form of assert has it: a comparison, a non-comparison, sides
/// shown through a written Show impl, an ordering through `Ord.compare`, sides without Show, and
/// an assert in a generic function. Columns are counted in characters, as in diagnostics. A
/// panic has no location. The location stays when the runtime adds to the message (a release
/// that also failed, a const that remembers the defect), also at a later reference to that const.
fn failures_show_where_the_assert_is(target: Target) {
    let fs = MemoryFiles::new([
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            r##"type Name(value: String)

impl Name: Show {
  fn show(self) { "<#{self.value}>" }
}

impl Name: Eq {
  fn eq(self, other) { self.value == other.value }
}

type Version(major: Int, minor: Int) derive Eq, Ord, Show

type Hidden(n: Int) derive Eq

fn same[A: Eq](a: A, b: A) -> () { assert a == b }

effect Res {
  fn get() -> Int
}

handler Leaky(n: Int): Res {
  init { Self(n: 1) }
  release { panic("release failed") }
  fn get() { self.n }
}

const LIMIT: Int = limit()

fn limit() -> Int {
  assert 1 > 2
  3
}

@test
fn compares() {
  assert 1 + 1 == 3
}

@test
fn not_a_comparison() {
  assert False
}

@test
fn through_written_show() {
  assert Name(value: "a") == Name(value: "b")
}

@test
fn through_ord() {
  assert Version(major: 2, minor: 0) < Version(major: 1, minor: 0)
}

@test
fn without_show() {
  assert Hidden(n: 1) == Hidden(n: 2)
}

@test
fn in_a_generic_function() {
  same([1], [2])
}

@test
fn after_wide_characters() {
  if "日本語" != "" { assert "日本語" == "英語" }
}

@test
fn panics() {
  panic("boom")
}

@test
fn passes() {
  assert True
}

@test
fn release_fails_too() {
  res <- Res
  with Leaky() { assert res.get() == 2 }
}

@test
fn in_a_const() {
  assert LIMIT == 3
}

@test
fn in_a_const_again() {
  assert LIMIT == 3
}
"##,
        ),
        (
            "app/src/util.emel",
            "@test\nfn in_util() {\n  assert List.length([1]) == 2\n}\n",
        ),
    ]);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let Some((out, locations)) = run_on_target("locations", &fs, &input, target, Reporter::Plain)
    else {
        return;
    };
    let location = |l: &str| Some(l.to_owned());
    assert_eq!(
        locations,
        [
            ("compares".to_owned(), location("src/main.emel:36:3")),
            (
                "not_a_comparison".to_owned(),
                location("src/main.emel:41:3")
            ),
            (
                "through_written_show".to_owned(),
                location("src/main.emel:46:3")
            ),
            ("through_ord".to_owned(), location("src/main.emel:51:3")),
            ("without_show".to_owned(), location("src/main.emel:56:3")),
            (
                "in_a_generic_function".to_owned(),
                location("src/main.emel:15:36")
            ),
            (
                "after_wide_characters".to_owned(),
                location("src/main.emel:66:20")
            ),
            ("panics".to_owned(), None),
            ("passes".to_owned(), None),
            (
                "release_fails_too".to_owned(),
                location("src/main.emel:82:18")
            ),
            ("in_a_const".to_owned(), location("src/main.emel:30:3")),
            (
                "in_a_const_again".to_owned(),
                location("src/main.emel:30:3")
            ),
            ("Util.in_util".to_owned(), location("src/util.emel:3:3")),
        ],
        "{target}"
    );
    insta::with_settings!(
        {
            prepend_module_to_snapshot => false,
            snapshot_path => "snapshots",
        },
        {
            insta::assert_snapshot!(
                "tests__runtime__test_runner__failures_show_where_the_assert_is",
                out
            );
        }
    );
}

on_targets!(agent_failures_show_where_the_assert_is, js, native, wasm);

/// In single-file mode the path is relative to the directory that contains the file
/// (`[cmd.test.outcome]`).
/// `[cmd.test.output]` agent: a failure with a location prints it after the name
/// (`FAIL <name> <location>`); a failure without one prints `FAIL <name>` alone. The same on every
/// target.
fn agent_failures_show_where_the_assert_is(target: Target) {
    let fs = MemoryFiles::new([
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            "@test\nfn passes() {\n  assert 1 == 1\n}\n\n@test\nfn compares() {\n  assert 1 + 1 == 3\n}\n\n@test\nfn panics() {\n  panic(\"boom\")\n}\n",
        ),
    ]);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let Some((out, _)) = run_on_target("agent-location", &fs, &input, target, Reporter::Agent)
    else {
        return;
    };
    assert_eq!(
        out,
        "FAIL compares src/main.emel:8:3\n\
         defect: assertion failed: 1 + 1 == 3\n  left: 2\n right: 3\n\
         \n\
         FAIL panics\n\
         defect: boom\n\
         \n\
         test result: FAILED. 1 passed; 2 failed; 0 filtered out\n",
        "{target}"
    );
}

on_targets!(
    an_attempt_after_a_stalled_test_catches_a_defect,
    js,
    native,
    wasm
);

/// Each test is a run of its own: after a test that stalls and unwinds, the next test's
/// `Exit.attempt` catches a defect again (`[task.cause]`). The same on every target.
fn an_attempt_after_a_stalled_test_catches_a_defect(target: Target) {
    let fs = MemoryFiles::new([
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            r#"import Std.Exit.{Success, Failure}
import Std.Cause.{Cause}
import Std.Queue.{Queue, QueueClosed}

effect Wait {
  suspend fn wait() -> Int
}

handler Parked: Wait {
  fn wait() {
    queue <- Queue[Int]
    queue.take() escape { QueueClosed -> panic("closed") }
  }
}

@test
fn stalls() -> () uses { Async } {
  wait <- Wait
  with Queue[Int](capacity: 1), Parked { _ = wait.wait() }
}

@test
fn catches() -> () uses { Async } {
  Exit.attempt(|| panic("caught")) match {
    Success(_) -> assert False
    Failure(c) -> assert Cause.to_string(c) == "defect: caught"
  }
}
"#,
        ),
    ]);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let Some((analysis, _, out)) =
        run_on("attempt-after-stall", &fs, &input, target, Reporter::Agent)
    else {
        return;
    };
    assert!(
        !analysis.has_errors(),
        "{target}: {:?}",
        analysis.diagnostics
    );
    assert_eq!(
        out,
        "FAIL stalls\n\
         defect: deadlock\n\
         note: the body waits in `take` of `Queue[Int]`\n\
         \n\
         test result: FAILED. 1 passed; 1 failed; 0 filtered out\n",
        "{target}"
    );
}

on_targets!(
    single_file_locations_are_relative_to_its_directory,
    js,
    native,
    wasm
);

fn single_file_locations_are_relative_to_its_directory(target: Target) {
    let fs = MemoryFiles::new([(
        "scripts/check.emel",
        "@test\nfn fails() {\n  assert 1 == 2\n}\n",
    )]);
    let input = Input::resolve(&fs, Path::new("scripts/check.emel")).unwrap();
    let Some((_, locations)) = run_on_target("single-file", &fs, &input, target, Reporter::Plain)
    else {
        return;
    };
    assert_eq!(
        locations,
        [("fails".to_owned(), Some("check.emel:3:3".to_owned()))],
        "{target}"
    );
}

on_targets!(
    an_assert_in_a_dependency_has_its_source_path,
    js,
    native,
    wasm
);

/// For an assert in a dependency Pome, the path is the path of the Pome's source file, shown as
/// diagnostics show it (`[cmd.test.outcome]`).
fn an_assert_in_a_dependency_has_its_source_path(target: Target) {
    let fs = MemoryFiles::new([
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            "import Quince\n\n@test\nfn checks() {\n  Quince.check(2)\n}\n",
        ),
        ("deps/quince/Pome.toml", ""),
        (
            "deps/quince/src/lib.emel",
            "pub fn check(n: Int) -> () {\n  assert n == 1\n}\n",
        ),
    ]);
    let mut input = Input::resolve(&fs, Path::new("app")).unwrap();
    input.dependencies = Dependencies {
        pomes: vec![DependencyPome {
            name: "github.com/acme/quince".into(),
            dir: "/deps/quince".into(),
            last_element: "quince".into(),
            module: None,
            emela: None,
            targets: None,
            version: "v1.0.0".into(),
            dependencies: Vec::new(),
            experimental: Default::default(),
        }],
        project: vec![DependencyRef {
            pome: 0,
            module: None,
        }],
        dev: Vec::new(),
        manifest: "/app/Pome.toml".into(),
        allow_external: Vec::new(),
    };
    let Some((_, locations)) = run_on_target("dependency", &fs, &input, target, Reporter::Plain)
    else {
        return;
    };
    assert_eq!(
        locations,
        [(
            "checks".to_owned(),
            Some("/deps/quince/src/lib.emel:2:3".to_owned())
        )],
        "{target}"
    );
}

on_targets!(
    calling_main_from_a_test_returns_its_exit_code,
    js,
    native,
    wasm
);

/// `main` is an ordinary fn: a test that calls a `main` returning an `ExitCode` gets the value,
/// and the process does not end (`[api.std.process]`, `[dyn.error]`). The test after it still
/// runs, on every target.
fn calling_main_from_a_test_returns_its_exit_code(target: Target) {
    let fs = MemoryFiles::new([
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            "\
import Std.Process.{EXIT_FAILURE, ExitCode}

fn main() -> ExitCode {
  Process.exit_code(3)
}

@test
fn main_returns_three() {
  assert main() == Process.exit_code(3)
  assert main().exit_code_to_int() == 3
}

@test
fn runs_after() {
  assert EXIT_FAILURE.exit_code_to_int() == 1
}
",
        ),
    ]);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let Some((out, _)) = run_on_target("exit-code-test", &fs, &input, target, Reporter::Plain)
    else {
        return;
    };
    assert!(
        out.contains("test result: ok. 2 passed; 0 failed"),
        "{target}: {out}"
    );
}
