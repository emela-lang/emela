//! Diagnostics of generators (Experimental `generator`): what a module that does not enable the
//! feature sees (`[intro.experimental]`), and the diagnostics of the feature.

use emela_driver::{Typecheck, render};

use super::check_files;

fn rendered(manifest: &str, src: &str) -> String {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[("app/Pome.toml", manifest), ("app/src/main.emel", src)],
        "app",
        &mut frontend,
    );
    render(&analysis.diagnostics, &analysis.sources, false)
}

const ENABLED: &str = "[experimental]\ngenerator = true\n";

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

/// Without the feature, `yield` and `for` are the syntax errors they were, with a help that names
/// the feature, `break` is a name (W1001), and the modules have no definitions.
#[test]
fn without_the_feature() {
    insta::assert_snapshot!(rendered(
        "",
        r#"import Std.Generator.{Generator}
import Std.Seq

fn main() {
  yield 1
  for x <- 3 { () }
  break = 1
  Seq.take(break, 1)
}
"#
    ));
}

/// Without the feature, an implementation of a suspend fn takes `resume` and is written
/// `suspend fn` (E4004, E3101), and gets no W4003: the form it would name is not available.
#[test]
fn implementations_without_the_feature() {
    insta::assert_snapshot!(rendered("", IMPLEMENTATIONS));
}

/// With the feature, an implementation that takes `resume` or is written `suspend fn` is W4003.
#[test]
fn implementations() {
    insta::assert_snapshot!(rendered(ENABLED, IMPLEMENTATIONS));
}

/// `break` belongs to the innermost `for` that encloses it in the same function (`[fn.for]`). The
/// body of a loop is not a function; an anonymous function, a local fn and the right side of `<-`
/// are.
#[test]
fn break_outside_for() {
    insta::assert_snapshot!(rendered(
        ENABLED,
        r#"fn main() {
  break
  for x <- List.each([1]) {
    loop go(i: 0) { if i < x { go(i + 1) } else { break } }
    f = || { break }
    fn g() -> () { break }
    for _ <- { if x > 1 { break }; List.each([2]) } { break }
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
        ENABLED,
        r#"import Std.Generator.{Yield}

fn undeclared() -> () uses {} { yield 1 }

fn wrong() -> () uses { Yield[Int, ()] } { yield "a" }

fn main() {
  for Some(x) <- List.each([Some(1)]) {
    dbg(x)
  }
}
"#
    ));
}
