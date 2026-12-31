//! Effect type parameters (spec 8.1) and State (spec 8.8). Checks that effects with different type
//! arguments are distinct in R, that `with` and `State.run` remove only effects with the same type
//! arguments, and errors for omitted or miscounted type arguments.
//!
//! State is a bundled core module (`emela-core/lib/state.emel`). The output shows declared types,
//! local variable types, handler dependencies, diagnostics of `main.emel`, and expressions with a
//! non-empty R.

use crate::common;

use std::fmt::Write;

use crate::common::check_program_with;
use emela_resolve::hir::{DefKind, DefModule};
use emela_types::CheckOptions;

use common::{resolve_bundled, resolve_main, write_diagnostics};

fn render(src: &str) -> String {
    let (program, module, resolve_diagnostics) = resolve_main(src);
    let in_main =
        |def: emela_resolve::hir::DefId| program.defs[def].module == DefModule::Source(module);
    let tests = program
        .defs
        .iter()
        .filter(|(def, data)| in_main(*def) && data.name.starts_with("test_"))
        .map(|(def, _)| def)
        .collect();
    let types = check_program_with(
        &program,
        &CheckOptions {
            entry: None,
            main: None,
            tests,
        },
    );
    let cons = &types.ty_table.cons;

    let mut out = String::new();
    for (def, data) in program.defs.iter() {
        if !in_main(def) || data.kind != DefKind::Fn {
            continue;
        }
        match types.sigs.get(def) {
            Some(sig) => writeln!(out, "{}: {}", data.name, sig.scheme.display(cons)).unwrap(),
            None => writeln!(out, "{}: <no type>", data.name).unwrap(),
        }
        for (local, ty) in types.locals.iter() {
            if types.local_owner.get(local) == Some(&def) {
                let name = &program.locals[local].name;
                writeln!(out, "  {name}: {}", ty.display(cons)).unwrap();
            }
        }
    }
    for (def, row) in types.handler_uses.iter() {
        if in_main(def) {
            let name = &program.defs[def].name;
            writeln!(
                out,
                "handler {name}: use {}",
                row.display_effects(cons, &[])
            )
            .unwrap();
        }
    }
    for d in &resolve_diagnostics {
        writeln!(out, "resolve: {d}").unwrap();
    }
    write_diagnostics(&mut out, src, cons, &types.diags, module);

    let mut rows: Vec<_> = types
        .effects
        .iter()
        .filter(|(_, row)| !row.is_empty())
        .filter_map(|(expr, row)| {
            let span = program.exprs[expr].span;
            (span.module == module).then_some((span.range, row))
        })
        .collect();
    rows.sort_by_key(|(range, _)| (range.start(), std::cmp::Reverse(range.end())));
    out.push_str("--- R\n");
    for (range, row) in rows {
        let text = &src[usize::from(range.start())..usize::from(range.end())];
        let text = text.replace('\n', " ");
        writeln!(out, "{text}: {}", row.display_effects(cons, &[])).unwrap();
    }
    out
}

/// The bundled State source type-checks with core without errors, and `run` has the type of
/// spec 8.8.
#[test]
fn state_source_typechecks() {
    let (program, _, resolve_diagnostics) = resolve_bundled();
    assert_eq!(resolve_diagnostics, []);
    let types = check_program_with(&program, &CheckOptions::default());
    assert_eq!(types.diags, []);
    let cons = &types.ty_table.cons;
    let state = program
        .defs
        .iter()
        .find(|(_, d)| d.kind == DefKind::Effect && d.name == "State")
        .map(|(def, d)| (def, d.module.clone()))
        .expect("the State effect exists");
    let mut out = String::new();
    for (def, data) in program.defs.iter() {
        let in_state = data.module == state.1 && data.kind == DefKind::Fn;
        if !(in_state || data.parent == Some(state.0)) {
            continue;
        }
        if let Some(sig) = types.sigs.get(def) {
            writeln!(out, "{}: {}", data.name, sig.scheme.display(cons)).unwrap();
        }
    }
    insta::assert_snapshot!(out);
}

