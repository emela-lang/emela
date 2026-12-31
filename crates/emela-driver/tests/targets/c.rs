//! The native target (`[target.native]`) through the `emela build`, `run` and `test` paths: the
//! output is compiled with the C compiler (`EMELA_CC` or `cc`) and run. Tests that need cc are skipped, with a
//! message, when it cannot start.
//!
//! The run on Bun in `.github/workflows/ci-rust.yml` leaves out this module, except the tests it
//! names. When adding a test here that also runs on JS, add its name there.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use emela_driver::{
    Analysis, C_EXECUTABLE, CoreC, CoreJs, Input, Lower, LowerTests, MemoryFiles, OsFs, Output,
    RunOptions, RunOutput, Target, TestOptions, TestOutcome, build, cc_command, project_target,
    run, test,
};

/// Whether the C compiler starts; prints why a test is skipped otherwise.
fn have_cc() -> bool {
    let (cc, flags) = cc_command();
    let ok = Command::new(&cc)
        .args(&flags)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("skipping: cannot start the C compiler `{}`", cc.display());
    }
    ok
}

/// A per-test output directory. Leftovers from earlier runs are removed.
fn out_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("emela-driver-c-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn project(main: &str) -> (MemoryFiles, Input) {
    let fs = MemoryFiles::new([("app/Pome.toml", ""), ("app/src/main.emel", main)]);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    (fs, input)
}

/// Builds and runs `main` on the native target.
fn run_c(name: &str, main: &str, backend: &mut CoreC) -> (Analysis, Option<RunOutput>) {
    let (fs, input) = project(main);
    let options = RunOptions {
        out_dir: out_dir(name),
        js_host: emela_driver::js_host_program(),
        args: Vec::new(),
        output: Output::Capture,
    };
    let result = run(
        &fs,
        &input,
        &mut Lower::default().with_target(Target::Native),
        backend,
        &options,
        |_, _| {},
    );
    let _ = std::fs::remove_dir_all(&options.out_dir);
    result
}

