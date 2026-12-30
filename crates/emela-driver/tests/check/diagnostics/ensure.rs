//! Diagnostics of ensure statements (Experimental `ensure`, `[fn.ensure]`): what a module that does
//! not enable the feature sees (`[intro.experimental]`, `[kw.future]`), and the diagnostics of the
//! feature as the user sees them, each with the note of the feature (`[diag.list]`).

use emela_driver::{Typecheck, render};

use super::check_files;

/// The diagnostics of `src` as `app/src/main.emel` of a project whose `Pome.toml` is `manifest`.
fn rendered(manifest: &str, src: &str) -> String {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[("app/Pome.toml", manifest), ("app/src/main.emel", src)],
        "app",
        &mut frontend,
    );
    render(&analysis.diagnostics, &analysis.sources, false)
}

const ENABLED: &str = "[experimental]\nensure = true\n";

/// `[intro.experimental]`, `[diag.list]`: without the feature an ensure statement is E1109 at
/// `ensure`, with the note and the help that enables it, and nothing else: its words are not E1101
/// or E1102, its left side is not E1101 or E1111, and its instead block is not W3101. The other
/// uses of the words are those of reserved words (`[kw.future]`), and the help of E3108 does not
/// name `ensure`.
#[test]
fn without_the_feature() {
    insta::assert_snapshot!(rendered(
        "",
        r#"fn first(xs: List[Int]) -> Int {
  ensure [x, ..] = xs instead { 0 }
  ensure x > 0 instead {
    ensure x > -9 instead { -9 }
    0
  }
  x
}

fn only_e1109(x: Int) -> Int {
  ensure y = x instead { 0 }
  ensure z: Int = x instead { 0 }
  ensure x + 1 = 1 instead { 0 }
  y + z
}

fn names(ensure: Bool) -> Int {
  instead = 1
  if ensure { instead } else { 0 }
}

fn main() {
  Some(n) = Some(1)
  ()
}
"#
    ));
}

/// With the feature, the words are not names (E1101, E1102, `[kw.reserved]`), and the parts of
/// the statement are required (`[grammar.expr]`): E1101 and E1111 of the statement itself carry the
/// note. E1116 for a statement without a rest.
#[test]
fn syntax_errors() {
    insta::assert_snapshot!(rendered(
        ENABLED,
        r#"fn names(ensure: Bool) -> Int {
  0
}

fn parts(o: Option[Int]) -> Int {
  ensure o == None
  ensure x: Int = 1 instead { 0 }
  ensure 1 + x = 1 instead { 0 }
  x
}

fn last(c: Bool) -> Int {
  ensure c instead { 0 }
}

fn main() {
  ()
}
"#
    ));
}

/// An ensure statement of which a part is missing has the error of that part, and not W3101 or
/// E1111 for what is written: there is no pattern, or no instead block, that they would name.
#[test]
fn missing_parts() {
    insta::assert_snapshot!(rendered(
        ENABLED,
        r#"fn patterns(x: Int) -> Int {
  ensure = x instead { 0 }
  ensure = x + 1 instead { 0 }
  ensure : Int = x + 1 instead { 0 }
  1
}

fn instead_blocks(x: Int) -> Int {
  ensure a = x
  ensure b = x { 0 }
  ensure c = x instead
  ensure d = x instead 0
  a + b + c + d
}

fn main() {
  ()
}
"#
    ));
}

/// W3101 at the instead block of a pattern that always matches, and the help of E3108 in a module
/// that can write an ensure statement.
#[test]
fn coverage() {
    insta::assert_snapshot!(rendered(
        ENABLED,
        r#"fn main() {
  ensure n = 1 instead { () }
  ensure m = n where m > 0 instead { () }
  Some(k) = Some(m)
  dbg(k)
  ()
}
"#
    ));
}

/// The condition and the guard are Bool, and the instead block has the type of the block
/// (E3001). A call to the name of a loop expression is in tail position in the rest and in the
/// instead block, and not in the value (E3111, `[fn.loop]`).
#[test]
fn types_and_tail_positions() {
    insta::assert_snapshot!(rendered(
        ENABLED,
        r#"fn types(n: Int) -> String {
  ensure n instead { "a" }
  ensure m = n where m instead { "b" }
  ensure m > 0 instead { m }
  "c"
}

fn main() {
  loop go(i: 0) -> Option[Int] {
    ensure i < 9 instead { Some(i) }
    ensure Some(j) = go(i + 1) instead { go(i + 2) }
    go(j)
  }
  ()
}
"#
    ));
}
