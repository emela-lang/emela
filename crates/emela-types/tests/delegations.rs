//! Snapshot tests for fns of impls and handlers written `fn name by e` (`[trait.impl]`,
//! `[effect.handler]`): the form of the call that e decides, `self` in e, and the checks of the
//! types, the errors and the effects.

use crate::common;

use common::render_bodies;

/// The examples of `[trait.impl]` and `[effect.handler]`: a function value, a method reference and
/// an operation of a capability.
#[test]
fn spec_examples() {
    insta::assert_snapshot!(render_bodies(
        r##"
type MyFloat(value: Float) derive Eq

fn compare_my_float(a: MyFloat, b: MyFloat) -> Ordering {
  if a.value < b.value { Less } else if a.value == b.value { Equal } else { Greater }
}

impl MyFloat: Ord {
  fn compare by compare_my_float
}

trait Service {
  fn query(self, id: Int) -> String
}

type Inner(name: String)

fn query(inner: Inner, id: Int) -> String { "#{inner.name}#{id}" }

type Wrapper(inner: Inner)

impl Wrapper: Service {
  fn query by self.inner.query
}

effect Logger {
  fn info(message: String) -> ()
}

effect Repo {
  fn query(sql: String) -> Int
  fn get(id: Int) -> String
}

effect Tcp {
  suspend fn read(max: Int) -> String
  suspend fn write(data: String) -> ()
}

@external(js, "console.log")
pure fn console_log(message: String) -> ()

handler ConsoleLogger: Logger {
  fn info by console_log
}

handler LoggingRepo(inner: use Repo): Repo {
  init(inner: use Repo) { Self(inner: inner) }

  fn query by self.inner.query

  fn get(id) {
    log <- Logger
    log.info("get #{id}")
    self.inner.get(id)
  }
}

handler LoggingTcp(inner: use Tcp): Tcp {
  init(inner: use Tcp) { Self(inner: inner) }

  fn read by self.inner.read
  fn write by self.inner.write
}
"##
    ));
}

/// A method reference finds the function of the module of the type or of a visible trait, at the
/// type of the receiver. A field of function type is a function value. The type parameters are
/// those of the trait function, of the impl and of the handler.
#[test]
fn forms_and_generics() {
    insta::assert_snapshot!(render_bodies(
        r##"
trait Convert {
  fn convert[B](self, seed: B, f: fn(Int, B) -> B) -> B
}

trait Make {
  fn make(n: Int) -> Self
}

type Leaf(n: Int)

fn convert_leaf[B](leaf: Leaf, seed: B, f: fn(Int, B) -> B) -> B { f(leaf.n, seed) }

impl Leaf: Convert {
  fn convert by convert_leaf
}

impl Leaf: Make {
  fn make by Leaf
}

type Node(leaf: Leaf)

impl Node: Convert {
  fn convert by self.leaf.convert
}

type Box[A](list: List[A])

impl Box[A: Eq]: Eq {
  fn eq by |a, b| a.list == b.list
}

effect Store[K, V] {
  fn get(key: K) -> Option[V]
  fn size(of: K) -> Int
}

handler Through[K, V](inner: use Store[K, V], size: fn(K) -> Int): Store[K, V] {
  init(inner: use Store[K, V], size: fn(K) -> Int) { Self(inner:, size:) }

  fn get by self.inner.get
  fn size by self.size
}
"##
    ));
}

/// In an impl, `self` can be used only inside the receiver of a method reference, and only when the
/// trait function takes `self` (E2108). Each use is reported.
#[test]
fn self_in_an_impl() {
    insta::assert_snapshot!(render_bodies(
        r##"
type Wrapper(n: Int, callback: fn(Wrapper, Int) -> Int)

trait Service {
  fn field(self, other: Int) -> Int
  fn closure(self, other: Int) -> Int
  fn param(self, other: Int) -> Int
  fn called(self, other: Int) -> Int
  fn value(self) -> Int
  fn without(n: Int) -> String
}

fn bound(w: Wrapper) -> fn(Wrapper, Int) -> Int { w.callback }

impl Wrapper: Service {
  fn field by self.callback
  fn closure by |w, other| self.n + w.n + other
  fn param by |self, other| other
  fn called by bound(self)
  fn value by self
  fn without by self.n.show
}
"##
    ));
}

/// Without a call, `x.f` that finds a function is E3106 outside the right of `by`, also where it is
/// part of e.
#[test]
fn method_reference_outside_by() {
    insta::assert_snapshot!(render_bodies(
        r##"
type Inner(n: Int)

fn plus(inner: Inner, m: Int) -> Int { inner.n + m }

type Wrapper(inner: Inner)

trait Service {
  fn plus(self, m: Int) -> Int
  fn minus(self, m: Int) -> Int
}

fn same[A](x: A) -> A { x }

impl Wrapper: Service {
  fn plus by same(Inner(1).plus)
  fn minus by self.inner.minus
}

fn outside(inner: Inner) {
  f = inner.plus
  f
}
"##
    ));
}

/// A method reference that finds functions of two traits is E3110, as the call is.
#[test]
fn ambiguous_method_reference() {
    insta::assert_snapshot!(render_bodies(
        r##"
trait Left {
  fn run(self) -> Int
}

trait Right {
  fn run(self) -> Int
}

type Inner(n: Int)

impl Inner: Left {
  fn run(self) { 1 }
}

impl Inner: Right {
  fn run(self) { 2 }
}

type Wrapper(inner: Inner)

impl Wrapper: Left {
  fn run by self.inner.run
}
"##
    ));
}