/// The codes and messages of the diagnostics.
fn codes(analysis: &Analysis) -> Vec<(Option<&str>, &str)> {
    analysis
        .diagnostics
        .iter()
        .map(|d| (d.code, d.message.as_str()))
        .collect()
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

#[test]
fn platform_handlers_run_natively() {
    if !have_cc() {
        return;
    }
    let main = r##"import Std.Console.{Console, SystemConsole}
import Std.Env.{Env, SystemEnv}
import Std.Random.{Random, SystemRandom}

error Bad(n: Int) derive Show

fn check(n: Int) -> Int fails Bad {
  if n > 1 { fail Bad(n:) }
  n
}

fn main() {
  with SystemConsole, SystemEnv, SystemRandom {
    console <- Console
    console.print_line("hi from c")
    random <- Random
    x = random.float()
    console.print_line("#{x >= 0.0 && x < 1.0}")
    env <- Env
    console.print_line("#{env.get("EMELA_SURELY_UNSET_VARIABLE")}")
    console.print_error_line("to stderr")
    console.print_line("#{check(1)}")
    console.print_line("#{check(2)}")
  }
}
"##;
    let (analysis, output) = run_c("platform", main, &mut CoreC::default());
    assert_eq!(codes(&analysis), []);
    let output = output.unwrap();
    assert_eq!(text(&output.stdout), "hi from c\nTrue\nNone\n1\n");
    assert_eq!(text(&output.stderr), "to stderr\nerror: Bad(n: 2)\n");
    assert_eq!(output.code, 1);
}

/// The optimisation switch reaches the LIR passes (`CoreC::with_optimize`): with them off, the
/// program prints the same (T01).
#[test]
fn without_optimisation_runs_the_same_program() {
    if !have_cc() {
        return;
    }
    let main = "fn main() {\n  dbg(1 + 1)\n  ()\n}\n";
    let (analysis, output) = run_c("no-opt", main, &mut CoreC::default().with_optimize(false));
    assert_eq!(codes(&analysis), []);
    assert_eq!(text(&output.unwrap().stderr), "2\n");
}

#[test]
fn build_writes_the_executable() {
    if !have_cc() {
        return;
    }
    let (fs, input) = project("fn main() {\n  dbg(1 + 1)\n  ()\n}\n");
    let dir = out_dir("build");
    let (analysis, entry) = build(
        &fs,
        &input,
        &mut Lower::default().with_target(Target::Native),
        &mut CoreC::default(),
        &dir,
    );
    assert_eq!(codes(&analysis), []);
    let entry = entry.unwrap();
    assert_eq!(entry, dir.join(C_EXECUTABLE));
    assert!(dir.join("main.c").exists());
    for (file, _) in emela_codegen_c::RUNTIME_FILES {
        assert!(dir.join(file).exists(), "{file}");
    }
    let out = Command::new(&entry).output().unwrap();
    assert_eq!(text(&out.stderr), "2\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_c_external_is_e0412() {
    let main = r##"@external(js, "Date.now")
fn now() -> Float

handler Clock: Tick {
  fn tick() { now() }
}

effect Tick {
  fn tick() -> Float
}

fn main() {
  tick <- Tick
  with Clock { tick.tick() }
  ()
}
"##;
    let (analysis, output) = run_c("missing", main, &mut CoreC::default());
    assert!(output.is_none());
    assert_eq!(
        codes(&analysis),
        [(
            Some("E5001"),
            "external function `now` has no `@external(c, ...)` for target `native`"
        )]
    );
}

/// `Process` bundles `SystemTcp`, whose init and release are reached by every `with Process`
/// (`[ext.decl]`): they have a C binding even though the operations do not yet.
#[test]
fn process_with_system_tcp_runs_natively() {
    if !have_cc() {
        return;
    }
    let main = r##"import Std.Console.{Console}
import Std.Process.{Process}

fn main() {
  with Process() {
    console <- Console
    console.print_line("ok")
  }
}
"##;
    let (analysis, output) = run_c("process-tcp", main, &mut CoreC::default());
    assert_eq!(codes(&analysis), []);
    let output = output.unwrap();
    assert_eq!(output.code, 0);
    assert_eq!(text(&output.stdout), "ok\n");
}

/// The operations of `SystemTcp` have no C binding yet (`[api.std.tcp]`): calling one is E5001.
#[test]
fn tcp_operations_are_e0412_natively() {
    let main = r##"import Std.Tcp.{Tcp, SystemTcp}

fn main() {
  with SystemTcp() {
    tcp <- Tcp
    tcp.close(tcp.connect("localhost", 80))
  } escape {
    _ -> ()
  }
}
"##;
    let (analysis, output) = run_c("tcp-e0412", main, &mut CoreC::default());
    assert!(output.is_none());
    let found = codes(&analysis);
    assert!(
        found.contains(&(
            Some("E5001"),
            "external function `host_connect` has no `@external(c, ...)` for target `native`"
        )),
        "{found:?}"
    );
}

/// `[ext.boundary]`: the native target does not support Array at the boundary yet either. An external
/// function reachable from the entry, or an exported fn, that takes or returns a type that is an
/// Array (of any element type, Bytes and nested arrays included) is E5204.
#[test]
fn arrays_at_the_boundary_are_e0443() {
    let main = r##"import Std.Array.{Array}
import Std.Bytes.{Bytes}

@external(c, "rows")
pure fn rows() -> Array[String]

@external(c, "sum")
pure fn sum(xs: Array[Int]) -> Int

@external(c, "chunks")
pure fn chunks(xs: Array[Array[Bytes]]) -> ()

fn main() {
  dbg(sum(Array.from_list([1])))
  dbg(rows())
  chunks(Array.empty())
}
"##;
    let (analysis, output) = run_c("array-boundary", main, &mut CoreC::default());
    assert!(output.is_none());
    assert_eq!(
        codes(&analysis),
        [
            (
                Some("E5204"),
                "external function `sum` takes `Array[Int]`, which target `native` does not support yet"
            ),
            (
                Some("E5204"),
                "external function `rows` returns `Array[String]`, which target `native` does not support yet"
            ),
            (
                Some("E5204"),
                "external function `chunks` takes `Array[Array[Bytes]]`, which target `native` does not support yet"
            ),
        ]
    );
    let main = r##"import Std.Array.{Array}

@export(c, "size")
fn size(a: Array[Int]) -> Int { Array.size(a) }

@export(c, "names")
fn names() -> Array[String] { Array.empty() }

fn main() {}
"##;
    let (analysis, output) = run_c("array-export", main, &mut CoreC::default());
    assert!(output.is_none());
    assert_eq!(
        codes(&analysis),
        [
            (
                Some("E5204"),
                "exported function `size` takes `Array[Int]`, which target `native` does not support yet"
            ),
            (
                Some("E5204"),
                "exported function `names` returns `Array[String]`, which target `native` does not support yet"
            ),
        ]
    );
}

#[test]
fn cc_problems_are_e0907_and_e0908() {
    let main = "fn main() {\n  dbg(1)\n  ()\n}\n";
    let (analysis, output) = run_c(
        "no-cc",
        main,
        &mut CoreC::with_cc("/nonexistent/emela-test-cc", &[]),
    );
    assert!(output.is_none());
    let found = codes(&analysis);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, Some("E9101"));
    assert!(
        found[0]
            .1
            .starts_with("cannot start `/nonexistent/emela-test-cc`")
    );
    // `[target.native.cc]`: the help when it is not found.
    assert_eq!(
        analysis.diagnostics[0].notes,
        [
            "help: install a C11 compiler and add it to PATH as `cc`, or set EMELA_CC to the compiler"
        ]
    );

    // A compiler that fails. The message names no emitted file (`[target.native.cc]`).
    let (analysis, output) = run_c("bad-cc", main, &mut CoreC::with_cc("false", &[]));
    assert!(output.is_none());
    let found = codes(&analysis);
    assert_eq!(
        found,
        [(
            Some("E9103"),
            "`false` failed to compile the output of target `native`"
        )]
    );
}

/// `[target.native.cc]`: the whole value of `EMELA_CC` names one program, so a value with flags
/// cannot be started, and the help points to `EMELA_CC_ARGS`.
#[test]
fn a_compiler_with_flags_in_its_name_points_to_emela_cc_args() {
    let main = "fn main() {\n  dbg(1)\n  ()\n}\n";
    let (analysis, output) = run_c(
        "cc-with-flags",
        main,
        &mut CoreC::with_cc("cc -fsanitize=address", &[]),
    );
    assert!(output.is_none());
    assert_eq!(
        codes(&analysis),
        [(
            Some("E9101"),
            "cannot start `cc -fsanitize=address`: No such file or directory (os error 2)"
        )]
    );
    assert_eq!(
        analysis.diagnostics[0].notes,
        ["help: EMELA_CC names only the compiler; pass flags in EMELA_CC_ARGS"]
    );
}

/// `[target.native.cc]`: one invocation compiles every source, and the flags of `EMELA_CC_ARGS`
/// come at the end of the command line, after every source file. `[target.native.output]`: the
/// output directory has the executable `main` and the header `emela.h`.
#[test]
fn emela_cc_args_come_after_the_sources() {
    let dir = out_dir("cc-args");
    std::fs::create_dir_all(&dir).unwrap();
    // Records its arguments, one per line, and makes `main`.
    let cc = dir.join("record-cc");
    let log = dir.join("args.txt");
    std::fs::write(
        &cc,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ntouch main\n",
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&cc, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (fs, input) = project("fn main() {\n  dbg(1)\n  ()\n}\n");
    let out = dir.join("out");
    let (analysis, entry) = build(
        &fs,
        &input,
        &mut Lower::default().with_target(Target::Native),
        &mut CoreC::with_cc(&cc, &["-std=c23", "-lsqlite3"]),
        &out,
    );
    assert_eq!(codes(&analysis), []);
    assert_eq!(entry.unwrap(), out.join(C_EXECUTABLE));
    assert!(out.join("emela.h").exists());
    let args = std::fs::read_to_string(&log).unwrap();
    let args: Vec<&str> = args.lines().collect();
    let last_source = args.iter().rposition(|a| a.ends_with(".c")).unwrap();
    assert_eq!(&args[args.len() - 2..], ["-std=c23", "-lsqlite3"]);
    assert!(last_source < args.len() - 2, "{args:?}");
    // The project's C sources are compiled as C11 or later, with threads and the math library.
    assert!(args.contains(&"-std=c11"), "{args:?}");
    assert!(args.contains(&"-pthread"), "{args:?}");
    assert!(args.contains(&"-lm"), "{args:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `[target]`: a multiplication and an addition of Float are rounded one after the other on every
/// target. The flags let the C compiler use a fused instruction, which rounds once: the result
/// would be 2^-60 (`8.673617379884035e-19`).
#[test]
fn a_product_and_a_sum_are_rounded_separately() {
    if !have_cc() {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    let flags: &[&str] = if std::is_x86_feature_detected!("fma") {
        &["-std=gnu11", "-mfma"]
    } else {
        eprintln!("the CPU has no fused instruction: checking without it");
        &["-std=gnu11"]
    };
    #[cfg(not(target_arch = "x86_64"))]
    let flags: &[&str] = &["-std=gnu11"];
    // `x` is 1 + 2^-30 and `y` is 1 + 2^-29, so `x * x` is `y + 2^-60`, which rounds to `y`.
    let main = r##"fn read(s: String) -> Float {
  Float.parse(s) escape {
    ParseError(_) -> 0.0
  }
}

fn main() {
  x = read("1.0000000009313226")
  y = read("1.0000000018626451")
  dbg(x * x - y)
  ()
}
"##;
    let cc = cc_command().0;
    let (analysis, output) = run_c("fp-contract", main, &mut CoreC::with_cc(&cc, flags));
    assert_eq!(codes(&analysis), []);
    let output = output.unwrap();
    assert_eq!(text(&output.stderr), "0.0\n");
    assert_eq!(output.code, 0);
}

#[test]
fn tests_run_natively() {
    if !have_cc() {
        return;
    }
    // An error without Show is reported by its name (spec 13.3, 14.3).
    let main = r##"error Nope(why: String)

fn half(n: Int) -> Int fails Nope {
  if n % 2 != 0 { fail Nope(why: "odd") }
  n / 2
}

@test
fn passes() {
  assert half(4) == 2
}

@test
fn fails_with_an_error() {
  assert half(3) == 1
}

@test
fn raises_a_defect() {
  assert 1 + 1 == 3
}
"##;
    let (fs, input) = project(main);
    let options = TestOptions {
        out_dir: out_dir("tests"),
        js_host: emela_driver::js_host_program(),
        filter: None,
        output: Output::Capture,
        reporter: emela_driver::Reporter::Plain,
        color: false,
    };
    let mut out = Vec::new();
    let (analysis, report) = test(
        &fs,
        &input,
        &mut LowerTests::default().with_target(Target::Native),
        &mut CoreC::default(),
        &options,
        |_| {},
        &mut out,
    );
    let _ = std::fs::remove_dir_all(&options.out_dir);
    assert_eq!(codes(&analysis), []);
    let results: Vec<(String, TestOutcome)> = report
        .unwrap()
        .results
        .into_iter()
        .map(|r| (r.name, r.outcome))
        .collect();
    assert_eq!(
        results,
        [
            ("passes".to_owned(), TestOutcome::Passed),
            (
                "fails_with_an_error".to_owned(),
                TestOutcome::Error("Nope".to_owned())
            ),
            (
                "raises_a_defect".to_owned(),
                TestOutcome::Defect(
                    "assertion failed: 1 + 1 == 3\n  left: 2\n right: 3".to_owned()
                )
            ),
        ]
    );
}

/// A failed comparison shows both sides with `inspect` (spec 13.2, 10.6), values of a type
/// parameter too, the same on JS and C. Sides whose type does not satisfy Show are not shown.
///
/// The run on Bun in `.github/workflows/ci-rust.yml` selects this test by its name: change the
/// name there too when renaming it, or the test silently stops running on Bun.
#[test]
fn assert_shows_both_sides_with_inspect() {
    if !have_cc() {
        return;
    }
    let main = r##"type Button(label: String, on_click: fn(Int) -> Int)

type Hidden(n: Int) derive Eq

fn twice(x: Int) -> Int { x * 2 }

fn same[A: Eq](a: A, b: A) -> () { assert a == b }

@test
fn generic() {
  same([Some("a")], [None])
}

@test
fn field_of_a_record() {
  assert Button(label: "a", on_click: twice).label == "b"
}

@test
fn without_show() {
  same(Hidden(n: 1), Hidden(n: 2))
}
"##;
    let (fs, input) = project(main);
    let expected = [
        (
            "generic".to_owned(),
            TestOutcome::Defect(
                "assertion failed: a == b\n  left: [Some(\"a\")]\n right: [None]".to_owned(),
            ),
        ),
        (
            "field_of_a_record".to_owned(),
            TestOutcome::Defect(
                "assertion failed: Button(label: \"a\", on_click: twice).label == \"b\"\n  \
                 left: \"a\"\n right: \"b\""
                    .to_owned(),
            ),
        ),
        (
            "without_show".to_owned(),
            TestOutcome::Defect("assertion failed: a == b".to_owned()),
        ),
    ];
    for target in [Target::Js, Target::Native] {
        let options = TestOptions {
            out_dir: out_dir(&format!("assert-inspect-{target}")),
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
            _ => test(
                &fs,
                &input,
                &mut frontend,
                &mut CoreC::default(),
                &options,
                |_| {},
                &mut out,
            ),
        };
        let _ = std::fs::remove_dir_all(&options.out_dir);
        assert_eq!(codes(&analysis), [], "{target}");
        let results: Vec<(String, TestOutcome)> = report
            .unwrap()
            .results
            .into_iter()
            .map(|r| (r.name, r.outcome))
            .collect();
        assert_eq!(results, expected, "{target}");
    }
}

#[test]
fn build_target_from_pome_toml() {
    let read = |toml: &str| {
        let fs = MemoryFiles::new([("app/Pome.toml", toml), ("app/src/main.emel", "")]);
        let input = Input::resolve(&fs, Path::new("app")).unwrap();
        project_target(&fs, &input).map_err(|d| (d.code, d.message))
    };
    assert_eq!(read(""), Ok(None));
    assert_eq!(
        read("[build]\ntarget = \"native\"\n"),
        Ok(Some(Target::Native))
    );
    // `[target.native]`: `c` is an unknown target since 0.29.
    assert_eq!(
        read("[build]\ntarget = \"c\"\n"),
        Err((
            Some("E2302"),
            "unknown target `c` in `[build].target`".to_owned()
        ))
    );
    assert_eq!(
        read("[build]\ntarget = \"node\"\n"),
        Err((
            Some("E2302"),
            "unknown target `node` in `[build].target`".to_owned()
        ))
    );
}

/// The host side of [`HOST_EMEL`]: `suspend fn` external functions written against `emela.h`
/// (spec 12.6).
const HOST_C: &str = r#"#define _POSIX_C_SOURCE 200809L
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "emela.h"

static void doubled(em_task *task, void *ctx) { em_complete_int(task, (int32_t)(intptr_t)ctx * 2); }

static void cancelled(em_task *task, void *ctx) {
  printf("cancelled %d\n", (int)(intptr_t)ctx);
  em_complete_int(task, 0);
}

/* Completes with n * 2 after ms milliseconds; says so when the fiber is interrupted. */
void host_double(int32_t n, int32_t ms, em_task *task) {
  em_after(ms, task, doubled, (void *)(intptr_t)n);
  em_on_cancel(task, cancelled, (void *)(intptr_t)n);
}

/* Completes in place. */
void host_greet(const char *name, em_task *task) {
  size_t n = strlen(name) + 8;
  char *s = malloc(n);
  snprintf(s, n, "hello, %s", name);
  em_complete_string(task, s);
}

typedef struct job {
  em_task *task;
  int32_t n;
} job;

static void *work(void *arg) {
  job *j = arg;
  struct timespec ts = {0, 20 * 1000000};
  nanosleep(&ts, NULL);
  em_complete_int(j->task, j->n + 1);
  free(j);
  return NULL;
}

static void never(em_task *task, void *ctx) {
  (void)task;
  (void)ctx;
}

/* Completed from another thread. The long timer keeps the event loop waiting until then;
 * completing the task removes it. */
void host_threaded(int32_t n, em_task *task) {
  em_after(60000, task, never, NULL);
  job *j = malloc(sizeof *j);
  j->task = task;
  j->n = n;
  pthread_t thread;
  pthread_create(&thread, NULL, work, j);
  pthread_detach(thread);
}

void host_twice(em_task *task) {
  em_complete_int(task, 1);
  em_complete_int(task, 2);
}

static void twice_later(em_task *task, void *ctx) {
  (void)ctx;
  em_complete_int(task, 1);
  em_complete_int(task, 2);
}

void host_twice_later(em_task *task) { em_after(1, task, twice_later, NULL); }

void host_broken(em_task *task) { em_complete_defect(task, "disk on fire"); }

static void forgotten(em_task *task, void *ctx) {
  (void)ctx;
  printf("cancelled forgotten\n");
  em_complete_unit(task);
}

/* Registers nothing with the event loop and does not complete: the run stalls. */
void host_forgotten(em_task *task) { em_on_cancel(task, forgotten, NULL); }

/* Late second completions. `host_keep` completes in a callback and keeps the task, which the
 * runtime frees once it is back in its event loop. */
static em_task *kept = NULL;

static void keep_and_complete(em_task *task, void *ctx) {
  (void)ctx;
  kept = task;
  em_complete_int(task, 1);
}

void host_keep(em_task *task) { em_after(1, task, keep_and_complete, NULL); }

/* Completes the kept task again from a callback, turns of the event loop later. */
static void complete_kept(em_task *task, void *ctx) {
  (void)ctx;
  em_complete_int(kept, 2);
  em_complete_int(task, 0);
}

void host_again_later(em_task *task) { em_after(1, task, complete_kept, NULL); }

static void *complete_kept_on_thread(void *task) {
  struct timespec ts = {0, 20 * 1000000};
  nanosleep(&ts, NULL);
  em_complete_int(kept, 2);
  em_complete_int(task, 0);
  return NULL;
}

/* The same from another thread. */
void host_again_threaded(em_task *task) {
  em_after(60000, task, never, NULL);
  pthread_t thread;
  pthread_create(&thread, NULL, complete_kept_on_thread, task);
  pthread_detach(thread);
}
"#;

const HOST_EMEL: &str = r##"import Std.Console.{Console, SystemConsole}
import Std.Clock.{SystemClock}
import Std.Task.{Task}

@external(c, "./host.c", "host_double")
suspend fn host_double(n: Int, ms: Int) -> Int

@external(c, "./host.c", "host_greet")
suspend fn host_greet(name: String) -> String

@external(c, "./host.c", "host_threaded")
suspend fn host_threaded(n: Int) -> Int

@external(c, "./host.c", "host_twice")
suspend fn host_twice() -> Int

@external(c, "./host.c", "host_twice_later")
suspend fn host_twice_later() -> Int

@external(c, "./host.c", "host_broken")
suspend fn host_broken() -> Int

@external(c, "./host.c", "host_forgotten")
suspend fn host_forgotten() -> ()

@external(c, "./host.c", "host_keep")
suspend fn host_keep() -> Int

@external(c, "./host.c", "host_again_later")
suspend fn host_again_later() -> Int

@external(c, "./host.c", "host_again_threaded")
suspend fn host_again_threaded() -> Int

effect Host {
  suspend fn double(n: Int, ms: Int) -> Int
  suspend fn greet(name: String) -> String
  suspend fn threaded(n: Int) -> Int
  suspend fn twice() -> Int
  suspend fn twice_later() -> Int
  suspend fn broken() -> Int
  suspend fn forgotten() -> ()
  suspend fn keep() -> Int
  suspend fn again_later() -> Int
  suspend fn again_threaded() -> Int
}

handler CHost: Host {
  fn double(n, ms) { host_double(n, ms) }
  fn greet(name) { host_greet(name) }
  fn threaded(n) { host_threaded(n) }
  fn twice() { host_twice() }
  fn twice_later() { host_twice_later() }
  fn broken() { host_broken() }
  fn forgotten() { host_forgotten() }
  fn keep() { host_keep() }
  fn again_later() { host_again_later() }
  fn again_threaded() { host_again_threaded() }
}

fn main() {
  with SystemConsole, SystemClock, CHost {
    console <- Console
    with host = Host {
      console.print_line(host.greet("c"))
      console.print_line("#{host.double(21, 10)}")
      console.print_line("#{host.threaded(41)}")
      console.print_line("#{Task.timeout(20, || host.double(5, 60000))}")
      console.print_line("#{Task.all([|| host.double(1, 30), || host.double(2, 10)])}")
      console.print_line("#{Task.race([|| host.double(3, 60000), || host.double(4, 10)])}")
    }
  }
}

@test
fn completed_twice() {
  host <- Host
  with CHost { host.twice() }
}

@test
fn completed_twice_later() {
  with CHost {
    host <- Host
    host.double(host.twice_later(), 60000)
  }
}

@test
fn host_defect() {
  host <- Host
  with CHost { host.broken() }
}

@test
fn abandoned() {
  host <- Host
  with CHost { host.forgotten() }
}

@test
fn completed_again_from_a_callback() {
  with CHost {
    host <- Host
    assert host.keep() == 1
    host.again_later()
  }
}

@test
fn completed_again_from_a_thread() {
  with CHost {
    host <- Host
    assert host.keep() == 1
    host.again_threaded()
  }
}

@test
fn after_the_others() {
  host <- Host
  with CHost { assert host.double(2, 1) == 4 }
}
"##;

/// A project on disk (`@external(c, "./host.c", ...)` points to a real file) with [`HOST_EMEL`]
/// and [`HOST_C`].
fn host_project(name: &str) -> (PathBuf, Input) {
    disk_project(name, HOST_EMEL, HOST_C)
}

/// A project on disk with `main` as `src/main.emel` and `host` as `src/host.c`.
fn disk_project(name: &str, main: &str, host: &str) -> (PathBuf, Input) {
    let dir = out_dir(&format!("{name}-project"));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("Pome.toml"), "").unwrap();
    std::fs::write(dir.join("src/main.emel"), main).unwrap();
    std::fs::write(dir.join("src/host.c"), host).unwrap();
    let input = Input::resolve(&OsFs, &dir).unwrap();
    (dir, input)
}

/// The C backend with the runtime's leak check compiled in.
fn leak_checked() -> CoreC {
    let (cc, mut flags) = cc_command();
    flags.push("-DEMELA_LEAK_CHECK".to_owned());
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    CoreC::with_cc(cc, &flags)
}

/// [`leak_checked`] with UBSan too, when cc supports it (ASan hangs on some machines).
fn sanitized() -> CoreC {
    static PROBE_SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let (cc, mut flags) = cc_command();
    flags.push("-DEMELA_LEAK_CHECK".to_owned());
    let seq = PROBE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = out_dir(&format!("ubsan-probe-{seq}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("probe.c"), "int main(void) { return 0; }\n").unwrap();
    let ubsan = ["-fsanitize=undefined", "-fno-sanitize-recover=all"];
    let ok = Command::new(&cc)
        .args(&flags)
        .args(ubsan)
        .arg(dir.join("probe.c"))
        .arg("-o")
        .arg(dir.join("probe"))
        .output()
        .is_ok_and(|o| o.status.success());
    let _ = std::fs::remove_dir_all(&dir);
    if ok {
        flags.extend(ubsan.map(str::to_owned));
    }
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    CoreC::with_cc(cc, &flags)
}

#[test]
fn suspend_externals_complete_later() {
    if !have_cc() {
        return;
    }
    let (dir, input) = host_project("host-run");
    let options = RunOptions {
        out_dir: dir.join("out"),
        js_host: emela_driver::js_host_program(),
        args: Vec::new(),
        output: Output::Capture,
    };
    let started = std::time::Instant::now();
    let (analysis, output) = run(
        &OsFs,
        &input,
        &mut Lower::default().with_target(Target::Native),
        &mut leak_checked(),
        &options,
        |_, _| {},
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(codes(&analysis), []);
    let output = output.unwrap();
    assert_eq!(text(&output.stderr), "");
    assert_eq!(
        text(&output.stdout),
        "hello, c\n42\n42\ncancelled 5\nNone\n[2, 4]\ncancelled 3\n8\n"
    );
    assert_eq!(output.code, 0);
    // The one-minute timers were removed: by the completion from the thread, by interruption.
    assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
}

/// Runs `main` with the host code `host`, and checks that nothing is left allocated.
fn run_with_host(name: &str, main: &str, host: &str) -> RunOutput {
    let (dir, input) = disk_project(name, main, host);
    let options = RunOptions {
        out_dir: dir.join("out"),
        js_host: emela_driver::js_host_program(),
        args: Vec::new(),
        output: Output::Capture,
    };
    let (analysis, output) = run(
        &OsFs,
        &input,
        &mut Lower::default().with_target(Target::Native),
        &mut leak_checked(),
        &options,
        |_, _| {},
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(codes(&analysis), []);
    output.unwrap()
}

/// A host with an event loop of its own, that of a window for example: it runs inside a callback of
/// `em_after`, and the program goes on inside it.
const LOOP_C: &str = r#"#include <poll.h>
#include <stdio.h>

#include "emela.h"

static em_task *waiting = NULL;
static int told = 0;
static bool left = false;

void host_happens(em_task *task) { waiting = task; }

void host_leave(void) { left = true; }

static void its_loop(em_task *task, void *ctx) {
  (void)ctx;
  while (em_run_ready() && !left) {
    if (waiting != NULL && told < 3) {
      em_task *t = waiting;
      waiting = NULL;
      em_complete_int(t, ++told);
      continue;
    }
    em_wait waits[8];
    struct pollfd fds[8];
    int64_t ms;
    size_t n = em_waits(waits, 8, &ms);
    if (n != 1 || waits[0].writes || ms < 0) printf("%zu descriptors, %d ms\n", n, (int)ms);
    for (size_t i = 0; i < n; i++) {
      fds[i] = (struct pollfd){waits[i].fd, waits[i].writes ? POLLOUT : POLLIN, 0};
    }
    poll(fds, (nfds_t)n, (int)ms);
  }
  printf("left the loop\n");
  fflush(stdout);
  em_complete_unit(task);
}

void host_loop(em_task *task) { em_after(0, task, its_loop, NULL); }
"#;

const LOOP_EMEL: &str = r##"import Std.Clock.{Clock, SystemClock}
import Std.Console.{Console, SystemConsole}
import Std.Task.{Tasks}

@external(c, "./host.c", "host_loop")
suspend fn host_loop() -> ()

@external(c, "./host.c", "host_happens")
suspend fn host_happens() -> Int

@external(c, "./host.c", "host_leave")
fn host_leave() -> ()

effect Host {
  suspend fn its_loop() -> ()
  suspend fn happens() -> Int
  fn leave() -> ()
}

handler HostLoop: Host {
  fn its_loop() { host_loop() }
  fn happens() { host_happens() }
  fn leave() { host_leave() }
}

fn main() {
  with SystemConsole, SystemClock, HostLoop, tasks = Tasks() {
    console <- Console
    clock <- Clock
    host <- Host
    window = tasks.start(|| host.its_loop())
    events = tasks.start(|| {
      loop next() {
        n = host.happens()
        console.print_line("event #{n}")
        if n < 3 { next() }
      }
    })
    clock.sleep(20)
    events.join()
    console.print_line("slept")
    host.leave()
    window.join()
    console.print_line("done")
  }
}
"##;

#[test]
fn a_host_can_have_a_loop_of_its_own() {
    if !have_cc() {
        return;
    }
    let output = run_with_host("host-loop", LOOP_EMEL, LOOP_C);
    assert_eq!(text(&output.stderr), "");
    assert_eq!(
        text(&output.stdout),
        "event 1\nevent 2\nevent 3\nslept\nleft the loop\ndone\n"
    );
    assert_eq!(output.code, 0);
}

/// Two fibers that always have something to do, so that the host only gets turns between them. The
/// loop of the window goes on meanwhile, and so does that of a dialog that a callback opens in it.
const NESTED_C: &str = r#"#include <poll.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

#include "emela.h"

static int64_t now(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return (int64_t)t.tv_sec * 1000 + t.tv_nsec / 1000000;
}

static const char *asked = "";

void host_ask(const char *what) {
  asked = what[0] == 'd' ? "dialog" : "window";
}

/* The window has not been asked to close. */
bool host_goes(void) { return asked[0] != 'w'; }

/* Until it is asked to, or too long. */
static void its_loop(em_task *task, void *ctx) {
  const char *name = ctx;
  int64_t end = now() + 20000;
  int turns = 0;
  bool more = false;
  printf("%s opens\n", name);
  while (em_run_ready() && strcmp(asked, name) != 0 && now() < end) {
    em_wait waits[8];
    struct pollfd fds[8];
    int64_t ms;
    size_t n = em_waits(waits, 8, &ms);
    turns++;
    if (ms == 0) more = true;
    for (size_t i = 0; i < n; i++) {
      fds[i] = (struct pollfd){waits[i].fd, waits[i].writes ? POLLOUT : POLLIN, 0};
    }
    poll(fds, (nfds_t)n, ms < 0 || ms > 1000 ? 1000 : (int)ms);
  }
  printf("%s closes%s%s\n", name, now() < end ? "" : ", too late", turns > 1 && more ? "" : ", no turns");
  em_complete_unit(task);
}

void host_window(em_task *task) { em_after(0, task, its_loop, "window"); }
void host_dialog(em_task *task) { em_after(5, task, its_loop, "dialog"); }
"#;

const NESTED_EMEL: &str = r##"import Std.Clock.{Clock, SystemClock}
import Std.Console.{Console, SystemConsole}
import Std.Queue.{Queue}
import Std.Task.{Tasks}

@external(c, "./host.c", "host_window")
suspend fn host_window() -> ()

@external(c, "./host.c", "host_dialog")
suspend fn host_dialog() -> ()

@external(c, "./host.c", "host_ask")
fn host_ask(name: String) -> ()

@external(c, "./host.c", "host_goes")
fn host_goes() -> Bool

effect Host {
  suspend fn window() -> ()
  suspend fn dialog() -> ()
  fn ask(name: String) -> ()
  fn goes() -> Bool
}

handler HostLoop: Host {
  fn window() { host_window() }
  fn dialog() { host_dialog() }
  fn ask(name) { host_ask(name) }
  fn goes() { host_goes() }
}

fn main() {
  with SystemConsole, SystemClock, HostLoop {
    console <- Console
    clock <- Clock
    host <- Host
    with ping = Queue(capacity: 1), pong = Queue(capacity: 1), tasks = Tasks() {
      tasks.start(|| {
        loop next(goes: True) {
          ping.offer(goes)
          if pong.take() { next(host.goes()) }
        }
      })
      tasks.start(|| {
        loop next() {
          goes = ping.take()
          pong.offer(goes)
          if goes { next() }
        }
      })
      window = tasks.start(|| host.window())
      dialog = tasks.start(|| host.dialog())
      clock.sleep(40)
      console.print_line("slept")
      host.ask("dialog")
      dialog.join()
      clock.sleep(20)
      host.ask("window")
      window.join()
    }
    console.print_line("done")
  }
}
"##;

#[test]
fn loops_of_the_host_nest_and_leave_no_fiber_behind() {
    if !have_cc() {
        return;
    }
    let output = run_with_host("host-loops", NESTED_EMEL, NESTED_C);
    assert_eq!(text(&output.stderr), "");
    assert_eq!(
        text(&output.stdout),
        "window opens\ndialog opens\nslept\ndialog closes\nwindow closes\ndone\n"
    );
    assert_eq!(output.code, 0);
}

const ALONE_EMEL: &str = r##"import Std.Clock.{Clock, SystemClock}
import Std.Task

@external(c, "./host.c", "host_now")
suspend fn host_now() -> ()

effect Host {
  suspend fn now() -> ()
}

handler HostNow: Host {
  fn now() { host_now() }
}

fn main() {
  with HostNow, SystemClock {
    host <- Host
    _ = Task.timeout(20, || host.now())
  }
}
"##;

/// The host cannot run fibers, nor wait for what they wait for, from inside Emela code: in an
/// external function and in a callback of `em_on_cancel`, also when that is called on the spot.
#[test]
fn a_loop_of_the_host_does_not_begin_inside_emela_code() {
    if !have_cc() {
        return;
    }
    let places = [
        (
            "external",
            "void host_now(em_task *task) { CALL; em_complete_unit(task); }",
        ),
        (
            "cancel",
            "static void ends(em_task *task, void *ctx) { (void)ctx; CALL; em_complete_unit(task); }
static void never(em_task *task, void *ctx) { (void)ctx; em_complete_unit(task); }
void host_now(em_task *task) { em_on_cancel(task, ends, NULL); em_after(60000, task, never, NULL); }",
        ),
        (
            "cancelled-before",
            "static void ends(em_task *task, void *ctx) { (void)ctx; CALL; em_complete_unit(task); }
static void late(em_task *task, void *ctx) { (void)ctx; em_on_cancel(task, ends, NULL); }
void host_now(em_task *task) { em_after(60, task, late, NULL); em_after(60000, task, late, NULL); }",
        ),
    ];
    for (place, host) in places {
        for (function, call) in [
            ("em_run_ready", "em_run_ready()"),
            ("em_waits", "{ int64_t ms; em_waits(NULL, 0, &ms); }"),
        ] {
            let host = format!("#include \"emela.h\"\n\n{}\n", host.replace("CALL", call));
            let main = if place == "cancelled-before" {
                // The program goes on until the callback after the cancellation.
                ALONE_EMEL.replace(
                    "|| host.now())\n",
                    "|| host.now())\n    clock <- Clock\n    clock.sleep(200)\n",
                )
            } else {
                ALONE_EMEL.to_owned()
            };
            let output = run_with_host(&format!("host-loop-{place}-{function}"), &main, &host);
            assert_eq!(
                text(&output.stderr),
                format!("emela: {function} was called while Emela code is running\n"),
                "{place}"
            );
            assert_ne!(output.code, 0, "{place}");
        }
    }
}

/// What `em_waits` tells, and what one call of `em_run_ready` does.
const WAITS_C: &str = r#"#include <poll.h>
#include <pthread.h>
#include <stdio.h>
#include <unistd.h>

#include "emela.h"

static em_task *other = NULL;
static int ends[2];

void host_other(em_task *task) { other = task; }

/* What there is to wait for, with room for `cap` descriptors. */
static void show(size_t cap) {
  em_wait waits[8];
  for (int i = 0; i < 8; i++) waits[i].fd = -7;
  int64_t ms = 99;
  size_t n = em_waits(waits, cap, &ms);
  int written = 0;
  for (int i = 0; i < 8; i++) written += waits[i].fd != -7;
  printf("%zu, %d written", n, written);
  for (size_t i = 1; i < n && i < cap; i++) {
    printf(", %s", waits[i].fd == ends[0] && !waits[i].writes  ? "to read"
                   : waits[i].fd == ends[1] && waits[i].writes ? "to write"
                                                               : "another");
  }
  printf(", %s\n", ms < 0 ? "no timer" : ms == 0 ? "at once" : ms <= 60000 ? "later" : "too late");
}

static void timer(em_task *task, void *ctx) {
  (void)task;
  printf("timer %s\n", (const char *)ctx);
}

static void can_write(em_task *task, void *ctx) {
  (void)task;
  (void)ctx;
  printf("can write\n");
}

static void can_read(em_task *task, void *ctx) {
  (void)ctx;
  char c;
  if (read(ends[0], &c, 1) == 1) printf("can read %c\n", c);
  em_after(0, task, timer, "of the callback");
}

static void *complete(void *task) {
  em_complete_int(task, 7);
  return NULL;
}

static void its_loop(em_task *task, void *ctx) {
  (void)ctx;
  em_run_ready();
  show(8);
  if (pipe(ends) != 0) return;
  em_on_readable(ends[0], task, can_read, NULL);
  show(8);
  em_on_writable(ends[1], task, can_write, NULL);
  em_after(60000, task, timer, "too early");
  show(8);
  show(1);
  show(0);
  em_run_ready();
  show(8);
  /* The timer that the callback registers waits for the next iteration. */
  if (write(ends[1], "x", 1) != 1) return;
  em_run_ready();
  show(8);
  em_run_ready();
  show(8);
  /* In the order of their deadlines, and then in that of `em_after`. */
  em_after(2, task, timer, "3");
  em_after(1, task, timer, "1");
  em_after(1, task, timer, "2");
  poll(NULL, 0, 5);
  show(8);
  em_run_ready();
  /* Another thread completes a task: the first descriptor becomes readable. */
  em_wait first;
  int64_t ms;
  em_waits(&first, 1, &ms);
  struct pollfd fd = {first.fd, POLLIN, 0};
  printf("%d ready\n", poll(&fd, 1, 0));
  pthread_t thread;
  pthread_create(&thread, NULL, complete, other);
  printf("%d ready\n", poll(&fd, 1, 10000));
  pthread_join(thread, NULL);
  em_run_ready();
  printf("%d ready\n", poll(&fd, 1, 0));
  fflush(stdout);
  em_complete_unit(task);
}

void host_now(em_task *task) { em_after(0, task, its_loop, NULL); }
"#;

const WAITS_EMEL: &str = r##"import Std.Console.{Console, SystemConsole}
import Std.Task.{Tasks}

@external(c, "./host.c", "host_now")
suspend fn host_now() -> ()

@external(c, "./host.c", "host_other")
suspend fn host_other() -> Int

effect Host {
  suspend fn now() -> ()
  suspend fn other() -> Int
}

handler CHost: Host {
  fn now() { host_now() }
  fn other() { host_other() }
}

fn main() {
  with SystemConsole, CHost, tasks = Tasks() {
    console <- Console
    host <- Host
    tasks.start(|| {
      n = host.other()
      console.print_line("completed with #{n}")
    })
    host.now()
  }
}
"##;

#[test]
fn a_loop_of_the_host_knows_what_to_wait_for() {
    if !have_cc() {
        return;
    }
    let output = run_with_host("host-waits", WAITS_EMEL, WAITS_C);
    assert_eq!(text(&output.stderr), "");
    assert_eq!(
        text(&output.stdout),
        "1, 1 written, no timer
2, 2 written, to read, no timer
3, 3 written, to read, to write, later
3, 1 written, later
3, 0 written, later
can write
2, 2 written, to read, later
can read x
1, 1 written, at once
timer of the callback
1, 1 written, later
1, 1 written, at once
timer 1
timer 2
timer 3
0 ready
1 ready
completed with 7
0 ready
"
    );
    assert_eq!(output.code, 0);
}

/// Tasks that another thread completes while the host goes on calling `em_run_ready`. Its `write`,
/// which the runtime wakes the event loop with, is late on that thread, so that the completion is
/// taken before.
const WOKEN_C: &str = r#"#include <poll.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <sys/uio.h>
#include <time.h>
#include <unistd.h>

#include "emela.h"

static int64_t now(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return (int64_t)t.tv_sec * 1000 + t.tv_nsec / 1000000;
}

static atomic_int begun = 0, completed = 0;
static bool left = false;

static _Thread_local bool late = false;

ssize_t write(int fd, const void *bytes, size_t len) {
  if (late) nanosleep(&(struct timespec){0, 2000000}, NULL);
  struct iovec all = {(void *)bytes, len};
  return writev(fd, &all, 1);
}

static void *complete(void *task) {
  late = true;
  em_complete_unit(task);
  atomic_fetch_add(&completed, 1);
  return NULL;
}

void host_work(em_task *task) {
  pthread_t thread;
  atomic_fetch_add(&begun, 1);
  pthread_create(&thread, NULL, complete, task);
  pthread_detach(thread);
}

void host_leave(void) { left = true; }

static bool woken(void) {
  em_wait first;
  int64_t ms;
  if (em_waits(&first, 1, &ms) == 0) return false;
  struct pollfd fd = {first.fd, POLLIN, 0};
  return poll(&fd, 1, 0) > 0;
}

static void its_loop(em_task *task, void *ctx) {
  (void)ctx;
  int64_t end = now() + 20000;
  int kept = 0;
  while (em_run_ready() && !left && now() < end) {
    /* No thread is about to wake the event loop, and none begins to in the next call. */
    int before = atomic_load(&begun);
    if (atomic_load(&completed) != before) continue;
    if (em_run_ready() && atomic_load(&begun) == before && woken()) kept++;
  }
  printf("%d kept%s\n", kept, now() < end ? "" : ", too late");
  fflush(stdout);
  em_complete_unit(task);
}

void host_loop(em_task *task) { em_after(0, task, its_loop, NULL); }
"#;

const WOKEN_EMEL: &str = r##"import Std.Clock.{Clock, SystemClock}
import Std.Task.{Tasks}

@external(c, "./host.c", "host_loop")
suspend fn host_loop() -> ()

@external(c, "./host.c", "host_work")
suspend fn host_work() -> ()

@external(c, "./host.c", "host_leave")
fn host_leave() -> ()

effect Host {
  suspend fn run() -> ()
  suspend fn work() -> ()
  fn leave() -> ()
}

handler HostLoop: Host {
  fn run() { host_loop() }
  fn work() { host_work() }
  fn leave() { host_leave() }
}

fn main() {
  with SystemClock, HostLoop {
    clock <- Clock
    host <- Host
    with tasks = Tasks() {
      window = tasks.start(|| host.run())
      loop next(n: 3) {
        host.work()
        clock.sleep(20)
        if n > 1 { next(n - 1) }
      }
      host.leave()
      window.join()
    }
  }
}
"##;

/// `[ext.c-host]`: the first file descriptor of `em_waits` is readable when another thread completes
/// a task, and `em_run_ready` ends that. Otherwise a host that waits for it would not wait.
#[test]
fn a_loop_of_the_host_is_woken_once() {
    if !have_cc() {
        return;
    }
    let output = run_with_host("host-woken", WOKEN_EMEL, WOKEN_C);
    assert_eq!(text(&output.stderr), "");
    assert_eq!(text(&output.stdout), "0 kept\n");
    assert_eq!(output.code, 0);
}

/// The launch ends while the host is in a loop inside a loop.
const ENDS_C: &str = r#"#include <poll.h>
#include <stdio.h>
#include <stdlib.h>

#include "emela.h"

static void outside(const char *where) {
  em_wait wait = {-7, true};
  int64_t ms = 99;
  bool goes = em_run_ready();
  size_t n = em_waits(&wait, 1, &ms);
  printf("%s: %s, %zu, %d ms%s\n", where, goes ? "goes on" : "over", n, (int)ms,
         wait.fd == -7 ? "" : ", written");
  fflush(stdout);
}

static void after_main(void) { outside("exit"); }

static void its_loop(em_task *task, void *ctx) {
  const char *name = ctx;
  if (name[0] == 'o') em_after(0, task, its_loop, "inner");
  while (em_run_ready()) {
    em_wait waits[8];
    struct pollfd fds[8];
    int64_t ms;
    size_t n = em_waits(waits, 8, &ms);
    for (size_t i = 0; i < n; i++) {
      fds[i] = (struct pollfd){waits[i].fd, waits[i].writes ? POLLOUT : POLLIN, 0};
    }
    poll(fds, (nfds_t)n, (int)ms);
  }
  outside(name);
  if (name[0] == 'o') em_complete_unit(task);
}

void host_now(em_task *task) {
  atexit(after_main);
  em_after(0, task, its_loop, "outer");
}
"#;

#[test]
fn the_end_of_the_launch_ends_the_loops_of_the_host() {
    if !have_cc() {
        return;
    }
    let output = run_with_host("host-loop-ends", ALONE_EMEL, ENDS_C);
    assert_eq!(text(&output.stderr), "");
    assert_eq!(
        text(&output.stdout),
        "inner: over, 0, -1 ms\nouter: over, 0, -1 ms\nexit: over, 0, -1 ms\n"
    );
    assert_eq!(output.code, 0);
}

/// Both functions are for the thread of the runtime.
#[test]
fn a_loop_of_the_host_is_on_the_thread_of_the_runtime() {
    if !have_cc() {
        return;
    }
    for (function, call) in [
        ("em_run_ready", "em_run_ready()"),
        ("em_waits", "{ int64_t ms; em_waits(NULL, 0, &ms); }"),
    ] {
        let host = r#"#include <pthread.h>

#include "emela.h"

static void *elsewhere(void *ctx) {
  CALL;
  return ctx;
}

static void its_loop(em_task *task, void *ctx) {
  pthread_t thread;
  pthread_create(&thread, NULL, elsewhere, ctx);
  pthread_join(thread, NULL);
  em_complete_unit(task);
}

void host_now(em_task *task) { em_after(0, task, its_loop, NULL); }
"#
        .replace("CALL", call);
        let output = run_with_host(&format!("host-loop-thread-{function}"), ALONE_EMEL, &host);
        assert_eq!(
            text(&output.stderr),
            format!("emela: {function} was called outside the runtime's thread\n")
        );
        assert_ne!(output.code, 0);
    }
}

#[test]
fn suspend_externals_misbehaving() {
    if !have_cc() {
        return;
    }
    let (dir, input) = host_project("host-test");
    let options = TestOptions {
        out_dir: dir.join("out"),
        js_host: emela_driver::js_host_program(),
        filter: None,
        output: Output::Capture,
        reporter: emela_driver::Reporter::Plain,
        color: false,
    };
    let mut out = Vec::new();
    let (analysis, report) = test(
        &OsFs,
        &input,
        &mut LowerTests::default().with_target(Target::Native),
        &mut sanitized(),
        &options,
        |_| {},
        &mut out,
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(codes(&analysis), []);
    let results: Vec<(String, TestOutcome)> = report
        .unwrap()
        .results
        .into_iter()
        .map(|r| (r.name, r.outcome))
        .collect();
    let twice = |f: &str| format!("the task of external function `{f}` was completed twice");
    assert_eq!(
        results,
        [
            (
                "completed_twice".to_owned(),
                TestOutcome::Defect(twice("host_twice"))
            ),
            (
                "completed_twice_later".to_owned(),
                TestOutcome::Defect(twice("host_twice_later"))
            ),
            (
                "host_defect".to_owned(),
                TestOutcome::Defect("disk on fire".to_owned())
            ),
            ("abandoned".to_owned(), TestOutcome::Defect("the host will not complete `host_forgotten`\nnote: a task waits for `host_forgotten`".to_owned())),
            // The kept task was freed before the second completion (spec 12.6: exactly once).
            (
                "completed_again_from_a_callback".to_owned(),
                TestOutcome::Defect(twice("host_keep"))
            ),
            (
                "completed_again_from_a_thread".to_owned(),
                TestOutcome::Defect(twice("host_keep"))
            ),
            ("after_the_others".to_owned(), TestOutcome::Passed),
        ]
    );
}

/// A second completion that comes later, while the program waits with handlers open: `Slow` waits in
/// its release, and the release of `Broken` is a defect.
const TWICE_EMEL: &str = r##"import Std.Task.{Tasks}

@external(c, "./host.c", "host_double")
suspend fn host_double(n: Int, ms: Int) -> Int

@external(c, "./host.c", "host_twice_later")
suspend fn host_twice_later() -> Int

effect Host {
  suspend fn double(n: Int, ms: Int) -> Int
  suspend fn twice_later() -> Int
}

handler CHost: Host {
  fn double(n, ms) { host_double(n, ms) }
  fn twice_later() { host_twice_later() }
}

effect Open {
  fn name() -> String
}

handler Slow(text: String): Open {
  init(text: String) { Self(text:) }
  release {
    _ = host_double(1, 20)
    _ = dbg("released #{self.text}")
  }
  fn name() { self.text }
}

handler Broken(text: String): Open {
  init(text: String) { Self(text:) }
  release { panic("#{self.text} is stuck") }
  fn name() { self.text }
}

fn main() {
  with CHost, tasks = Tasks() {
    _ = tasks.start(|| {
      with Slow("in the task") {
        host <- Host
        host.double(2, 60000)
      }
    })
    with Slow("in the body") {
      with Broken("the inner one") {
        host <- Host
        _ = host.double(host.twice_later(), 60000)
        ()
      }
    }
  }
}
"##;

/// The defect of a second completion that comes later is one of the program (`[ext.c-host]`): what is
/// open is released before it ends (`[error.defect]`, `[dyn.with]`).
#[test]
fn a_late_second_completion_runs_the_releases() {
    if !have_cc() {
        return;
    }
    let (dir, input) = disk_project("host-twice", TWICE_EMEL, HOST_C);
    let options = RunOptions {
        out_dir: dir.join("out"),
        js_host: emela_driver::js_host_program(),
        args: Vec::new(),
        output: Output::Capture,
    };
    let (analysis, output) = run(
        &OsFs,
        &input,
        &mut Lower::default().with_target(Target::Native),
        &mut sanitized(),
        &options,
        |_, _| {},
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        crate::only_deprecations(&analysis),
        "{:?}",
        analysis.diagnostics
    );
    let output = output.unwrap();
    assert_eq!(
        text(&output.stderr),
        "\"released in the body\"\n\"released in the task\"\n\
         defect: the task of external function `host_twice_later` was completed twice\n\
         note: the release of handler Broken also failed: the inner one is stuck\n"
    );
    assert_eq!(text(&output.stdout), "cancelled 1\ncancelled 2\n");
    assert_eq!(output.code, 101);
}

/// Host code for [`timers_registered_in_turn_callbacks_wait_for_next_iteration`]: exercises timers
/// registered from `em_on_readable`, `em_on_writable`, `em_after`, and fibers resumed from
/// `em_loop_inbox` or an fd callback. Each case also registers a ready pipe fd alongside the 0 ms
/// timer: because a newly registered fd is only polled on the next turn (before that turn's
/// timers), seeing the new fd callback before the new timer proves the timer waited for the next
/// iteration (`[target.native.event-loop]`).
const TURN_TIMER_C: &str = r#"#define _POSIX_C_SOURCE 200809L
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

#include "emela.h"

static void make_ready_pipe(int fds[2]) {
  if (pipe(fds) != 0) abort();
  char b = 'x';
  if (write(fds[1], &b, 1) != 1) abort();
}

static void close_pipe(int fds[2]) {
  if (fds[0] >= 0) close(fds[0]);
  if (fds[1] >= 0) close(fds[1]);
  fds[0] = fds[1] = -1;
}

typedef struct probe_state {
  const char *label;
  int p1[2];
  int p2[2];
  int remaining;
} probe_state;

static void probe_step_done(em_task *task, probe_state *st) {
  if (--st->remaining == 0) {
    close_pipe(st->p1);
    close_pipe(st->p2);
    free(st);
    em_complete_unit(task);
  }
}

static void on_probe_fd(em_task *task, void *ctx) {
  probe_state *st = ctx;
  printf("%s:fd\n", st->label);
  probe_step_done(task, st);
}

static void on_probe_timer0(em_task *task, void *ctx) {
  probe_state *st = ctx;
  printf("%s:timer0\n", st->label);
  probe_step_done(task, st);
}

static void on_probe_timer_neg(em_task *task, void *ctx) {
  probe_state *st = ctx;
  printf("%s:timer_neg\n", st->label);
  probe_step_done(task, st);
}

static void on_readable_first(em_task *task, void *ctx) {
  probe_state *st = ctx;
  printf("readable:fd1\n");
  st->remaining = 3;
  em_after(0, task, on_probe_timer0, st);
  em_after(-1, task, on_probe_timer_neg, st);
  em_on_readable(st->p2[0], task, on_probe_fd, st);
}

void host_readable_registers_timer(em_task *task) {
  probe_state *st = malloc(sizeof *st);
  if (st == NULL) abort();
  st->label = "readable";
  make_ready_pipe(st->p1);
  make_ready_pipe(st->p2);
  st->remaining = 0;
  em_on_readable(st->p1[0], task, on_readable_first, st);
}

static void on_writable_first(em_task *task, void *ctx) {
  probe_state *st = ctx;
  printf("writable:fd1\n");
  st->remaining = 2;
  em_after(0, task, on_probe_timer0, st);
  em_on_writable(st->p2[1], task, on_probe_fd, st);
}

void host_writable_registers_timer(em_task *task) {
  probe_state *st = malloc(sizeof *st);
  if (st == NULL) abort();
  st->label = "writable";
  if (pipe(st->p1) != 0 || pipe(st->p2) != 0) abort();
  st->remaining = 0;
  em_on_writable(st->p1[1], task, on_writable_first, st);
}

static void on_due_timer(em_task *task, void *ctx) {
  const char *label = ctx;
  printf("%s\n", label);
  em_complete_unit(task);
}

void host_due_timer(const char *label, em_task *task) {
  /* `label` is kept alive by the runtime until the task is freed. */
  em_after(0, task, on_due_timer, (void *)label);
}

static void on_timer_first(em_task *task, void *ctx) {
  probe_state *st = ctx;
  printf("timer:t1\n");
  st->remaining = 2;
  em_after(0, task, on_probe_timer0, st);
  em_on_readable(st->p2[0], task, on_probe_fd, st);
}

void host_timer_registers_timer(em_task *task) {
  probe_state *st = malloc(sizeof *st);
  if (st == NULL) abort();
  st->label = "timer";
  st->p1[0] = st->p1[1] = -1;
  make_ready_pipe(st->p2);
  st->remaining = 0;
  em_after(0, task, on_timer_first, st);
}

static void never(em_task *task, void *ctx) {
  (void)task;
  (void)ctx;
}

static void *complete_from_thread(void *arg) {
  em_complete_unit((em_task *)arg);
  return NULL;
}

void host_from_thread(em_task *task) {
  em_after(60000, task, never, NULL);
  pthread_t thread;
  if (pthread_create(&thread, NULL, complete_from_thread, task) != 0) abort();
  pthread_detach(thread);
}

static void on_ready_complete(em_task *task, void *ctx) {
  int *fds = ctx;
  close_pipe(fds);
  free(fds);
  em_complete_unit(task);
}

void host_ready_fd_complete(em_task *task) {
  int *fds = malloc(2 * sizeof(int));
  if (fds == NULL) abort();
  make_ready_pipe(fds);
  em_on_readable(fds[0], task, on_ready_complete, fds);
}

void host_timer_and_ready_fd(const char *label, em_task *task) {
  probe_state *st = malloc(sizeof *st);
  if (st == NULL) abort();
  st->label = label;
  st->p1[0] = st->p1[1] = -1;
  make_ready_pipe(st->p2);
  st->remaining = 2;
  printf("%s:register\n", label);
  em_after(0, task, on_probe_timer0, st);
  em_on_readable(st->p2[0], task, on_probe_fd, st);
}
"#;

const TURN_TIMER_EMEL: &str = r##"import Std.Task.{Task}

@external(c, "./host.c", "host_readable_registers_timer")
suspend fn host_readable_registers_timer() -> ()

@external(c, "./host.c", "host_writable_registers_timer")
suspend fn host_writable_registers_timer() -> ()

@external(c, "./host.c", "host_due_timer")
suspend fn host_due_timer(label: String) -> ()

@external(c, "./host.c", "host_timer_registers_timer")
suspend fn host_timer_registers_timer() -> ()

@external(c, "./host.c", "host_from_thread")
suspend fn host_from_thread() -> ()

@external(c, "./host.c", "host_ready_fd_complete")
suspend fn host_ready_fd_complete() -> ()

@external(c, "./host.c", "host_timer_and_ready_fd")
suspend fn host_timer_and_ready_fd(label: String) -> ()

effect TurnHost {
  suspend fn readable_registers_timer() -> ()
  suspend fn writable_registers_timer() -> ()
  suspend fn due_timer(label: String) -> ()
  suspend fn timer_registers_timer() -> ()
  suspend fn from_thread() -> ()
  suspend fn ready_fd_complete() -> ()
  suspend fn timer_and_ready_fd(label: String) -> ()
}

handler CTurnHost: TurnHost {
  fn readable_registers_timer() { host_readable_registers_timer() }
  fn writable_registers_timer() { host_writable_registers_timer() }
  fn due_timer(label) { host_due_timer(label) }
  fn timer_registers_timer() { host_timer_registers_timer() }
  fn from_thread() { host_from_thread() }
  fn ready_fd_complete() { host_ready_fd_complete() }
  fn timer_and_ready_fd(label) { host_timer_and_ready_fd(label) }
}

fn main() {
  with CTurnHost {
    with host = TurnHost {
      _ = Task.all([|| host.readable_registers_timer(), || host.due_timer("readable:existing")])
      host.writable_registers_timer()
      host.from_thread()
      host.timer_and_ready_fd("inbox")
      host.ready_fd_complete()
      host.timer_and_ready_fd("fd_resumed")
      _ = Task.all([|| host.timer_registers_timer(), || host.due_timer("timer:existing")])
      ()
    }
  }
}
"##;

#[test]
fn timers_registered_in_turn_callbacks_wait_for_next_iteration() {
    if !have_cc() {
        return;
    }
    let (dir, input) = disk_project("turn-timer", TURN_TIMER_EMEL, TURN_TIMER_C);
    let options = RunOptions {
        out_dir: dir.join("out"),
        js_host: emela_driver::js_host_program(),
        args: Vec::new(),
        output: Output::Capture,
    };
    let (analysis, output) = run(
        &OsFs,
        &input,
        &mut Lower::default().with_target(Target::Native),
        &mut sanitized(),
        &options,
        |_, _| {},
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(codes(&analysis), []);
    let output = output.unwrap();
    assert_eq!(text(&output.stderr), "");
    assert_eq!(output.code, 0);
    assert_eq!(
        text(&output.stdout),
        concat!(
            "readable:fd1\n",
            "readable:existing\n",
            "readable:fd\n",
            "readable:timer0\n",
            "readable:timer_neg\n",
            "writable:fd1\n",
            "writable:fd\n",
            "writable:timer0\n",
            "inbox:register\n",
            "inbox:fd\n",
            "inbox:timer0\n",
            "fd_resumed:register\n",
            "fd_resumed:fd\n",
            "fd_resumed:timer0\n",
            "timer:t1\n",
            "timer:existing\n",
            "timer:fd\n",
            "timer:timer0\n",
        )
    );
}

/// Host code for [`turn_stops_firing_callbacks_once_run_ends`]: when an earlier event in the same
/// `em_loop_turn` ends the launch (from `em_on_readable`, `em_after`, or `em_loop_inbox`),
/// remaining ready fd and due timer registrations are discarded instead of firing (`[ext.c-host]`).
const RUN_OVER_TURN_C: &str = r#"#define _POSIX_C_SOURCE 200809L
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

#include "emela.h"

static void make_ready_pipe(int fds[2]) {
  if (pipe(fds) != 0) abort();
  char b = 'x';
  if (write(fds[1], &b, 1) != 1) abort();
}

static void on_finish_fd(em_task *task, void *ctx) {
  int *fds = ctx;
  close(fds[0]);
  close(fds[1]);
  free(fds);
  em_complete_unit(task);
}

void host_finish_fd(em_task *task) {
  int *fds = malloc(2 * sizeof(int));
  if (fds == NULL) abort();
  make_ready_pipe(fds);
  em_on_readable(fds[0], task, on_finish_fd, fds);
}

static void on_finish_timer(em_task *task, void *ctx) {
  (void)ctx;
  em_complete_unit(task);
}

void host_finish_timer(em_task *task) {
  em_after(0, task, on_finish_timer, NULL);
}

static void *complete_from_worker(void *arg) {
  em_complete_unit((em_task *)arg);
  return NULL;
}

static void never_cb(em_task *task, void *ctx) {
  (void)task;
  (void)ctx;
}

void host_finish_inbox(em_task *task) {
  em_after(60000, task, never_cb, NULL);
  pthread_t thread;
  if (pthread_create(&thread, NULL, complete_from_worker, task) != 0) abort();
  /* Joining guarantees the completion is already queued in the inbox before the turn starts. */
  if (pthread_join(thread, NULL) != 0) abort();
}

static void on_linger_fd(em_task *task, void *ctx) {
  (void)task;
  fprintf(stderr, "unexpected fd callback after run ended: %s\n", (const char *)ctx);
  fflush(stderr);
  abort();
}

static void on_linger_timer(em_task *task, void *ctx) {
  (void)task;
  fprintf(stderr, "unexpected timer callback after run ended: %s\n", (const char *)ctx);
  fflush(stderr);
  abort();
}

static void on_linger_cancel(em_task *task, void *ctx) {
  (void)task;
  int *fds = ctx;
  /* Close the pipe without completing synchronously (modeling an async cancellation). */
  close(fds[0]);
  close(fds[1]);
  free(fds);
}

void host_linger_fd_and_timer(const char *label, em_task *task) {
  int *fds = malloc(2 * sizeof(int));
  if (fds == NULL) abort();
  make_ready_pipe(fds);
  em_on_cancel(task, on_linger_cancel, fds);
  em_on_readable(fds[0], task, on_linger_fd, (void *)label);
  em_after(0, task, on_linger_timer, (void *)label);
}

void host_linger_timer(const char *label, em_task *task) {
  em_after(0, task, on_linger_timer, (void *)label);
}
"#;

const RUN_OVER_TURN_EMEL: &str = r##"import Std.Task.{Task}

@external(c, "./host.c", "host_finish_fd")
suspend fn host_finish_fd() -> ()

@external(c, "./host.c", "host_finish_timer")
suspend fn host_finish_timer() -> ()

@external(c, "./host.c", "host_finish_inbox")
suspend fn host_finish_inbox() -> ()

@external(c, "./host.c", "host_linger_fd_and_timer")
suspend fn host_linger_fd_and_timer(label: String) -> ()

@external(c, "./host.c", "host_linger_timer")
suspend fn host_linger_timer(label: String) -> ()

effect RunOverHost {
  suspend fn finish_fd() -> ()
  suspend fn finish_timer() -> ()
  suspend fn finish_inbox() -> ()
  suspend fn linger_fd_and_timer(label: String) -> ()
  suspend fn linger_timer(label: String) -> ()
}

handler CRunOverHost: RunOverHost {
  fn finish_fd() { host_finish_fd() }
  fn finish_timer() { host_finish_timer() }
  fn finish_inbox() { host_finish_inbox() }
  fn linger_fd_and_timer(label) { host_linger_fd_and_timer(label) }
  fn linger_timer(label) { host_linger_timer(label) }
}

@test
fn fd_end_discards_remaining_fd_and_timer() {
  with CRunOverHost {
    host <- RunOverHost
    _ = Task.race([|| host.finish_fd(), || host.linger_fd_and_timer("from_fd")])
    ()
  }
}

@test
fn timer_end_discards_remaining_timer() {
  with CRunOverHost {
    host <- RunOverHost
    _ = Task.race([|| host.finish_timer(), || host.linger_timer("from_timer")])
    ()
  }
}

@test
fn inbox_end_discards_remaining_fd_and_timer() {
  with CRunOverHost {
    host <- RunOverHost
    _ = Task.race([|| host.finish_inbox(), || host.linger_fd_and_timer("from_inbox")])
    ()
  }
}
"##;

#[test]
fn turn_stops_firing_callbacks_once_run_ends() {
    if !have_cc() {
        return;
    }
    let (dir, input) = disk_project("run-over-turn", RUN_OVER_TURN_EMEL, RUN_OVER_TURN_C);
    let options = TestOptions {
        out_dir: dir.join("out"),
        js_host: emela_driver::js_host_program(),
        filter: None,
        output: Output::Capture,
        reporter: emela_driver::Reporter::Plain,
        color: false,
    };
    let mut out = Vec::new();
    let (analysis, report) = test(
        &OsFs,
        &input,
        &mut LowerTests::default().with_target(Target::Native),
        &mut sanitized(),
        &options,
        |_| {},
        &mut out,
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(codes(&analysis), []);
    let report = report.unwrap();
    assert_eq!(text(&report.stderr), "");
    let results: Vec<(String, TestOutcome)> = report
        .results
        .into_iter()
        .map(|r| (r.name, r.outcome))
        .collect();
    assert_eq!(
        results,
        [
            (
                "fd_end_discards_remaining_fd_and_timer".to_owned(),
                TestOutcome::Passed
            ),
            (
                "timer_end_discards_remaining_timer".to_owned(),
                TestOutcome::Passed
            ),
            (
                "inbox_end_discards_remaining_fd_and_timer".to_owned(),
                TestOutcome::Passed
            ),
        ]
    );
}

/// The host side of [`EXPORT_EMEL`]: a constructor calls the exports before main starts, so the
/// first call starts the runtime, and `host_calls_back` calls one while main runs.
const EXPORT_C: &str = r#"#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

int32_t add(int32_t a, int32_t b);
int32_t add_again(int32_t a, int32_t b);
char *greet(const char *name);
bool is_even(int32_t n);
int64_t widen(int32_t n);
uint32_t next_word(uint32_t n);
uint8_t next_byte(uint8_t n);
uint64_t halve_long(uint64_t n);
void *keep(void *h);
void tick(void);

__attribute__((constructor)) static void before_main(void) {
  printf("%d %d\n", add(2, 3), add_again(4, 5));
  char *s = greet("c\xff");
  printf("%s\n", s);
  free(s);
  int x = 7;
  printf("%d %d %lld %d\n", is_even(3), is_even(4), (long long)widen(3), keep(&x) == &x);
  printf("%lu %u %llu\n", (unsigned long)next_word(4294967294u), (unsigned)next_byte(255),
         (unsigned long long)halve_long(18446744073709551615ull));
  fflush(stdout);
  tick();
}

int32_t host_calls_back(int32_t n) { return add(n, 1); }
"#;

const EXPORT_EMEL: &str = r##"@external
type Handle

@export(c, "add")
@export(c, "add_again")
fn add(a: Int, b: Int) -> Int { a + b }

@export(c, "greet")
fn greet(name: String) -> String { "hello, #{name}" }

@export(c, "is_even")
fn is_even(n: Int) -> Bool { n % 2 == 0 }

@export(c, "widen")
fn widen(n: Int) -> Int64 { Int64.from_int(n) }

@export(c, "next_word")
fn next_word(n: UInt) -> UInt { n + 1 }

@export(c, "next_byte")
fn next_byte(n: UInt8) -> UInt8 { n + 1 }

@export(c, "halve_long")
fn halve_long(n: UInt64) -> UInt64 { n / 2 }

@export(c, "keep")
fn keep(h: Handle) -> Handle { h }

@export(c, "tick")
fn tick() -> () {
  dbg("tick")
  ()
}

@external(c, "./host.c", "host_calls_back")
pure fn host_calls_back(n: Int) -> Int

fn main() {
  dbg("main")
  dbg(host_calls_back(1))
  ()
}
"##;

/// `[target.native.export]`: each `@export(c, "name")` is a function with external linkage and the
/// prototype of `[ext.boundary]`, the unsigned types as `uint8_t`, `uint32_t` and `uint64_t` with
/// the values above 2^31 and 2^63 intact. Called before main, the first call starts the runtime.
/// Called while a launch is running on the same thread (here, from a host function main called),
/// it is a defect.
#[test]
fn exported_functions_are_called_from_c() {
    if !have_cc() {
        return;
    }
    let dir = out_dir("export-project");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("Pome.toml"), "").unwrap();
    std::fs::write(dir.join("src/main.emel"), EXPORT_EMEL).unwrap();
    std::fs::write(dir.join("src/host.c"), EXPORT_C).unwrap();
    let input = Input::resolve(&OsFs, &dir).unwrap();
    let options = RunOptions {
        out_dir: dir.join("out"),
        js_host: emela_driver::js_host_program(),
        args: Vec::new(),
        output: Output::Capture,
    };
    let (analysis, output) = run(
        &OsFs,
        &input,
        &mut Lower::default().with_target(Target::Native),
        &mut leak_checked(),
        &options,
        |_, _| {},
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(codes(&analysis), []);
    let output = output.unwrap();
    assert_eq!(
        text(&output.stdout),
        "5 9\nhello, c\u{fffd}\n0 1 3 1\n4294967295 0 9223372036854775807\n"
    );
    assert_eq!(
        text(&output.stderr),
        "\"tick\"\n\"main\"\ndefect: exported function `add` was called while Emela code is running\n"
    );
    assert_eq!(output.code, 101);
}

/// The host side of [`BYTES_EMEL`]: external functions that take and return Bytes
/// (`[ext.boundary]`), and `suspend fn` ones that complete with `em_complete_bytes`
/// (`[ext.c-host]`).
const BYTES_C: &str = r#"#define _POSIX_C_SOURCE 200809L
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "emela.h"

/* The empty Bytes may come as NULL with a length of 0. */
int32_t host_sum(const uint8_t *data, size_t len) {
  int32_t sum = 0;
  for (size_t i = 0; i < len; i++) sum += data[i];
  return sum;
}

/* A Bytes takes two C parameters in its position. */
int32_t host_sizes(const uint8_t *a, size_t a_len, const char *s, const uint8_t *b, size_t b_len) {
  (void)a;
  (void)b;
  return (int32_t)(a_len * 100 + strlen(s) * 10 + b_len);
}

static em_bytes reversed(const uint8_t *data, size_t len) {
  em_bytes r = {NULL, len};
  if (len == 0) return r;
  r.data = malloc(len);
  for (size_t i = 0; i < len; i++) r.data[i] = data[len - 1 - i];
  return r;
}

em_bytes host_reverse(const uint8_t *data, size_t len) { return reversed(data, len); }

em_bytes host_empty(void) {
  em_bytes r = {NULL, 0};
  return r;
}

em_bytes host_null(void) {
  em_bytes r = {NULL, 3};
  return r;
}

/* The runtime frees `data` although it rejects the length. */
em_bytes host_huge(void) {
  em_bytes r = {malloc(1), (size_t)INT32_MAX + 1};
  return r;
}

/* Completes in place. */
void host_reverse_now(const uint8_t *data, size_t len, em_task *task) {
  em_bytes r = reversed(data, len);
  em_complete_bytes(task, r.data, r.len);
}

static void never(em_task *task, void *ctx) {
  (void)task;
  (void)ctx;
}

static void pause_ms(long ms) {
  struct timespec ts = {0, ms * 1000000};
  nanosleep(&ts, NULL);
}

typedef struct job {
  em_task *task;
  const uint8_t *data;
  size_t len;
  const char *s;
} job;

static void start(void *(*work)(void *), em_task *task, const uint8_t *data, size_t len, const char *s) {
  em_after(60000, task, never, NULL);
  job *j = malloc(sizeof *j);
  j->task = task;
  j->data = data;
  j->len = len;
  j->s = s;
  pthread_t thread;
  pthread_create(&thread, NULL, work, j);
  pthread_detach(thread);
}

/* Reads the bytes on another thread, after the C function has returned. */
static void *reverse_work(void *arg) {
  job *j = arg;
  pause_ms(20);
  em_bytes r = reversed(j->data, j->len);
  em_complete_bytes(j->task, r.data, r.len);
  free(j);
  return NULL;
}

void host_reverse_threaded(const uint8_t *data, size_t len, em_task *task) {
  start(reverse_work, task, data, len, NULL);
}

static pthread_mutex_t held_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t held_cond = PTHREAD_COND_INITIALIZER;
static bool released = false;
static bool read_done = false;
static char held[64] = "";
static em_task *held_waiter = NULL;

/* Waits for `host_release`, then reads what `host_hold` was given and completes both tasks, that
 * of `host_hold` first: the program ends once `host_held` completes, and a task still running
 * then holds its parameters. */
static void *hold_work(void *arg) {
  job *j = arg;
  pthread_mutex_lock(&held_lock);
  while (!released) pthread_cond_wait(&held_cond, &held_lock);
  snprintf(held, sizeof held, "%.*s %s", (int)j->len, (const char *)j->data, j->s);
  pthread_mutex_unlock(&held_lock);
  em_complete_unit(j->task);
  pthread_mutex_lock(&held_lock);
  read_done = true;
  em_task *waiter = held_waiter;
  pthread_mutex_unlock(&held_lock);
  if (waiter != NULL) em_complete_string(waiter, strdup(held));
  free(j);
  return NULL;
}

/* Ignores the interruption of the waiting fiber, and reads the bytes and the string on another
 * thread after it, once `host_release` lets it. */
void host_hold(const uint8_t *data, size_t len, const char *s, em_task *task) {
  start(hold_work, task, data, len, s);
}

void host_release(void) {
  pthread_mutex_lock(&held_lock);
  released = true;
  pthread_cond_broadcast(&held_cond);
  pthread_mutex_unlock(&held_lock);
}

static void *held_work(void *arg) {
  em_complete_string(arg, strdup(held));
  return NULL;
}

/* Completes with what the thread of `host_hold` read, once it has read it. It completes on
 * another thread, after the task of `host_hold` (completions from other threads are delivered in
 * the order they came): a completion in place could end the program while that task still holds
 * its parameters. */
void host_held(em_task *task) {
  em_after(60000, task, never, NULL);
  pthread_mutex_lock(&held_lock);
  if (read_done) {
    pthread_mutex_unlock(&held_lock);
    pthread_t thread;
    pthread_create(&thread, NULL, held_work, task);
    pthread_detach(thread);
    return;
  }
  held_waiter = task;
  pthread_mutex_unlock(&held_lock);
}

void host_null_now(em_task *task) { em_complete_bytes(task, NULL, 2); }

static void huge(em_task *task, void *ctx) {
  (void)ctx;
  em_complete_bytes(task, malloc(1), (size_t)INT32_MAX + 1);
}

void host_huge_later(em_task *task) { em_after(1, task, huge, NULL); }

/* The runtime frees `data` although the completion does not match. */
void host_bytes_for_string(em_task *task) { em_complete_bytes(task, malloc(2), 2); }
"#;

const BYTES_EMEL: &str = r##"import Std.Bytes.{Bytes}
import Std.Clock.{SystemClock}
import Std.Console.{Console, SystemConsole}
import Std.Task.{Task}

@external(c, "./host.c", "host_sum")
pure fn host_sum(b: Bytes) -> Int

@external(c, "./host.c", "host_sizes")
pure fn host_sizes(a: Bytes, s: String, b: Bytes) -> Int

@external(c, "./host.c", "host_reverse")
pure fn host_reverse(b: Bytes) -> Bytes

@external(c, "./host.c", "host_empty")
pure fn host_empty() -> Bytes

@external(c, "./host.c", "host_null")
pure fn host_null() -> Bytes

@external(c, "./host.c", "host_huge")
pure fn host_huge() -> Bytes

@external(c, "./host.c", "host_release")
pure fn host_release() -> ()

@external(c, "./host.c", "host_held")
suspend fn host_held() -> String

@external(c, "./host.c", "host_reverse_now")
suspend fn host_reverse_now(b: Bytes) -> Bytes

@external(c, "./host.c", "host_reverse_threaded")
suspend fn host_reverse_threaded(b: Bytes) -> Bytes

@external(c, "./host.c", "host_hold")
suspend fn host_hold(b: Bytes, s: String) -> ()

@external(c, "./host.c", "host_null_now")
suspend fn host_null_now() -> Bytes

@external(c, "./host.c", "host_huge_later")
suspend fn host_huge_later() -> Bytes

@external(c, "./host.c", "host_bytes_for_string")
suspend fn host_bytes_for_string() -> String

effect Host {
  suspend fn reverse_now(b: Bytes) -> Bytes
  suspend fn reverse_threaded(b: Bytes) -> Bytes
  suspend fn hold(b: Bytes, s: String) -> ()
  suspend fn held() -> String
  suspend fn null_now() -> Bytes
  suspend fn huge_later() -> Bytes
  suspend fn bytes_for_string() -> String
}

handler CHost: Host {
  fn reverse_now(b) { host_reverse_now(b) }
  fn reverse_threaded(b) { host_reverse_threaded(b) }
  fn hold(b, s) { host_hold(b, s) }
  fn held() { host_held() }
  fn null_now() { host_null_now() }
  fn huge_later() { host_huge_later() }
  fn bytes_for_string() { host_bytes_for_string() }
}

fn main() {
  with SystemConsole, SystemClock, CHost {
    console <- Console
    with host = Host {
      console.print_line("#{host_sum(Bytes.hex("0102ff"))} #{host_sum(Bytes.empty())}")
      console.print_line("#{host_sizes(Bytes.hex("0102"), "abc", Bytes.empty())}")
      console.print_line(Bytes.to_hex(host_reverse(Bytes.hex("010203"))))
      console.print_line("#{Bytes.size(host_empty())} #{Bytes.size(host_reverse(Bytes.empty()))}")
      console.print_line(Bytes.to_hex(host.reverse_now(Bytes.hex("0a0b"))))
      console.print_line(Bytes.to_hex(host.reverse_threaded(Bytes.hex("0a0b0c"))))
      n = host_sum(Bytes.hex("07"))
      console.print_line(
        "#{Task.timeout(10, || host.hold(Bytes.encode_utf8("bytes #{n}"), "string #{n}"))}"
      )
      # Values of the same sizes as the ones the interrupted call was given, made after the
      # interruption and before the host reads those.
      other_string = "string #{n + 1}"
      other_bytes = Bytes.encode_utf8("bytes #{n + 1}")
      host_release()
      console.print_line(host.held())
      console.print_line("#{String.byte_size(other_string)} #{Bytes.size(other_bytes)}")
    }
  }
}

@test
fn returned_null() {
  assert Bytes.size(host_null()) == 3
}

@test
fn returned_too_many() {
  assert Bytes.size(host_huge()) == 1
}

@test
fn completed_with_null() {
  host <- Host
  with CHost { assert Bytes.size(host.null_now()) == 2 }
}

@test
fn completed_with_too_many() {
  host <- Host
  with CHost { assert Bytes.size(host.huge_later()) == 1 }
}

@test
fn completed_with_bytes_for_a_string() {
  host <- Host
  with CHost { assert host.bytes_for_string() == "" }
}
"##;

/// `[ext.boundary]`, `[ext.c-host]`: a Bytes parameter is a pointer and a length, a returned Bytes
/// an `em_bytes` that the runtime copies and frees, and an external `suspend fn` completes with
/// `em_complete_bytes`. The bytes and the string of a `suspend fn`'s parameters stay valid until
/// its task completes, after the waiting fiber has been interrupted too.
#[test]
fn bytes_cross_to_c() {
    if !have_cc() {
        return;
    }
    let (dir, input) = disk_project("bytes-run", BYTES_EMEL, BYTES_C);
    let options = RunOptions {
        out_dir: dir.join("out"),
        js_host: emela_driver::js_host_program(),
        args: Vec::new(),
        output: Output::Capture,
    };
    let (analysis, output) = run(
        &OsFs,
        &input,
        &mut Lower::default().with_target(Target::Native),
        &mut sanitized(),
        &options,
        |_, _| {},
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(codes(&analysis), []);
    let output = output.unwrap();
    assert_eq!(text(&output.stderr), "");
    assert_eq!(
        text(&output.stdout),
        "258 0\n230\n030201\n0 0\n0b0a\n0c0b0a\nNone\nbytes 7 string 7\n8 7\n"
    );
    assert_eq!(output.code, 0);
}

/// `[ext.boundary]`, `[ext.c-host]`: a NULL `data` with a length, and a length above 2^31 - 1,
/// are defects, returned or passed to `em_complete_bytes`; so is `em_complete_bytes` for a
/// function that does not return Bytes. The runtime frees `data` in each case (the leak check).
#[test]
fn bytes_from_c_misbehaving() {
    if !have_cc() {
        return;
    }
    let (dir, input) = disk_project("bytes-test", BYTES_EMEL, BYTES_C);
    let options = TestOptions {
        out_dir: dir.join("out"),
        js_host: emela_driver::js_host_program(),
        filter: None,
        output: Output::Capture,
        reporter: emela_driver::Reporter::Plain,
        color: false,
    };
    let mut out = Vec::new();
    let (analysis, report) = test(
        &OsFs,
        &input,
        &mut LowerTests::default().with_target(Target::Native),
        &mut sanitized(),
        &options,
        |_| {},
        &mut out,
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(codes(&analysis), []);
    let results: Vec<(String, TestOutcome)> = report
        .unwrap()
        .results
        .into_iter()
        .map(|r| (r.name, r.outcome))
        .collect();
    let defect = |name: &str, message: String| (name.to_owned(), TestOutcome::Defect(message));
    let null = |f: &str| format!("external function `{f}` returned NULL");
    let many =
        |f: &str| format!("external function `{f}` returned more bytes than a Bytes can hold");
    assert_eq!(
        results,
        [
            defect("returned_null", null("host_null")),
            defect("returned_too_many", many("host_huge")),
            defect("completed_with_null", null("host_null_now")),
            defect("completed_with_too_many", many("host_huge_later")),
            defect(
                "completed_with_bytes_for_a_string",
                "external function `host_bytes_for_string` was completed with `em_complete_bytes`, which does not match its return type".to_owned()
            ),
        ]
    );
}

/// The host side of [`BYTES_EXPORT_EMEL`]: a constructor calls the exports before main starts,
/// then `LAST`, which is replaced by a call that is a defect of the launch, or by nothing.
const BYTES_EXPORT_C: &str = r#"#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

#include "emela.h"

int32_t size(const uint8_t *data, size_t len);
em_bytes twice(const uint8_t *data, size_t len);
em_bytes nothing(void);

__attribute__((constructor)) static void before_main(void) {
  uint8_t b[] = {1, 2, 0};
  em_bytes r = twice(b, 3);
  for (size_t i = 0; i < r.len; i++) printf("%02x", r.data[i]);
  printf("\n");
  free(r.data);
  printf("%d %d\n", size(b, 3), size(NULL, 0));
  em_bytes e = nothing();
  printf("%d %d\n", (int)e.len, e.data == NULL);
  fflush(stdout);
  LAST;
}

/* Links this file into the program. */
void host_main(void) {}
"#;

const BYTES_EXPORT_EMEL: &str = r##"import Std.Bytes.{Bytes}

@export(c, "size")
fn size(b: Bytes) -> Int { Bytes.size(b) }

@export(c, "twice")
fn twice(b: Bytes) -> Bytes { Bytes.append(b, b) }

@export(c, "nothing")
fn nothing() -> Bytes { Bytes.empty() }

@external(c, "./host.c", "host_main")
pure fn host_main() -> ()

fn main() {
  dbg("main")
  host_main()
}
"##;

/// `[target.native.export]`: an exported fn takes a Bytes as `const uint8_t *data, size_t len` and
/// returns an `em_bytes` the host frees (NULL `data` for no bytes). A NULL `data` with a length,
/// and a length above 2^31 - 1, are defects of the launch.
#[test]
fn exported_functions_take_and_return_bytes() {
    if !have_cc() {
        return;
    }
    let cases = [
        ("", 0, "\"main\"\n"),
        (
            "size(NULL, 2)",
            101,
            "defect: exported function `size` was given NULL\n",
        ),
        (
            "size(b, (size_t)INT32_MAX + 1)",
            101,
            "defect: exported function `size` was given more bytes than a Bytes can hold\n",
        ),
    ];
    for (i, (last, code, stderr)) in cases.into_iter().enumerate() {
        let host = BYTES_EXPORT_C.replace("LAST", if last.is_empty() { "(void)0" } else { last });
        let (dir, input) = disk_project(&format!("bytes-export-{i}"), BYTES_EXPORT_EMEL, &host);
        let options = RunOptions {
            out_dir: dir.join("out"),
            js_host: emela_driver::js_host_program(),
            args: Vec::new(),
            output: Output::Capture,
        };
        let (analysis, output) = run(
            &OsFs,
            &input,
            &mut Lower::default().with_target(Target::Native),
            &mut sanitized(),
            &options,
            |_, _| {},
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(codes(&analysis), []);
        let output = output.unwrap();
        assert_eq!(text(&output.stdout), "010200010200\n3 0\n0 1\n", "{last}");
        assert_eq!(text(&output.stderr), stderr, "{last}");
        assert_eq!(output.code, code, "{last}");
    }
}

/// `cached_runtime_object_in` compiles `emela_runtime.c` with both the fixed compiler flags and
/// the trailing flags, stores the object on disk under its deterministic key, and reuses it on a
/// second call; `CoreC::with_runtime_object` links that object instead of `emela_runtime.c`.
#[test]
fn runtime_object_reuses_disk_cache_and_passes_all_flags() {
    if !have_cc() {
        return;
    }
    let (real_cc, base_flags) = emela_driver::cc_command();
    let dir = out_dir("runtime-cache-reuse");
    std::fs::create_dir_all(&dir).unwrap();
    let cache = dir.join("cache");
    let log = dir.join("invocations.log");
    let wrapper = dir.join("wrap-cc");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
            log.display(),
            real_cc.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut flags = base_flags;
    flags.push("-DEMELA_LEAK_CHECK".to_owned());
    let flag_refs: Vec<&str> = flags.iter().map(String::as_str).collect();
    let (fs, input) = project("fn main() {\n  dbg(40 + 2)\n  ()\n}\n");

    let obj1 = crate::c_common::cached_runtime_object_in(&wrapper, &flags, &cache);
    let version = Command::new(&wrapper).arg("--version").output().unwrap();
    let expected_name = format!(
        "runtime-{:016x}.o",
        crate::c_common::cache_key(
            &wrapper,
            &version.stdout,
            &version.stderr,
            &emela_driver::CC_FLAGS,
            &flags,
            &emela_codegen_c::RUNTIME_FILES,
        )
    );
    assert_eq!(obj1.file_name().unwrap().to_str().unwrap(), expected_name);

    let out1 = dir.join("out1");
    let (analysis, entry) = build(
        &fs,
        &input,
        &mut Lower::default().with_target(Target::Native),
        &mut CoreC::with_cc(&wrapper, &flag_refs).with_runtime_object(&obj1),
        &out1,
    );
    assert_eq!(codes(&analysis), []);
    let exe = entry.unwrap();
    let ran = Command::new(&exe).output().unwrap();
    assert!(ran.status.success());
    assert_eq!(text(&ran.stderr), "42\n");

    // Second call hits the disk cache without invoking `cc -c` again.
    let obj2 = crate::c_common::cached_runtime_object_in(&wrapper, &flags, &cache);
    assert_eq!(obj2, obj1);
    let out2 = dir.join("out2");
    let (analysis, _) = build(
        &fs,
        &input,
        &mut Lower::default().with_target(Target::Native),
        &mut CoreC::with_cc(&wrapper, &flag_refs).with_runtime_object(&obj2),
        &out2,
    );
    assert_eq!(codes(&analysis), []);

    let lines: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    let compiles: Vec<&String> = lines
        .iter()
        .filter(|l| l.contains(" -c ") && l.contains("emela_runtime.c"))
        .collect();
    assert_eq!(
        compiles.len(),
        1,
        "expected one cached runtime compile: {lines:#?}"
    );
    for required in [
        "-std=c11",
        "-O2",
        "-ffp-contract=off",
        "-fno-strict-aliasing",
        "-pthread",
        "-DEMELA_LEAK_CHECK",
    ] {
        assert!(
            compiles[0].split_whitespace().any(|arg| arg == required),
            "cached runtime compile missed `{required}`: {}",
            compiles[0]
        );
    }

    let links: Vec<&String> = lines.iter().filter(|l| l.contains(" -o main ")).collect();
    assert_eq!(links.len(), 2, "expected two link invocations: {lines:#?}");
    let obj_str = obj1.to_string_lossy();
    for link in links {
        assert!(
            link.contains(obj_str.as_ref()),
            "link did not use cached object `{obj_str}`: {link}"
        );
        assert!(
            !link.contains("emela_runtime.c"),
            "link still compiled emela_runtime.c: {link}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Different trailing flags and different compiler `--version` outputs produce distinct cached
/// runtime objects.
#[test]
fn runtime_cache_separates_flags_and_compiler_version() {
    if !have_cc() {
        return;
    }
    let (real_cc, base_flags) = emela_driver::cc_command();
    let dir = out_dir("runtime-cache-keys");
    std::fs::create_dir_all(&dir).unwrap();
    let cache = dir.join("cache");
    let ver_file = dir.join("version.txt");
    std::fs::write(&ver_file, "fake-cc 1.0\n").unwrap();
    let wrapper = dir.join("ver-cc");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then cat '{}'; exit 0; fi\nexec '{}' \"$@\"\n",
            ver_file.display(),
            real_cc.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();

    let obj_plain = crate::c_common::cached_runtime_object_in(&wrapper, &base_flags, &cache);

    let mut with_leak = base_flags.clone();
    with_leak.push("-DEMELA_LEAK_CHECK".to_owned());
    let obj_leak = crate::c_common::cached_runtime_object_in(&wrapper, &with_leak, &cache);
    assert_ne!(obj_plain, obj_leak);

    std::fs::write(&ver_file, "fake-cc 2.0\n").unwrap();
    let obj_v2 = crate::c_common::cached_runtime_object_in(&wrapper, &base_flags, &cache);
    assert_ne!(obj_plain, obj_v2);
    assert_ne!(obj_leak, obj_v2);

    let objects: Vec<_> = std::fs::read_dir(&cache)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "o"))
        .collect();
    assert_eq!(objects.len(), 3, "{objects:?}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// `cache_key` depends on every input (including the runtime sources and compiler version) and on
/// nothing process-specific such as a PID or random seed.
#[test]
fn runtime_cache_key_changes_with_every_input_and_is_process_independent() {
    use std::hash::{DefaultHasher, Hash, Hasher};

    let cc = Path::new("cc");
    let v_out = b"gcc 14.0";
    let v_err = b"";
    let cc_flags = ["-std=c11", "-O2"];
    let flags = vec!["-DEMELA_LEAK_CHECK".to_owned()];
    let files = [
        ("rt.c", "int em_rt(void) { return 0; }"),
        ("rt.h", "int em_rt(void);"),
    ];

    let base = crate::c_common::cache_key(cc, v_out, v_err, &cc_flags, &flags, &files);

    // Must match a plain hash of only the explicit inputs, so no PID or random state can enter.
    let mut expected = DefaultHasher::new();
    cc.hash(&mut expected);
    v_out.hash(&mut expected);
    v_err.hash(&mut expected);
    cc_flags.as_slice().hash(&mut expected);
    flags.as_slice().hash(&mut expected);
    files.as_slice().hash(&mut expected);
    assert_eq!(base, expected.finish());

    assert_ne!(
        base,
        crate::c_common::cache_key(Path::new("clang"), v_out, v_err, &cc_flags, &flags, &files)
    );
    assert_ne!(
        base,
        crate::c_common::cache_key(cc, b"gcc 15.0", v_err, &cc_flags, &flags, &files)
    );
    assert_ne!(
        base,
        crate::c_common::cache_key(cc, v_out, b"warn", &cc_flags, &flags, &files)
    );
    assert_ne!(
        base,
        crate::c_common::cache_key(cc, v_out, v_err, &["-std=c11", "-O0"], &flags, &files)
    );
    assert_ne!(
        base,
        crate::c_common::cache_key(cc, v_out, v_err, &cc_flags, &[], &files)
    );
    for changed in [
        [("rt.c", "changed"), files[1]],
        [files[0], ("rt.h", "changed")],
        [files[0], ("renamed.h", files[1].1)],
    ] {
        assert_ne!(
            base,
            crate::c_common::cache_key(cc, v_out, v_err, &cc_flags, &flags, &changed)
        );
    }
}

/// Profiling builds ignore `CoreC::with_runtime_object` and compile `emela_runtime.c` in one
/// invocation with the profiling flags.
#[test]
fn profiling_ignores_runtime_object() {
    if !have_cc() {
        return;
    }
    let (real_cc, base_flags) = emela_driver::cc_command();
    let dir = out_dir("runtime-cache-profile");
    std::fs::create_dir_all(&dir).unwrap();
    let cache = dir.join("cache");
    let log = dir.join("invocations.log");
    let wrapper = dir.join("wrap-cc");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
            log.display(),
            real_cc.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();

    let obj = crate::c_common::cached_runtime_object_in(&wrapper, &base_flags, &cache);
    let before = std::fs::read_to_string(&log).unwrap().lines().count();
    let base: Vec<&str> = base_flags.iter().map(String::as_str).collect();
    let (fs, input) = project("fn main() {\n  dbg(1)\n  ()\n}\n");
    let out = dir.join("out");
    let (analysis, _) = build(
        &fs,
        &input,
        &mut Lower::default().with_target(Target::Native),
        &mut CoreC::with_cc(&wrapper, &base)
            .with_runtime_object(&obj)
            .with_profiling(true),
        &out,
    );
    assert_eq!(codes(&analysis), []);

    let after: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .skip(before)
        .map(str::to_owned)
        .collect();
    assert_eq!(
        after.len(),
        1,
        "profiling must compile in one invocation: {after:#?}"
    );
    assert!(after[0].contains("emela_runtime.c"), "{after:#?}");
    assert!(
        !after[0].contains(obj.to_string_lossy().as_ref()),
        "profiling must not link the cached object: {after:#?}"
    );
    assert!(
        after[0].contains("-fno-omit-frame-pointer"),
        "profiling flags missing: {after:#?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
