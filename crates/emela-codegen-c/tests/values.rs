//! Behavioural tests for records and tuples held by value in the C backend (`layout`): the
//! by-value form and the boxed form print the same, with the LIR optimisation on and off, and an
//! array of a record allocates no object per element.
//!
//! Every run has the leak check on, so a box that the emitter makes at a boundary (a list
//! element, a closure capture, an enum payload, `Any`) must be owned exactly once.

mod common;

#[allow(clippy::duplicate_mod)] // `common` includes the same Core test support.
#[path = "../../emela-core/tests/support/mod.rs"]
mod support;

use common::{PRELUDE, Run, build_and_run, cc, out_dir, run_c};
use emela_codegen_c::{COutput, Entry, compile_with_values};
use emela_core::Roots;
use support::{try_lower, try_lower_with};

/// A bundled core module that exposes `Rootstock.Kernel`'s `recast` with `Value` to test
/// programs: `Rootstock.Kernel` itself is visible only to bundled core sources.
const TEST_BOX: &str = r#"
import Rootstock.Kernel.{Value, cell, read, recast}

@external(c, "emela_test_live")
pure fn live() -> Int64

@external(c, "emela_test_sleep")
suspend fn sleep(ms: Int) -> Int

effect TestPause {
  suspend fn pause(ms: Int) -> Int
}

handler TestPauses: TestPause {
  fn pause(ms) { sleep(ms) }
}

fn box_value[A](value: A) -> Value {
  recast(value)
}

fn unbox_value[A](v: Value) -> A {
  recast(v)
}

pub fn round_trip[A](value: A) -> A {
  v: Value = recast(value)
  c = cell(v)
  r = read(c)
  out: A = recast(r)
  out
}

pub fn round_trip_list[A](value: A) -> A {
  v: Value = recast(value)
  xs = [v]
  first = xs match {
    [x, ..rest] -> x
    [] -> panic("empty list")
  }
  out: A = recast(first)
  out
}

pub fn box_in_list[A](value: A) -> List[Value] {
  [recast(value)]
}

pub fn unbox_from_list[A](xs: List[Value]) -> A {
  xs match {
    [x, ..rest] -> unbox_value(x)
    [] -> panic("empty list")
  }
}

pub fn round_trip_list_return[A](value: A) -> A {
  xs = box_in_list(value)
  unbox_from_list(xs)
}

pub fn round_trip_return[A](value: A) -> A {
  v: Value = box_value(value)
  unbox_value(v)
}

pub fn round_trip_aliases[A](value: A) -> (A, A) {
  v: Value = recast(value)
  a: A = unbox_value(v)
  b: A = unbox_value(v)
  (a, b)
}

fn make_aliases[A](value: A) -> (Value, Value) {
  v: Value = recast(value)
  (v, v)
}

pub fn round_trip_returned_aliases[A](value: A) -> (A, A) {
  (va, vb) = make_aliases(value)
  a: A = unbox_value(va)
  b: A = unbox_value(vb)
  (a, b)
}

pub fn round_trip_list_two[A](value: A) -> (A, A) {
  v: Value = recast(value)
  xs = [v, v]
  a: A = xs match {
    [x, ..rest] -> unbox_value(x)
    [] -> panic("empty list")
  }
  b: A = xs match {
    [_, y, ..rest] -> unbox_value(y)
    _ -> panic("short list")
  }
  (a, b)
}

pub fn round_trip_direct[A](value: A) -> A {
  v: Value = recast(value)
  out: A = unbox_value(v)
  out
}

pub fn round_trip_nested[A](value: A) -> (A, A) {
  v: Value = recast(value)
  u = round_trip(value)
  a: A = unbox_value(v)
  (a, u)
}

pub fn round_trip_loop[A](value: A, n: Int) -> A {
  base = live()
  loop go(i: 0, acc: value) {
    if live() != base {
      panic("an Agg -> Any box outlived its source in a loop")
    }
    if i == n {
      acc
    } else {
      v: Value = recast(acc)
      next: A = unbox_value(v)
      go(i + 1, acc: next)
    }
  }
}

pub fn round_trip_loop_outer[A](value: A, n: Int) -> A {
  base = live()
  loop go(i: 0, last: value) {
    if live() > base + 2 {
      panic("an Agg -> Any box of an outer variable accumulated in a loop")
    }
    if i == n {
      last
    } else {
      v: Value = recast(value)
      next: A = unbox_value(v)
      go(i + 1, last: next)
    }
  }
}

pub fn round_trip_suspending_check[A](
  value: A,
  check: fn(A) -> Bool,
) -> Bool uses { Async } {
  with TestPauses {
    v: Value = recast(value)
    test_pause <- TestPause
    _ = test_pause.pause(1)
    before = check(value)
    out: A = unbox_value(v)
    before && check(out)
  }
}

error TestErr

pub fn fail_after_box[A](value: A) -> Bool fails TestErr {
  v: Value = recast(value)
  _ = unbox_value(v)
  fail TestErr
}

pub fn catch_fail_after_box[A](value: A) -> Bool {
  fail_after_box(value) escape {
    TestErr -> True
  }
}

pub fn panic_after_box[A](value: A) -> () {
  v: Value = recast(value)
  _ = unbox_value(v)
  panic("after box")
}
"#;

/// Lowers and compiles `src` with [`TEST_BOX`] added to the bundled core.
fn compile_test_box(name: &str, src: &str, optimize: bool, values: bool) -> COutput {
    let mut core_sources = emela_core::core_sources().to_vec();
    core_sources.push(("TestBox", TEST_BOX));
    let core = try_lower_with(
        &[("main.emel", src)],
        Roots::Exported,
        &core_sources,
        emela_core::bundled_files(),
    )
    .unwrap_or_else(|e| panic!("{name}: lowering failed: {e:#?}"));
    compile_with_values(&core, &Entry::Main, optimize, values)
        .unwrap_or_else(|e| panic!("{name}: C compilation failed: {e:#?}"))
}

/// Runs `src` with [`TEST_BOX`], with the by-value layout and LIR passes on and off. All runs
/// enable the leak check; the optimized run also checks sanitizer builds.
fn check_test_box(name: &str, src: &str) {
    let optimized = compile_test_box(name, src, true, true);
    assert!(
        optimized.main.contains("em_box_ref("),
        "{name}: the program must exercise the owning `Any` box"
    );
    let on = run_c(name, &optimized);
    assert_eq!(
        (on.stdout.as_str(), on.stderr.as_str(), on.code),
        ("ok\n", "", 0),
        "{name}: the optimized by-value build"
    );
    let noopt = compile_test_box(&format!("{name}-noopt"), src, false, true);
    let noopt = build_and_run(&out_dir(&format!("{name}-noopt")), &noopt, &["-O1"]);
    assert_eq!(
        (noopt.stdout.as_str(), noopt.stderr.as_str(), noopt.code),
        (on.stdout.as_str(), on.stderr.as_str(), on.code),
        "{name}: the unoptimized by-value build differs"
    );
    let boxed = compile_test_box(&format!("{name}-boxed"), src, true, false);
    let boxed = build_and_run(&out_dir(&format!("{name}-boxed")), &boxed, &["-O1"]);
    assert_eq!(
        (boxed.stdout.as_str(), boxed.stderr.as_str(), boxed.code),
        (on.stdout.as_str(), on.stderr.as_str(), on.code),
        "{name}: the boxed build differs"
    );
}

/// A program with a record or a tuple in every place the emitter converts: an array of records
/// (read, written, sliced, concatenated, turned into a list), a list of records, a record in
/// `Option`, nested records, 32-bit fields with padding after them, a record passed to and
/// returned from a function by value, a record built by a closure, and a tuple built and
/// unpacked in `List.fold`. A handler whose state is a record is in the snapshot of
/// `snapshots.rs`, and in `tests/programs/attempt_cause.emel`.
const PROGRAM: &str = r##"
type Point(x: Int, y: Int)

type Mixed(n: Int, f: Float)

type Pair(left: Point, right: Point)

type Body(x: Float, y: Float, z: Float, vx: Float, mass: Float)

fn bump(p: Point) -> Point { Point(x: p.x + 1, y: p.y + 1) }

fn sum_pair(p: Pair) -> Int { p.left.x + p.left.y + p.right.x + p.right.y }