/// A method reference and an operation are checked as the call: E3101 for the number of arguments
/// and E3001 for their types and the result. A function value is checked against the function type of
/// the declaration: E3001 for the number of parameters too, also with none.
#[test]
fn mismatches() {
    insta::assert_snapshot!(render_bodies(
        r##"
type Inner(n: Int) derive Eq

fn plus(inner: Inner, m: Int) -> Int { inner.n + m }

impl Inner: Ord {
  fn compare(self, other) { Ord.compare(self.n, other.n) }
}

type Wrapper(inner: Inner) derive Eq

fn first(w: Wrapper) -> Int { w.inner.n }

trait Service {
  fn many(self, a: Int, b: Int) -> Int
  fn text(self, a: String) -> Int
  fn result(self, a: Int) -> String
  fn count(self, a: Int) -> Int
  fn none(self) -> Int
  fn number(self) -> Int
}

impl Wrapper: Service {
  fn many by self.inner.plus
  fn text by self.inner.plus
  fn result by self.inner.plus
  fn count by first
  fn none by || 1
  fn number by 1
}

impl Wrapper: Ord {
  fn compare by self.inner.compare
}

effect Repo {
  fn one(a: Int) -> Int
  fn two(a: Int, b: Int) -> Int
  fn text(a: String) -> Int
  fn result(a: Int) -> String
  fn value(a: Int) -> Int
}

handler Through(inner: use Repo): Repo {
  init(inner: use Repo) { Self(inner:) }

  fn one by self.inner.two
  fn two by self.inner.one
  fn text by self.inner.one
  fn result by self.inner.one
  fn value by |a, b| a + b
}
"##
    ));
}

/// The E and the R of the call and of the evaluation of e are those of the fn. In an impl both must
/// be within the declaration (`[trait.effects]`). In a handler E must be (E3201), and R becomes a
/// requirement of the handler. An operation of a capability in a field adds nothing to it.
#[test]
fn errors_and_effects() {
    insta::assert_snapshot!(render_bodies(
        r##"
error Small

error Big

effect Log {
  fn info(message: String) -> ()
}

fn risky(n: Int) -> Int fails Big { if n > 9 { fail Big } else { n } }

fn logged(n: Int) -> Int uses { Log } {
  log <- Log
  log.info("logged")
  n
}

fn chosen() -> fn(Int) -> Int uses { Log } {
  log <- Log
  log.info("chosen")
  |n| n
}

type Holder(n: Int)

fn risky_of(h: Holder, n: Int) -> Int fails Big { risky(n + h.n) }

fn logged_of(h: Holder, n: Int) -> Int uses { Log } { logged(n + h.n) }

trait Closed {
  fn raises(self, n: Int) -> Int
  fn uses_log(self, n: Int) -> Int
  fn contained(self, n: Int) -> Int fails Small | Big uses { Log }
}

impl Holder: Closed {
  fn raises by self.risky_of
  fn uses_log by logged_of
  fn contained by risky_of
}

effect Ops {
  fn raises(n: Int) -> Int fails Small
  fn declared(n: Int) -> Int fails Small | Big
  fn logs(n: Int) -> Int
  fn evaluated(n: Int) -> Int
}

handler Open: Ops {
  fn raises by risky
  fn declared by risky
  fn logs by logged
  fn evaluated by chosen()
}

handler Through(inner: use Ops): Ops {
  init(inner: use Ops) { Self(inner:) }

  fn raises by self.inner.raises
  fn declared by self.inner.raises
  fn logs by self.inner.logs
  fn evaluated by self.inner.declared
}

fn open(ops: use Ops) {
  with Open { () }
}

fn through(ops: use Ops) {
  with Through(ops) { () }
}
"##
    ));
}

/// An fn operation cannot delegate to what may suspend (E4303). A `suspend fn` operation can, and is
/// written with `fn`: `suspend fn name by e` is E4017.
#[test]
fn suspending_delegations() {
    insta::assert_snapshot!(render_bodies(
        r##"
@external(js, "./clock.mjs", "sleep")
suspend fn sleep_ms(ms: Int) -> ()

effect Clock {
  suspend fn sleep(ms: Int) -> ()
  suspend fn rest(ms: Int) -> ()
  fn note(ms: Int) -> ()
}

effect Plain {
  fn sleep(ms: Int) -> ()
  fn external(ms: Int) -> ()
  fn note(ms: Int) -> ()
}

handler JsClock(inner: use Clock): Clock {
  init(inner: use Clock) { Self(inner:) }

  fn sleep by sleep_ms
  suspend fn rest by self.inner.rest
  fn note by self.inner.note
}

handler Blocking(inner: use Clock): Plain {
  init(inner: use Clock) { Self(inner:) }

  fn sleep by self.inner.sleep
  fn external by sleep_ms
  fn note by self.inner.note
}
"##
    ));
}

/// In a handler, `self` is its capability, and in an inner handler the inner handler. A method
/// reference passes every parameter of the operation.
#[test]
fn self_in_a_handler() {
    insta::assert_snapshot!(render_bodies(
        r##"
type Steps(size: Int)

fn after(steps: Steps, n: Int) -> Int { steps.size + n }

effect Repo {
  fn next(n: Int) -> Int
  handler Cursor(from: Int): Rows
}

effect Rows {
  fn next(n: Int) -> Int
  fn outer(n: Int) -> Int
}

handler Memory(steps: Steps): Repo {
  init(steps: Steps) { Self(steps:) }

  fn next by self.steps.after

  handler Cursor(from: Int, own: Steps): Rows {
    init(from: Int) { Self(from:, own: Steps(from)) }

    fn next by self.own.after
    fn outer by self.steps.after
  }
}
"##
    ));
}
