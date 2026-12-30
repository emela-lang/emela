//! Diagnostics of generators and of the implementations of suspend fns.

use emela_driver::{Typecheck, render};

use super::check_files;

fn rendered(src: &str) -> String {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[("app/Pome.toml", ""), ("app/src/main.emel", src)],
        "app",
        &mut frontend,
    );
    render(&analysis.diagnostics, &analysis.sources, false)
}

const IMPLEMENTATIONS: &str = r#"effect Wait {
  suspend fn wait(ms: Int) -> Int
}

handler Old: Wait {
  suspend fn wait(ms, resume) { resume(ms) }
}

handler Keyword: Wait {
  suspend fn wait(ms) { ms }
}

handler New: Wait {
  fn wait(ms) { ms }
}

fn main() {
  ()
}
"#;

/// An implementation that takes `resume` or is written `suspend fn` is E4017 (`[effect.handler]`).
#[test]
fn implementations() {
    insta::assert_snapshot!(rendered(IMPLEMENTATIONS));
}

/// `break` belongs to the innermost `for` that encloses it in the same function (`[fn.loop]`). The
/// body of a loop is not a function; an anonymous function, a local fn and the right side of `<-`
/// are.
#[test]
fn break_outside_for() {
    insta::assert_snapshot!(rendered(
        r#"import Std.Seq

fn main() {
  break
  for x <- Seq.from_list([1]) {
    loop go(i: 0) { if i < x { go(i + 1) } else { break } }
    f = || { break }
    fn g() -> () { break }
    for _ <- { if x > 1 { break }; Seq.from_list([2]) } { break }
    f()
    g()
  }
}
"#
        .replace("; ", "\n")
        .as_str()
    ));
}

/// What is given has the type in the type of the capability, and the pattern of a `for` must match every element (E3108).
#[test]
fn types() {
    insta::assert_snapshot!(rendered(
        r#"import Std.Generator.{Yield}
import Std.Seq

fn wrong(out: use Yield[Int, ()]) -> () uses {} { out.yield("a") }

fn main() {
  for Some(x) <- Seq.from_list([Some(1)]) {
    dbg(x)
  }
}
"#
    ));
}

/// A release cannot yield (E4016) through a capability in a field, by itself or through a function it
/// calls. A handler may keep the capability, and a `for` inside the release is allowed.
#[test]
fn release_that_yields() {
    insta::assert_snapshot!(rendered(
        r#"import Std.Generator.{Yield}
import Std.Seq

effect Res { fn name() -> String }

handler Direct(out: use Yield[Int, ()]): Res {
  init(out: use Yield[Int, ()]) { Self(out:) }
  release { self.out.yield(1) }
  fn name() { "a" }
}

fn helper(out: use Yield[Int, ()]) { out.yield(2) }

handler Called(out: use Yield[Int, ()]): Res {
  init(out: use Yield[Int, ()]) { Self(out:) }
  release { helper(self.out) }
  fn name() { "b" }
}

handler Inside(out: use Yield[Int, ()]): Res {
  init(out: use Yield[Int, ()]) { Self(out:) }
  release {
    for x <- Seq.from_list([1]) { dbg(x) }
  }
  fn name() { "c" }
}

fn main() {
  ()
}
"#
    ));
}

/// `suspend fn name by e` is E4017 only. `fn name by e` is an implementation (`[trait.impl]`,
/// `[effect.handler]`). An anonymous function is a function value, whose R has the effect of the
/// operation that it calls: with a `suspend fn` in that effect, it is E4303 in an fn operation.
#[test]
fn delegated_implementations() {
    insta::assert_snapshot!(rendered(
        r#"effect Wait {
  suspend fn wait(ms: Int) -> Int
  fn now(zone: Int) -> Int
}

handler Outer(inner: use Wait): Wait {
  init(inner: use Wait) { Self(inner:) }
  suspend fn wait by self.inner.wait
  fn now by |zone| self.inner.now(zone)
}

type Id(value: Int)

impl Id: Show {
  fn show by |id| id.value.show()
}

fn main() { () }
"#
    ));
}

