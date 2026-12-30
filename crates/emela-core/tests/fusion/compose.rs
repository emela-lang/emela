//! Tests for the law `array_compose` and the group of passes it runs in
//! (`emela_core::opt::elementwise`), on programs that use a vector as a library writes it: generic
//! over the element, a record around the array, a check of the sizes and a checked read.
//!
//! The unit tests next to the passes show each rule on IR built by hand. These show that the shapes
//! lowering, monomorphisation and δ reduction leave are the ones the passes know, and that a program
//! outside the preconditions keeps its loops. That the output stays the same is checked by the
//! pair `vector_chain_fused.emel` / `vector_chain_expanded.emel` of `emela-driver/tests/opt_diff.rs`
//! and by the corpus program `array_compose.emel`.

use crate::support;

use emela_core::intrinsics::Builtin;
use emela_core::opt::Stats;
use emela_core::{Expr, Function, Module, dump};
use support::lower_files_mono_with_stats;

/// The vector. Each case below adds a function to it.
const VECTOR: &str = "\
import Std.Array.{Array}

trait Ring {
  fn plus(self, other: Self) -> Self
  fn times(self, other: Self) -> Self
}

impl Float: Ring {
  fn plus(self, other) { self + other }
  fn times(self, other) { self * other }
}

impl Int: Ring {
  fn plus(self, other) { self + other }
  fn times(self, other) { self * other }
}

type Dual(value: Float, slope: Float)

impl Dual: Ring {
  fn plus(self, other) { Dual(self.value + other.value, self.slope + other.slope) }
  fn times(self, other) {
    Dual(self.value * other.value, self.slope * other.value + self.value * other.slope)
  }
}

type Vector[T](values: Array[T])

