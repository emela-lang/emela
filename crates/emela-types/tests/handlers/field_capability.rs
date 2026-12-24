//! The capabilities in the fields of a handler are requirements of the handler (`[effect.use]`,
//! `[effect.handler]`, `[type.rules]`).
//!
//! The output shows each fn's type and its local variables' types, then the diagnostics.

use crate::common;

use common::render_bodies;

const COMMON: &str = r#"
effect Counter {
  fn next() -> Int
}

effect Counters {
  handler Open(start: Int): Counter
}

effect Slow {
  suspend fn wait() -> Int
}

effect Probe {
  fn get() -> Int
}

handler Fixed: Counter + Slow {
  fn next() { 1 }
  suspend fn wait(resume) { resume(1) }
}

handler Holder(c: use Counter): Probe {
  init(c: use Counter) { Self(c:) }
  fn get() { self.c.next() }
}

handler Waiter(s: use Slow): Slow {
  init(s: use Slow) { Self(s:) }
  suspend fn wait(resume) { resume(self.s.wait()) }
}

fn on_click[R: Immediate](f: fn() -> Int uses { R }) -> Int uses { R } { f() }
"#;

fn run(src: &str) -> String {
    render_bodies(&format!("{COMMON}{src}"))
}

/// The R of a with that opens a handler contains the capabilities given to its init for the
/// fields: whether or not an operation of the field is called (`Idle`), through a value of a
/// capability-bound type, for each of several fields, and on the right of `by`. Outside the with
/// that made the capability, R does not have it (`removed`).
#[test]
fn capabilities_given_to_fields() {
    insta::assert_snapshot!(run(r#"
handler Idle(c: use Counter): Probe {
  init(c: use Counter) { Self(c:) }
  fn get() { 0 }
}

handler Two(c: use Counter, s: use Slow): Probe {
  init(s: use Slow, c: use Counter) { Self(c:, s:) }
  fn get() { 0 }
}

type Id(n: Int) uses Pool

effect Pool {
  fn make() -> Id
}

handler Held(id: Id): Probe {
  init(id: Id) { Self(id:) }
  fn get() { 0 }
}

type Pair(a: use Counter, b: use Counter)

handler Record(p: Pair): Probe {
  init(p: Pair) { Self(p:) }
  fn get() { self.p.a.next() }
}

handler Dropped(n: Int): Probe {
  init(c: use Counter) { Self(n: 0) }
  fn get() { self.n }
}

effect Label of Probe

fn holder(c: use Counter) { || with Holder(c:) { 0 } }

fn idle(c: use Counter) { with Idle(c:) { 0 } }

fn two(c: use Counter, s: use Slow) { with t = Two(c:, s:) { t.get() } }

fn held(id: Id) { with Held(id:) { 0 } }

fn record(a: use Counter, b: use Counter) { with Record(p: Pair(a:, b:)) { 0 } }

fn dropped(c: use Counter) { with Dropped(c:) { 0 } }

fn labelled(c: use Counter) {
  with Label by Holder(c:) {
    l <- Label
    l.get()
  }
}

fn removed() {
  with c = Fixed {
    f = || with Holder(c:) { 0 }
    f()
  }
}
"#));
}

/// A field whose declared type has a type parameter counts by its type at the item, as a captured
/// value does. A type parameter that is in no field adds nothing (`Sized`).
#[test]
fn fields_of_type_parameters() {
    insta::assert_snapshot!(run(r#"
effect Cell[A] {
  fn read() -> A
}

handler Keep[A](v: A): Cell[A] {
  init(v: A) { Self(v:) }
  fn read() { self.v }
}

handler Many[A](vs: List[A], first: A): Cell[A] {
  init(v: A) { Self(vs: [v], first: v) }
  fn read() { self.first }
}

effect Size[A] {
  fn size(of: A) -> Int
}

handler Sized[A](n: Int): Size[A] {
  init(v: A) { Self(n: 1) }
  fn size(of) { self.n }
}

fn keep(c: use Counter) { with k = Keep(v: c) { 0 } }

fn many(c: use Counter) { with k = Many(v: c) { 0 } }

fn plain() { with k = Keep(v: 1) { k.read() } }

fn sized(c: use Counter) { with k = Sized(v: c) { 0 } }

fn removed() {
  with c = Fixed {
    f = || with k = Keep(v: c) { k.read().next() }
    f()
  }
}
"#));
}

/// A handler member that the init of the handler itself opens is not a requirement through the
/// field; what opening it requires is (`{ E }` or `{ c }`).
#[test]
fn members_opened_by_the_init() {
    insta::assert_snapshot!(run(r#"
handler ByName(c: use Counter): Probe {
  init { Self(c: Counters.Open(1)) }
  fn get() { self.c.next() }
}

handler ByCapability(c: use Counter): Probe {
  init(cs: use Counters) { Self(c: cs.Open(1)) }
  fn get() { self.c.next() }
}

handler Either(c: use Counter): Probe {
  init(c: use Counter, own: Bool) { Self(c: if own { c } else { Counters.Open(1) }) }
  fn get() { self.c.next() }
}

fn by_name() { with ByName { 0 } }

fn by_capability(cs: use Counters) { with ByCapability(cs:) { 0 } }

fn either(c: use Counter) { with Either(c:, own: True) { 0 } }
"#));
}

/// A capability in a field comes from outside the with: an item of the same with that provides
/// its effect by name does not provide it, and the order of the items does not change (no
/// E4101). An item that a later one overrides is not initialized and requires nothing. The
/// handlers of a layer require the capabilities that the arguments of the layer give.
#[test]
fn items_of_the_same_with() {
    insta::assert_snapshot!(run(r#"
handler FromProbe: Counter {
  fn next() {
    p <- Probe
    p.get()
  }
}

handler Plain: Probe {
  fn get() { 0 }
}

layer App(c: use Counter) {
  Holder(c:)
}

fn same_with() -> Int uses { Counter } {
  with Holder(c: use Counter), FromProbe {
    c <- Counter
    c.next()
  }
}

fn overridden(c: use Counter) { with Holder(c:), Plain { 0 } }

fn layered(c: use Counter) { with App(c:) { 0 } }
"#));
}

/// The body of an fn operation must not suspend (E4303). A capability of a field is in the R of
/// a with that opens a handler with it, and in the R of a fn it is passed to, so both count as
/// its effect, also after resume (E4305); so does a second field after one whose effect is
/// Immediate. With only Immediate
/// effects in R, the body may call an operation that is a suspend fn (`OnlyImmediate`).
#[test]
fn operation_bodies_that_suspend() {
    insta::assert_snapshot!(run(r#"
fn waits(s: use Slow) -> Int { s.wait() }

fn waits_inside(s: use Slow) -> Int { with w = Waiter(s:) { w.wait() } }

handler Opens(s: use Slow): Probe {
  init(s: use Slow) { Self(s:) }
  fn get() {
    with Waiter(s: self.s) {
      s <- Slow
      s.wait()
    }
  }
}

handler Passes(s: use Slow): Probe {
  init(s: use Slow) { Self(s:) }
  fn get() { waits(self.s) + waits_inside(self.s) }
}

handler AfterResume(s: use Slow): Slow {
  init(s: use Slow) { Self(s:) }
  suspend fn wait(resume) {
    resume(1)
    _ = waits(self.s)
  }
}

handler Second(c: use Counter, s: use Slow): Probe {
  init(c: use Counter, s: use Slow) { Self(c:, s:) }
  fn get() {
    n = self.c.next()
    n + self.s.wait()
  }
}

handler SeveralEffects(x: use Counter + Slow): Probe {
  init(x: use Counter + Slow) { Self(x:) }
  fn get() {
    n = self.x.next()
    n + self.x.wait()
  }
}

handler OnlyImmediate(c: use Counter): Probe {
  init(c: use Counter) { Self(c:) }
  fn get() {
    with Holder(c: self.c), Fixed {
      s <- Slow
      p <- Probe
      s.wait() + p.get()
    }
  }
}
"#));
}

/// The same capability where R is checked: a uses clause of a function type (E4301), and an
/// `R: Immediate` parameter (E4302), where only an effect that is not Immediate is an error,
/// inside an operation body too.
#[test]
fn where_r_is_checked() {
    insta::assert_snapshot!(run(r#"
fn pure(f: fn() -> Int uses {}) -> Int { f() }

fn next(c: use Counter) -> Int { c.next() }

fn declared(c: use Counter) -> Int uses {} { with Holder(c:) { 0 } }

fn also_declared(c: use Counter) -> Int uses {} { c.next() }

fn not_empty() -> Int {
  with c = Fixed {
    pure(|| with Holder(c:) { 0 })
  }
}

fn immediate() -> Int {
  with c = Fixed {
    on_click(|| with Holder(c:) { 0 }) + on_click(|| with Waiter(s: c) { 0 })
  }
}

handler Clicks(c: use Counter, s: use Slow): Probe {
  init(c: use Counter, s: use Slow) { Self(c:, s:) }
  fn get() {
    a = on_click(|| self.c.next())
    b = on_click(|| next(self.c))
    d = on_click(|| with Holder(c: self.c) { 0 })
    e = on_click(|| with Waiter(s: self.s) { 0 })
    a + b + d + e
  }
}
"#));
}

/// A handler whose operation opens the handler again with its own field, and a fn that opens it:
/// the sets of a group are solved together, and the fn requires the capability it passes.
#[test]
fn handlers_that_open_themselves() {
    insta::assert_snapshot!(run(r#"
handler Again(c: use Counter, n: Int): Probe {
  init(n: Int, c: use Counter) { Self(c:, n:) }
  fn get() { if self.n < 3 { again(self.c, self.c, self.n + 1) } else { 0 } }
}

fn again(other: use Counter, c: use Counter, n: Int) {
  with a = Again(n:, c:) { a.get() }
}
"#));
}
