//! Freed objects go back to the allocator: a program that keeps making and dropping the same
//! objects runs in a fixed amount of linear memory. Each program here runs under a memory limit
//! far below what it allocates in total. Skipped without `wasmtime`.
//!
//! In this backend a program that exhausts its memory ends abruptly. The runtime checks the
//! result of `memory.grow` and traps before moving the bump pointer, so the end of the program is
//! not an out-of-bounds store past the memory. A reservation made from `cabi_realloc` traps
//! without writing its line, because the host can forbid a blocking call inside the callback.

use crate::common;

use common::*;
use emela_codegen_wasm::WasmOptions;
use wasmparser::{Operator, Parser, Payload};

/// The linear memory each program may grow to: six 64 KiB pages.
const LIMIT: u32 = 6 * 65536;

/// Runs `src` with linear memory limited to [`LIMIT`], expecting it to finish with `stderr`.
fn run_limited(name: &str, src: &str, stderr: &str) {
    let Some(_) = wasmtime() else { return };
    let bytes = compile_checked(src);
    let run = run_bytes_with_command(&out_dir(name), &bytes, |command| {
        command.arg("-W").arg(format!("max-memory-size={LIMIT}"));
        // The guest must see `memory.grow` return -1 and run its own failure path, not take a
        // host-side trap from the limit.
        command.arg("-W").arg("trap-on-grow-failure=n");
    });
    assert_eq!(run.code, 0, "{name}: {}", run.stderr);
    assert_eq!(run.stderr, stderr, "{name}");
}

#[test]
fn dropping_a_closure_frees_what_it_captured() {
    // Each round drops a closure whose environment holds a list of 100 cells: the cells are freed
    // after the environment, not only the environment itself.
    run_limited(
        "memory-closure",
        r#"
fn make(n: Int) -> fn() -> Int {
  xs = List.map(List.range(0, n), |i| i * 2)
  || List.length(xs)
}

fn rounds(n: Int, total: Int) -> Int {
  if n == 0 {
    total
  } else {
    f = make(100)
    rounds(n - 1, total + f())
  }
}

fn main() {
  dbg(rounds(2000, 0))
}
"#,
        "200000\n",
    );
}

#[test]
fn small_blocks_cross_the_bin_boundary() {
    // The allocator keeps one bin per block size up to 256 bytes. A string of 220 bytes needs a
    // 256-byte block (the last bin); 221 bytes needs 264 (the first-fit list). Freeing and
    // reusing both sizes in one loop checks that a block keeps its own class and that a block
    // from one list is never handed out for the other.
    run_limited(
        "memory-bin-boundary",
        r#"
fn make(n: Int) -> Int {
  s = String.join(List.map(List.range(0, n), |_| "x"), "")
  String.length(s)
}

fn rounds(k: Int, total: Int) -> Int {
  if k == 0 {
    total
  } else {
    rounds(k - 1, total + make(220) + make(221) + make(300))
  }
}

fn main() {
  dbg(rounds(2000, 0))
}
"#,
        "1482000\n",
    );
}

#[test]
fn a_finished_operation_call_frees_its_record() {
    // A `suspend fn` operation call makes a perform record and its resume function; both are
    // freed once the call returns. The name of the operation for diagnostics is not built unless
    // a diagnostic is produced.
    run_limited(
        "memory-operation",
        r#"
effect Retry {
  suspend fn go() -> Int
}

handler Retrying: Retry {
  fn go() {
    1
  }
}

fn ten() -> Int uses { Retry } {
  retry <- Retry
  retry.go() + retry.go() + retry.go() + retry.go() + retry.go() + retry.go() + retry.go() + retry.go() + retry.go() + retry.go()
}

fn rounds(n: Int, total: Int) -> Int uses { Retry } {
  if n == 0 {
    total
  } else {
    rounds(n - 1, total + ten())
  }
}

fn main() {
  with Retrying {
    dbg(rounds(1000, 0))
  }
}
"#,
        "10000\n",
    );
}

#[test]
fn a_sleeping_operation_call_reuses_its_memory() {
    // A call that sleeps also makes frames and a queued continuation, of other sizes than the
    // perform record; a block reused for a smaller object is given back whole.
    run_limited(
        "memory-sleeping-operation",
        r#"
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

effect Retry {
  suspend fn go() -> Int
}

handler Retrying: Retry {
  fn go() {
    clock <- Clock
    clock.sleep(1)
    1
  }
}

fn rounds(n: Int, total: Int) -> Int uses { Retry } {
  if n == 0 {
    total
  } else {
    retry <- Retry
    rounds(n - 1, total + retry.go())
  }
}

fn main() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  State.run(start, || {
    with TestClock {
      with Retrying {
        dbg(rounds(4000, 0))
      }
    }
  })
}
"#,
        "4000\n",
    );
}

#[test]
fn attempts_free_their_exits_and_causes() {
    // Each round makes an `Exit` of every kind, a `Cause` with its error or defect and the text of
    // the cause, in place and across a suspension (the attempt's frame); all of them are freed.
    run_limited(
        "memory-attempt",
        r#"
import Std.Exit.{Exit, Success, Failure}
import Std.Cause.{Cause}
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

error Boom(text: String) derive Show

fn length[A, E](e: Exit[A, E]) -> Int {
  e match {
    Success(_) -> 1
    Failure(c) -> String.length(Cause.to_string(c))
  }
}

fn round(i: Int) -> Int uses { Clock } {
  a = length(Exit.attempt(|| "value #{i}"))
  b = length(Exit.attempt(|| fail Boom(text: "boom #{i}")))
  c = length(Exit.attempt(|| panic("bad #{i}")))
  d = length(Exit.attempt(|| {
    clock <- Clock
    clock.sleep(1)
    fail Boom(text: "late #{i}")
  }))
  e = Exit.attempt(|| fail Boom(text: "again #{i}")) match {
    Success(_) -> 0
    Failure(cause) -> Cause.raise(cause)
  } escape { Boom(text) -> String.length(text) }
  a + b + c + d + e
}

fn rounds(n: Int, total: Int) -> Int uses { Clock } {
  if n == 0 { total } else { rounds(n - 1, total + round(n % 10)) }
}

fn main() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  State.run(start, || {
    with TestClock {
      dbg(rounds(3000, 0))
    }
  })
}
"#,
        "225000\n",
    );
}

