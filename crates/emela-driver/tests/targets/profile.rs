//! Profiling builds (`[cmd.profile]`). The profiler is a script that stands in for `perf` or
//! `sample`, so that the tests do not depend on what the machine allows; one test uses the real
//! one, and is skipped, with a message, where it cannot sample.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use emela_driver::{
    Analysis, C_ENTRY_FILE, C_EXECUTABLE, CoreC, Input, Lower, LowerTests, MemoryFiles, Output,
    PROFILE_FILE, Reporter, RunOptions, RunOutput, SYMBOLS_FILE, Target, TestOptions, TestReport,
    build, cc_command, run, test,
};

/// Must end for any number of arguments, also none: the driver reports a profiler that failed only
/// after the program has ended. `outer(0)` would not end.
const MAIN: &str = "\
import Std.Process.{Args, ExitCode, Process, exit_code}

type User(name: String)

impl User: Show {
  fn show(self) {
    self.name
  }
}

fn fib(n: Int) -> Int {
  if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
}

fn outer(n: Int) -> Int {
  fn inner(i: Int) -> Int {
    if i > 100 { i } else { inner(i * 2 + n) + 1 }
  }
  inner(n)
}

fn main() -> ExitCode {
  with Process {
    args <- Args
    n = args.list().length()
    dbg(fib(n + 20))
    dbg(outer(n + 1))
    dbg(List.range(0, n).map(|i| i + n))
    dbg(User(name: \"a\").show())
    exit_code(n + 1)
  }
}
";

fn have_cc() -> bool {
    let (cc, _) = cc_command();
    let ok = Command::new(&cc)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("skipping: cannot start the C compiler `{}`", cc.display());
    }
    ok
}

fn project(main: &str) -> (MemoryFiles, Input) {
    let fs = MemoryFiles::new([("app/Pome.toml", ""), ("app/src/main.emel", main)]);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    (fs, input)
}

/// A profiler that runs `script`. `$out` in it is the file that the profiler writes.
fn profiler(dir: &Path, script: &str) -> PathBuf {
    let path = dir.join("profiler");
    let text = format!(
        "#!/bin/sh\nfor a in \"$@\"; do\n  case $previous in -file|-o) out=$a;; esac\n  previous=$a\n\
         done\n{script}\n"
    );
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// A script that records two samples of `fib`, called by `main`, in the form of the profiler of
/// this system.
fn two_samples(executable: &Path) -> String {
    if cfg!(target_os = "macos") {
        let report = "Call graph:\n    2 Thread_1: main\n    + 2 main  (in main) + 4  [0x1]\n    \
                      +   2 Main.main  (in main) + 4  [0x1]\n    \
                      +     2 Main.fib  (in main) + 4  [0x1]\n\n";
        format!("[ -n \"$out\" ] && printf '{report}' > \"$out\"\nexit 0")
    } else {
        // The offsets are past the end of the executable, where nothing is inlined.
        let exe = executable.display();
        let stack = format!(
            "   1 Main.fib+0xffffff ({exe})\\n   2 Main.main+0xffffff ({exe})\\n   3 main+0x1 ({exe})\\n\\n"
        );
        format!("[ \"$1\" = script ] && printf '{stack}{stack}'\nexit 0")
    }
}

fn run_profiled(
    dir: &Path,
    args: &[&str],
    backend: CoreC,
) -> (Analysis, Option<RunOutput>, Option<String>) {
    let (fs, input) = project(MAIN);
    let options = RunOptions {
        out_dir: dir.join("out"),
        js_host: emela_driver::js_host_program(),
        args: args.iter().map(Into::into).collect(),
        output: Output::Capture,
    };
    let mut started = None;
    let (analysis, output) = run(
        &fs,
        &input,
        &mut Lower::default().with_target(Target::Native),
        &mut backend.with_profiling(true),
        &options,
        |_, command| started = command.map(|c| c.command_line()),
    );
    (analysis, output, started)
}

fn canonical_dir(temp: &tempfile::TempDir) -> PathBuf {
    temp.path().canonicalize().unwrap()
}

/// The symbols start with the paths of the functions, and the table says where each is defined.
/// Without `--profile` the emitted C has no labels, and the build replaces the executable.
#[test]
fn symbols_are_the_paths_of_the_functions() {
    if !have_cc() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let (fs, input) = project(MAIN);
    // Without the optimisation passes no function is unfolded into another.
    let build = |profiling| {
        let (analysis, entry) = build(
            &fs,
            &input,
            &mut Lower::default()
                .with_target(Target::Native)
                .with_optimize(false),
            &mut CoreC::default()
                .with_optimize(false)
                .with_profiling(profiling),
            temp.path(),
        );
        assert!(entry.is_some(), "{:?}", analysis.diagnostics);
        std::fs::read_to_string(temp.path().join(C_ENTRY_FILE)).unwrap()
    };
    assert!(build(true).contains("__asm__(\"Main.fib\")"));
    let table = std::fs::read_to_string(temp.path().join(SYMBOLS_FILE)).unwrap();
    let rows: Vec<Vec<&str>> = table.lines().map(|l| l.split('\t').collect()).collect();
    for row in &rows {
        assert!(row[0].starts_with(row[2]), "{row:?}");
        let plain = |c: char| c.is_ascii_alphanumeric() || "_.$".contains(c);
        assert!(row[0].chars().all(plain), "{row:?}");
    }
    let location = |path: &str| {
        let row = rows.iter().find(|row| row[2] == path);
        row.unwrap_or_else(|| panic!("no {path} in\n{table}"))[3]
    };
    assert_eq!(location("Main.fib"), "src/main.emel:11");
    assert_eq!(location("Main.outer"), "src/main.emel:15");
    assert_eq!(location("Main.outer.inner"), "src/main.emel:16");
    assert_eq!(location("Main.User.Show.show"), "src/main.emel:6");
    assert_eq!(location("Main.main"), "src/main.emel:22");
    assert!(
        location("List.map").contains("<core>/list.emel:"),
        "{table}"
    );

    match Command::new("nm")
        .arg(temp.path().join(C_EXECUTABLE))
        .output()
    {
        Ok(nm) => {
            let nm = String::from_utf8_lossy(&nm.stdout).into_owned();
            assert!(nm.contains(" Main.fib"), "{nm}");
        }
        Err(err) => eprintln!("skipping the symbols of the executable: nm: {err}"),
    }
    assert!(!build(false).contains("__asm__"));
}

/// The program behaves as without `--profile`, and the profile and the summary are made.
#[test]
fn the_program_runs_as_without_the_profiler() {
    if !have_cc() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let dir = canonical_dir(&temp);
    let script = two_samples(&dir.join("out").join(C_EXECUTABLE));
    let backend = CoreC::default().with_profiler_command(profiler(&dir, &script));
    let (analysis, output, started) = run_profiled(&dir, &["x", "y"], backend);
    let output = output.unwrap_or_else(|| panic!("{:?}", analysis.diagnostics));
    assert_eq!(output.code, 3);
    assert_eq!(output.stdout, b"");
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "17711\n194\n[2, 3]\n\"a\"\n"
    );
    // The command shown is that of the program, not of the profiler.
    let command = started.unwrap();
    assert!(command.ends_with("/out/main x y"), "{command}");
    let summary = output.profile.unwrap();
    assert!(summary.contains("\nprofile: 2 samples "), "{summary}");
    assert!(
        summary.contains("        2  100.0%  Main.fib  src/main.emel:11\n"),
        "{summary}"
    );
    assert!(summary.contains("\ntoo few samples "), "{summary}");
    assert_eq!(
        std::fs::read_to_string(dir.join("out").join(PROFILE_FILE)).unwrap(),
        "<runtime>;Main.main@src/main.emel:22;Main.fib@src/main.emel:11 2\n"
    );
}

/// E9101, before the program starts.
#[test]
fn a_profiler_that_cannot_be_started_is_e9101() {
    if !have_cc() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let backend = CoreC::default().with_profiler_command("/nonexistent/profiler");
    let (analysis, output, started) = run_profiled(temp.path(), &[], backend);
    assert_eq!(output, None);
    assert_eq!(started, None);
    let last = analysis.diagnostics.last().unwrap();
    assert_eq!(last.code, Some("E9101"));
    assert!(
        last.message
            .starts_with("cannot start `/nonexistent/profiler`"),
        "{last:?}"
    );
}

/// E9104, with the standard error of the profiler cut off after 4000 bytes.
#[test]
fn a_profiler_that_fails_is_e9104() {
    if !have_cc() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let dir = canonical_dir(&temp);
    // The trial run succeeds where there is one, so that it is attaching that fails.
    let script = "case \"$*\" in *true) exit 0;; esac\n\
                  echo 'not allowed' >&2\nprintf '%05000d' 0 >&2\nexit 1";
    let profiler = profiler(&dir, script);
    let backend = CoreC::default().with_profiler_command(&profiler);
    let (analysis, output, _) = run_profiled(&dir, &[], backend);
    assert_eq!(output, None);
    let last = analysis.diagnostics.last().unwrap();
    assert_eq!(last.code, Some("E9104"));
    assert_eq!(
        last.message,
        format!("`{}` failed to profile the program", profiler.display())
    );
    let note = &last.notes[0];
    assert!(note.starts_with("not allowed\n0000"), "{note}");
    assert!(note.ends_with("0\n..."), "{note}");
    assert_eq!(note.len(), 4000 + "\n...".len());
    assert!(!dir.join("out").join(PROFILE_FILE).exists());
}

const TESTS: &str = "\
fn main() {
}

