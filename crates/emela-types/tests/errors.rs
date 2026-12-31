//! Snapshot tests for error set inference (spec chapter 7, 9.2, 9.4).
//!
//! Besides the `render_bodies` output (declared types and diagnostics), `render_errors` prints the
//! expressions of `main.emel` with a non-empty E, in source order, as `expr: E`.

use crate::common;

use std::fmt::Write;

use crate::common::check_program;
use emela_resolve::hir::DefModule;

use common::{render_bodies, resolve_main};

/// Expressions at the same span (such as the call on the right of a pipe) are not merged.
fn render_errors(src: &str) -> String {
    let (program, module, _) = resolve_main(src);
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
    let mut out = render_bodies(src);
    out.push_str("--- E\n");
    for (range, row) in rows {
        let text = &src[usize::from(range.start())..usize::from(range.end())];
        let text = text.replace('\n', " ");
        writeln!(out, "{text}: {}", row.display(cons)).unwrap();
    }
    let _ = DefModule::Prelude;
    out
}

/// A lambda encloses its body's E in its function type; it surfaces when called.
#[test]
fn lambdas_close_over_errors() {
    insta::assert_snapshot!(render_errors(
        r#"
error Boom

fn make() {
  || fail Boom
}

fn call_local() {
  f = || fail Boom
  f()
}

fn call_made() {
  make()()
}
"#
    ));
}

/// Generalization also generalizes set variables. A parameter function's E shows up at the
/// caller.
#[test]
fn generalizes_set_variables() {
    insta::assert_snapshot!(render_errors(
        r#"
error Boom

fn caller() {
  |g| g()
}

fn twice() {
  |g| g() + g()
}

fn use_it() {
  call = caller()
  a = call(|| 1)
  b = call(|| fail Boom)
  (a, b)
}
"#
    ));
}

/// Functions with different E can be joined in branches and lists.
#[test]
fn functions_with_different_errors_join() {
    insta::assert_snapshot!(render_errors(
        r#"
error Boom
error Bad

fn fx() -> Int fails Boom { fail Boom }
fn fy() -> Int fails Bad { fail Bad }

fn pick(c: Bool) {
  f = if c { fx } else { fy }
  f()
}

fn all() {
  fs = [fx, fy]
  fs
}

fn annotated() {
  h: fn() -> Int = fx
  h()
}
"#
    ));
}

/// E of mutually recursive definitions. `escape` also removes caught tags from the solutions of
/// set variables still being inferred.
#[test]
fn recursive_groups() {
    insta::assert_snapshot!(render_errors(
        r#"
error Boom

fn a(n: Int) {
  if n > 0 { b(n - 1) } else { fail Boom }
}

fn b(n: Int) {
  a(n) escape { Boom -> 0 }
}
"#
    ));
}

/// Declared E. Writing `fails {}` means the fn cannot fail. A fn calling a parameter function may
/// propagate its E without writing it (invisible sets cannot be written).
#[test]
fn declared_errors() {
    insta::assert_snapshot!(render_errors(
        r#"
error Boom

fn pure() -> Int fails {} { 1 }

fn impure() -> Int fails {} {
  fail Boom
}

fn apply(f: fn(Int) -> Int, x: Int) -> Int {
  f(x)
}

fn apply_x(f: fn(Int) -> Int, x: Int) -> Int fails Boom {
  if x > 0 { f(x) } else { fail Boom }
}

fn use_apply() {
  apply(|n| if n > 0 { n } else { fail Boom }, 1)
}
"#
    ));
}

/// The invisible set of a function received by a parameter function (a negative position) has
/// unknown contents from the body's point of view.
#[test]
fn callbacks_in_negative_position() {
    insta::assert_snapshot!(render_errors(
        r#"
error Boom

fn with_callback(f: fn(fn() -> Int) -> Int) -> Int {
  f(|| 1)
}

fn bad_callback(f: fn(fn() -> Int) -> Int) -> Int {
  f(|| fail Boom)
}
"#
    ));
}

/// W3201 when an `escape` arm catches an error that cannot occur, unless a set with unknown
/// contents is present. Redundant arms for the same error are W3101.
#[test]
fn escape_warnings() {
    insta::assert_snapshot!(render_errors(
        r#"
error Boom
error Bad(n: Int)

fn steady() -> Int { 1 }
fn fy(n: Int) -> Int fails Bad { fail Bad(n:) }

fn never_raised() -> Int {
  steady() escape { Boom -> 0 }
}

fn unknown[A](f: fn() -> A) -> A {
  f() escape { Boom -> f() }
}

fn redundant() -> Int {
  fy(1) escape {
    Bad(_) -> 0
    Bad(n: 1) -> 1
  }
}

fn guarded() -> Int {
  fy(1) escape {
    Bad(n:) where n > 0 -> n
    Bad(_) -> 0
  }
}
"#
    ));
}