#[test]
fn interpolating_a_list_stays_in_linear_memory() {
    // Structural `show$List` collects the shown elements and joins them in one pass with
    // `List.join` instead of concatenating onto an accumulator on every element (#960): repeating
    // interpolation, `inspect`, and a derived `Show` over a 1000-element list stays within
    // `LIMIT` and matches `xs.show()`.
    run_limited(
        "memory-show-list",
        r##"
type Wrap(xs: List[Int])
  derive Show

type Plain(n: Int)

fn rounds(n: Int, xs: List[Int], total: Int) -> Int {
  if n == 0 {
    total
  } else {
    a = "#{xs}"
    b = inspect(xs)
    c = Wrap(xs:).show()
    ok = if a == b && c == "Wrap(xs: #{a})" { 1 } else { 0 }
    rounds(n - 1, xs, total + ok + String.length(a))
  }
}

fn main() {
  xs = List.range(0, 1000)
  assert "#{[]}" == "[]"
  assert "#{[42]}" == "[42]"
  assert "#{[(), ()]}" == "[(), ()]"
  assert "#{["a", "b\"c"]}" == "[\"a\", \"b\\\"c\"]"
  assert "#{[[1, 2], [], [3]]}" == "[[1, 2], [], [3]]"
  assert "#{xs}" == xs.show()
  dbg([Plain(n: 1), Plain(n: 2)])
  dbg(rounds(20, xs, 0))
}
"##,
        "[Plain(n: 1), Plain(n: 2)]\n97820\n",
    );
}

/// The core module inside the component: its function imports in index order, the operators of
/// each defined function body, the initial `i32` value of each global, and the static data.
struct CoreModule<'a> {
    imports: Vec<(&'a str, &'a str)>,
    bodies: Vec<Vec<Operator<'a>>>,
    globals: Vec<Option<i32>>,
    data: Vec<u8>,
}

/// The value of a `ConstExpr` that is a single `i32.const`.
fn const_i32(init: &wasmparser::ConstExpr<'_>) -> Option<i32> {
    match init.get_operators_reader().into_iter().next()?.ok()? {
        Operator::I32Const { value } => Some(value),
        _ => None,
    }
}

/// Appends the function imports of one import group, in index order.
fn push_imports<'a>(imports: &mut Vec<(&'a str, &'a str)>, group: wasmparser::Imports<'a>) {
    match group {
        wasmparser::Imports::Single(_, import) => {
            if matches!(import.ty, wasmparser::TypeRef::Func(_)) {
                imports.push((import.module, import.name));
            }
        }
        wasmparser::Imports::Compact1 { module, items } => {
            for item in items {
                let item = item.expect("the import parses");
                if matches!(item.ty, wasmparser::TypeRef::Func(_)) {
                    imports.push((module, item.name));
                }
            }
        }
        wasmparser::Imports::Compact2 { module, ty, names } => {
            if matches!(ty, wasmparser::TypeRef::Func(_)) {
                for name in names {
                    imports.push((module, name.expect("the import name parses")));
                }
            }
        }
    }
}

fn core_module<'a>(bytes: &'a [u8]) -> CoreModule<'a> {
    let mut imports = Vec::new();
    let mut bodies = Vec::new();
    let mut globals = Vec::new();
    let mut data = None;
    let mut in_main = false;
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.expect("wasm should parse") {
            // The component nests its main module first; the shim and fixup modules after it have
            // their own index spaces.
            Payload::ModuleSection { .. } => in_main = true,
            Payload::End(_) if in_main => break,
            _ if !in_main => {}
            Payload::ImportSection(section) => {
                for group in section {
                    push_imports(&mut imports, group.expect("the imports parse"));
                }
            }
            Payload::GlobalSection(section) => {
                for global in section {
                    globals.push(const_i32(&global.expect("the global parses").init_expr));
                }
            }
            Payload::DataSection(section) => {
                let segment = section
                    .into_iter()
                    .next()
                    .expect("the data section has a segment")
                    .expect("the data segment parses");
                data = Some(segment.data.to_vec());
            }
            Payload::CodeSectionEntry(body) => bodies.push(
                body.get_operators_reader()
                    .expect("the body parses")
                    .into_iter()
                    .map(|op| op.expect("the operator parses"))
                    .collect(),
            ),
            _ => {}
        }
    }
    CoreModule {
        imports,
        bodies,
        globals,
        data: data.expect("the core module has a data section"),
    }
}

#[test]
fn a_record_with_many_references_is_taken_apart_in_a_call() {
    // Each round takes a string out of the record `p` twice. The first time the round still holds
    // `p`: the record stays whole, and its string is not overwritten by those of `q`. The second
    // time is the last use of `p`: the runtime frees the cell and the other three strings.
    const SRC: &str = r##"
type Parts(a: String, b: String, c: String, d: String)

fn parts(n: Int, dots: Int) -> Parts {
  turned(Parts("a#{n}", "b#{n}", "c#{n}", "d#{n}"), dots)
}

fn turned(p: Parts, n: Int) -> Parts {
  if n == 0 { p } else { turned(Parts(p.b, p.c, p.d, "#{p.a}."), n - 1) }
}

fn last(p: Parts, n: Int) -> String {
  if n == 0 { p.c } else { last(turned(p, 1), n - 1) }
}

fn rounds(n: Int, right: Int) -> Int {
  if n == 0 {
    right
  } else {
    p = parts(n, 4)
    first = last(p, n / 100000) == "c#{n}."
    q = parts(n + 10000, 4)
    second = last(p, 4) == "c#{n}.."
    third = last(q, 1) == "d#{n + 10000}."
    rounds(n - 1, if first && second && third { right + 1 } else { right })
  }
}

fn main() {
  dbg(rounds(20000, 0))
}
"##;
    let bytes = compile_checked(SRC);
    assert!(
        core_module(&bytes).bodies.iter().any(|ops| {
            // The slot is emptied before the cell is freed.
            ops.windows(5).any(|ops| {
                matches!(
                    ops,
                    [
                        Operator::LocalGet { local_index: 0 },
                        Operator::LocalGet { local_index: 1 },
                        Operator::I32Add,
                        Operator::I32Const { value: 0 },
                        Operator::I32Store { .. },
                    ]
                )
            })
        }),
        "the module has no function that takes a slot out"
    );
    if wasmtime().is_some() {
        let run = run_limited_bytes("memory-unpack", &bytes);
        assert_eq!((run.code, run.stderr.as_str()), (0, "20000\n"));
    }
}

