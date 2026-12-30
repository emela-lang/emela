//! Type-checks the examples of the spec (emela-0.20-spec.md).
//!
//! Many spec examples are fragments (statements only, undefined names, alpha.2 syntax), so missing
//! definitions are filled in to make complete programs; filled-in parts are marked "補". Section
//! numbers are the spec's. The first half holds examples that must pass; the second half holds
//! code the text declares to be errors.

use crate::common;

use common::render_bodies;

// ---------------------------------------------------------------------------
// Examples that must pass

/// 2.4 Literals: hex and binary, Int64 decided by context, multiline strings and interpolation.
#[test]
fn spec_2_4_literals() {
    insta::assert_snapshot!(render_bodies(
        r#"
fn literals(id: Int) -> String {
  hex = 0xFF
  bin = 0b1010
  big: Int64 = 0xFFFF_FFFF
  million = 1_000_000
  ratio = 1.0e9
  query = """
    SELECT *
    FROM users
    WHERE id = #{id}
    """
  query
}
"#
    ));
}

/// 5.3 Types and update. Type arguments may change (`Pair[Int, Bool]` to `Pair[String, Bool]`).
#[test]
fn spec_5_3_types_and_update() {
    insta::assert_snapshot!(render_bodies(
        r#"
type User(id: Int, name: String)

type Pair[A, B](first: A, second: B)

type Todo(
  id:        Int,
  title:     String,
  completed: Bool,
)

fn update(user: User, todo: Todo, p: Pair[Int, Bool]) -> Pair[String, Bool] {
  renamed = User(name: "b", ..user)
  fixed   = Todo(title: "Buy milk", completed: True, ..todo)
  name = renamed.name
  Pair(first: "s", ..p)
}
"#
    ));
}

/// 5.4 enum: named, positional and empty variants.
#[test]
fn spec_5_4_enum() {
    insta::assert_snapshot!(render_bodies(
        r#"
enum Shape {
  Circle(radius: Float)     # 名前付き
  Rect(Float, Float)        # 位置引数
  Empty                     # 中身なし
}

fn shapes() -> List[Shape] {
  [Circle(1.0), Circle(radius: 2.0), Rect(1.0, 2.0), Empty]
}
"#
    ));
}

/// 5.4 enum: variants qualified by their enum (`Shape.Circle(radius: 1.0)`, `Shape.Empty`) have the
/// type of the enum, in expressions and patterns, and two enums of one module have variants with
/// the same name (`[data.enum]`).
#[test]
fn spec_5_4_variants_qualified_by_enum() {
    insta::assert_snapshot!(render_bodies(
        r#"
enum Shape {
  Circle(radius: Float)
  Rect(Float, Float)
  Empty
}

enum Mark {  # 補
  Empty
  Full
}

fn area(s: Shape) -> Float {
  s match {
    Shape.Circle(radius: r) -> r * r
    Shape.Rect(w, h) -> w * h
    Shape.Empty -> 0.0
  }
}

fn shapes() -> (List[Shape], Mark, Ordering) {
  ([Shape.Circle(radius: 1.0), Shape.Empty], Mark.Empty, Ordering.Less)
}
"#
    ));
}

/// 5.6 const. A const without a type is inferred from its value.
#[test]
fn spec_5_6_const() {
    insta::assert_snapshot!(render_bodies(
        r#"
type Config(port: Int)  # 補

const MAX_RETRY = 3
const DEFAULT_CONFIG = Config(port: 8080)

fn port() -> Int {
  DEFAULT_CONFIG.port + MAX_RETRY
}
"#
    ));
}

/// 6.1 Function declarations. `find` uses `use`, so it is left out until the effect stage.
#[test]
fn spec_6_1_functions() {
    insta::assert_snapshot!(render_bodies(
        r#"
fn add(x: Int, y: Int) -> Int {
  x + y
}

fn map[A, B](xs: List[A], f: fn(A) -> B) -> List[B] { List.map(xs, f) }

fn inc() -> fn(Int) -> Int {
  |x| x + 1
}
"#
    ));
}

/// 6.1 Anonymous functions (`[fn.decl]`): parameters between `|`, `||` without parameters,
/// patterns as parameters, a body that takes everything to its right, a call in parentheses, and a
/// parameter type whose error set is parenthesized. 6.3: a binding of an anonymous function.
/// 2.5: a line that starts with `||` is an anonymous function.
#[test]
fn spec_6_1_anonymous_functions() {
    insta::assert_snapshot!(render_bodies(
        r#"
error Timeout
error Refused
type Request(url: String, method: String)  # 補

fn fetch(n: Int) -> Int { n }  # 補

fn closures(xs: List[Int], pairs: List[(String, Int)], reqs: List[Request]) -> Int {
  ys = xs |> List.map(|x| x + 1)
  total = List.fold(ys, 0, |acc, x| acc + x)
  thunk = || fetch(1)
  keys = List.map(pairs, |(key, _)| key)
  first = |acc, _| acc
  urls = List.map(reqs, |Request(url:, ..)| url)
  sum = |(a, b): (Int, Int)| a + b
  run = |f: (fn() -> Int fails Timeout | Refused)| f()
  f = |x| x + 1
  n = (|x| x + 1)(2)
  m = List.map(ys, |x| x match {
    0 -> 1
    _ -> x
  })
  total + thunk() + sum((1, 2)) + f(n) + first(1, "a")
}

fn make(n: Int) -> fn() -> Int {
  m = n * 2
  || m
}
"#
    ));
}

/// 6.2 Parameters and labels: positional, named and mixed.
#[test]
fn spec_6_2_labels() {
    insta::assert_snapshot!(render_bodies(
        r#"
fn connect(host: String, port: Int) { () }

fn calls() {
  connect("localhost", 5432)
  connect("localhost", port: 5432)
  connect(host: "localhost", port: 5432)
}
"#
    ));
}

/// 6.3 Blocks and bindings: rebinding, tuple destructuring, type annotations. `Map.to_list` is not
/// in core, so it is replaced with `List.zip` (補).
#[test]
fn spec_6_3_bindings() {
    insta::assert_snapshot!(render_bodies(
        r#"
fn is_even(n: Int) -> Bool { n % 2 == 0 }  # 補

fn bindings(xs: List[Int], names: List[String]) -> Int {
  count = 0
  count = count + 1            # 同名での束縛し直し
  (evens, odds) = List.partition(xs, is_even)
  pairs: List[(String, Int)] = List.zip(names, xs)
  count
}
"#
    ));
}

