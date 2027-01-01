//! Concurrency (spec chapter 11) through the `emela run` and `emela test` paths. Runs source
//! through lowering, codegen-js and node, checking the behavior of the chapter 11 examples
//! (spec 11.2, 11.3, 11.5, 11.7, 11.8). When cc starts, every program also runs on the native target
//! (the runtime with its leak check), and when wasmtime starts on the WASM target, and must give the same
//! result (spec chapter 16).
//!
//! Each check is a test per target, declared with [`on_targets`]: `::js`, `::native` and `::wasm`.
//! The run on Bun in `.github/workflows/ci-rust.yml` leaves out `runtime::task::.*::(native|wasm)$`,
//! which start no JS host.
//!
//! Time advances with SystemClock's real timers. Wait times differ widely, and only the order of
//! events is checked.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::wasm_common::have_wasmtime;

use emela_driver::{
    CoreC, CoreJs, CoreWasm, Input, Lower, LowerTests, MemoryFiles, Output, RunOptions, RunOutput,
    Target, TestOptions, TestOutcome, cc_command, run, test,
};

/// A per-test output directory. Leftovers from earlier runs are removed.
fn out_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("emela-driver-task-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The C backend with the runtime's leak check, or `None` (with a message) without cc.
fn c_backend() -> Option<CoreC> {
    let (cc, mut flags) = cc_command();
    let ok = Command::new(&cc)
        .args(&flags)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("skipping C: cannot start the C compiler `{}`", cc.display());
        return None;
    }
    flags.push("-DEMELA_LEAK_CHECK".to_owned());
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    Some(crate::c_common::with_cached_runtime(&cc, &flags))
}

/// The program that runs the output of `target`.
fn host_program(target: Target) -> PathBuf {
    match target {
        Target::Wasm => emela_driver::wasmtime_program(),
        Target::Js | Target::Native => emela_driver::js_host_program(),
    }
}

/// Runs main with `emela run` on `target`, or returns `None` when the target's tool cannot start.
/// Returns (exit code, stdout, stderr).
fn run_main(name: &str, main: &str, target: Target) -> Option<(i32, String, String)> {
    let backend = match target {
        Target::Native => Some(c_backend()?),
        Target::Wasm if !have_wasmtime() => return None,
        Target::Js | Target::Wasm => None,
    };
    Some(run_main_on(name, main, target, backend))
}

fn run_main_on(
    name: &str,
    main: &str,
    target: Target,
    backend: Option<CoreC>,
) -> (i32, String, String) {
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", main)];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let options = RunOptions {
        out_dir: out_dir(&format!("{name}-{target}")),
        js_host: host_program(target),
        args: Vec::new(),
        output: Output::Capture,
    };
    let mut frontend = Lower::default().with_target(target);
    let (analysis, output) = match target {
        Target::Js => run(&fs, &input, &mut frontend, &mut CoreJs, &options, |_, _| {}),
        Target::Native => run(
            &fs,
            &input,
            &mut frontend,
            &mut backend.expect("checked by the caller"),
            &options,
            |_, _| {},
        ),
        Target::Wasm => {
            let mut backend = CoreWasm::default();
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
    assert!(
        crate::only_deprecations(&analysis),
        "{target}: {:?}",
        analysis.diagnostics
    );
    let RunOutput {
        code,
        stdout,
        stderr,
        ..
    } = output.unwrap();
    (
        code,
        String::from_utf8(stdout).unwrap(),
        String::from_utf8(stderr).unwrap(),
    )
}

/// Runs with `emela test` on `target`, or returns `None` when the target's tool cannot start.
/// Returns (name, outcome) per test.
fn run_tests(name: &str, main: &str, target: Target) -> Option<Vec<(String, TestOutcome)>> {
    let backend = match target {
        Target::Native => Some(c_backend()?),
        Target::Wasm if !have_wasmtime() => return None,
        Target::Js | Target::Wasm => None,
    };
    Some(run_tests_on(name, main, target, backend))
}

fn run_tests_on(
    name: &str,
    main: &str,
    target: Target,
    backend: Option<CoreC>,
) -> Vec<(String, TestOutcome)> {
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", main)];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let options = TestOptions {
        out_dir: out_dir(&format!("{name}-{target}")),
        js_host: host_program(target),
        filter: None,
        output: Output::Capture,
        reporter: emela_driver::Reporter::Plain,
        color: false,
    };
    let mut out = Vec::new();
    let mut frontend = LowerTests::default().with_target(target);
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
            &mut backend.expect("checked by the caller"),
            &options,
            |_| {},
            &mut out,
        ),
        Target::Wasm => test(
            &fs,
            &input,
            &mut frontend,
            &mut CoreWasm::default(),
            &options,
            |_| {},
            &mut out,
        ),
    };
    let _ = std::fs::remove_dir_all(&options.out_dir);
    assert!(
        crate::only_deprecations(&analysis),
        "{target}: {:?}",
        analysis.diagnostics
    );
    report
        .unwrap()
        .results
        .iter()
        .map(|r| (r.name.clone(), r.outcome.clone()))
        .collect()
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
                        other => panic!("unknown target {other}"),
                    };
                    super::$check(target);
                }
            )+
        }
    };
}