#[test]
fn heap_reservation_checks_the_grow_and_traps_before_moving_the_heap() {
    // In this backend an allocation failure is an abrupt end of the program, not a defect. The
    // bump pointer must not move past the end of the memory, or the next store traps with an
    // unrelated out-of-bounds error instead of the runtime's own trap.
    // `Env` emits `cabi_realloc`, so both reservations (the writing one and the quiet one) are in
    // the module.
    let output = to_output(
        r#"
import Std.Env.{Env, SystemEnv}

fn main() {
  with SystemEnv {
    env <- Env
    dbg(env.get("EMELA_TEST"))
  }
}
"#,
    );
    wasmparser::validate(&output.module).expect("the module is valid");
    let core = core_module(&output.module);
    let heap_body = core
        .bodies
        .iter()
        .position(|ops| {
            ops.iter()
                .any(|op| matches!(op, Operator::MemoryGrow { .. }))
        })
        .expect("the runtime reserves the heap with `memory.grow`");
    let ops = &core.bodies[heap_body];
    let heap_index = core.imports.len() as u32 + u32::try_from(heap_body).unwrap();

    // `write_stderr` is the function that calls the stderr stream's `write-via-stream`.
    let stderr_write = core
        .imports
        .iter()
        .position(|(module, name)| module.contains("stderr") && *name == "write-via-stream")
        .expect("the runtime imports the stderr stream") as u32;
    let write_stderr = u32::try_from(
        core.bodies
            .iter()
            .position(|body| {
                body.iter()
                    .any(|op| matches!(op, Operator::Call { function_index } if *function_index == stderr_write))
            })
            .expect("the runtime has a wrapper for the stderr stream"),
    )
    .unwrap()
        + core.imports.len() as u32;

    // `end` is a 64-bit sum, so an end past 4 GiB is refused rather than wrapped. The first
    // check is `end > u32::MAX`.
    let max = ops
        .iter()
        .position(|op| matches!(op, Operator::I64Const { value } if *value == i64::from(u32::MAX)))
        .expect("the reservation refuses an end past 4 GiB");
    assert_eq!(
        ops.get(max - 1),
        Some(&Operator::LocalGet { local_index: 0 })
    );
    assert_eq!(ops.get(max + 1), Some(&Operator::I64GtU));

    // The heap only grows: an end below `G_HEAP` is a wrapped caller arithmetic and is refused
    // too, so `G_HEAP` is never set back to a small value.
    let wrapped = ops
        .iter()
        .position(|op| matches!(op, Operator::I64LtU))
        .expect("the reservation refuses an end below the heap");
    assert_eq!(
        ops.get(wrapped - 3),
        Some(&Operator::LocalGet { local_index: 0 })
    );
    assert!(matches!(
        ops.get(wrapped - 2),
        Some(Operator::GlobalGet { .. })
    ));
    assert_eq!(ops.get(wrapped - 1), Some(&Operator::I64ExtendI32U));

    // The memory size in bytes is computed in i64. At 65536 pages it is 2^32, which i32 would
    // wrap to 0 and take for exhausted memory.
    let size = ops
        .iter()
        .position(|op| matches!(op, Operator::MemorySize { .. }))
        .expect("the reservation reads the memory size");
    assert_eq!(ops.get(size + 1), Some(&Operator::I64ExtendI32U));
    assert_eq!(
        ops.get(size + 2),
        Some(&Operator::I64Const { value: 65536 })
    );
    assert_eq!(ops.get(size + 3), Some(&Operator::I64Mul));
    assert_eq!(
        ops.get(size + 4),
        Some(&Operator::LocalSet { local_index: 2 })
    );
    assert_eq!(
        ops.get(size + 5),
        Some(&Operator::LocalGet { local_index: 0 })
    );
    assert_eq!(
        ops.get(size + 6),
        Some(&Operator::LocalGet { local_index: 2 })
    );
    assert_eq!(
        ops.get(size + 7),
        Some(&Operator::I64GtU),
        "`end` is compared with the memory size as unsigned 64-bit, including the end == bytes page boundary"
    );
    assert!(matches!(ops.get(size + 8), Some(Operator::If { .. })));

    let grow = ops
        .iter()
        .position(|op| matches!(op, Operator::MemoryGrow { .. }))
        .expect("the reservation grows the memory");
    assert_eq!(
        ops.get(grow + 1),
        Some(&Operator::I32Const { value: -1 }),
        "the result of `memory.grow` is compared with -1"
    );
    assert_eq!(ops.get(grow + 2), Some(&Operator::I32Eq));
    assert!(matches!(ops.get(grow + 3), Some(Operator::If { .. })));

    // The failure branch first checks `quiet`: a reservation from `cabi_realloc` traps without
    // writing, because a blocking call can be forbidden inside the host's callback.
    let quiet = grow + 4;
    assert_eq!(
        ops.get(quiet),
        Some(&Operator::LocalGet { local_index: 1 }),
        "the failed grow does not check the quiet flag"
    );
    assert!(matches!(ops.get(quiet + 1), Some(Operator::If { .. })));
    assert_eq!(ops.get(quiet + 2), Some(&Operator::Unreachable));
    assert_eq!(ops.get(quiet + 3), Some(&Operator::End));

    // With `quiet` zero the failure writes the message through `write_stderr(ptr, len)` and then
    // traps.
    let written = (quiet..)
        .find(|&i| {
            matches!(ops.get(i), Some(Operator::Call { function_index }) if *function_index == write_stderr)
        })
        .expect("the failure does not write the message");
    let (ptr, len) = match (ops.get(written - 2), ops.get(written - 1)) {
        (Some(Operator::I32Const { value: ptr }), Some(Operator::I32Const { value: len })) => {
            (*ptr, *len)
        }
        other => panic!("the failed grow does not write the message: {other:?}"),
    };
    assert_eq!(ops.get(written + 1), Some(&Operator::Unreachable));
    assert_eq!(
        usize::try_from(len).expect("the length is not negative"),
        b"emela: out of memory\n".len()
    );
    let start = usize::try_from(ptr).expect("the pointer is not negative");
    assert_eq!(
        &core.data[start..start + len as usize],
        b"emela: out of memory\n",
        "the message is not at the pointer the failure passes"
    );

    // `G_HEAP` is the global initialised to `heap_base`. Neither failure path moves it; the only
    // set after `memory.grow` is the successful reservation at the end.
    let heap_global = u32::try_from(
        core.globals
            .iter()
            .position(|init| *init == Some(output.layout.heap_base as i32))
            .expect("a global holds `heap_base`"),
    )
    .unwrap();
    let sets: Vec<u32> = ops[grow..]
        .iter()
        .filter_map(|op| match op {
            Operator::GlobalSet { global_index } => Some(*global_index),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![heap_global],
        "the reservation moves a different global after the grow: {ops:?}"
    );

    // `alloc` asks for the line (quiet = 0); `cabi_realloc` asks for the quiet trap (quiet = 1).
    let mut quiet_args = Vec::new();
    for body in &core.bodies {
        for (i, op) in body.iter().enumerate() {
            if matches!(op, Operator::Call { function_index } if *function_index == heap_index) {
                quiet_args.push(match body.get(i - 1) {
                    Some(Operator::I32Const { value }) => *value,
                    other => {
                        panic!("the reservation does not get a constant quiet flag: {other:?}")
                    }
                });
            }
        }
    }
    quiet_args.sort_unstable();
    assert_eq!(
        quiet_args,
        vec![0, 1],
        "the reservations do not ask for both the line and the quiet trap"
    );
}

#[test]
fn exhausting_the_memory_ends_the_program_abruptly() {
    let Some(_) = wasmtime() else { return };
    // A million cells do not fit in 1 MiB, and the list is never dropped.
    let bytes = compile_checked(
        r#"
fn main() {
  xs = List.range(0, 1000000)
  dbg(List.length(xs))
}
"#,
    );
    let run = run_bytes_with_command(&out_dir("memory-exhaustion"), &bytes, |command| {
        command.arg("-W").arg("max-memory-size=1048576");
        command.arg("-W").arg("trap-on-grow-failure=n");
    });
    // The exit code and the trap text are implementation-defined. What the backend guarantees is
    // that the program does not finish, and that the failure comes from its own check.
    assert_ne!(run.code, 0, "the program finished: {}", run.stderr);
    assert!(
        !run.stderr.contains("1000000"),
        "the program printed the list length instead of exhausting memory: {}",
        run.stderr
    );
    assert!(
        run.stderr.contains("emela: out of memory"),
        "the failure is not reported by the runtime: {}",
        run.stderr
    );
}

/// A cause with a note is raised many times (`[task.cause]`), and nothing of that is kept.
#[test]
fn raising_a_noted_failure_again_keeps_nothing() {
    let Some(_) = wasmtime() else { return };
    let bytes = compile_checked(
        r#"
import Std.Cause
import Std.Exit
import Std.Exit.{Exit, Failure, Success}
import Std.Queue.{Queue, QueueClosed}
import Std.Task.{Tasks}

error Boom(id: Int, tags: List[String]) derive Show

effect Mark {
  fn mark() -> ()
}

handler Bad: Mark {
  fn mark() { () }
  release { panic("release") }
}

fn again[A, E](exit: Exit[A, E]) -> A fails E {
  exit match {
    Success(value) -> value
    Failure(cause) -> Cause.raise(cause)
  }
}

fn repeat(n: Int, exit: Exit[(), Boom]) -> () {
  if n > 0 {
    again(exit) escape { Boom(_, _) -> () }
    repeat(n - 1, exit)
  } else {
    ()
  }
}

fn main() {
  with never = Queue[Int](capacity: 1) {
    noted = Exit.attempt(|| {
      with tasks = Tasks() {
        tasks.start(|| with Bad() { never.take() escape { QueueClosed -> 0 } })
        tasks.start(|| fail Boom(id: 1, tags: ["t"])).join()
      }
    })
    repeat(12000, noted)
    noted match {
      Success(_)     -> dbg("Success")
      Failure(cause) -> dbg(Cause.to_string(cause))
    }
    ()
  }
}
"#,
    );
    let run = run_bytes_with_command(&out_dir("memory-raise-again"), &bytes, |command| {
        command.arg("-W").arg("max-memory-size=524288");
    });
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (
            0,
            "\"error: Boom(id: 1, tags: [\\\"t\\\"])\\nnote: another task also failed: defect: release\"\n"
        )
    );
}

