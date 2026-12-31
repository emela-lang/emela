//! Diagnostics of postfix `!` and `?`, `Result` and `Option.Missing` as the user sees them
//! (`[diag.list]`).

use emela_driver::{Typecheck, render};

use super::check_files;

/// The diagnostics of `src` as `app/src/main.emel` of a project.
fn rendered(src: &str) -> String {
    rendered_with("", &[("app/src/main.emel", src)])
}

/// The diagnostics of `sources` of a project whose `Pome.toml` is `manifest`.
fn rendered_with(manifest: &str, sources: &[(&str, &str)]) -> String {
    let mut frontend = Typecheck::default();
    let files = [&[("app/Pome.toml", manifest)], sources].concat();
    let analysis = check_files(&files, "app", &mut frontend);
    render(&analysis.diagnostics, &analysis.sources, false)
}

/// `[intro.experimental]`: the name of the stable feature is accepted with W2304, and changes
/// nothing: `Option.Missing` can be imported with it or without it.
#[test]
fn name_of_the_stable_feature() {
    let src =
        "import Option.{Missing}\n\nfn main() {\n  Some(1)! escape { Missing -> 0 }\n  ()\n}\n";
    assert_eq!(rendered(src), "");
    insta::assert_snapshot!(rendered_with(
        "[experimental]\noption-error-operators = true\n",
        &[("app/src/main.emel", src)]
    ));
}

/// `[lib.prelude]`, `[module.resolution]`: a module that defines or imports `Result`, `Ok` or
/// `Err` keeps its meaning, and gets W2102 for each. Its own `Result` is not the one of the
/// Prelude: the second type argument can be any type (no E3202), and it can have more variants.
#[test]
fn own_result_shadows_the_prelude() {
    insta::assert_snapshot!(rendered_with(
        "",
        &[
            (
                "app/src/outcome.emel",
                r#"pub enum Result[A, E] {
  Ok(A)
  Err(E)
  Pending
}

pub fn or_zero(r: Result[Int, String]) -> Int {
  r match {
    Ok(v)   -> v
    Err(_)  -> 0
    Pending -> 1
  }
}
"#
            ),
            (
                "app/src/main.emel",
                r#"import Outcome.{Result, Ok, Err}

fn parse(s: String) -> Result[Int, String] {
  if s == "1" { Ok(1) } else { Err("not one") }
}

fn main() {
  n: Int = Outcome.or_zero(parse("1"))
  dbg(n)
  ()
}
"#
            ),
        ]
    ));
}

/// `[kw.non-keyword]`, `[lib.prelude]`: `Result`, `Ok` and `Err` are in the
/// Prelude, so a definition of the same name gets W2102. `Option.Missing` is not in the Prelude:
/// a program's own `Missing` shadows nothing and is another error. The module `Bool` has no
/// `Unmet` (E2102, `[api.bool]`), and a program's own `Unmet` is an error like any other.
#[test]
fn names_of_the_prelude() {
    insta::assert_snapshot!(rendered(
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

/// `[diag.list]`: two adjacent `?` are E1118 at both, with a help. With the space, or with
/// parentheses, the program has no error, and both forms have the same type (`[grammar.expr]`).
#[test]
fn adjacent_question_marks() {
    let src = |both: &str| {
        format!(
            r#"error Boom

error Late

fn risky(n: Int) -> Int fails Boom | Late {{
  if n == 1 {{ fail Boom }} else if n == 2 {{ fail Late }} else {{ n }}
}}

fn both(n: Int) -> Result[Result[Int, Boom], Late] {{
  {both}
}}

fn main() {{
  both(1)
  ()
}}
"#
        )
    };
    insta::assert_snapshot!(rendered(&src("risky(n)?Boom??Late?")));
    for both in ["risky(n)?Boom? ?Late?", "(risky(n)?Boom?)?Late?"] {
        assert_eq!(rendered(&src(both)), "", "{both}");
    }
}

/// E3204 (with no help, also on a Bool), E3205, W3201 for `?T?`, E3202 for `Result` and W3203,
/// each with its help (`[diag.list]`).
#[test]
fn diagnostics_of_the_operators() {
    insta::assert_snapshot!(rendered(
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