fn step(b: Body) -> Body {
  Body(x: b.x + b.vx, y: b.y + b.vx, z: b.z, vx: b.vx * 0.5, mass: b.mass)
}

fn point_at(points: Array[Point], i: Int) -> Point {
  Array.get(points, i) |> Option.or(Point(x: 0, y: 0))
}

fn body_at(bodies: Array[Body], i: Int) -> Body {
  Array.get(bodies, i) |> Option.or(Body(x: 0.0, y: 0.0, z: 0.0, vx: 0.0, mass: 0.0))
}

fn main() {
  points = Array.from_list([Point(x: 1, y: 2), Point(x: 3, y: 4), Point(x: 5, y: 6)])
  p = point_at(points, 1)
  print("#{p.x} #{p.y}")
  points = Array.set(points, 0, bump(p))
  q = point_at(points, 0)
  print("#{q.x} #{q.y}")
  got = Array.get(points, 2)
  near = Option.or(got, Point(x: 0, y: 0))
  print("#{near.x} #{near.y}")
  print("#{Array.size(Array.slice(points, 1, 3))}")
  print("#{Array.size(Array.concat([points, Array.from_list([Point(x: 7, y: 8)])]))}")
  print("#{List.length(Array.to_list(points))}")

  xs = [Point(x: 7, y: 8), Point(x: 9, y: 10)]
  first = List.fold(xs, Point(x: 0, y: 0), |acc, x| Point(x: acc.x + x.x, y: acc.y + x.y))
  print("#{first.x} #{first.y}")

  m = Mixed(n: 41, f: 1.5)
  print("#{m.n} #{m.f}")

  pair = Pair(left: Point(x: 1, y: 2), right: Point(x: 3, y: 4))
  print("#{sum_pair(pair)} #{pair.right.y}")

  f = |x| Body(x: x, y: 0.0, z: 0.0, vx: 2.0, mass: 1.0)
  b = f(1.0)
  print("#{step(b).x} #{step(b).vx}")

  (n, w) = List.fold(List.range(0, 3), from: (0, 0.0), f: |acc, i| {
    (a, v) = acc
    (a + i, v + Float.from_int(i) * 0.5)
  })
  print("#{n} #{w}")

  made = Array.from_list(List.map(List.range(0, 4), |i| Point(x: i, y: i + 1)))
  print("#{Array.size(made)} #{point_at(made, 3).y}")

  bodies = Array.from_list([
    Body(x: 0.0, y: 0.0, z: 0.0, vx: 1.0, mass: 2.0),
    Body(x: 1.0, y: 1.0, z: 1.0, vx: 2.0, mass: 3.0),
  ])
  bodies = Array.set(bodies, 0, step(body_at(bodies, 1)))
  moved = body_at(bodies, 0)
  print("#{moved.x} #{moved.vx}")
}
"##;

/// Lowers and compiles `src`, with the LIR passes and the by-value layout on or off.
fn to_c(name: &str, src: &str, optimize: bool, values: bool) -> COutput {
    let core = try_lower(&[("main.emel", src)], Roots::Exported)
        .unwrap_or_else(|e| panic!("{name}: lowering failed: {e:#?}"));
    compile_with_values(&core, &Entry::Main, optimize, values)
        .unwrap_or_else(|e| panic!("{name}: C compilation failed: {e:#?}"))
}

/// Compiles `src` with the LIR passes and the by-value layout on or off, and runs it.
fn run(name: &str, src: &str, optimize: bool, values: bool) -> Run {
    let out = to_c(name, src, optimize, values);
    build_and_run(&out_dir(name), &out, &["-O1"])
}

/// The by-value layout changes only what the specification leaves implementation-defined: the
/// same output and exit status with it on and off, and with the LIR passes on and off.
#[test]
fn values_change_nothing_observable() {
    if cc().is_none() {
        return;
    }
    let src = format!("import Std.Array.{{Array}}\n{PRELUDE}{PROGRAM}");
    let boxed_off = run("values-off-noopt", &src, false, false);
    let boxed_on = run("values-on-noopt", &src, false, true);
    let values_off = run("values-off", &src, true, false);
    let values_on = run("values-on", &src, true, true);
    for (what, got) in [
        ("the boxed form with the LIR passes off", &boxed_off),
        ("the by-value form with the LIR passes off", &boxed_on),
        ("the boxed form", &values_off),
    ] {
        assert_eq!(
            (got.stdout.as_str(), got.stderr.as_str(), got.code),
            (
                values_on.stdout.as_str(),
                values_on.stderr.as_str(),
                values_on.code
            ),
            "{what} differs from the by-value form"
        );
    }
    assert_eq!(values_on.code, 0, "{}", values_on.stderr);
    assert!(values_on.stderr.is_empty(), "{}", values_on.stderr);
    // The program prints something, so that the comparison is not of two empty runs.
    assert!(
        values_on.stdout.lines().count() >= 10,
        "{}",
        values_on.stdout
    );
}

/// A value held by value round-trips through `Any` (`Kernel.recast` with `Value`), with one
/// scalar leaf or several, fields of every scalar type, and nested records. The `Any` box owns
/// the box of the value, so every run with the leak check on must release both.
#[test]
fn a_value_round_trips_through_any_without_leaking() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        "import TestBox.{{round_trip}}\n{PRELUDE}{}",
        r##"
type One(n: Int)
type Point(x: Int, y: Int)
type Mixed(n: Int, f: Float)
type Wide(a: Int64, b: Float)
type PointPair(left: Point, right: Point)
type Nested(left: Mixed, right: Wide)

fn main() {
  one = One(n: 11)
  one2 = round_trip(one)
  assert one2.n == 11

  p = Point(x: 3, y: 4)
  p2 = round_trip(p)
  assert p2.x == 3 && p2.y == 4

  m = Mixed(n: -7, f: 1.5)
  m2 = round_trip(m)
  assert m2.n == -7 && m2.f == 1.5

  w = Wide(a: Int64.from_int(1234567), b: -2.25)
  w2 = round_trip(w)
  assert w2.a == Int64.from_int(1234567) && w2.b == -2.25

  pair = PointPair(left: Point(x: 1, y: 2), right: Point(x: 5, y: 6))
  pair2 = round_trip(pair)
  assert pair2.left.x == 1 && pair2.left.y == 2
  assert pair2.right.x == 5 && pair2.right.y == 6

  nested = Nested(
    left: Mixed(n: 9, f: 0.25),
    right: Wide(a: Int64.from_int(-42), b: 8.0),
  )
  nested2 = round_trip(nested)
  assert nested2.left.n == 9 && nested2.left.f == 0.25
  assert nested2.right.a == Int64.from_int(-42) && nested2.right.b == 8.0

  print("ok")
}
"##
    );
    check_test_box("any-round-trip", &src);
}

/// An `Any` box that escapes into a list or is returned by a helper function stays alive until
/// its last read, and its box of the value is released when the list or the reader is done with
/// it.
#[test]
fn any_round_trip_escapes_through_a_list_and_a_helper() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        "import TestBox.{{round_trip_list, round_trip_list_return, round_trip_return}}\n{PRELUDE}{}",
        r##"
type Point(x: Int, y: Int)
type Mixed(n: Int, f: Float)
type Wide(a: Int64, b: Float)
type Nested(left: Mixed, right: Wide)

fn main() {
  p = Point(x: 3, y: 4)
  l = round_trip_list(p)
  assert l.x == 3 && l.y == 4
  l2 = round_trip_list_return(p)
  assert l2.x == 3 && l2.y == 4
  r = round_trip_return(p)
  assert r.x == 3 && r.y == 4

  m = Mixed(n: -7, f: 1.5)
  ml = round_trip_list(m)
  assert ml.n == -7 && ml.f == 1.5
  ml2 = round_trip_list_return(m)
  assert ml2.n == -7 && ml2.f == 1.5
  mr = round_trip_return(m)
  assert mr.n == -7 && mr.f == 1.5

  w = Wide(a: Int64.from_int(1234567), b: -2.25)
  wl = round_trip_list(w)
  assert wl.a == Int64.from_int(1234567) && wl.b == -2.25
  wl2 = round_trip_list_return(w)
  assert wl2.a == Int64.from_int(1234567) && wl2.b == -2.25
  wr = round_trip_return(w)
  assert wr.a == Int64.from_int(1234567) && wr.b == -2.25

  n = Nested(
    left: Mixed(n: 9, f: 0.25),
    right: Wide(a: Int64.from_int(-42), b: 8.0),
  )
  nl = round_trip_list(n)
  assert nl.left.n == 9 && nl.left.f == 0.25
  assert nl.right.a == Int64.from_int(-42) && nl.right.b == 8.0
  nl2 = round_trip_list_return(n)
  assert nl2.left.n == 9 && nl2.left.f == 0.25
  assert nl2.right.a == Int64.from_int(-42) && nl2.right.b == 8.0
  nr = round_trip_return(n)
  assert nr.left.n == 9 && nr.left.f == 0.25
  assert nr.right.a == Int64.from_int(-42) && nr.right.b == 8.0

  print("ok")
}
"##
    );
    check_test_box("any-escapes", &src);
}