#[test]
fn exit_attempt_does_not_catch_an_allocation_failure() {
    let Some(_) = wasmtime() else { return };
    // In this backend the attempt cannot make the program continue: the runtime traps before any
    // defect or error value reaches it. Nothing after the attempt runs.
    let bytes = compile_checked(
        r#"
import Std.Exit

fn main() {
  e = Exit.attempt(|| {
    xs = List.range(0, 1000000)
    dbg(List.length(xs))
  })
  dbg("after")
}
"#,
    );
    let run = run_bytes_with_command(&out_dir("memory-exhaustion-attempt"), &bytes, |command| {
        command.arg("-W").arg("max-memory-size=1048576");
        command.arg("-W").arg("trap-on-grow-failure=n");
    });
    assert_ne!(run.code, 0, "the program finished: {}", run.stderr);
    assert!(
        run.stderr.contains("emela: out of memory"),
        "the failure is not reported by the runtime: {}",
        run.stderr
    );
    assert!(
        !run.stderr.contains("after"),
        "the attempt let the program continue: {}",
        run.stderr
    );
}

#[test]
fn an_allocation_failure_in_cabi_realloc_traps_without_writing() {
    let Some(_) = wasmtime() else { return };
    // `get-environment` makes the host copy every variable into the guest through `cabi_realloc`.
    // The host can forbid a blocking call inside that callback, so a failed reservation there
    // traps without writing the out-of-memory line. The program must not continue either way.
    let bytes = compile_checked(
        r#"
import Std.Env.{Env, SystemEnv}

fn main() {
  dbg("before")
  with SystemEnv {
    env <- Env
    dbg(env.get("EMELA_TEST_HUGE_0"))
  }
  dbg("after")
}
"#,
    );
    // Pass the values through the child process environment and inherit them by name (`--env NAME`),
    // rather than `--env NAME=VALUE`: Windows caps a command line at 32,767 UTF-16 code units, and
    // each value stays below 32 KiB so `GetEnvironmentVariableW` can read it.
    let value = "x".repeat(25 * 1024);
    let names: Vec<String> = (0..32).map(|i| format!("EMELA_TEST_HUGE_{i}")).collect();
    let run = run_bytes_with_command(
        &out_dir("memory-exhaustion-cabi-realloc"),
        &bytes,
        |command| {
            command.arg("-W").arg("max-memory-size=524288");
            command.arg("-W").arg("trap-on-grow-failure=n");
            for name in &names {
                command.env(name, &value);
                command.arg("--env").arg(name);
            }
        },
    );
    // The exit code and the trap text are implementation-defined. The quiet path must not write
    // the line, and the program must not finish.
    assert_ne!(run.code, 0, "the program finished: {}", run.stderr);
    assert!(
        run.stderr.contains("before"),
        "the component did not start, or the failure came before the host call: {}",
        run.stderr
    );
    assert!(
        !run.stderr.contains("emela: out of memory"),
        "the quiet reservation wrote the line: {}",
        run.stderr
    );
    assert!(
        !run.stderr.contains("Some(") && !run.stderr.contains("after"),
        "the program continued after the failed allocation: {}",
        run.stderr
    );
}

