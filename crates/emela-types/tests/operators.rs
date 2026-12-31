//! Postfix `!` and `?` (Experimental `option-error-operators`): their types and error sets
//! (`[type.rules]`, `[error.escape]`), their compile errors (E3202, E3204, E3205, W3201) and
//! W3203 (`[error.fails]`).
//!
//! Besides the `render_bodies` output (declared types, local variables and diagnostics), each
//! snapshot lists the expressions of `main.emel` with a non-empty E, in source order, as
//! `expr: E`.

use crate::common;

use std::fmt::Write;

use crate::common::check_program;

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

/// `[type.rules]`: `e!` is `A` for `Option[A]` and `Result[A, F]`, and `Never` for `Never`, and
/// adds `Option.Missing` or `F` to the E of `e` (nothing for `Never`). An operand whose type is
/// found later in the definition is decided then.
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
/// `e`; `e?` is `Option[A]` and removes only `Option.Missing`. Other errors keep propagating.
#[test]
fn rejoin_types_and_errors() {
    insta::assert_snapshot!(render(
        r#"
error Timeout
error DbError

fn find_user(id: Int) -> Option[String] fails DbError { Some("a") }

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

fn missing_never(o: Option[Int]) {
  {
    _ = o!
    todo()
  }?
}

fn round_trip(o: Option[Int], r: Result[Int, Timeout]) {
  (o!?, r!?Timeout?)
}
"#
    ));
}

/// `[type.rules]`: `e?` is `Option[A]` as soon as `e` has the type `A`, also when the absence
/// comes only through a set variable, such as the E of a function passed to `List.map`, so a
/// method can be called on it before the error sets are solved.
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

fn method_on_it(xs: List[Option[Int]]) {
  xs.map(|x| x!)?.is_some()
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

/// E3204: the operand of `!` is not an Option, a Result or Never (here an Int, `()` and a Bool),
/// or its type is not determined when the definition is inferred.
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

fn boolean(b: Bool) {
  b!
}

fn comparison(x: Int) {
  (x > 0)!
}

fn decided_bool() {
  first = |b| b!
  first(True)
}

fn undetermined() {
  f = |x| x!
  ()
}
"#
    ));
}

/// `[type.rules]`: a function taken out with `!` can be used as one with a larger E, as the result
/// of a call can.
#[test]
fn diverted_function_with_a_larger_set() {
    insta::assert_snapshot!(render(
        r#"
error Late

fn late() -> Int fails Late { fail Late }

fn pair[A](a: A, b: A) -> (A, A) { (a, b) }

fn found(find: fn() -> Option[fn() -> Int]) { pair(find()!, late) }
"#
    ));
}

/// E3205 and W3201 for `?T?` (`[error.escape]`, `[type.rules]`).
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

/// W3203 (`[error.fails]`): `Option.Missing` as a concrete tag of the E of a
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

pub fn inferred(o: Option[Int]) {
  o!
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
  fn get(key: String) -> Int fails Option.Missing
}
"#
    ));
}