/// Two aliases of one `Any` box (passed to two readers, or stored twice in a list) are released
/// independently: the box and the value inside it stay alive until the last alias is gone.
#[test]
fn any_aliases_are_dropped_independently() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        "import TestBox.{{round_trip_aliases, round_trip_returned_aliases, round_trip_list_two}}\n{PRELUDE}{}",
        r##"
type Point(x: Int, y: Int)
type Mixed(n: Int, f: Float)
type Wide(a: Int64, b: Float)
type Nested(left: Mixed, right: Wide)

fn main() {
  p = Point(x: 3, y: 4)
  (pa, pb) = round_trip_aliases(p)
  assert pa.x == 3 && pa.y == 4
  assert pb.x == 3 && pb.y == 4

  m = Mixed(n: -7, f: 1.5)
  (ma, mb) = round_trip_aliases(m)
  assert ma.n == -7 && ma.f == 1.5
  assert mb.n == -7 && mb.f == 1.5

  w = Wide(a: Int64.from_int(1234567), b: -2.25)
  (wa, wb) = round_trip_aliases(w)
  assert wa.a == Int64.from_int(1234567) && wa.b == -2.25
  assert wb.a == Int64.from_int(1234567) && wb.b == -2.25

  n = Nested(
    left: Mixed(n: 9, f: 0.25),
    right: Wide(a: Int64.from_int(-42), b: 8.0),
  )
  (na, nb) = round_trip_list_two(n)
  assert na.left.n == 9 && na.left.f == 0.25
  assert na.right.a == Int64.from_int(-42) && na.right.b == 8.0
  assert nb.left.n == 9 && nb.left.f == 0.25
  assert nb.right.a == Int64.from_int(-42) && nb.right.b == 8.0

  (ra, rb) = round_trip_returned_aliases(w)
  assert ra.a == Int64.from_int(1234567) && ra.b == -2.25
  assert rb.a == Int64.from_int(1234567) && rb.b == -2.25

  (ma3, mb3) = round_trip_returned_aliases(m)
  assert ma3.n == -7 && ma3.f == 1.5
  assert mb3.n == -7 && mb3.f == 1.5

  (ma2, mb2) = round_trip_list_two(m)
  assert ma2.n == -7 && ma2.f == 1.5
  assert mb2.n == -7 && mb2.f == 1.5

  print("ok")
}
"##
    );
    check_test_box("any-aliases", &src);
}

/// An `Any` converted back to a by-value aggregate needs no owner once the bytes are copied:
/// dropping the `Any` and its inner box must not double-free or outlive any use of the aggregate.
#[test]
fn any_converted_back_to_a_value_is_dropped_without_double_free() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        "import TestBox.{{round_trip_direct}}\n{PRELUDE}{}",
        r##"
type One(n: Int)
type Point(x: Int, y: Int)
type Mixed(n: Int, f: Float)
type Wide(a: Int64, b: Float)
type PointPair(left: Point, right: Point)
type Nested(left: Mixed, right: Wide)

fn main() {
  one = round_trip_direct(One(n: 11))
  assert one.n == 11

  point = round_trip_direct(Point(x: 3, y: 4))
  assert point.x == 3 && point.y == 4

  mixed = round_trip_direct(Mixed(n: -7, f: 1.5))
  assert mixed.n == -7 && mixed.f == 1.5

  wide = round_trip_direct(Wide(a: Int64.from_int(1234567), b: -2.25))
  assert wide.a == Int64.from_int(1234567) && wide.b == -2.25

  pair = round_trip_direct(PointPair(left: Point(x: 1, y: 2), right: Point(x: 5, y: 6)))
  assert pair.left.x == 1 && pair.left.y == 2
  assert pair.right.x == 5 && pair.right.y == 6

  nested = round_trip_direct(Nested(
    left: Mixed(n: 9, f: 0.25),
    right: Wide(a: Int64.from_int(-42), b: 8.0),
  ))
  assert nested.left.n == 9 && nested.left.f == 0.25
  assert nested.right.a == Int64.from_int(-42) && nested.right.b == 8.0

  print("ok")
}
"##
    );
    check_test_box("any-direct", &src);
}

/// Nested calls each keep their own view-box slots: a parent view box stays alive while the
/// nested call creates and releases its own boxes.
#[test]
fn any_nested_calls_keep_their_view_boxes_separate() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        "import TestBox.{{round_trip_nested}}\n{PRELUDE}{}",
        r##"
type Point(x: Int, y: Int)
type Mixed(n: Int, f: Float)
type Nested(left: Mixed, right: Point)

fn main() {
  p = Point(x: 3, y: 4)
  (pa, pb) = round_trip_nested(p)
  assert pa.x == 3 && pa.y == 4
  assert pb.x == 3 && pb.y == 4

  n = Nested(left: Mixed(n: -7, f: 1.5), right: Point(x: 5, y: 6))
  (na, nb) = round_trip_nested(n)
  assert na.left.n == -7 && na.left.f == 1.5
  assert na.right.x == 5 && na.right.y == 6
  assert nb.left.n == -7 && nb.left.f == 1.5
  assert nb.right.x == 5 && nb.right.y == 6

  print("ok")
}
"##
    );
    check_test_box("any-nested", &src);
}

/// A loop that makes and reads an `Any` box from a by-value aggregate on every iteration must
/// release each box when its source variable is reassigned: the live object count stays constant
/// across 100,000 iterations, and the leak check finds nothing at exit.
#[test]
fn a_loop_does_not_retain_its_any_boxes() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        "import TestBox.{{round_trip_loop}}\n{PRELUDE}{}",
        r##"
type Point(x: Int, y: Int)
type Mixed(n: Int, f: Float)
type Nested(left: Mixed, right: Point)

fn main() {
  p = round_trip_loop(Point(x: 3, y: 4), 100000)
  assert p.x == 3 && p.y == 4

  n = round_trip_loop(Nested(left: Mixed(n: -7, f: 1.5), right: Point(x: 5, y: 6)), 10000)
  assert n.left.n == -7 && n.left.f == 1.5
  assert n.right.x == 5 && n.right.y == 6

  print("ok")
}
"##
    );
    check_test_box("any-loop", &src);
}

/// A loop that converts an outer (loop-invariant) by-value aggregate into `Any` on every
/// iteration releases the previous iteration's box before storing the next one: the live object
/// count stays bounded in O(1) across 100,000 iterations, and the leak check finds nothing at
/// exit.
#[test]
fn a_loop_over_an_outer_value_does_not_retain_any_boxes() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        "import TestBox.{{round_trip_loop_outer}}\n{PRELUDE}{}",
        r##"
type Point(x: Int, y: Int)
type Mixed(n: Int, f: Float)
type Nested(left: Mixed, right: Point)

fn main() {
  p = round_trip_loop_outer(Point(x: 3, y: 4), 100000)
  assert p.x == 3 && p.y == 4

  n = round_trip_loop_outer(Nested(left: Mixed(n: -7, f: 1.5), right: Point(x: 5, y: 6)), 10000)
  assert n.left.n == -7 && n.left.f == 1.5
  assert n.right.x == 5 && n.right.y == 6

  print("ok")
}
"##
    );
    check_test_box("any-loop-outer", &src);
}

/// A suspending function keeps a view box across the suspension point, releases its creation
/// reference at the suspended return, and unboxes the saved value correctly after resume.
#[test]
fn a_suspending_function_keeps_its_any_view_across_suspend() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        "import TestBox.{{round_trip_suspending_check}}\n{PRELUDE}{}",
        r##"