#[test]
fn a_map_range_past_the_largest_array_is_out_of_memory() {
    let Some(_) = wasmtime() else { return };
    // `hi - lo` is up to 2^32 and is computed in 64 bits. In an i32 the count would wrap, and so
    // would `alloc`'s byte size at 2^29 elements: `array_new` would hand out a tiny block with a
    // negative length, and the fill loop would write past it. A count that no wasm32 array can
    // hold ends as out of memory instead (issue #494).
    let bytes = compile_checked(
        r#"
import Std.Array.{Array}

fn main() {
  dbg("before")
  xs = Array.from_list(List.map(List.range(0, 2147483647), |i| i))
  dbg(Array.size(xs))
}
"#,
    );
    let run = run_bytes(&out_dir("memory-map-range-count"), &bytes);
    // The exit code and the trap text are implementation-defined. What the backend guarantees is
    // that the count is rejected instead of wrapping into a small block.
    assert_ne!(run.code, 0, "the program finished: {}", run.stderr);
    assert!(
        !run.stderr.contains("2147483647"),
        "the program printed the array size instead of failing: {}",
        run.stderr
    );
    assert!(
        run.stderr.contains("emela: out of memory"),
        "the count is not rejected as out of memory: {}",
        run.stderr
    );
}

#[test]
fn short_lived_fibers_reuse_their_records() {
    // Fifty scopes of twenty children each: every child, its handle, its join request and its
    // frames are freed when the scope ends, so a thousand fibers run in the fixed memory. The
    // run below eight times this size fits the same six pages; a per-fiber leak makes it fail.
    run_limited(
        "memory-fibers",
        r#"
import Std.Task.{Task, Tasks}

fn round(i: Int) -> Int uses { Async } {
  with tasks = Tasks() {
    hs = List.map(List.range(0, 20), |j| tasks.start(|| i + j))
    List.fold(hs, 0, |acc, h| acc + h.join())
  }
}

fn rounds(n: Int, total: Int) -> Int uses { Async } {
  if n == 0 { total } else { rounds(n - 1, total + round(n % 10)) }
}

fn main() -> () uses { Async } {
  dbg(rounds(50, 0))
  ()
}
"#,
        "14000\n",
    );
}

#[test]
fn many_short_lived_fibers_keep_the_same_bound() {
    // Eight times the rounds of the test above with no growth in the bound: a fiber record, its
    // join request and its frames are freed when the scope ends, so the run stays in six pages.
    run_limited(
        "memory-many-fibers",
        r#"
import Std.Task.{Task, Tasks}

fn round(i: Int) -> Int uses { Async } {
  with tasks = Tasks() {
    hs = List.map(List.range(0, 20), |j| tasks.start(|| i + j))
    List.fold(hs, 0, |acc, h| acc + h.join())
  }
}

fn rounds(n: Int, total: Int) -> Int uses { Async } {
  if n == 0 { total } else { rounds(n - 1, total + round(n % 10)) }
}

fn main() -> () uses { Async } {
  dbg(rounds(400, 0))
  ()
}
"#,
        "112000\n",
    );
}

#[test]
fn suspended_children_reuse_their_records() {
    // Every child suspends before it returns, so the begin job's reference to it is the one the
    // suspension keeps alive; releasing it at the suspension keeps the run in the same six pages.
    run_limited(
        "memory-suspended-fibers",
        r#"
import Std.Task.{Task, Tasks}
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

fn round(i: Int) -> Int uses { Async, Clock } {
  with tasks = Tasks() {
    hs = List.map(List.range(0, 20), |j| {
      tasks.start(|| {
        clock <- Clock
        clock.sleep(1)
        i + j
      })
    })
    List.fold(hs, 0, |acc, h| acc + h.join())
  }
}

fn rounds(n: Int, total: Int) -> Int uses { Async, Clock } {
  if n == 0 { total } else { rounds(n - 1, total + round(n % 10)) }
}

fn main() -> () uses { Async } {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  State.run(start, || {
    with TestClock {
      dbg(rounds(400, 0))
      ()
    }
  })
  ()
}
"#,
        "112000\n",
    );
}

#[test]
fn a_failed_scope_releases_the_body_input() {
    // The body fails after its child ended, so the scope records the body's failure as its first
    // failure (`S_FIRST`) and the body input is released when the scope finishes.  A body input of
    // mode 1 (failure) is a reference: the release must go through the reference-counting drop,
    // not the wasm stack `drop`, or every scope keeps its error (and the error's fields) alive.
    run_limited(
        "memory-scope-body-failure",
        r#"
import Std.Task.{Task, Tasks}
import Std.Exit.{Exit, Failure, Success}

error Big(
  a: String,
  b: String,
  c: String,
  d: String,
  e: String,
  f: String,
  g: String,
  h: String,
  i: String,
  j: String,
)

fn round(k: Int) -> () fails Big uses { Async } {
  with tasks = Tasks() {
    h = tasks.start(|| 1)
    x = h.join()
    fail Big(a: "a", b: "b", c: "c", d: "d", e: "e", f: "f", g: "g", h: "h", i: "i", j: "j")
  }
}

fn rounds(n: Int, total: Int) -> Int uses { Async } {
  if n == 0 {
    total
  } else {
    e = Exit.attempt(|| round(n % 10))
    v = e match {
      Success(_) -> 0
      Failure(c) -> 0
    }
    rounds(n - 1, total + v)
  }
}

fn main() -> () uses { Async } {
  dbg(rounds(3000, 0))
  ()
}
"#,
        "0\n",
    );
}