/// An arm `_` handles every error that reaches it, so the E of the escape is the E of its arms
/// alone, with every tag and every set variable of the original expression removed, opaque or not
/// (`[error.escape]`, `[type.rules]`). Arms above `_` are tried first; errors raised in arms stay.
/// The hidden set variable of a parameter function stays in the E of a declaration whatever its
/// body does (`[error.fails]`), so the caller of `hidden` still has the errors.
#[test]
fn escape_wildcard_removes_everything() {
    insta::assert_snapshot!(render_errors(
        r#"
error NotFound(id: Int)
error DbError
error Other

fn load(id: Int) -> Int fails NotFound | DbError { fail DbError }

fn all() {
  load(1) escape { _ -> 0 }
}

fn after_ctor() {
  load(1) escape {
    NotFound(id: 1) -> 1
    _ -> 0
  }
}

fn arm_fails() {
  load(1) escape { _ -> fail Other }
}

fn or_else[A, E](f: fn() -> A fails E, default: A) -> A {
  f() escape { _ -> default }
}

fn hidden[A](f: fn() -> A, default: A) -> A {
  f() escape { _ -> default }
}

fn set_param[E](f: fn() -> Int fails E) -> Int {
  f() escape { _ -> 0 }
}

fn error_param[E](err: E) -> Int {
  { fail err } escape { _ -> 0 }
}

fn inferred() {
  |g| g() escape { _ -> 0 }
}

fn local() {
  f = || load(2)
  f() escape { _ -> 0 }
}

fn caller() -> Int {
  or_else(|| load(3), 0) + set_param(|| load(4)) + inferred()(|| load(5))
}

fn hidden_caller() {
  hidden(|| load(6), 0)
}
"#
    ));
}

/// Warnings and errors around an arm `_` (`[error.escape]`, `[diag.list]`): W3201 on `_` when
/// the original expression raises nothing; W3101 on every arm below `_`, also when E has an opaque
/// set variable, and no W3201 in addition; E3203 for a variable or a guarded `_`, without E3201.
#[test]
fn escape_wildcard_diagnostics() {
    insta::assert_snapshot!(render_errors(
        r#"
error Boom
error Bad(n: Int)

fn steady() -> Int { 1 }
fn fy(n: Int) -> Int fails Bad { fail Bad(n:) }

fn nothing_raised() -> Int {
  steady() escape { _ -> 0 }
}

fn below_on_nothing() -> Int {
  steady() escape {
    _ -> 0
    Boom -> 1
  }
}

fn below() -> Int {
  fy(1) escape {
    _ -> 0
    Bad(_) -> 1
    _ -> 2
  }
}

fn below_opaque[A](f: fn() -> A) -> A {
  f() escape {
    _ -> f()
    Boom -> f()
  }
}

fn after_total() -> Int {
  fy(1) escape {
    Bad(_) -> 0
    _ -> 1
  }
}

fn guarded(c: Bool) -> Int {
  fy(1) escape { _ where c -> 0 }
}

fn variable() -> Int {
  fy(1) escape { e -> 0 }
}
"#
    ));
}

/// `escape` removes a tag from E only when the arms catch every value of that error (spec 7.3). If
/// the arms catch only some values (field values, guards), the tag stays in E.
#[test]
fn escape_partial_arms_keep_tags() {
    insta::assert_snapshot!(render_errors(
        r#"
error NotFound(id: Int)
error Flag(on: Bool)

fn find(id: Int) -> Int fails NotFound { fail NotFound(id:) }
fn flag(on: Bool) -> Int fails Flag { fail Flag(on:) }

fn by_value() -> Int {
  find(1) escape { NotFound(id: 1) -> 0 }
}

fn by_guard() -> Int {
  find(1) escape { NotFound(id:) where id > 0 -> id }
}

fn inferred() {
  find(1) escape { NotFound(id: 1) -> 0 }
}

fn total_after_partial() -> Int {
  find(1) escape {
    NotFound(id: 1) -> 0
    NotFound(id:) where id > 0 -> id
    NotFound(_) -> 2
  }
}

fn total_by_fields() -> Int {
  flag(True) escape {
    Flag(on: True) -> 1
    Flag(on: False) -> 0
  }
}

fn local() -> Int {
  f = || find(2)
  f() escape { NotFound(id: 2) -> 0 }
}
"#
    ));
}