/// 6.4 if. The body of an if without else may be `fail` (Never).
#[test]
fn spec_6_4_if() {
    insta::assert_snapshot!(render_bodies(
        r#"
error Invalid(input: String)  # 補

fn label(count: Int) -> String {
  label = if count > 0 { "あり" } else { "なし" }
  label
}

fn validate(input: String, valid: Bool) -> String fails Invalid {  # 補
  if !valid { fail Invalid(input:) }
  input
}
"#
    ));
}

/// 6.5 match and patterns: guarded arms and exhaustiveness.
#[test]
fn spec_6_5_match() {
    insta::assert_snapshot!(render_bodies(
        r#"
enum Shape {
  Circle(radius: Float)
  Rect(Float, Float)
  Empty
}

fn area(shape: Shape) -> Float {
  shape match {
    Circle(radius:) where radius > 0.0 -> 3.14 * radius * radius
    Circle(_)                          -> 0.0
    Rect(w, h)                         -> w * h
    Empty                              -> 0.0
  }
}
"#
    ));
}

/// 6.8 Repetition: a loop expression whose parameter types come from its initial values.
#[test]
fn spec_6_8_loop_expression() {
    insta::assert_snapshot!(render_bodies(
        r#"
pub fn range(from: Int, to: Int) -> List[Int] {
  loop onto(to:, acc: []) {
    if to <= from { acc } else { onto(to - 1, [to - 1, ..acc]) }
  }
}
"#
    ));
}

/// 6.7 Pipes. The named arguments of `List.fold(from: 0, f: add)` follow the pipe's left side.
/// 6.9 Local functions: `onto` captures `from` and calls itself.
#[test]
fn spec_6_9_local_functions() {
    insta::assert_snapshot!(render_bodies(
        r#"
pub fn range(from: Int, to: Int) -> List[Int] {
  ## Builds from the back, so `to - 1` cannot overflow.
  fn onto(to: Int, acc: List[Int]) -> List[Int] {
    if to <= from { acc } else { onto(to - 1, [to - 1, ..acc]) }
  }
  onto(to, [])
}
"#
    ));
}

#[test]
fn spec_6_7_pipe() {
    insta::assert_snapshot!(render_bodies(
        r#"
fn is_valid(n: Int) -> Bool { n >= 0 }  # 補
fn add(acc: Int, n: Int) -> Int { acc + n }  # 補

fn total(scores: List[Int]) -> Int {
  scores
    |> List.filter(is_valid)
    |> List.fold(from: 0, f: add)
}
"#
    ));
}

/// 9.2 Function types. The function `compose` returns is inferred to have the errors of f and g;
/// compose itself does not fail.
#[test]
fn spec_9_2_compose() {
    insta::assert_snapshot!(render_bodies(
        r##"
fn compose[A, B, C](f: fn(A) -> B, g: fn(B) -> C) -> fn(A) -> C {
  |x| g(f(x))
}

fn use_it() -> String {
  h = compose(|n: Int| n + 1, |n| "#{n}")
  h(1)
}
"##
    ));
}

/// 9.2 Functions with effects held in declarations make them explicit with type parameters
/// (`type Handler[E, R]`).
#[test]
fn spec_9_2_handler_type_params() {
    insta::assert_snapshot!(render_bodies(
        r#"
type Request(path: String)  # 補
type Response(body: String)  # 補
error NotFound  # 補

type Handler[E, R](run: fn(Request) -> Response fails E uses { R })

fn serve[E, R](h: Handler[E, R], req: Request) -> Response fails E uses { R } {  # 補
  h.run(req)
}

fn not_found() -> Handler[NotFound, Never] {  # 補．効果の集合の位置に型を書くと E3007
  Handler(run: |req| fail NotFound)
}
"#
    ));
}

/// 9.4 Never becomes the other type where branches merge. If one side of an if panics, the whole
/// has the other side's type.
#[test]
fn spec_9_4_never_joins() {
    insta::assert_snapshot!(render_bodies(
        r#"
fn pick(c: Bool, n: Int) -> Int {
  a = if c { n } else { panic("no") }
  b = c match {
    True -> todo()
    False -> n
  }
  a + b
}
"#
    ));
}

/// 7.1 An error declaration defines a type and constructor of the same name. Error values are
/// ordinary values.
#[test]
fn spec_7_1_error_values() {
    insta::assert_snapshot!(render_bodies(
        r#"
error NotFound(id: Int)
error Unauthorized

fn values() -> Int {  # 補
  e = NotFound(id: 1)
  es = [e, NotFound(id: 2)]
  u = Unauthorized
  e.id
}
"#
    ));
}

/// 7.2 fail and or_fail. A type parameter appearing both as a value and in fails is the type of a
/// single error.
#[test]
fn spec_7_2_fail_and_or_fail() {
    insta::assert_snapshot!(render_bodies(
        r#"
type User(id: Int, name: String)  # 補
error NotFound(id: Int)

fn or_fail[A, E](opt: Option[A], err: E) -> A fails E {
  opt match {
    Some(a) -> a
    None    -> fail err
  }
}

fn find(users: List[User], id: Int) {  # 補
  user = List.find(users, |u| u.id == id) |> or_fail(NotFound(id:))
  user
}

fn raise(id: Int) {  # 補
  fail NotFound(id:)
}
"#
    ));
}

/// 7.3 escape: recovering, catching only some, converting to another error, treating as a value.
#[test]
fn spec_7_3_escape() {
    insta::assert_snapshot!(render_bodies(
        r#"
type User(name: String)  # 補
type Data(n: Int)  # 補
error NotFound(id: Int)  # 補
error DbError(message: String)  # 補
error Unavailable(reason: String)  # 補

fn find_user(id: Int) -> User fails NotFound { fail NotFound(id:) }  # 補
fn guest_user() -> User { User(name: "guest") }  # 補
fn load(id: Int) -> Data fails NotFound | DbError { fail DbError(message: "down") }  # 補
fn default_data() -> Data { Data(n: 0) }  # 補

fn recover(id: Int) {
  user = find_user(id) escape {
    NotFound(_) -> guest_user()
  }
  user
}

fn partial(id: Int) {
  data = load(id) escape {
    NotFound(_) -> default_data()
  }
  data
}

fn convert(id: Int) {
  data = load(id) escape {
    DbError(message:) -> fail Unavailable(reason: message)
  }
  data
}

fn as_value(id: Int) {
  found = Some(find_user(id)) escape {
    NotFound(_) -> None
  }
  found
}
"#
    ));
}

