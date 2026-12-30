//! `Std.Clock.sleep` on the WASI 0.3 target: the real monotonic clock and the TestClock's virtual
//! time (spec 8.7, 8.8). Skipped without `wasmtime`.

use crate::common;

use std::time::{Duration, Instant};

use common::*;

/// Runs a compiled program, returning its outcome and how long the run took.
fn run_timed(name: &str, src: &str) -> (Run, Duration) {
    let bytes = compile_checked(src);
    let start = Instant::now();
    let run = run_bytes(&out_dir(name), &bytes);
    (run, start.elapsed())
}

#[test]
fn system_clock_sleep_waits_on_the_host_clock() {
    let Some(_) = wasmtime() else { return };
    let (run, elapsed) = run_timed(
        "clock-system-sleep",
        r#"
import Std.Clock.{Clock, SystemClock}

fn main() {
  with SystemClock {
    clock <- Clock
    dbg("before")
    clock.sleep(200)
    dbg("after")
  }
}
"#,
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stderr, "\"before\"\n\"after\"\n");
    assert!(
        elapsed >= Duration::from_millis(150),
        "the sleep returned too early after {elapsed:?}"
    );
}

#[test]
fn zero_and_negative_sleeps_do_not_wait() {
    let Some(_) = wasmtime() else { return };
    let (run, elapsed) = run_timed(
        "clock-clamp",
        r#"
import Std.Clock.{Clock, SystemClock}

fn main() {
  with SystemClock {
    clock <- Clock
    clock.sleep(0)
    dbg("zero")
    clock.sleep(-5)
    dbg("negative")
    clock.sleep(0)
    dbg("zero again")
  }
}
"#,
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stderr, "\"zero\"\n\"negative\"\n\"zero again\"\n");
    assert!(
        elapsed < Duration::from_secs(5),
        "zero and negative sleeps waited for {elapsed:?}"
    );
}

#[test]
fn test_clock_advances_virtual_time() {
    let Some(_) = wasmtime() else { return };
    let Some(run) = run(
        "clock-test-clock",
        r#"
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

fn main() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  (_, end) = State.run(start, || {
    with TestClock {
      clock <- Clock
      dbg(Instant.to_unix_milliseconds(clock.now()))
      clock.sleep(1000)
      dbg(Instant.to_unix_milliseconds(clock.now()))
      clock.sleep(-5)
      dbg(Instant.to_unix_milliseconds(clock.now()))
      clock.sleep(0)
      dbg(Instant.to_unix_milliseconds(clock.now()))
      clock.sleep(2147483647)
      dbg(Instant.to_unix_milliseconds(clock.now()))
    }
  })
  dbg(Instant.to_unix_milliseconds(end))
}
"#,
    ) else {
        return;
    };
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stderr, "0\n1000\n1000\n1000\n2147484647\n2147484647\n");
}

#[test]
fn several_fibers_sleep_in_the_order_of_their_wake_times() {
    // Two fibers sleep for different times in the same TestClock. When nothing can go on, the
    // earliest sleeper wakes first (spec 8.8); the later one wakes after it, and the virtual time
    // ends at the later wake time. The observable lines are the order and the times, not the
    // handler's update at call time (an open question in the handoff).
    let Some(_) = wasmtime() else { return };
    let Some(run) = run(
        "clock-many-sleepers",
        r##"
import Std.Task.{Task, Tasks}
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

fn sleeper(label: String, ms: Int) -> () uses { Clock, Io } {
  clock <- Clock
  clock.sleep(ms)
  dbg("#{label} #{Instant.to_unix_milliseconds(clock.now())}")
  ()
}

fn main() -> () uses { Async } {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  (_, end) = State.run(start, || {
    with TestClock {
      with tasks = Tasks() {
        a = tasks.start(|| sleeper("a", 100))
        b = tasks.start(|| sleeper("b", 50))
        a.join()
        b.join()
        ()
      }
    }
  })
  dbg("end #{Instant.to_unix_milliseconds(end)}")
  ()
}
"##,
    ) else {
        return;
    };
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stderr, "\"b 50\"\n\"a 100\"\n\"end 100\"\n");
}

#[test]
fn a_sleep_inside_an_operation_implementation_resumes_outwards() {
    let Some(_) = wasmtime() else { return };
    let Some(run) = run(
        "clock-nested",
        r#"
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

effect Outer {
  suspend fn go() -> Int
}

handler OuterHandler: Outer {
  fn go() {
    clock <- Clock
    clock.sleep(100)
    7
  }
}

fn main() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  (_, end) = State.run(start, || {
    with TestClock {
      with OuterHandler {
        outer <- Outer
        dbg("go #{outer.go()}")
      }
      clock <- Clock
      dbg("now #{Instant.to_unix_milliseconds(clock.now())}")
    }
  })
  dbg("end #{Instant.to_unix_milliseconds(end)}")
}
"#,
    ) else {
        return;
    };
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stderr, "\"go 7\"\n\"now 100\"\n\"end 100\"\n");
}

#[test]
fn an_implementation_that_suspends_twice_resumes() {
    // An operation implementation may suspend again after a resume (spec 14.5 item 3): the same
    // handler sleeps twice, sleeps in a `List.map` repetition and sleeps before calling another
    // `suspend fn` operation. Each resume must find its caller, so the run ends normally rather
    // than unwinding as `interrupted`. The virtual time is 100 + 50 + 3 * 10 + 5 = 185.
    let Some(_) = wasmtime() else { return };
    let Some(run) = run(
        "clock-resuspend",
        r#"
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

effect Retry {
  suspend fn go() -> Int
}
effect Ping {
  suspend fn ping() -> Int
}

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
  dbg("end #{Instant.to_unix_milliseconds(end)}")
}
"#,
    ) else {
        return;
    };
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stderr, "\"go 1\"\n\"end 185\"\n");
}

#[test]
fn a_wait_after_a_sleep_is_exhausted() {
    // The handler sleeps, then waits for a Queue(capacity: 1) that nothing completes, so the
    // with of the queue is exhausted (`[task.exhaustion]`).
    let Some(_) = wasmtime() else { return };
    let Some(run) = run(
        "clock-interrupted",
        r#"
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}
import Std.Queue.{Queue, QueueClosed}

effect Outer {
  suspend fn go() -> Int
}

handler Ignoring: Outer {
  fn go() {
    clock <- Clock
    clock.sleep(10)
    dbg("waiting")
    queue <- Queue[Int]
    queue.take() escape { QueueClosed -> panic("closed") }
  }
}

fn main() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  State.run(start, || {
    with TestClock {
      with Queue[Int](capacity: 1), Ignoring {
        outer <- Outer
        dbg("go #{outer.go()}")
      }
    }
  })
  dbg("not reached")
}
"#,
    ) else {
        return;
    };
    assert_eq!(run.code, 101, "{}", run.stderr);
    assert_eq!(
        run.stderr,
        "\"waiting\"\ndefect: deadlock\nnote: the body waits in `take` of `Queue[Int]`\n"
    );
}
