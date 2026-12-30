//! The same programs on the JS and the native target (spec chapter 16: every target gives the same
//! observable result). Each example project (`examples/*`) and each program of emela-codegen-c's
//! tests (`crates/emela-codegen-c/tests/programs/*.emel`) runs on both, and stdout, stderr and the
//! exit code must agree; the tests of each example must give the same results too. The C runtime
//! is compiled with its leak check (`-DEMELA_LEAK_CHECK`), so a leaked allocation shows up as a
//! difference (exit code 99). Examples the native target cannot build yet are listed in
//! [`NOT_ON_C`] with the diagnostic that stops them.
//!
//! Each program of `emela-codegen-c`'s tests also has a JS-only test
//! (`codegen_programs_match_expected_on_js`) that checks JS against the recorded `NAME.expected`
//! without starting a C compiler. CI uses it instead of rebuilding C on Bun and in pull requests
//! (ci-rust.yml says why), and it also runs in environments without cc.
//!
//! Needs a JS host (`EMELA_JS_HOST` or `node`) and, for the C comparisons, a C compiler
//! (`EMELA_CC` or `cc`); without cc the C comparisons are skipped with a message.
//!
//! The harness is libtest-mimic (`harness = false`), so each example and each program is a test
//! of its own: the test runner spreads them over the CPUs and over the CI shards, which one test
//! that loops over all of them cannot be.

mod c_common;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use emela_driver::{
    Analysis, CoreC, CoreJs, Input, Lower, LowerTests, OsFs, Output, RunOptions, RunOutput, Target,
    TestOptions, TestOutcome, cc_command, run, test, with_program_cwd,
};
use libtest_mimic::{Arguments, Trial};

fn main() -> ExitCode {
    let mut trials = vec![
        Trial::test("suspending_tests::js", || {
            suspending_tests_on(Target::Js);
            Ok(())
        }),
        Trial::test("suspending_tests::native", || {
            suspending_tests_on(Target::Native);
            Ok(())
        }),
    ];
    for (name, dir) in examples() {
        let run_name = name.clone();
        let run_dir = dir.clone();
        trials.push(Trial::test(
            format!("examples_run_the_same_on_js_and_c::{run_name}"),
            move || {
                example_runs_the_same_on_js_and_c(&run_name, &run_dir);
                Ok(())
            },
        ));
        if NOT_ON_C.iter().any(|(n, _)| *n == name) {
            continue;
        }
        trials.push(Trial::test(
            format!("example_tests_give_the_same_results_on_js_and_c::{name}"),
            move || {
                example_tests_give_the_same_results_on_js_and_c(&name, &dir);
                Ok(())
            },
        ));
    }
    for (name, path) in codegen_programs() {
        let js_name = name.clone();
        let js_path = path.clone();
        trials.push(Trial::test(
            format!("codegen_programs_run_the_same_on_js_and_c::{name}"),
            move || {
                codegen_program_runs_the_same_on_js_and_c(&name, &path);
                Ok(())
            },
        ));
        trials.push(Trial::test(
            format!("codegen_programs_match_expected_on_js::{js_name}"),
            move || {
                codegen_program_matches_expected_on_js(&js_name, &js_path);
                Ok(())
            },
        ));
    }
    libtest_mimic::run(&Arguments::from_args(), trials).exit_code()
}

/// Examples that do not build on C yet, and the code of the first diagnostic that stops them (no
/// code: the native target's "not supported yet").
const NOT_ON_C: &[(&str, Option<&str>)] = &[
    // SystemHttp has no `@external(c, ...)` yet (spec 15.2).
    ("http", Some("E5001")),
    // HTTP services are not supported on C (`[target.native.unsupported]`).
    ("http-service", Some("E5203")),
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The C backend with the runtime's leak check compiled in.
fn c_backend() -> Option<CoreC> {
    let (cc, mut flags) = cc_command();
    let ok = Command::new(&cc)
        .args(&flags)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!(
            "skipping: cannot start the C compiler `{}` (set EMELA_CC)",
            cc.display()
        );
        return None;
    }
    flags.push("-DEMELA_LEAK_CHECK".to_owned());
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    Some(c_common::with_cached_runtime(&cc, &flags))
}

