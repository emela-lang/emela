//! Postfix `!` and `?` (Experimental `option-error-operators`): their types and error sets
//! (`[type.rules]`, `[error.escape]`), their compile errors (E3202, E3204 to E3207, W3201) and
//! W3203 (`[error.fails]`).
//!
//! Besides the `render_bodies` output (declared types, local variables and diagnostics), each
//! snapshot lists the expressions of `main.emel` with a non-empty E, in source order, as
//! `expr: E`.

use crate::common;

use std::fmt::Write;

use emela_types::check_program;

use common::{render_bodies, resolve_main};

const FEATURE: &str = "# experimental: option-error-operators\n";

fn render(src: &str) -> String {
    let src = format!("{FEATURE}{src}");
    let (program, module, _) = resolve_main(&src);
    let types = check_program(&program);
    let cons = &types.ty_table.cons;
    let mut rows: Vec<_> = types
        .errors
        .iter()
        .filter(|(_, row)| !row.is_empty())
        .filter_map(|(expr, row)| {
            let span = program.exprs[expr].span;
            (span.module == module).then_some((span.range, row))
        })
        .collect();
    rows.sort_by_key(|(range, _)| (range.start(), std::cmp::Reverse(range.end())));
    let mut out = render_bodies(&src);
    out.push_str("--- E\n");
    for (range, row) in rows {
        let text = &src[usize::from(range.start())..usize::from(range.end())];
        let text = text.replace('\n', " ");
        writeln!(out, "{text}: {}", row.display(cons)).unwrap();
    }
    out
}

/// `[type.rules]`: `e!` is `A` for `Option[A]` and `Result[A, F]`, `()` for `Bool`, and `Never`
/// for `Never`, and adds `Option.Missing`, `F` or `Bool.Unmet` to the E of `e` (nothing for
/// `Never`). An operand whose type is found later in the definition is decided then.
#[test]
fn divert_types_and_errors() {
    insta::assert_snapshot!(render(
        r#"
error Timeout

fn of_option(o: Option[Int]) {
  o!
}

fn of_result(r: Result[String, Timeout]) {
  r!
}

fn of_bool(b: Bool) {
  b!
}

fn of_never() -> Int {
  panic("no")!
}

fn of_param[E](r: Result[Int, E]) {
  r!
}

fn decided_later(xs: List[Option[Int]]) {
  first = |o| o!
  first(xs.get(0)!)
}

fn chained(users: List[Option[Option[Int]]]) {
  users.get(0)!!!
}
"#
    ));
}

/// `[type.rules]`, `[error.escape]`: `e?T?` is `Result[A, T]` and removes only `T` from the E of
/// `e`; `e?` is `Option[A]` for `Option.Missing` and `Bool` for `Bool.Unmet`, and removes that
/// one. Other errors keep propagating.
#[test]
fn rejoin_types_and_errors() {
    insta::assert_snapshot!(render(
        r#"
error Timeout
error DbError

fn find_user(id: Int) -> Option[String] fails DbError { Some("a") }

fn check(x: Int) -> () fails Bool.Unmet { (x > 0)! }

fn named(s: String) {
  Int.parse(s)?ParseError?
}

fn named_keeps_others(s: String) -> Result[Int, ParseError] fails Timeout {
  {
    n = Int.parse(s)
    if n > 1 { fail Timeout } else { n }
  }?ParseError?
}

fn option(o: Option[Int], p: Option[Int]) {
  {
    a = o!
    b = p!
    a + b
  }?
}

fn keeps_db_error(id: Int) {
  {
    user = find_user(id)!
    user
  }?
}

fn boolean(xs: List[Int]) {
  xs.filter(|x| check(x)?)
}

fn unmet_never(b: Bool) {
  {
    b!
    todo()
  }?
}

fn round_trip(o: Option[Int], b: Bool, r: Result[Int, Timeout]) {
  (o!?, b!?, r!?Timeout?)
}
"#
    ));
}

/// `[type.rules]`: the result of `e?` is decided by the solved E of `e`, also when the absence
/// comes only through a set variable, such as the E of a function passed to `List.map`.
#[test]
fn rejoin_through_set_variables() {
    insta::assert_snapshot!(render(
        r#"
fn all(xs: List[Option[Int]]) -> Option[List[Int]] {
  { xs.map(|x| x!) }?
}

fn inferred(xs: List[Option[Int]]) {
  r = { xs.map(|x| x!) }?
  r
}
"#
    ));
}

/// `[error.escape]`: nothing is removed from opaque error set variables, and an error set type
/// parameter is not a concrete tag: `?` catches only the `Option.Missing` written beside it.
#[test]
fn rejoin_leaves_opaque_sets() {
    insta::assert_snapshot!(render(
        r#"
fn attempt[A](f: fn() -> A fails Option.Missing) -> Option[A] {
  f()?
}

fn passes[E](f: fn() -> Int fails E | Option.Missing) -> Option[Int] fails E {
  f()?
}

fn only_set[E](f: fn() -> Int fails E) -> Int fails E {
  f()?
}
"#
    ));
}

