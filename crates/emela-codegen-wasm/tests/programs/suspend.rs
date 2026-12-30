//! Suspending programs: in-place resumes, the values `resume` carries, a dropped continuation
//! and a second resume (spec 8.4, 8.7, 14.5). Skipped without `wasmtime`.
//!
//! The only host that resumes a continuation later is `Std.Clock.sleep` (see `tests/wasi/clock.rs`). A
//! continuation that nothing can resume is unwound by an exhaustion, which runs its `with` releases.

use crate::common;

use common::*;
use emela_codegen_wasm::WasmErrorKind;

/// Runs `src`, expecting exit code `code`.
fn run_code(name: &str, src: &str, code: i32) -> Option<Run> {
    let run = run(name, src)?;
    assert_eq!(run.code, code, "{name}: {}", run.stderr);
    Some(run)
}

#[test]
fn in_place_resume_continues_the_caller() {
    // A handler that resumes in place: the caller does not suspend, and the value continues
    // through a recursive suspending function (if, calls, suspension edges).
    let Some(run) = run_code(
        "suspend-inline",
        r#"
effect Tick {
  suspend fn tick() -> Int
}

handler Ticks: Tick {
  fn tick() {
    3
  }
}

fn total(n: Int) -> Int uses { Tick } {
  if n == 0 { 0 } else {
    tick <- Tick
    x = tick.tick()
    x + total(n - 1)
  }
}

fn main() -> () uses { Async } {
  with Ticks {
    dbg(total(4))
    ()
  }
}
"#,
        0,
    ) else {
        return;
    };
    assert_eq!(run.stderr, "12\n");
}

#[test]
fn resumes_carry_every_representation() {
    // The resume closure has one entry per representation of the operation's result.
    let Some(run) = run_code(
        "suspend-values",
        r#"
effect Values {
  suspend fn int() -> Int
  suspend fn long() -> Int64
  suspend fn float() -> Float
  suspend fn text() -> String
  suspend fn unit() -> ()
}

handler Resumes: Values {
  fn int() { 41 }
  fn long() { Int64.from_int(42) }
  fn float() { 1.5 }
  fn text() { "ok" }
  fn unit() { () }
}

fn main() -> () uses { Async } {
  with Resumes {
    values <- Values
    dbg(values.int())
    dbg(values.long())
    dbg(values.float())
    dbg(values.text())
    values.unit()
    dbg("done")
    ()
  }
}
"#,
        0,
    ) else {
        return;
    };
    assert_eq!(run.stderr, "41\n42\n1.5\n\"ok\"\n\"done\"\n");
}

#[test]
fn a_dropped_continuation_in_a_non_suspending_function_is_exhausted() {
    // Nothing can resume it (spec 8.7): the with of the queue is exhausted at once, and the handler
    // releases run (spec 14.5).
    let Some(run) = run_code(
        "suspend-dropped",
        r#"
import Std.Queue.{Queue, QueueClosed}

effect Wait {
  suspend fn wait() -> Int
}

handler Ignores: Wait {
  fn wait() {
    dbg("waiting")
    with d = Queue[Int](capacity: 1) { d.take() escape { QueueClosed -> panic("closed") } }
  }
}

handler Now: Wait {
  fn wait() { 7 }
}

effect Name {
  fn name() -> String
}

handler Res(label: String): Name {
  init { Self(label: "res") }
  fn name() { self.label }
  release { dbg("release #{self.label}") }
}

fn waits() -> Int uses { Wait, Name, Io } {
  wait <- Wait
  n = wait.wait()
  dbg("after wait #{n}")
  n
}

fn main() {
  with Now, Res() {
    dbg("now #{waits()}")
  }
  with Res() {
    with Ignores {
      dbg("never #{waits()}")
    }
  }
}
"#,
        101,
    ) else {
        return;
    };
    assert_eq!(
        run.stderr,
        "\"after wait 7\"\n\"now 7\"\n\"release res\"\n\"waiting\"\n\"release res\"\n\
         defect: deadlock\nnote: the body waits in `take` of `d`\n"
    );
}

