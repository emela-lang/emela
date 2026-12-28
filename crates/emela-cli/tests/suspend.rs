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

/// The bundled Console that the programs print with (spec 15.2).
const IMPORTS: &str = "import Std.Console.{Console, SystemConsole}\nimport Std.Queue.{Queue, QueueClosed}\nimport Std.Task.{Tasks}\n";

const CLOCK_MJS: &str =
    "export function after(ms) { return new Promise((f) => setTimeout(() => f(ms), ms)); }\n";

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
    // suspending copy when given a suspending lambda, and the original otherwise.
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
    }
    with InstantClock {
      console.print_line("instant #{total([5, 5])}")
    }
    console.print_line("doubled #{List.map([1, 2], |n| n * 2)}")
  }
}
"#,
    );
    let (code, stdout, stderr) = project.emela(&["run"]);
    assert_eq!(
        (code, stdout.as_str(), stderr.as_str()),
        (
            Some(0),
            "start\nslept 20\ntotal 6\ninstant 0\ndoubled [2, 4]\n",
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
        r#"handler NeverClock: Clock {
  fn sleep(ms) {
    q <- Queue[Int]
    q.take() escape { QueueClosed -> panic("closed") }
  }
}

fn main() {
  with SystemConsole {
    console <- Console
    with Queue[Int](capacity: 1), NeverClock {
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
        (code, stdout.as_str(), stderr.as_str()),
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

handler InstantTimer: Timer {
  fn wait(ms) { 0 }
  fn now() {
    timer <- Timer
    timer.now() + 1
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
      with InstantTimer {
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

/// Issue #1337: calling a `suspend fn` operation on a capability of a multi-effect handler
/// (`Now + Later` or `Later + Now`) suspends properly in a task without deadlocking, both
/// directly and through a narrowed parameter.
#[test]
fn multi_effect_capability_suspends_in_task() {
    let project = Project::new(
        "multi-effect-suspend",
        r##"effect Now {
  fn now() -> Int
}

effect Later {
  suspend fn later() -> Int
}

handler BothNowFirst(q: use Queue[Int]): Now + Later {
  init(q: use Queue[Int]) { Self(q:) }
  fn now() { 0 }
  fn later() {
    self.q.take() escape { QueueClosed -> -1 }
  }
}

handler BothLaterFirst(q: use Queue[Int]): Later + Now {
  init(q: use Queue[Int]) { Self(q:) }
  fn now() { 0 }
  fn later() {
    self.q.take() escape { QueueClosed -> -1 }
  }
}

fn wait_later(b: use Later) -> Int { b.later() }

fn run_now_first() -> Int {
  with q = Queue(capacity: 1) {
    with both = BothNowFirst(q), tasks = Tasks() {
      t = tasks.start(|| both.later())
      tasks.start(|| q.try_offer(7)).join()
      t.join()
    }
  }
}

fn run_later_first() -> Int {
  with q = Queue(capacity: 1) {
    with both = BothLaterFirst(q), tasks = Tasks() {
      t = tasks.start(|| both.later())
      tasks.start(|| q.try_offer(8)).join()
      t.join()
    }
  }
}

fn run_narrowed() -> Int {
  with q = Queue(capacity: 1) {
    with both = BothNowFirst(q), tasks = Tasks() {
      t = tasks.start(|| wait_later(both))
      tasks.start(|| q.try_offer(9)).join()
      t.join()
    }
  }
}

fn main() {
  with SystemConsole {
    console <- Console
    console.print_line("#{run_now_first()} #{run_later_first()} #{run_narrowed()}")
  }
}
"##,
    );
    let (code, stdout, stderr) = project.emela(&["run"]);
    assert_eq!(
        (code, stdout.as_str(), stderr.as_str()),
        (Some(0), "7 8 9\n", "")
    );
}