/// A right side of `for` that is not a function of a capability of `Yield` is one diagnostic, which
/// shows `Seq.from_list` for a List, and else a function that takes the capability (`[fn.loop]`).
/// The body is checked with the elements of the List.
#[test]
fn wrong_source() {
    insta::assert_snapshot!(rendered(
        r#"import Std.Seq

type User(name: String)

fn ticks(n: Int) -> List[Int] { [n] }

fn numbers(xs: List[Int]) { Seq.from_list(xs) }

fn nothing() -> List[Int] { [] }

fn main() {
  users = [User(name: "Ann")]
  for u <- users { dbg(u.name) }
  for u <- users { dbg(u.nme) }
  for x <- ticks(1) { dbg(x + 1) }
  for x <- ticks { dbg(x + 1) }
  for x <- nothing { dbg(x) }
  for x <- numbers { dbg(x + 1) }
  for x <- 3 { dbg(x) }
  for x <- |a, b| a { dbg(x) }
  for x <- numbers([1]) { dbg(x) }
  # The right side has an error of its own.
  for x <- nope { dbg(x) }
  for x <- { break } { dbg(x) }
}
"#
    ));
}

/// Of a List whose elements have a type that nothing determines, only the right side is reported
/// (E3001). What is known of that type is checked in the body.
#[test]
fn wrong_source_with_undetermined_elements() {
    insta::assert_snapshot!(rendered(
        r#"fn main() {
  for _ <- [] { () }
  for x <- [] { x.name }
  for _ <- [[]] { () }
  for _ <- [None] { () }
  for (n, rest) <- [(1, [])] {
    dbg(n + 1)
    dbg(rest)
  }
  for (n, _) <- [(1, [])] { n.name }
}
"#
    ));
}

/// What is known of the elements is checked in the body also inside a set that is a type argument:
/// `Read[String]` is not `Read[Int]`.
#[test]
fn wrong_source_with_a_set_in_the_elements() {
    insta::assert_snapshot!(rendered(
        r#"effect Read[A] {
  fn read() -> A
}

type Action[R](run: fn() -> () uses { R })

fn make[A](value: A) -> Action[Read[A]] {
  Action(run: || {
    r <- Read[A]
    _ = r.read()
    ()
  })
}

fn need_int(action: Action[Read[Int]]) -> () { () }

fn main() {
  for a <- [make("s")] { need_int(a) }
}
"#
    ));
}

/// A `for` in the implementation of a fn operation may suspend, also when it goes through a List, so
/// it is E4303 where the R of the body is not Immediate (`[effect.decl]`). A function with the `for`
/// is Immediate.
#[test]
fn for_in_a_fn_operation() {
    insta::assert_snapshot!(rendered(
        r#"import Std.Clock.{Clock}
import Std.Seq

effect Stamp {
  fn stamp(xs: List[Int]) -> Int
}

handler Direct: Stamp {
  fn stamp(xs) {
    clock <- Clock
    for x <- Seq.from_list(xs) { dbg(x) }
    clock.now().to_unix_milliseconds().to_int()
  }
}

handler Moved: Stamp {
  fn stamp(xs) {
    clock <- Clock
    show(xs)
    clock.now().to_unix_milliseconds().to_int()
  }
}

handler WithoutClock: Stamp {
  fn stamp(xs) {
    for x <- Seq.from_list(xs) { dbg(x) }
    0
  }
}

fn show(xs: List[Int]) { for x <- Seq.from_list(xs) { dbg(x) } }

fn main() { () }
"#
    ));
}

/// An arm `_` does not catch a `break`, so one around nothing else never catches an error (W3201),
/// and a `for` with a `break` below it has no warning.
#[test]
fn break_through_a_wildcard() {
    insta::assert_snapshot!(rendered(
        r#"import Std.Seq

error Boom

fn may(x: Int) -> Int fails Boom { if x > 5 { fail Boom } else { x } }

fn main() {
  for x <- Seq.from_list([1, 2]) {
    { if x == 2 { break } } escape { _ -> () }
    { if x == 2 { break } else { may(x) } } escape { _ -> 0 }
  }
}
"#
    ));
}

/// A loop expression with a return type or `fails` declares its errors, and a `break` in it that leaves
/// the `for` around it is none (`[fn.loop]`): only the errors of the program are missing (E3201).
#[test]
fn break_in_a_loop_with_a_signature() {
    insta::assert_snapshot!(rendered(
        r#"import Std.Seq

error Bad
error Worse

fn may(x: Int) -> Int fails Bad { if x > 5 { fail Bad } else { x } }

fn run() -> () fails Worse {
  for x <- Seq.from_list([1, 2]) {
    loop typed(i: 0) -> Int { if i == x { break } else { typed(i + may(i)) } }
    loop declared(i: 0) -> () fails Worse {
      if i == x { break }
      if i > 5 { fail Worse }
      declared(i + may(i))
    }
  }
}

fn main() { run() escape { Worse -> () } }
"#
    ));
}

