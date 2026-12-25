//! Suspension behaviour that the JS, C and WASM targets must agree on (spec chapter 16, 14.4,
//! 14.5): a release that fails while the run unwinds, a release that suspends, and
//! the order releases run in when a continuation is unwound.
//!
//! Needs node, wasmtime and a C compiler (`EMELA_CC` or `cc`); the tests are skipped with a
//! message when one of them cannot start.

use std::path::{Path, PathBuf};
use std::process::Command;

use emela_driver::{
    Analysis, CoreC, CoreJs, CoreWasm, Input, Lower, MemoryFiles, Output, RunOptions, Target,
    cc_command, js_host_program, run, wasmtime_program,
};

type Outcome = (i32, String, String);

fn out_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "emela-driver-suspend-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn have(program: &Path) -> bool {
    Command::new(program)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn messages(analysis: &Analysis) -> Vec<String> {
    analysis
        .diagnostics
        .iter()
        .map(|d| format!("{:?} {}", d.code, d.message))
        .collect()
}

/// Runs `src` on one target.
fn run_on(name: &str, src: &str, target: Target) -> Result<Outcome, Vec<String>> {
    let fs = MemoryFiles::new([("app/Pome.toml", ""), ("app/src/main.emel", src)]);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let options = RunOptions {
        out_dir: out_dir(&format!("{name}-{target}")),
        js_host: match target {
            Target::Wasm => wasmtime_program(),
            _ => js_host_program(),
        },
        args: Vec::new(),
        output: Output::Capture,
    };
    let mut frontend = Lower::default().with_target(target);
    let (analysis, output) = match target {
        Target::Js => run(&fs, &input, &mut frontend, &mut CoreJs, &options, |_, _| {}),
        Target::Wasm => run(
            &fs,
            &input,
            &mut frontend,
            &mut CoreWasm::default(),
            &options,
            |_, _| {},
        ),
        Target::Native => {
            let (cc, flags) = cc_command();
            let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
            let mut backend = CoreC::with_cc(cc, &flags);
            run(
                &fs,
                &input,
                &mut frontend,
                &mut backend,
                &options,
                |_, _| {},
            )
        }
    };
    let _ = std::fs::remove_dir_all(&options.out_dir);
    match output {
        Some(out) if !analysis.has_errors() => Ok((
            out.code,
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )),
        _ => Err(messages(&analysis)),
    }
}

/// Runs `src` on all three targets and returns the common outcome, or `None` when a tool is
/// missing. A target that does not build fails the test.
fn compare(name: &str, src: &str) -> Option<Outcome> {
    let [js, native, wasm] = outcomes(name, src)?;
    assert_eq!(native, js, "{name}: js and native disagree");
    assert_eq!(wasm, js, "{name}: js and wasm disagree");
    Some(js)
}

/// Runs `src`, which stalls, on all three targets. JS and native end with the defect of the
/// exhaustion; WASM has no exhaustion yet and ends as `wasm`. What the program wrote before,
/// `written`, is the same.
fn stalls(name: &str, src: &str, written: &str, defect: &str, wasm: (i32, &str)) {
    let Some(outcomes) = outcomes(name, src) else {
        return;
    };
    let exhausted = (101, String::new(), format!("{written}{defect}"));
    let unwound = (wasm.0, String::new(), format!("{written}{}", wasm.1));
    assert_eq!(outcomes, [exhausted.clone(), exhausted, unwound], "{name}");
}

/// Runs `src` on JS, native and WASM, or gives `None` when a tool is missing.
fn outcomes(name: &str, src: &str) -> Option<[Outcome; 3]> {
    let (cc, _) = cc_command();
    let tools = [
        (Target::Js, js_host_program()),
        (Target::Native, cc),
        (Target::Wasm, wasmtime_program()),
    ];
    for (target, program) in &tools {
        if !have(program) {
            eprintln!(
                "skipping {name}: cannot start the {target} tool `{}`",
                program.display()
            );
            return None;
        }
    }
    Some(tools.map(|(target, _)| {
        run_on(name, src, target).unwrap_or_else(|messages| {
            panic!("{name}: {target} did not build:\n{}", messages.join("\n"))
        })
    }))
}

/// A release that fails while the defect of an exhaustion unwinds is a note of that defect. On WASM
/// the defect of the release replaces the interruption.
const RELEASE_DEFECT: &str = r#"
import Std.Queue.{Queue, QueueClosed}
effect Wait {
  suspend fn wait() -> Int
}

handler Ignores: Wait {
  fn wait() { (use Queue[Int]).take() escape { QueueClosed -> panic("closed") } }
}