/// Declarations shared by every example. `fetch(n, ms)` waits ms, prints `fetched n` and returns
/// `n * 10`. `Res` is a handler that prints on init and release.
const PRELUDE: &str = r##"import Std.Console.{Console, SystemConsole}
import Std.Clock.{Clock, SystemClock}
import Std.Task.{Task, Tasks}
import Std.Exit.{Exit, Success, Failure}
import Std.Cause.{Cause, CauseKind, Fail, Die}
import Std.Queue.{Queue, QueueClosed}

error Boom

effect Name {
  fn name() -> String
}

handler Outer: Name {
  fn name() { "outer" }
}

handler Inner: Name {
  fn name() { "inner" }
}

handler Res: Name {
  init {
    console <- Console
    console.print_line("init res")
    Self
  }
  fn name() { "res" }
  release {
    console <- Console
    console.print_line("release res")
  }
}

fn say(text: String) -> () uses { Console } {
  console <- Console
  console.print_line(text)
}

fn fetch(n: Int, ms: Int) -> Int uses { Clock, Console } {
  clock <- Clock
  clock.sleep(ms)
  say("fetched #{n}")
  n * 10
}

## `first` ends before `last` with the same `turn`.
fn first(turn: use Queue[()], n: Int) -> Int uses { Clock, Console } {
  r = fetch(n, 1)
  turn.try_offer(())
  r
}

fn last(turn: use Queue[()], n: Int) -> Int uses { Clock, Console } {
  turn.take() escape { QueueClosed -> () }
  fetch(n, 1)
}

fn boom() -> Int fails Boom { fail Boom }

fn kind_name(k: CauseKind) -> String {
  k match {
    Fail -> "Fail"
    Die -> "Die"
  }
}

fn show[A, E](e: Exit[A, E]) -> String {
  e match {
    Success(_) -> "Success"
    Failure(c) -> "#{kind_name(Cause.kind(c))} #{Cause.to_string(c)}"
  }
}
"##;

fn source(main: &str) -> String {
    format!("{PRELUDE}\n{main}")
}

on_targets!(children_run_concurrently_and_are_joined, js, native, wasm);
fn children_run_concurrently_and_are_joined(target: Target) {
    // `[task.group]`: tasks wait concurrently and their values are received with join.
    let Some((code, out, err)) = run_main(
        "scope",
        &source(
            r##"
fn main() {
  with SystemConsole, SystemClock {
    total = with turn = Queue(capacity: 1), s = Tasks() {
      a = s.start(|| last(turn, 1))
      b = s.start(|| first(turn, 2))
      a.join() + b.join()
    }
    say("total #{total}")
  }
}
"##,
        ),
        target,
    ) else {
        return;
    };
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, "fetched 2\nfetched 1\ntotal 30\n", "")
    );
}