/// A `for` drops the result of its generator, so only the type of that result may be left
/// undetermined. What it gives has to have a type, and so has the result of any other generator and
/// the type arguments of the handlers in the right side (E4107, `[effect.with]`).
#[test]
fn undetermined_types() {
    insta::assert_snapshot!(rendered(
        r#"import Std.Generator.{Generator}

error Bad

effect Store[A] { fn get() -> Option[A] }

handler Empty[A]: Store[A] {
  fn get() { None }
}

fn result() -> () fails Bad {
  for x <- |out| {
    out.yield(1)
    fail Bad
  } { dbg(x) }
}

fn given() -> () fails Bad {
  for _ <- |_| { fail Bad } { () }
}

fn shared() {
  for _ <- |out| {
    out.yield([])
    []
  } { () }
}

fn inner() {
  for x <- |out| {
    out.yield(1)
    with s = Empty { s.get() }
  } { dbg(x) }
}

fn written() -> () fails Bad {
  with g = Generator(|out, _: ()| {
    out.yield(1)
    fail Bad
  }) {
    _ = g.next(())
    ()
  }
}

fn main() { () }
"#
    ));
}

/// The capability of Yield is an ordinary one: it cannot leave the body (E4405), and a function bound
/// to a variable is not generalized over the capability it takes, so a `for` cannot use it
/// (`[effect.escape]`, `[fn.loop]`).
#[test]
fn capability_that_leaves() {
    insta::assert_snapshot!(rendered(
        r#"import Std.Generator.{Generator, Yield}

fn kept() {
  with g = Generator(|out, _: ()| {
    out.yield(1)
    out
  }) {
    _ = g.next(())
    ()
  }
}

fn bound() {
  source = |out: use Yield[Int, ()]| out.yield(1)
  for x <- source { dbg(x) }
}

fn main() { () }
"#
    ));
}

/// The functions of `Std.Seq` name a function argument `f` and an initial value `from`
/// (`[api.std.seq]`, `[lib.api-rules]`): any other label is E3103.
#[test]
fn seq_labels() {
    insta::assert_snapshot!(rendered(
        r#"import Std.Seq

fn main() {
  xs = Seq.from_list([1, 2])
  _ = Seq.filter(xs, keep: |x| x > 1)
  _ = Seq.scan(xs, init: 0, f: |s, x| s + x)
  _ = Seq.find(xs, matches: |x| x > 1)
  _ = Seq.fold(xs, init: 0, f: |s, x| s + x)
}
"#
    ));
}

/// The functions passed to `Std.Seq` are pure (`[api.std.seq]`): one with errors is E3201, and one
/// with effects E4301.
#[test]
fn seq_functions_are_pure() {
    insta::assert_snapshot!(rendered(
        r#"import Std.Seq

error Bad

fn failing(x: Int) -> Bool fails Bad { if x > 1 { fail Bad } else { True } }

fn failing_sum(s: Int, x: Int) -> Int fails Bad { if x > 1 { fail Bad } else { s + x } }

fn printing(x: Int) -> Bool uses { Io } { dbg(x) > 1 }

fn printing_sum(s: Int, x: Int) -> Int uses { Io } { dbg(s + x) }

fn errors() {
  xs = Seq.from_list([1, 2])
  _ = Seq.map(xs, failing)
  _ = Seq.filter(xs, failing)
  _ = Seq.scan(xs, from: 0, f: failing_sum)
  _ = Seq.find(xs, failing)
  _ = Seq.fold(xs, from: 0, f: failing_sum)
}

fn effects() {
  xs = Seq.from_list([1, 2])
  _ = Seq.map(xs, printing)
  _ = Seq.filter(xs, printing)
  _ = Seq.scan(xs, from: 0, f: printing_sum)
  _ = Seq.find(xs, printing)
  _ = Seq.fold(xs, from: 0, f: printing_sum)
}

fn main() {
  errors()
  effects()
}
"#
    ));
}
