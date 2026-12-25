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

/// `break` belongs to the innermost `for` that encloses it in the same function (`[fn.for]`). The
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

/// A `yield` is in the R of the function (E4301), with the type of what it yields, and the pattern of a `for` must match every element (E3108).
#[test]
fn types() {
    insta::assert_snapshot!(rendered(
        r#"import Std.Generator.{Yield}
import Std.Seq

fn undeclared() -> () uses {} { yield 1 }

fn wrong() -> () uses { Yield[Int, ()] } { yield "a" }

fn main() {
  for Some(x) <- Seq.from_list([Some(1)]) {
    dbg(x)
  }
}
"#
    ));
}

/// A release cannot yield (E4016), by itself or through a function it calls. A `yield` that a
/// `for` inside the release receives is allowed.
#[test]
fn release_that_yields() {
    insta::assert_snapshot!(rendered(
        r#"import Std.Seq

effect Res { fn name() -> String }

handler Direct: Res {
  init() { Self }
  release { yield 1 }
  fn name() { "a" }
}

fn helper() { yield 2 }

handler Called: Res {
  init() { Self }
  release { helper() }
  fn name() { "b" }
}

handler Inside: Res {
  init() { Self }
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

/// The operation of `Yield` has no name: nothing but `yield x` calls it.
#[test]
fn yield_has_no_name() {
    insta::assert_snapshot!(rendered(
        r#"import Std.Generator.{Yield}

fn alias() {
  y <- Yield
  y.yield_(1)
}

fn effect_name() { Yield.yield_(1) }

fn word() { Yield.yield(1) }

fn main() {
  ()
}
"#
    ));
}
