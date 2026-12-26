//! Diagnostics of postfix `!` and `?` (Experimental `option-error-operators`): what a module that
//! does not enable the feature sees (`[intro.experimental]`), and the diagnostics of the feature
//! as the user sees them, each with the note of the feature (`[diag.list]`).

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

const ENABLED: &str = "[experimental]\noption-error-operators = true\n";

/// `[intro.experimental]`: without the feature the grammar has no postfix `!` or `?`, so each is
/// E1109 with a help that names the feature; `Result`, `Ok`, `Err` and `Option.Missing` are not
/// found, nor is `Bool.Unmet`, which no module declares; and a program's own `Result` shadows
/// nothing (no W2102).
#[test]
fn without_the_feature() {
    insta::assert_snapshot!(rendered(
        "",
        r#"enum Result {
  Fine
}

fn main() {
  a = Some(1)!
  b = { Some(1)! }?
  c = Int.parse("1")?ParseError?
  d: Option[Ok] = None
  e = Option.Missing
  f = Bool.Unmet
  g = Fine
  ()
}
"#
    ));
}

/// `[intro.experimental]`: without the feature, an import does not find `Option.Missing` either.
#[test]
fn import_without_the_feature() {
    let src = "import Option.{Missing}\n\nfn main() {\n  ()\n}\n";
    insta::assert_snapshot!(rendered("", src));
    assert!(!rendered(ENABLED, src).contains("error"));
}

/// `[kw.non-keyword]`, `[lib.prelude]`: with the feature, `Result`, `Ok` and `Err` are in the
/// Prelude, so a definition of the same name gets W2102. `Option.Missing` is not in the Prelude:
/// a program's own `Missing` shadows nothing and is another error. The module `Bool` has no
/// `Unmet` (E2102, `[api.bool]`), and a program's own `Unmet` is an error like any other.
#[test]
fn names_of_the_feature() {
    insta::assert_snapshot!(rendered(
        ENABLED,
        r#"enum Result {
  Fine
}

error Missing

error Unmet

fn mine(o: Option[Int]) -> Int fails Missing {
  o! escape { Option.Missing -> fail Missing }
}

fn unmet(b: Bool) -> () fails Unmet {
  if !b { fail Unmet }
}

fn main() {
  e = Bool.Unmet
  ()
}
"#
    ));
}

/// E2106 for a name in `?T?` that is not an error type, including a type parameter; E3111 for a
/// call to the name of a loop expression in the operand of `!` or `?` (`[fn.loop]`).
#[test]
fn names_and_tail_positions() {
    insta::assert_snapshot!(rendered(
        ENABLED,
        r#"type User(id: Int)

fn not_an_error(s: String) -> Int {
  Int.parse(s)?User?
}

fn type_param[E](s: String, e: E) -> Int fails E {
  Int.parse(s)?E?
}

fn diverted(o: Option[Int]) -> Int fails Option.Missing {
  loop go(i: 0) -> Option[Int] fails Option.Missing {
    if i > 3 { o } else { Some(go(i + 1)!) }
  }!
}

fn rejoined(o: Option[Int]) -> Int {
  loop go(i: 0) -> Int fails Option.Missing {
    if i > 3 { o! } else { Option.or(go(i + 1)?, 0) }
  } escape { Option.Missing -> 0 }
}

fn rejoined_named(s: String) -> Int {
  loop go(i: 0) -> Int fails ParseError {
    if i > 3 { Int.parse(s) } else { Result.or(go(i + 1)?ParseError?, 0) }
  } escape { ParseError(_) -> 0 }
}

fn main() {
  ()
}
"#
    ));
}

/// E3204 (with no help, also on a Bool), E3205, W3201 for `?T?`, E3202 for `Result` and W3203,
/// each with its help (`[diag.list]`).
#[test]
fn diagnostics_of_the_operators() {
    insta::assert_snapshot!(rendered(
        ENABLED,
        r#"error Timeout

fn divert_int(x: Int) -> Int {
  x!
}

fn divert_bool(b: Bool) {
  b!
}

fn nothing(s: String) -> Int fails ParseError {
  { Int.parse(s) }?
}

fn never_raised(s: String) -> Result[Int, Timeout] fails ParseError {
  Int.parse(s)?Timeout?
}

fn written() -> Result[Int, String] {
  Ok(1)
}

fn made() {
  Err(5)
}

pub fn primary(o: Option[Int]) -> Int fails Option.Missing {
  o!
}

pub fn inferred(o: Option[Int]) {
  o!
}

fn main() {
  ()
}
"#
    ));
}

/// The help of E3001 where postfix `?` or `?T?` binds more tightly than meant (`[fn.operator]`):
/// the right operand of a comparison. Postfix `!` gets no such help, since the parenthesized
/// comparison or negation would apply it to a Bool: not on the right operand of a comparison
/// (E3001, or E3204 for `n > 0!`), nor on the operand of prefix `!`.
#[test]
fn helps_for_precedence() {
    insta::assert_snapshot!(rendered(
        ENABLED,
        r#"fn compared(x: Option[Int], o: Option[Int]) -> Bool fails Option.Missing {
  x == o!
}

fn compared_rejoin(x: Int, o: Option[Int]) -> Bool {
  x == { o! }?
}

fn compared_named(x: Int, s: String) -> Bool {
  x == Int.parse(s)?ParseError?
}

fn count(n: Int) -> Bool {
  n > 0!
}

fn negated(n: Option[Int]) -> Bool fails Option.Missing {
  !n!
}

fn main() {
  ()
}
"#
    ));
}

/// A `break` in the operand is no error (`[fn.loop]`), so E3205 does not list it.
#[test]
fn break_in_an_operand() {
    let shown = rendered(
        ENABLED,
        r#"import Std.Seq

error Boom

fn may(x: Int) -> Int fails Boom { if x > 5 { fail Boom } else { x } }

fn main() {
  for x <- Seq.from_list([1, 2]) { { if x == 2 { break } else { may(x) } }? }
}
"#,
    );
    assert!(
        shown.contains("no error in `fails Boom` can be escaped with `?`"),
        "{shown}"
    );
    assert!(!shown.contains("Break"), "{shown}");
}