/// The E of the guards flows into the match or escape (`[type.rules]`): `Ee ∪ Egi ∪ Eei` for
/// match and `(Ee ∖ {Ti}) ∪ Egi ∪ Eei` for escape, so an escape does not catch an error of its
/// own guards. With an arm `_`, the E of an escape is `Egi ∪ Eei`.
#[test]
fn guard_errors_flow_out() {
    insta::assert_snapshot!(render_errors(
        r#"
error Boom
error Oops
error Bad(n: Int)

fn check(n: Int) -> Bool fails Oops { fail Oops }
fn boom() -> Bool fails Boom { fail Boom }
fn fy(n: Int) -> Int fails Bad { fail Bad(n:) }
fn fb() -> Int fails Boom { fail Boom }

fn match_unhandled(o: Option[Int]) -> Int {
  o match {
    Some(x) where check(x) -> x
    _ -> 0
  }
}

fn match_declared(o: Option[Int]) -> Int fails Oops {
  o match {
    Some(x) where check(x) -> x
    _ -> 0
  }
}

fn match_inferred(o: Option[Int]) {
  o match {
    Some(x) where check(x) -> x
    _ -> 0
  }
}

fn escape_unhandled() -> Int {
  fy(1) escape {
    Bad(n:) where check(n) -> n
    Bad(_) -> 0
  }
}

fn escape_declared() -> Int fails Oops {
  fy(1) escape {
    Bad(n:) where check(n) -> n
    Bad(_) -> 0
  }
}

fn escape_own_tag() -> Int {
  fb() escape {
    Boom where boom() -> 0
    Boom -> 1
  }
}

fn escape_wildcard() -> Int {
  fy(1) escape {
    Bad(n:) where check(n) -> n
    _ -> 0
  }
}
"#
    ));
}

/// E of calls on the right of a pipe, and error type parameters (`or_fail`).
#[test]
fn pipes_and_error_type_params() {
    insta::assert_snapshot!(render_errors(
        r#"
error NotFound(id: Int)

fn or_fail[A, E](opt: Option[A], err: E) -> A fails E {
  opt match {
    Some(a) -> a
    None -> fail err
  }
}

fn first(xs: List[Int]) {
  xs |> List.head |> or_fail(NotFound(id: 0))
}

fn raise_any[E](err: E) {
  fail err
}

fn use_raise() {
  raise_any(NotFound(id: 1))
}
"#
    ));
}

/// `[effect.with]`, `[type.rules]`: the E of the arguments of init goes into the E of the `with`,
/// except for a handler a later item overrides. In a layer, the arguments cannot fail (E3201,
/// `[effect.layer]`).
#[test]
fn init_argument_errors_join_the_with() {
    insta::assert_snapshot!(render_errors(
        r#"
error Bad

effect Kv {
  fn get(key: String) -> String
}

handler RemoteKv(url: String): Kv {
  init(url: String) { Self(url:) }
  fn get(key) { self.url }
}

handler FakeKv: Kv {
  fn get(key) { "" }
}

fn url() -> String fails Bad { fail Bad }

fn live() -> String fails Bad {
  kv <- Kv
  with RemoteKv(url: url()) { kv.get("a") }
}

fn overridden() -> String {
  kv <- Kv
  with RemoteKv(url: url()), FakeKv { kv.get("a") }
}

layer Failing {
  RemoteKv(url: url())
}
"#
    ));
}

/// A local fn encloses its body's E in its type, and the E surfaces where it is called. Its
/// written `-> T` and `fails` are enforced as for a top-level fn (E3201). The E of a function
/// parameter whose `fails` is omitted is part of its E, and calls that pass functions with
/// different errors give the union (`[fn.local]`, `[type.inference]`).
#[test]
fn local_fn_errors() {
    insta::assert_snapshot!(render_errors(
        r#"
error Boom
error Other

fn inferred(x: Int) {
  fn go(n: Int) { if n == 0 { fail Boom } else { n } }
  go(x)
}

fn declared(x: Int) -> Int fails Boom {
  fn go(n: Int) -> Int fails Boom { if n == 0 { fail Boom } else { n } }
  go(x)
}

fn unhandled(x: Int) -> Int fails Boom {
  fn go(n: Int) -> Int { fail Boom }
  go(x)
}

fn not_declared() -> Int {
  fn go(n: Int) -> Int fails Other { fail Boom }
  1
}

fn union_of_arguments() {
  fn call(f: fn() -> Int) -> Int { f() }
  a = call(|| fail Boom)
  b = call(|| fail Other)
  a + b
}
"#
    ));
}

