//! Snapshot tests for body inference (`check_program`).
//!
//! For each fn in `main.emel`, prints the declared type (or the inferred, generalized type if none
//! is written) and the types of parameters and bound variables, followed by the type diagnostics:
//! those without a span first, as `<no span>`, then those of `main.emel` in source order.

use crate::common;

use std::fmt::Write;

use crate::common::check_program;

use common::{render_bodies, render_bodies_recovering, resolve_bundled, resolve_main};

fn run(src: &str) -> String {
    render_bodies(src)
}

/// The bundled Prelude and core sources type-check without diagnostics.
#[test]
fn core_sources_typecheck() {
    let (program, module, _) = resolve_bundled();
    let types = check_program(&program);
    let cons = &types.ty_table.cons;
    let mut out = String::new();
    for d in &types.diags {
        if d.span.is_some_and(|s| s.module == module) {
            continue;
        }
        writeln!(out, "{:?} {:?}", d.span.map(|s| s.module), d.kind).unwrap();
    }
    let _ = cons;
    assert_eq!(out, "");
}

/// `for` uses `Std.Generator`, which a program need not import. Without that module the `for` would
/// be a missing expression, with no diagnostic.
#[test]
fn for_needs_no_import() {
    let src = "fn f() {\n  for x <- |out| { out.yield(1) } { dbg(x) }\n}\n";
    insta::assert_snapshot!(run(src), @r"
    f: fn() -> () uses { Io }
      out: use Yield[Int, ()]
      _: ()
      x: Int
      _: use Generator[Int, (), (), {}]
      for: fn() -> () uses { Io, _ }
      _: Int
    ");
}

#[test]
fn literals_and_bindings() {
    insta::assert_snapshot!(run(r#"
fn f(n: Int) -> (Int, String) {
  a = 1
  b = 2.5
  c = "s"
  d = (a, c)
  e = ()
  (n, c)
}
"#));
}

#[test]
fn inferred_return() {
    insta::assert_snapshot!(run(r#"
fn g(x: Int, s: String) {
  y = x
  (y, s, 1.0)
}
fn unit() {
  x = 1
}
"#));
}

#[test]
fn annotations() {
    insta::assert_snapshot!(run(r#"
fn f() -> Int {
  x: Int = 1
  y: String = 2
  x
}
"#));
}

#[test]
fn return_mismatch() {
    insta::assert_snapshot!(run(r#"
fn f(x: Int) -> String {
  x
}
fn id[A](x: A) -> A {
  1
}
fn ok[A](x: A) -> A {
  y = x
  y
}
"#));
}

#[test]
fn rebinding() {
    insta::assert_snapshot!(run(r#"
fn f() -> String {
  x = 1
  x = "now a string"
  x
}
"#));
}

#[test]
fn calls() {
    insta::assert_snapshot!(run(r#"
fn add(x: Int, y: Int) -> Int { x }
fn pair[A, B](a: A, b: B) -> (A, B) { (a, b) }

fn f() -> Int {
  a = add(1, 2)
  p = pair(1, "s")
  q = pair("t", 2.0)
  a
}
"#));
}

#[test]
fn ctor_calls() {
    insta::assert_snapshot!(run(r#"
type User(id: Int, name: String)

fn f() -> Option[User] {
  u = User(1, "a")
  s = Some(1)
  t = Some("x")
  n = None
  Some(u)
}
"#));
}

#[test]
fn never_from_prelude() {
    insta::assert_snapshot!(run(r#"
fn f(x: Int) -> String {
  y = dbg(x)
  todo()
}
"#));
}

#[test]
fn call_errors() {
    insta::assert_snapshot!(run(r#"
fn add(x: Int, y: Int) -> Int { x }

fn f(n: Int) -> Int {
  a = add(1)
  b = add(1, 2, 3)
  c = add("one", 2)
  d = n(1)
  a
}
"#));
}

#[test]
fn calling_a_local_function() {
    insta::assert_snapshot!(run(r#"
fn apply(f: fn(Int) -> String, x: Int) -> String {
  f(x)
}
"#));
}

#[test]
fn named_args() {
    insta::assert_snapshot!(run(r#"
type User(id: Int, name: String)
fn connect(host: String, port: Int) -> Bool { todo() }

fn f(id: Int) -> User {
  a = connect("localhost", 5432)
  b = connect("localhost", port: 5432)
  c = connect(port: 5432, host: "localhost")
  u = User(name: "a", id:)
  u
}
"#));
}

#[test]
fn named_arg_errors() {
    insta::assert_snapshot!(run(r#"
fn connect(host: String, port: Int) -> Bool { todo() }

fn f(g: fn(Int) -> Int) -> Int {
  a = connect("x", prot: 1)
  b = connect("x", host: "y")
  c = connect(port: "no")
  d = Some(value: 1)
  e = g(x: 1)
  1
}
"#));
}

#[test]
fn simple_patterns() {
    insta::assert_snapshot!(run(r#"
const ORIGIN: (Int, Int) = (0, 0)

fn f(p: (Int, String)) -> Int {
  (n, s) = p
  ((a, b), c) = ((1, "x"), 2.0)
  () = ()
  (_, t) = p
  n
}
"#));
}

#[test]
fn pattern_mismatch() {
    insta::assert_snapshot!(run(r#"
fn f(p: (Int, String)) -> Int {
  (a, b, c) = p
  (x, y) = 1
  () = 1
  1
}
"#));
}

#[test]
fn ctor_and_list_patterns() {
    insta::assert_snapshot!(run(r#"
type User(id: Int, name: String)
type Pair[A, B](first: A, second: B)

fn f(u: User, p: Pair[Int, String], o: Option[Bool], xs: List[Int]) -> Int {
  User(id:, name:) = u
  User(name: n, ..) = u
  User(i, s) = u
  Pair(a, b) = p
  Some(flag) = o
  [x, y, ..rest] = xs
  [z, ..] = xs
  [] = xs
  id
}
"#));
}

#[test]
fn ctor_pattern_errors() {
    insta::assert_snapshot!(run(r#"
type User(id: Int, name: String)
enum Shape {
  Circle(radius: Float)
  Rect(Float, Float)
  Empty
}

fn f(u: User, s: Shape) -> Int {
  User(name:) = u
  Rect(w) = s
  Rect(w2, h2, d2) = s
  Circle(r: r) = s
  Some(v) = u
  [q] = u
  1
}
"#));
}

#[test]
fn missing_pattern_fields() {
    insta::assert_snapshot!(run(r#"
type Account(id: Int, name: String, email: String)

fn f(a: Account) -> Int {
  Account(name:) = a
  Account(name:, ..) = a
  1
}
"#));
}

#[test]
fn if_expressions() {
    insta::assert_snapshot!(run(r#"
fn f(c: Bool, n: Int) -> String {
  a = if c { 1 } else { 2 }
  b = if c { "x" } else { panic("no") }
  d = if c { todo() } else { (n, "y") }
  e = if c { () }
  g = if c { panic("stop") }
  "ok"
}
"#));
}

#[test]
fn if_errors() {
    insta::assert_snapshot!(run(r#"
fn f(n: Int) -> Int {
  a = if n { 1 } else { 2 }
  b = if True { 1 } else { "a" }
  c = if True { 1 }
  n
}
"#));
}

#[test]
fn match_expressions() {
    insta::assert_snapshot!(run(r#"
enum Shape {
  Circle(radius: Float)
  Rect(Float, Float)
  Empty
}

fn area(s: Shape) -> Float {
  s match {
    Circle(radius:) where True -> radius
    Rect(w, h) -> w
    Empty -> panic("empty")
  }
}

fn first(xs: List[Int]) -> Option[Int] {
  xs match {
    [] -> None
    [x, ..] -> Some(x)
  }
}

fn label(n: Int) -> String {
  r = n match {
    0 -> "zero"
    _ -> "many"
  }
  r
}
"#));
}

#[test]
fn match_errors() {
    insta::assert_snapshot!(run(r#"
fn f(o: Option[Int]) -> Int {
  a = o match {
    Some(x) -> x
    None -> "none"
  }
  b = o match {
    Some(x) where x -> 1
    "s" -> 2
  }
  1
}
"#));
}

#[test]
fn expected_type_reaches_branches() {
    insta::assert_snapshot!(run(r#"
fn by_if(c: Bool) -> Int {
  if c { 1 } else { "a" }
}
fn by_match(o: Option[Int]) -> Int {
  o match {
    Some(x) -> x
    None -> "none"
  }
}
fn nested(c: Bool) -> Int {
  {
    y = 1
    if c { y } else { { "deep" } }
  }
}
fn no_tail() -> Int {
  x = 1
}
fn annotated(c: Bool) -> Int {
  v: String = if c { "s" } else { 2 }
  1
}
fn never_branch(c: Bool) -> Int {
  if c { panic("x") } else { 1 }
}
"#));
}

#[test]
fn int_literals() {
    insta::assert_snapshot!(run(r#"
fn take64(n: Int64) -> Int64 { n }

fn f() -> Int {
  a = 1
  b: Int64 = 3_000_000_000
  c = take64(42)
  d: Int = 2147483647
  e: Int = 2147483648
  g: Int = 0xFFFF_FFFF
  h: Int64 = 0xFFFF_FFFF
  i: Int = 0b1010
  j: Float = 1
  k: String = 2
  a
}
"#));
}

#[test]
fn operators() {
    insta::assert_snapshot!(run(r#"
fn add(x: Int, y: Int) -> Int { x }

fn f(n: Int, big: Int64, r: Float, c: Bool) -> Bool {
  a = n + 1
  b = big * 2
  d = r / 2.0
  e = -n
  g = n % 3 == 0
  h = !c && n < 10 || r >= 1.0
  i = n |> add(1)
  j = 5 |> add(n)
  k = 1 + 2
  h
}
"#));
}

/// An integer literal takes the unsigned type its context requires, and its range is checked
/// against that type (`[lex.literal]`).
#[test]
fn unsigned_int_literals() {
    insta::assert_snapshot!(run(r#"
fn take(n: UInt) -> UInt { n }

fn f() -> UInt8 {
  a: UInt8 = 255
  b: UInt8 = 256
  c: UInt8 = 0xFF
  d: UInt = 0xFFFF_FFFF
  e: UInt = 4294967296
  g: UInt64 = 18446744073709551615
  h: UInt64 = 18446744073709551616
  i = take(42)
  j: List[UInt64] = [1, 2]
  k = 7
  a
}
"#));
}

/// Arithmetic and comparison on the unsigned types; unary minus on them is E3003, and there is no
/// implicit conversion (`[fn.operator]`).
#[test]
fn unsigned_operators() {
    insta::assert_snapshot!(run(r#"
fn f(a: UInt8, b: UInt, c: UInt64, n: Int) -> Bool {
  p = a + 1
  q = b * b - 3
  r = c / 2 % 7
  s = a < 3 && b >= 1 && c != 0
  t = 0 - b
  s
}

fn g(a: UInt8, b: UInt, c: UInt64, n: Int) -> UInt {
  p = -a
  q = -b
  r = -c
  s: UInt = -1
  t = b + n
  u = b + a
  b
}
"#));
}

/// Literal patterns of the unsigned types are compared as values, also beyond the range of Int64:
/// an arm that repeats a value in another spelling is redundant (`[fn.match]`). A negative pattern
/// is out of the range of an unsigned type (E3004, `[lex.literal]`).
#[test]
fn unsigned_literal_patterns() {
    insta::assert_snapshot!(run(r#"
fn name(c: UInt64) -> Int {
  c match {
    18446744073709551615 -> 0
    0xFFFF_FFFF_FFFF_FFFF -> 1
    _ -> 2
  }
}

fn level(a: UInt8) -> Int {
  a match {
    0xFF -> 0
    255 -> 1
    _ -> 2
  }
}

fn negative(b: UInt) -> Int {
  b match {
    -1 -> 0
    _ -> 1
  }
}
"#));
}

/// A type a module declares with the name of a Prelude unsigned type hides it
/// (`[lib.prelude]`).
#[test]
fn a_module_type_hides_a_prelude_unsigned_type() {
    insta::assert_snapshot!(run(r#"
type UInt(value: Int)

fn f(x: UInt) -> Int { x.value }

fn g() -> UInt64 { 1 }
"#));
}

#[test]
fn operator_errors() {
    insta::assert_snapshot!(run(r#"
fn f(n: Int, big: Int64, s: String, c: Bool) -> Int {
  a = n + big
  b = s + s
  d = n + 1.5
  e = -c
  g = !n
  h = c && 1
  i = n == "x"
  n
}
"#));
}

#[test]
fn lambdas() {
    insta::assert_snapshot!(run(r#"
type User(id: Int, name: String)

fn apply(f: fn(Int) -> Int, x: Int) -> Int { f(x) }
fn names(users: List[User], f: fn(User) -> String) -> List[String] { todo() }

fn f(users: List[User]) -> Int {
  inc = |x| x + 1
  typed = |x: Int| x * 2
  a = apply(|n| n * 3, 1)
  b = names(users, |u| u.name)
  c = inc(1)
  a
}
"#));
}

#[test]
fn lambda_errors() {
    insta::assert_snapshot!(run(r#"
fn apply(f: fn(Int) -> Int, x: Int) -> Int { f(x) }

fn f() -> Int {
  a = apply(|n| "s", 1)
  b = apply(|n, m| n, 1)
  c = apply(|n: String| 1, 1)
  g = |u| u.name
  1
}
"#));
}

#[test]
fn list_literals() {
    insta::assert_snapshot!(run(r#"
fn f(xs: List[Int]) -> List[Int] {
  a = [1, 2, 3]
  b = []
  c = [0, ..xs]
  d: List[Int64] = [1, 2]
  e = [[1], []]
  [1, "a"]
}
"#));
}

#[test]
fn fields() {
    insta::assert_snapshot!(run(r#"
type User(id: Int, name: String)
type Pair[A, B](first: A, second: B)
error NotFound(id: Int)
enum Shape {
  Circle(radius: Float)
}

fn f(u: User, p: Pair[Int, String], e: NotFound, s: Shape, n: Int) -> String {
  a = u.id
  b = p.second
  c = e.id
  d = u.nmae
  g = s.radius
  h = n.name
  u.name
}
"#));
}

#[test]
fn interpolation_and_assert() {
    insta::assert_snapshot!(run(r#"
fn f(n: Int, name: String) -> String {
  assert n > 0
  assert n
  "hello #{name}, #{n + 1}"
}
"#));
}

/// A guard of a match or escape arm (`[fn.match]`), the operand of `!` (`[fn.operator]`) and the
/// expression of assert (`[test.assert]`) are positions with the expected type Bool: another type
/// is E3001, and Never is accepted. The type of `!x` is Bool.
#[test]
fn bool_positions() {
    insta::assert_snapshot!(run(r#"
error Boom
error Bad(n: Int)

fn fy(n: Int) -> Int fails Bad { fail Bad(n:) }

fn match_guard_int(o: Option[Int]) -> Int {
  o match {
    Some(x) where x -> 1
    _ -> 0
  }
}

fn match_guard_never(o: Option[Int]) -> Int fails Boom {
  o match {
    Some(x) where todo() -> x
    Some(x) where fail Boom -> x
    _ -> 0
  }
}

fn escape_guard_int() -> Int fails Bad {
  fy(1) escape { Bad(n:) where n -> 0 }
}

fn escape_guard_never() -> Int fails Bad | Boom {
  fy(1) escape {
    Bad(n:) where todo() -> n
    Bad(n:) where fail Boom -> n
  }
}

fn not_int() -> Bool {
  a = !5
  a
}

fn not_never(c: Bool) -> Bool fails Boom {
  a = !c
  b = !todo()
  d = !(fail Boom)
  a && b && d
}

fn assert_int() {
  assert 7
}

fn assert_never() -> () fails Boom {
  assert todo()
  assert fail Boom
}
"#));
}

/// The expected type Bool of a guard, of the operand of `!` and of the expression of assert
/// reaches the branches of an if and the last expression of a block inside them (`[type.rules]`),
/// so the mismatch is reported there with `expected Bool`. Inferred first and compared with Bool
/// afterwards, the mismatch would be reported at the second branch of the if, which the first
/// branch made `expected Int`, or at the whole block.
#[test]
fn bool_positions_reach_inside() {
    insta::assert_snapshot!(run(r#"
error Bad(n: Int)

fn fy(n: Int) -> Int fails Bad { fail Bad(n:) }

fn match_guard(o: Option[Int], c: Bool) -> Int {
  o match {
    Some(x) where if c { 1 } else { True } -> x
    _ -> 0
  }
}

fn escape_guard() -> Int fails Bad {
  fy(1) escape {
    Bad(n:) where {
      m = n
      m
    } -> n
  }
}

fn not_branch(c: Bool) -> Bool {
  !if c { 2 } else { True }
}

fn assert_branch(c: Bool) {
  assert if c { 3 } else { True }
}
"#));
}

#[test]
fn record_update() {
    insta::assert_snapshot!(run(r#"
type User(id: Int, name: String)
type Pair[A, B](first: A, second: B)

fn f(u: User, p: Pair[Int, Bool]) -> Int {
  a = User(name: "b", ..u)
  b = Pair(first: "s", ..p)
  c = User(name: 1, ..u)
  d = User(nmae: "x", ..u)
  g = User(name: "x", ..p)
  1
}
"#));
}

#[test]
fn inferred_functions_are_generalized() {
    insta::assert_snapshot!(run(r#"
fn use_them() -> Int {
  a = wrap(1)
  b = wrap("s")
  c = empty(0)
  d: List[String] = empty(1)
  e = one()
  a_len()
}

fn wrap[A](x: A) { [x] }
fn untyped(x) { x }
fn empty(n: Int) { [] }
fn one() { 1 }
fn keep[A](x: A, n: Int) { (x, n) }
const LIMIT = 10
fn a_len() { LIMIT }
"#));
}

#[test]
fn recursion() {
    insta::assert_snapshot!(run(r#"
fn count(n: Int) {
  if n == 0 { 0 } else { count(n - 1) }
}

fn is_even(n: Int) {
  if n == 0 { True } else { is_odd(n - 1) }
}
fn is_odd(n: Int) {
  if n == 0 { False } else { is_even(n - 1) }
}

fn length[A](xs: List[A]) -> Int {
  xs match {
    [] -> 0
    [_, ..rest] -> 1 + length(rest)
  }
}
"#));
}

#[test]
fn recursion_is_monomorphic_without_annotation() {
    insta::assert_snapshot!(run(r#"
fn f(n: Int) {
  a = g(1)
  b = g(2)
  c = h(n)
  d = h("s")
  e = uses_k_twice(n)
  n
}
fn g[A](x: A) {
  f(1)
  x
}
fn h(x: Int) {
  f(x)
}
fn k(n: Int) {
  f(n)
  []
}
fn uses_k_twice(n: Int) {
  xs: List[Int] = k(1)
  ys: List[String] = k(2)
  f(n)
}
"#));
}

#[test]
fn exhaustiveness() {
    insta::assert_snapshot!(run(r#"
enum Shape {
  Circle(radius: Float)
  Rect(Float, Float)
  Empty
}

fn area(s: Shape) -> Float {
  s match {
    Circle(radius:) -> radius
    Rect(w, h) -> w * h
  }
}

fn guarded(o: Option[Int]) -> Int {
  o match {
    Some(x) where x > 0 -> x
    None -> 0
  }
}

fn nested(o: Option[Option[Bool]]) -> Int {
  o match {
    Some(Some(True)) -> 1
    None -> 0
  }
}

fn lists(xs: List[Int]) -> Int {
  xs match {
    [] -> 0
    [x] -> x
  }
}

fn bools(a: Bool, b: Bool) -> Int {
  (a, b) match {
    (True, _) -> 1
    (False, True) -> 2
    (False, False) -> 3
  }
}

fn literals(n: Int) -> String {
  n match {
    0 -> "zero"
    1 -> "one"
  }
}

fn named(u: Option[Shape]) -> Int {
  u match {
    Some(Circle(radius: _)) -> 1
    Some(Rect(..)) -> 2
    Some(Empty) -> 3
    None -> 4
  }
}
"#));
}

#[test]
fn unreachable_arms() {
    insta::assert_snapshot!(run(r#"
const MAX = 10

fn f(o: Option[Int], n: Int) -> Int {
  a = o match {
    _ -> 0
    Some(x) -> x
  }
  b = n match {
    MAX -> 1
    MAX -> 2
    _ -> 3
  }
  c = o match {
    Some(x) where x > 0 -> x
    Some(x) -> x
    None -> 0
  }
  a
}
"#));
}

#[test]
fn refutable_bindings() {
    insta::assert_snapshot!(run(r#"
type User(id: Int, name: String)

fn f(o: Option[Int], xs: List[Int], u: User, p: (Int, Bool)) -> Int {
  Some(x) = o
  [y, ..rest] = xs
  0 = x
  User(id:, ..) = u
  (n, True) = p
  (m, b) = p
  id
}
"#));
}

/// Patterns of lambda parameters must always match, as bindings do (E3108, spec 6.1). Their names
/// get types from the parameter.
#[test]
fn lambda_param_patterns() {
    insta::assert_snapshot!(run(r#"
type User(id: Int, name: String)

fn f(us: List[User], ps: List[(Int, Bool)], os: List[Option[Int]]) -> List[Int] {
  a = List.map(us, |User(id:, ..)| id)
  b = List.map(ps, |(n, _)| n)
  c = List.map(os, |Some(x)| x)
  d = List.map(ps, |(n, True)| n)
  e = List.fold(ps, from: 0, f: |acc, (n, _): (Int, Bool)| acc + n)
  List.flatten([a, b, c, d, [e]])
}
"#));
}

/// Patterns of parameters of fns of impls and handlers get the types the declaration gives, and
/// must always match (E3108, `[fn.decl]`, `[fn.block]`).
#[test]
fn impl_and_handler_param_patterns() {
    insta::assert_snapshot!(run(r#"
type User(id: Int, name: String)

trait Merge {
  fn merge(self, pair: (Int, Bool), user: User, extra: Option[Int]) -> Int
}

impl User: Merge {
  fn merge(self, (n, _), User(id:, ..), _) { n + id }
}

type Box(n: Int)

impl Box: Merge {
  fn merge(self, (n, True), u, Some(x)) { n + x }
}

effect Kv {
  fn insert(entry: (String, Int), m: Int) -> Int
  suspend fn get(key: String) -> Int
}

handler Store: Kv {
  fn insert((_, value), _) { value }
  suspend fn get(_, _) { () }
}

handler Partial: Kv {
  fn insert((_, 0), m) { m }
  fn get(_) { 1 }
}
"#));
}

/// A type written on a parameter of an fn of an impl or a handler must be the declared one
/// (E3001, `[trait.impl]`, `[effect.handler]`). `Self`, the type
/// parameters of the impl head and those of the handler can be written; omitted clauses of a
/// function type are inferred (`[type.fn]`).
#[test]
fn impl_and_handler_param_types() {
    insta::assert_snapshot!(run(r#"
type Pt(x: Int)

trait Same {
  fn same(self, other: Self, f: fn(Int) -> Int) -> Bool
}

impl Pt: Same {
  fn same(self, other: Self, f: fn(Int) -> Int) { self.x == f(other.x) }
}

type Wrap[A](value: A)

impl Wrap[A]: Same {
  fn same(self, other: Wrap[A], f) { True }
}

type Bad(x: Int)

impl Bad: Same {
  fn same(self, other: Pt, f: fn(Int) -> String) { True }
}

effect State[S] {
  fn set(next: S) -> ()
  suspend fn get() -> S
}

handler Memory[S](value: S): State[S] {
  init(value: S) { Self(value:) }
  fn set(next: S) { () }
  fn get() { self.value }
}

handler Exact: State[Int] {
  fn set(_: Int) { () }
  fn get() { 0 }
}

handler Wrong: State[Int] {
  fn set(next: String) { () }
  fn get() { 0 }
}
"#));
}

/// Consts whose values certainly evaluate each other are an error (E2113, spec 5.6). References
/// in a branch, on the right of `&&`, in a lambda, or through a function are left to the defect
/// at run time.
#[test]
fn const_cycles() {
    insta::assert_snapshot!(run(r#"
const A = B + 1
const B = {
  x = C
  x * A
}
const C = 1
const SELF = SELF
const P = (Q, 1)
const Q = [P]
const BRANCH = if True { OTHER } else { 0 }
const OTHER = BRANCH
const LAZY = False && LAZY2
const LAZY2 = LAZY
const LAMBDA = || LAMBDA2()
const LAMBDA2 = LAMBDA
const CALL = f()

fn f() -> Int { CALL }
"#));
}

/// A const in a pattern stands for its value in the exhaustiveness and redundancy checks when the
/// value is made only of literals, negated numeric literals, constructors, tuples, lists and other
/// such consts. Otherwise its arm counts like a guarded arm (spec 5.6, 6.5).
#[test]
fn const_patterns() {
    insta::assert_snapshot!(run(r#"
enum Shape {
  Circle(Int)
  Rect(w: Int, h: Int)
  Empty
}

const NOTHING = Empty
const ORIGIN = Circle(0)
const SQUARE = Rect(h: 1, w: 1)
const PAIR = (NOTHING, -1)
const MINUS_ONE = -1
const ALSO_MINUS_ONE = MINUS_ONE
const DIGITS = [1, 2]
const MORE = [0, ..DIGITS]
const COMPUTED = Circle(zero())
const LIMIT = zero() + 10

fn zero() -> Int { 0 }

fn known(s: Shape) -> Int {
  s match {
    NOTHING -> 0
    Circle(_) -> 1
    Rect(..) -> 2
  }
}

fn known_redundant(s: Shape) -> Int {
  s match {
    Circle(_) -> 1
    Rect(w: 1, h: 1) -> 2
    SQUARE -> 3
    ORIGIN -> 4
    _ -> 5
  }
}

fn tuples(p: (Shape, Int)) -> Int {
  p match {
    (Circle(_), _) -> 0
    (Rect(..), _) -> 1
    (Empty, 0) -> 2
    PAIR -> 3
    (Empty, _) -> 4
    (NOTHING, _) -> 5
  }
}

fn negatives(n: Int) -> Int {
  n match {
    MINUS_ONE -> 0
    ALSO_MINUS_ONE -> 1
    _ -> 2
  }
}

fn lists(xs: List[Int]) -> Int {
  xs match {
    MORE -> 0
    [0, 1, 2] -> 1
    _ -> 2
  }
}

fn computed_not_counted(s: Shape) -> Int {
  s match {
    COMPUTED -> 0
    Rect(..) -> 1
  }
}

fn computed_covers_nothing(s: Shape) -> Int {
  s match {
    COMPUTED -> 0
    Circle(_) -> 1
    Rect(..) -> 2
    Empty -> 3
  }
}

fn computed_redundant(n: Int) -> Int {
  n match {
    _ -> 0
    LIMIT -> 1
  }
}

fn computed_binding(s: Shape) -> Int {
  COMPUTED = s
  0
}
"#));
}

/// A local fn has the function type of its signature, can use the type parameters of the
/// enclosing fn, calls itself at the type being inferred, takes named arguments by its parameter
/// names, and is a function value when written without a call (`[fn.local]`, `[type.rules]`).
#[test]
fn local_fns() {
    insta::assert_snapshot!(run(r#"
pub fn range(from: Int, to: Int) -> List[Int] {
  fn onto(to: Int, acc: List[Int]) -> List[Int] {
    if to <= from { acc } else { onto(to - 1, [to - 1, ..acc]) }
  }
  onto(to, [])
}

fn first[A](xs: List[A], fallback: A) -> A {
  fn go(ys: List[A]) -> A {
    ys match {
      [y, ..] -> y
      [] -> fallback
    }
  }
  go(xs)
}

fn inferred(x: Int) {
  fn twice(n: Int) { n * 2 }
  twice(x)
}

fn named(x: Int) -> Int {
  fn sub(a: Int, b: Int) -> Int { a - b }
  sub(b: 1, a: x)
}

fn as_value() -> fn(Int) -> Int {
  fn inc(n: Int) -> Int { n + 1 }
  f = inc
  f
}
"#));
}

/// A local fn is not generalized: the unknown parts of its type are shared by every use
/// (`[fn.block]`).
#[test]
fn local_fn_not_generalized() {
    insta::assert_snapshot!(run(r#"
fn f() {
  fn empty(n: Int) { [] }
  a: List[Int] = empty(1)
  b: List[String] = empty(2)
}
"#));
}

/// The parameter types of a local fn are written (E3006). A wrong label and a wrong number of
/// arguments are reported with its name. A method call does not find a local fn
/// (`[fn.local]`).
#[test]
fn local_fn_errors() {
    insta::assert_snapshot!(run(r#"
fn f(x: Int) -> Int {
  fn go(n) -> Int { 1 }
  fn sub(a: Int, b: Int) -> Int { a - b }
  fn double(n: Int) -> Int { n * 2 }
  a = sub(c: 1, b: 2)
  b = sub(1)
  c = x.double()
  go(1)
}
"#));
}

/// A loop expression is a local fn called in place (`[fn.loop]`): its parameter types are
/// inference variables that the initial values and the calls in the body determine, the initial
/// values come before the body (a field access on a parameter needs no written type), the calls
/// take positional or named arguments, a pipe into the name is a call, the type of the loop is
/// its return type, and a type that nothing determines is given by the return type or by a
/// binding with a type before the loop.
#[test]
fn loop_exprs() {
    insta::assert_snapshot!(run(r#"
type Point(x: Int, y: Int)

pub fn range(from: Int, to: Int) -> List[Int] {
  loop onto(to:, acc: []) {
    if to <= from { acc } else { onto(to - 1, [to - 1, ..acc]) }
  }
}

fn sum_x(ps: List[Point]) -> Int {
  loop go(ps:, total: 0) {
    ps match {
      [] -> total
      [p, ..rest] -> go(total: total + p.x, ps: rest)
    }
  }
}

fn field_of_init(p: Point) -> Int {
  loop go(q: p, n: 3) {
    if n == 0 { q.x } else { go(Point(x: q.x + 1, y: q.y), n - 1) }
  }
}

fn piped(n: Int) -> Int {
  loop go(i: n) {
    if i <= 0 { i } else { i - 1 |> go }
  }
}

fn empty_head() -> Int {
  loop go() { 1 }
}

fn by_return_type() -> List[Point] {
  loop go(acc: [], n: 0) -> List[Point] {
    if n == 0 { acc } else { go(acc, n - 1) }
  }
}

fn by_binding() -> Int {
  empty: List[Point] = []
  loop go(acc: empty) {
    acc match {
      [p, ..] -> p.y
      [] -> 0
    }
  }
}

fn generic[A](xs: List[A]) -> Int {
  loop go(ys: xs, n: 0) {
    ys match {
      [] -> n
      [_, ..rest] -> go(rest, n + 1)
    }
  }
}
"#));
}

/// The initial values of a loop expression and the arguments of the calls to its name are checked
/// as arguments of a call to it (`[fn.loop]`, `[fn.args]`): a parameter written twice is an
/// argument given twice (E3104), a wrong type or label is reported with the loop's name, the
/// body is checked against a written return type, and a method call does not find the name.
#[test]
fn loop_errors() {
    insta::assert_snapshot!(run(r#"
fn twice() -> Int {
  loop go(a: 1, a: 2) { a }
}

fn mismatch(n: Int) -> Int {
  loop go(i: n) { if i > 0 { go("a") } else { i } }
}

fn label(n: Int) -> Int {
  loop go(i: n) { if i > 0 { go(j: 1) } else { i } }
}

fn count(n: Int) -> Int {
  loop go(i: n) { if i > 0 { go(1, 2) } else { i } }
}

fn ret(n: Int) -> Int {
  loop go(i: n) -> String { "a" }
}

fn method(n: Int) -> Int {
  loop go(i: n) { if i > 0 { i.go() } else { i } }
}
"#));
}

/// An annotated parameter of an anonymous function is unified against the expected function
/// type's parameter rather than coerced: `Never` is not accepted as another type there
/// (`[type.rules]`), and an undetermined type variable is bound to `Never` rather than left
/// unbound.
#[test]
fn lambda_param_never_annotation() {
    insta::assert_snapshot!(run(r#"
fn apply(f: fn(Int) -> String) -> String {
  f(42)
}

fn apply_gen[A](f: fn(A) -> String, x: A) -> String {
  f(x)
}

fn apply_never(f: fn(Never) -> String) -> () {
  ()
}

fn f() -> () {
  _ = apply(|n: Never| n)
  _ = apply_gen(|n: Never| n, 42)
  _ = apply_never(|n: Never| n)
  _ = apply_never(|n: Int| "")
  ()
}
"#));
}

/// `(Int,)`, `(1,)`, `(a,)` and the pattern `(a)` are E1103, and are read as tuples of one element
/// so that checking continues (`[data.tuple]`): `(1,)` has the type `(Int,)`, and the mismatch
/// between `(Int,)` and `(String,)` and the missing `(_,)` of a match are reported. The parser recovery of `|(self, _)| 0` and
/// `|(self, self)| 0` drops the elements that are not patterns, which leaves a tuple pattern with
/// one or no element.
#[test]
fn tuples_of_fewer_than_two_elements_after_syntax_errors() {
    insta::assert_snapshot!(render_bodies_recovering(
        r#"
fn ty(x: (Int,)) -> (Int,) {
  x
}

fn ty_mismatch(x: (Int,)) -> (String,) {
  x
}

fn expr() {
  (1,)
}

fn cover(x: (Int,)) {
  x match {
    (1,) -> ()
  }
}

fn arm(x: Int) -> Int {
  x match {
    (a) -> a
  }
}

fn lambda() {
  _ = |(a,)| a
}

fn binding() {
  (a,) = 1
}

fn recovered_one() {
  _ = |(self, _)| 0
}

fn recovered_none() {
  _ = |(self, self)| 0
}
"#
    ));
}

/// A fn takes named arguments also where it calls itself or a fn of the same group, whose types are
/// not inferred yet (`[fn.args]`): with and without a written return type.
#[test]
fn named_arguments_inside_a_group() {
    insta::assert_snapshot!(run(r#"
fn count(n: Int, acc: Int) -> Int {
  if n == 0 { acc } else { count(n - 1, acc: acc + 1) }
}

fn even(n: Int, yes: String, no: String) {
  if n == 0 { yes } else { odd(n - 1, no:, yes:) }
}

fn odd(n: Int, yes: String, no: String) {
  if n == 0 { no } else { even(no:, yes:, n: n - 1) }
}

fn wrong(n: Int, acc: Int) -> Int {
  if n == 0 { acc } else { wrong(n - 1, sum: acc) }
}
"#));
}

/// An impl of a type with error or effect set type parameters reads those parameters in its head
/// and body as sets (`[type.fn]`, `[trait.impl]`, issue #1132). Bounds written on set parameters
/// in an impl head are checked as on fns, and effect set constraints not already on the type's
/// declaration are rejected as not supported yet.
#[test]
fn impl_with_set_type_params() {
    insta::assert_snapshot!(run(r##"
error Timeout

effect Clock {
  suspend fn tick() -> ()
}

trait Describe {
  fn describe(self) -> String
}

trait Runner {
  fn with_fn[E2](self, f: fn() -> () fails E2) -> () fails E2
}

type Job[E](name: String, run: fn() -> () fails E)

impl Job[E]: Describe {
  fn describe(self) {
    f: fn() -> () fails E = self.run
    _ = f
    self.name
  }
}

impl Job[E]: Runner {
  fn with_fn(self, f) { f() }
}

type Server[A, E, R](meta: A, run: fn() -> () fails E uses { R })

impl Server[A: Show, E, R]: Show {
  fn show(self) {
    f: fn() -> () fails E uses { R } = self.run
    _ = f
    "#{self.meta}"
  }
}

type ImmServer[E, R: Immediate](run: fn() -> () fails E uses { R })

fn take_imm[E, R: Immediate](f: fn() -> () fails E uses { R }) -> () { _ = f }

impl ImmServer[E, R]: Describe {
  fn describe(self) {
    take_imm(self.run)
    "imm"
  }
}

type PureServer[E, R: Pure](run: fn() -> () fails E uses { R })

impl PureServer[E, R: Immediate]: Describe {
  fn describe(self) { "pure" }
}

fn call_generic[T: Describe](x: T) -> String { x.describe() }

fn use_impls() -> String fails Timeout {
  job = Job(name: "a", run: || fail Timeout)
  _ = job.describe()
  _ = call_generic(job)
  job.with_fn(|| fail Timeout)
  srv = Server(meta: 1, run: || {
    clock <- Clock
    clock.tick()
    fail Timeout
  })
  Show.show(srv)
}

trait Bad1 {
  fn bad1(self) -> ()
}

trait Bad2 {
  fn bad2(self) -> ()
}

trait Bad3 {
  fn bad3(self) -> ()
}

impl Job[E: Immediate]: Bad1 {
  fn bad1(self) { () }
}

impl Job[E: Capability]: Bad2 {
  fn bad2(self) { () }
}

impl Job[E: Show]: Bad3 {
  fn bad3(self) { () }
}

impl Server[A, E, R: Immediate]: Bad1 {
  fn bad1(self) { () }
}

impl Server[A, E, R: Show]: Bad2 {
  fn bad2(self) { () }
}

type Plain[A](value: A)

impl Plain[A: Immediate]: Bad1 {
  fn bad1(self) { () }
}
"##));
}

/// [data.type], [type.inference] Both occurrences of A are replaced. Only
/// the nested B constrains the result, even without a result annotation.
#[test]
fn update_changes_a_repeated_parameter() {
    insta::assert_snapshot!(run(r#"
type Batch[A, B](first: A, rest: List[A], meta: Option[B])

fn swap_out(b: Batch[Int, Bool]) {
  Batch(rest: ["b"], first: "a", ..b)
}
"#), @r"
    swap_out: fn(Batch[Int, Bool]) -> Batch[String, Bool]
      b: Batch[Int, Bool]
    ");
}

/// [type.inference] Each empty list introduces a fresh element type.
/// The 27th and 28th parameters must not wrap back to A and B.
#[test]
fn generalized_names_after_z() {
    let names =
        "A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z, T26, T27";
    let lists = names
        .split(", ")
        .map(|name| format!("List[{name}]"))
        .collect::<Vec<_>>();
    let items = ["[]"; 28].join(", ");
    let src = format!("fn empty() {{ ({items}) }}");
    assert_eq!(
        run(&src).trim(),
        format!("empty: ∀ {names}. fn() -> ({})", lists.join(", "))
    );
}

/// [fn.match] The 64-example limit applies to the missing constructors,
/// not to the size of the enum. Do not assume a particular display order.
#[test]
fn missing_variants_at_the_cutoff() {
    for count in [63, 64, 65] {
        let names: Vec<_> = (0..count).map(|i| format!("Case{i}")).collect();
        let src = format!(
            "enum Choice {{ Seen, {} }}\nfn test_choice(c: Choice) {{ c match {{ Seen -> 0 }} }}",
            names.join(", ")
        );
        let (program, module, diagnostics) = resolve_main(&src);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let types = check_program(&program);
        let mut local = types
            .diags
            .iter()
            .filter(|d| d.span.is_some_and(|s| s.module == module));
        let d = local.next().expect("E3102");
        assert!(local.next().is_none());
        let emela_types::DiagnosticKind::NonExhaustiveMatch { missing, .. } = &d.kind else {
            panic!("expected E3102, got {d:?}");
        };
        assert_eq!(missing.len(), count.min(64));
        let unique: std::collections::HashSet<_> = missing.iter().map(|s| s.as_str()).collect();
        assert_eq!(unique.len(), missing.len());
        assert!(unique.iter().all(|s| names.iter().any(|name| name == *s)));
    }
}