on_targets!(combinators, js, native, wasm);
fn combinators(target: Target) {
    // spec 11.3: all, race, both, map, timeout. Results keep the original order; race takes the
    // first to finish.
    let Some((code, out, err)) = run_main(
        "combinators",
        &source(
            r##"
fn main() {
  with SystemConsole, SystemClock {
    xs = with turn = Queue(capacity: 1) {
      Task.all([|| last(turn, 1), || first(turn, 2)])
    }
    say("all #{xs}")
    w = Task.race([|| fetch(3, 60000), || fetch(4, 10)])
    say("race #{w}")
    (p, q) = Task.both(|| fetch(5, 10), || "x")
    say("both #{p} #{q}")
    # Each waits for the one after it.
    ys = with two = Queue(capacity: 1), three = Queue(capacity: 1) {
      Task.map([1, 2, 3], |i| i match {
        1 -> last(two, 1)
        2 -> {
          r = last(three, 2)
          two.try_offer(())
          r
        }
        _ -> first(three, 3)
      })
    }
    say("map #{ys}")
    t = Task.timeout(60000, || fetch(6, 10))
    u = Task.timeout(10, || fetch(7, 60000))
    say("timeout #{t} #{u}")
    r = Task.race([|| boom(), || fetch(8, 1000)]) escape { Boom -> -1 }
    say("race failed #{r}")
  }
}
"##,
        ),
        target,
    ) else {
        return;
    };
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (
            0,
            "fetched 2\nfetched 1\nall [10, 20]\nfetched 4\nrace 40\nfetched 5\nboth 50 x\n\
             fetched 3\nfetched 2\nfetched 1\nmap [10, 20, 30]\nfetched 6\n\
             timeout Some(60) None\nrace failed -1\n",
            ""
        )
    );
}

on_targets!(tasks_get_the_handlers_outside_their_group, js, native, wasm);
fn tasks_get_the_handlers_outside_their_group(target: Target) {
    // `[task.group]`: a task uses the handlers in effect outside the with of its group. A `with`
    // inside the body of the group does not reach tasks, even through a closure created inside that `with`
    // (`[effect.with]`: the side that calls a closure provides its R).
    let Some((code, out, err)) = run_main(
        "handlers",
        &source(
            r##"
fn main() {
  with SystemConsole, Outer {
    with tasks = Tasks() {
      name <- Name
      outside = || say(name.name())
      with Inner {
        a = tasks.start(outside)
        b = tasks.start(|| say(name.name()))
        say("body #{name.name()}")
        a.join()
        b.join()
      }
    }
  }
}
"##,
        ),
        target,
    ) else {
        return;
    };
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, "body inner\nouter\nouter\n", "")
    );
}

on_targets!(
    items_are_initialized_after_the_items_they_depend_on,
    js,
    native,
    wasm
);
fn items_are_initialized_after_the_items_they_depend_on(target: Target) {
    // `[effect.with]`, `[dyn.with]` (issue #1157): an item is initialized after the item of the
    // same with that meets its requirement, also when the type arguments of the provider are
    // inferred (`Holds(v: 41)`, and `Tasks` with the sets of its tasks, wider than what
    // `GroupStarter` requires), and after a named item whose capability is in the
    // type arguments of `Task.Background`, so that the background tasks end before that item is
    // released.
    let Some((code, out, err)) = run_main(
        "item-dependencies",
        &source(
            r##"
effect Box[T] {
  fn get() -> T
}

handler Holds[T](v: T): Box[T] {
  init(v: T) { Self(v: v) }
  fn get() { self.v }
}

effect Reader {
  fn read() -> Int
}

handler UsesBox: Reader {
  fn read() {
    b <- Box[Int]
    b.get()
  }
}

effect Starter {
  fn kick() -> ()
}

handler GroupStarter: Starter {
  fn kick() {
    tasks <- Tasks
    _ = tasks.start(|| say("kicked"))
    ()
  }
}

effect Db {
  fn read() -> String
}

handler RealDb: Db {
  fn read() { "data" }
  release { say("release RealDb") }
}

effect Source {
  fn get() -> String
}

handler UsesDb: Source {
  fn get() {
    db <- Db
    db.read()
  }
  release { say("release UsesDb") }
}

fn report(cause: Cause[Boom]) -> () uses { Console } {
  say(Cause.to_string(cause))
}

fn main() {
  with SystemConsole, SystemClock {
    with UsesBox, Holds(v: 41) {
      r <- Reader
      say("read #{r.read()}")
    }
    clock <- Clock
    with GroupStarter, Tasks() {
      s <- Starter
      s.kick()
      tasks <- Tasks
      _ = tasks.start(|| clock.sleep(1))
      clock.sleep(10)
    }
    with h = UsesDb(), bg = Task.Background(on_failure: report), RealDb() {
      bg.start(|| {
        clock.sleep(10)
        say("task reads #{h.get()}")
      })
      say("body ends")
    }
  }
}
"##,
        ),
        target,
    ) else {
        return;
    };
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (
            0,
            "read 41\nkicked\nbody ends\ntask reads data\nrelease UsesDb\nrelease RealDb\n",
            ""
        )
    );
}

