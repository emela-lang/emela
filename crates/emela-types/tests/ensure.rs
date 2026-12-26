//! Ensure statements (Experimental `ensure`, `[fn.ensure]`): the types of the condition, the
//! value, the guard, the instead block and the rest, their error and effect sets, and the
//! diagnostics W3101 and E3108.

use crate::common::render_bodies;

/// The example of `[fn.ensure]`, with the definitions it uses. The names of the pattern have the
/// types of their places in it, and the instead block may have type Never (`panic`).
#[test]
fn the_example_of_the_spec() {
    insta::assert_snapshot!(render_bodies(
        r##"
# experimental: ensure
enum Tree[K, V] {
  Empty
  Node(K, V, Tree[K, V], Tree[K, V])
}

fn build[K, V](pairs: List[(K, V)], count: Int) -> (Tree[K, V], List[(K, V)]) {
  ensure count > 0 instead { (Empty, pairs) }
  left_count = (count - 1) / 2
  (left, rest) = build(pairs, left_count)
  ensure [(key, value), ..after] = rest instead { panic("Map: build ran out of pairs") }
  (right, remaining) = build(after, count - 1 - left_count)
  (Node(key, value, left, right), remaining)
}
"##
    ));
}

/// The instead block and the rest both have the type of the block, whose expected type reaches
/// them. The condition, the guard and either of the two may have type Never.
#[test]
fn types_of_the_parts() {
    insta::assert_snapshot!(render_bodies(
        r##"
# experimental: ensure
fn expected(c: Bool) -> List[Int64] {
  ensure c instead { [] }
  x = 1
  [x, 2]
}

fn in_a_binding(o: Option[Int]) -> String {
  s = {
    ensure Some(n) = o instead { "none" }
    "#{n}"
  }
  f = |k| {
    ensure n = k + 1 where n > 0 instead { None }
    Some(n)
  }
  ensure Some(m) = f(1) instead { s }
  "#{m}"
}

fn never(c: Bool) -> Int {
  ensure panic("condition") instead { 0 }
  ensure n = 1 where panic("guard") instead { 0 }
  ensure c instead { n }
  panic("rest")
}
"##
    ));
}

/// The condition and the guard are Bool, and neither the instead block nor the rest gives a value
/// of another type than the block. The instead block is not a value of the pattern.
#[test]
fn mismatches() {
    insta::assert_snapshot!(render_bodies(
        r##"
# experimental: ensure
fn condition(n: Int) -> Int {
  ensure n instead { 0 }
  1
}

fn guard(n: Int) -> Int {
  ensure m = n where m instead { 0 }
  1
}

fn pattern(n: Int) -> Int {
  ensure Some(m) = n instead { 0 }
  1
}

fn instead_block(o: Option[Int]) -> String {
  ensure Some(m) = o instead { 0 }
  "a"
}

fn rest(c: Bool) -> String {
  ensure c instead { "a" }
  n = 1
  n
}

fn unit(c: Bool) {
  ensure c instead { 0 }
  x = 1
}
"##
    ));
}

/// W3101: a pattern that always matches, without a guard, never reaches the instead block. With
/// a guard, or when the pattern can fail, it does. A match in the source keeps its own message.
/// Nothing is said of a pattern that has an error of its own.
#[test]
fn unreachable_instead() {
    insta::assert_snapshot!(render_bodies(
        r##"
# experimental: ensure
type User(id: Int, name: String)

enum Both {
  Both(Int, Int)
}

fn always(u: User, p: (Int, Int)) -> Int {
  ensure n = 1 instead { 0 }
  ensure (a, _) = p instead {
    0
  }
  ensure User(id:, ..) = u instead { 0 }
  ensure _ = p instead { 0 }
  n + a + id
}

fn sometimes(p: (Int, Option[Int])) -> Int {
  ensure n = 1 where n > 0 instead { 0 }
  ensure (a, Some(b)) = p instead { 0 }
  ensure (_, _) = p where True instead { 0 }
  p match {
    (c, _) -> n + a + b + c
    _ -> 0
  }
}

fn with_an_error(o: Option[Int], p: (Int, Int), u: User) -> Int {
  ensure Sme(a) = o instead { 0 }
  ensure Some(b, c) = o instead { 0 }
  ensure (d, "x", e) = p instead { 0 }
  ensure User(name: 1, id:) = u instead { 0 }
  a + b + c + d + e + id
}

fn fields(u: User, b: Both) -> Int {
  ensure User(id: a) = u instead { 0 }
  ensure (User(id: c), d) = (u, 1) instead { 0 }
  ensure User(id: e, id: f, ..) = u instead { 0 }
  ensure User = u instead { 0 }
  ensure Both(g) = b instead { 0 }
  ensure Both(h, i, j) = b instead { 0 }
  ensure Both(k, ..) = b instead { 0 }
  a + c + d + e + f + g + h + i + j + k
}
"##
    ));
}

/// The help of E3108 names `ensure ... instead` only where the module can write it.
#[test]
fn refutable_binding() {
    let body = "fn f(o: Option[Int]) -> Int {\n  Some(n) = o\n  n\n}\n";
    insta::assert_snapshot!(render_bodies(body), @r"
    f: fn(Option[Int]) -> Int
      o: Option[Int]
      n: Int
    `Some(n)` refutable pattern in binding: None not covered
    ");
    insta::assert_snapshot!(render_bodies(&format!("# experimental: ensure\n{body}")), @r"
    f: fn(Option[Int]) -> Int
      o: Option[Int]
      n: Int
    `Some(n)` refutable pattern in binding: None not covered (or `ensure`)
    ");
}

/// The errors and the effects of the value, the guard, the instead block and the rest are those
/// of the body, as of the if or the match.
#[test]
fn errors_and_effects() {
    insta::assert_snapshot!(render_bodies(
        r##"
# experimental: ensure
error NoValue
error Unlucky
error TooBig

effect Log {
  fn info(message: String) -> ()
}

fn value() -> Option[Int] fails NoValue { fail NoValue }

fn inferred(c: Bool) {
  ensure Some(n) = value() instead { fail Unlucky }
  ensure c instead {
    log <- Log
    log.info("no")
    0
  }
  if n > 0 { fail TooBig } else { n }
}

fn undeclared(c: Bool) -> Int fails NoValue {
  ensure c instead { fail Unlucky }
  1
}

fn unhandled(c: Bool) -> Int uses {} {
  ensure c instead {
    log <- Log
    log.info("no")
    0
  }
  1
}
"##
    ));
}

/// The rest and the instead block are in tail position when the block is, and the value is not
/// (`[fn.loop]`).
#[test]
fn loops() {
    insta::assert_snapshot!(render_bodies(
        r##"
# experimental: ensure
fn index_of(xs: List[Int], x: Int) -> Int {
  loop go(rest: xs, i: 0) {
    ensure [first, ..after] = rest instead { -1 }
    ensure first == x instead { go(after, i + 1) }
    i
  }
}

fn collatz(from: Int) -> Int {
  loop go(n: from, steps: 0) {
    ensure n > 1 instead { steps }
    next = if n % 2 == 0 { n / 2 } else { 3 * n + 1 }
    go(next, steps + 1)
  }
}
"##
    ));
}