/// 7.3 An arm `_`: falling back to a default, turning any error into a defect, and falling back on
/// any error of a function received as an argument. The calls have no errors.
#[test]
fn spec_7_3_escape_wildcard() {
    insta::assert_snapshot!(render_bodies(
        r#"
type Config(name: String)  # 補
error NotFound  # 補
error InvalidText  # 補

fn load_config(path: String) -> Config fails NotFound | InvalidText { fail NotFound }  # 補
fn default_config() -> Config { Config(name: "default") }  # 補

fn fallback(path: String) -> Config {  # 補
  config = load_config(path) escape {
    _ -> default_config()
  }
  config
}

fn bundled(path: String) -> Config {  # 補
  config = load_config(path) escape {
    _ -> panic("the bundled config must load")
  }
  config
}

fn or_else[A, E](f: fn() -> A fails E, default: A) -> A {
  f() escape { _ -> default }
}

fn callers(path: String) -> Config {  # 補
  or_else(|| load_config(path), default_config())
}
"#
    ));
}

/// 7.3 escape and set variables. Nothing is removed from a parameter function's invisible set
/// variable. Writing `fails Timeout | E` removes the first call's Timeout from the type too. The
/// set is decided at the caller.
#[test]
fn spec_7_3_escape_and_set_variables() {
    insta::assert_snapshot!(render_bodies(
        r#"
error Timeout(ms: Int)  # 補
error DbError  # 補

fn retry[A](f: fn() -> A) -> A {
  f() escape { Timeout(_) -> f() }
}

fn retry_exact[A, E](f: fn() -> A fails Timeout | E) -> A fails Timeout | E {
  f() escape { Timeout(_) -> f() }
}

fn flaky() -> Int fails Timeout | DbError { 1 }  # 補
fn steady() -> Int { 1 }  # 補

fn callers() {  # 補
  a = retry(flaky)
  b = retry_exact(flaky)
  c = retry_exact(steady)
  d = flaky() escape { Timeout(_) -> 0 }
  (a, b, c, d)
}
"#
    ));
}

/// 7.4 fails annotations. An omitted return type is inferred; `fails` is exactly that set. For a
/// function passed to a `fails Timeout | E` parameter, its errors other than Timeout become E.
#[test]
fn spec_7_4_annotations() {
    insta::assert_snapshot!(render_bodies(
        r#"
type User(name: String)  # 補
error NotFound  # 補
error DbError  # 補
error Timeout  # 補

fn inferred(n: Int) {
  if n > 0 { fail NotFound } else { fail DbError }
}

fn load(id: Int) -> User fails NotFound | DbError {
  inferred(id)
}

fn retry[A, E](f: fn() -> A fails Timeout | E) -> A fails Timeout | E { f() }

fn only_db() {  # 補
  retry(|| if True { fail Timeout } else { fail DbError })
}

fn no_timeout() {  # 補．Timeout を起こさない関数を渡してもよい
  retry(|| fail DbError)
}
"#
    ));
}

/// 13.3, 14.3 The E of test functions and `main` may be non-empty.
#[test]
fn spec_13_3_tests_and_main_may_fail() {
    insta::assert_snapshot!(render_bodies(
        r#"
error NotFound(id: Int)  # 補

fn greet(id: Int) -> String fails NotFound { fail NotFound(id:) }  # 補

@test
fn greet_fails_for_unknown_id() {
  result = Some(greet(999)) escape { NotFound(_) -> None }
  assert result == None
}

@test
fn greet_returns_user() {
  name = greet(1)
  assert name == "alice"
}

fn main() {
  greet(1)
}
"#
    ));
}

/// 12.7 Exported functions: parameters and return values of boundary types, E empty.
#[test]
fn spec_12_7_exports() {
    insta::assert_snapshot!(render_bodies(
        r#"
@export(c, "TIM2_IRQHandler")
pub fn on_tick() -> () {}  # 補: the body

@export(js, "default", "add")
pub fn add(a: Int, b: Int) -> Int { a + b }
"#
    ));
}

/// 2.3 `[lex.name]`, 5.3 `[data.type]` and 10.3 `[trait.call]`: method calls. `xs.map(f)` is
/// `List.map(xs, f)`, `user.f(...)` calls a function of the module of User, and a trait function
/// that takes `self` is `value.function()`.
#[test]
fn spec_method_calls() {
    insta::assert_snapshot!(render_bodies(
        r#"
type User(id: Int, name: String)
  derive Show

fn rename(user: User, name: String) -> User { User(name:, ..user) }  # 補

fn names(xs: List[User], f: fn(User) -> String) -> List[String] {  # 補
  xs.map(f)
}

fn shown(user: User) -> String {  # 補
  Show.show(user) == user.show()
  user.rename("b").name
}
"#
    ));
}

/// `[api.std.bytes]`: a const of Bytes written with `Bytes.hex`, and the functions of
/// `Std.Bytes` with their types, Eq and Ord.
#[test]
fn spec_api_std_bytes() {
    insta::assert_snapshot!(render_bodies(
        r#"
import Std.Bytes.{Bytes}

const PNG_SIGNATURE = Bytes.hex("89504e47")

fn round_trip() -> Option[String] {
  data = Bytes.append(PNG_SIGNATURE, Bytes.encode_utf8("hi"))
  size = Bytes.size(data)
  first = Bytes.get(data, 0)
  hex = Bytes.to_hex(data)
  parsed = Bytes.from_hex("not hex")
  listed = Bytes.from_list([0x89, 0x50])
  bytes = Bytes.to_list(Bytes.slice(data, 4, 6))
  joined = Bytes.concat([data, Bytes.empty()])
  same = data == PNG_SIGNATURE && data < joined && Bytes.is_empty(joined)
  Bytes.decode_utf8(Bytes.slice(data, 4, 6))
}
"#
    ));
}

