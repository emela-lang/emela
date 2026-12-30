//! Tests for the Heap IR passes (`emela_lir::to_heap`): programs are lowered, monomorphized,
//! converted to the Flow IR and taken to the Heap IR, and the result must pass the verifier at
//! the Heap IR's stage.

use crate::support;

use emela_core::{Roots, monomorphize_from, verify_monomorphic};
use emela_lir::{
    Callee, ErrorKind, Module, Stage, Stmt, Value, dump_function, from_core, to_heap, to_heap_with,
    to_heap_with_options, verify,
};
use support::try_lower_with_opt;

/// Lowers (from `roots`), monomorphizes and converts to the Flow IR (before the Heap IR passes).
///
/// The Core IR optimisations are off: the snapshots of this file pin the shape of lowering and of
/// the Heap IR passes, which the Core optimisations may not disturb (plan §4.4).
fn flow(files: &[(&str, &str)], roots: Roots) -> Module {
    let m = try_lower_with_opt(
        files,
        roots,
        emela_core::core_sources(),
        emela_core::bundled_files(),
        false,
    )
    .unwrap_or_else(|e| panic!("{e:#?}"));
    let fn_roots: Vec<_> = match roots {
        Roots::All => m.functions.iter().map(|(id, _)| id).collect(),
        _ => m
            .functions
            .iter()
            .filter(|(_, f)| f.exported)
            .map(|(id, _)| id)
            .collect(),
    };
    let (mono, _) = monomorphize_from(&m, &fn_roots);
    if let Err(errors) = verify_monomorphic(&mono) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("not monomorphic:\n{}", lines.join("\n"));
    }
    from_core(mono).unwrap_or_else(|errors| {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("conversion errors:\n{}", lines.join("\n"));
    })
}

/// Lowers (from `roots`), monomorphizes, converts, runs the Heap IR passes and verifies.
fn convert(files: &[(&str, &str)], roots: Roots) -> Module {
    let mut lir = flow(files, roots);
    to_heap(&mut lir);
    assert!(lir.stage > Stage::Flow);
    if let Err(errors) = verify(&lir) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("Heap IR verifier errors:\n{}", lines.join("\n"));
    }
    lir
}

/// Converts one file from its exported functions.
fn program(src: &str) -> Module {
    convert(&[("main.emel", src)], Roots::Exported)
}

/// The dumps of the functions whose names start with one of `prefixes`, in module order.
fn parts(m: &Module, prefixes: &[&str]) -> String {
    m.functions
        .iter()
        .filter(|(_, f)| prefixes.iter().any(|p| f.name.starts_with(p)))
        .map(|(_, f)| dump_function(m, f))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every function of the bundled core and std goes through the passes.
#[test]
fn every_core_function_converts() {
    let m = convert(&[("main.emel", "fn main() { 0 }\n")], Roots::All);
    assert!(m.functions.len() > 100);
    if let Some(path) = std::env::var_os("EMELA_HEAP_DUMP") {
        std::fs::write(path, emela_lir::dump(&m)).unwrap();
    }
}

/// Every function of each example project (`examples/*/src`) goes through the passes, the
/// suspending ones (fibers, clocks) included.
#[test]
fn every_example_converts() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut projects: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path().join("src"))
        .filter(|p| p.join("main.emel").exists())
        .collect();
    projects.sort();
    assert!(!projects.is_empty());
    for src in projects {
        let mut files: Vec<(String, String)> = std::fs::read_dir(&src)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "emel"))
            .map(|p| {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                (name, std::fs::read_to_string(&p).unwrap())
            })
            .collect();
        // The entry first.
        files.sort_by_key(|(name, _)| (name != "main.emel", name.clone()));
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(n, s)| (n.as_str(), s.as_str()))
            .collect();
        let m = convert(&files, Roots::All);
        if let Some(dir) = std::env::var_os("EMELA_HEAP_DUMP_DIR") {
            let name = src.parent().unwrap().file_name().unwrap();
            let path = std::path::Path::new(&dir).join(name).with_extension("heap");
            std::fs::write(path, emela_lir::dump(&m)).unwrap();
        }
    }
}