on_targets!(tasks_open_groups_of_their_own, js, native, wasm);
fn tasks_open_groups_of_their_own(target: Target) {
    // `[task.group]`: a task that needs more tasks opens a group of its own, and one of an inner
    // group starts tasks of the outer one. An error of a task reaches the group it was started in,
    // and through the task that opened it the group around.
    let Some((code, out, err)) = run_main(
        "own_groups",
        &source(
            r##"
fn main() {
  with SystemConsole, SystemClock {
    with tasks = Tasks() {
      a = tasks.start(|| {
        with own = Tasks() {
          b = own.start(|| fetch(2, 10))
          say("child")
          b.join()
        }
      })
      say("joined #{a.join()}")
    }
    r = with turn = Queue(capacity: 1), outer = Tasks() {
      late = outer.start(|| last(turn, 9))
      inner = with tasks = Tasks() {
        tasks.start(|| {
          outer.start(|| first(turn, 3))
          with own = Tasks() { own.start(|| boom()).join() }
        })
        clock <- Clock
        clock.sleep(1000)
        0
      } escape { Boom -> -1 }
      say("inner #{inner}")
      late.join()
    }
    say("outer #{r}")
  }
}
"##,
        ),
        target,
    ) else {
        return;
    };
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (
            0,
            "child\nfetched 2\njoined 20\ninner -1\nfetched 3\nfetched 9\nouter 90\n",
            ""
        )
    );
}

on_targets!(a_failing_task_interrupts_its_siblings, js, native, wasm);
fn a_failing_task_interrupts_its_siblings(target: Target) {
    // `[task.group]`, `[task.interrupt]`: a task's failure interrupts its siblings and the body,
    // runs releases, then becomes the failure of the with. Remaining tasks are interrupted even
    // when the body returns a value.
    let Some((code, out, err)) = run_main(
        "child-fails",
        &source(
            r##"
fn main() {
  with SystemConsole, SystemClock {
    clock <- Clock
    r = with tasks = Tasks() {
      tasks.start(|| with Res() { clock.sleep(1000) })
      tasks.start(|| {
        clock.sleep(10)
        boom()
      })
      clock.sleep(1000)
      say("not reached")
      1
    } escape { Boom -> -1 }
    say("group #{r}")
    v = with tasks = Tasks() {
      tasks.start(|| with Res() { clock.sleep(1000) })
      clock.sleep(10)
      2
    }
    say("value #{v}")
  }
}
"##,
        ),
        target,
    ) else {
        return;
    };
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (
            0,
            "init res\nrelease res\ngroup -1\ninit res\nrelease res\nvalue 2\n",
            ""
        )
    );
}

on_targets!(later_failures_are_notes, js, native, wasm);
fn later_failures_are_notes(target: Target) {
    // `[task.group]`: if two or more tasks fail, the first failure is the result and later ones
    // become notes.
    let Some((code, out, err)) = run_main(
        "notes",
        &source(
            r##"
fn main() {
  with SystemConsole, SystemClock {
    with tasks = Tasks() {
      clock <- Clock
      tasks.start(|| {
        clock.sleep(10)
        panic("first")
      })
      tasks.start(|| {
        with Res() {
          clock.sleep(1000)
        }
      })
      clock.sleep(1000)
    }
  }
}
"##,
        )
        .replace(
            "release {\n    console <- Console\n    console.print_line(\"release res\")\n  }",
            "release { panic(\"second\") }",
        ),
        target,
    ) else {
        return;
    };
    assert_eq!((code, out.as_str()), (101, "init res\n"), "{err}");
    assert!(err.contains("first"), "{err}");
    assert!(
        err.contains("note: another task also failed: defect: second"),
        "{err}"
    );
}