fn out_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("emela-driver-parity-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

type Outcome = (i32, String, String);

/// Runs `f` with a fresh temporary working directory for the child process, removed afterwards
/// (including on panic), so examples that write files (`notes`) can run safely in parallel.
fn in_temp_cwd<T>(name: &str, f: impl FnOnce() -> T) -> T {
    let dir = out_dir(&format!("cwd-{name}"));
    std::fs::create_dir_all(&dir).unwrap();

    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let _cleanup = Cleanup(dir.clone());
    with_program_cwd(&dir, f)
}

/// Runs the program at `path` on `target`: its exit code, stdout and stderr, or the diagnostics
/// that stopped it. `c` is required for [`Target::Native`] and ignored for [`Target::Js`].
fn run_on(
    path: &Path,
    target: Target,
    c: Option<&mut CoreC>,
    name: &str,
) -> Result<Outcome, Box<Analysis>> {
    let mut input = Input::resolve(&OsFs, path).unwrap();
    // A program enables experimental features with lines `# experimental: <name>`: it is a
    // single file, without a `Pome.toml` (`[intro.experimental]`).
    if path.is_file() {
        input.experimental = std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .filter_map(|line| line.strip_prefix("# experimental: "))
            .map(|name| name.trim().to_owned())
            .collect();
    }
    let options = RunOptions {
        out_dir: out_dir(&format!("{name}-{target}")),
        js_host: emela_driver::js_host_program(),
        args: Vec::new(),
        output: Output::Capture,
    };
    let mut frontend = Lower::default().with_target(target);
    let (analysis, output) = match target {
        Target::Js => run(
            &OsFs,
            &input,
            &mut frontend,
            &mut CoreJs,
            &options,
            |_, _| {},
        ),
        Target::Native => run(
            &OsFs,
            &input,
            &mut frontend,
            c.expect("native target needs a C backend"),
            &options,
            |_, _| {},
        ),
        Target::Wasm => unreachable!("parity compares js and c"),
    };
    let _ = std::fs::remove_dir_all(&options.out_dir);
    match output {
        Some(RunOutput {
            code,
            stdout,
            stderr,
            ..
        }) if !analysis.has_errors() => Ok((
            code,
            String::from_utf8_lossy(&stdout).into_owned(),
            String::from_utf8_lossy(&stderr).into_owned(),
        )),
        _ => Err(Box::new(analysis)),
    }
}

/// The test results of the project at `path` on `target`, as (name, outcome).
fn test_on(
    path: &Path,
    target: Target,
    c: &mut CoreC,
    name: &str,
) -> Result<Vec<(String, TestOutcome)>, Box<Analysis>> {
    let input = Input::resolve(&OsFs, path).unwrap();
    let options = TestOptions {
        out_dir: out_dir(&format!("{name}-test-{target}")),
        js_host: emela_driver::js_host_program(),
        filter: None,
        output: Output::Capture,
        reporter: emela_driver::Reporter::Plain,
        color: false,
    };
    let mut frontend = LowerTests::default().with_target(target);
    let mut out = Vec::new();
    let (analysis, report) = match target {
        Target::Js => test(
            &OsFs,
            &input,
            &mut frontend,
            &mut CoreJs,
            &options,
            |_| {},
            &mut out,
        ),
        Target::Native => test(&OsFs, &input, &mut frontend, c, &options, |_| {}, &mut out),
        Target::Wasm => unreachable!("parity compares js and c"),
    };
    let _ = std::fs::remove_dir_all(&options.out_dir);
    match report {
        Some(report) if !analysis.has_errors() => Ok(report
            .results
            .into_iter()
            .map(|r| (r.name, r.outcome))
            .collect()),
        _ => Err(Box::new(analysis)),
    }
}

fn first_code(analysis: &Analysis) -> Option<&'static str> {
    analysis
        .diagnostics
        .iter()
        .find(|d| d.severity == emela_driver::Severity::Error)
        .and_then(|d| d.code)
}

fn messages(analysis: &Analysis) -> Vec<String> {
    analysis
        .diagnostics
        .iter()
        .map(|d| format!("{:?} {}", d.code, d.message))
        .collect()
}

fn examples() -> Vec<(String, PathBuf)> {
    let mut dirs: Vec<(String, PathBuf)> = std::fs::read_dir(root().join("examples"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("Pome.toml").exists())
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), p))
        .collect();
    dirs.sort();
    assert!(!dirs.is_empty());
    dirs
}