type Point(x: Int, y: Int)
type Mixed(n: Int, f: Float)
type Wide(a: Int64, b: Float)
type Nested(left: Mixed, right: Wide)

fn main() -> () uses { Async } {
  assert round_trip_suspending_check(
    Point(x: 3, y: 4),
    |p| p.x == 3 && p.y == 4,
  )

  assert round_trip_suspending_check(
    Mixed(n: -7, f: 1.5),
    |m| m.n == -7 && m.f == 1.5,
  )

  assert round_trip_suspending_check(
    Wide(a: Int64.from_int(42), b: -2.25),
    |w| w.a == Int64.from_int(42) && w.b == -2.25,
  )

  assert round_trip_suspending_check(
    Nested(
      left: Mixed(n: 9, f: 0.25),
      right: Wide(a: Int64.from_int(-42), b: 8.0),
    ),
    |n| {
      n.left.n == 9 && n.left.f == 0.25
        && n.right.a == Int64.from_int(-42) && n.right.b == 8.0
    },
  )

  print("ok")
}
"##
    );
    check_test_box("any-suspend", &src);
}

/// A failure or defect after an `Agg -> Any` conversion releases its view boxes on the fail and
/// unwind returns as well.
#[test]
fn any_views_are_released_on_fail_and_unwind() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        "import TestBox.{{catch_fail_after_box, panic_after_box}}\nimport Std.Exit.{{Exit, Success, Failure}}\n{PRELUDE}{}",
        r##"
type Point(x: Int, y: Int)
type Mixed(n: Int, f: Float)

fn main() {
  assert catch_fail_after_box(Point(x: 3, y: 4))
  assert catch_fail_after_box(Mixed(n: -7, f: 1.5))

  Exit.attempt(|| panic_after_box(Point(x: 3, y: 4))) match {
    Success(_) -> panic("the defect was caught as success")
    Failure(_) -> ()
  }
  Exit.attempt(|| panic_after_box(Mixed(n: -7, f: 1.5))) match {
    Success(_) -> panic("the defect was caught as success")
    Failure(_) -> ()
  }

  print("ok")
}
"##
    );
    check_test_box("any-fail-unwind", &src);
}

/// An array of a record holds the records inline: one allocation for the array, none for its
/// elements. A list of the same records boxes each one, because a list element is a reference.
#[test]
fn an_array_of_records_allocates_no_object_per_element() {
    if cc().is_none() {
        return;
    }
    let src = r##"
type Body(x: Float, y: Float, mass: Float)

fn step(b: Body) -> Body { Body(x: b.x + 1.0, y: b.y, mass: b.mass) }

fn body_at(bodies: Array[Body], i: Int) -> Body {
  Array.get(bodies, i) |> Option.or(Body(x: 0.0, y: 0.0, mass: 0.0))
}

fn main() {
  made = Array.from_list(List.map(List.range(0, 100), |i| Body(x: Float.from_int(i), y: 0.0, mass: 1.0)))
  print("#{Array.size(made)}")
  bodies = Array.from_list([Body(x: 0.0, y: 0.0, mass: 1.0), Body(x: 1.0, y: 1.0, mass: 2.0)])
  moved = List.fold(List.range(0, 1000), from: bodies, f: |bs, i| {
    Array.set(bs, i % 2, step(body_at(bs, i % 2)))
  })
  print("#{Array.size(moved)}")
}
"##;
    let src = format!("import Std.Array.{{Array}}\n{PRELUDE}{src}");
    let out = to_c("values-alloc", &src, true, true);
    let got = build_and_run(
        &out_dir("values-alloc"),
        &out,
        &["-O1", "-DEMELA_ALLOC_STATS"],
    );
    assert_eq!(got.code, 0, "{}", got.stderr);
    let report: Vec<&str> = got
        .stderr
        .lines()
        .skip_while(|line| !line.starts_with("emela-alloc "))
        .collect();
    assert!(!report.is_empty(), "a report");
    let text = report.join("\n");
    let count = |name: &str| {
        text.lines()
            .find(|line| line.starts_with(&format!("emela-alloc {name} ")))
            .map(|line| line.rsplit_once(' ').unwrap().1.parse::<u64>().unwrap())
    };
    // The two bodies of the list literal are boxed, then copied into the array; the loop reads
    // and writes records in place.
    assert_eq!(count("Body"), Some(2), "only the list boxes the records");
    assert_eq!(count("tuple"), None, "no tuple is allocated");
    assert!(
        count("Array").unwrap_or(0) <= 5,
        "the two arrays, and at most the copies of a `set`: {}",
        got.stderr
    );
    // The boxed form allocates the records of the array, so the counts above are not empty.
    let boxed = to_c("values-alloc-boxed", &src, true, false);
    let got = build_and_run(
        &out_dir("values-alloc-boxed"),
        &boxed,
        &["-O1", "-DEMELA_ALLOC_STATS"],
    );
    assert_eq!(got.code, 0, "{}", got.stderr);
    let text = got.stderr;
    let count = |name: &str| {
        text.lines()
            .find(|line| line.starts_with(&format!("emela-alloc {name} ")))
            .map(|line| line.rsplit_once(' ').unwrap().1.parse::<u64>().unwrap())
    };
    // Static promotion hoists the 2 constant list elements and the 1000 constant `Option.or`
    // defaults, leaving the 100 `$Array.map_range` elements and the 1000 `step` updates.
    assert_eq!(
        count("Body"),
        Some(1100),
        "the boxed form boxes the 100 `$Array.map_range` elements and the 1000 `step` results"
    );
}

/// A read of a fixed position of an array of records is the same in every iteration, so the Core
/// hoist moves its bounds test and its load out of the loop; the by-value form copies the record
/// out of the array once (`em_array_load_unchecked_agg`) instead of once per iteration, and
/// prints the same as the boxed form.
#[test]
fn a_fixed_record_read_leaves_the_loop() {
    if cc().is_none() {
        return;
    }
    let src = r##"
type Point(x: Int, y: Int)

fn sum(points: Array[Point], n: Int) -> Int {
  List.fold(List.range(0, n), from: 0, f: |acc, k| {
    p = Array.get(points, 0) match {
      Some(p) -> p
      None -> Point(x: 0, y: 0)
    }
    acc + p.x + p.y + k
  })
}

fn main() {
  points = Array.from_list(List.map(List.range(0, 4), |i| Point(x: i, y: i + 1)))
  print("#{sum(points, 4)}")
}
"##;
    let src = format!("import Std.Array.{{Array}}\n{PRELUDE}{src}");
    let values = run("values-hoist", &src, true, true);
    let boxed = run("values-hoist-boxed", &src, true, false);
    assert_eq!(values.code, 0, "{}", values.stderr);
    assert_eq!(
        (values.stdout.as_str(), values.stderr.as_str()),
        (boxed.stdout.as_str(), boxed.stderr.as_str()),
        "the by-value form differs from the boxed form"
    );
    assert!(!values.stdout.trim().is_empty(), "the program prints");
    // The fixed read is out of the loop: nothing outside it but the read, nothing inside.
    let out = to_c("values-hoist-c", &src, true, true);
    let sum = out
        .main
        .split("/* sum */")
        .nth(1)
        .expect("sum is in the output");
    let sum = &sum[..sum.find("\n}").expect("sum ends")];
    let label = sum.find("_head:").expect("sum has a loop");
    let (before, after) = sum.split_at(label);
    assert_eq!(before.matches("em_array_at_agg").count(), 1, "{sum}");
    assert_eq!(after.matches("em_array_at_agg").count(), 0, "{sum}");
}