effect Name {
  fn name() -> String
}

handler Res: Name {
  init { Self }
  fn name() { "res" }
  release {
    dbg("release res")
    x = 1 / 0
    dbg("never #{x}")
  }
}

fn main() -> () uses { Async } {
  with Res {
    with Queue[Int](capacity: 1), Ignores {
      dbg("body #{(use Wait).wait()}")
    }
  }
  ()
}
"#;

/// A release that suspends: it was rejected when the release could not
/// suspend (spec 11.4).
const RELEASE_SUSPENDS: &str = r#"
import Std.Queue.{Queue, QueueClosed}
effect Tick {
  suspend fn tick() -> Int
}

handler Ticks: Tick {
  fn tick() { 1 }
}

effect Wait {
  suspend fn wait() -> Int
}

handler Ignores: Wait {
  fn wait() { (use Queue[Int]).take() escape { QueueClosed -> panic("closed") } }
}

effect Name {
  fn name() -> String
}

handler Res: Name {
  init { Self }
  fn name() { "res" }
  release {
    dbg("release res")
    dbg("tick #{(use Tick).tick()}")
  }
}

fn main() -> () uses { Async } {
  with Ticks {
    with Res {
      with Queue[Int](capacity: 1), Ignores {
        dbg("body #{(use Wait).wait()}")
      }
    }
  }
  dbg("not reached")
  ()
}
"#;

/// A stalled run with a suspended operation implementation: the implementation's releases are
/// inside the caller's, so they run first (spec 14.2, 14.5).
const NESTED_RELEASES: &str = r#"
import Std.Queue.{Queue, QueueClosed}
effect Wait {
  suspend fn wait() -> Int
}

handler Ignores: Wait {
  fn wait() { (use Queue[Int]).take() escape { QueueClosed -> panic("closed") } }
}

effect Go {
  suspend fn go() -> Int
}

handler Slow: Go {
  fn go() {
    with InnerRes {
      dbg("impl body")
      (use Wait).wait()
      dbg("impl after wait")
      1
    }
  }
}

effect Name {
  fn name() -> String
}

handler OuterRes: Name {
  init { Self }
  fn name() { "outer" }
  release { dbg("release outer") }
}

handler InnerRes: Name {
  init { Self }
  fn name() { "inner" }
  release { dbg("release inner") }
}

fn caller() -> Int uses { Go, Io } {
  with OuterRes {
    v = (use Go).go()
    dbg("caller got #{v}")
    v
  }
}

fn main() -> () uses { Async } {
  with Queue[Int](capacity: 1), Ignores {
    with Slow {
      dbg("main got #{caller()}")
    }
  }
  ()
}
"#;

#[test]
fn a_release_defect_while_a_defect_unwinds_is_a_note() {
    stalls(
        "release-defect",
        RELEASE_DEFECT,
        "\"release res\"\n",
        "defect: deadlock\nnote: the body waits in `take` of `Queue[Int]`\nnote: the release of handler Res also failed: division by zero\n",
        (101, "defect: division by zero\n"),
    );
}

#[test]
fn a_release_that_suspends_runs() {
    stalls(
        "release-suspends",
        RELEASE_SUSPENDS,
        "\"release res\"\n\"tick 1\"\n",
        "defect: deadlock\nnote: the body waits in `take` of `Queue[Int]`\n",
        (130, "interrupted\n"),
    );
}

#[test]
fn releases_run_from_the_inside() {
    stalls(
        "nested-releases",
        NESTED_RELEASES,
        "\"impl body\"\n\"release inner\"\n\"release outer\"\n",
        "defect: deadlock\nnote: the body waits in `take` of `Queue[Int]`\n",
        (130, "interrupted\n"),
    );
}

/// The TestClock is virtual on every target (spec 8.8): it advances only when the run stalls, a
/// negative sleep is zero, and `now` observes the advanced time. A zero-length SystemClock sleep
/// crosses the host boundary without waiting.
const CLOCKS: &str = r#"
import Std.Clock.{Clock, TestClock, SystemClock}
import Std.Instant.{Instant}
import Std.State.{State}

fn main() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  (_, end) = State.run(start, || {
    with TestClock {
      clock = use Clock
      dbg(Instant.to_unix_milliseconds(clock.now()))
      clock.sleep(250)
      dbg(Instant.to_unix_milliseconds(clock.now()))
      clock.sleep(-1)
      dbg(Instant.to_unix_milliseconds(clock.now()))
      clock.sleep(5)
      dbg(Instant.to_unix_milliseconds(clock.now()))
    }
  })
  dbg(Instant.to_unix_milliseconds(end))
  with SystemClock {
    (use Clock).sleep(0)
    dbg("real zero")
  }
}
"#;