/// The example of spec 8.8. TestConsole is a handler depending on State[List[String]], provided by
/// `State.run`. The `S` of `State.run` is not determined by the initial `[]` alone but by the
/// body's R.
#[test]
fn spec_test_console() {
    insta::assert_snapshot!(render(
        r#"
import Std.Console.{Console}
import Std.State.{State}

fn greet(id: Int) -> () uses { Console } {
  console <- Console
  console.print_line("Hello, alice!")
}

handler TestConsole: Console {
  fn print_line(text) {
    st <- State[List[String]]
    st.set([text, ..st.get()])
  }
  fn print_error_line(text) { () }
}

fn test_greets() {
  (_, lines) = State.run([], || with TestConsole { greet(1) })
  assert lines == ["Hello, alice!"]
}

fn captured() {
  State.run([], || with TestConsole { greet(1) })
}
"#
    ));
}

/// A TestClock that advances time. Depends on State[Instant]; sleep does not wait.
#[test]
fn test_clock() {
    insta::assert_snapshot!(render(
        r#"
import Std.Clock.{Clock}
import Std.State.{State}
import Std.Instant.{Instant}
import Std.Duration.{Duration}

handler TestClock: Clock {
  fn sleep(ms) {
    state <- State[Instant]
    state.update(|t| Instant.add(t, Duration.milliseconds(Int64.from_int(ms))))
    ()
  }
  fn now() {
    state <- State[Instant]
    state.get()
  }
}

fn elapsed() -> Duration uses { Clock } {
  clock <- Clock
  start = clock.now()
  clock.sleep(1500)
  clock.now() |> Instant.since(start)
}

fn test_elapsed() {
  start = Instant.from_unix_milliseconds(Int64.from_int(0))
  (d, last) = State.run(start, || with TestClock { elapsed() })
  assert Duration.to_milliseconds(d) == Int64.from_int(1500)
}
"#
    ));
}

/// Effects with different type arguments are different effects; `with` removes only those with
/// the same type arguments.
#[test]
fn distinct_by_type_args() {
    insta::assert_snapshot!(render(
        r#"
import Std.State.{State}

handler Zero: State[Int] {
  fn get() { 0 }
  fn set(value) { () }
  fn update(f) { () }
}

handler Empty: State[String] {
  fn get() { "" }
  fn set(value) { () }
  fn update(f) { () }
}

fn both() -> () uses { State[Int], State[String] } {
  state <- State[Int]
  n = state.get()
  state2 <- State[String]
  s = state2.get()
  ()
}

fn inferred() {
  state <- State[Int]
  state.update(|n| n + 1)
  state2 <- State[String]
  state2.get()
}

fn only_int() { with Zero { both() } }

fn both_provided() { with Zero, Empty { both() } }

fn counted() {
  State.run(0, || {
    state <- State[Int]
    state.update(|n| n + 1)
    state2 <- State[String]
    state2.get()
  })
}

fn nested() {
  State.run(0, || {
    State.run("", || inferred())
  })
}

fn test_leftover() { with Zero { both() } }
"#
    ));
}

/// A fn with type parameters can write them in `use State[S]`; the caller decides them.
#[test]
fn generic_state() {
    insta::assert_snapshot!(render(
        r#"
import Std.State.{State}

fn modify[S](f: fn(S) -> S fails {} uses {}) -> S uses { State[S] } {
  st <- State[S]
  st.update(f)
  st.get()
}

fn bump() { modify(|n| n + 1) }

fn run_bump() { State.run(41, || bump()) }

fn shout() { State.run("a", || modify(|s| String.append(s, "!"))) }

fn peek() { modify(|x| x) }

fn peek_int() { State.run(1, || peek()) }
"#
    ));
}