/// `[api.std.array]`: the functions of `Std.Array` with their types, Eq, Ord and Show, as in the
/// examples of the proposal (`proposals/array.md` in emela-lang/spec), and `Array[A]` at the boundary
/// (`[ext.boundary]`).
#[test]
fn spec_api_std_array() {
    insta::assert_snapshot!(render_bodies(
        r##"
import Std.Array.{Array}

@external(js, "./host.mjs", "sum")
fn sum(xs: Array[Int]) -> Int

fn histogram(bytes: List[Int], counts: Array[Int]) -> Array[Int] {
  bytes match {
    [] -> counts
    [b, ..rest] -> {
      n = Array.get(counts, b) |> Option.or(0)
      histogram(rest, Array.set(counts, b, n + 1))
    }
  }
}

fn bump_twice(counts: Array[Int], b: Int) -> (Array[Int], Array[Int]) {
  (Array.set(counts, b, 1), counts)
}

fn basics() -> Option[Int] {
  a = Array.from_list([30, 10, 20])
  size = Array.size(a)
  first = Array.get(a, 1)
  b = Array.set(a, 0, 31)
  sorted = Array.sort(a)
  listed = Array.to_list(sorted)
  part = Array.slice(a, 1, 9)
  text = inspect(a)
  joined = Array.concat([a, Array.empty(), Array.append(a, b)])
  names = Array.map(a, |x| "#{x}")
  total = Array.fold(a, 0, |acc, x| acc + x)
  at = Array.find_index(names, |x| x == "10")
  by = Array.sort_by(Array.reverse(a), |x, y| Ord.compare(y, x))
  low = Array.lower_bound(sorted, 15)
  same = a == b && a < b && Array.is_empty(Array.repeat("x", 0))
  Array.binary_search(sorted, 20)
}
"##
    ));
}

/// `[api.std.process]`: the example of reading standard input, and the form of `main` in the
/// proposal (`proposals/std-process.md` in emela-lang/spec), with the arguments and `Process`.
#[test]
fn spec_api_std_process() {
    insta::assert_snapshot!(render_bodies(
        r##"
import Std.Console.{Console}
import Std.Process.{Args, Stdin, InvalidInput, Process, StdinFailure}

fn quote(prefix: String) -> () fails InvalidInput | StdinFailure uses { Console, Stdin } {
  stdin <- Stdin
  stdin.read_line() match {
    None -> ()
    Some(line) -> {
      console <- Console
      console.print_line("#{prefix}#{line}")
      quote(prefix)
    }
  }
}

fn main() {
  with Process() {
    args <- Args
    prefix = args.get(0) match {
      Some(p) -> p
      None    -> "> "
    }
    quote(prefix)
  }
}
"##
    ));
}

/// `[api.std.process]`: the example of Stdout, and the test of TestStdout and TestStderr in the
/// proposal (`proposals/stdout-stderr.md` in emela-lang/spec). The operations are Immediate, so `greet` is not a
/// suspend fn.
#[test]
fn spec_api_std_process_stdout() {
    insta::assert_snapshot!(render_bodies(
        r##"
import Std.Process.{Process, Stderr, StderrText, Stdout, StdoutText, TestStderr, TestStdout}
import Std.State.{State}

fn main() {
  with Process() {
    stdout <- Stdout
    stdout.print("Hello, ")
    stdout.print_line("alice!")
  }
}

fn greet(name: String) -> () uses { Stdout, Stderr } {
  stdout <- Stdout
  stdout.print_line("Hello, #{name}!")
  stderr <- Stderr
  stderr.print_line("greeted #{name}")
}

fn greets() -> Bool {
  with State(StdoutText(text: "")), State(StderrText(text: "")), TestStdout, TestStderr {
    greet("alice")
    out <- State[StdoutText]
    err <- State[StderrText]
    out.get().text == "Hello, alice!\n" && err.get().text == "greeted alice\n"
  }
}
"##
    ));
}

/// `[api.std.command]`: the example of the proposal (`proposals/std-command.md` in emela-lang/spec),
/// and the test of it with TestCommand.
#[test]
fn spec_api_std_command() {
    insta::assert_snapshot!(render_bodies(
        r##"
import Std.Bytes
import Std.Command.{
  Command,
  CommandFailure,
  CommandScript,
  OutputTooLarge,
  ProgramNotFound,
  SystemCommand,
  TestCommand,
  TooLarge,
  UnexpectedExit,
}
import Std.State.{State}

pub fn branch() -> String
  fails UnexpectedExit | ProgramNotFound | OutputTooLarge | CommandFailure
  uses { Command } {
  output = Command.run_success(Command.new("git", ["branch", "--show-current"]))
  output.stdout |> Bytes.decode_utf8 |> Option.or("") |> String.trim
}

fn main() {
  with SystemCommand { branch() }
}

fn tried() -> Int {
  with State(CommandScript(respond: |_, _| Some(TooLarge), received: [])), TestCommand {
    branch() escape { _ -> "" }
    script <- State[CommandScript]
    script.get().received.length()
  }
}
"##
    ));
}

/// `[effect.state]`, `[api.std.state]`: the built-in handler State with a name, without one, in a
/// layer and on the right of `by`.
#[test]
fn spec_effect_state() {
    insta::assert_snapshot!(render_bodies(
        r#"
import Std.State.{State}

fn count() -> Int uses { State[Int] } {
  st <- State[Int]
  st.update(|n| n + 1)
  st.get()
}

fn bump(c: use State[Int]) {
  c.update(|n| n + 1)
}

fn counts() -> (Int, Int) {
  with hits = State(0), misses = State(0) {
    bump(hits)
    bump(hits)
    bump(misses)
    (hits.get(), misses.get())
  }
}

layer Counters {
  State(initial: 0)
}

effect Hits of State[Int]

fn record() -> () uses { Hits } {
  hits <- Hits
  hits.update(|n| n + 1)
}

fn labelled() {
  with Hits by State(0) { record() }
}

fn main() {
  with State(0) {
    n = count()
  }
  with hits = State(0), misses = State(0) {
    bump(hits)
    last = (hits.get(), misses.get())
  }
  with Counters() {
    n = count()
  }
}
"#
    ));
}