/// The written `-> T` and `fails` of a local fn are enforced also when a function parameter's
/// `fails` is omitted: that E is part of the declared E and holds what the calls pass, not the
/// errors the body raises itself (E3201 in the body, not where the local fn is called). Errors
/// of the function parameter pass through, and the sets of the parameters of a local fn returned
/// from a fn without a return type are generalized. A local fn that writes `uses` but not `-> T`
/// still has its E inferred (`[fn.local]`, `[type.inference]`).
#[test]
fn local_fn_declared_fails_with_function_parameters() {
    insta::assert_snapshot!(render_errors(
        r#"
error Boom
error Other

fn raises_itself() -> Int fails Boom {
  fn call(f: fn() -> Int) -> Int { fail Boom }
  call(|| 1)
}

fn raises_another(x: Int) -> Int fails Boom | Other {
  fn call(f: fn() -> Int) -> Int fails Other {
    if x == 0 { fail Boom } else { f() }
  }
  call(|| fail Other)
}

fn passes_through() -> Int fails Boom {
  fn call(f: fn() -> Int) -> Int { f() }
  call(|| fail Boom)
}

fn returns_declared() {
  fn call(g: fn() -> Int, f: fn() -> Int) -> Int { g() + f() }
  call
}

fn calls_returned() -> Int fails Boom {
  c = returns_declared()
  c(|| 1, || fail Boom)
}

fn uses_written_fails_inferred() -> Int fails Boom {
  fn call() uses {} { fail Boom }
  call()
}
"#
    ));
}

/// A loop expression is not a function value: its E is part of the E of the enclosing body, and an
/// `escape` around it handles the errors of its body. A written `-> T` without `fails` means no
/// errors, as for a local fn (`[fn.loop]`, `[type.inference]`).
#[test]
fn loop_errors() {
    insta::assert_snapshot!(render_errors(
        r#"
error Boom

fn inferred(n: Int) {
  loop go(i: n) { if i == 0 { fail Boom } else { go(i - 1) } }
}

fn handled(n: Int) -> Int {
  loop go(i: n) { if i == 0 { fail Boom } else { go(i - 1) } } escape { Boom -> 0 }
}

fn declared(n: Int) -> Int fails Boom {
  loop go(i: n) -> Int fails Boom { if i == 0 { fail Boom } else { go(i - 1) } }
}

fn not_declared(n: Int) -> Int fails Boom {
  loop go(i: n) -> Int { if i == 0 { fail Boom } else { go(i - 1) } }
}
"#
    ));
}

/// `each` of List, Array, Map and Set (`[api.list]`, `[api.std.array]`, `[api.std.map]`,
/// `[api.std.set]`): `f` returns `()`, and the errors of `f` are those of the call, since the
/// `fails` of `f` is a hidden set variable (`[type.fn]`). A function that returns a value is a
/// type mismatch.
#[test]
fn each_takes_the_errors_of_f() {
    insta::assert_snapshot!(render_errors(
        r#"
import Std.Array.{Array}
import Std.Map.{Map}
import Std.Set.{Set}

error Boom

fn check(n: Int) -> () fails Boom { if n < 0 { fail Boom } }

fn lists(xs: List[Int]) {
  List.each(xs, check)
  xs.each(|_| ())
}

fn arrays(a: Array[Int]) {
  Array.each(a, check)
}

fn maps(m: Map[Int, String]) {
  Map.each(m, |key, _| check(key))
}

fn sets(s: Set[Int]) {
  Set.each(s, check)
}

fn returns_a_value(xs: List[Int]) {
  List.each(xs, |x| x + 1)
}
"#
    ));
}