/// E3204: the operand of `!` is not an Option, a Result, a Bool or Never, or its type is not
/// determined when the definition is inferred.
#[test]
fn divert_operand_errors() {
    insta::assert_snapshot!(render(
        r#"
fn int(x: Int) -> Int {
  x!
}

fn unit() {
  ()!
}

fn undetermined() {
  f = |x| x!
  ()
}
"#
    ));
}

/// E3205, E3206, E3207, and W3201 for `?T?` (`[error.escape]`, `[type.rules]`).
#[test]
fn rejoin_errors() {
    insta::assert_snapshot!(render(
        r#"
error Timeout

fn nothing(s: String) -> Int fails ParseError {
  Int.parse(s)?
}

fn no_error() {
  1?
}

fn both(o: Option[Int], b: Bool) {
  {
    x = o!
    b!
    x
  }?
}

fn unmet_value(b: Bool) {
  {
    b!
    1
  }?
}

fn never_raised(s: String) -> Result[Int, Timeout] fails ParseError {
  Int.parse(s)?Timeout?
}
"#
    ));
}

/// E3202 (`[api.result]`): the second type argument of `Result` is a single error type, where it
/// is written and where a call instantiates one (`Err(5)`, a type parameter written there).
#[test]
fn result_takes_an_error() {
    insta::assert_snapshot!(render(
        r#"
error Timeout

fn written() -> Result[Int, String] {
  Ok(1)
}

fn made() {
  Err(5)
}

fn mk[E](x: Int) -> Result[Int, E] {
  Ok(x)
}

fn instantiated() -> Int {
  mk(1) match {
    Ok(n) -> n
    Err(e) -> String.length(e)
  }
}

fn fine() -> Result[Int, Timeout] {
  Err(Timeout)
}
"#
    ));
}

/// W3203 (`[error.fails]`): `Option.Missing` or `Bool.Unmet` as a concrete tag of the E of a
/// `pub fn` (written or inferred), of a function of a `pub` trait, and of an operation or a handler
/// member of a `pub` effect. Not for a private fn, the fails of a function type in a parameter, or
/// an error set type parameter.
#[test]
fn public_absence() {
    insta::assert_snapshot!(render(
        r#"
error NotFound

pub fn written(o: Option[Int]) -> Int fails Option.Missing | NotFound {
  o!
}

pub fn inferred(b: Bool) {
  b!
}

fn private(o: Option[Int]) -> Int fails Option.Missing {
  o!
}

pub fn takes(f: fn() -> Int fails Option.Missing) -> Option[Int] {
  f()?
}

pub fn passes[E](f: fn() -> Int fails E) -> Int fails E {
  f()
}

pub fn decided(o: Option[Int]) -> Int fails NotFound {
  o! escape { Option.Missing -> fail NotFound }
}

pub trait Lookup {
  fn lookup(self) -> Int fails Option.Missing
}

pub effect Store {
  fn get(key: String) -> Int fails Bool.Unmet
}
"#
    ));
}

/// `[lib.api-rules]`: the public functions of the standard library report failures with `fails`,
/// not by returning `Result`, so `Result` appears in no public signature of the bundled core
/// outside the Prelude and its own module. `Option.Missing` and `Bool.Unmet` stay out of their
/// `fails` as well ([`core_has_no_w3203`]).
#[test]
fn core_public_signatures_have_no_result() {
    use emela_resolve::hir::{DefModule, Item};
    use emela_types::Ty;

    let (program, _, _) = resolve_main("");
    let types = check_program(&program);
    let result = program
        .prelude_def("Result")
        .and_then(|d| types.ty_table.con(d))
        .expect("the Prelude declares Result");
    let mut found = Vec::new();
    for (def, item) in program.items.iter() {
        let data = &program.defs[def];
        let DefModule::Source(module) = data.module else {
            continue;
        };
        let items = &program.modules[module];
        let name = items.name.to_string();
        if !items.is_core || !data.is_pub || name == "Prelude" || name == "Result" {
            continue;
        }
        if !matches!(item, Item::Fn(_)) {
            continue;
        }
        let Some(sig) = types.sigs.get(def) else {
            continue;
        };
        let mut mentions = false;
        sig.scheme.ty.visit(&mut |t| {
            mentions |= matches!(t, Ty::Named(con, _) if *con == result);
        });
        if mentions {
            found.push(format!("{name}.{}", data.name));
        }
    }
    assert_eq!(found, Vec::<String>::new());
}

/// W3203 holds for the bundled core too: it sees every experimental feature.
#[test]
fn core_has_no_w3203() {
    let (program, module, _) = resolve_main("");
    let types = check_program(&program);
    let found: Vec<_> = types
        .diags
        .iter()
        .filter(|d| d.span.is_some_and(|s| s.module != module))
        .filter(|d| matches!(d.kind, emela_types::DiagnosticKind::PublicAbsence { .. }))
        .collect();
    assert!(found.is_empty(), "{found:?}");
}