@test
fn first() {
  assert 1 + 1 == 2
}

@test
fn second() {
  assert 1 + 1 == 3
}
";

fn test_with(dir: &Path, backend: &mut CoreC) -> (Analysis, Option<TestReport>, String) {
    let (fs, input) = project(TESTS);
    let options = TestOptions {
        out_dir: dir.join("out"),
        js_host: emela_driver::js_host_program(),
        filter: None,
        output: Output::Capture,
        reporter: Reporter::Plain,
        color: false,
    };
    let mut out = Vec::new();
    let (analysis, report) = test(
        &fs,
        &input,
        &mut LowerTests::default().with_target(Target::Native),
        backend,
        &options,
        |_| {},
        &mut out,
    );
    (analysis, report, String::from_utf8(out).unwrap())
}

/// The output of the reporter does not change, also when the profiler fails, and the summary
/// lists every test with its time.
#[test]
fn tests_are_profiled_as_one_run() {
    if !have_cc() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let dir = canonical_dir(&temp);
    let (_, plain, expected) = test_with(&dir, &mut CoreC::default());
    assert_eq!(plain.unwrap().profile, None);

    let script = two_samples(&dir.join("out").join(C_EXECUTABLE));
    let mut backend = CoreC::default()
        .with_profiling(true)
        .with_profiler_command(profiler(&dir, &script));
    let (analysis, report, out) = test_with(&dir, &mut backend);
    let report = report.unwrap_or_else(|| panic!("{:?}", analysis.diagnostics));
    assert_eq!(out, expected);
    assert_eq!((report.passed(), report.failed()), (1, 1));
    let summary = report.profile.unwrap();
    let (_, times) = summary.split_once("elapsed  test\n").unwrap();
    let mut names: Vec<&str> = times
        .lines()
        .map(|l| l.split_once(" ms  ").unwrap().1)
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["first", "second"]);

    let fails = "case \"$*\" in *true) exit 0;; esac\nexit 1";
    let mut backend = CoreC::default()
        .with_profiling(true)
        .with_profiler_command(profiler(&dir, fails));
    let (analysis, report, out) = test_with(&dir, &mut backend);
    assert_eq!(report, None);
    assert_eq!(out, expected);
    assert_eq!(analysis.diagnostics.last().unwrap().code, Some("E9104"));
}

/// With the profiler of this system, a function that takes the time is in the profile.
#[test]
fn the_profiler_of_the_system_samples_the_program() {
    if !have_cc() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let dir = canonical_dir(&temp);
    // `fib` of 20 plus the number of arguments: long enough to be sampled.
    let args = ["x"; 20];
    let (analysis, output, _) = run_profiled(&dir, &args, CoreC::default());
    let Some(output) = output else {
        let last = analysis.diagnostics.last().unwrap();
        assert!(matches!(last.code, Some("E9101" | "E9104")), "{last:?}");
        eprintln!("skipping: the profiler cannot be used: {last:?}");
        return;
    };
    assert_eq!(output.code, 21);
    let folded = std::fs::read_to_string(dir.join("out").join(PROFILE_FILE)).unwrap();
    if folded.is_empty() {
        eprintln!("skipping: the profiler recorded nothing");
        return;
    }
    assert!(folded.contains("Main.main@src/main.emel:22"), "{folded}");
}
