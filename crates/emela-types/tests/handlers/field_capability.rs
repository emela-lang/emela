//! The capabilities given to the init of a handler are in the R of the with that opens it
//! (`[effect.use]`, `[effect.handler]`, `[type.rules]`).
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
  fn wait() { 1 }
}

handler Holder(c: use Counter): Probe {
  init(c: use Counter) { Self(c:) }
  fn get() { self.c.next() }
}

handler Waiter(s: use Slow): Slow {
  init(s: use Slow) { Self(s:) }
  fn wait() { self.s.wait() }
}

fn on_click[R: Immediate](f: fn() -> Int uses { R }) -> Int uses { R } { f() }
"#;

fn run(src: &str) -> String {
    render_bodies(&format!("{COMMON}{src}"))
}

/// The R of a with that opens a handler contains the capabilities given to its init: whether or not
/// an operation of the field is called (`Idle`) or there is a field (`Dropped`), through a value of a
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

/// A parameter whose declared type has a type parameter counts by its type at the item, as a captured
/// value does, also when the init puts it in no field (`Sized`).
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

fn by_name() { with ByName() { 0 } }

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
  with c = Counter {
    with Holder(c:), FromProbe {
      counter <- Counter
      counter.next()
    }
  }
}

fn overridden(c: use Counter) { with Holder(c:), Plain { 0 } }

fn layered(c: use Counter) { with App(c:) { 0 } }
"#));
}

/// The body of an fn operation must not suspend (E4303). A capability of a field is in the R of
/// a with that opens a handler with it, and in the R of a fn it is passed to, so both count as
/// its effect; so does a second field after one whose effect is Immediate. With only Immediate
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

const SOURCES: &str = r#"
effect Sources {
  handler Open(s: use Slow, n: Int): Slow
}

effect Boxes[T] {
  handler Put(v: T): Probe
}

effect Pairs {
  handler Both(c: use Counter): Counter + Probe
}

effect Input of Slow
"#;

/// An item that opens a handler member requires the capabilities that its arguments give the
/// member's init, besides the effect or the capability it is opened through: with and without a
/// name, on the right of `by`, for a member of several effects, and by the type argument for a
/// parameter of a type parameter (`boxed`). An overridden item opens nothing. The name of an effect
/// is not provided by an item of the same with (`same_with`). A plain argument adds nothing.
#[test]
fn members_opened_by_items() {
    insta::assert_snapshot!(run(&format!(
        "{SOURCES}{}",
        r#"
handler Steady: Slow {
  fn wait() { 1 }
}

fn named(s: use Slow) { with x = Sources.Open(s, 1) { 0 } }

fn unnamed(s: use Slow) { with Sources.Open(s, 1) { 0 } }

fn through(src: use Sources, s: use Slow) { with x = src.Open(s, 1) { 0 } }

fn labelled(s: use Slow) {
  with Input by Sources.Open(s, 1) {
    i <- Input
    i.wait()
  }
}

fn labelled_through(src: use Sources, s: use Slow) {
  with Input by src.Open(s, 1) {
    i <- Input
    i.wait()
  }
}

fn several(c: use Counter) { with Pairs.Both(c) { 0 } }

fn boxed(c: use Counter) { with b = Boxes.Put(c) { 0 } }

fn plain() { with b = Boxes.Put(1) { 0 } }

fn overridden(s: use Slow) { with Sources.Open(s, 1), Steady { 0 } }

fn same_with() {
  with s = Slow {
    with x = Sources.Open(s, 1), Steady { 0 }
  }
}

fn removed() {
  with s = Fixed {
    f = || with x = Sources.Open(s, 1) { 0 }
    f()
  }
}
"#
    )));
}

/// The same for the items of a layer, with the capabilities that the arguments of the layer give,
/// through a layer inside a layer too.
#[test]
fn members_opened_by_layers() {
    insta::assert_snapshot!(run(&format!(
        "{SOURCES}{}",
        r#"
layer ByName(s: use Slow) {
  Sources.Open(s, 1)
}

layer Through(src: use Sources, s: use Slow) {
  src.Open(s, 1)
}

layer Outer(first: use Counter, s: use Slow) {
  ByName(s:),
  Holder(c: first)
}

fn by_name(s: use Slow) { with ByName(s:) { 0 } }

fn through(src: use Sources, s: use Slow) { with Through(src:, s:) { 0 } }

fn outer(c: use Counter, s: use Slow) { with Outer(first: c, s:) { 0 } }
"#
    )));
}