#[test]
fn a_dropped_continuation_in_a_suspending_main_is_exhausted() {
    // The main continuation suspends and nothing can go on: the defect of the with that made the queue
    // unwinds it, from the inside (its releases run).
    let Some(run) = run_code(
        "suspend-stall",
        r#"
import Std.Queue.{Queue, QueueClosed}

effect Wait {
  suspend fn wait() -> Int
}

handler Ignores: Wait {
  fn wait() {
    dbg("waiting")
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
  release { dbg("release res") }
}

fn main() -> () uses { Async } {
  with Res() {
    with Queue[Int](capacity: 1), Ignores {
      wait <- Wait
      dbg("never #{wait.wait()}")
    }
    dbg("after with")
  }
  dbg("done")
  ()
}
"#,
        101,
    ) else {
        return;
    };
    assert_eq!(
        run.stderr,
        "\"waiting\"\n\"release res\"\ndefect: deadlock\nnote: the body waits in `take` of `Queue[Int]`\n"
    );
}

#[test]
fn cause_to_string_shows_the_name_of_an_error_without_show() {
    // `Cause.to_string` uses the display of an error reaching main ([dyn.error],
    // `[api.std.cause]`): the name only when the error's type does not satisfy Show, and the
    // inspect display when it does.
    let Some(run) = run_code(
        "cause-name",
        r#"
import Std.Exit.{Exit, Success, Failure}
import Std.Cause.{Cause}

error Nope
error Retry(after: fn() -> Int)
error Shown(why: String) derive Show

fn show_cause[A, E](e: Exit[A, E]) {
  e match {
    Success(_) -> dbg("success")
    Failure(c) -> dbg(Cause.to_string(c))
  }
}

fn main() {
  show_cause(Exit.attempt(|| fail Nope))
  show_cause(Exit.attempt(|| fail Retry(after: || 1)))
  show_cause(Exit.attempt(|| fail Shown(why: "no")))
}
"#,
        0,
    ) else {
        return;
    };
    assert_eq!(
        run.stderr,
        "\"error: Nope\"\n\"error: Retry\"\n\"error: Shown(why: \\\"no\\\")\"\n"
    );
}

#[test]
fn a_waiting_operation_inside_a_waiting_implementation_is_unwound() {
    // Each implementation waits on the next operation and the innermost wait never ends. Every
    // implementation's continuation is unwound, from the inside (spec 14.2, 14.5).
    let Some(run) = run_code(
        "suspend-nested-waits",
        r#"
import Std.Queue.{Queue, QueueClosed}

effect Inner {
  suspend fn inner() -> Int
}

handler Stuck: Inner {
  fn inner() {
    dbg("inner waits")
    queue <- Queue[Int]
    queue.take() escape { QueueClosed -> panic("closed") }
  }
}

effect Middle {
  suspend fn middle() -> Int
}

handler Middles: Middle {
  fn middle() {
    with ResMiddle() {
      inner <- Inner
      inner.inner()
    }
  }
}

effect Outer {
  suspend fn outer() -> Int
}

handler Outers: Outer {
  fn outer() {
    with ResOuter() {
      middle <- Middle
      middle.middle()
    }
  }
}

effect Name {
  fn name() -> String
}

handler ResMiddle: Name {
  init { Self }
  fn name() { "middle" }
  release { dbg("release middle") }
}

handler ResOuter: Name {
  init { Self }
  fn name() { "outer" }
  release { dbg("release outer") }
}

fn main() -> () uses { Async } {
  with Queue[Int](capacity: 1), Stuck, Middles, Outers {
    outer <- Outer
    dbg(outer.outer())
    ()
  }
}
"#,
        101,
    ) else {
        return;
    };
    assert_eq!(
        run.stderr,
        "\"inner waits\"\n\"release middle\"\n\"release outer\"\ndefect: deadlock\nnote: the body waits in `take` of `Queue[Int]`\n"
    );
}

#[test]
fn a_defect_in_an_unwound_implementation_is_noted() {
    // The implementation's continuation is unwound before the caller's, and its release's defect
    // is a note of the exhaustion that unwinds them (spec 14.4).
    let Some(run) = run_code(
        "suspend-impl-release-defect",
        r#"
import Std.Queue.{Queue, QueueClosed}

effect Wait {
  suspend fn wait() -> Int
}

handler Stuck: Wait {
  fn wait() {
    dbg("waits")
    queue <- Queue[Int]
    queue.take() escape { QueueClosed -> panic("closed") }
  }
}

effect Outer {
  suspend fn outer() -> Int
}

handler Outers: Outer {
  fn outer() {
    with Boom() {
      wait <- Wait
      wait.wait()
    }
  }
}

effect Name {
  fn name() -> String
}

handler Boom: Name {
  init { Self }
  fn name() { "boom" }
  release {
    dbg("release boom")
    panic("release boom")
  }
}

fn main() -> () uses { Async } {
  with Queue[Int](capacity: 1), Stuck, Outers {
    outer <- Outer
    dbg(outer.outer())
    ()
  }
}
"#,
        101,
    ) else {
        return;
    };
    assert_eq!(
        run.stderr,
        "\"waits\"\n\"release boom\"\ndefect: deadlock\n\
         note: the body waits in `take` of `Queue[Int]`\n\
         note: the release of handler Boom also failed: release boom\n"
    );
}

#[test]
fn a_test_that_nothing_can_continue_is_reported() {
    // A test that waits for what nothing gives: the runner's protocol reports the defect (spec 13.4,
    // 14.5), and the next test runs.
    let Some(_) = wasmtime() else { return };
    let src = r#"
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

@test
fn waiting_one() -> () uses { Async, Io } {
  with Queue[Int](capacity: 1), Ignores {
    wait <- Wait
    dbg(wait.wait())
    ()
  }
}

@test
fn passes_after() {
  assert 1 + 1 == 2
}
"#;
    let bytes = to_wasm_tests(src, &["waiting_one", "passes_after"])
        .unwrap_or_else(|e| panic!("WASM compilation failed: {e:#?}"));
    wasmparser::validate(&bytes).unwrap_or_else(|e| panic!("the module is not valid: {e}"));
    let run = run_bytes(&out_dir("suspend-test-protocol"), &bytes);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout.contains(
            "\x1eemela-test {\"event\":\"result\",\"name\":\"waiting_one\",\
             \"outcome\":\"defect\",\"message\":\"deadlock\\nnote: the body waits in \
             `take` of `Queue[Int]`\"}"
        ),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains(
            "\x1eemela-test {\"event\":\"result\",\"name\":\"passes_after\",\
             \"outcome\":\"ok\"}"
        ),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("\x1eemela-test {\"event\":\"done\"}"),
        "{}",
        run.stdout
    );
}

