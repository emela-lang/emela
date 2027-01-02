//! Perceus reuse end to end (C4): with `LirRules::reuse` on, native C and WASM build and
//! run the same program with the same observable result as the build without reuse, the C build
//! allocates fewer objects, and the emitted code differs (the reuse reached the backends).
//!
//! The programs rebuild a record that nothing reads any more, one with scalar fields and one with a
//! `String` field (an old field that reuse forgot to release would leak), and update trees and
//! lists that are held once and held twice: a value held twice must come out unchanged. The native
//! build compiles the runtime with its leak check (`-DEMELA_LEAK_CHECK`), so a block kept alive or
//! released twice shows up as an observable failure, and with the allocation report
//! (`-DEMELA_ALLOC_STATS`), so the number of allocations is measured, not guessed.
//!
//! Needs a C compiler (`EMELA_CC` or `cc`) and wasmtime (`EMELA_WASMTIME` or `wasmtime`); a test is
//! skipped with a message when its toolchain is missing.

use std::path::{Path, PathBuf};
use std::process::Command;

use emela_driver::{
    Analysis, CoreWasm, Input, Lower, OsFs, Output, RunOptions, RunOutput, Target, cc_command,
    js_host_program, run, wasmtime_program,
};
use emela_lir::opt::{LirRules, Options};

/// A function that builds a record whose only use is its drop, then the record it returns. The
/// arguments of the second construction are computed before the first, so the `drop` reference
/// counting places is immediately before the `Make` the reuse rewrites.
const PROGRAM: &str = "\
enum Slot {
  Full(x: Int, y: Int)
  Empty
}

# A record with only scalar fields: the C backend holds it by value, so it has no block to reuse
# there; the LIR still marks it and the C backend emits the same struct copy. WASM allocates it.
type Body(v: Int, w: Int)

fn rebuild(i: Int) -> Slot {
  j = i + 1
  stale = Full(x: i, y: 0)
  r = Full(x: j, y: i)
  r
}

fn rebuild_body(i: Int) -> Body {
  k = i + 1
  stale = Body(v: 0, w: 0)
  r = Body(v: k, w: i)
  r
}

fn go(i: Int, total: Int) -> Int {
  if 1000 <= i {
    total
  } else {
    p = rebuild(i)
    b = rebuild_body(i)
    n = p match {
      Full(x:, y:) -> x + y
      Empty -> 0
    }
    go(i + 1, total + n + b.v)
  }
}

fn main() {
  dbg(go(0, 0))
  ()
}
";

/// A multi-variant enum constructor with a reference field (`name`) rebuilt in a tail function
/// (a single-variant record that never boxes is held by value on C, like `Body` above, so a
/// two-variant enum keeps the heap block that reuse overwrites). The two strings are computed
/// before the old value, so the `drop` reference counting places is immediately before the `Make`
/// the reuse rewrites; the old `Tagged`'s `name` field is a heap string, so a reuse that forgot
/// to release it would leak it (the leak check fails).
const REFERENCE_PROGRAM: &str = "\
enum TaggedBox {
  Tagged(name: String, n: Int)
  Blank
}

fn rebuild(i: Int) -> TaggedBox {
  j = i + 1
  old_name = \"old #{j}\"
  new_name = \"new #{j + 1000}\"
  stale = Tagged(name: old_name, n: 0)
  r = Tagged(name: new_name, n: i)
  r
}

fn go(i: Int, total: Int) -> Int {
  if 1000 <= i {
    total
  } else {
    t = rebuild(i)
    add = t match {
      Tagged(name:, n:) -> n + String.byte_size(name)
      Blank -> 0
    }
    go(i + 1, total + add)
  }
}

fn main() {
  dbg(go(0, 0))
  ()
}
";

/// Trees and lists with `String`s, updated while they are held once and while a second reference
/// holds the whole or a part of them. The old versions are printed after the update.
const SHARED_PROGRAM: &str = "\
enum Tree {
  Leaf
  Node(left: Tree, key: Int, label: String, right: Tree)
}

fn insert(t: Tree, k: Int, label: String) -> Tree {
  t match {
    Leaf -> Node(left: Leaf, key: k, label: label, right: Leaf)
    Node(left:, key:, label: old, right:) -> if k < key {
      Node(left: insert(left, k, label), key: key, label: old, right: right)
    } else if key < k {
      Node(left: left, key: key, label: old, right: insert(right, k, label))
    } else {
      Node(left: left, key: key, label: label, right: right)
    }
  }
}

