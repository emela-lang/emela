//! Suspension behaviour that the JS, C and WASM targets must agree on (spec chapter 16, 14.4,
//! 14.5): a release that fails while the run unwinds, a release that suspends, and
//! the order releases run in when a continuation is unwound.
//!
//! Each check is a test per target, declared with [`on_targets`]: `::js`, `::native` and `::wasm`.
//! Needs node, wasmtime and a C compiler (`EMELA_CC` or `cc`); a target is skipped with a message
//! when its tool cannot start. The run on Bun in `.github/workflows/ci-rust.yml` leaves out
//! `targets::suspend_parity::.*::(native|wasm)$`, which start no JS host.

use std::path::{Path, PathBuf};
use std::process::Command;

use emela_driver::{
    Analysis, CoreJs, CoreWasm, Input, Lower, MemoryFiles, Output, RunOptions, Target, cc_command,
    js_host_program, run, wasmtime_program,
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
            let mut backend = crate::c_common::with_cached_runtime(&cc, &flags);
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

/// Declares `$check` as one test per target: `$check::js`, `$check::native` and `$check::wasm`.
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

/// Runs `src` on `target`, or returns `None` when its tool cannot start. A target that does not
/// build fails the test.
fn run_if_available(name: &str, src: &str, target: Target) -> Option<Outcome> {
    let program = match target {
        Target::Js => js_host_program(),
        Target::Native => cc_command().0,
        Target::Wasm => wasmtime_program(),
    };
    if !have(&program) {
        eprintln!(
            "skipping {name}: cannot start the {target} tool `{}`",
            program.display()
        );
        return None;
    }
    Some(run_on(name, src, target).unwrap_or_else(|messages| {
        panic!("{name}: {target} did not build:\n{}", messages.join("\n"))
    }))
}

/// Runs `src`, which stalls, on `target`. It writes `written`, and ends with the defect of the
/// exhaustion.
fn stalls(name: &str, src: &str, written: &str, defect: &str, target: Target) {
    if let Some(outcome) = run_if_available(name, src, target) {
        let exhausted = (101, String::new(), format!("{written}{defect}"));
        assert_eq!(outcome, exhausted, "{name} ({target})");
    }
}

/// A release that fails while the defect of an exhaustion unwinds is a note of that defect.
const RELEASE_DEFECT: &str = r#"
import Std.Queue.{Queue, QueueClosed}
effect Wait {
  suspend fn wait() -> Int
}

handler Ignores: Wait {
  fn wait() {
    queue <- Queue[Int]
    queue.take() escape { QueueClosed -> panic("closed") }
  }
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
  with Res() {
    with Queue[Int](capacity: 1), Ignores {
      wait <- Wait
      dbg("body #{wait.wait()}")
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
  fn wait() {
    queue <- Queue[Int]
    queue.take() escape { QueueClosed -> panic("closed") }
  }
}

effect Name {
  fn name() -> String
}

handler Res: Name {
  init { Self }
  fn name() { "res" }
  release {
    dbg("release res")
    tick <- Tick
    dbg("tick #{tick.tick()}")
  }
}

fn main() -> () uses { Async } {
  with Ticks {
    with Res() {
      with Queue[Int](capacity: 1), Ignores {
        wait <- Wait
        dbg("body #{wait.wait()}")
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
  fn wait() {
    queue <- Queue[Int]
    queue.take() escape { QueueClosed -> panic("closed") }
  }
}

effect Go {
  suspend fn go() -> Int
}

handler Slow: Go {
  fn go() {
    with InnerRes() {
      dbg("impl body")
      wait <- Wait
      wait.wait()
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
  with OuterRes() {
    go <- Go
    v = go.go()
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

on_targets!(
    a_release_defect_while_a_defect_unwinds_is_a_note,
    js,
    native,
    wasm
);

fn a_release_defect_while_a_defect_unwinds_is_a_note(target: Target) {
    stalls(
        "release-defect",
        RELEASE_DEFECT,
        "\"release res\"\n",
        "defect: deadlock\nnote: the body waits in `take` of `Queue[Int]`\nnote: the release of handler Res also failed: division by zero\n",
        target,
    );
}

on_targets!(a_release_that_suspends_runs, js, native, wasm);

fn a_release_that_suspends_runs(target: Target) {
    stalls(
        "release-suspends",
        RELEASE_SUSPENDS,
        "\"release res\"\n\"tick 1\"\n",
        "defect: deadlock\nnote: the body waits in `take` of `Queue[Int]`\n",
        target,
    );
}

on_targets!(releases_run_from_the_inside, js, native, wasm);

fn releases_run_from_the_inside(target: Target) {
    stalls(
        "nested-releases",
        NESTED_RELEASES,
        "\"impl body\"\n\"release inner\"\n\"release outer\"\n",
        "defect: deadlock\nnote: the body waits in `take` of `Queue[Int]`\n",
        target,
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
      clock <- Clock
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
    clock2 <- Clock
    clock2.sleep(0)
    dbg("real zero")
  }
}
"#;

on_targets!(clocks_agree_on_virtual_and_real_time, js, native, wasm);

fn clocks_agree_on_virtual_and_real_time(target: Target) {
    let Some(outcome) = run_if_available("clocks", CLOCKS, target) else {
        return;
    };
    assert_eq!(
        outcome,
        (
            0,
            String::new(),
            "0\n250\n250\n255\n255\n\"real zero\"\n".to_owned()
        ),
        "{target}"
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
    clock <- Clock
    clock.sleep(5)
    1
  }
}

handler Retrying: Retry {
  fn go() {
    with clock = Clock {
      clock.sleep(100)
      clock.sleep(50)
      List.map(List.range(0, 3), |i| clock.sleep(10))
      ping <- Ping
      n = ping.ping()
      n
    }
  }
}

fn main() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  (_, end) = State.run(start, || {
    with TestClock {
      with Pinging, Retrying {
        retry <- Retry
        dbg("go #{retry.go()}")
      }
    }
  })
  dbg("end #{end |> Instant.to_unix_milliseconds}")
}
"#;

on_targets!(an_implementation_resumes_more_than_once, js, native, wasm);

fn an_implementation_resumes_more_than_once(target: Target) {
    let Some(outcome) = run_if_available("repeated-suspension", REPEATED_SUSPENSION, target) else {
        return;
    };
    assert_eq!(
        outcome,
        (0, String::new(), "\"go 1\"\n\"end 185\"\n".to_owned()),
        "{target}"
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
    clock <- Clock
    clock.sleep(10)
    1
  }
}

handler Retrying: Retry {
  fn go() {
    with clock = Clock {
      clock.sleep(10)
      clock.sleep(10)
      List.map(List.range(0, 3), |i| clock.sleep(10))
      ping <- Ping
      n = ping.ping()
      n
    }
  }
}

fn main() {
  with SystemClock {
    with Pinging, Retrying {
      retry <- Retry
      dbg("go #{retry.go()}")
    }
  }
}
"#;

on_targets!(
    an_implementation_resumes_more_than_once_on_the_real_clock,
    js,
    native,
    wasm
);

fn an_implementation_resumes_more_than_once_on_the_real_clock(target: Target) {
    let Some(outcome) =
        run_if_available("repeated-suspension-real", REPEATED_SUSPENSION_REAL, target)
    else {
        return;
    };
    assert_eq!(
        outcome,
        (0, String::new(), "\"go 1\"\n".to_owned()),
        "{target}"
    );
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
  with InnerRes() {
    with Ignores {
      wait <- Wait
      wait.wait()
    }
  }
}

handler Going: Outer {
  fn go() {
    clock <- Clock
    clock.sleep(100)
    dbg("woke")
    n = inner()
    n
  }
}

fn main() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  State.run(start, || {
    with TestClock {
      with MainRes() {
        with Going {
          outer <- Outer
          dbg("go #{outer.go()}")
        }
      }
    }
  })
  dbg("not reached")
}
"#;

on_targets!(
    a_sync_suspension_after_a_park_unwinds_from_the_inside,
    js,
    native,
    wasm
);

fn a_sync_suspension_after_a_park_unwinds_from_the_inside(target: Target) {
    stalls(
        "sync-after-park",
        SYNC_AFTER_PARK,
        "\"woke\"\n\"waiting\"\n\"release inner\"\n\"release main\"\n",
        "defect: deadlock\nnote: the body waits in `take` of `d`\n",
        target,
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
    clock <- Clock
    clock.sleep(5)
    dbg("ping waits")
    queue <- Queue[Int]
    queue.take() escape { QueueClosed -> panic("closed") }
  }
}

handler Retrying: Retry {
  fn go() {
    clock <- Clock
    clock.sleep(100)
    dbg("go woke")
    ping <- Ping
    n = ping.ping()
    n
  }
}

fn main() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  State.run(start, || {
    with TestClock {
      with MainRes() {
        with Queue[Int](capacity: 1), Dropping, Retrying {
          retry <- Retry
          dbg("go #{retry.go()}")
        }
      }
    }
  })
  dbg("not reached")
}
"#;

on_targets!(
    a_cascade_after_a_resume_keeps_the_outer_operation,
    js,
    native,
    wasm
);

fn a_cascade_after_a_resume_keeps_the_outer_operation(target: Target) {
    stalls(
        "cascade-after-resume",
        CASCADE_AFTER_RESUME,
        "\"go woke\"\n\"ping waits\"\n\"release main\"\n",
        "defect: deadlock\nnote: the body waits in `take` of `Queue[Int]`\n",
        target,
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
    tick <- Tick
    tick.tick()
    spin(n - 1)
  }
}

effect Retry {
  suspend fn go() -> Int
}

handler Retrying: Retry {
  fn go() {
    clock <- Clock
    clock.sleep(1)
    spin(1998)
    1
  }
}

fn main() -> () uses { Async } {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  (_, end) = State.run(start, || {
    with tasks = Tasks() {
      with TestClock {
        with Ticks, Retrying {
          retry <- Retry
          dbg("go #{retry.go()}")
          spin(2000)
          dbg("after resume")
          clock <- Clock
          clock.sleep(10)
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

on_targets!(
    an_implementation_with_many_calls_keeps_the_caller,
    js,
    native,
    wasm
);

fn an_implementation_with_many_calls_keeps_the_caller(target: Target) {
    let Some(outcome) = run_if_available(
        "calls-inside-implementation",
        CALLS_INSIDE_IMPLEMENTATION,
        target,
    ) else {
        return;
    };
    assert_eq!(
        outcome,
        (
            0,
            String::new(),
            "\"go 1\"\n\"after resume\"\n\"after sleep\"\n\"end 11\"\n".to_owned()
        ),
        "{target}"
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
  with SystemClock, a = Queue[Int](capacity: 1), b = Queue[Int](capacity: 1), tasks = Tasks() {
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

on_targets!(
    the_host_gets_a_turn_while_tasks_wake_each_other,
    js,
    native,
    wasm
);

fn the_host_gets_a_turn_while_tasks_wake_each_other(target: Target) {
    let Some(outcome) = run_if_available("host-turn", HOST_TURN, target) else {
        return;
    };
    assert_eq!(
        outcome,
        (0, String::new(), "\"closed\"\n".to_owned()),
        "{target}"
    );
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
      v = with outer = Tasks() {
        t = outer.start(|| {
          clock <- Clock
          clock.sleep(10)
          5
        })
        with tasks = Tasks() {
          h = tasks.start(|| {
            n = t.join()
            dbg("child got #{n}")
            n
          })
          t.join()
          dbg("body returns")
          1
        }
      }
      dbg("scope #{v}")
    }
  })
}
"#;

on_targets!(
    a_queued_wake_delivers_a_pending_interruption,
    js,
    native,
    wasm
);

fn a_queued_wake_delivers_a_pending_interruption(target: Target) {
    let Some(outcome) =
        run_if_available("wake-before-scope-close", WAKE_BEFORE_SCOPE_CLOSE, target)
    else {
        return;
    };
    assert_eq!(
        outcome,
        (
            0,
            String::new(),
            "\"body returns\"\n\"scope 1\"\n".to_owned()
        ),
        "{target}"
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
        with tasks = Tasks() {
          clock <- Clock
          h = tasks.start(|| {
            n = q.take() escape { QueueClosed -> panic("closed") }
            dbg("child got #{n}")
            clock.sleep(10)
            dbg("not reached")
            n
          })
          clock.sleep(10)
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

on_targets!(
    a_value_given_by_a_queue_is_not_lost_to_an_interruption,
    js,
    native,
    wasm
);

fn a_value_given_by_a_queue_is_not_lost_to_an_interruption(target: Target) {
    let Some(outcome) =
        run_if_available("given-before-scope-close", GIVEN_BEFORE_SCOPE_CLOSE, target)
    else {
        return;
    };
    assert_eq!(
        outcome,
        (
            0,
            String::new(),
            "\"body returns\"\n\"child got 5\"\n\"scope 1\"\n".to_owned()
        ),
        "{target}"
    );
}

/// A call of the host that has completed returns first (`[task.interrupt]`): the group fails after the
/// sleep has ended and before the task that slept goes on, so that task goes on, and unwinds where it
/// next waits. The host has turns while the tasks that do nothing begin, and by then the time of the
/// sleep is over.
const COMPLETED_BEFORE_A_FAILURE: &str = r#"
import Std.Clock.{Clock, SystemClock}
import Std.Duration
import Std.Exit.{Failure, Success, attempt}
import Std.Instant.{Instant}
import Std.Task.{Tasks}

error Boom

## Keeps the thread until `time`.
fn spin(time: Instant) -> () uses { Clock } {
  clock <- Clock
  if clock.now() < time { spin(time) } else { () }
}

fn work() -> () fails Boom uses { Async, Clock, Io } {
  clock <- Clock
  with tasks = Tasks() {
    tasks.start(|| {
      clock.sleep(1)
      dbg("slept")
      clock.sleep(1)
      dbg("not reached")
    })
    tasks.start(|| spin(Instant.add(clock.now(), Duration.milliseconds(Int64.from_int(20)))))
    List.range(0, 5000).each(|_| {
      tasks.start(|| ())
      ()
    })
    tasks.start(|| {
      dbg("fails")
      fail Boom
    })
    clock.sleep(60000)
  }
}

fn main() {
  with SystemClock {
    attempt(work) match {
      Success(_) -> dbg("success")
      Failure(_) -> dbg("failure")
    }
    ()
  }
}
"#;

on_targets!(
    a_completed_host_call_is_not_lost_to_an_interruption,
    js,
    native,
    wasm
);

fn a_completed_host_call_is_not_lost_to_an_interruption(target: Target) {
    let Some(outcome) = run_if_available(
        "completed-before-failure",
        COMPLETED_BEFORE_A_FAILURE,
        target,
    ) else {
        return;
    };
    assert_eq!(
        outcome,
        (
            0,
            String::new(),
            "\"fails\"\n\"slept\"\n\"failure\"\n".to_owned()
        ),
        "{target}"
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
    clock <- Clock
    clock.sleep(100)
    dbg("inner ran")
    1
  }
}

handler CallingOuter: Outer {
  fn outer() {
    clock <- Clock
    clock.sleep(10)
    inner <- Inner
    n = inner.inner()
    dbg("outer after inner")
    n
  }
}

fn main() -> () uses { Async } {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  State.run(start, || {
    with TestClock {
      with CallingOuter, SlowInner {
        with tasks = Tasks() {
          clock <- Clock
          with stop = Tasks() {
            outer <- Outer
            stop.start(|| outer.outer())
            clock.sleep(20)
            clock.sleep(30)
          }
          clock.sleep(200)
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

on_targets!(
    interrupting_a_child_unwinds_nested_implementations,
    js,
    native,
    wasm
);

fn interrupting_a_child_unwinds_nested_implementations(target: Target) {
    let Some(outcome) = run_if_available(
        "nested-implementations-interrupted",
        NESTED_IMPLEMENTATIONS_INTERRUPTED,
        target,
    ) else {
        return;
    };
    assert_eq!(
        outcome,
        (
            0,
            String::new(),
            "\"child interrupted\"\n\"after scope\"\n".to_owned()
        ),
        "{target}"
    );
}