/// A suspending function with `points` suspension points, optionally inside a `with` whose release
/// prints (the shape that copies a cleanup into every defect landing). Returns the source and the
/// value it prints.
fn many_points(points: usize, with_release: bool) -> (String, i32) {
    assert!(points > 0);
    let body: String = (0..points)
        .map(|i| format!("  v{i} = tick.tick() + {i}\n"))
        .collect();
    let last = points - 1;
    let name = if with_release {
        r#"
effect Name {
  fn name() -> String
}

handler Res: Name {
  init { Self }
  fn name() { "res" }
  release { dbg("release res") }
}
"#
    } else {
        ""
    };
    let work = if with_release {
        format!("  with Res() {{\n{body}    v{last}\n  }}")
    } else {
        format!("{body}  v{last}")
    };
    // The last binding is `tick() + (points - 1)`, and every `tick` resumes with 1.
    let total = points as i32;
    let src = format!(
        r#"effect Tick {{
  suspend fn tick() -> Int
}}

handler Ticks: Tick {{
  fn tick() {{ 1 }}
}}
{name}
fn work() -> Int uses {{ Tick, Io }} {{
  tick <- Tick
{work}
}}

fn main() {{
  with Ticks {{
    dbg(work())
  }}
}}
"#
    );
    (src, total)
}

#[test]
fn many_suspension_points_run() {
    // A defect landing runs in place and a suspension point needs no state, so 300 points do not
    // make a deeply nested dispatch that an engine takes seconds to compile.
    let (src, total) = many_points(300, true);
    let Some(run) = run("suspend-many", &src) else {
        return;
    };
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stderr.contains(&format!("{total}\n")), "{}", run.stderr);
    assert!(run.stderr.contains("\"release res\""), "{}", run.stderr);
}

/// Runs `f` on a thread with a 16 MiB stack.
///
/// The 1,000+ binding stress tests below recurse deeply through lowering and codegen in debug
/// builds, which overflows Windows's default 1 MiB main-thread stack.
fn with_large_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(f)
        .expect("spawn test thread")
        .join()
        .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
}

#[test]
fn a_thousand_suspension_points_compile() {
    // Compilation only: running it would spend the test budget in the engine's compiler.
    with_large_stack(|| {
        let (src, _) = many_points(1000, false);
        let bytes = to_wasm(&src).unwrap_or_else(|e| panic!("WASM compilation failed: {e:#?}"));
        wasmparser::validate(&bytes).unwrap_or_else(|e| panic!("the module is not valid: {e}"));
    });
}

#[test]
fn a_huge_state_machine_is_diagnosed() {
    // One block per state makes the engine's compile time and memory grow sharply, so a machine
    // past the limit is refused with a diagnostic instead of exhausting the compiler.
    with_large_stack(|| {
        let (src, _) = many_points(1100, false);
        let errors = to_wasm(&src).expect_err("a machine past the state limit must be refused");
        assert!(
            errors
                .iter()
                .any(|error| error.kind == WasmErrorKind::Unsupported
                    && error.message.contains("states")
                    && error.message.contains("limit")),
            "{errors:#?}"
        );
    });
}