/// An annotated parameter of an anonymous function follows the contravariant direction of function
/// parameters (`[type.rules]`, `[type.fn]`): an omitted `fails` receives the expected parameter's
/// errors, a narrower `fails` is E3201, a wider `fails` is accepted (matching a bound lambda), and
/// the direction flips again inside a nested parameter, is kept inside list and tuple elements,
/// and goes both ways inside type arguments of named types.
#[test]
fn lambda_param_annotation_fails() {
    insta::assert_snapshot!(render_errors(
        r#"
error Boom
error Other

type Holder[T](val: T)

fn feed_boom(f: fn(fn() -> () fails Boom) -> ()) {
  f(|| fail Boom)
}

fn feed_pure(f: fn(fn() -> () fails {}) -> () fails Boom) -> () fails Boom {
  f(|| ())
}

fn feed_nested_pure(f: fn(fn(fn() -> () fails {} uses {}) -> () fails {} uses {}) -> ()) {
  f(|h| h())
}

fn feed_nested_boom(f: fn(fn(fn() -> () fails Boom uses {}) -> () fails Boom uses {}) -> ()) {
  f(|h| h())
}

fn feed_list(f: fn(List[fn() -> () fails Boom]) -> ()) {
  f([|| fail Boom])
}

fn boom() -> () fails Boom {
  fail Boom
}

fn feed_tuple(f: fn((fn() -> () fails Boom, Int)) -> ()) {
  f((boom, 1))
}

fn feed_holder(f: fn(Holder[fn() -> () fails Boom]) -> ()) {
  f(Holder(val: boom))
}

fn omitted_inferred() {
  feed_boom(|g: fn() -> ()| g())
}

fn omitted_propagates_unhandled() -> () {
  feed_boom(|g: fn() -> ()| g())
}

fn omitted_propagates_handled() -> () fails Boom {
  feed_boom(|g: fn() -> ()| g())
}

fn narrower_rejected() -> () fails Boom {
  feed_boom(|g: fn() -> () fails {}| g())
}

fn wider_accepted() -> () fails Boom {
  feed_pure(|g: fn() -> () fails Boom| g())
}

fn wider_accepted_via_binding() -> () fails Boom {
  h = |g: fn() -> () fails Boom| g()
  feed_pure(h)
}

fn wider_union_propagates() -> () fails Boom | Other {
  feed_boom(|g: (fn() -> () fails Boom | Other)| g())
}

fn nested_covariant_rejected() {
  feed_nested_pure(|g: fn(fn() -> () fails Boom uses {}) -> () fails {} uses {}| g(|| ()))
}

fn nested_covariant_accepted() -> () fails Boom {
  feed_nested_boom(|g: fn(fn() -> () fails {} uses {}) -> () fails Boom uses {}| g(|| ()))
}

fn list_elem_narrower_rejected() {
  feed_list(|gs: List[fn() -> () fails {}]| ())
}

fn tuple_elem_narrower_rejected() {
  feed_tuple(|(g, _): (fn() -> () fails {}, Int)| g())
}

fn named_arg_omitted_propagates() -> () fails Boom {
  feed_holder(|h: Holder[fn() -> ()]| (h.val)())
}

fn named_arg_narrower_rejected() {
  feed_holder(|h: Holder[fn() -> () fails {}]| ())
}

fn named_arg_wider_rejected() {
  feed_holder(|h: Holder[fn() -> () fails Boom | Other]| ())
}
"#
    ));
}

/// [error.escape], [error.fails] A guard leaves a hole in one tag.
/// Both other tags originate at the same call, even with a later raise.
#[test]
fn union_after_partial_escape() {
    let src = r#"
error Flag(value: Option[Bool])
error Lost
error Busy
fn read() -> Int fails Flag | Lost | Busy { fail Busy }
fn recover() {
  read() escape {
    Flag(None) -> 0
    Flag(Some(True)) -> 1
    Flag(Some(False)) where True -> 2
  }
}
fn check() -> Int fails Flag {
  recover()
  fail Lost
}
"#;
    let (program, module, diagnostics) = crate::common::resolve_main(src);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let types = crate::common::check_program(&program);
    let local: Vec<_> = types
        .diags
        .iter()
        .filter(|d| d.span.is_some_and(|s| s.module == module))
        .collect();
    assert_eq!(local.len(), 1, "{local:?}");
    let d = local[0];
    let emela_types::DiagnosticKind::UnhandledErrors { errors, .. } = &d.kind else {
        panic!("expected E3201, got {d:?}");
    };
    let mut tags: Vec<_> = errors.iter().map(|tag| tag.as_str()).collect();
    tags.sort_unstable();
    assert_eq!(tags, ["Busy", "Lost"]);
    let start = src.rfind("recover()").unwrap();
    assert_eq!(
        std::ops::Range::<usize>::from(d.span.unwrap().range),
        start..start + "recover()".len()
    );
}