/// `[effect.state]`, `[api.std.http]`, `[api.test-handlers]`: an item State without a name meets
/// the requirement of a test handler in the same with, which also determines its type argument.
#[test]
fn spec_api_test_handlers() {
    insta::assert_snapshot!(render_bodies(
        r#"
import Std.Clock.{Clock, TestClock}
import Std.Console.{Console, TestConsole}
import Std.Http.{Http, TestServer, TestHttp}
import Std.Http.Response
import Std.Instant.{Instant}
import Std.State.{State}

fn greet(id: Int) -> () uses { Console } {
  console <- Console
  console.print_line("Hello, #{id}!")
}

@test
fn greets() {
  with State([]), TestConsole {
    greet(1)
    lines <- State[List[String]]
    assert lines.get() == ["Hello, 1!"]
  }
}

@test
fn waits() {
  with State(Instant.from_unix_milliseconds(0)), TestClock {
    clock <- Clock
    clock.sleep(1000)
    time <- State[Instant]
    assert Instant.to_unix_milliseconds(time.get()) == 1000
  }
}

@test
fn fetches() {
  server = TestServer(respond: |req, n| Some(Response.new(200, "ok")), sent: [])
  with State(server), TestHttp {
    res = Http.get("https://example.com")
    assert res.body == "ok"
    after <- State[TestServer]
    assert List.length(after.get().sent) == 1
  }
}
"#
    ));
}

// ---------------------------------------------------------------------------
// Code the text declares to be errors

/// 2.4 An integer literal exceeding the range of its context's type. Not reinterpreted as two's
/// complement.
#[test]
fn spec_2_4_out_of_range() {
    insta::assert_snapshot!(render_bodies(
        r#"
fn f() -> Int {
  a: Int = 0xFFFF_FFFF
  b: Int64 = 0xFFFF_FFFF
  c: Float = 1
  a
}
"#
    ));
}

/// 5.3 In an update, carried-over fields with conflicting types, or a different type after `..`.
#[test]
fn spec_5_3_update_errors() {
    insta::assert_snapshot!(render_bodies(
        r#"
type User(id: Int, name: String)
type Pair[A, B](first: A, second: B)

fn f(u: User, p: Pair[Int, Bool]) -> Int {
  a: Pair[String, String] = Pair(first: "s", ..p)
  b = User(name: "b", ..p)
  c = User(nmae: "b", ..u)
  1
}
"#
    ));
}

/// 6.4 An if used as a value needs else. The body of an if without else is () or Never.
#[test]
fn spec_6_4_if_errors() {
    insta::assert_snapshot!(render_bodies(
        r#"
fn f(count: Int) -> Int {
  a = if count > 0 { 1 }
  b = if count { 1 } else { 2 }
  count
}
"#
    ));
}

/// 6.3, 6.5 Binding patterns must always succeed. match must be exhaustive. Redundant arms warn.
/// Omitting named fields without `..` is an error.
#[test]
fn spec_6_5_pattern_errors() {
    insta::assert_snapshot!(render_bodies(
        r#"
type User(id: Int, name: String)
enum Shape {
  Circle(radius: Float)
  Rect(Float, Float)
  Empty
}

fn f(shape: Shape, o: Option[Int], u: User) -> Float {
  Some(n) = o
  User(name:) = u
  shape match {
    Circle(radius:) where radius > 0.0 -> radius
    Rect(w, h) -> w
    _ -> 0.0
    Empty -> 1.0
  }
}
"#
    ));
}

/// 6.5 A pattern may put `-` before a number literal. The range is checked on the `-` and the
/// digits as one value, so the minimums of Int and Int64 can be written and anything below is
/// E3004. `-0.0` is the same value as `0.0`, also for redundancy.
#[test]
fn spec_6_5_negative_patterns() {
    insta::assert_snapshot!(render_bodies(
        r#"
const MINUS_ONE = -1

fn ints(n: Int) -> Int {
  n match {
    -2147483648 -> 0
    -2147483649 -> 1
    -0x8000_0000 -> 2
    -0x8000_0002 -> 3
    -0b1 -> 4
    -1 -> 5
    MINUS_ONE -> 6
    1 -> 7
    _ -> 8
  }
}

fn longs(n: Int64) -> Int {
  n match {
    -9223372036854775808 -> 0
    -9223372036854775809 -> 1
    -2147483649 -> 2
    _ -> 3
  }
}

fn floats(x: Float) -> Int {
  x match {
    0.0 -> 0
    -0.0 -> 1
    -1.5 -> 2
    -1.5 -> 3
    _ -> 4
  }
}

fn not_exhaustive(n: Int) -> Int {
  n match {
    -1 -> 0
    0 -> 1
  }
}

fn not_a_number(s: String) -> Int {
  s match {
    -1 -> 0
    _ -> 1
  }
}

fn binding(p: (Int, Int)) -> Int {
  (-1, x) = p
  x
}
"#
    ));
}

/// 6.6 Arithmetic operators apply only to Int, Int64 and Float, with both sides of the same type.
/// `+` cannot concatenate strings.
#[test]
fn spec_6_6_operator_errors() {
    insta::assert_snapshot!(render_bodies(
        r#"
fn f(n: Int, big: Int64, s: String) -> Int {
  a = n + big
  b = s + s
  c = n + 1.5
  d = !n
  n
}
"#
    ));
}

/// 9.4 Never stands for other types only at the top level; `List[Never]` and `List[Int]` do not
/// match.
#[test]
fn spec_9_4_list_never_is_not_list_int() {
    insta::assert_snapshot!(render_bodies(
        r#"
fn nothing() -> List[Never] { [] }

fn f() -> Int {
  xs: List[Int] = nothing()
  1
}
"#
    ));
}

/// 8.2 `use X` returns a capability value and puts X in R. Operations are called through the
/// capability value.
#[test]
fn spec_8_2_use() {
    insta::assert_snapshot!(render_bodies(
        r#"
error NotFound(id: Int)  # 補
type User(name: String)  # 補

effect Logger {  # 補
  fn info(msg: String) -> ()
}

effect Users {  # 補
  fn find(id: Int) -> Option[User]
}

effect Clock {  # 補
  fn sleep(ms: Int) -> ()
}

fn greet(id: Int) {
  log <- Logger
  users <- Users

  user = users.find(id) match {  # 補: Option.or_fail はまだ同梱していない
    Some(u) -> u
    None -> fail NotFound(id:)
  }
  log.info("hello #{user.name}")

  clock <- Clock
  clock.sleep(1000)
  user
}
"#
    ));
}

/// 8.2 An effect alias `x <- E` names E for the rest of the block. `x.op(...)` adds E to R; the
/// alias is not a value.
#[test]
fn spec_8_2_effect_alias() {
    insta::assert_snapshot!(render_bodies(
        r#"
error NotFound(id: Int)  # 補
type User(name: String)  # 補

effect Logger {  # 補
  fn info(msg: String) -> ()
}

effect Users {  # 補
  fn find(id: Int) -> Option[User]
}

fn greet(id: Int) {
  log <- Logger
  users <- Users

  user = users.find(id) |> Option.or_fail(NotFound(id:))
  log.info("hello #{user.name}")
  user
}
"#
    ));
}