/// Omitted type arguments (E4008), wrong counts (E3101), type parameters used as sets (E4009),
/// and operations with mismatched types.
#[test]
fn errors() {
    insta::assert_snapshot!(render(
        r#"
import Std.State.{State}

effect Logger {
  fn info(msg: String) -> ()
}

effect Raise[E] {
  fn guard(f: fn() -> () fails E) -> ()
}

handler Generic: State {
  fn get() { 0 }
  fn set(value) { () }
  fn update(f) { () }
}

handler TooMany: State[Int, String] {
  fn get() { 0 }
  fn set(value) { () }
  fn update(f) { () }
}

fn omitted() {
  state <- State
  state.get()
}

fn clause() -> () uses { State } { () }

fn logger() {
  logger2 <- Logger[Int]
  logger2.info("a")
}

fn wrong_value() {
  state <- State[Int]
  state.set("a")
}

fn undeclared() -> () uses { State[Int] } {
  state <- State[String]
  state.set("a")
}

fn as_type(x: State[Int]) { () }
"#
    ));
}

/// State handlers with different type arguments in layers and `with`. Only those with the same
/// type arguments are duplicates (E4102), and the later one wins. Handler operation
/// implementations are checked against the types in the handler head.
#[test]
fn handlers_and_layers() {
    insta::assert_snapshot!(render(
        r#"
import Std.Console.{Console}
import Std.State.{State}

handler Zero: State[Int] {
  fn get() { 0 }
  fn set(value) { () }
  fn update(f) { () }
}

handler One: State[Int] {
  fn get() { 1 }
  fn set(value) { () }
  fn update(f) { () }
}

handler Empty: State[String] {
  fn get() { "" }
  fn set(value) { () }
  fn update(f) { () }
}

handler Wrong: State[Int] {
  fn get() { "x" }
  fn set(value) { value + 1 }
  fn update(f) { () }
}

handler Reads: Console {
  fn print_line(text) {
    state <- State[Int]
    n = state.get()
    ()
  }
  fn print_error_line(text) { () }
}

layer Both {
  Zero
  Empty
}

layer Twice {
  Zero
  One
}

fn later_wins() {
  state <- State[Int]
  with Zero, One { state.get() }
}

fn layered() {
  state <- State[String]
  with Both() { state.get() }
}

fn same_with() {
  console <- Console
  with Zero, Reads { console.print_line("x") }
}

fn outside() {
  console <- Console
  with Reads { console.print_line("x") }
}
"#
    ));
}

/// The kind of a type parameter of an effect is decided from all of its operations
/// (`[effect.decl]`): written as an ordinary type in one operation and in the `fails` of a
/// function type in another, it is the type of a single error in both, as when both are in one
/// operation.
#[test]
fn single_error_type_param_across_operations() {
    insta::assert_snapshot!(render(
        r#"
error Boom

effect Apart[E] {
  fn put(x: E) -> ()
  fn run(f: fn() -> () fails E) -> ()
}

effect Together[E] {
  fn both(x: E, f: fn() -> () fails E) -> ()
}

handler Quiet: Apart[Boom] + Together[Boom] {
  fn put(x) { () }
  fn run(f) { () }
  fn both(x, f) { () }
}

fn boom() -> () fails Boom {
  fail Boom
}

fn apart() {
  with Quiet {
    a <- Apart[Boom]
    a.run(boom)
  }
}

fn together() {
  with Quiet {
    t <- Together[Boom]
    t.both(Boom, boom)
  }
}
"#
    ));
}

/// The R of definitions that refer to each other with larger and larger type arguments has no
/// finite solution: there is no polymorphic recursion within a group (`[type.inference]`). It is
/// E4301 at the reference that makes the type larger, and nothing is reported in `main`.
#[test]
fn growing_type_arguments_in_a_group() {
    insta::assert_snapshot!(render(
        r#"
import Std.State.{State}

fn seen[A](n: Int, x: A) -> Int {
  s <- State[A]
  s.set(x)
  next(n, x)
}

fn next[A](n: Int, x: A) -> Int {
  if n <= 0 { 0 } else { seen(n - 1, [x]) }
}

fn twice[A](n: Int, x: A) -> Int {
  s <- State[A]
  s.set(x)
  pair(n, x)
}

fn pair[A](n: Int, x: A) -> Int {
  if n <= 0 { 0 } else { (|k| twice(k, (x, x)))(n - 1) }
}

fn main() {
  with State(1) {
    seen(1, 2) + twice(1, 2)
  }
}
"#
    ));
}