#[test]
fn clocks_agree_on_virtual_and_real_time() {
    let Some(outcome) = compare("clocks", CLOCKS) else {
        return;
    };
    assert_eq!(
        outcome,
        (
            0,
            String::new(),
            "0\n250\n250\n255\n255\n\"real zero\"\n".to_owned()
        )
    );
}

/// An operation implementation that suspends more than once (spec 14.5 item 3): the same handler
/// implementation sleeps twice, sleeps in a `List.map` repetition, and sleeps before calling
/// another `suspend fn` operation. Each resume runs the implementation again, so the caller links
/// must not be overwritten. The virtual time is 100 + 50 + 3 * 10 + 5 = 185.
const REPEATED_SUSPENSION: &str = r#"
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

effect Retry { suspend fn go() -> Int }
effect Ping { suspend fn ping() -> Int }

handler Pinging: Ping {
  fn ping() {
    (use Clock).sleep(5)
    1
  }
}

handler Retrying: Retry {
  fn go() {
    clock = use Clock
    clock.sleep(100)
    clock.sleep(50)
    List.map(List.range(0, 3), |i| clock.sleep(10))
    n = (use Ping).ping()
    n
  }
}

fn main() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  (_, end) = State.run(start, || {
    with TestClock {
      with Pinging, Retrying {
        dbg("go #{(use Retry).go()}")
      }
    }
  })
  dbg("end #{end |> Instant.to_unix_milliseconds}")
}
"#;

#[test]
fn an_implementation_resumes_more_than_once() {
    let Some(outcome) = compare("repeated-suspension", REPEATED_SUSPENSION) else {
        return;
    };
    assert_eq!(
        outcome,
        (0, String::new(), "\"go 1\"\n\"end 185\"\n".to_owned())
    );
}

/// The same repeated suspension on the real clock (spec 8.7). The virtual time is not asserted;
/// only that every resume runs and the implementation's result reaches the caller.
const REPEATED_SUSPENSION_REAL: &str = r#"
import Std.Clock.{Clock, SystemClock}

effect Retry { suspend fn go() -> Int }
effect Ping { suspend fn ping() -> Int }

handler Pinging: Ping {
  fn ping() {
    (use Clock).sleep(10)
    1
  }
}

handler Retrying: Retry {
  fn go() {
    clock = use Clock
    clock.sleep(10)
    clock.sleep(10)
    List.map(List.range(0, 3), |i| clock.sleep(10))
    n = (use Ping).ping()
    n
  }
}

fn main() {
  with SystemClock {
    with Pinging, Retrying {
      dbg("go #{(use Retry).go()}")
    }
  }
}
"#;

#[test]
fn an_implementation_resumes_more_than_once_on_the_real_clock() {
    let Some(outcome) = compare("repeated-suspension-real", REPEATED_SUSPENSION_REAL) else {
        return;
    };
    assert_eq!(outcome, (0, String::new(), "\"go 1\"\n".to_owned()));
}

/// A non-suspending function that suspends inside an operation implementation that already
/// resumed from a sleep: the function's continuation is unwound at once (spec
/// 14.5), and the implementation is inside the caller's continuation, so `inner`'s release runs
/// before `main`'s (spec 14.2). The parked cascade of the sleep must not be unwound ahead of it.
const SYNC_AFTER_PARK: &str = r#"
import Std.Queue.{Queue, QueueClosed}
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

effect Outer {
  suspend fn go() -> Int
}

effect Wait {
  suspend fn wait() -> Int
}

effect Name {
  fn name() -> String
}

effect Tag {
  fn tag() -> String
}

handler Ignores: Wait {
  fn wait() {
    dbg("waiting")
    with d = Queue[Int](capacity: 1) { d.take() escape { QueueClosed -> panic("closed") } }
  }
}

handler MainRes: Name {
  init { Self }
  fn name() { "main" }
  release { dbg("release main") }
}

handler InnerRes: Tag {
  init { Self }
  fn tag() { "inner" }
  release { dbg("release inner") }
}

fn inner() -> Int {
  with InnerRes {
    with Ignores {
      (use Wait).wait()
    }
  }
}

handler Going: Outer {
  fn go() {
    (use Clock).sleep(100)
    dbg("woke")
    n = inner()
    n
  }
}

fn main() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  State.run(start, || {
    with TestClock {
      with MainRes {
        with Going {
          dbg("go #{(use Outer).go()}")
        }
      }
    }
  })
  dbg("not reached")
}
"#;