/// 8.2 A capability value stays on its handler; an effect alias reaches the innermost handler at
/// the call.
#[test]
fn spec_8_2_effect_alias_and_capability_value() {
    insta::assert_snapshot!(render_bodies(
        r#"
effect Db {  # 補
  fn query(q: String) -> Int
  fn execute(q: String) -> ()
}

handler PrimaryDb: Db {  # 補
  fn query(q) { 1 }
  fn execute(q) { () }
}

handler ReplicaDb: Db {  # 補
  fn query(q) { 2 }
  fn execute(q) { () }
}

fn main() {  # 補
  with PrimaryDb {
    with primary = Db { # a fixed value (deprecated)
      with ReplicaDb {
        db <- Db
        db.query("...") # ReplicaDb
        primary.execute("...") # PrimaryDb
      }
    }
  }
}
"#
    ));
}

/// 8.2 To use a specific handler's capability, pass the capability of a named item.
/// 8.3 The capability of a named item keeps referring to its handler even when an inner `with`
/// overrides the same effect.
#[test]
fn spec_8_2_copy() {
    insta::assert_snapshot!(render_bodies(
        r#"
type Rows(n: Int)  # 補

effect Db {  # 補
  fn query(q: String) -> Rows
  fn execute(rows: Rows) -> ()
}

handler PrimaryDb: Db {  # 補
  fn query(q) { Rows(n: 0) }
  fn execute(rows) { () }
}

handler ReplicaDb: Db {  # 補
  fn query(q) { Rows(n: 1) }
  fn execute(rows) { () }
}

fn copy(from: use Db, to: use Db) {
  to.execute(from.query("..."))
}

fn main() {  # 補
  with primary = PrimaryDb {
    with replica = ReplicaDb {
      copy(replica, primary)
    }
  }
}
"#
    ));
}

/// 8.3 `with` removes the provided effects from the body's R; handlers can be listed with commas.
/// 8.4 A stateless handler implements every operation of the effect, without parameter types.
#[test]
fn spec_8_3_with() {
    insta::assert_snapshot!(render_bodies(
        r#"
effect Logger {  # 補
  fn info(msg: String) -> ()
}

effect Clock {  # 補
  fn now() -> Int
}

@external(js, "console.log")  # 補
fn console_log(msg: String) -> ()

handler ConsoleLogger: Logger {
  fn info(msg) { console_log(msg) }
}

handler FixedClock: Clock {  # 補
  fn now() { 0 }
}

fn greet(id: Int) {  # 補
  logger <- Logger
  logger.info("hello")
  clock <- Clock
  clock.now()
}

fn run() {  # 補．ConsoleLogger だけでは Clock が残る
  with ConsoleLogger { greet(1) }
  with ConsoleLogger, FixedClock { greet(1) }
}
"#
    ));
}

/// 8.3 The item list of a `with` in parentheses, one item per line with a trailing comma: the
/// items provide their effects as without the parentheses, and the named item provides nothing
/// by name.
#[test]
fn spec_8_3_with_parenthesized_items() {
    insta::assert_snapshot!(render_bodies(
        r##"
effect Users {  # 補
  fn find(id: Int) -> String
}

effect Kv {  # 補
  fn get(key: String) -> String
}

effect Logger {  # 補
  fn info(msg: String) -> ()
}

handler PostgresUsers(url: String): Users {  # 補
  init(url: String, pool_size: Int, timeout_ms: Int) { Self(url:) }
  fn find(id) { self.url }
}

handler WorkerKv(binding: String): Kv {  # 補
  init(binding: String) { Self(binding:) }
  fn get(key) { self.binding }
}

handler ConsoleLogger: Logger {  # 補
  fn info(msg) { () }
}

fn run_server() -> String uses { Users, Kv } {  # 補
  users <- Users
  kv <- Kv
  "#{users.find(1)} #{kv.get("k")}"
}

fn serve(db_url: String, kv: String) -> String {  # 補
  with (
    PostgresUsers(url: db_url, pool_size: 16, timeout_ms: 5000),
    WorkerKv(binding: kv),
    log = ConsoleLogger,
  ) {
    run_server()
  }
}

fn serve_and_log(db_url: String, kv: String) -> String {  # 補．名前つきの項目は名前で何も与えない
  with (
    PostgresUsers(url: db_url, pool_size: 16, timeout_ms: 5000),
    WorkerKv(binding: kv),
    log = ConsoleLogger,
  ) {
    log.info("start")
    logger <- Logger
    logger.info("start")
    run_server()
  }
}
"##
    ));
}

/// 8.3 `with` and invisible effect sets. `with` removes nothing from a parameter function's
/// invisible set. Writing `uses { Logger, R }` lets `with` remove Logger and passes as
/// `-> () uses { R }`.
#[test]
fn spec_8_3_with_and_set_variables() {
    insta::assert_snapshot!(render_bodies(
        r#"
effect Logger {  # 補
  fn info(msg: String) -> ()
}

effect Clock {  # 補
  fn now() -> Int
}

handler ConsoleLogger: Logger {  # 補
  fn info(msg) { () }
}

fn run_hidden(f: fn() -> ()) { with ConsoleLogger { f() } }  # 補．仕様の `run(f: fn() -> ())`

fn run[R](f: fn() -> () uses { Logger, R }) -> () uses { R } {
  with ConsoleLogger { f() }      # R は R だけ。Logger は消える
}

fn callers() {  # 補
  logger <- Logger
  a = run(|| {
    logger.info("x")
    clock <- Clock
    clock.now()
    ()
  })
  b = run_hidden(|| logger.info("y"))
}
"#
    ));
}

/// 8.1 suspend fn operations, 8.4 their implementations, 8.7
/// Async. SystemClock calls an `@external suspend fn`, so it depends on Async, and Async remains in the R
/// of `with SystemClock`. InstantClock, which does not wait, does not require Async.
#[test]
fn spec_8_4_suspend_and_async() {
    insta::assert_snapshot!(render_bodies(
        r#"
@external
type Instant  # 補

@external(js, "./clock.mjs", "epoch")  # 補
pure fn epoch() -> Instant

effect Clock {
  suspend fn sleep(ms: Int) -> ()
  fn now() -> Instant
}

@external(js, "setTimeout")  # 補
suspend fn set_timeout(ms: Int) -> ()

@external(js, "Date.now")  # 補
fn date_now() -> Instant

handler SystemClock: Clock {
  fn sleep(ms) { set_timeout(ms) }
  fn now() { date_now() }
}

handler InstantClock: Clock {  # 補
  fn sleep(ms) { () }
  fn now() { epoch() }
}

fn nap() {  # 補
  clock <- Clock
  clock.sleep(1000)
  clock.now()
}

fn real() { with SystemClock { nap() } }  # 補

fn instant() { with InstantClock { nap() } }  # 補
"#
    ));
}