on_targets!(notes_stay_with_their_failure, js, native, wasm);
fn notes_stay_with_their_failure(target: Target) {
    // `[task.group]`, `[dyn.inside]`: a note is shown with the failure it was added to. The program
    // may fail with the same error value again, and may keep a cause and raise it more than once
    // (`Cause.raise`, a generator that has ended). Everything is shown at the end, so a note that
    // reached another failure would be seen.
    let Some((code, out, err)) = run_main(
        "notes-of-each",
        r##"
import Std.Cause
import Std.Exit
import Std.Exit.{Exit, Failure, Success}
import Std.Generator.{Generator}
import Std.Queue.{Queue, QueueClosed}
import Std.Task.{Tasks}

error Boom(id: Int, tags: List[String]) derive Show

error Plain derive Show

effect Mark {
  fn mark() -> ()
}

handler Bad(text: String): Mark {
  init(text: String) { Self(text:) }
  fn mark() { () }
  release { panic(self.text) }
}

fn show[A, E](name: String, exit: Exit[A, E]) -> () {
  text = exit match {
    Success(_)     -> "Success"
    Failure(cause) -> Cause.to_string(cause)
  }
  dbg("#{name}: #{text}")
  ()
}

fn again[A, E](exit: Exit[A, E]) -> A fails E {
  exit match {
    Success(value) -> value
    Failure(cause) -> Cause.raise(cause)
  }
}

## `run` fails, and then its sibling with the defect `text`.
fn noted[A, E](text: String, run: fn() -> A fails E) -> Exit[A, E] {
  with never = Queue[Int](capacity: 1) {
    Exit.attempt(|| {
      with tasks = Tasks() {
        tasks.start(|| with Bad(text) { never.take() escape { QueueClosed -> 0 } })
        tasks.start(run).join()
      }
    })
  }
}

fn main() {
  boom = Boom(id: 1, tags: ["t"])
  a = noted("one", || fail boom)
  b = Exit.attempt(|| fail boom)
  c = noted("two", || fail boom)
  d = noted("three", || again(a))
  e = noted("four", || again(b))
  f = noted("five", || fail Plain)
  g = noted("six", || again(f))
  h = Exit.attempt(|| panic("first"))
  i = Exit.attempt(|| with Bad("seven") { again(h) })
  j = Exit.attempt(|| with Bad("eight") { again(i) })
  with died = Generator[Int, (), (), {}, {}](|_, _| panic("body")) {
    show("died, noted", Exit.attempt(|| with Bad("nine") { died.next(()) }))
    show("died", Exit.attempt(|| died.next(())))
  }
  with failed = Generator[Int, (), (), Boom, {}](|_, _| fail boom) {
    show("failed, noted", noted("ten", || failed.next(())))
    show("failed", Exit.attempt(|| failed.next(())))
  }
  show("a", a)
  show("b", b)
  show("c", c)
  show("d", d)
  show("e", e)
  show("f", f)
  show("g", g)
  show("h", h)
  show("i", i)
  show("j", j)
}
"##,
        target,
    ) else {
        return;
    };
    let boom = r#"error: Boom(id: 1, tags: [\"t\"])"#;
    let task = r"\nnote: another task also failed: defect: ";
    let release = r"\nnote: the release of handler Bad also failed: ";
    let expected = [
        format!("died, noted: defect: body{release}nine"),
        "died: defect: body".to_owned(),
        format!("failed, noted: {boom}{task}ten"),
        format!("failed: {boom}"),
        format!("a: {boom}{task}one"),
        format!("b: {boom}"),
        format!("c: {boom}{task}two"),
        format!("d: {boom}{task}one{task}three"),
        format!("e: {boom}{task}four"),
        format!("f: error: Plain{task}five"),
        format!("g: error: Plain{task}five{task}six"),
        "h: defect: first".to_owned(),
        format!("i: defect: first{release}seven"),
        format!("j: defect: first{release}seven{release}eight"),
    ];
    let expected: String = expected.iter().map(|l| format!("\"{l}\"\n")).collect();
    assert_eq!((code, out.as_str(), err.as_str()), (0, "", &*expected));
}