/// A handler whose init opens a handler member requires the capabilities it passes on, though not
/// the capability opened (`self.s`); so does one that passes them inside a type argument. One that
/// passes the capability of a with inside the init requires nothing for it (`Inside`).
#[test]
fn members_opened_with_capabilities_in_an_init() {
    insta::assert_snapshot!(run(&format!(
        "{SOURCES}{}",
        r#"
handler ByName(s: use Slow): Probe {
  init(s: use Slow) { Self(s: Sources.Open(s, 1)) }
  fn get() { 0 }
}

handler Through(s: use Slow): Probe {
  init(src: use Sources, s: use Slow) { Self(s: src.Open(s, 1)) }
  fn get() { 0 }
}

handler Piped(s: use Slow): Probe {
  init(s: use Slow) { Self(s: s |> Sources.Open(1)) }
  fn get() { 0 }
}

handler Inside: Probe {
  init {
    with s = Fixed {
      with x = Sources.Open(s, 1) { () }
    }
    Self
  }
  fn get() { 0 }
}

handler Generic[A](p: use Probe, n: Int): Probe {
  init(v: A) { Self(p: Boxes.Put(v), n: 1) }
  fn get() { self.n }
}

fn by_name(s: use Slow) { with ByName(s:) { 0 } }

fn through(src: use Sources, s: use Slow) { with Through(src:, s:) { 0 } }

fn piped(s: use Slow) { with Piped(s:) { 0 } }

fn inside() { with Inside() { 0 } }

fn generic(c: use Counter) { with Generic(v: c) { 0 } }

fn same_with() {
  with s = Slow {
    with ByName(s:), Fixed { 0 }
  }
}
"#
    )));
}

/// Opening a handler member with a capability of a field, inside an fn operation: the body
/// waits for it (E4303), as with a handler named in the item. A closure that opens one is not
/// Immediate (E4302).
#[test]
fn members_that_wait_through_an_argument() {
    insta::assert_snapshot!(run(&format!(
        "{SOURCES}{}",
        r#"
handler Named(s: use Slow): Probe {
  init(s: use Slow) { Self(s:) }
  fn get() { with x = Sources.Open(self.s, 1) { x.wait() } }
}

handler Unnamed(s: use Slow): Probe {
  init(s: use Slow) { Self(s:) }
  fn get() {
    with Fixed {
      with Sources.Open(self.s, 1) {
        s <- Slow
        s.wait()
      }
    }
  }
}

effect Quick {
  handler Open(s: use Slow): Slow
}

handler OnlyArgument(s: use Slow): Probe {
  init(s: use Slow) { Self(s:) }
  fn get() { with x = Quick.Open(self.s) { x.wait() } }
}

handler Steady: Slow {
  fn wait() { 1 }
}

fn click() -> Int uses { Quick } {
  with s = Steady { on_click(|| with x = Quick.Open(s) { 0 }) }
}
"#
    )));
}

const DESK: &str = r#"
type Ticket(n: Int) uses Desk

effect Desk {
  fn issue() -> Ticket
}

effect Label {
  fn label() -> Int
}

effect Shop {
  handler Open(): Label
}

effect Cell[A] {
  fn put(v: A) -> ()
}

handler Loud: Desk {
  fn issue() {
    l <- Label
    Ticket(n: l.label())
  }
}

handler Named(t: Ticket): Label {
  init(t: Ticket) { Self(t:) }
  fn label() { self.t.n + 1 }
}

handler Keeper(t: Ticket): Label {
  init() {
    d <- Desk
    Self(t: d.issue())
  }
  fn label() { self.t.n + 10 }
}

handler Shops: Shop {
  handler Open(t: Ticket): Label {
    init() {
      d <- Desk
      Self(t: d.issue())
    }
    fn label() { self.t.n + 10 }
  }
}
"#;

/// The capabilities in the types of the arguments of an init are not requirements of the handler,
/// whatever the init does with them, so that no item of the same with provides them and there is no
/// cycle (E4101); the R of the with has them. A closure of the init that captures one is the same.
#[test]
fn arguments_that_the_init_uses() {
    insta::assert_snapshot!(run(&format!(
        "{DESK}{}",
        r#"
handler Cached(n: Int): Label {
  init(t: Ticket) {
    with Named(t:) {
      l <- Label
      Self(n: l.label())
    }
  }
  fn label() { self.n }
}

handler ByClosure(n: Int): Label {
  init(t: Ticket) {
    read = || t.n
    Self(n: read())
  }
  fn label() { self.n }
}

handler Kept(t: Ticket, n: Int): Label {
  init(t: Ticket) { Self(t:, n: named(t)) }
  fn label() { self.n }
}

fn named(t: Ticket) { with x = Named(t:) { x.label() } }

fn cached(t: Ticket) { with Loud, Cached(t:) { 0 } }

fn by_closure(t: Ticket) { with Loud, ByClosure(t:) { 0 } }

fn kept(t: Ticket) { with Loud, Kept(t:) { 0 } }
"#
    )));
}

/// What an init needs from its own requirements stays a requirement, though it puts it in a field:
/// the inner handler `Open` gives it to `Shops`. The result of `none` records `Desk`, so the item
/// captures it.
#[test]
fn requirements_of_the_init() {
    insta::assert_snapshot!(run(&format!(
        "{DESK}{}",
        r#"
handler Many(ts: List[Ticket]): Label {
  init(ts: List[Ticket]) { Self(ts:) }
  fn label() { 0 }
}

fn none() -> List[Ticket] uses {} { [] }

fn keeper() -> Int uses {} { with x = Keeper() { x.label() } }

fn shop() -> Int uses {} { with Shops { with x = Shop.Open() { x.label() } } }

fn many() -> Int uses {} { with x = Many(ts: none()) { x.label() } }
"#
    )));
}