/// 9.5 The bound `R: Immediate` on effects. 12.1 `@external suspend fn` requires Async.
#[test]
fn spec_9_5_immediate() {
    insta::assert_snapshot!(render_bodies(
        r#"
type Ref[A](value: A)  # 補

fn update[A, R: Immediate](
  ref: Ref[A],
  f: fn(A) -> A uses { R },
) -> () uses { R } {
  f(ref.value)  # 補
  ()
}

@external(js, "./http_ffi.mjs", "fetchText")
@external(wasm, "wasi:http/client", "fetch")
suspend fn fetch_text(url: String) -> String

fn bump(r: Ref[Int]) { update(r, |n| n + 1) }  # 補
"#
    ));
}

/// 9.5 The bound `R: Immediate` on a function of the program that takes a function.
#[test]
fn spec_9_5_immediate_twice() {
    insta::assert_snapshot!(render_bodies(
        r#"
fn twice[R: Immediate](f: fn() -> () uses { R }) -> () uses { R } {
  f()
  f()
}

fn callers() { twice(|| ()) }  # 補
"#
    ));
}

/// 9.2 `fn(A) -> B uses {}` accepts only functions without effects. Omitted, it accepts anything,
/// and the effects join the caller's R.
#[test]
fn spec_9_2_effect_free_parameter() {
    insta::assert_snapshot!(render_bodies(
        r#"
effect Logger {  # 補
  fn info(msg: String) -> ()
}

fn run_pure(f: fn() -> Int uses {}) -> Int { f() }  # 補
fn run_any(f: fn() -> Int) -> Int { f() }  # 補

fn callers() {  # 補
  logger <- Logger
  a = run_any(|| { logger.info("a")
  1 })
  b = run_pure(|| { logger.info("b")
  1 })
  (a, b)
}
"#
    ));
}

/// 7.4 `-> T` forces no errors, and `fails X` is exactly that set. Unhandled errors in the body are
/// E3201.
#[test]
fn spec_7_4_annotation_errors() {
    insta::assert_snapshot!(render_bodies(
        r#"
error NotFound  # 補
error DbError  # 補

fn find() -> Int fails NotFound { fail NotFound }  # 補

fn strict() -> Int {
  find()
}

fn wrong() -> Int fails DbError {
  find()
}

const VALUE: Int = find()  # 5.6 const の値は失敗できない
"#
    ));
}

/// 7.2 Only error values can be passed to `fail`. 7.3 `escape` arm patterns are error
/// constructors.
#[test]
fn spec_7_fail_and_escape_errors() {
    insta::assert_snapshot!(render_bodies(
        r#"
error NotFound  # 補

fn or_fail[A, E](opt: Option[A], err: E) -> A fails E {  # 補
  opt match {
    Some(a) -> a
    None -> fail err
  }
}

fn not_error() {
  fail 1
}

fn not_error_type() {
  or_fail(Some(1), "no")
}

fn flaky() -> Int fails NotFound { fail NotFound }  # 補

fn catch_variable() -> Int {
  flaky() escape { e -> 1 }
}

fn catch_all_guarded(c: Bool) -> Int {
  flaky() escape { _ where c -> 1 }
}
"#
    ));
}

/// 8.5 `[effect.layer]`: parameterized layers and handler member items in layers.
#[test]
fn spec_8_5_layer() {
    let out = render_bodies(
        r#"
effect Config {  # 補
  fn get(k: String) -> String
}
effect Logger {  # 補
  fn info(msg: String) -> ()
}
effect Clock {  # 補
  fn now() -> Int
}
effect Users {  # 補
  fn count() -> Int
}
effect Kv {  # 補
  fn read(k: String) -> String
}

handler EnvConfig: Config {  # 補
  fn get(k) { k }
}
handler ConsoleLogger: Logger {  # 補
  fn info(msg) { () }
}
handler SystemClock: Clock {  # 補
  fn now() { 0 }
}
handler PostgresUsers(url: String): Users {  # 補
  init(url: String) { Self(url:) }
  fn count() { 1 }
}
handler WorkerKv(binding: String): Kv {  # 補
  init(binding: String) { Self(binding:) }
  fn read(k) { self.binding }
}

fn read_db_url() -> String { "postgres://localhost/app" }  # 補
fn run_server() -> () uses { Config, Logger, Clock, Users, Kv } { () }  # 補

layer AppBase {
  EnvConfig
  ConsoleLogger
  SystemClock
}

layer AppLive(db_url: String, kv: String) {
  AppBase()
  PostgresUsers(url: db_url)
  WorkerKv(binding: kv)
}

fn main() {
  url = read_db_url()
  with AppLive(db_url: url, kv: "cache") { run_server() }
}
"#,
    );
    assert!(
        !out.contains("error") && !out.contains("Missing") && !out.contains("Mismatch"),
        "spec 8.5 example should type-check cleanly:\n{out}"
    );
}

/// 7.1: a field of an error cannot hold a capability (E4411, `[error.decl]`). A parameter of a
/// function type in the field does not count.
#[test]
fn spec_7_1_errors_hold_no_capability() {
    insta::assert_snapshot!(render_bodies(
        r#"
effect Counter {
  fn next() -> Int
}

error Bad(c: use Counter) # E4411

type Box(c: use Counter)

error Wrap(b: Box) # E4411: Box holds a capability

error Retry(f: fn(use Counter) -> Int)
"#
    ));
}

/// 8.6 A closure whose R contains the capability of a named item, as the value of the `with`
/// that made it, is E4405 (`[effect.escape]`). A closure used up inside the `with` is fine.
#[test]
fn spec_8_6_capabilities_must_not_leak() {
    insta::assert_snapshot!(render_bodies(
        r#"
effect Logger {  # 補
  fn info(msg: String) -> ()
}

handler ConsoleLogger: Logger {  # 補
  fn info(msg) { () }
}

fn make_greeter() {
  with log = ConsoleLogger {
    || log.info("hi") # E4405: the R of the closure contains log, which leaves the with
  }
}

fn used_up(names: List[String]) {  # 補
  with log = ConsoleLogger {
    List.map(names, |n| log.info(n))
  }
}
"#
    ));
}

