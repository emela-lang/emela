//! Tests for the reuse of a matched value (`emela_core::opt::reduce::rebuild`).
//!
//! The behaviour is checked on every target by the mutation pair `rebuild_fused.emel` /
//! `rebuild_expanded.emel` of the driver. The tests here fix which constructors are replaced and,
//! more important, which are not.

use crate::support;

use emela_core::dump;
use emela_core::opt::Rules;
use support::lower_files_with_rules;

const REBUILD: Rules = Rules {
    rebuild: true,
    ..Rules::none()
};

/// How often the rule fires on `source`, and the dump of the function `f`.
fn rebuilt(source: &str) -> (u32, String) {
    let (m, stats) = lower_files_with_rules(&[("main.emel", source)], REBUILD);
    emela_core::verify(&m).unwrap();
    let ir = dump(&m);
    // Match the top-level function, skipping operations such as `suspend fn finish`.
    let (_, body) = ir.split_once("\nfn f").expect("f is in the dump");
    (
        stats.rebuild,
        body.split("\nfn ").next().unwrap().to_owned(),
    )
}

/// Nested matches are put together from the inside: the tuple, and then the `Some` around it.
#[test]
fn an_accumulator_that_is_put_together_again_is_the_accumulator() {
    let (n, f) = rebuilt(
        "\
fn f(best: Option[(Int, Float)], d: Float) -> Option[(Int, Float)] {
  best match {
    None       -> None
    Some(pair) -> {
      (at, low) = pair
      if d < low { Some((at + 1, d)) } else { Some((at, low)) }
    }
  }
}

fn main() {
  dbg(f(Some((1, 2.0)), 3.0))
}
",
    );
    assert_eq!(n, 2, "{f}");
    // The `Some` of the better element is still made.
    assert_eq!(f.matches("Option.Some").count(), 2, "{f}");
}

/// The same value in one nested pattern, and a record.
#[test]
fn a_nested_pattern_and_a_record_are_reused() {
    let (n, f) = rebuilt(
        "\
type Pt(x: Float, y: Float)

fn f(p: (Pt, Int), up: Bool) -> (Pt, Int) {
  p match {
    (Pt(x, y), n) -> if up { (Pt(x: x, y: y), n + 1) } else { (Pt(x: x, y: y), n) }
  }
}

fn main() {
  dbg(f((Pt(x: 1.0, y: 2.0), 3), True))
}
",
    );
    // Only the whole value has a name; the record alone does not.
    assert_eq!(n, 1, "{f}");
}

/// Each of these looks alike and is another value, another type or another cost.
#[test]
fn what_is_not_the_matched_value_is_left_alone() {
    let cases = [
        (
            "the fields in another order",
            "fn f(p: (Int, Int)) -> (Int, Int) { p match { (a, b) -> (b, a) } }",
            "f((1, 2))",
        ),
        (
            "a literal pattern: 0.0 matches -0.0",
            "fn f(p: (Float, Int)) -> (Float, Int) { p match { (0.0, n) -> (0.0, n)\n _ -> p } }",
            "f((0.0, 2))",
        ),
        (
            "an ignored field",
            "fn f(p: (Int, Int)) -> (Int, Int) { p match { (a, _) -> (a, a) } }",
            "f((1, 2))",
        ),
        (
            "the same constructor at another type",
            "enum Res[A, E] { Good(a: A), Bad(e: E) }\n\
             fn f(r: Res[Int, Bool]) -> Res[Float, Bool] {\n\
             r match { Good(n) -> Good(1.5)\n Bad(e) -> Bad(e) } }",
            "f(Bad(True))",
        ),
        (
            "another constructor with the same fields",
            "enum Side { Left(n: Int), Right(n: Int) }\n\
             fn f(s: Side) -> Side { s match { Left(n) -> Right(n)\n Right(n) -> Left(n) } }",
            "f(Left(1))",
        ),
        (
            "a field that holds other values",
            "fn f(p: (Int, String)) -> (Int, String) { p match { (n, s) -> (n, s) } }",
            "f((1, \"a\"))",
        ),
        (
            "a value of a type parameter",
            "fn f[A](p: (Int, A)) -> (Int, A) { p match { (n, x) -> (n, x) } }",
            "f((1, 2))",
        ),
        (
            "a constructor without fields",
            "fn f(o: Option[Int]) -> Option[Int] { o match { None -> None\n Some(n) -> Some(n + 1) } }",
            "f(Some(1))",
        ),
        (
            "inside a lambda",
            "fn f(p: (Int, Int)) -> fn() -> (Int, Int) { p match { (a, b) -> || (a, b) } }",
            "f((1, 2))()",
        ),
        (
            "a value the function made",
            "fn f(n: Int) -> (Int, Int) { p = (n, n + 1)\n\
             p match { (a, b) -> if a > 3 { (a, b) } else { (0, 0) } } }",
            "f(1)",
        ),
    ];
    for (what, function, call) in cases {
        let source = format!("{function}\n\nfn main() {{\n  dbg({call})\n}}\n");
        let (n, f) = rebuilt(&source);
        assert_eq!(n, 0, "{what}: {f}");
    }
}