/// An init without parameters captures nothing, whatever the type arguments of the item are
/// (`Slot`). An argument that the init leaves unused is captured (`Emptied`, `Unused`): in an fn
/// operation, a call of a fn that opens such a handler with a capability that may wait may suspend
/// (E4303).
#[test]
fn arguments_that_the_init_leaves() {
    insta::assert_snapshot!(run(r#"
effect Cell[A] {
  fn put(v: A) -> ()
}

handler Slot[A](vs: List[A]): Cell[A] {
  init() { Self(vs: []) }
  fn put(v) { () }
}

handler Emptied[A](vs: List[A]): Cell[A] {
  init(v: A) { Self(vs: []) }
  fn put(v) { () }
}

handler Unused(n: Int): Probe {
  init(s: use Slow) { Self(n: 0) }
  fn get() { self.n }
}

handler InSlot(s: use Slow): Probe {
  init(s: use Slow) { Self(s:) }
  fn get() { slot(self.s) }
}

handler InEmptied(s: use Slow): Probe {
  init(s: use Slow) { Self(s:) }
  fn get() { emptied(self.s) }
}

handler InUnused(s: use Slow): Probe {
  init(s: use Slow) { Self(s:) }
  fn get() { unused(self.s) }
}

fn slot(s: use Slow) {
  with x = Slot() {
    x.put(s)
    0
  }
}

fn emptied(s: use Slow) { with x = Emptied(v: s) { 0 } }

fn unused(s: use Slow) { with x = Unused(s:) { x.get() } }
"#));
}

/// A capability in the uses clause of a function type is not one of those in the type, for a
/// closure as for an item (`[type.rules]`): it enters R where the function is called (`called`). One
/// in the type of the result is (`made`).
#[test]
fn capabilities_in_uses_clauses() {
    insta::assert_snapshot!(run(r#"
effect Cell[A] {
  fn read() -> A
}

handler Keep[A](v: A): Cell[A] {
  init(v: A) { Self(v:) }
  fn read() { self.v }
}

fn item(c: use Counter) {
  g = || c.next()
  with k = Keep(v: g) { 0 }
}

fn closure(c: use Counter) {
  g = || c.next()
  || {
    _ = g
    0
  }
}

fn called(c: use Counter) {
  g = || c.next()
  with k = Keep(v: g) { k.read()() }
}

fn made(c: use Counter) {
  g = || c
  with k = Keep(v: g) { 0 }
}
"#));
}

/// A capability inside the value of a field (a tuple, a field of a type) is held in the field
/// too, with its own effects: a call of a suspend fn of it is E4303 in an fn operation, though not
/// one of a capability next to it whose effect is Immediate (`Beside`). In release, such a call
/// adds nothing beside the capability, and makes a with of the handler one that may suspend, also
/// through a pattern (E4303 for each with in `Opens`, `[effect.decl]`).
#[test]
fn capabilities_inside_the_value_of_a_field() {
    insta::assert_snapshot!(run(r#"
type Box(a: use Slow, b: use Counter)

handler InTuple(p: (use Counter, use Slow)): Probe {
  init(p: (use Counter, use Slow)) { Self(p:) }
  fn get() {
    (c, s) = self.p
    c.next() + s.wait()
  }
}

handler InBox(b: Box): Probe {
  init(b: Box) { Self(b:) }
  fn get() { self.b.a.wait() }
}

handler Beside(b: Box): Probe {
  init(b: Box) { Self(b:) }
  fn get() { self.b.b.next() + on_click(|| self.b.b.next()) }
}

handler ClosingBox(b: Box): Probe {
  init(b: Box) { Self(b:) }
  release { _ = self.b.a.wait() }
  fn get() { 0 }
}

handler ClosingTuple(p: (use Counter, use Slow)): Probe {
  init(p: (use Counter, use Slow)) { Self(p:) }
  release {
    (_, s) = self.p
    _ = s.wait()
  }
  fn get() { 0 }
}

handler ClosingMatch(b: Box): Probe {
  init(b: Box) { Self(b:) }
  release {
    _ = self.b match {
      Box(a:, b: _) -> a.wait()
    }
  }
  fn get() { 0 }
}

fn closing_box(b: Box) { with ClosingBox(b:) { 0 } }

fn closing_tuple(c: use Counter, s: use Slow) { with ClosingTuple(p: (c, s)) { 0 } }

fn closing_match(b: Box) { with ClosingMatch(b:) { 0 } }

# Leaving each with waits in the release, so the operation may suspend (`[effect.decl]`).
handler Opens(b: Box, c: use Counter, s: use Slow): Probe {
  init(b: Box, c: use Counter, s: use Slow) { Self(b:, c:, s:) }
  fn get() {
    x = with ClosingBox(b: self.b) { 0 }
    y = with ClosingTuple(p: (self.c, self.s)) { 0 }
    z = with ClosingMatch(b: self.b) { 0 }
    x + y + z
  }
}
"#));
}