/// 9.2 Only functions that cannot fail can be passed to a `fails {}` parameter (E3201).
#[test]
fn spec_9_2_pure_parameter() {
    insta::assert_snapshot!(render_bodies(
        r#"
error Timeout  # 補

fn run(f: fn() -> Int fails {}) -> Int { f() }

fn flaky() -> Int fails Timeout { fail Timeout }  # 補

fn ok() -> Int { run(|| 1) }
fn bad() -> Int { run(flaky) }
fn bad_lambda() -> Int { run(|| fail Timeout) }
"#
    ));
}

/// 8.11 `[effect.external]`: a private fn that calls an external function has External in R, and
/// the operation body of a handler of the module removes it.
#[test]
fn spec_8_11_external() {
    insta::assert_snapshot!(render_bodies(
        r##"
effect Log {  # 補
  fn info(msg: String) -> ()
}

@external(js, "./write.mjs", "hostWrite")
fn host_write(s: String) -> ()

fn tagged(tag: String, msg: String) { host_write("[#{tag}] #{msg}") } # R: { External }

pub handler FileLog: Log {
  fn info(msg) { tagged("info", msg) } # External is removed here
}
"##
    ));
}

/// `[effect.dyn-handler]`: the example, with the definitions that it uses (補). It has no
/// diagnostics.
#[test]
fn spec_dyn_handler() {
    let (program, _, diagnostics) = common::resolve_main(DYN_HANDLER_EXAMPLE);
    assert_eq!(diagnostics, []);
    let types = emela_types::check_program(&program);
    let found: Vec<_> = types.diags.iter().map(|d| &d.kind).collect();
    assert!(found.is_empty(), "{found:?}");
}

/// `[fn.block]`: the example of `scoped with` (Experimental `scoped-with`), in a fn (補). It has no
/// diagnostics.
#[test]
fn spec_scoped_with() {
    let (program, _, diagnostics) = common::resolve_main(
        "# experimental: scoped-with
import Std.State.{State}
fn example() -> Int {
  scoped with hits = State(0)
  hits.update(|n| n + 1)
  scoped with misses = State(hits.get() * 10)
  hits.get() + misses.get()
}
",
    );
    assert_eq!(diagnostics, []);
    let types = emela_types::check_program(&program);
    let found: Vec<_> = types.diags.iter().map(|d| &d.kind).collect();
    assert!(found.is_empty(), "{found:?}");
}

/// `[fn.args]`: the example of default values (Experimental `default-arguments`), with a body and
/// in a fn (補). It has no diagnostics.
#[test]
fn spec_default_arguments() {
    let (program, _, diagnostics) = common::resolve_main(
        r##"# experimental: default-arguments
fn connect(host: String, port: Int = 5432, tls: Bool = False) -> String { "#{host}:#{port}:#{tls}" }
fn example() -> (String, String) {
  (connect("localhost"), connect("localhost", tls: True))
}
"##,
    );
    assert_eq!(diagnostics, []);
    let types = emela_types::check_program(&program);
    let found: Vec<_> = types.diags.iter().map(|d| &d.kind).collect();
    assert!(found.is_empty(), "{found:?}");
}

const DYN_HANDLER_EXAMPLE: &str = r##"# experimental: dyn-handler
error IoError
error BindError
type Fd(n: Int)
effect Logger { fn info(msg: String) -> () }
effect ReadFile { fn read(max: Int) -> Int }
effect WriteFile { fn write(chunk: Int) -> () }
effect Server { fn accept() -> Int }
fn sys_open(path: String) -> Fd fails IoError { if path == "" { fail IoError } else { Fd(1) } }
fn sys_read(fd: Fd, max: Int) -> Int { fd.n + max }
fn sys_write(fd: Fd, chunk: Int) -> () { if fd.n > chunk { () } }
fn sys_close(fd: Fd) -> () fails IoError { if fd.n > 9 { fail IoError } }
fn sys_listen(port: Int) -> Fd fails BindError { if port > 0 { Fd(port) } else { fail BindError } }
fn sys_accept(srv: Fd) -> Int { srv.n }
fn sys_close_server(srv: Fd) -> () fails BindError { if srv.n > 9 { fail BindError } }

effect Files {
  suspend dyn handler Open(path: String) -> ReadFile + WriteFile fails IoError
}

handler SystemFiles: Files {
  dyn handler Open(path) {
    fd = sys_open(path)
    provide {
      fn read(max) { sys_read(fd, max) }
      fn write(chunk) { sys_write(fd, chunk) }
      release { sys_close(fd) escape { _ -> () } }
    }
  }
}

dyn handler NodeServer(port: Int) -> Server fails BindError {
  srv = sys_listen(port)
  provide {
    fn accept() { sys_accept(srv) }
    release { sys_close_server(srv) escape { _ -> () } }
  }
}

dyn handler LoggedFiles() -> Files {
  with log = Logger {
    provide {
      dyn handler Open(path) {
        log.info("open #{path}")
        fd = sys_open(path)
        provide {
          fn read(max) { sys_read(fd, max) }
          fn write(chunk) { sys_write(fd, chunk) }
          release { sys_close(fd) escape { _ -> () } }
        }
      }
    }
  }
}
"##;

/// 12.3 `[ext.host-type]`: a resource of the host is bound to a capability by a capability-bound
/// type that wraps the host type. The handler that implements the effect makes the values.
#[test]
fn spec_12_3_wrapped_host_type() {
    insta::assert_snapshot!(render_bodies(
        r#"
effect Files {
  fn open(path: String) -> Handle
  fn read(h: Handle) -> String
}

@external
type RawHandle

pub opaque type Handle(raw: RawHandle) uses Files

@external(js, "./files.mjs", "open")
fn open_handle(path: String) -> RawHandle

@external(js, "./files.mjs", "read")
fn read_handle(h: RawHandle) -> String

handler HostFiles: Files {
  fn open(path) { Handle(open_handle(path)) }

  fn read(h) { read_handle(h.raw) }
}

fn first_line() -> String {
  with files = HostFiles {
    h = files.open("a")
    files.read(h)
  }
}
"#
    ));
}
