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
    let body = ir
        .split("\nfn f")
        .find(|rest| rest.starts_with(['(', '[']))
        .expect("f is in the dump");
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

#[test]
fn a_fold_that_keeps_a_product_holds_its_fields() {
    let cases = [
        (
            "numbers",
            1,
            "fn f(xs: Array[Int]) -> Float {\n\
             end = Array.fold(xs, Pt(x: 0.0, y: 1.0), |p, x| Pt(x: p.x + p.y, y: Float.from_int(x)))\n\
             end.x - end.y }",
        ),
        (
            "references",
            1,
            "fn f(xs: Array[Int]) -> Int {\n\
             (seen, _) = Array.fold(xs, ([], \"\"), |(seen, text), x| {\n\
             ([x, ..seen], \"#{text}#{x}\") })\n List.length(seen) }",
        ),
        (
            "a next value for each branch",
            1,
            "fn f(xs: Array[Int]) -> Int {\n\
             (a, b) = Array.fold(xs, (0, 0), |acc, x| {\n (a, b) = acc\n\
             if x > 1 { (a + x, b) } else { if x > 0 { acc } else { (b, a) } } })\n a - b }",
        ),
        (
            "a product inside",
            2,
            "fn f(xs: Array[Int]) -> Int {\n\
             ((a, b), n) = Array.fold(xs, ((0, 1), 2), |((a, b), n), x| ((b, a + x), n + 1))\n\
             a + b + n }",
        ),
        (
            "an option inside",
            2,
            "fn f(xs: Array[Int]) -> Int {\n\
             (low, n) = Array.fold(xs, (None, 0), |(low, n), x| (low match {\n\
             Some(l) where l <= x -> low\n _ -> Some(x) }, n + 1))\n Option.or(low, n) }",
        ),
    ];
    for (what, splits, function) in cases {
        let (n, f) = split(function, "f(xs)");
        assert_eq!(n, splits, "{what}: {f}");
        // What is made is made after the loop, and goes to the next iteration without a name.
        assert!(!f.contains("let part"), "{what}: {f}");
        for made in ["Pt.Pt(", "Option.Some("] {
            assert!(f.matches(made).count() <= 1, "{what}: {f}");
        }
    }
}

#[test]
fn a_match_that_one_field_decides_tests_that_field() {
    let (n, f) = split(
        "\
fn f(xs: Array[Int]) -> Int {
  list = Array.to_list(xs)
  (_, sum) = Array.fold(xs, (list, 0), |at, y| {
    at match {
      ([], sum)                      -> ([], sum + y)
      ([x, ..], sum) where sum > 9   -> ([x], 0)
      ([x, ..rest], sum)             -> (rest, sum + x)
    }
  })
  sum
}",
        "f(xs)",
    );
    assert_eq!(n, 1, "{f}");
    assert!(f.contains("match acc%4 {"), "{f}");
}

#[test]
fn a_product_from_outside_is_taken_apart_once() {
    let cases = [
        (
            "the end reads a field",
            1,
            "fn f(at: (Int, Int)) -> Int {\n (a, b) = at\n\
             if a > 9 { b } else { f((a + 1, a * b)) } }",
        ),
        (
            "the end gives a next value",
            1,
            "fn f(at: (Int, Int)) -> (Int, Int) {\n (a, b) = at\n next = (b, a + 1)\n\
             if a > 9 { next } else { f(next) } }",
        ),
        (
            "the end gives a swapped value",
            1,
            "fn f(at: (Int, Int)) -> (Int, Int) {\n (a, b) = at\n next = (b, a)\n\
             if a > 9 { next } else { f(next) } }",
        ),
        (
            "a product inside",
            2,
            "fn f(at: ((Int, Int), Int)) -> Int {\n ((a, b), n) = at\n\
             if n > 9 { a } else { f(((b, a + n), n + 1)) } }",
        ),
        (
            "the end gives the value back",
            1,
            "fn f(at: (Int, Int)) -> (Int, Int) {\n (a, b) = at\n\
             if a > 9 { at } else { f((a + 1, a * b)) } }",
        ),
    ];
    for (what, splits, function) in cases {
        let at = if splits == 2 { "((x, 1), 2)" } else { "(x, 1)" };
        let (n, f) = split(function, &format!("xs |> Array.map(|x| f({at}))"));
        assert_eq!(n, splits, "{what}: {f}");
        let before = f.split("loop(").next().unwrap();
        assert_eq!(before.matches("match").count(), n as usize, "{what}: {f}");
    }
}

