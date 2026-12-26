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
//! without starting a C compiler. CI's run on Bun uses it instead of rebuilding C, which the run
//! on Node already checked, and it also runs in environments without cc.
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
    TestOptions, TestOutcome, cc_command, run, test,
};
use libtest_mimic::{Arguments, Trial};

fn main() -> ExitCode {
    let mut trials = vec![
        Trial::test("examples_run_the_same_on_js_and_c", || {
            examples_run_the_same_on_js_and_c();
            Ok(())
        }),
        Trial::test("suspending_tests_give_the_same_results_on_js_and_c", || {
            suspending_tests_give_the_same_results_on_js_and_c();
            Ok(())
        }),
    ];
    for (name, dir) in examples() {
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

/// Calls `f` and removes what it made in the current directory, so that an example that writes
/// files (`notes`) starts from the same state on JS and on C.
fn in_clean_cwd<T>(f: impl FnOnce() -> T) -> T {
    fn entries() -> Vec<PathBuf> {
        std::fs::read_dir(".")
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect()
    }
    let before = entries();
    let result = f();
    for path in entries().into_iter().filter(|p| !before.contains(p)) {
        let _ = if path.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
    }
    result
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

fn examples_run_the_same_on_js_and_c() {
    let Some(c) = c_backend() else { return };
    let examples = examples();
    // The examples run in parallel, all on C and then all on JS, and each target starts from the
    // same current directory: the examples that write files there (`notes`) must not write the
    // same ones.
    let on_c = in_clean_cwd(|| {
        map_in_parallel(&examples, &c, |(name, dir), c| {
            run_on(dir, Target::Native, Some(c), name)
        })
    });
    // The examples that do not build on C are not run on JS either: some of them write files in
    // the current directory.
    let on_js = in_clean_cwd(|| {
        map_in_parallel(&examples, &c, |(name, dir), _| {
            (!NOT_ON_C.iter().any(|(n, _)| n == name)).then(|| {
                run_on(dir, Target::Js, None, name)
                    .unwrap_or_else(|a| panic!("{name} does not run on JS: {:?}", messages(&a)))
            })
        })
    });
    let mut failures = Vec::new();
    for (((name, _), on_c), js) in examples.iter().zip(on_c).zip(on_js) {
        if let Some((_, code)) = NOT_ON_C.iter().find(|(n, _)| n == name) {
            match on_c {
                Ok(_) => failures.push(format!("{name} now builds on C: take it out of NOT_ON_C")),
                Err(analysis) if first_code(&analysis) == *code => {}
                Err(analysis) => failures.push(format!(
                    "{name} does not build on C for another reason: {:?}",
                    messages(&analysis)
                )),
            }
            continue;
        }
        let js = js.expect("run on JS");
        match on_c {
            Ok(on_c) if on_c == js => {}
            Ok(on_c) => failures.push(format!("{name}: JS gives {js:?}\nC gives {on_c:?}")),
            Err(analysis) => failures.push(format!(
                "{name} does not build on C: {:?}",
                messages(&analysis)
            )),
        }
    }
    report(&failures);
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

/// Calls `f` on every item from as many threads as there are CPUs, each with its own copy of the
/// C backend, and returns the results in the order of `items`.
fn map_in_parallel<T: Sync, R: Send>(
    items: &[T],
    c: &CoreC,
    f: impl Fn(&T, &mut CoreC) -> R + Sync,
) -> Vec<R> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut results: Vec<(usize, R)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads.min(items.len()))
            .map(|_| {
                s.spawn(|| {
                    let mut c = c.clone();
                    let mut results = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(item) = items.get(i) else { break };
                        results.push((i, f(item, &mut c)));
                    }
                    results
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    results.sort_by_key(|(i, _)| *i);
    results.into_iter().map(|(_, r)| r).collect()
}

/// Test functions with tasks and suspension (spec chapters 11, 13, 14.5): the outcomes, an
/// interrupted test included, are the same on both targets.
fn suspending_tests_give_the_same_results_on_js_and_c() {
    let Some(mut c) = c_backend() else { return };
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
  fn wait() { (use Queue[Int]).take() escape { QueueClosed -> panic("closed") } }
}

fn spin(n: Int) -> () uses { Tick } {
  if n == 0 { () } else {
    (use Tick).tick()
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
  with Queue[Int](capacity: 1), Ignores { assert (use Wait).wait() == 1 }
}

@test
fn after_the_others() {
  with Ticks { assert fetch(3, 1) == 30 }
}
"##;
    let fs = emela_driver::MemoryFiles::new([("app/Pome.toml", ""), ("app/src/main.emel", main)]);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let mut outcomes = Vec::new();
    for target in [Target::Js, Target::Native] {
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
                &mut c,
                &options,
                |_| {},
                &mut out,
            ),
            Target::Wasm => unreachable!("parity compares js and c"),
        };
        let _ = std::fs::remove_dir_all(&options.out_dir);
        assert!(!analysis.has_errors(), "{:?}", messages(&analysis));
        let results: Vec<(String, TestOutcome)> = report
            .unwrap()
            .results
            .into_iter()
            .map(|r| (r.name, r.outcome))
            .collect();
        outcomes.push(results);
    }
    assert_eq!(outcomes[0], outcomes[1]);
    assert_eq!(
        outcomes[1]
            .iter()
            .map(|(_, o)| o.clone())
            .collect::<Vec<_>>(),
        [
            TestOutcome::Passed,
            TestOutcome::Error("Boom".into()),
            TestOutcome::Defect("child".into()),
            TestOutcome::Defect(
                "deadlock\nnote: the body waits in `join`\nnote: a task waits in `take` of `d`"
                    .into()
            ),
            TestOutcome::Defect("deadlock\nnote: the body waits in `take` of `Queue[Int]`".into()),
            TestOutcome::Passed,
        ]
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