fn swap(t: Tree) -> Tree {
  t match {
    Node(left: Node(left: a, key: x, label: s, right: b), key: y, label: u, right: c) -> {
      Node(left: a, key: x, label: s, right: Node(left: b, key: y, label: u, right: c))
    }
    other -> other
  }
}

fn show(t: Tree) -> String {
  t match {
    Leaf -> \".\"
    Node(left:, key:, label:, right:) -> \"(#{show(left)} #{key}#{label} #{show(right)})\"
  }
}

fn fill(t: Tree, i: Int, n: Int) -> Tree {
  if n <= i {
    t
  } else {
    fill(insert(t, i * 37 % 101, \"v#{i}\"), i + 1, n)
  }
}

fn mark(xs: List[String], drop_short: Bool) -> List[String] {
  xs match {
    [] -> []
    [x, ..rest] -> if drop_short && String.byte_size(x) < 3 {
      mark(rest, drop_short)
    } else {
      [\"#{x}!\", ..mark(rest, drop_short)]
    }
  }
}

fn pairs(xs: List[(Int, String)]) -> List[(String, Int)] {
  xs match {
    [] -> []
    [(n, s), ..rest] -> [(s, n + 1), ..pairs(rest)]
  }
}

fn main() {
  once = fill(Leaf, 0, 200)
  dbg(show(once))
  before = fill(Leaf, 0, 20)
  after = insert(insert(before, 37, \"new\"), 500, \"added\")
  dbg(show(before))
  dbg(show(after))
  dbg(show(swap(after)))
  dbg(show(after))
  xs = [\"a#{1}\", \"long#{2}\", \"b#{3}\"]
  dbg(mark(xs, True))
  dbg(mark(xs, False))
  dbg(xs)
  dbg(mark(mark([\"c#{4}\", \"longer#{5}\"], False), True))
  ps = [(1, \"p#{1}\"), (2, \"q#{2}\")]
  dbg(pairs(ps))
  dbg(ps)
}
";

/// The default LIR options with reuse on.
fn reuse_options() -> Options {
    Options {
        rules: LirRules {
            reuse: true,
            ..LirRules::default()
        },
    }
}

/// The default LIR options with reuse explicitly off.
fn no_reuse_options() -> Options {
    Options {
        rules: LirRules {
            reuse: false,
            ..LirRules::default()
        },
    }
}

/// The options for the programs that count the records they return and rebuild: a function that
/// returns the parts of a record does not make it.
fn returning_cells(mut options: Options) -> Options {
    options.rules.multi_return_words = 0;
    options
}

fn have_cc() -> bool {
    let (cc, flags) = cc_command();
    let ok = Command::new(&cc)
        .args(&flags)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!(
            "skipping: cannot start the C compiler `{}` (set EMELA_CC)",
            cc.display()
        );
    }
    ok
}

fn have_wasmtime() -> bool {
    let wasmtime = wasmtime_program();
    let ok = Command::new(&wasmtime)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("skipping: cannot start wasmtime `{}`", wasmtime.display());
    }
    ok
}

/// Writes [`PROGRAM`] to a fresh directory and returns the entry file.
fn source(name: &str) -> PathBuf {
    source_of(PROGRAM, name)
}

/// Writes `program` to a fresh directory and returns the entry file.
fn source_of(program: &str, name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("emela-reuse-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("main.emel");
    std::fs::write(&path, program).unwrap();
    path
}

fn out_dir(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("emela-reuse-out-{}-{name}", std::process::id()))
}

type Outcome = (i32, String, String);

fn outcome(analysis: &Analysis, output: Option<RunOutput>) -> Result<Outcome, Vec<String>> {
    match output {
        Some(RunOutput {
            code,
            stdout,
            stderr,
            ..
        }) if !analysis.has_errors() => Ok((
            code,
            String::from_utf8_lossy(&stdout).into_owned(),
            String::from_utf8_lossy(&stderr).into_owned(),
        )),
        _ => Err(analysis
            .diagnostics
            .iter()
            .map(|d| format!("{:?}", d))
            .collect()),
    }
}

/// Builds and runs the program on native C with the leak check and the allocation report, and
/// returns its outcome and the emitted C source.
fn run_native(path: &Path, options: Options, name: &str) -> (Outcome, String) {
    let (cc, mut flags) = cc_command();
    flags.push("-DEMELA_LEAK_CHECK".to_owned());
    flags.push("-DEMELA_ALLOC_STATS".to_owned());
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    let mut backend = crate::c_common::with_cached_runtime(&cc, &flags).with_lir_options(options);
    let input = Input::resolve(&OsFs, path).unwrap();
    let dir = out_dir(name);
    let run_options = RunOptions {
        out_dir: dir.clone(),
        js_host: js_host_program(),
        args: Vec::new(),
        output: Output::Capture,
    };
    let mut frontend = Lower::default()
        .with_target(Target::Native)
        .with_optimize(false);
    let (analysis, output) = run(
        &OsFs,
        &input,
        &mut frontend,
        &mut backend,
        &run_options,
        |_, _| {},
    );
    let outcome = outcome(&analysis, output)
        .unwrap_or_else(|errors| panic!("the native build failed:\n{}", errors.join("\n")));
    let source = std::fs::read_to_string(dir.join("main.c"))
        .unwrap_or_else(|e| panic!("the emitted C source is missing: {e}"));
    let _ = std::fs::remove_dir_all(&dir);
    (outcome, source)
}

/// Builds and runs the program on WASM, and returns its outcome and the emitted component.
fn run_wasm(path: &Path, options: Options, name: &str) -> (Outcome, Vec<u8>) {
    let mut backend = CoreWasm::default().with_lir_options(options);
    let input = Input::resolve(&OsFs, path).unwrap();
    let dir = out_dir(name);
    let run_options = RunOptions {
        out_dir: dir.clone(),
        js_host: wasmtime_program(),
        args: Vec::new(),
        output: Output::Capture,
    };
    let mut frontend = Lower::default()
        .with_target(Target::Wasm)
        .with_optimize(false);
    let (analysis, output) = run(
        &OsFs,
        &input,
        &mut frontend,
        &mut backend,
        &run_options,
        |_, _| {},
    );
    let outcome = outcome(&analysis, output)
        .unwrap_or_else(|errors| panic!("the WASM build failed:\n{}", errors.join("\n")));
    let wasm = std::fs::read(dir.join("main.wasm"))
        .unwrap_or_else(|e| panic!("the emitted component is missing: {e}"));
    let _ = std::fs::remove_dir_all(&dir);
    (outcome, wasm)
}

/// The total the allocation report printed on stderr (`emela-alloc-total N`).
fn allocations(stderr: &str) -> u64 {
    stderr
        .lines()
        .find_map(|line| line.strip_prefix("emela-alloc-total "))
        .unwrap_or_else(|| panic!("no allocation report in stderr:\n{stderr}"))
        .parse()
        .expect("the allocation total is a number")
}

/// The calls of `em_alloc` in the emitted C source.
fn alloc_sites(source: &str) -> usize {
    source.matches("em_alloc(").count()
}

/// The reuse keeps stdout, stderr and the exit code, leaks nothing, removes one allocation site
/// from the C source and allocates one object less per call.
#[test]
fn reuse_keeps_native_behaviour_and_allocates_less() {
    if !have_cc() {
        return;
    }
    let path = source("native-c");
    let (off, off_c) = run_native(&path, returning_cells(no_reuse_options()), "native-off");
    let (on, on_c) = run_native(&path, returning_cells(reuse_options()), "native-on");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());

    assert_eq!(off.0, 0, "the build without reuse fails: {off:?}");
    assert_eq!(on.0, 0, "the build with reuse fails: {on:?}");
    assert_eq!(off.1, on.1, "reuse changed stdout");
    // stderr differs only in the allocation report; the leak check (exit 99) and any defect would
    // have failed the run above.
    for (name, out) in [("off", &off), ("on", &on)] {
        assert!(
            !out.2.contains("leak check"),
            "the {name} build leaks:\n{}",
            out.2
        );
    }
    assert_ne!(off_c, on_c, "reuse did not reach the C backend");
    assert_eq!(
        alloc_sites(&off_c),
        alloc_sites(&on_c) + 1,
        "the reuse should remove exactly one `em_alloc` site"
    );
    let off_total = allocations(&off.2);
    let on_total = allocations(&on.2);
    assert_eq!(
        off_total,
        on_total + 1000,
        "reuse should save one allocation per call (1000)\
         \n off: {}\n  on: {}",
        off.2,
        on.2
    );
    assert!(
        off.2.contains("emela-alloc Full 2000") && on.2.contains("emela-alloc Full 1000"),
        "the report does not show the old and new counts of `Full`"
    );
}

/// The same program on WASM: reuse keeps the observable result and changes the component.
#[test]
fn reuse_keeps_wasm_behaviour() {
    if !have_wasmtime() {
        return;
    }
    let path = source("wasm-c");
    let (off, off_wasm) = run_wasm(&path, no_reuse_options(), "wasm-off");
    let (on, on_wasm) = run_wasm(&path, reuse_options(), "wasm-on");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());

    assert_eq!(off.0, 0, "the build without reuse fails: {off:?}");
    assert_eq!(on.0, 0, "the build with reuse fails: {on:?}");
    assert_eq!(off, on, "reuse changed what the program observes");
    assert_ne!(off_wasm, on_wasm, "reuse did not reach the WASM backend");
}

/// A record with a reference field: the native build releases the old field before it writes the
/// new one, so it allocates one object less per call, reads the same output, and leaks nothing.
#[test]
fn reuse_releases_a_reference_field() {
    if !have_cc() {
        return;
    }
    let path = source_of(REFERENCE_PROGRAM, "native-ref");
    let (off, off_c) = run_native(&path, returning_cells(no_reuse_options()), "native-ref-off");
    let (on, on_c) = run_native(&path, returning_cells(reuse_options()), "native-ref-on");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());

    assert_eq!(off.0, 0, "the build without reuse fails: {off:?}");
    assert_eq!(on.0, 0, "the build with reuse fails: {on:?}");
    assert_eq!(off.1, on.1, "reuse changed stdout");
    // The leak check fails the run with exit 99; any defect would have failed the run above.
    for (name, out) in [("off", &off), ("on", &on)] {
        assert!(
            !out.2.contains("leak check"),
            "the {name} build leaks:\n{}",
            out.2
        );
    }
    assert_ne!(off_c, on_c, "reuse did not reach the C backend");
    assert_eq!(
        alloc_sites(&off_c),
        alloc_sites(&on_c) + 1,
        "the reuse should remove exactly one `em_alloc` site"
    );
    let off_total = allocations(&off.2);
    let on_total = allocations(&on.2);
    assert_eq!(
        off_total,
        on_total + 1000,
        "reuse should save the record's allocation on each call (1000)\
         \n off: {}\n  on: {}",
        off.2,
        on.2
    );
    assert!(
        off.2.contains("emela-alloc Tagged 2000") && on.2.contains("emela-alloc Tagged 1000"),
        "the report does not show the old and new counts of `Tagged`"
    );
}

/// The reference-field program on WASM: the reuse keeps the observable result and changes the
/// component.
#[test]
fn reuse_releases_a_reference_field_on_wasm() {
    if !have_wasmtime() {
        return;
    }
    let path = source_of(REFERENCE_PROGRAM, "wasm-ref");
    let (off, off_wasm) = run_wasm(&path, no_reuse_options(), "wasm-ref-off");
    let (on, on_wasm) = run_wasm(&path, reuse_options(), "wasm-ref-on");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());

    assert_eq!(off.0, 0, "the build without reuse fails: {off:?}");
    assert_eq!(on.0, 0, "the build with reuse fails: {on:?}");
    assert_eq!(off, on, "reuse changed what the program observes");
    assert_ne!(off_wasm, on_wasm, "reuse did not reach the WASM backend");
}

/// Values held once are updated in place and values held twice are not: every version prints the
/// same with and without reuse, nothing leaks, and fewer objects are allocated.
#[test]
fn reuse_never_writes_into_a_value_held_twice() {
    if !have_cc() {
        return;
    }
    let path = source_of(SHARED_PROGRAM, "native-shared");
    let (off, _) = run_native(&path, no_reuse_options(), "native-shared-off");
    let (on, _) = run_native(&path, reuse_options(), "native-shared-on");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());

    assert_eq!(off.0, 0, "the build without reuse fails: {off:?}");
    assert_eq!(on.0, 0, "the build with reuse fails: {on:?}");
    assert_eq!(off.1, on.1, "reuse changed stdout");
    let (off_total, on_total) = (allocations(&off.2), allocations(&on.2));
    assert!(
        on_total < off_total,
        "{on_total} of {off_total} allocations"
    );
}

/// The same on WASM, where the cells of trees, lists and tuples have different sizes.
#[test]
fn reuse_never_writes_into_a_value_held_twice_on_wasm() {
    if !have_wasmtime() {
        return;
    }
    let path = source_of(SHARED_PROGRAM, "wasm-shared");
    let (off, _) = run_wasm(&path, no_reuse_options(), "wasm-shared-off");
    let (on, _) = run_wasm(&path, reuse_options(), "wasm-shared-on");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());

    assert_eq!(off.0, 0, "the build without reuse fails: {off:?}");
    assert_eq!(off, on, "reuse changed what the program observes");
}