fn at[T](values: Array[T], index: Int) -> T {
  Array.get(values, index) match {
    Some(x) -> x
    None    -> panic(\"no element\")
  }
}

fn same_size[T](a: Vector[T], b: Vector[T]) -> () {
  if Array.size(a.values) != Array.size(b.values) { panic(\"sizes\") }
}

fn add[T: Ring](a: Vector[T], b: Vector[T]) -> Vector[T] {
  same_size(a, b)
  x = a.values
  y = b.values
  Vector(Array.from_list(List.range(0, Array.size(x)).map(|i| at(x, i).plus(at(y, i)))))
}

fn scale[T: Ring](v: Vector[T], k: T) -> Vector[T] {
  x = v.values
  Vector(Array.from_list(List.range(0, Array.size(x)).map(|i| at(x, i).times(k))))
}

error Sizes

fn check_sizes[T](a: Vector[T], b: Vector[T]) -> () fails Sizes {
  if Array.size(a.values) != Array.size(b.values) { fail Sizes }
}

fn halves(v: Vector[Int], d: Int) -> Vector[Int] {
  x = v.values
  Vector(Array.from_list(List.range(0, Array.size(x)).map(|i| at(x, i) / d)))
}

";

/// The name of the function of `cases[k]` in the module of [`lower`].
fn name(k: usize) -> String {
    format!("run_{k}")
}

/// The module and the counters of [`VECTOR`] with the function of each case, for the backend of
/// `language`. One module has all of them, because lowering the core library takes most of the
/// time. `main` uses each as a value, so that it stays a function.
fn lower(cases: &[Case], language: &str, optimize: bool) -> (Module, Stats) {
    let mut source = VECTOR.to_owned();
    let mut main = "\nfn main() {\n".to_owned();
    for (k, case) in cases.iter().enumerate() {
        source += &case
            .run
            .replacen("fn run(", &format!("\nfn {}(", name(k)), 1);
        source += "\n";
        main += &format!("  dbg({})\n", name(k));
    }
    source += &main;
    source += "  ()\n}\n";
    lower_files_mono_with_stats(&[("main.emel", &source)], language, optimize)
}

/// The function of `cases[k]`, and the ones lowering made of the loops in it.
fn functions(m: &Module, k: usize) -> Vec<&Function> {
    let (name, inner) = (name(k), format!("{}$", name(k)));
    let found: Vec<_> = m
        .functions
        .iter()
        .map(|(_, f)| f)
        .filter(|f| f.name == name || f.name.starts_with(&inner))
        .collect();
    assert!(!found.is_empty(), "no function `{name}`");
    found
}

/// The sum of `count` over the bodies of [`functions`].
fn total(m: &Module, k: usize, count: fn(&Expr) -> u32) -> u32 {
    functions(m, k).iter().map(|f| count(&f.body)).sum()
}

/// The number of `ArrayMapRange` in `e`: the arrays it builds with a loop.
fn loops(e: &Expr) -> u32 {
    let mut count = u32::from(matches!(
        e,
        Expr::Builtin {
            op: Builtin::ArrayMapRange,
            ..
        }
    ));
    e.for_each_child(&mut |c| count += loops(c));
    count
}

/// The number of `escape` in `e`.
fn escapes(e: &Expr) -> u32 {
    let mut count = u32::from(matches!(e, Expr::Escape { .. }));
    e.for_each_child(&mut |c| count += escapes(c));
    count
}

/// The dump of [`functions`], without the rest of the module.
fn functions_dump(m: &Module, k: usize) -> String {
    let ir = dump(m);
    let one = |f: &&Function| {
        let start = ir.find(&format!("fn {}(", f.name)).expect("the function");
        let end = ir[start..].find("\n}").map_or(ir.len(), |n| start + n);
        &ir[start..end]
    };
    functions(m, k)
        .iter()
        .map(one)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The number of panics in `e`: each check of a library that is left has one.
fn panics(e: &Expr) -> u32 {
    let mut count = u32::from(matches!(
        e,
        Expr::Builtin {
            op: Builtin::Panic,
            ..
        }
    ));
    e.for_each_child(&mut |c| count += panics(c));
    count
}

/// A function `run` that chains loops over arrays.
struct Case {
    name: &'static str,
    run: &'static str,
    /// The loops that are left in it.
    left: u32,
    /// The producers that were composed.
    composed: u32,
}

/// Programs whose loops become one.
const COMPOSED: &[Case] = &[
    Case {
        name: "a chain",
        run: "fn run(a: Vector[Float], b: Vector[Float], c: Vector[Float]) -> Vector[Float] {
  a.add(b.scale(2.0)).add(c)
}",
        left: 1,
        composed: 2,
    },
    Case {
        name: "a chain of Int",
        run: "fn run(a: Vector[Int], b: Vector[Int], c: Vector[Int]) -> Vector[Int] {
  a.add(b.scale(2)).add(c)
}",
        left: 1,
        composed: 2,
    },
    Case {
        name: "a chain of records",
        run: "fn run(a: Vector[Dual], b: Vector[Dual], k: Dual) -> Vector[Dual] {
  a.add(b.scale(k)).scale(k)
}",
        left: 1,
        composed: 2,
    },
    Case {
        name: "both operands are chains",
        run: "fn run(a: Vector[Float], b: Vector[Float]) -> Vector[Float] {
  a.scale(2.0).add(b.scale(3.0))
}",
        left: 1,
        composed: 2,
    },
    Case {
        name: "two readers that become one",
        run: "fn run(a: Vector[Float], b: Vector[Float]) -> Vector[Float] {
  t = b.scale(2.0)
  a.add(t).add(t)
}",
        left: 1,
        composed: 2,
    },
    Case {
        name: "one reader twice",
        run: "fn run(a: Vector[Float]) -> Vector[Float] {
  t = a.scale(2.0)
  t.add(t)
}",
        left: 1,
        composed: 1,
    },
    Case {
        name: "the size of the array between is read later",
        run: "fn run(a: Vector[Float]) -> (Vector[Float], Int) {
  t = a.scale(2.0)
  (t.scale(3.0), Array.size(t.values))
}",
        left: 1,
        composed: 1,
    },
    Case {
        name: "a part of the array",
        run: "fn run(a: Vector[Float]) -> Array[Float] {
  t = a.scale(2.0).values
  Array.from_list(List.range(2, Array.size(t)).map(|i| at(t, i)))
}",
        left: 1,
        composed: 1,
    },
    Case {
        name: "the reader is in a branch",
        run: "fn run(a: Vector[Float], b: Bool) -> Vector[Float] {
  t = a.scale(2.0)
  if b { t.scale(3.0) } else { a }
}",
        left: 1,
        composed: 1,
    },
    Case {
        name: "a guard that fails",
        run: "fn run(a: Vector[Float], b: Vector[Float]) -> Vector[Float] fails Sizes {
  t = b.scale(2.0)
  check_sizes(a, t)
  a.add(t).scale(3.0)
}",
        left: 1,
        composed: 2,
    },
    Case {
        name: "a guard whose failure is handled around the chain",
        run: "fn run(a: Vector[Float], b: Vector[Float]) -> Vector[Float] {
  {
    t = b.scale(2.0)
    check_sizes(a, t)
    a.add(t).scale(3.0)
  } escape { Sizes -> a }
}",
        left: 1,
        composed: 2,
    },
    Case {
        name: "in every turn of a loop",
        run: "fn run(a: Vector[Float], b: Vector[Float], n: Int) -> Vector[Float] {
  loop go(i: 0, v: a) {
    if i < n { go(i + 1, v.add(b.scale(2.0))) } else { v }
  }
}",
        left: 1,
        composed: 1,
    },
];