on_targets!(attempt_and_raise, js, native, wasm);
fn attempt_and_raise(target: Target) {
    // `[task.cause]`: attempt catches Fail and Die. Ending a nested group stops its task
    // (`[task.interrupt]`). An error re-raised with Cause.raise can be caught by escape.
    let Some((code, out, err)) = run_main(
        "attempt-raise",
        &source(
            r##"
fn main() {
  with SystemConsole, SystemClock {
    say(show(Exit.attempt(|| boom())))
    say(show(Exit.attempt(|| panic("bad"))))
    say(show(Exit.attempt(|| fetch(1, 1))))
    with tasks = Tasks() {
      with stop = Tasks() {
        clock <- Clock
        stop.start(|| with Res() { clock.sleep(1000) })
        clock.sleep(10)
      }
      say("stopped")
      ok = tasks.start(|| 7)
      say("join #{show(Exit.attempt(|| ok.join()))}")
    }
    r = with tasks = Tasks() {
      Exit.attempt(|| boom()) match {
        Success(v) -> v
        Failure(c) -> Cause.raise(c)
      }
    } escape { Boom -> -2 }
    say("raise #{r}")
  }
}
"##,
        ),
        target,
    ) else {
        return;
    };
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (
            0,
            "Fail error: Boom\nDie defect: bad\nfetched 1\nSuccess\ninit res\nrelease res\n\
             stopped\njoin Success\nraise -2\n",
            ""
        )
    );
}

on_targets!(queue_try_take, js, native, wasm);
fn queue_try_take(target: Target) {
    // `[task.queue]`: `try_take` does not wait, and each value goes to one waiter, in order.
    let Some((code, out, err)) = run_main(
        "queue-try-take",
        &source(
            r##"
fn main() {
  with SystemConsole, SystemClock {
    with d = Queue(capacity: 1) {
      with tasks = Tasks() {
        a = tasks.start(|| (d.take() escape { QueueClosed -> panic("closed") }) + 1)
        b = tasks.start(|| (d.take() escape { QueueClosed -> panic("closed") }) + 2)
        tasks.start(|| {
          clock <- Clock
          clock.sleep(10)
          d.try_offer(40)
          d.try_offer(50)
        })
        say("try_take #{d.try_take()}")
        say("joined #{a.join()} #{b.join()}")
        say("again #{d.try_offer(1)} #{d.try_offer(2)} #{d.try_take()}")
      }
    }
  }
}
"##,
        ),
        target,
    ) else {
        return;
    };
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (
            0,
            "try_take None\njoined 41 52\nagain True False Some(1)\n",
            ""
        )
    );
}

on_targets!(tasks_in_tests, js, native, wasm);
fn tasks_in_tests(target: Target) {
    // spec chapter 13: tasks also run inside test functions. A task's failure becomes that test's
    // error or defect. `child_defect` infers a type parameter (the task returns Never);
    // the native target instantiates it (with `Never`) instead of skipping the test.
    let Some(outcomes) = run_tests(
        "tests",
        &source(
            r##"
@test
fn joins() {
  with SystemConsole, SystemClock {
    xs = Task.all([|| fetch(1, 20), || fetch(2, 10)])
    assert xs == [10, 20]
  }
}

@test
fn races() {
  with SystemConsole, SystemClock {
    assert Task.race([|| fetch(1, 60000), || fetch(2, 10)]) == 20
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
    h = tasks.start(|| panic("child"))
    h.join()
  }
}
"##,
        ),
        target,
    ) else {
        return;
    };
    assert_eq!(
        outcomes,
        [
            ("joins".to_owned(), TestOutcome::Passed),
            ("races".to_owned(), TestOutcome::Passed),
            ("child_error".to_owned(), TestOutcome::Error("Boom".into())),
            (
                "child_defect".to_owned(),
                TestOutcome::Defect("child".into())
            ),
        ]
    );
}