fn example_runs_the_same_on_js_and_c(name: &str, dir: &Path) {
    let Some(mut c) = c_backend() else { return };
    let on_c = in_temp_cwd(&format!("run-c-{name}"), || {
        run_on(dir, Target::Native, Some(&mut c), name)
    });
    if let Some((_, code)) = NOT_ON_C.iter().find(|(n, _)| *n == name) {
        match on_c {
            Ok(_) => report(&[format!("{name} now builds on C: take it out of NOT_ON_C")]),
            Err(analysis) if first_code(&analysis) == *code => {}
            Err(analysis) => report(&[format!(
                "{name} does not build on C for another reason: {:?}",
                messages(&analysis)
            )]),
        }
        return;
    }
    let js = in_temp_cwd(&format!("run-js-{name}"), || {
        run_on(dir, Target::Js, None, name)
    })
    .unwrap_or_else(|a| panic!("{name} does not run on JS: {:?}", messages(&a)));
    match on_c {
        Ok(on_c) if on_c == js => {}
        Ok(on_c) => report(&[format!("{name}: JS gives {js:?}\nC gives {on_c:?}")]),
        Err(analysis) => report(&[format!(
            "{name} does not build on C: {:?}",
            messages(&analysis)
        )]),
    }
}

/// The tests of the example `name` give the same results on JS and on C. The tests use file
/// systems in memory, not the current directory, so the examples run as tests of their own.
fn example_tests_give_the_same_results_on_js_and_c(name: &str, dir: &Path) {
    let Some(mut c) = c_backend() else { return };
    let js = test_on(dir, Target::Js, &mut c, name)
        .unwrap_or_else(|a| panic!("the tests of {name} fail on JS: {:?}", messages(&a)));
    match test_on(dir, Target::Native, &mut c, name) {
        Ok(on_c) if on_c == js => {}
        Ok(on_c) => report(&[format!("{name}: JS gives {js:?}\nC gives {on_c:?}")]),
        Err(analysis) => report(&[format!(
            "the tests of {name} do not build on C: {:?}",
            messages(&analysis)
        )]),
    }
}

/// The program of emela-codegen-c's tests at `path` runs the same on JS and on C. The programs do
/// not touch the current directory, so each runs as a test of its own.
fn codegen_program_runs_the_same_on_js_and_c(name: &str, path: &Path) {
    let Some(mut c) = c_backend() else { return };
    // `program-` keeps the output directories apart from those of an example of the same name
    // (`errors`), which another test builds at the same time.
    let dir_name = format!("program-{name}");
    let js = run_on(path, Target::Js, None, &dir_name)
        .unwrap_or_else(|a| panic!("{name} does not run on JS: {:?}", messages(&a)));
    match run_on(path, Target::Native, Some(&mut c), &dir_name) {
        Ok(on_c) if on_c == js => {}
        Ok(on_c) => report(&[format!("{name}: JS gives {js:?}\nC gives {on_c:?}")]),
        Err(analysis) => report(&[format!(
            "{name} does not build on C: {:?}",
            messages(&analysis)
        )]),
    }
}

/// `exit: N`, `--- stdout`, `--- stderr`: the format `emela-codegen-c`'s tests record.
fn parse_expected(text: &str) -> Outcome {
    let (head, rest) = text.split_once("\n--- stdout\n").expect("an exit line");
    let (stdout, stderr) = rest.split_once("--- stderr\n").expect("a stderr section");
    (
        head.trim_start_matches("exit: ")
            .parse()
            .expect("an exit code"),
        stdout.to_owned(),
        stderr.to_owned(),
    )
}

/// The program of emela-codegen-c's tests at `path` gives its recorded `.expected` result on JS.
/// Needs no C compiler: CI's run on Bun uses this instead of rebuilding C, and it also runs in
/// environments without cc.
fn codegen_program_matches_expected_on_js(name: &str, path: &Path) {
    let dir_name = format!("program-expected-{name}");
    let expected = parse_expected(
        &std::fs::read_to_string(path.with_extension("expected"))
            .unwrap_or_else(|_| panic!("{name}.expected is missing")),
    );
    let js = run_on(path, Target::Js, None, &dir_name)
        .unwrap_or_else(|a| panic!("{name} does not run on JS: {:?}", messages(&a)));
    if js != expected {
        report(&[format!("{name}: expected {expected:?}\nJS gives {js:?}")]);
    }
}

/// The programs of emela-codegen-c's tests, sorted by name.
fn codegen_programs() -> Vec<(String, PathBuf)> {
    let dir = root().join("crates/emela-codegen-c/tests/programs");
    let mut programs: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "emel"))
        .map(|p| (p.file_stem().unwrap().to_string_lossy().into_owned(), p))
        .collect();
    programs.sort();
    assert!(!programs.is_empty());
    programs
}