/// Programs outside the preconditions of the law.
const DECLINED: &[Case] = &[
    Case {
        name: "the next element",
        run: "fn run(a: Vector[Float]) -> Array[Float] {
  t = a.scale(2.0).values
  Array.from_list(List.range(0, Array.size(t) - 1).map(|i| at(t, i + 1)))
}",
        left: 2,
        composed: 0,
    },
    Case {
        name: "the array is also a result",
        run: "fn run(a: Vector[Float]) -> (Vector[Float], Vector[Float]) {
  t = a.scale(2.0)
  (t.scale(3.0), t)
}",
        left: 2,
        composed: 0,
    },
    Case {
        name: "two loops that stay two",
        run: "fn run(a: Vector[Float]) -> (Vector[Float], Vector[Float]) {
  t = a.scale(2.0)
  (t.scale(3.0), t.scale(4.0))
}",
        left: 3,
        composed: 0,
    },
    Case {
        name: "a lambda captures the array",
        run: "fn run(a: Vector[Float]) -> (Vector[Float], fn() -> Vector[Float]) {
  t = a.scale(2.0)
  (t.scale(3.0), || t)
}",
        left: 2,
        composed: 0,
    },
    Case {
        name: "a loop inside the reader",
        run: "fn run(a: Vector[Float]) -> Array[Float] {
  t = a.scale(2.0).values
  n = Array.size(t)
  Array.from_list(List.range(0, n).map(|i| loop go(j: 0, s: 0.0) {
    if j < n { go(j + 1, s + at(t, i)) } else { s }
  }))
}",
        left: 2,
        composed: 0,
    },
    Case {
        name: "the element may stop the program",
        run: "fn run(a: Vector[Int], d: Int) -> Vector[Int] {
  a.halves(d).scale(3)
}",
        left: 2,
        composed: 0,
    },
    Case {
        name: "the sizes are not compared",
        run: "fn run(a: Vector[Float], b: Vector[Float]) -> Array[Float] {
  t = a.scale(2.0).values
  y = b.values
  Array.from_list(List.range(0, Array.size(y)).map(|i| at(t, i) + at(y, i)))
}",
        left: 2,
        composed: 0,
    },
    Case {
        name: "the reader starts at a number that may be negative",
        run: "fn run(a: Vector[Float], from: Int) -> Array[Float] {
  t = a.scale(2.0).values
  Array.from_list(List.range(from, Array.size(t)).map(|i| at(t, i)))
}",
        left: 2,
        composed: 0,
    },
    Case {
        name: "a write between the loops",
        run: "fn run(a: Array[Float]) -> Vector[Float] {
  t = Vector(a).scale(2.0)
  Vector(Array.set(a, 0, 1.0)).add(t)
}",
        left: 2,
        composed: 0,
    },
    Case {
        name: "the reader is in a loop and the producer in front of it",
        run: "fn run(a: Vector[Float], b: Vector[Float], n: Int) -> Vector[Float] {
  t = b.scale(2.0)
  loop go(i: 0, v: a) {
    if i < n { go(i + 1, v.add(t)) } else { v }
  }
}",
        left: 2,
        composed: 0,
    },
    Case {
        name: "a fold reads the array",
        run: "fn run(a: Vector[Float]) -> Float {
  t = a.scale(2.0).values
  n = Array.size(t)
  loop go(i: 0, s: 0.0) { if i < n { go(i + 1, s + at(t, i)) } else { s } }
}",
        left: 1,
        composed: 0,
    },
];

fn check(cases: &[Case]) {
    for language in ["c", "js", "wasm"] {
        let (m, stats) = lower(cases, language, true);
        assert!(
            emela_core::verify(&m).is_ok(),
            "ill-formed IR on {language}"
        );
        for (k, case) in cases.iter().enumerate() {
            assert_eq!(
                total(&m, k, loops),
                case.left,
                "`{}` on {language}: {stats:?}\n{}",
                case.name,
                functions_dump(&m, k)
            );
            assert_eq!(total(&m, k, escapes), 0, "`{}` on {language}", case.name);
        }
        let composed: u32 = cases.iter().map(|case| case.composed).sum();
        assert_eq!(stats.array_compose, composed, "{language}: {stats:?}");
    }
}

/// The chains of a library become one loop, for every element type and every backend.
#[test]
fn a_chain_of_operations_is_one_loop() {
    check(COMPOSED);
}

/// A program outside the preconditions keeps every loop.
#[test]
fn a_loop_outside_the_preconditions_stays() {
    check(DECLINED);
}

/// The composed loop tests no index: only the two checks of the sizes are left.
#[test]
fn a_composed_loop_has_no_index_test() {
    let (m, stats) = lower(&COMPOSED[..1], "c", true);
    assert_eq!(total(&m, 0, panics), 2, "{}", functions_dump(&m, 0));
    assert!(stats.in_range >= 5, "{stats:?}");
}

/// With the optimisation off, the operations are still called.
#[test]
fn no_opt_leaves_the_operations() {
    let (_, stats) = lower(COMPOSED, "c", false);
    assert!(stats.is_empty(), "{stats:?}");
}

/// The same program gives the same IR each time.
#[test]
fn the_result_is_deterministic() {
    let first = lower(COMPOSED, "c", true);
    let second = lower(COMPOSED, "c", true);
    assert_eq!(dump(&first.0), dump(&second.0));
    assert_eq!(first.1, second.1);
}