on_targets!(test_clock_runs_on_virtual_time, js, native, wasm);
fn test_clock_runs_on_virtual_time(target: Target) {
    // spec 8.8: TestClock runs on virtual time. When no task can make progress, it advances to
    // the earliest scheduled time and wakes sleepers at the same time in the order sleep was
    // called. Task.timeout and race with a one-hour sleep finish without really waiting
    // (spec 11.3).
    let started = std::time::Instant::now();
    let Some(outcomes) = run_tests(
        "virtual-time",
        &format!(
            "{}{PRELUDE}{}",
            "import Std.Clock.{TestClock}\nimport Std.Console.{TestConsole}\n\
             import Std.State.{State}\nimport Std.Instant.{Instant}\n",
            r##"
fn at(text: String) -> () uses { Clock, Console } {
  clock <- Clock
  ms = Instant.to_unix_milliseconds(clock.now())
  say("#{text} at #{ms}")
}

fn zero() -> Instant {
  Instant.from_unix_milliseconds(Int64.from_int(0))
}

@test
fn wakes_in_time_order() {
  ((_, lines), end) = State.run(zero(), || {
    State.run([], || {
      with TestConsole, TestClock {
        with tasks = Tasks() {
          clock <- Clock
          tasks.start(|| {
            clock.sleep(30)
            at("a")
          })
          tasks.start(|| {
            clock.sleep(10)
            at("b")
          })
          tasks.start(|| {
            clock.sleep(10)
            at("c")
          })
          clock.sleep(40)
          at("body")
        }
      }
    })
  })
  assert lines == ["b at 10", "c at 10", "a at 30", "body at 40"]
  assert Instant.to_unix_milliseconds(end) == Int64.from_int(40)
}

@test
fn timeout_gives_up_at_once() {
  (r, end) = State.run(zero(), || {
    with TestClock {
      Task.timeout(60000, || {
        clock <- Clock
        clock.sleep(3600000)
        1
      })
    }
  })
  assert r == None
  assert Instant.to_unix_milliseconds(end) == Int64.from_int(60000)
}

@test
fn timeout_returns_in_time() {
  (r, end) = State.run(zero(), || {
    with TestClock {
      Task.timeout(60000, || {
        clock <- Clock
        clock.sleep(10)
        5
      })
    }
  })
  assert r == Some(5)
  assert Instant.to_unix_milliseconds(end) == Int64.from_int(10)
}

@test
fn race_takes_the_earliest() {
  (r, end) = State.run(zero(), || {
    with TestClock {
      clock <- Clock
      Task.race([
        || {
          clock.sleep(3600000)
          1
        },
        || {
          clock.sleep(10)
          2
        },
      ])
    }
  })
  assert r == 2
  assert Instant.to_unix_milliseconds(end) == Int64.from_int(10)
}
"##,
        ),
        target,
    ) else {
        return;
    };
    assert_eq!(
        outcomes,
        [
            ("wakes_in_time_order".to_owned(), TestOutcome::Passed),
            ("timeout_gives_up_at_once".to_owned(), TestOutcome::Passed),
            ("timeout_returns_in_time".to_owned(), TestOutcome::Passed),
            ("race_takes_the_earliest".to_owned(), TestOutcome::Passed),
        ]
    );
    assert!(
        started.elapsed().as_secs() < 30,
        "took {:?}",
        started.elapsed()
    );
}

on_targets!(exhaustion_fails_the_test, js, native, wasm);
fn exhaustion_fails_the_test(target: Target) {
    // The proposal `exhaustion`: a group whose tasks all wait for each
    // other fails the test with a defect, and the next test still runs. Virtual time passes before
    // the wait for a sleeper counts as an exhaustion.
    let Some(outcomes) = run_tests(
        "exhaustion",
        r##"
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.Queue.{Queue}
import Std.State.{State}
import Std.Task.{Task, Tasks}

@test
fn deadlock() {
  with a = Queue[Int](1), group = Tasks() {
    group.start(|| a.take()).join()
  }
}

@test
fn sleeps() {
  (n, _) = State.run(Instant.from_unix_milliseconds(Int64.from_int(0)), || {
    with TestClock {
      with a = Queue[Int](1), group = Tasks() {
        group.start(|| {
          clock <- Clock
          clock.sleep(1000)
          a.offer(1)
        })
        a.take()
      }
    }
  })
  assert n == 1
}
"##,
        target,
    ) else {
        return;
    };
    assert_eq!(
        outcomes,
        [
            (
                "deadlock".to_owned(),
                TestOutcome::Defect(
                    "deadlock\nnote: the body waits in `join`\n\
                     note: a task waits in `take` of `a`"
                        .into()
                )
            ),
            ("sleeps".to_owned(), TestOutcome::Passed),
        ]
    );
}