/// A small helper of a loop is marked `inline`; a function no loop calls, and one with a loop of
/// its own, are not.
#[test]
fn a_small_helper_of_a_loop_is_marked_inline() {
    let src = r##"
fn cell(x: Float, y: Float, w: Int) -> Int {
  ix = Float.floor(x)
  iy = Float.floor(y)
  if ix < 0 || ix >= w || iy < 0 || iy >= w { 0 - 1 } else { ix * w + iy }
}

fn sum(n: Int, w: Int) -> Int {
  List.fold(List.range(0, n), 0, |acc, i| acc + cell(Float.from_int(i), 0.5, w) + cell(0.5, Float.from_int(i), w))
}

fn once(x: Float, w: Int) -> Int {
  a = Float.floor(x * 2.0) + Float.floor(x * 3.0) + Float.floor(x * 5.0) + Float.floor(x * 7.0)
  if a < w && w > 3 || a > 100 { a } else { w }
}

fn main() {
  print("#{sum(4, 3)} #{once(1.5, 9)}")
}
"##;
    let src = format!("{PRELUDE}{src}");
    let main = to_c("values-inline", &src, true, true).main;
    let head = |name: &str| {
        main.split(&format!("/* {name} */\n"))
            .nth(1)
            .unwrap_or_else(|| panic!("{name} is in the output"))
            .lines()
            .next()
            .unwrap()
            .to_owned()
    };
    assert!(head("cell").starts_with("static inline "), "{main}");
    assert!(!head("sum").contains("inline"), "{main}");
    assert!(!head("once").contains("inline"), "{main}");
}

/// Never-boxed mixed-ref tuples `(String, Int)` and `(List[Int], Int)` and single-variant records
/// are emitted as C structs by value, eliminating all heap tuple/record allocations while keeping
/// exact reference counts (0 leaks under `EMELA_LEAK_CHECK=1` and sanitizers).
#[test]
fn never_boxed_mixed_ref_tuples_and_records_allocate_zero_heap_tuples() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        "{PRELUDE}{}",
        r##"
type ParseOut(items: List[Int], pos: Int)

fn build_str(n: Int, acc: String) -> (String, Int) {
  if n == 0 {
    (acc, 0)
  } else {
    (s, k) = build_str(n - 1, String.append(acc, "a"))
    (s, k + 1)
  }
}

fn build_list(n: Int) -> (List[Int], Int) {
  if n == 0 {
    ([], 0)
  } else {
    (xs, sum) = build_list(n - 1)
    ([n, ..xs], sum + n)
  }
}

fn build_rec(n: Int) -> ParseOut {
  if n == 0 {
    ParseOut(items: [], pos: 0)
  } else {
    r = build_rec(n - 1)
    ParseOut(items: [n, ..r.items], pos: r.pos + 1)
  }
}

fn main() {
  (s, count) = build_str(25, "")
  (xs, sum) = build_list(25)
  rec = build_rec(25)
  print("#{String.byte_size(s)} #{count} #{List.length(xs)} #{sum} #{List.length(rec.items)} #{rec.pos}")
}
"##
    );
    let out = to_c("mixed-ref-zero-alloc", &src, true, true);
    assert!(
        out.main
            .contains("typedef struct { em_ref f0; int32_t f1; int32_t p1; }"),
        "expected mixed-ref C struct typedef in:\n{}",
        &out.main[..out.main.len().min(2000)]
    );

    // Run plain + sanitized builds with EMELA_LEAK_CHECK=1.
    let checked = run_c("mixed-ref-zero-alloc", &out);
    assert_eq!(
        (
            checked.stdout.as_str(),
            checked.stderr.as_str(),
            checked.code
        ),
        ("25 25 25 325 25 25\n", "", 0)
    );

    // Verify 0 heap `tuple` and 0 heap `ParseOut` allocations via EMELA_ALLOC_STATS.
    let stats_run = build_and_run(
        &out_dir("mixed-ref-zero-alloc-stats"),
        &out,
        &["-O1", "-DEMELA_ALLOC_STATS"],
    );
    assert_eq!(stats_run.code, 0, "{}", stats_run.stderr);
    assert_eq!(stats_run.stdout, checked.stdout);
    let count = |stderr: &str, name: &str| {
        stderr
            .lines()
            .find(|line| line.starts_with(&format!("emela-alloc {name} ")))
            .map(|line| line.rsplit_once(' ').unwrap().1.parse::<u64>().unwrap())
    };
    assert_eq!(
        count(&stats_run.stderr, "tuple"),
        None,
        "expected 0 heap tuple allocations:\n{}",
        stats_run.stderr
    );
    assert_eq!(
        count(&stats_run.stderr, "ParseOut"),
        None,
        "expected 0 heap ParseOut record allocations:\n{}",
        stats_run.stderr
    );

    // Confirm the boxed build (`values = false`) allocates heap tuples and ParseOut records and
    // prints identical output. The LIR passes are off: the functions would return the parts of
    // their values without a cell in either form.
    let boxed = to_c("mixed-ref-zero-alloc-boxed", &src, false, false);
    let boxed_stats = build_and_run(
        &out_dir("mixed-ref-zero-alloc-boxed"),
        &boxed,
        &["-O1", "-DEMELA_ALLOC_STATS"],
    );
    assert_eq!(boxed_stats.code, 0, "{}", boxed_stats.stderr);
    assert_eq!(boxed_stats.stdout, checked.stdout);
    assert!(
        count(&boxed_stats.stderr, "tuple").unwrap_or(0) >= 25,
        "expected boxed build to allocate heap tuples:\n{}",
        boxed_stats.stderr
    );
    assert!(
        count(&boxed_stats.stderr, "ParseOut").unwrap_or(0) >= 25,
        "expected boxed build to allocate heap ParseOut records:\n{}",
        boxed_stats.stderr
    );
}

/// Mixed-ref value layouts maintain exact reference counts across `unpack` (moving some fields and
/// dropping `rest`), `dup`/`drop` sharing across branches, borrowed parameters, reuse-cell
/// handoffs between heap `Cons` cells and mixed-ref tuples, failure unwinding, and defect
/// unwinding (all under `EMELA_LEAK_CHECK=1` and sanitizers, with LIR opt on and off).
#[test]
fn mixed_ref_unpack_dup_drop_reuse_and_unwinding_have_zero_leaks() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        "import Std.Exit.{{Exit, Success, Failure}}\n{PRELUDE}{}",
        r##"
error ParseErr(pos: Int)

fn make_pair(n: Int) -> (String, Int) {
  (String.append("item-", Int.to_string(n)), n)
}

fn make_two_refs(n: Int) -> (String, List[Int]) {
  (String.append("k-", Int.to_string(n)), [n, n + 1])
}

fn inspect_borrowed(p: (String, Int)) -> Int {
  (s, n) = p
  String.byte_size(s) + n
}

fn share_across_branches(flag: Bool, n: Int) -> String {
  p = make_pair(n)
  a = inspect_borrowed(p)
  q = if flag { p } else { make_pair(n + 10) }
  (s, m) = q
  "#{s}:#{a}:#{m}"
}

fn drop_rest_field(n: Int) -> String {
  (s, _xs) = make_two_refs(n)
  s
}

# Unpacks a heap 2-slot `Cons` cell right before returning a mixed-ref 2-tuple (exercises dropping
# a live reuse cell in `Emitter::aggregate`), and unpacks a mixed-ref 2-tuple right before
# constructing a heap `Cons` cell (exercises nulling the cell in `Emitter::unpack`).
fn cons_to_tuple(xs: List[String]) -> (String, Int) {
  xs match {
    [head, ..tail] -> (String.append(head, "!"), List.length(tail))
    [] -> ("empty", 0)
  }
}

fn tuple_to_cons(n: Int, tail: List[String]) -> List[String] {
  (s, _k) = make_pair(n)
  [s, ..tail]
}

fn may_fail(n: Int) -> (String, Int) fails ParseErr {
  kept = make_pair(n)
  if n < 0 {
    fail ParseErr(pos: n)
  }
  (s, k) = kept
  (String.append(s, ":ok"), k + 1)
}

fn caller_holds_across_fail(n: Int) -> String {
  live = make_two_refs(n)
  res = may_fail(n) escape {
    ParseErr(pos:) -> ("err:#{pos}", 0)
  }
  (ls, lxs) = live
  (rs, rk) = res
  "#{ls}/#{List.length(lxs)}/#{rs}/#{rk}"
}

fn may_panic(n: Int) -> (String, Int) {
  kept = make_pair(n)
  if n < 0 {
    panic("boom")
  }
  kept
}

fn caller_holds_across_defect(n: Int) -> String {
  Exit.attempt(|| {
    live = make_two_refs(n)
    (s, k) = may_panic(n)
    (ls, _lxs) = live
    "#{ls}+#{s}:#{k}"
  }) match {
    Success(msg) -> msg
    Failure(_) -> "caught"
  }
}