/// Like `growing_type_arguments_in_a_group`, through the requirements of a handler of the group: at
/// the item of the `with`.
#[test]
fn growing_type_arguments_of_a_handler_in_a_group() {
    insta::assert_snapshot!(render(
        r#"
import Std.State.{State}

effect Walk[A] {
  fn walk(x: A) -> Int
}

handler Step[A](seed: A): Walk[A] {
  init(first: A) {
    s <- State[A]
    s.set(first)
    _ = go(0, first)
    Self(first)
  }
  fn walk(x) { 1 }
}

fn go[A](n: Int, x: A) -> Int {
  if n <= 0 { 0 } else {
    with Step([x]) { 1 }
  }
}
"#
    ));
}

/// Like `growing_type_arguments_in_a_group`, inside the sets of a function type that is itself the
/// type argument of an effect, through a type parameter that stands for a function type, through
/// the set of a parameter, and where a set also contains itself.
#[test]
fn growing_type_arguments_inside_sets_of_a_group() {
    insta::assert_snapshot!(render(
        r#"
effect Sink[A] {
  fn put(value: A) -> ()
}

effect Cell[A] {
  fn keep(value: A) -> ()
}

fn sink[A](value: A) -> () uses { Sink[A] } {
  s <- Sink[A]
  s.put(value)
}

fn keep[A](value: A) -> () uses { Cell[A] } {
  c <- Cell[A]
  c.keep(value)
}

fn inside[T](x: T) -> () {
  keep(|| sink(x))
  deeper(x)
}

fn deeper[U](y: U) -> () { inside([y]) }

fn kept[T](x: T) -> () {
  keep(x)
  wrapped(x)
}

fn wrapped[U](y: U) -> () { kept(|| sink(y)) }

fn called(f: fn() -> ()) -> () {
  keep(f)
  recalled(f)
}

fn recalled(g: fn() -> ()) -> () { called(|| keep(g)) }

fn there[T](x: T) -> () {
  back([x])
  keep(|| back(x))
}

fn back[U](y: U) -> () {
  there([y])
  sink(y)
}
"#
    ));
}

/// Type arguments that change in a group, but not without end: they are swapped, go from one
/// parameter to the next, are of a parameter that no effect names, are handled on the way, or are a
/// deep type without a parameter.
#[test]
fn changing_type_arguments_in_a_group() {
    insta::assert_snapshot!(render(
        r#"
import Std.State.{State}

fn swap[A, B](n: Int, x: A, y: B) -> Int {
  s <- State[A]
  s.set(x)
  swapped(n, x, y)
}

fn swapped[A, B](n: Int, x: A, y: B) -> Int {
  if n <= 0 { 0 } else { swap(n - 1, y, x) }
}

fn shift[A, B, C](n: Int, x: A, y: B, z: C) -> Int {
  s <- State[C]
  s.set(z)
  shifted(n, x, y)
}

fn shifted[A, B](n: Int, x: A, y: B) -> Int {
  if n <= 0 { 0 } else { shift(n - 1, 0, [x], [y]) }
}

fn unnamed[A, B](n: Int, x: A, y: B) -> Int {
  s <- State[B]
  s.set(y)
  deeper(n, x, y)
}

fn deeper[A, B](n: Int, x: A, y: B) -> Int {
  if n <= 0 { 0 } else { unnamed(n - 1, [x], y) }
}

fn handled[A](n: Int, x: A) -> Int {
  s <- State[A]
  s.set(x)
  with State([[[[x]]]]) { inside(n, x) }
}

fn inside[A](n: Int, x: A) -> Int {
  if n <= 0 { 0 } else { handled(n - 1, [x]) }
}

fn deep[A, B](n: Int, x: A, y: B) -> Int {
  s <- State[List[List[A]]]
  s.set([[x]])
  fixed(n, x, y)
}

fn fixed[A, B](n: Int, x: A, y: B) -> Int {
  if n <= 0 { 0 } else { deep(n - 1, [[n]], [y]) }
}
"#
    ));
}
