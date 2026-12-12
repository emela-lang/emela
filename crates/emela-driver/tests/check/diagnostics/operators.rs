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
/// E1109 with a help that names the feature; `Result`, `Ok`, `Err`, `Option.Missing` and
/// `Bool.Unmet` are not found; and a program's own `Result` shadows nothing (no W2102).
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

/// `[kw.non-keyword]`, `[lib.prelude]`: with the feature, `Result`, `Ok` and `Err` are in the
/// Prelude, so a definition of the same name gets W2102. `Option.Missing` and `Bool.Unmet` are
/// not in the Prelude: a program's own `Missing` shadows nothing and is another error.
#[test]
fn names_of_the_feature() {
    insta::assert_snapshot!(rendered(
        ENABLED,
        r#"enum Result {
  Fine
}

error Missing

fn mine(o: Option[Int]) -> Int fails Missing {
  o! escape { Option.Missing -> fail Missing }
}

fn main() {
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

/// E3204, E3205, E3206, E3207, W3201 for `?T?`, E3202 for `Result` and W3203, each with its help
/// (`[diag.list]`).
#[test]
fn diagnostics_of_the_operators() {
    insta::assert_snapshot!(rendered(
        ENABLED,
        r#"error Timeout

fn divert_int(x: Int) -> Int {
  x!
}

fn nothing(s: String) -> Int fails ParseError {
  { Int.parse(s) }?
}

fn both(o: Option[Int], b: Bool) -> Option[Int] {
  {
    x = o!
    b!
    x
  }?
}

fn unmet_value(b: Bool) -> Bool {
  {
    b!
    1
  }?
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

pub fn inferred(b: Bool) {
  b!
}

fn main() {
  ()
}
"#
    ));
}

/// The helps of E3001 and E3204 where postfix `!` or `?` binds more tightly than meant
/// (`[fn.operator]`): the right operand of a comparison, and the operand of prefix `!`.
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

fn count(n: Int) -> Bool {
  n > 0!
}

fn negated(flag: Bool) -> Bool fails Bool.Unmet {
  !flag!
}

fn main() {
  ()
}
"#
    ));
}
