//! Tests for the split of loop variables (`emela_core::opt::loop::split`).
//!
//! The behaviour is checked on every target by the mutation pair `split_vars_fused.emel` /
//! `split_vars_expanded.emel` of the driver. The tests here fix which folds are split and, more
//! important, which are not. The loops a source cannot write are in the module's own tests.

use crate::support;

use emela_core::dump;
use support::lower_files_with_stats;

/// How many loop variables are split in `function`, and the dump of the function `f`.
fn split(function: &str, call: &str) -> (u32, String) {
    let source = format!(
        "import Std.Array.{{Array}}\n\ntype Pt(x: Float, y: Float)\n\n{function}\n\n\
         fn main() {{\n  xs = Array.from_list([3, 1, 2])\n  dbg({call})\n}}\n"
    );
    let (m, stats) = lower_files_with_stats(&[("main.emel", &source)], true);
    emela_core::verify(&m).unwrap();
    let ir = dump(&m);
    let body = ir.split("fn f(").nth(1).expect("f is in the dump");
    (
        stats.split_vars,
        body.split("\nfn ").next().unwrap().to_owned(),
    )
}

/// The value is made once, after the loop.
#[test]
fn a_fold_that_keeps_the_best_element_makes_one_option() {
    let (n, f) = split(
        "\
fn f(xs: Array[Int]) -> Option[(Int, Pt)] {
  Array.fold(xs, None, |best, x| {
    best match {
      Some((low, _)) where low <= x -> best
      _ -> Some((x, Pt(x: Float.from_int(x), y: 1.0)))
    }
  })
}",
        "f(xs)",
    );
    assert_eq!(n, 1, "{f}");
    assert_eq!(f.matches("Option.Some").count(), 1, "{f}");
    assert_eq!(f.matches("Pt.Pt").count(), 1, "{f}");
    assert!(!f.contains("match"), "{f}");
}

/// Each of these would allocate more than the source, change what a closure captures, or is not
/// numbers.
#[test]
fn what_would_not_gain_is_left_alone() {
    let cases = [
        (
            "read whole in every iteration",
            "fn f(xs: Array[Int]) -> Option[Int] { Array.fold(xs, None, |acc, x| {\n\
             _ = dbg(acc)\n if x > 1 { Some(x) } else { acc } }) }",
            "f(xs)",
        ),
        (
            "captured by a function value",
            "fn f(xs: Array[Int]) -> Option[Int] { Array.fold(xs, None, |acc, x| {\n\
             g = |n: Int| acc match { Some(m) -> m + n\n None -> n }\n Some(g(x) + g(1)) }) }",
            "f(xs)",
        ),
        (
            "a next value from a call",
            "fn next(x: Int) -> Option[Int] { if x > 0 { next(x - 5) } else { Some(x) } }\n\
             fn f(xs: Array[Int]) -> Option[Int] { Array.fold(xs, None, |acc, x| acc match {\n\
             None -> next(x)\n Some(n) -> Some(n + x) }) }",
            "f(xs)",
        ),
        (
            "a field that is a reference",
            "fn f(xs: Array[Int]) -> Option[String] { Array.fold(xs, None, |acc, x| acc match {\n\
             None -> Some(\"a\")\n Some(s) -> Some(\"#{s}#{x}\") }) }",
            "f(xs)",
        ),
        (
            "an enum inside",
            "fn f(xs: Array[Int]) -> Option[Option[Int]] { Array.fold(xs, None, |acc, x| acc match {\n\
             None -> Some(None)\n Some(_) -> Some(Some(x)) }) }",
            "f(xs)",
        ),
        (
            "a literal inside a field",
            "fn f(xs: Array[Int]) -> Option[Int] { Array.fold(xs, None, |acc, x| acc match {\n\
             Some(3) -> None\n _ -> Some(x) }) }",
            "f(xs)",
        ),
        (
            "nothing is made in the loop",
            "fn f(xs: Array[Int]) -> Option[Int] { Array.fold(xs, Some(1), |acc, x| \
             if x > 1 { None } else { acc }) }",
            "f(xs)",
        ),
        (
            "an init from outside",
            "fn f(xs: Array[Int], from: Option[Int]) -> Option[Int] { Array.fold(xs, from, |acc, x| \
             acc match { Some(n) where n < x -> acc\n _ -> Some(x) }) }",
            "f(xs, Some(2))",
        ),
        (
            "too many numbers",
            "fn f(xs: Array[Int]) -> Option[((Int, Int, Int), (Int, Int, Int), (Int, Int, Int))] {\n\
             Array.fold(xs, None, |acc, x| acc match { None -> Some(((x, x, x), (x, x, x), (x, x, x)))\n\
             _ -> acc }) }",
            "f(xs)",
        ),
    ];
    for (what, function, call) in cases {
        let (n, f) = split(function, call);
        assert_eq!(n, 0, "{what}: {f}");
    }
}
