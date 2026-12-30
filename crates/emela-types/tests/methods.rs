//! Snapshot tests for method calls (`[type.rules]`): `x.f(a)` is typed as `M.f(x, a)` of the
//! module that defines the type of x, or as `Trait.f(x, a)` of a visible trait. The output is the
//! inferred types of the fns (with their E and R) and the diagnostics.

use crate::common;

use common::render_bodies;

/// The type, E and R of a method call are those of the call `M.f(x, a)`, with the same named
/// arguments. Functions without a declared type can be called before their definition.
#[test]
fn method_calls_have_the_type_of_the_call() {
    insta::assert_snapshot!(render_bodies(
        r#"
error Bad

effect Log {
  fn write(s: String) -> ()
}

type User(name: String, age: Int)

fn chained(u: User) {
  u.rename("a").check().logged()
}

fn named(u: User) {
  u.rename(name: "b").name
}

fn before(u: User) {
  u.later()
}

fn rename(u: User, name: String) -> User {
  User(name:, ..u)
}

fn check(u: User) -> User fails Bad {
  if u.age < 0 { fail Bad } else { u }
}

fn logged(u: User) -> User uses { Log } {
  log <- Log
  log.write(u.name)
  u
}

fn later(u: User) {
  u.age + 1
}

fn private_here(u: User) {
  u.helper()
}

fn helper(u: User) -> Int {
  u.age
}
"#
    ));
}

/// The functions of the core modules are found from the head of the type: List, String, Option,
/// Int. Only the head is needed: `List.join` is found for a `List[Int]`, and the argument does
/// not match.
#[test]
fn core_functions_are_methods() {
    insta::assert_snapshot!(render_bodies(
        r#"
fn lengths(xs: List[String]) {
  xs.map(|s| s.length()).fold(from: 0, f: |a, b| a + b)
}

fn first_line(s: String) {
  s.split("\n").head().or("")
}

fn joined(xs: List[String]) {
  xs.join(", ")
}

fn digits(n: Int) {
  n.to_string().length()
}

fn not_strings(xs: List[Int]) -> String {
  xs.join(", ")
}
"#
    ));
}

/// A field is looked up first, and a field of function type is called. Trait functions that
/// take `self` are found for the traits of the Prelude and the traits of the module, and for a
/// type parameter, the traits of its bounds and their supertraits.
#[test]
fn fields_and_trait_functions() {
    insta::assert_snapshot!(render_bodies(
        r##"
trait Area {
  fn area(self) -> Int
}

trait Shape: Area {
  fn name(self) -> String
}

type Square(side: Int)
  derive Show

type Greeter(greet: fn(String) -> String)

impl Square: Area {
  fn area(self) { self.side * self.side }
}

impl Square: Shape {
  fn name(self) { "square" }
}

fn call_field(g: Greeter) {
  g.greet("hi")
}

fn traits(s: Square) {
  "#{s.show()} #{s.area()} #{s.name()}"
}

fn total[A: Area](xs: List[A]) -> Int {
  xs.fold(from: 0, f: |n, x| n + x.area())
}

fn through_super[A: Shape](x: A) -> Int {
  x.area()
}

fn unbounded[A](x: A) -> Int {
  x.area()
}
"##
    ));
}

/// A method call is ordered before only the fns that can be its callee: those whose first
/// parameter has a type of their own module. `get` here takes a String, defined by the core
/// module String, so `[f()].get(0)` (`List.get`) does not put it in a group with `run`, and its
/// type is generalized before `main` uses it.
#[test]
fn a_method_call_does_not_order_before_fns_of_other_modules() {
    insta::assert_snapshot!(render_bodies(
        r#"
fn run(f: fn() -> Int) -> Int {
  [f()].get(0).or(0)
}

fn get(url: String) -> Int {
  run(|| url.length())
}

fn main() -> Int {
  get("x")
}
"#
    ));
}

/// A method call in the bundled core finds only fns of the core, which imports nothing outside
/// it. `List.map` calls `reverse` of a list. That does not put the `reverse` here in a group with
/// `map`, whose type has to be generalized before `sizes.length()` can find `length`.
#[test]
fn a_method_call_of_the_core_does_not_order_before_fns_of_the_program() {
    insta::assert_snapshot!(render_bodies(
        r#"
type Box(size: Int)

fn reverse(b: Box) {
  (sizes, _) = b.map("a")
  sizes.length()
}

fn map[X](b: Box, x: X) {
  sizes = [b.size].flat_map(|n| [n, n])
  (sizes, x)
}
"#
    ));
}

/// Errors at a method call: a wrong number of arguments (E3101), a function written without a
/// call (E3106), no field or function (E3106), a type without fields (E3107), which `Never` is
/// too, and an undetermined type (E3005).
#[test]
fn method_call_errors() {
    insta::assert_snapshot!(render_bodies(
        r#"
type User(name: String)

fn rename(u: User, name: String) -> User {
  User(name:, ..u)
}

fn too_few(u: User) {
  u.rename()
}

fn not_called(u: User) {
  u.rename
}

fn misspelled(u: User) {
  u.renmae("a")
}

fn tuple(p: (Int, Int)) {
  p.first()
}

fn never() {
  user = todo()
  user.rename("a")
}

fn never_shown() {
  panic("a").show()
}

fn never_field() {
  todo().name
}

fn unknown() {
  |x| x.rename("a")
}
"#
    ));
}

/// `[type.rules]`: a method call finds the functions of std for the unsigned integer types in
/// every module. A function of a trait with the same name makes the call ambiguous (E3110).
#[test]
fn a_method_call_finds_the_functions_of_unsigned_integers() {
    insta::assert_snapshot!(render_bodies(
        r#"
import Std.Dynamic.{Dynamic}

fn found(d: Dynamic) {
  d.uint()
}
"#
    ));
    insta::assert_snapshot!(render_bodies(
        r#"
import Std.Dynamic.{Dynamic}

trait Width {
  fn uint(self) -> String
}

impl Dynamic: Width {
  fn uint(self) { "width" }
}

fn call(d: Dynamic) {
  d.uint()
}
"#
    ));
}