/// The inner loop keeps the tuples of `seed` whole. Made in its init, they would be made in every
/// iteration of the outer loop.
#[test]
fn what_is_made_once_is_not_made_in_an_outer_loop() {
    let (n, f) = split(
        "\
fn f(xs: Array[Int], a: Int) -> Int {
  seed = ((a, 1), (2, a), 0)
  Array.fold(xs, 0, |sum, x| {
    ((b, _), _, n) = Array.fold(xs, seed, |(p, q, n), y| if y > x { (q, p, n) } else { (p, q, n + y) })
    sum + b * n
  })
}",
        "f(xs, 5)",
    );
    assert_eq!(n, 0, "{f}");
}

/// The bounds test of `Array.get` leaves the outer loop, which is copied into both branches, and
/// each copy binds `start` to a value of its own.
#[test]
fn a_loop_starts_from_the_value_of_its_own_branch() {
    let cases = [
        (
            "an option",
            "best = Array.fold(xs, start, |best, y| best match {
               Some((low, _)) where low <= y -> best
               _ -> Some((y, x)) })",
        ),
        (
            "an option in a tuple",
            "(best, _) = Array.fold(xs, (start, 0), |(best, n), y| best match {
               Some((low, _)) where low <= y -> (best, n + 1)
               _ -> (Some((y, x)), n + 1) })",
        ),
    ];
    for (what, fold) in cases {
        let function = format!(
            "\
fn f(xs: Array[Int], vs: Array[Int]) -> Int {{
  Array.fold(xs, 0, |sum, x| {{
    start = Array.get(vs, 0) match {{
      Some(v) -> Some((v, 7))
      None    -> None
    }}
    {fold}
    best match {{
      Some((low, n)) -> sum + low * n
      None           -> sum
    }}
  }})
}}"
        );
        let (_, f) = split(&function, "f(xs, xs)");
        assert_eq!(f.matches(": Bool = true, ").count(), 1, "{what}: {f}");
        assert_eq!(f.matches(": Bool = false, ").count(), 1, "{what}: {f}");
    }
}

/// A type parameter may stand for a capability, whose release is observable.
#[test]
fn a_field_of_an_unknown_type_is_left_alone() {
    let (n, f) = split(
        "fn f[A](at: (A, Int), other: A) -> A {\n (a, n) = at\n\
         if n > 9 { a } else { f((other, n + 1), a) } }",
        "xs |> Array.map(|x| f((x, x), 0))",
    );
    assert_eq!(n, 0, "{f}");
}

/// Each of these would allocate more than the source, change what a closure captures or when a
/// value with a finalizer is released, or is not one of the shapes.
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
            "a product read whole in every iteration",
            "fn f(xs: Array[Int]) -> (Int, Int) { Array.fold(xs, (0, 0), |acc, x| {\n\
             _ = dbg(acc)\n (a, b) = acc\n (b, a + x) }) }",
            "f(xs)",
        ),
        (
            "a product that two fields decide",
            "fn f(xs: Array[Int]) -> Int {\n\
             (a, b) = Array.fold(xs, (0, 1), |acc, x| acc match { (0, b) -> (b, x)\n\
             (a, 0) -> (x, a)\n (a, b) -> (b, a + x) })\n a + b }",
            "f(xs)",
        ),
        (
            "a field that is a function",
            "fn f(xs: Array[Int]) -> Int {\n\
             (g, n) = Array.fold(xs, (|n: Int| n, 0), |(g, n), x| (|m: Int| m + x, g(n)))\n g(n) }",
            "f(xs)",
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