#[test]
fn a_resuspended_implementation_reuses_its_record() {
    // The implementation sleeps, is woken, then sleeps again before it resumes the caller: each
    // suspension settles the same perform record, and its reference is released when the
    // continuation re-suspends.
    run_limited(
        "memory-resuspended-operation",
        r#"
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

effect Retry {
  suspend fn go() -> Int
}

handler Retrying: Retry {
  fn go() {
    clock <- Clock
    clock.sleep(1)
    clock.sleep(1)
    1
  }
}

fn rounds(n: Int, total: Int) -> Int uses { Retry } {
  if n == 0 {
    total
  } else {
    retry <- Retry
    rounds(n - 1, total + retry.go())
  }
}

fn main() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  State.run(start, || {
    with TestClock {
      with Retrying {
        dbg(rounds(4000, 0))
      }
    }
  })
}
"#,
        "4000\n",
    );
}

#[test]
fn a_closing_scope_releases_its_closer_wait() {
    // The body returns while its child still sleeps, so the scope waits for the child on a
    // closer wait; waking that wait must release the scope's own reference to it, or every
    // closing scope keeps the wait (and the child fiber it names) alive.
    run_limited(
        "memory-scope-closer",
        r#"
import Std.Task.{Task, Tasks}
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}

fn round(i: Int) -> Int uses { Async, Clock } {
  with tasks = Tasks() {
    h = tasks.start(|| {
      clock <- Clock
      clock.sleep(1)
      1
    })
    0
  }
}

fn rounds(n: Int, total: Int) -> Int uses { Async, Clock } {
  if n == 0 { total } else { rounds(n - 1, total + round(n % 10)) }
}

fn main() -> () uses { Async } {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  State.run(start, || {
    with TestClock {
      dbg(rounds(3000, 0))
      ()
    }
  })
  ()
}
"#,
        "0\n",
    );
}

#[test]
fn semaphores_and_queues_free_their_values_and_lines() {
    // Two thousand rounds, each with a Queue of capacity 2 that passes twenty Strings from a
    // producer to the body (so offerers wait in its line), a Queue closed with Strings left in it,
    // and a Semaphore of one permit with five fibers waiting in its line. The values, the line
    // entries and the records are freed by the end of each with (`[task.semaphore]`,
    // `[task.queue]`), so the run stays in six pages.
    run_limited(
        "memory-semaphore-queue",
        r#"
import Std.Task.{Task, Tasks}
import Std.Queue.{Queue, QueueClosed}
import Std.Semaphore.{Semaphore}

fn drain(q: use Queue[String], n: Int) -> Int uses { Async } {
  next = Some(q.take()) escape {
    QueueClosed -> None
  }
  next match {
    Some(s) -> drain(q, n + String.length(s))
    None -> n
  }
}

fn round(i: Int) -> Int uses { Async } {
  with q = Queue(capacity: 2), s = Semaphore(permits: 1) {
    with left = Queue(capacity: 4) {
      left.offer("left behind #{i}")
      left.offer("also left #{i}")
      left.close()
    }
    with tasks = Tasks() {
      tasks.start(|| {
        List.range(0, 20).each(|j| q.offer("value #{i} #{j}"))
        q.close()
      })
      hs = List.range(0, 5).map(|j| tasks.start(|| Semaphore.with_permit(s, || "held #{j}")))
      held = List.fold(hs, 0, |acc, h| acc + String.length(h.join()))
      drain(q, 0) + held - held
    }
  } escape {
    QueueClosed -> 0
  }
}

fn rounds(n: Int, total: Int) -> Int uses { Async } {
  if n == 0 { total } else { rounds(n - 1, total + round(n % 10)) }
}

fn main() -> () uses { Async } {
  dbg(rounds(2000, 0) > 0)
  ()
}
"#,
        "True\n",
    );
}

/// Compiles with the E2 inline-array option on, validating the module.
fn compile_inline_arrays(name: &str, src: &str) -> Vec<u8> {
    let output = to_output_with(
        src,
        WasmOptions {
            aggregate_arrays: true,
            ..WasmOptions::default()
        },
    );
    wasmparser::validate(&output.module).expect("the inline-array module is valid");
    let _ = name;
    output.module
}

/// Runs `bytes` with linear memory limited to [`LIMIT`].
fn run_limited_bytes(name: &str, bytes: &[u8]) -> Run {
    run_bytes_with_command(&out_dir(name), bytes, |command| {
        command.arg("-W").arg(format!("max-memory-size={LIMIT}"));
        command.arg("-W").arg("trap-on-grow-failure=n");
    })
}

#[test]
fn an_inline_array_of_records_fits_where_the_boxes_do_not() {
    // 10k `Point`s. The inline form is one array of 10k two-slot elements (160 KiB) plus one
    // transient box; the boxed form also keeps 10k boxes of 32 bytes (320 KiB), which does not
    // fit in the six pages together with the array.
    const SRC: &str = r#"
import Std.Array.{Array}

type Point(x: Int, y: Int)

fn main() {
  a = Array.from_list(List.map(List.range(0, 10000), |i| Point(x: i, y: i + 1)))
  dbg(Array.size(a))
  dbg(Array.get(a, 9999) |> Option.or(Point(x: 0, y: 0)))
}
"#;
    let Some(_) = wasmtime() else { return };
    let inline = compile_inline_arrays("memory-inline-array", SRC);
    let run = run_limited_bytes("memory-inline-array", &inline);
    assert_eq!(run.code, 0, "inline: {}", run.stderr);
    assert_eq!(run.stderr, "10000\nPoint(x: 9999, y: 10000)\n");

    // The default build keeps one heap box per array element because `aggregate_arrays` is off,
    // even though E1's by-value representation holds a `Point` in locals outside the array.
    let boxed = compile_checked(SRC);
    let boxed_run = run_limited_bytes("memory-boxed-array", &boxed);
    assert_ne!(
        boxed_run.code, 0,
        "the boxed array was expected to exceed the limit"
    );
}