#[test]
fn a_sync_suspension_after_a_park_unwinds_from_the_inside() {
    stalls(
        "sync-after-park",
        SYNC_AFTER_PARK,
        "\"woke\"\n\"waiting\"\n\"release inner\"\n\"release main\"\n",
        "defect: deadlock\nnote: the body waits in `take` of `d`\n",
        (130, "interrupted\n"),
    );
}

/// A cascade of two operations started from an implementation that resumed from a sleep: the
/// implementation calls `ping`, whose implementation sleeps and then waits forever. The run stalls and
/// every waiting continuation is unwound, including `go`'s caller, so `main`'s release runs
/// (spec 14.5). `go` must stay in the chain behind the new cascade.
const CASCADE_AFTER_RESUME: &str = r#"
import Std.Queue.{Queue, QueueClosed}
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

effect Retry {
  suspend fn go() -> Int
}

effect Ping {
  suspend fn ping() -> Int
}

effect Name {
  fn name() -> String
}

handler MainRes: Name {
  init { Self }
  fn name() { "main" }
  release { dbg("release main") }
}

handler Dropping: Ping {
  fn ping() {
    (use Clock).sleep(5)
    dbg("ping waits")
    (use Queue[Int]).take() escape { QueueClosed -> panic("closed") }
  }
}

handler Retrying: Retry {
  fn go() {
    (use Clock).sleep(100)
    dbg("go woke")
    n = (use Ping).ping()
    n
  }
}

fn main() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  State.run(start, || {
    with TestClock {
      with MainRes {
        with Queue[Int](capacity: 1), Dropping, Retrying {
          dbg("go #{(use Retry).go()}")
        }
      }
    }
  })
  dbg("not reached")
}
"#;

#[test]
fn a_cascade_after_a_resume_keeps_the_outer_operation() {
    stalls(
        "cascade-after-resume",
        CASCADE_AFTER_RESUME,
        "\"go woke\"\n\"ping waits\"\n\"release main\"\n",
        "defect: deadlock\nnote: the body waits in `take` of `Queue[Int]`\n",
        (130, "interrupted\n"),
    );
}

/// An implementation that waits, and then calls suspending functions many times without waiting,
/// comes back to its caller, whose continuation still runs to the end (`[task.basic]`, spec 14.5).
const CALLS_INSIDE_IMPLEMENTATION: &str = r#"
import Std.Task.{Task, Tasks}
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

effect Tick {
  suspend fn tick() -> ()
}

handler Ticks: Tick {
  fn tick() { () }
}

fn spin(n: Int) -> () uses { Tick } {
  if n == 0 {
    ()
  } else {
    (use Tick).tick()
    spin(n - 1)
  }
}

effect Retry {
  suspend fn go() -> Int
}

handler Retrying: Retry {
  fn go() {
    (use Clock).sleep(1)
    spin(1998)
    1
  }
}

fn main() -> () uses { Async } {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  (_, end) = State.run(start, || {
    with tasks = Tasks {
      with TestClock {
        with Ticks, Retrying {
          dbg("go #{(use Retry).go()}")
          spin(2000)
          dbg("after resume")
          (use Clock).sleep(10)
          dbg("after sleep")
          ()
        }
        ()
      }
    }
  })
  dbg("end #{end |> Instant.to_unix_milliseconds}")
  ()
}
"#;

#[test]
fn an_implementation_with_many_calls_keeps_the_caller() {
    let Some(outcome) = compare("calls-inside-implementation", CALLS_INSIDE_IMPLEMENTATION) else {
        return;
    };
    assert_eq!(
        outcome,
        (
            0,
            String::new(),
            "\"go 1\"\n\"after resume\"\n\"after sleep\"\n\"end 11\"\n".to_owned()
        )
    );
}

/// Tasks that wake each other forever do not keep the completions of the host away.
const HOST_TURN: &str = r#"
import Std.Queue.{Queue, QueueClosed}
import Std.Task.{Tasks}
import Std.Clock.{Clock, SystemClock}

fn echo(from: use Queue[Int], to: use Queue[Int]) -> Int uses { Async } {
  next = Some(from.take()) escape { QueueClosed -> None }
  next match {
    None -> 0
    Some(n) -> {
      to.offer(n + 1) escape { QueueClosed -> () }
      echo(from, to)
    }
  }
}

## Two tasks wake each other until the clock closes their queues.
fn main() -> () uses { Io, Async } {
  with SystemClock, a = Queue[Int](capacity: 1), b = Queue[Int](capacity: 1), tasks = Tasks {
    one = tasks.start(|| echo(a, b))
    two = tasks.start(|| echo(b, a))
    _ = a.try_offer(0)
    c <- Clock
    c.sleep(20)
    a.close()
    b.close()
    _ = one.join() + two.join()
    dbg("closed")
    ()
  }
}
"#;