/// Test functions with tasks and suspension (spec chapters 11, 13, 14.5) on `target`.
///
/// The run on Bun in `.github/workflows/ci-rust.yml` leaves out `suspending_tests::native`, which
/// starts no JS host.
fn suspending_tests_on(target: Target) {
    let mut c = match target {
        Target::Native => {
            let Some(c) = c_backend() else { return };
            Some(c)
        }
        Target::Js => None,
        Target::Wasm => unreachable!("parity compares js and c"),
    };
    let main = r##"import Std.Task.{Task, Tasks}
import Std.Queue.{Queue, QueueClosed}

error Boom

effect Tick {
  suspend fn tick() -> ()
}

handler Ticks: Tick {
  fn tick() { () }
}

effect Wait {
  suspend fn wait() -> Int
}

handler Ignores: Wait {
  fn wait() {
    queue <- Queue[Int]
    queue.take() escape { QueueClosed -> panic("closed") }
  }
}

fn spin(n: Int) -> () uses { Tick } {
  if n == 0 { () } else {
    tick <- Tick
    tick.tick()
    spin(n - 1)
  }
}

fn fetch(n: Int, ticks: Int) -> Int uses { Tick } {
  spin(ticks * 100)
  n * 10
}

fn boom() -> Int fails Boom { fail Boom }

fn explode() -> Int { panic("child") }

@test
fn joins() {
  with Ticks {
    xs = Task.all([|| fetch(1, 20), || fetch(2, 10)])
    assert xs == [10, 20]
  }
}

@test
fn child_error() {
  with tasks = Tasks() {
    h = tasks.start(|| boom())
    h.join()
  }
}

@test
fn child_defect() {
  with tasks = Tasks() {
    h = tasks.start(|| explode())
    h.join()
  }
}

@test
fn waits_forever() {
  with d = Queue[Int](capacity: 1), tasks = Tasks() {
    tasks.start(|| (d.take() escape { QueueClosed -> panic("closed") }) + 1).join()
  }
}

@test
fn dropped_in_place() {
  wait <- Wait
  with Queue[Int](capacity: 1), Ignores { assert wait.wait() == 1 }
}

@test
fn after_the_others() {
  with Ticks { assert fetch(3, 1) == 30 }
}
"##;
    let fs = emela_driver::MemoryFiles::new([("app/Pome.toml", ""), ("app/src/main.emel", main)]);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let options = TestOptions {
        out_dir: out_dir(&format!("suspending-tests-{target}")),
        js_host: emela_driver::js_host_program(),
        filter: None,
        output: Output::Capture,
        reporter: emela_driver::Reporter::Plain,
        color: false,
    };
    let mut frontend = LowerTests::default().with_target(target);
    let mut out = Vec::new();
    let (analysis, report) = match target {
        Target::Js => test(
            &fs,
            &input,
            &mut frontend,
            &mut CoreJs,
            &options,
            |_| {},
            &mut out,
        ),
        Target::Native => test(
            &fs,
            &input,
            &mut frontend,
            c.as_mut().expect("checked above"),
            &options,
            |_| {},
            &mut out,
        ),
        Target::Wasm => unreachable!("parity compares js and c"),
    };
    let _ = std::fs::remove_dir_all(&options.out_dir);
    assert!(
        !analysis.has_errors(),
        "{target}: {:?}",
        messages(&analysis)
    );
    let results: Vec<(String, TestOutcome)> = report
        .unwrap()
        .results
        .into_iter()
        .map(|r| (r.name, r.outcome))
        .collect();
    assert_eq!(
        results,
        [
            ("joins".to_owned(), TestOutcome::Passed),
            ("child_error".to_owned(), TestOutcome::Error("Boom".into())),
            (
                "child_defect".to_owned(),
                TestOutcome::Defect("child".into())
            ),
            (
                "waits_forever".to_owned(),
                TestOutcome::Defect(
                    "deadlock\nnote: the body waits in `join`\nnote: a task waits in `take` of `d`"
                        .into()
                )
            ),
            (
                "dropped_in_place".to_owned(),
                TestOutcome::Defect(
                    "deadlock\nnote: the body waits in `take` of `Queue[Int]`".into()
                )
            ),
            ("after_the_others".to_owned(), TestOutcome::Passed),
        ],
        "{target}"
    );
}

/// Fails with every difference found (written to stderr too, in case the panic message is lost).
fn report(failures: &[String]) {
    if !failures.is_empty() {
        let text = failures.join("\n\n");
        eprintln!("{text}");
        panic!("\n{text}");
    }
}