#[test]
fn inline_arrays_reuse_memory_across_set_slice_and_concat() {
    // Repeated `set` writes in place (the array is the last reference), and a slice+concat builds
    // new arrays and frees the old ones, so the peak stays far below the limit.
    const SRC: &str = r#"
import Std.Array.{Array}

type Point(x: Int, y: Int)

fn fill(a: Array[Point], i: Int, n: Int) -> Array[Point] {
  if i == n { a } else { fill(Array.set(a, i, Point(x: i, y: -i)), i + 1, n) }
}

fn main() {
  a = Array.from_list(List.map(List.range(0, 2000), |i| Point(x: i, y: i)))
  a = fill(a, 0, 2000)
  b = Array.concat([Array.slice(a, 0, 1000), Array.slice(a, 1000, 2000)])
  dbg(Array.size(b))
  dbg(Array.get(b, 1999) |> Option.or(Point(x: 0, y: 0)))
  c = Array.concat([b, b])
  dbg(Array.size(c))
  dbg(Array.get(c, 0) |> Option.or(Point(x: 0, y: 0)))
}
"#;
    let Some(_) = wasmtime() else { return };
    let bytes = compile_inline_arrays("memory-inline-array-reuse", SRC);
    let run = run_limited_bytes("memory-inline-array-reuse", &bytes);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        run.stderr,
        "2000\nPoint(x: 1999, y: -1999)\n4000\nPoint(x: 0, y: 0)\n"
    );
}

#[test]
fn growing_string_prepend_coalesces_freed_blocks() {
    // Prepending 1 KiB 50 times produces a 50 KiB string, while the cumulative allocations exceed
    // 1.2 MiB (> LIMIT). Without coalescing in `G_FREE`, freed blocks > 256 B are never reused and
    // linear memory grows quadratically into OOM. The accumulator is the second argument, which an
    // append never grows in place.
    run_limited(
        "memory-growing-string-prepend",
        r#"
fn make_chunk(s: String, n: Int) -> String {
  if n <= 0 { s } else { make_chunk(String.append(s, s), n - 1) }
}

fn build(acc: String, chunk: String, n: Int) -> String {
  if n <= 0 { acc } else { build(String.append(chunk, acc), chunk, n - 1) }
}

fn main() {
  chunk = make_chunk("a", 10)
  out = build("", chunk, 50)
  dbg(String.byte_size(out))
}
"#,
        "51200\n",
    );
}

#[test]
fn growing_bytes_append_coalesces_freed_blocks() {
    run_limited(
        "memory-growing-bytes-append",
        r#"
import Std.Bytes
import Std.Bytes.{Bytes}

fn make_chunk(b: Bytes, n: Int) -> Bytes {
  if n <= 0 { b } else { make_chunk(Bytes.append(b, b), n - 1) }
}

fn build(acc: Bytes, chunk: Bytes, n: Int) -> Bytes {
  if n <= 0 { acc } else { build(Bytes.append(acc, chunk), chunk, n - 1) }
}

fn main() {
  chunk = make_chunk(Bytes.encode_utf8("a"), 10)
  out = build(Bytes.empty(), chunk, 50)
  dbg(Bytes.size(out))
}
"#,
        "51200\n",
    );
}

#[test]
fn growing_array_append_coalesces_freed_blocks() {
    run_limited(
        "memory-growing-array-append",
        r#"
import Std.Array
import Std.Array.{Array}

fn build(acc: Array[Int], chunk: Array[Int], n: Int) -> Array[Int] {
  if n <= 0 { acc } else { build(Array.append(acc, chunk), chunk, n - 1) }
}

fn main() {
  chunk = Array.repeat(0, 128)
  out = build(Array.empty(), chunk, 50)
  dbg(Array.size(out))
}
"#,
        "6400\n",
    );
}

#[test]
fn small_allocations_split_coalesced_free_blocks() {
    // Each step prepends to a > 256 B string via the `str_append` intrinsic (which frees no small
    // objects into the size-class bins) and allocates a long-lived 32 B `Link` node. Once the
    // handful of small strings from `make_chunk` are drained, all bins stay empty so `Link` falls
    // through to `G_FREE`. Without splitting `G_FREE` blocks for small requests, each `Link` pins
    // an entire coalesced multi-KiB block and the loop runs out of memory.
    run_limited(
        "memory-small-splits-large",
        r#"
enum Chain {
  Empty
  Link(Int, Chain)
}

fn make_chunk(s: String, n: Int) -> String {
  if n <= 0 { s } else { make_chunk(String.append(s, s), n - 1) }
}

fn chain_len(xs: Chain, acc: Int) -> Int {
  xs match {
    Empty -> acc
    Link(_, rest) -> chain_len(rest, acc + 1)
  }
}

fn build(acc: String, chunk: String, xs: Chain, n: Int) -> (String, Chain) {
  if n <= 0 {
    (acc, xs)
  } else {
    next = String.append(chunk, acc)
    build(next, chunk, Link(n, xs), n - 1)
  }
}

fn main() {
  chunk = make_chunk("a", 10)
  (out, xs) = build("", chunk, Empty, 50)
  dbg(String.byte_size(out))
  dbg(chain_len(xs, 0))
}
"#,
        "51200\n50\n",
    );
}

#[test]
fn coalescing_merges_both_left_and_right_neighbors() {
    // Allocates three adjacent 64 KiB strings `a`, `b`, `c` (192 KiB total), frees the middle `b`
    // first and then `a` (right-coalesce into `b`) and `c` (left-coalesce into `a..b`), then
    // allocates a 160 KiB string `d`. With both directions coalescing, `d` reuses the merged
    // 192 KiB block (peak ~260 KiB < LIMIT 384 KiB). Disabling either direction leaves at most
    // 128 KiB contiguous, forcing `d` to bump past LIMIT into OOM.
    run_limited(
        "memory-coalesce-left-right",
        r#"
fn make_chunk(s: String, n: Int) -> String {
  if n <= 0 { s } else { make_chunk(String.append(s, s), n - 1) }
}

fn main() {
  half = make_chunk("a", 15)
  a = String.append(half, half)
  b = String.append(half, half)
  c = String.append(half, half)
  sb = String.byte_size(b)
  sa = String.byte_size(a)
  sc = String.byte_size(c)
  d = String.join([half, half, half, half, half], "")
  sd = String.byte_size(d)
  dbg(sb + sa + sc + sd)
}
"#,
        "360448\n",
    );
}