fn main() {
  print(share_across_branches(True, 3))
  print(share_across_branches(False, 3))
  print(drop_rest_field(7))
  (cs, cn) = cons_to_tuple([String.append("a", "b"), String.append("c", "d")])
  print("#{cs}:#{cn}")
  ys = tuple_to_cons(9, [String.append("x", "y")])
  print("#{List.length(ys)}")
  print(caller_holds_across_fail(5))
  print(caller_holds_across_fail(-2))
  print(caller_holds_across_defect(4))
  print(caller_holds_across_defect(-1))
}
"##
    );
    let on = to_c("mixed-ref-rc-on", &src, true, true);
    let checked = run_c("mixed-ref-rc-on", &on);
    assert_eq!(checked.code, 0, "{}", checked.stderr);
    assert!(checked.stderr.is_empty(), "{}", checked.stderr);

    let noopt = run("mixed-ref-rc-noopt", &src, false, true);
    let boxed = run("mixed-ref-rc-boxed", &src, true, false);
    let boxed_noopt = run("mixed-ref-rc-boxed-noopt", &src, false, false);
    for (what, got) in [
        ("by-value without LIR opt", &noopt),
        ("boxed with LIR opt", &boxed),
        ("boxed without LIR opt", &boxed_noopt),
    ] {
        assert_eq!(
            (got.stdout.as_str(), got.stderr.as_str(), got.code),
            (
                checked.stdout.as_str(),
                checked.stderr.as_str(),
                checked.code
            ),
            "{what} differs from optimized by-value build"
        );
    }
    assert_eq!(checked.stdout.lines().count(), 9, "{}", checked.stdout);
}

/// Real-world `Std.Json.parse` (`(Dynamic, Int)` / `(String, Int)`) and `Std.Map.remove`
/// (`(Int, Int, Map[Int, Int])` in `remove_min`/`remove_max`) allocate zero heap tuples.
#[test]
fn std_json_and_map_remove_allocate_zero_heap_tuples() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        "import Std.Json\nimport Std.Map.{{Map}}\n{PRELUDE}{}",
        r##"
fn build_map(n: Int, m: Map[Int, Int]) -> Map[Int, Int] {
  if n == 0 { m } else { build_map(n - 1, m.insert(n, n * 3)) }
}

fn drain_map(n: Int, m: Map[Int, Int]) -> Map[Int, Int] {
  if n == 0 { m } else { drain_map(n - 1, m.remove(n)) }
}

fn main() {
  json = "{\"users\":[{\"name\":\"alice\\n1\",\"scores\":[1,2,3,true,false,null]},{\"name\":\"bob\",\"scores\":[4,5,6]}],\"ok\":true}"
  parsed = Json.parse(json) escape { _ -> panic("json") }
  out = Json.to_string(parsed)

  m = build_map(60, Map.empty())
  m2 = drain_map(40, m)
  print("#{String.byte_size(out)} #{m2.size()}")
}
"##
    );
    let out = to_c("mixed-ref-json-map", &src, true, true);
    let checked = run_c("mixed-ref-json-map", &out);
    assert_eq!(checked.code, 0, "{}", checked.stderr);
    assert!(checked.stderr.is_empty(), "{}", checked.stderr);

    let stats_run = build_and_run(
        &out_dir("mixed-ref-json-map-stats"),
        &out,
        &["-O1", "-DEMELA_ALLOC_STATS"],
    );
    assert_eq!(stats_run.code, 0, "{}", stats_run.stderr);
    let count = |stderr: &str, name: &str| {
        stderr
            .lines()
            .find(|line| line.starts_with(&format!("emela-alloc {name} ")))
            .map(|line| line.rsplit_once(' ').unwrap().1.parse::<u64>().unwrap())
    };
    assert_eq!(
        count(&stats_run.stderr, "tuple"),
        None,
        "expected 0 heap tuple allocations in Std.Json.parse + Std.Map.remove:\n{}",
        stats_run.stderr
    );

    let boxed = to_c("mixed-ref-json-map-boxed", &src, true, false);
    let boxed_stats = build_and_run(
        &out_dir("mixed-ref-json-map-boxed"),
        &boxed,
        &["-O1", "-DEMELA_ALLOC_STATS"],
    );
    assert_eq!(boxed_stats.code, 0, "{}", boxed_stats.stderr);
    assert_eq!(boxed_stats.stdout, checked.stdout);
    assert!(
        count(&boxed_stats.stderr, "tuple").unwrap_or(0) >= 20,
        "expected boxed build to allocate heap tuples:\n{}",
        boxed_stats.stderr
    );
}

/// Perceus unchanged-box elision for scalar-value fields in reused cells: updating a persistent
/// tree holding boxed `Stats` values keeps ancestor `Node`s' boxed `Stats` in place instead of
/// dropping and re-boxing on every ancestor, while properly dropping the old box on changed
/// (`Equal`) updates, removals (`None`), shared trees, and defect unwinding (`EMELA_LEAK_CHECK=1`
/// + sanitizers).
#[test]
fn map_updates_elide_unchanged_scalar_value_boxes_without_leaking() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        "import Std.Exit.{{Exit, Success, Failure}}\n{PRELUDE}{}",
        r##"
type Stats(count: Int, total: Int64, weight: Float)

enum Tree {
  Empty
  Node(key: Int, value: Stats, left: Tree, right: Tree)
}

fn tree_insert(t: Tree, k: Int, v: Stats) -> Tree {
  t match {
    Empty -> Node(key: k, value: v, left: Empty, right: Empty)
    Node(key: nk, value: nv, left:, right:) -> {
      if k < nk {
        Node(key: nk, value: nv, left: tree_insert(left, k, v), right:)
      } else if k > nk {
        Node(key: nk, value: nv, left:, right: tree_insert(right, k, v))
      } else {
        Node(key: nk, value: v, left:, right:)
      }
    }
  }
}

fn tree_update(t: Tree, k: Int, f: fn(Option[Stats]) -> Option[Stats]) -> Tree {
  t match {
    Empty -> f(None) match {
      Some(v) -> Node(key: k, value: v, left: Empty, right: Empty)
      None -> Empty
    }
    Node(key: nk, value: nv, left:, right:) -> {
      if k < nk {
        Node(key: nk, value: nv, left: tree_update(left, k, f), right:)
      } else if k > nk {
        Node(key: nk, value: nv, left:, right: tree_update(right, k, f))
      } else {
        f(Some(nv)) match {
          Some(v) -> Node(key: nk, value: v, left:, right:)
          None -> merge(left, right)
        }
      }
    }
  }
}

fn merge(l: Tree, r: Tree) -> Tree {
  l match {
    Empty -> r
    Node(key:, value:, left:, right:) -> Node(key:, value:, left:, right: merge(right, r))
  }
}

fn build_balanced(lo: Int, hi: Int) -> Tree {
  if lo > hi {
    Empty
  } else {
    mid = (lo + hi) / 2
    s = Stats(count: mid, total: Int64.from_int(mid * 10), weight: Float.from_int(mid) * 0.5)
    Node(key: mid, value: s, left: build_balanced(lo, mid - 1), right: build_balanced(mid + 1, hi))
  }
}

fn insert_existing(i: Int, t: Tree) -> Tree {
  if i == 0 {
    t
  } else {
    k = (i % 64) + 1
    s = Stats(count: i + 100, total: Int64.from_int(i * 3), weight: Float.from_int(k) * 1.25)
    insert_existing(i - 1, tree_insert(t, k, s))
  }
}

fn update_existing(i: Int, t: Tree) -> Tree {
  if i == 0 {
    t
  } else {
    k = (i % 64) + 1
    next = tree_update(t, k, |opt| opt match {
      Some(st) -> Some(Stats(count: st.count + 1, total: st.total + Int64.from_int(1), weight: st.weight + 0.5))
      None -> Some(Stats(count: 1, total: Int64.from_int(1), weight: 0.5))
    })
    update_existing(i - 1, next)
  }
}

fn remove_some(i: Int, t: Tree) -> Tree {
  if i == 0 {
    t
  } else {
    remove_some(i - 1, tree_update(t, i, |_| None))
  }
}