#[test]
fn the_host_gets_a_turn_while_tasks_wake_each_other() {
    let Some(outcome) = compare("host-turn", HOST_TURN) else {
        return;
    };
    assert_eq!(outcome, (0, String::new(), "\"closed\"\n".to_owned()));
}

/// A wake queued before a scope body returns does not deliver its value to an interrupted child
/// (spec 11.4): the finish of the body interrupts the child, and the queued job delivers the
/// interruption instead of resuming the child's continuation. The body joins `t` before the child
/// does, so it continues first.
const WAKE_BEFORE_SCOPE_CLOSE: &str = r#"
import Std.Task.{Task, Tasks}
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

fn main() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  State.run(start, || {
    with TestClock {
      v = with tasks = Tasks {
        t = tasks.start(|| {
          (use Clock).sleep(10)
          5
        })
        h = tasks.start(|| {
          n = t.join()
          dbg("child got #{n}")
          n
        })
        t.join()
        dbg("body returns")
        1
      }
      dbg("scope #{v}")
    }
  })
}
"#;

#[test]
fn a_queued_wake_delivers_a_pending_interruption() {
    let Some(outcome) = compare("wake-before-scope-close", WAKE_BEFORE_SCOPE_CLOSE) else {
        return;
    };
    assert_eq!(
        outcome,
        (
            0,
            String::new(),
            "\"body returns\"\n\"scope 1\"\n".to_owned()
        )
    );
}

/// A value given to a waiting `take` has left the Queue, so the child gets it even when the body
/// interrupts the child before the queued job runs; the interruption comes at its next wait.
const GIVEN_BEFORE_SCOPE_CLOSE: &str = r#"
import Std.Task.{Task, Tasks}
import Std.Queue.{Queue, QueueClosed}
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

fn main() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  State.run(start, || {
    with TestClock {
      v = with q = Queue(capacity: 1) {
        with tasks = Tasks {
          h = tasks.start(|| {
            n = q.take() escape { QueueClosed -> panic("closed") }
            dbg("child got #{n}")
            (use Clock).sleep(10)
            dbg("not reached")
            n
          })
          (use Clock).sleep(10)
          q.try_offer(5)
          dbg("body returns")
          1
        }
      }
      dbg("scope #{v}")
    }
  })
}
"#;

#[test]
fn a_value_given_by_a_queue_is_not_lost_to_an_interruption() {
    let Some(outcome) = compare("given-before-scope-close", GIVEN_BEFORE_SCOPE_CLOSE) else {
        return;
    };
    assert_eq!(
        outcome,
        (
            0,
            String::new(),
            "\"body returns\"\n\"child got 5\"\n\"scope 1\"\n".to_owned()
        )
    );
}

/// Interrupting a task unwinds every implementation it is nested in, innermost first (spec
/// 14.5): the inner implementation's sleep is abandoned with the outer one, so its continuation
/// does not run after the scope ends.
const NESTED_IMPLEMENTATIONS_INTERRUPTED: &str = r#"
import Std.Task.{Task, Tasks}
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

effect Inner {
  suspend fn inner() -> Int
}

effect Outer {
  suspend fn outer() -> Int
}

handler SlowInner: Inner {
  fn inner() {
    (use Clock).sleep(100)
    dbg("inner ran")
    1
  }
}

handler CallingOuter: Outer {
  fn outer() {
    (use Clock).sleep(10)
    n = (use Inner).inner()
    dbg("outer after inner")
    n
  }
}

fn main() -> () uses { Async } {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  State.run(start, || {
    with TestClock {
      with CallingOuter, SlowInner {
        with tasks = Tasks {
          with stop = Tasks {
            stop.start(|| (use Outer).outer())
            (use Clock).sleep(20)
            (use Clock).sleep(30)
          }
          (use Clock).sleep(200)
          dbg("child interrupted")
          ()
        }
        ()
      }
    }
  })
  dbg("after scope")
  ()
}
"#;

#[test]
fn interrupting_a_child_unwinds_nested_implementations() {
    let Some(outcome) = compare(
        "nested-implementations-interrupted",
        NESTED_IMPLEMENTATIONS_INTERRUPTED,
    ) else {
        return;
    };
    assert_eq!(
        outcome,
        (
            0,
            String::new(),
            "\"child interrupted\"\n\"after scope\"\n".to_owned()
        )
    );
}