/// The optimisation switch reaches the LIR passes (`to_heap_with`): with them switched off, the
/// Heap IR differs from the default only where a pass changed it.
///
/// `List.map`'s closure reads a capture out of its environment and passes it on, and reference
/// counting gives that view a reference of its own; `rc_cleanup` takes the reference back, so the
/// two dumps differ only in `dup`/`drop` statements. SRA (the other pass) has nothing to replace
/// here, and reuse, which turns constructors into writes, is off, so the rest of the Heap IR is
/// identical.
#[test]
fn the_optimize_switch_reaches_the_heap_passes() {
    let files = [(
        "main.emel",
        "\
fn main() {
  dbg(List.map([1, 2, 3], |x| x * 2))
}
",
    )];
    let mut off = flow(&files, Roots::Exported);
    let mut on = flow(&files, Roots::Exported);
    let none: emela_lir::opt::Stats = to_heap_with(&mut off, false);
    let rules = emela_lir::opt::LirRules {
        reuse: false,
        ..Default::default()
    };
    let stats: emela_lir::opt::Stats =
        to_heap_with_options(&mut on, true, emela_lir::opt::Options { rules });
    assert_eq!(none.rc_pairs, 0);
    assert_eq!(none.sra_tuples, 0);
    assert!(stats.rc_pairs > 0, "{stats:?}");
    // The passes off leave every reference counting statement of the default in place.
    let without_refs = |m: &Module| {
        emela_lir::dump(m)
            .lines()
            .filter(|l| {
                let t = l.trim_start();
                !t.starts_with("dup ") && !t.starts_with("drop ")
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_ne!(emela_lir::dump(&off), emela_lir::dump(&on));
    assert_eq!(without_refs(&off), without_refs(&on));
}

#[test]
fn closures_with_captures() {
    let m = program(
        "\
fn adder(base: Int) -> fn(Int) -> (fn(Int) -> Int) {
  |x| {
    y = x * 2
    |z| base + y + z
  }
}

fn twice(f: fn(Int) -> Int, x: Int) -> Int { f(f(x)) }

fn inc(x: Int) -> Int { x + 1 }

fn main() {
  f = adder(1)
  g = f(2)
  dbg(g(3))
  dbg(twice(inc, 1))
  dbg(List.map([1, 2], |x| x * 10))
}
",
    );
    insta::assert_snapshot!(parts(&m, &["adder", "main", "inc"]));
}

#[test]
fn matching_lists_and_enums() {
    let m = program(
        "\
enum Shape {
  Circle(radius: Float),
  Rect(Float, Float),
  Group(List[Shape]),
}

fn count(s: Shape) -> Int {
  s match {
    Circle(_) -> 1
    Rect(_, _) -> 1
    Group(items) -> sum(items, 0)
  }
}

fn sum(items: List[Shape], acc: Int) -> Int {
  items match {
    [] -> acc
    [first, ..rest] -> sum(rest, acc + count(first))
  }
}

fn main() {
  dbg(count(Group([Circle(radius: 1.0), Rect(1.0, 2.0)])))
}
",
    );
    insta::assert_snapshot!(parts(&m, &["count", "sum"]));
}

