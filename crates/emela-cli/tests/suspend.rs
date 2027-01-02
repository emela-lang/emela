//! Integration tests for suspend and Async (spec 8.4, 8.7, 14.5) through `emela run` and
//! `emela test`.
//!
//! The JsClock of spec 8.4 (a `suspend fn sleep` that waits for `setTimeout`) is written in an
//! `.mjs` next to the source. The same program also uses InstantClock, which does not wait.

use std::path::PathBuf;
use std::process::Command;

struct Project {
    dir: PathBuf,
}

impl Project {
    fn new(name: &str, main: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("emela-cli-suspend-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = [
            ("Pome.toml", ""),
            ("src/clock.mjs", CLOCK_MJS),
            ("src/main.emel", &format!("{IMPORTS}\n{CLOCK}\n{main}")),
        ];
        for (path, text) in files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Project { dir }
    }

    /// Runs emela. For `run`, the line naming the command that started the program is left out of
    /// stderr, which then holds only the program's own output.
    fn emela(&self, args: &[&str]) -> (Option<i32>, String, String) {
        // `emela test` prints in the `plain` format outside a coding agent ([cmd.test.reporter]).
        let mut command = Command::new(env!("CARGO_BIN_EXE_emela"));
        for var in emela_driver::AGENT_ENV_VARS {
            command.env_remove(var);
        }
        let output = command
            .args(args)
            .current_dir(&self.dir)
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        let stderr = if args.first() == Some(&"run") {
            let mut found = false;
            stderr
                .split_inclusive('\n')
                .filter(|line| {
                    let command = !found && line.starts_with("running `");
                    found |= command;
                    !command
                })
                .collect()
        } else {
            stderr
        };
        (
            output.status.code(),
            String::from_utf8(output.stdout).unwrap(),
            stderr,
        )
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The bundled Console that the programs print with (spec 15.2), and what they wait with.
const IMPORTS: &str = "import Std.Clock.{TestClock}
import Std.Console.{Console, SystemConsole}
import Std.Exit
import Std.Instant.{Instant}
import Std.Queue.{Queue, QueueClosed}
import Std.State.{State}
import Std.Task.{Tasks}
";

const CLOCK_MJS: &str =
    "export function after(ms) { return new Promise((f) => setTimeout(() => f(ms), ms)); }
export function defectLater(ms, message) {
  setTimeout(() => { throw Object.assign(new Error(message), { name: \"Defect\" }); }, ms);
}
export function throwLater(ms) { setTimeout(() => { throw new RangeError(\"host\"); }, ms); }
";

/// The JsClock of spec 8.4, and InstantClock, which does not wait.
const CLOCK: &str = r#"effect Clock {
  suspend fn sleep(ms: Int) -> Int
}

@external(js, "./clock.mjs", "after")
suspend fn after(ms: Int) -> Int

handler JsClock: Clock {
  fn sleep(ms) { after(ms) }
}

handler InstantClock: Clock {
  fn sleep(ms) { 0 }
}
"#;

#[test]
fn clocks_wait_or_return_at_once() {
    // JsClock's sleep waits for setTimeout; InstantClock never suspends. List.map calls its
    // suspending copy when given a suspending lambda, and the original otherwise. The list that it
    // doubles has a value of the host, so the call is not evaluated by the compiler.
    let project = Project::new(
        "clocks",
        r#"fn total(xs: List[Int]) -> Int uses { Clock } {
  clock <- Clock
  List.fold(List.map(xs, |ms| clock.sleep(ms)), 0, |a, b| a + b)
}

fn main() {
  with SystemConsole {
    console <- Console
    with JsClock {
      console.print_line("start")
      clock <- Clock
      slept = clock.sleep(20)
      console.print_line("slept #{slept}")
      console.print_line("total #{total([3, 1, 2])}")
      console.print_line("doubled #{List.map([slept, 1], |n| n * 2)}")
    }
    with InstantClock {
      console.print_line("instant #{total([5, 5])}")
    }
  }
}
"#,
    );
    let (code, stdout, stderr) = project.emela(&["run"]);
    assert_eq!(
        (code, stdout.as_str(), stderr.as_str()),
        (
            Some(0),
            "start\nslept 20\ntotal 6\ndoubled [40, 2]\ninstant 0\n",
            ""
        )
    );
    let js = std::fs::read_to_string(project.dir.join("target/emela/js/main.mjs")).unwrap();
    assert!(js.contains("function* main() {"), "{js}");
    assert!(js.contains("function* List_map$suspend"), "{js}");
    // Monomorphized: the copy for `List.map[Int, Int, {}, {}]`.
    assert!(js.contains("function List_map$Int_Int("), "{js}");
}

#[test]
fn a_wait_that_never_ends_is_a_defect() {
    let project = Project::new(
        "dropped",
        r#"dyn handler NeverClock() -> Clock {
  with q = Queue[Int] {
    provide {
      fn sleep(ms) { q.take() escape { QueueClosed -> panic("closed") } }
    }
  }
}

fn main() {
  with SystemConsole {
    console <- Console
    with Queue[Int](capacity: 1), NeverClock() {
      console.print_line("before")
      clock <- Clock
      clock.sleep(1)
      console.print_line("never")
    }
  }
}
"#,
    );
    let (code, stdout, stderr) = project.emela(&["run"]);
    assert_eq!(
        (
            code,
            stdout.as_str(),
            crate::without_by_name_warnings(&stderr),
        ),
        (
            Some(101),
            "before\n",
            "defect: deadlock\nnote: the body waits in `take` of `Queue[Int]`\n"
        )
    );
}

#[test]
fn tests_wait_for_clocks() {
    // The test runner provides Async in a test's R (spec 13.3). A test whose wait never ends fails.
    let project = Project::new(
        "test",
        r#"handler NeverClock: Clock {
  fn sleep(ms) {
    q <- Queue[Int]
    q.take() escape { QueueClosed -> panic("closed") }
  }
}

@test
fn sleeps() {
  with JsClock {
    clock <- Clock
    assert clock.sleep(5) == 5
  }
}

@test
fn instant() {
  with InstantClock {
    clock <- Clock
    assert clock.sleep(5) == 0
  }
}

@test
fn never_ends() {
  with Queue[Int](capacity: 1), NeverClock {
    clock <- Clock
    clock.sleep(1)
  }
}
"#,
    );
    let (code, stdout, stderr) = project.emela(&["test"]);
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert!(
        stdout.contains("test sleeps ... ok\ntest instant ... ok\ntest never_ends ... FAILED\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains("---- never_ends ----\ndefect: deadlock\n"),
        "{stdout}"
    );
}

/// An fn-operation implementation that only calls fn operations does not suspend (spec 8.1,
/// E4303). The inner InstantTimer's `now` returns the outer JsTimer's `now`, and `now` does not
/// become a generator.
#[test]
fn fn_op_calls_outer_fn_op() {
    let project = Project::new(
        "fn-op",
        r#"effect Timer {
  suspend fn wait(ms: Int) -> Int
  fn now() -> Int
}

handler JsTimer: Timer {
  fn wait(ms) { after(ms) }
  fn now() { 42 }
}

dyn handler InstantTimer() -> Timer {
  with timer = Timer {
    provide {
      fn wait(ms) { 0 }
      fn now() { timer.now() + 1 }
    }
  }
}

handler PureTimer: Timer {
  fn wait(ms) { ms * 2 }
  fn now() { 0 }
}

handler LocalWait: Timer {
  fn wait(ms) { 0 }
  fn now() {
    with PureTimer {
      timer <- Timer
      timer.wait(7)
    }
  }
}

fn main() {
  with SystemConsole {
    console <- Console
    with JsTimer {
      timer <- Timer
      waited = timer.wait(5)
      with InstantTimer() {
        console.print_line("now #{timer.now()} after #{waited}")
      }
      with LocalWait {
        console.print_line("local #{timer.now()}")
      }
    }
  }
}
"#,
    );
    let (code, stdout, stderr) = project.emela(&["run"]);
    assert_eq!(
        (code, stdout.as_str(), stderr.as_str()),
        (Some(0), "now 43 after 5\nlocal 14\n", "")
    );
    let js = std::fs::read_to_string(project.dir.join("target/emela/js/main.mjs")).unwrap();
    // The handlers are known, so `now` is a function of its own: not a generator, although `wait` of
    // `JsTimer` is.
    assert!(js.contains("function* JsTimer_wait("), "{js}");
    assert!(js.contains("function LocalWait_now("), "{js}");
    assert!(!js.contains("function* InstantTimer_now"), "{js}");
}

/// Calls of the host that throw after they returned, a defect or another exception, and handlers
/// whose release prints.
/// `Slow` waits in it, and the release of `Broken` is a defect.
const LATER: &str = r##"@external(js, "./clock.mjs", "defectLater")
fn defect_later(ms: Int, message: String) -> ()

@external(js, "./clock.mjs", "throwLater")
fn throw_later(ms: Int) -> ()

effect Host {
  suspend fn wait(ms: Int) -> Int
  fn defect_later(ms: Int, message: String) -> ()
  fn throw_later(ms: Int) -> ()
}

handler JsHost: Host {
  fn wait(ms) { after(ms) }
  fn defect_later(ms, message) { defect_later(ms, message) }
  fn throw_later(ms) { throw_later(ms) }
}

effect Open {
  fn name() -> String
}

dyn handler Plain(text: String) -> Open {
  provide {
    fn name() { text }
    release { _ = dbg("released #{text}") }
  }
}

dyn handler Slow(text: String) -> Open {
  provide {
    fn name() { text }
    release {
      _ = after(20)
      _ = dbg("released #{text}")
    }
  }
}

dyn handler Broken(text: String) -> Open {
  provide {
    fn name() { text }
    release { panic("#{text} is stuck") }
  }
}

"##;

/// A defect that the host throws outside a call ends the program like a defect of `main`
/// (`[cmd.build]`): what is open is released first (`[error.defect]`, `[dyn.with]`).
#[test]
fn a_later_defect_runs_the_releases() {
    let cases = [
        // The releases of the body and of a task, also those that wait.
        (
            "body-and-task",
            r#"fn main() {
  with JsHost, Plain("main"), tasks = Tasks() {
    _ = tasks.start(|| {
      with Slow("in the task") {
        host <- Host
        host.wait(5000)
      }
    })
    with Slow("in the body") {
      host <- Host
      host.defect_later(5, "boom")
      _ = host.wait(5000)
      _ = dbg("not reached")
      ()
    }
  }
}
"#,
            "\"released in the body\"\n\"released in the task\"\n\"released main\"\ndefect: boom\n",
        ),
        // It arrives while a release waits, which goes on, and `main` ends without waiting again.
        (
            "in-a-release",
            r#"fn main() {
  with JsHost, Slow("main") {
    host <- Host
    host.defect_later(5, "boom")
  }
  _ = dbg("after the with")
  ()
}
"#,
            "\"released main\"\n\"after the with\"\ndefect: boom\n",
        ),
        // Releases that fail are notes on it (`[dyn.defect]`), and a later defect changes nothing.
        (
            "failing-releases",
            r#"fn main() {
  with JsHost, Slow("main") {
    with Broken("outer") {
      with Broken("inner") {
        host <- Host
        host.defect_later(5, "boom")
        host.defect_later(10, "again")
        _ = host.wait(5000)
        ()
      }
    }
  }
}
"#,
            "\"released main\"\ndefect: boom\nnote: the release of handler Broken also failed: inner is stuck\nnote: the release of handler Broken also failed: outer is stuck\n",
        ),
        // Releases that fail after a body defect that followed a held release are still notes on
        // the outside defect (`[dyn.defect]`).
        (
            "body-defect-then-failing-release",
            r#"fn main() {
  with JsHost, Broken("outer") {
    with Slow("inner") {
      host <- Host
      host.defect_later(5, "boom")
    }
    panic("second")
  }
}
"#,
            "\"released inner\"\ndefect: boom\nnote: the release of handler Broken also failed: outer is stuck\n",
        ),
        // `Exit.attempt` does not catch it.
        (
            "attempt",
            r#"fn main() {
  _ = Exit.attempt(|| {
    with JsHost, Plain("main") {
      host <- Host
      host.defect_later(5, "boom")
      host.wait(5000)
    }
  })
  _ = dbg("not reached")
  ()
}
"#,
            "\"released main\"\ndefect: boom\n",
        ),
    ];
    std::thread::scope(|scope| {
        for (name, main, expected) in cases {
            scope.spawn(move || {
                let project = Project::new(name, &format!("{LATER}{main}"));
                let (code, stdout, stderr) = project.emela(&["run"]);
                assert_eq!(
                    (code, stdout.as_str(), stderr.as_str()),
                    (Some(101), "", expected),
                    "{name}"
                );
            });
        }
    });
}

/// An exception of the host that is not a defect prints its stack and ends with 1 (`[cmd.build]`),
/// after the releases.
#[test]
fn a_later_exception_runs_the_releases() {
    let project = Project::new(
        "host-exception",
        &format!(
            "{LATER}{}",
            r#"fn main() {
  with JsHost, Slow("main") {
    host <- Host
    host.throw_later(5)
    _ = host.wait(5000)
    ()
  }
}
"#
        ),
    );
    let (code, stdout, stderr) = project.emela(&["run"]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(
        stderr.starts_with("\"released main\"\nRangeError: host\n    at "),
        "{stderr}"
    );
}

/// The defect ends the running test, which the next one waits for, also when the test has a wait for
/// the time of TestClock.
#[test]
fn a_later_defect_ends_the_test_after_the_releases() {
    let project = Project::new(
        "later-defect-tests",
        &format!(
            "{LATER}{}",
            r#"@test
fn waits_in_a_release() {
  with JsHost, Slow("the first") {
    host <- Host
    host.defect_later(5, "boom")
    _ = host.wait(5000)
    ()
  }
}

@test
fn waits_for_a_virtual_time() {
  with JsHost, State(Instant.from_unix_milliseconds(0)), clock = TestClock, tasks = Tasks() {
    with Plain("the second") {
      _ = tasks.start(|| {
        clock.sleep(100)
        _ = dbg("not reached")
        ()
      })
      host <- Host
      host.defect_later(5, "boom")
      _ = host.wait(5000)
      ()
    }
  }
}

@test
fn passes() {
  _ = dbg("the third")
  ()
}
"#
        ),
    );
    let (code, stdout, stderr) = project.emela(&["test", "--reporter", "plain"]);
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert_eq!(
        crate::without_by_name_warnings(&stderr),
        "\"released the first\"\n\"released the second\"\n\"the third\"\n"
    );
    for line in [
        "test waits_in_a_release ... FAILED",
        "test waits_for_a_virtual_time ... FAILED",
        "test passes ... ok",
    ] {
        assert!(stdout.contains(line), "{stdout}");
    }
}

/// An exception that leaves the scheduler itself, which is a mistake of the compiler, cannot be
/// answered by unwinding: it is shown at once, and the program does not wait for ever.
#[test]
fn an_exception_of_the_scheduler_ends_the_program() {
    let project = Project::new(
        "scheduler-exception",
        &format!(
            "{LATER}{}",
            r#"fn main() {
  with JsHost {
    host <- Host
    _ = host.wait(5)
    ()
  }
}
"#
        ),
    );
    let (code, _, stderr) = project.emela(&["build"]);
    assert_eq!(code, Some(0), "{stderr}");
    let main = project.dir.join("target/emela/js/main.mjs");
    let js = std::fs::read_to_string(&main).unwrap();
    // The first job starts `main`, and the second resumes it.
    let head = "\nfunction Rootstock_Scheduler_run_job(";
    let (before, after) = js.split_once(head).expect("the function that runs a job");
    let (params, body) = after.split_once('{').unwrap();
    let broken = format!(
        "{before}\nlet jobs = 0;\nsetTimeout(() => process.exit(99), 20000);{head}{params}{{ if (++jobs === 2) throw new Error(\"broken\");{body}"
    );
    std::fs::write(&main, broken).unwrap();
    let out = Command::new("node").arg(&main).output().unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.starts_with("Error: broken\n    at "), "{stderr}");
}