on_targets!(
    closures_capturing_self_suspend_on_every_target,
    js,
    native,
    wasm
);
fn closures_capturing_self_suspend_on_every_target(target: Target) {
    // A closure that captures `self` has the capability of its handler in its R
    // (`[effect.handler]`), so calling it in a `suspend fn` operation suspends instead of running
    // the operation in place and waiting for the host forever. A closure over an Immediate effect
    // still runs in place.
    let Some(outcomes) = run_tests(
        "self-capture",
        r##"
import Std.Clock.{Clock, SystemClock}

effect Work {
  suspend fn wait() -> Int
  suspend fn poll() -> Int
}

fn take(w: use Work) -> Int { w.wait() }

handler Local: Work {
  fn wait() {
    t <- Clock
    t.sleep(1)
    3
  }
  fn poll() {
    start = || take(self)
    start()
  }
}

handler ViaOperation: Work {
  fn wait() {
    t <- Clock
    t.sleep(1)
    3
  }
  fn poll() {
    start = || self.wait()
    start()
  }
}

handler Nested: Work {
  fn wait() {
    t <- Clock
    t.sleep(1)
    3
  }
  fn poll() {
    start = || {
      f = || take(self)
      f()
    }
    start()
  }
}

effect Fast {
  fn value() -> Int
  fn poll() -> Int
}

fn take_fast(w: use Fast) -> Int { w.value() }

handler ImmediateCapture: Fast {
  fn value() { 3 }
  fn poll() {
    start = || take_fast(self)
    start()
  }
}

effect Alpha {
  fn alpha() -> Int
  suspend fn poll() -> Int
}

effect Beta {
  suspend fn beta() -> Int
}

fn take_beta(b: use Beta) -> Int { b.beta() }

handler BothOrders: Alpha + Beta {
  fn alpha() { 1 }
  fn beta() {
    t <- Clock
    t.sleep(1)
    3
  }
  fn poll() {
    start = || self.alpha() + self.beta()
    start()
  }
}

handler ReverseOrders: Alpha + Beta {
  fn alpha() { 1 }
  fn beta() {
    t <- Clock
    t.sleep(1)
    3
  }
  fn poll() {
    start = || self.beta() + self.alpha()
    start()
  }
}

handler MixedPass: Alpha + Beta {
  fn alpha() { 1 }
  fn beta() {
    t <- Clock
    t.sleep(1)
    3
  }
  fn poll() {
    start = || self.alpha() + take_beta(self)
    start()
  }
}

handler MixedPassReverse: Alpha + Beta {
  fn alpha() { 1 }
  fn beta() {
    t <- Clock
    t.sleep(1)
    3
  }
  fn poll() {
    start = || take_beta(self) + self.alpha()
    start()
  }
}

@test
fn closure_captures_self() {
  with SystemClock, worker = Local { assert worker.poll() == 3 }
}

@test
fn closure_calls_self_operation() {
  with SystemClock, worker = ViaOperation { assert worker.poll() == 3 }
}

@test
fn nested_closure_captures_self() {
  with SystemClock, worker = Nested { assert worker.poll() == 3 }
}

@test
fn closure_of_immediate_effect_runs_in_place() {
  with worker = ImmediateCapture { assert worker.poll() == 3 }
}

@test
fn closure_self_operations_in_order() {
  with SystemClock, worker = BothOrders { assert worker.poll() == 4 }
}

@test
fn closure_self_operations_reversed() {
  with SystemClock, worker = ReverseOrders { assert worker.poll() == 4 }
}

@test
fn closure_mixed_operation_then_value() {
  with SystemClock, worker = MixedPass { assert worker.poll() == 4 }
}

@test
fn closure_mixed_value_then_operation() {
  with SystemClock, worker = MixedPassReverse { assert worker.poll() == 4 }
}
"##,
        target,
    ) else {
        return;
    };
    assert_eq!(
        outcomes,
        [
            ("closure_captures_self".to_owned(), TestOutcome::Passed),
            (
                "closure_calls_self_operation".to_owned(),
                TestOutcome::Passed
            ),
            (
                "nested_closure_captures_self".to_owned(),
                TestOutcome::Passed
            ),
            (
                "closure_of_immediate_effect_runs_in_place".to_owned(),
                TestOutcome::Passed
            ),
            (
                "closure_self_operations_in_order".to_owned(),
                TestOutcome::Passed
            ),
            (
                "closure_self_operations_reversed".to_owned(),
                TestOutcome::Passed
            ),
            (
                "closure_mixed_operation_then_value".to_owned(),
                TestOutcome::Passed
            ),
            (
                "closure_mixed_value_then_operation".to_owned(),
                TestOutcome::Passed
            ),
        ]
    );
}