#[test]
fn errors_with_escape() {
    let m = program(
        "\
error NotFound(id: Int)
error Invalid(reason: String)

fn find(id: Int) -> String fails NotFound | Invalid {
  if id < 0 { fail Invalid(reason: \"negative\") }
  if id == 0 { fail NotFound(id:) }
  \"user\"
}

fn lookup(id: Int, fallback: String) -> String fails Invalid {
  find(id) escape {
    NotFound(_) -> fallback
  }
}

fn ratio(a: Int, b: Int) -> Int { a / b + a % 2 }

fn main() {
  dbg(ratio(4, 2))
  dbg(lookup(1, \"guest\")) escape {
    Invalid(reason:) -> reason
  }
}
",
    );
    insta::assert_snapshot!(parts(&m, &["find", "lookup", "ratio"]));
}

#[test]
fn with_and_release() {
    let m = program(
        "\
effect Pool {
  fn get() -> Int
}

handler Counted(n: Int): Pool {
  init { Self(n: 1) }
  release { dbg(self.n) }
  fn get() { self.n }
}

error Empty

fn work(k: Int) -> Int fails Empty uses { Pool } {
  if k == 0 { fail Empty }
  pool <- Pool
  pool.get() + k
}

fn main() {
  with Counted() {
    dbg(work(1)) escape { Empty -> 0 }
  }
}
",
    );
    insta::assert_snapshot!(parts(&m, &["main", "work", "Counted"]));
}

#[test]
fn defects_through_releases() {
    let m = program(
        "\
effect Pool {
  fn get() -> Int
}

handler Strict: Pool {
  release { panic(\"release failed\") }
  fn get() { 1 }
}

fn pick(xs: List[Int]) -> Int uses { Pool } {
  pool <- Pool
  xs match {
    [] -> panic(\"empty\")
    [x, ..] -> x / pool.get()
  }
}

fn main() -> Int {
  with Strict() {
    pick([1])
  }
}
",
    );
    insta::assert_snapshot!(parts(&m, &["main", "pick", "Strict$release"]));
}

/// `main` with `depth` handlers inside one another, whose releases may raise a defect.
fn nested_withs(depth: usize) -> String {
    let items: Vec<String> = (0..depth).map(|i| format!("p{i} = Open({i})")).collect();
    format!(
        "\
effect Pool {{
  fn get() -> Int
}}

handler Open(n: Int): Pool {{
  init(n: Int) {{ Self(n:) }}
  release {{ if self.n == 9 {{ panic(\"stuck\") }} else {{ () }} }}
  fn get() {{ self.n }}
}}

fn half(n: Int) -> Int {{ if n % 2 == 1 {{ panic(\"odd\") }} else {{ n / 2 }} }}

fn main() -> Int {{
  with {} {{
    half(4) + half(p0.get())
  }}
}}
",
        items.join(", "),
    )
}

/// The ways out of a `with` with a defect share one copy of its release, which they `break` to. The
/// release raising one goes on to the release of the `with` around it.
#[test]
fn defects_share_the_release() {
    let m = program(&nested_withs(2));
    insta::assert_snapshot!(parts(&m, &["main"]));
}

/// Each `with` has a copy of its release for the way out with a value and one for the ways out with
/// a defect, however many handlers there are around it.
#[test]
fn the_copies_of_a_release_do_not_multiply_with_the_depth() {
    for depth in [1, 2, 6] {
        let main = parts(&program(&nested_withs(depth)), &["main"]);
        let copies = main.matches("call Open$release(").count();
        assert_eq!(copies, 2 * depth, "{depth} handlers:\n{main}");
    }
}

/// `Cause.raise` of a `Cause[{}]` cannot fail, so a body that cannot fail may call it (spec
/// 11.5): the raise has no failure edge there.
#[test]
fn raising_a_cause_that_cannot_fail() {
    let m = program(
        "\
import Std.Exit.{Success, Failure}
import Std.Cause.{Cause}

fn again() -> Int {
  Exit.attempt(|| panic(\"bad\")) match {
    Success(v) -> v
    Failure(c) -> Cause.raise(c)
  }
}

fn main() -> Int { again() }
",
    );
    let f = m
        .functions
        .iter()
        .find(|(_, f)| f.name == "again")
        .map(|(_, f)| f)
        .unwrap();
    assert!(!f.fails);
}

#[test]
fn effects_and_handlers() {
    let m = program(
        "\
effect Log {
  fn info(msg: String) -> ()
  fn count() -> Int
}

handler Prefixed(prefix: String): Log {
  init { Self(prefix: \"> \") }
  fn info(msg) {
    dbg(\"#{self.prefix}#{msg}\")
    ()
  }
  fn count() { 0 }
}

fn report(x: Int) -> Int uses { Log } {
  log <- Log
  log.info(\"x\")
  x + log.count()
}

fn main() {
  with Prefixed() {
    dbg(report(1))
  }
}
",
    );
    insta::assert_snapshot!(parts(&m, &["main", "report", "Prefixed"]));
}

/// Suspending functions become state machines: a suspension point before each call of a
/// `suspend fn` operation, and a suspension edge on each value that may suspend, saving what is needed after it (in a loop,
/// across a release that may suspend, and in a lifted closure, which owns its environment).
#[test]
fn suspending_functions_become_state_machines() {
    let m = program(
        "\
effect Clock {
  suspend fn sleep(ms: Int) -> Int
}

handler InstantClock: Clock {
  fn sleep(ms) { ms }
}

handler Napper: Clock {
  init { Self }
  release {
    clock <- Clock
    clock.sleep(0)
  }
  fn sleep(ms) { ms }
}

fn nap(ms: Int, label: String) -> Int uses { Clock, Io } {
  with Napper() { dbg(label) }
  clock <- Clock
  clock.sleep(ms) + 1
}

fn count(i: Int, acc: Int) -> Int uses { Clock } {
  clock <- Clock
  if i == 0 { acc } else { count(i - 1, acc + clock.sleep(i)) }
}

fn twice(f: fn() -> Int uses { Clock, Io }) -> Int uses { Clock, Io } {
  f() + f()
}

fn main() {
  label = \"a\"
  with InstantClock { dbg(twice(|| nap(count(2, 0), label))) }
}
",
    );
    assert!(m.functions.iter().any(|(_, f)| f.suspends));
    insta::assert_snapshot!(parts(&m, &["nap", "count", "main$closure0"]));
}

/// A suspending function keeps no code that nothing reaches: the arm that the arms above it leave
/// nothing to and the arm for an error that is never raised have no suspension edge. The arms that
/// are reached keep theirs, and the code after a `match` that some arm leaves stays.
#[test]
fn unreachable_code_of_suspending_functions_is_cut() {
    let m = program(
        "\
error Lost

effect Clock {
  suspend fn sleep(ms: Int) -> Int
}

handler InstantClock: Clock {
  fn sleep(ms) { ms }
}

fn last_arm(w: Option[Int], n: Int) -> Int uses { Clock } {
  clock <- Clock
  w match {
    Some(x) -> x
    None -> 0
    _ -> clock.sleep(n)
  }
}

fn escape_arm(n: Int) -> Int uses { Clock } {
  clock <- Clock
  { n } escape { Lost -> clock.sleep(n) }
}

fn reached(w: Option[Int], n: Int) -> Int uses { Clock } {
  clock <- Clock
  a = w match {
    Some(x) where x > 0 -> x
    Some(_) -> clock.sleep(n)
    _ -> clock.sleep(n + 1)
  }
  a + clock.sleep(a)
}

fn main() {
  with InstantClock {
    dbg(last_arm(Some(1), 2) + escape_arm(3) + reached(None, 4))
  }
}
",
    );
    let edges = |name: &str| {
        let (_, f) = m.functions.iter().find(|(_, f)| f.name == name).unwrap();
        f.stmts
            .iter()
            .filter(|(_, s)| {
                matches!(
                    s,
                    Stmt::Let {
                        on_suspend: Some(_),
                        ..
                    }
                )
            })
            .count()
    };
    assert_eq!(edges("last_arm"), 0);
    assert_eq!(edges("escape_arm"), 0);
    assert_eq!(edges("reached"), 3);
}

#[test]
fn interpolation() {
    let m = program(
        "\
enum Shape {
  Circle(radius: Float),
  Named(String, List[Option[Int]]),
}
  derive Show

fn label(s: Shape, n: Int) -> String {
  \"shape #{s} number #{n}\"
}

fn main() {
  dbg(label(Named(\"a\", [Some(1), None]), 2))
}
",
    );
    insta::assert_snapshot!(parts(&m, &["label", "show$Shape", "show$List"]));
}

const NAPS: &str = "\
effect Clock {
  suspend fn sleep(ms: Int) -> Int
}

handler InstantClock: Clock {
  fn sleep(ms) { ms }
}

fn nap(ms: Int, label: String) -> String uses { Clock } {
  clock <- Clock
  n = clock.sleep(ms)
  m = clock.sleep(ms)
  \"#{label} #{ms} #{n} #{m}\"
}

fn main() {
  with InstantClock { dbg(nap(1, \"a\")) }
}
";

/// The error kinds the verifier finds in `nap` of [`NAPS`] after `tamper` changes the suspension
/// edge of its operation call.
fn tampered(tamper: impl FnOnce(&mut emela_lir::Function, emela_lir::StmtId)) -> Vec<ErrorKind> {
    let mut m = program(NAPS);
    let (id, _) = m
        .functions
        .iter()
        .find(|(_, f)| f.name == "nap")
        .expect("nap");
    let f = &mut m.functions[id];
    let (call, _) = f
        .stmts
        .iter()
        .find(|(_, s)| {
            matches!(
                s,
                Stmt::Let {
                    value: Value::Call {
                        callee: Callee::Op { .. },
                        ..
                    },
                    ..
                }
            )
        })
        .expect("the operation call");
    tamper(f, call);
    verify(&m)
        .expect_err("the tampered module must fail")
        .into_iter()
        .map(|e| e.kind)
        .collect()
}

fn edge(f: &mut emela_lir::Function, s: emela_lir::StmtId) -> &mut Option<emela_lir::Suspend> {
    match &mut f.stmts[s] {
        Stmt::Let { on_suspend, .. } => on_suspend,
        _ => unreachable!(),
    }
}

/// The verifier checks the suspension edges: present exactly on the values that may suspend in a
/// suspending function, with distinct states, saving every variable needed after the value, and
/// (with reference counting) exactly the references owned there.
#[test]
fn the_verifier_checks_suspension_edges() {
    assert_eq!(
        tampered(|f, s| *edge(f, s) = None),
        [ErrorKind::SuspendEdge]
    );
    // The state of the second call.
    assert_eq!(
        tampered(|f, s| edge(f, s).as_mut().unwrap().state = 1),
        [ErrorKind::SuspendEdge]
    );
    // `ms` (an `i32`) is needed after the call.
    assert_eq!(
        tampered(|f, s| {
            let ms = f.params[0];
            edge(f, s).as_mut().unwrap().saved.retain(|&v| v != ms);
        }),
        [ErrorKind::SuspendEdge]
    );
    // Saving a reference twice moves two references into the frame.
    assert_eq!(
        tampered(|f, s| {
            let e = edge(f, s).as_mut().unwrap();
            let label = e.saved[1];
            e.saved.push(label);
        }),
        [ErrorKind::RcImbalance]
    );
    // A non-suspending function has no suspension edges.
    let mut m = program(NAPS);
    let (id, _) = m
        .functions
        .iter()
        .find(|(_, f)| f.name == "main")
        .expect("main");
    let f = &mut m.functions[id];
    let (_, stmt) = f
        .stmts
        .iter_mut()
        .find(|(_, s)| {
            matches!(
                s,
                Stmt::Let {
                    value: Value::Call { .. },
                    ..
                }
            )
        })
        .expect("a call");
    if let Stmt::Let { on_suspend, .. } = stmt {
        *on_suspend = Some(emela_lir::Suspend {
            state: 0,
            saved: Vec::new(),
        });
    }
    let kinds: Vec<ErrorKind> = verify(&m)
        .unwrap_err()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert_eq!(kinds, [ErrorKind::SuspendEdge]);
}

/// Whether the array argument of each `Array.set` in the function named `name` is still owned by
/// the function after the call: a `dup` right before the call gives `set` a reference of its own
/// while the function keeps one, so the array is shared and `set` copies.
fn set_keeps_array(m: &Module, name: &str) -> Vec<bool> {
    let (_, f) = m
        .functions
        .iter()
        .find(|(_, f)| f.name == name)
        .unwrap_or_else(|| panic!("no function {name}"));
    let mut out = Vec::new();
    for (_, seq) in f.seqs.iter() {
        for (i, &s) in seq.stmts.iter().enumerate() {
            let Stmt::Let {
                value:
                    Value::Builtin {
                        op: emela_core::Builtin::ArraySet,
                        args,
                    },
                ..
            } = &f.stmts[s]
            else {
                continue;
            };
            let Some(emela_lir::Operand::Var(a)) = args.first() else {
                panic!("the array of `set` is a variable");
            };
            let dup = i > 0 && f.stmts[seq.stmts[i - 1]] == Stmt::Dup(*a);
            out.push(dup);
        }
    }
    out
}

/// `[api.std.array]`: `set` consumes its array argument, so when the argument is a variable not
/// used after the call (a parameter or a local binding), the reference counting pass moves the last
/// reference into the call and the runtime sees a count of 1 (in place, O(1)). When the variable is
/// used after the call, `set` gets a second reference and copies. (When another value holds the
/// array, the count is above 1 at run time; the parity program `array` checks that case.)
#[test]
fn array_set_takes_the_last_reference() {
    let m = program(
        "\
import Std.Array.{Array}

fn histogram(bytes: List[Int], counts: Array[Int]) -> Array[Int] {
  bytes match {
    [] -> counts
    [b, ..rest] -> {
      n = Array.get(counts, b) |> Option.or(0)
      histogram(rest, Array.set(counts, b, n + 1))
    }
  }
}

fn bump_twice(counts: Array[Int], b: Int) -> (Array[Int], Array[Int]) {
  (Array.set(counts, b, 1), counts)
}

fn local(n: Int) -> Array[Int] {
  a = Array.repeat(0, n)
  b = Array.set(a, 0, 1)
  Array.set(b, 1, 2)
}

fn main() {
  dbg(histogram([1, 2, 1], Array.repeat(0, 3)))
  dbg(bump_twice(Array.repeat(0, 3), 1))
  dbg(local(2))
}
",
    );
    assert_eq!(set_keeps_array(&m, "histogram"), [false]);
    assert_eq!(set_keeps_array(&m, "local"), [false, false]);
    assert_eq!(set_keeps_array(&m, "bump_twice"), [true]);
}

/// `rc_cleanup` removes the reference that reference counting gives a view of a closure's capture
/// (the shape of the matrix benchmark: a fold whose closure reads a captured array).
///
/// The reference of a row read out of the array stays: it is what the runtime hands back, not a
/// view of the environment.
#[test]
fn rc_cleanup_takes_back_the_reference_of_a_captured_view() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn sum(m: Array[Array[Int]], n: Int) -> Int {
  List.fold(List.range(0, n), from: 0, f: |acc, i| {
    row = Array.get(m, i) |> Option.or(Array.repeat(0, 1))
    acc + Array.size(row)
  })
}

fn main() {
  m = Array.from_list(List.map(List.range(0, 3), |i| Array.from_list(List.range(0, 3))))
  dbg(sum(m, 3))
}
",
    )];
    let mut off = flow(&files, Roots::Exported);
    let kept: emela_lir::opt::Stats = to_heap_with(&mut off, false);
    assert_eq!(kept.rc_pairs, 0);
    let before = parts(&off, &["sum$closure"]);
    assert!(before.contains("dup"), "{before}");

    let mut on = flow(&files, Roots::Exported);
    let stats: emela_lir::opt::Stats = to_heap_with(&mut on, true);
    assert!(stats.rc_pairs > 0, "{stats:?}");
    let after = parts(&on, &["sum$closure"]);
    assert!(!after.contains("dup"), "{after}");
    // The row read out of the array is still given back.
    assert!(after.contains("drop"), "{after}");
    if let Err(errors) = verify(&on) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("the Heap IR verifies:\n{}", lines.join("\n"));
    }
}

/// For each shift in the function named `name`: the constant amount (`None` for a variable) and
/// whether the call has a defect landing, sorted.
fn shift_landings(m: &Module, name: &str) -> Vec<(Option<i32>, bool)> {
    use emela_core::Builtin;
    let (_, f) = m
        .functions
        .iter()
        .find(|(_, f)| f.name == name)
        .unwrap_or_else(|| panic!("no function {name}"));
    let mut out = Vec::new();
    for (_, stmt) in f.stmts.iter() {
        let Stmt::Let {
            value: Value::Builtin { op, args },
            on_defect,
            ..
        } = stmt
        else {
            continue;
        };
        if !matches!(
            op,
            Builtin::IntShiftLeft
                | Builtin::IntShiftRight
                | Builtin::IntShiftRightUnsigned
                | Builtin::Int64ShiftLeft
                | Builtin::Int64ShiftRight
                | Builtin::Int64ShiftRightUnsigned
        ) {
            continue;
        }
        let by = match args.get(1) {
            Some(emela_lir::Operand::Const(emela_lir::Const::Int(by))) => Some(*by),
            _ => None,
        };
        out.push((by, on_defect.is_some()));
    }
    out.sort_unstable();
    out
}

/// `[api.int]`: a shift raises a defect only for a negative amount, so a shift by a constant
/// amount that is not negative (one at or above the width included) has no defect landing, while
/// a negative amount and a variable amount keep theirs. (Without the Core optimisations, `-1`
/// reaches LIR as the negation of `1`, which LIR LVN folds to `-1` before `explicit_defects`.)
#[test]
fn a_shift_by_a_constant_amount_that_is_not_negative_has_no_defect_landing() {
    let m = program(
        "\
fn shifts(x: Int, y: Int64, by: Int) -> Int {
  a = Int.shift_right(x, 24)
  b = Int.shift_left(x, 0)
  c = Int.shift_right_unsigned(x, 40)
  d = Int64.to_int(Int64.shift_left(y, 63))
  e = Int.shift_left(x, -1)
  f = Int.shift_right(x, by)
  a + b + c + d + e + f
}

fn main() -> Int {
  shifts(1, Int64.from_int(2), 3)
}
",
    );
    assert_eq!(
        shift_landings(&m, "shifts"),
        [
            (None, true),
            (Some(-1), true),
            (Some(0), false),
            (Some(24), false),
            (Some(40), false),
            (Some(63), false),
        ]
    );
}

/// `[api.int]`: the classification itself, on constant amounts the programs above cannot reach
/// without the Core optimisations (a negative literal), at the bounds of the widths.
#[test]
fn a_shift_may_defect_only_for_an_amount_that_may_be_negative() {
    use emela_core::Builtin;
    use emela_lir::{Const, Operand, VarId, builtin_call_may_defect};
    let int = |by: i32| {
        [
            Operand::Const(Const::Int(7)),
            Operand::Const(Const::Int(by)),
        ]
    };
    for op in [
        Builtin::IntShiftLeft,
        Builtin::IntShiftRight,
        Builtin::IntShiftRightUnsigned,
        Builtin::Int64ShiftLeft,
        Builtin::Int64ShiftRight,
        Builtin::Int64ShiftRightUnsigned,
    ] {
        for by in [0, 1, 31, 32, 63, 64, i32::MAX] {
            assert!(!builtin_call_may_defect(op, &int(by)), "{op:?} by {by}");
        }
        for by in [-1, i32::MIN] {
            assert!(builtin_call_may_defect(op, &int(by)), "{op:?} by {by}");
        }
        let var = [
            Operand::Const(Const::Int(7)),
            Operand::Var(VarId::from_raw(la_arena::RawIdx::from_u32(0))),
        ];
        assert!(builtin_call_may_defect(op, &var), "{op:?} by a variable");
    }
    // Other builtins keep their classification whatever their arguments.
    assert!(builtin_call_may_defect(Builtin::Panic, &int(0)));
    assert!(!builtin_call_may_defect(Builtin::IntBitAnd, &int(0)));
}