fn tree_stats(t: Tree) -> (Int, Int, Int64) {
  t match {
    Empty -> (0, 0, Int64.from_int(0))
    Node(value:, left:, right:, ..) -> {
      (ls, lc, lt) = tree_stats(left)
      (rs, rc, rt) = tree_stats(right)
      (1 + ls + rs, value.count + lc + rc, value.total + lt + rt)
    }
  }
}

fn summarize(t: Tree) -> String {
  (n, c, tot) = tree_stats(t)
  "#{n}:#{c}:#{tot}"
}

fn main() {
  # 1. Seed 64 keys, then overwrite existing keys 200 times via tree_insert and 200 times via tree_update.
  t0 = build_balanced(1, 64)
  t1 = insert_existing(200, t0)
  t2 = update_existing(200, t1)

  # 2. Shared tree path: keep `t2` live while updating `t3` so `cell == NULL` slow paths run.
  t3 = tree_update(t2, 17, |opt| opt match {
    Some(st) -> Some(Stats(count: st.count + 50, total: st.total, weight: st.weight))
    None -> None
  })

  # 3. Defect inside `tree_update` callback on a uniquely owned tree (exercises DropKind::Cell
  #    releasing kept Stats boxes along on_defect landings).
  defect_res = Exit.attempt(|| {
    tmp = build_balanced(1, 16)
    _ = tree_update(tmp, 8, |_| panic("update boom"))
    0
  }) match {
    Success(_) -> "unexpected"
    Failure(_) -> "caught"
  }

  # 4. Non-reusing drop paths (`tree_update -> None` calling `merge`).
  t4 = remove_some(20, t3)

  print("#{summarize(t2)} | #{summarize(t4)} | #{defect_res}")
}
"##
    );
    let out = to_c("map-kept-boxed", &src, true, true);

    // Emitted C for `tree_insert` / `tree_update` must drop kept boxes with `em_drop_block`
    // on changed slots / unused cell drops and skip re-boxing on unchanged ancestor paths.
    assert!(
        out.main.contains("em_drop_block(EM_SLOT("),
        "expected kept-box `em_drop_block(EM_SLOT(...))` in generated C"
    );
    assert!(
        out.main.contains("if (EM_LIKELY("),
        "expected Perceus reuse specialization split in generated C"
    );

    // Plain `-O1` + ASan/UBSan `-O0` with `EMELA_LEAK_CHECK=1`: 0 leaks, 0 double-frees.
    let checked = run_c("map-kept-boxed", &out);
    assert_eq!(checked.code, 0, "{}", checked.stderr);
    assert!(checked.stderr.is_empty(), "{}", checked.stderr);

    // Compare against all other optimization/layout combinations: identical observable output.
    for (label, opt, vals) in [
        ("by-value without LIR opt", false, true),
        ("boxed with LIR opt", true, false),
        ("boxed without LIR opt", false, false),
    ] {
        let got = run(&format!("map-kept-boxed-{opt}-{vals}"), &src, opt, vals);
        assert_eq!(
            (got.stdout.as_str(), got.stderr.as_str(), got.code),
            (
                checked.stdout.as_str(),
                checked.stderr.as_str(),
                checked.code
            ),
            "{label} differs from optimized by-value build"
        );
    }

    // Measure `Stats` box allocations on a focused tree_insert workload (64 keys, 1000 updates on
    // existing keys). Without unchanged-box elision, ~5 ancestor nodes per update re-box `Stats`
    // (~5000+ extra boxes); with unchanged-box elision, every ancestor keeps its existing `Stats`
    // box in place, so only the initial 64 seed nodes + 1 box per updated leaf allocate.
    let bench_src = format!(
        "{PRELUDE}{}",
        r##"
type Stats(count: Int, total: Int64, weight: Float)

enum Tree {
  Empty
  Node(key: Int, value: Stats, left: Tree, right: Tree)
}

fn build_balanced(lo: Int, hi: Int) -> Tree {
  if lo > hi {
    Empty
  } else {
    mid = (lo + hi) / 2
    s = Stats(count: mid, total: Int64.from_int(mid), weight: 1.0)
    Node(key: mid, value: s, left: build_balanced(lo, mid - 1), right: build_balanced(mid + 1, hi))
  }
}

fn tree_insert(t: Tree, k: Int, v: Stats) -> Tree {
  t match {
    Empty -> Node(key: k, value: v, left: Empty, right: Empty)
    Node(key: nk, value: nv, left:, right:) -> {
      if k < nk {
        Node(key: nk, value: nv, left: tree_insert(left, k, v), right:)
      } else if k > nk {
        Node(key: nk, value: nv, left:, right: tree_insert(right, k, v))
      } else {
        Node(key: nk, value: v, left:, right:)
      }
    }
  }
}

fn churn(i: Int, t: Tree) -> Tree {
  if i == 0 {
    t
  } else {
    k = (i % 64) + 1
    churn(i - 1, tree_insert(t, k, Stats(count: i, total: Int64.from_int(k), weight: 2.0)))
  }
}

fn tree_size(t: Tree) -> Int {
  t match {
    Empty -> 0
    Node(left:, right:, ..) -> 1 + tree_size(left) + tree_size(right)
  }
}

fn main() {
  t = churn(1000, build_balanced(1, 64))
  print("#{tree_size(t)}")
}
"##
    );
    let bench_out = to_c("map-kept-boxed-stats", &bench_src, true, true);
    let stats_run = build_and_run(
        &out_dir("map-kept-boxed-stats"),
        &bench_out,
        &["-O1", "-DEMELA_ALLOC_STATS"],
    );
    assert_eq!(stats_run.code, 0, "{}", stats_run.stderr);
    assert_eq!(stats_run.stdout, "64\n");
    let alloc_count = |name: &str| {
        stats_run
            .stderr
            .lines()
            .find(|line| line.starts_with(&format!("emela-alloc {name} ")))
            .and_then(|line| line.rsplit_once(' '))
            .map(|(_, n)| n.parse::<u64>().unwrap())
            .unwrap_or(0)
    };
    let node_allocs = alloc_count("Node");
    let stats_allocs = alloc_count("Stats");
    assert!(
        node_allocs <= 70,
        "expected <= 70 Node allocations (64 seed nodes, 0 during 1000 updates), got {node_allocs}:\n{}",
        stats_run.stderr
    );
    assert!(
        stats_allocs <= node_allocs + 1010,
        "expected <= {} Stats boxes (1 per seed node + 1 per leaf update, 0 per ancestor), got {stats_allocs}:\n{}",
        node_allocs + 1010,
        stats_run.stderr
    );
}

/// Aggregate `ArrayStoreUnchecked` partial-field update (`n-body` pattern): updating a subset of
/// fields of a value-aggregate array element loaded in the same sequence emits direct member
/// writes only for the changed fields, while remaining bit-identical and leak-free across edge
/// cases (external `sqrt` call in between, swapped fields, all-unchanged copy, intervening array
/// write).
#[test]
fn array_store_unchecked_emits_partial_field_updates_for_aggregates() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        "import Std.Array.{{Array}}\n{PRELUDE}{}",
        r##"
@external(c, "sqrt")
pure fn c_sqrt(x: Float) -> Float

type Body(x: Float, y: Float, z: Float, vx: Float, vy: Float, vz: Float, mass: Float)

fn at(bodies: Array[Body], i: Int) -> Body {
  Array.get(bodies, i) match {
    Some(b) -> b
    None -> panic("out of range")
  }
}

fn attract(bodies: Array[Body], a: Body, i: Int, j: Int, dt: Float) -> Array[Body] {
  if j >= Array.size(bodies) {
    Array.set(bodies, i, a)
  } else {
    b = at(bodies, j)
    dx = a.x - b.x
    dy = a.y - b.y
    dz = a.z - b.z
    d2 = dx * dx + dy * dy + dz * dz
    mag = dt / (d2 * c_sqrt(d2))
    am = a.mass * mag
    bm = b.mass * mag
    moved = Body(vx: b.vx + dx * am, vy: b.vy + dy * am, vz: b.vz + dz * am, ..b)
    next = Body(vx: a.vx - dx * bm, vy: a.vy - dy * bm, vz: a.vz - dz * bm, ..a)
    attract(Array.set(bodies, j, moved), next, i, j + 1, dt)
  }
}