/// The largest byte length `str_new` accepts: the allocator sizes the block in an i32, so a
/// length above this would wrap the block size (issue #859).
const MAX_STR_BYTES: i64 = u32::MAX as i64 - 64;

#[test]
fn string_lengths_are_checked_and_summed_in_64_bits() {
    // Interpolation of three pieces lowers to one concatenation, so `main` calls `str_new` with
    // the sum of their lengths. `str_append` is emitted for every program, and the Bytes import
    // makes `bytes_concat` reachable.
    const SRC: &str = r#"
import Std.Bytes.{Bytes}

fn main() {
  xs = List.range(0, 40)
  n = List.length(xs)
  dbg("value #{n + 1}!")
  dbg(Bytes.to_hex(Bytes.concat([Bytes.hex("00ff"), Bytes.hex("10")])))
}
"#;
    let bytes = compile_checked(SRC);
    let core = core_module(&bytes);

    // `str_new` compares the i64 length with the maximum before it sizes the block, and its
    // branch writes the out-of-memory line and traps. A length that no wasm32 string can hold
    // must not reach `alloc`.
    let (str_new_body, ops) = core
        .bodies
        .iter()
        .enumerate()
        .find(|(_, ops)| {
            ops.iter()
                .any(|op| matches!(op, Operator::I64Const { value } if *value == MAX_STR_BYTES))
        })
        .expect("no function compares a string length with the maximum");
    let max = ops
        .iter()
        .position(|op| matches!(op, Operator::I64Const { value } if *value == MAX_STR_BYTES))
        .unwrap();
    assert_eq!(
        ops.get(max + 1),
        Some(&Operator::I64GtU),
        "the string length is not compared unsigned in 64 bits"
    );
    assert!(matches!(ops.get(max + 2), Some(Operator::If { .. })));
    let trap = (max..)
        .find(|&i| ops.get(i) == Some(&Operator::Unreachable))
        .expect("a length above the maximum does not trap");
    assert!(
        ops[max..trap]
            .iter()
            .any(|op| matches!(op, Operator::Call { .. })),
        "the length check does not write the out-of-memory line before it traps"
    );

    let str_new = core.imports.len() as u32 + u32::try_from(str_new_body).unwrap();

    // No call of `str_new` gets an i32 length, above all not the result of an i32 addition: that
    // is the wrap the check exists for.
    for body in &core.bodies {
        for (i, op) in body.iter().enumerate() {
            if !matches!(op, Operator::Call { function_index } if *function_index == str_new) {
                continue;
            }
            let Some(previous) = i.checked_sub(1).and_then(|i| body.get(i)) else {
                continue;
            };
            assert!(
                !matches!(
                    previous,
                    Operator::I32Add
                        | Operator::I32Const { .. }
                        | Operator::I32Load { .. }
                        | Operator::I32Sub
                ),
                "a string length is pushed as an i32: {previous:?}"
            );
        }
    }
    let i64_add_before_str_new = |ops: &[Operator<'_>]| {
        ops.iter().enumerate().any(|(i, op)| {
            matches!(op, Operator::Call { function_index } if *function_index == str_new)
                && ops.get(i - 1) == Some(&Operator::I64Add)
        })
    };

    // A total passed from a local (`str_join`, `bytes_concat`) is the local set from an `i64.add`:
    // the validator proves that local is an i64, so the sum cannot have wrapped in the i32 an
    // offset is kept in.
    let mut local_totals = 0;
    for body in &core.bodies {
        for (i, op) in body.iter().enumerate() {
            if !matches!(op, Operator::Call { function_index } if *function_index == str_new) {
                continue;
            }
            let Some(Operator::LocalGet { local_index }) = body.get(i - 1) else {
                continue;
            };
            local_totals += 1;
            let add = (0..i - 1)
                .rev()
                .find(|&j| body.get(j) == Some(&Operator::I64Add))
                .expect("a string total passed from a local is not summed in i64");
            assert_eq!(
                body.get(add + 1),
                Some(&Operator::LocalSet {
                    local_index: *local_index
                }),
                "the local passed to `str_new` is not the i64 sum"
            );
        }
    }
    assert!(
        local_totals >= 2,
        "`String.join` and `Bytes.concat` do not both pass an i64 total"
    );

    // `str_append` sums the two part lengths in 64 bits before it makes the result; it copies in
    // place with `memory.copy` rather than through `copy_range`.
    assert!(
        core.bodies.iter().any(|ops| {
            i64_add_before_str_new(ops)
                && ops
                    .iter()
                    .any(|op| matches!(op, Operator::MemoryCopy { .. }))
        }),
        "`str_append` does not sum the part lengths in 64 bits"
    );

    // The inlined concatenation reads each part's length, extends it and adds it in 64 bits, then
    // calls `str_new` with the total. It copies the parts through `copy_range`, a runtime body
    // that only loads the ranges and runs `memory.copy`.
    let copy_range = core
        .bodies
        .iter()
        .position(|ops| {
            ops.iter()
                .any(|op| matches!(op, Operator::MemoryCopy { .. }))
                && !ops
                    .iter()
                    .any(|op| matches!(op, Operator::LocalSet { .. } | Operator::Call { .. }))
        })
        .map(|body| core.imports.len() as u32 + u32::try_from(body).unwrap())
        .expect("no function copies a range");
    assert!(
        core.bodies.iter().any(|ops| {
            i64_add_before_str_new(ops)
                && ops.iter().any(
                    |op| matches!(op, Operator::Call { function_index } if *function_index == copy_range),
                )
        }),
        "the concatenation does not sum the part lengths in 64 bits"
    );

    // The normal path still prints the string.
    if wasmtime().is_some() {
        let run = run_bytes(&out_dir("memory-string-lengths"), &bytes);
        assert_eq!(run.code, 0, "{}", run.stderr);
        assert_eq!(run.stderr, "\"value 41!\"\n\"00ff10\"\n");
    }
}