fn velocities(bodies: Array[Body], i: Int, dt: Float) -> Array[Body] {
  if i >= Array.size(bodies) {
    bodies
  } else {
    a = at(bodies, i)
    velocities(attract(bodies, a, i, i + 1, dt), i + 1, dt)
  }
}

fn positions(bodies: Array[Body], i: Int, dt: Float) -> Array[Body] {
  if i >= Array.size(bodies) {
    bodies
  } else {
    a = at(bodies, i)
    moved = Body(x: a.x + dt * a.vx, y: a.y + dt * a.vy, z: a.z + dt * a.vz, ..a)
    positions(Array.set(bodies, i, moved), i + 1, dt)
  }
}

fn damp_velocities(bodies: Array[Body], i: Int, factor: Float) -> Array[Body] {
  if i >= Array.size(bodies) {
    bodies
  } else {
    a = at(bodies, i)
    moved = Body(vx: a.vx * factor, vy: a.vy * factor, vz: a.vz * factor, ..a)
    damp_velocities(Array.set(bodies, i, moved), i + 1, factor)
  }
}

fn swap_xy(bodies: Array[Body], i: Int) -> Array[Body] {
  if i >= Array.size(bodies) {
    bodies
  } else {
    a = at(bodies, i)
    swapped = Body(x: a.y, y: a.x, ..a)
    swap_xy(Array.set(bodies, i, swapped), i + 1)
  }
}

fn identity_pass(bodies: Array[Body], i: Int) -> Array[Body] {
  if i >= Array.size(bodies) {
    bodies
  } else {
    a = at(bodies, i)
    copy = Body(x: a.x, y: a.y, z: a.z, vx: a.vx, vy: a.vy, vz: a.vz, mass: a.mass)
    identity_pass(Array.set(bodies, i, copy), i + 1)
  }
}

fn simulate(bodies: Array[Body], steps: Int) -> Array[Body] {
  if steps <= 0 {
    bodies
  } else {
    simulate(positions(velocities(bodies, 0, 0.01), 0, 0.01), steps - 1)
  }
}

fn main() {
  init = Array.from_list([
    Body(x: 0.0, y: 0.0, z: 0.0, vx: 0.0, vy: 0.0, vz: 0.0, mass: 39.47841760435743),
    Body(x: 4.8414314424647209, y: -1.1603200440274284, z: -0.1036220444711231, vx: 0.6063263929958320, vy: 2.8119868449162600, vz: -0.0252183616598876, mass: 0.0376936748703895),
    Body(x: 8.3433667182445799, y: 4.1247985641243048, z: -0.4035234171143214, vx: -1.0107743461787924, vy: 1.8256623712304119, vz: 0.0084157613765842, mass: 0.0112863261319688),
  ])
  b1 = simulate(init, 20)
  b2 = damp_velocities(b1, 0, 0.999)
  b3 = swap_xy(b2, 0)
  b4 = identity_pass(b3, 0)
  out = Array.fold(b4, from: "", f: |acc, b| {
    row = "#{Float.to_string(b.x)},#{Float.to_string(b.y)},#{Float.to_string(b.z)},#{Float.to_string(b.vx)},#{Float.to_string(b.vy)},#{Float.to_string(b.vz)},#{Float.to_string(b.mass)};"
    String.append(acc, row)
  })
  print(out)
}
"##
    );
    let out = to_c("nbody-partial-store", &src, true, true);

    // Must emit partial-field `em_p->f3/f4/f5` (`damp_velocities`) and `em_p->f0/f1/f2`
    // (`positions`) writes via `em_array_at_agg` instead of whole-struct 56-byte stores.
    let blocks: Vec<&str> = out
        .main
        .split("*em_p = (")
        .skip(1)
        .map(|rest| rest.split_once('}').map_or(rest, |(b, _)| b))
        .collect();
    assert!(
        blocks.len() >= 2,
        "expected >= 2 partial-field store blocks (damp_velocities + positions), got {}",
        blocks.len()
    );
    let has_vel_only = blocks.iter().any(|b| {
        b.contains("em_p->f3 =")
            && b.contains("em_p->f4 =")
            && b.contains("em_p->f5 =")
            && !b.contains("em_p->f0 =")
            && !b.contains("em_p->f1 =")
            && !b.contains("em_p->f2 =")
            && !b.contains("em_p->f6 =")
    });
    let has_pos_only = blocks.iter().any(|b| {
        b.contains("em_p->f0 =")
            && b.contains("em_p->f1 =")
            && b.contains("em_p->f2 =")
            && !b.contains("em_p->f3 =")
            && !b.contains("em_p->f4 =")
            && !b.contains("em_p->f5 =")
            && !b.contains("em_p->f6 =")
    });
    assert!(
        has_vel_only,
        "expected damp_velocities partial-field store writing only f3, f4, f5"
    );
    assert!(
        has_pos_only,
        "expected positions partial-field store writing only f0, f1, f2"
    );

    // Verify bit-identical results and 0 leaks across plain `-O1`, ASan/UBSan `-O0`, unoptimized,
    // and boxed builds.
    let checked = run_c("nbody-partial-store", &out);
    assert_eq!(checked.code, 0, "{}", checked.stderr);
    assert!(checked.stderr.is_empty(), "{}", checked.stderr);

    for (label, opt, vals) in [
        ("by-value without LIR opt", false, true),
        ("boxed with LIR opt", true, false),
        ("boxed without LIR opt", false, false),
    ] {
        let got = run(
            &format!("nbody-partial-store-{opt}-{vals}"),
            &src,
            opt,
            vals,
        );
        assert_eq!(
            (got.stdout.as_str(), got.stderr.as_str(), got.code),
            (
                checked.stdout.as_str(),
                checked.stderr.as_str(),
                checked.code
            ),
            "{label} differs from partial-field store build"
        );
    }
}

/// A Bytes argument occupies two C parameters, even with handles on
/// both sides of it. The export boxes incoming handles and unwraps its
/// result before returning to the host (`[target.native.export]`).
#[test]
fn exported_handles_around_a_byte_slice() {
    let src = r#"import Std.Bytes.{Bytes}

@external
type Handle

@export(c, "pick_handle")
fn pick(a: Handle, data: Bytes, b: Handle) -> Handle {
  if Bytes.size(data) == 0 { b } else { a }
}

fn main() {}
"#;
    let mut out = common::to_c_built(src).unwrap_or_else(|e| panic!("{e:#?}"));
    // A raw host pointer cannot be used as a reference-counted object.
    assert!(out.main.contains("em_host_box("), "{}", out.main);
    if cc().is_none() {
        return;
    }
    // Call from the host before the program starts. A call back into
    // an export while Emela is running would be a defect.
    out.main.push_str(
        r#"
#include <stdio.h>
__attribute__((constructor)) static void check_handles(void) {
  int a = 1, b = 2;
  const uint8_t data[] = {0, 255};
  void *nonempty = pick_handle(&a, data, sizeof data, &b);
  void *empty = pick_handle(&a, NULL, 0, &b);
  printf("%d %d\n", nonempty == &a, empty == &b);
}
"#,
    );
    let run = build_and_run(&out_dir("export-handles-bytes"), &out, &["-O0"]);
    assert_eq!(run.code, 0, "{run:?}");
    assert_eq!(run.stdout, "1 1\n");
    assert!(run.stderr.is_empty(), "{run:?}");
}

/// `dbg` shows a value of an `@external type` as `<external Name>`, whatever its type arguments
/// are, and nothing of the pointer (`[trait.builtin]`).
#[test]
fn dbg_shows_the_name_of_a_host_type() {
    let src = r#"@external
type Handle

@external
type Row[A]

@external(c, "emela_test_handle")
pure fn handle() -> Handle

@external(c, "emela_test_row")
pure fn row() -> Row[Int]

fn main() {
  _ = dbg(handle())
  _ = dbg([Some(row())])
}
"#;
    let mut out = common::to_c_built(src).unwrap_or_else(|e| panic!("{e:#?}"));
    if cc().is_none() {
        return;
    }
    out.main.push_str(
        r#"
static int emela_test_object;
void *emela_test_handle(void) { return &emela_test_object; }
void *emela_test_row(void) { return &emela_test_object; }
"#,
    );
    let run = build_and_run(&out_dir("dbg-host-types"), &out, &["-O0"]);
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (0, "<external Handle>\n[Some(<external Row>)]\n"),
        "{run:?}"
    );
}
