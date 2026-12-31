//! Capabilities told apart in types and in R (`[effect.use]`, `[effect.with]`,
//! `[effect.escape]`, `[type.rules]`).
//!
//! The output shows each fn's type and its local variables' types, then the diagnostics.

use crate::common;

use common::render_bodies;

const DECLS: &str = r#"
import Std.State.{State}

effect Logger {
  fn info(msg: String) -> ()
}

handler Quiet: Logger {
  fn info(msg) { () }
}

handler Loud: Logger {
  fn info(msg) { () }
}

effect Counter {
  fn next() -> Int
}

effect Counters {
  handler Open(start: Int): Counter
}

handler Plain: Counters {
  handler Open(start: Int): Counter {
    init(start: Int) { Self(start:) }
    fn next() { self.start + 1 }
  }
}
"#;

fn run(src: &str) -> String {
    render_bodies(&format!("{DECLS}{src}"))
}

/// Calling an operation of a capability adds that capability to R, and the `with` that made it
/// removes it. Capabilities of different `with`s fit in one list: the element type records both,
/// and calling an operation of an element adds both (`[type.rules]`, #701). A handler member's
/// capability is the same.
#[test]
fn capabilities_in_r() {
    insta::assert_snapshot!(run(r#"
fn direct() {
  with log = Quiet {
    log.info("a")
  }
}

fn listed() -> List[Int] {
  with Plain, x = Counters.Open(1), y = Counters.Open(10) {
    [x, y].map(|c| c.next())
  }
}

fn two() {
  with a = Quiet {
    with b = Loud {
      [a, b].map(|l| l.info("x"))
      ()
    }
  }
}
"#));
}

/// A capability parameter gives the function a set type parameter, decided at each call; the
/// call puts the argument's set in R. The result type takes the sets of the parameters
/// (`[type.rules]`).
#[test]
fn capability_parameters() {
    insta::assert_snapshot!(run(r#"
fn tell(l: use Logger) { l.info("x") }

fn pick(a: use Logger, b: use Logger, first: Bool) -> use Logger {
  if first { a } else { b }
}

fn declared(l: use Logger) -> () uses {} { l.info("y") }

fn main() {
  with a = Quiet {
    with b = Loud {
      tell(b)
      pick(a, b, True).info("z")
      declared(a)
    }
  }
}
"#));
}

/// A capability cannot leave the `with` that made it (E4405): in the value of the body, in the R
/// of a closure that is the value, and in a type fixed outside (the type argument of an outer
/// `State`). A closure used up inside is fine (`[effect.escape]`).
#[test]
fn capability_leaks() {
    insta::assert_snapshot!(run(r#"
fn value() {
  with log = Quiet { log }
}

fn closure() {
  with log = Quiet {
    || log.info("hi")
  }
}

fn into_state() {
  State.run(None, || {
    st <- State[Option[use Logger]]
    with log = Quiet {
      st.set(Some(log))
    }
  })
}

fn used_up(names: List[String]) {
  with log = Quiet {
    names.map(|n| log.info(n))
  }
}
"#));
}

/// A capability is not widened to its effect: a closure whose R has `g` does not fit
/// `uses { Logger }` (E4301, with a help).
#[test]
fn capabilities_are_not_widened() {
    insta::assert_snapshot!(run(r#"
fn keep(f: fn() -> () uses { Logger }) { () }

fn main() {
  with g = Quiet {
    keep(|| g.info("x"))
  }
}
"#));
}

/// `use E` written as a parameter of a function type is quantified at it (`[type.rules]`): a
/// closure checked against it receives an unknown set, which can be in its R but not in its
/// result (E4405). A call puts the argument's set in place of the quantified one. A function of
/// a capability parameter fits too. A closure without an expected type is not quantified.
#[test]
fn quantified_function_types() {
    insta::assert_snapshot!(run(r#"
fn with_all[T](n: Int, acc: List[use Counter], k: fn(List[use Counter]) -> T) -> T uses { Counters } {
  if n == 0 {
    k(acc)
  } else {
    with c = Counters.Open(n) { with_all(n - 1, [c, ..acc], k) }
  }
}

fn sum(cs: List[use Counter]) -> Int {
  cs.fold(from: 0, f: |n, c| n + c.next())
}

fn uses_them() -> Int {
  with Plain {
    with_all(3, [], |cs| cs.map(|c| c.next()).fold(from: 0, f: |a, b| a + b))
  }
}

fn named() -> Int {
  with Plain { with_all(2, [], sum) }
}

fn returns_them() {
  with Plain {
    with_all(1, [], |cs| cs)
  }
}

fn not_quantified() -> Int {
  with Plain, c = Counters.Open(1) {
    k = |cs| sum(cs)
    k([c])
  }
}
"#));
}

/// A capability type written in a field gives the type a hidden set, decided when a value is
/// made: a record of capabilities of two `with`s records both, and cannot leave either
/// (`[type.rules]`, E4405). The hidden sets are not shown.
#[test]
fn fields_record_capabilities() {
    insta::assert_snapshot!(run(r#"
type Pair(first: use Logger, second: use Logger)

fn both(p: Pair) {
  p.first.info("a")
  p.second.info("b")
}

fn main() {
  with a = Quiet {
    with b = Loud {
      p = Pair(first: a, second: b)
      both(p)
    }
  }
}

fn leaks() {
  with a = Quiet {
    Pair(first: a, second: a)
  }
}
"#));
}

/// A type or enum with `uses E` is a capability-bound type of E: only a handler of E makes its
/// values (E4407), and a value made there records the handler's `self`. An operation of E that
/// returns one records the capability it is called on, which cannot leave its `with` (E4405).
/// An operation's result cannot contain a capability type, or a bound type of another effect
/// (E4406).
#[test]
fn capability_bound_types() {
    insta::assert_snapshot!(run(r#"
type Ticket(n: Int) uses Tickets

effect Tickets {
  fn issue() -> Ticket
}

effect Wrong {
  fn leak() -> use Logger
  fn other() -> Ticket
}

handler Issuer: Tickets {
  fn issue() { Ticket(1) }
}

fn outside() -> Ticket uses { Tickets } { Ticket(2) }

fn kept() -> Int {
  with t = Issuer {
    t.issue().n
  }
}

fn leaves() {
  with t = Issuer {
    t.issue()
  }
}
"#));
}

/// Handlers and capabilities (`[effect.handler]`): a field of type `use E` takes the set of the
/// capability given to init at each item; a capability parameter of an operation is an unknown
/// set in the implementation; `self` is the capability of the handler and can be passed to a
/// parameter of type `use E`. The fields given to `Self(...)` cannot record a capability of a
/// with inside the init, nor a handler member opened through its handlers, by name or through a
/// capability (E4405, #658); one used inside that with is fine.
///
/// The E4405 without a span for `l` in `Keeper` is wrong (#865): `[effect.handler]` forbids
/// storing a parameter of type `use E` of an operation, not calling its operations.
#[test]
fn handlers_and_capabilities() {
    insta::assert_snapshot!(run(r#"
effect Store {
  fn keep(l: use Logger) -> ()
}

handler Keeper: Store {
  fn keep(l) { l.info("kept") }
}

handler Holder(c: use Counter): Logger {
  init(c: use Counter) { Self(c:) }
  fn info(msg) {
    self.c.next()
    ()
  }
}

handler Inner(c: use Counter): Logger {
  init() {
    with x = Counters.Open(1) { Self(c: x) }
  }
  fn info(msg) { () }
}

handler ByName(c: use Counter): Logger {
  init() {
    with Plain { Self(c: Counters.Open(1)) }
  }
  fn info(msg) { () }
}

handler ByCapability(c: use Counter): Logger {
  init() {
    with p = Plain { Self(c: p.Open(1)) }
  }
  fn info(msg) { () }
}

handler UsedInside(n: Int): Logger {
  init() {
    n = with Plain { Counters.Open(1).next() }
    Self(n:)
  }
  fn info(msg) { () }
}

fn again(l: use Logger) { l.info("") }

handler Echo: Logger {
  fn info(msg) {
    if msg == "" { () } else { again(self) }
  }
}

fn main() {
  with Plain, x = Counters.Open(1) {
    with h = Holder(c: x), s = Keeper {
      s.keep(h)
    }
  }
}
"#));
}

/// The fields given to `Self(...)` cannot record a handler member opened through the handlers of a
/// with inside the init, however the capability reaches the opening (E4405, `[effect.handler]`,
/// #1552): through another local, a field, the result of a call, an identity, or a match that may
/// give it. One opened inside such a with through an argument of the init can be stored.
#[test]
fn members_opened_through_an_alias_cannot_be_stored() {
    let out = run(r#"
type Box(counters: use Counters)

fn same(cs: use Counters) -> use Counters { cs }

handler Alias(c: use Counter): Logger {
  init() {
    with p = Plain {
      g = p
      x = g.Open(1)
      y = x
      Self(c: y)
    }
  }
  fn info(msg) { () }
}

handler Field(c: use Counter): Logger {
  init() {
    with p = Plain {
      box = Box(counters: p)
      Self(c: box.counters.Open(2))
    }
  }
  fn info(msg) { () }
}

handler Returned(c: use Counter): Logger {
  init() {
    with p = Plain { Self(c: same(p).Open(3)) }
  }
  fn info(msg) { () }
}

handler Identity(c: use Counter): Logger {
  init() {
    with Plain, p = Counters {
      g = p
      Self(c: g.Open(4))
    }
  }
  fn info(msg) { () }
}

handler Chosen(c: use Counter): Logger {
  init(cs: use Counters, first: Bool) {
    with p = Plain {
      g = if first { cs } else { p }
      Self(c: g.Open(5))
    }
  }
  fn info(msg) { () }
}

handler Kept(c: use Counter): Logger {
  init(cs: use Counters) {
    with _p = Plain {
      g = cs
      Self(c: g.Open(6))
    }
  }
  fn info(msg) { () }
}
"#);
    let leaks: Vec<&str> = out
        .lines()
        .filter(|l| l.contains("CapabilityLeak { cap: \"Open\", from: With"))
        .filter_map(|l| l.split('`').nth(1))
        .collect();
    assert_eq!(
        leaks,
        [
            "Self(c: y)",
            "Self(c: box.counters.Open(2))",
            "Self(c: same(p).Open(3))",
            "Self(c: g.Open(4))",
            "Self(c: g.Open(5))",
        ],
        "{out}"
    );
    assert_eq!(out.matches("CapabilityLeak").count(), leaks.len(), "{out}");
}

/// A handler member that an init opens through an item `X by S` records the with that opens the
/// handler S denotes, or that makes the identity S is (`[effect.handler]`, `[effect.label]`,
/// #1731, #1732). It leaves that with as E4405, and can leave the with of the item. One opened
/// through an argument or a requirement of the init records none.
#[test]
fn members_opened_through_by_record_the_with_of_the_source() {
    let leaks = |init: &str| -> Vec<String> {
        let out = run(&format!(
            r#"
effect Alt of Counters

effect Beta of Counters

layer Plains {{ Plain }}

handler Holder(c: use Counter): Logger {{
  init(cs: use Counters) {{
    {init}
  }}
  fn info(msg) {{ () }}
}}
"#
        ));
        let leaks = out.lines().filter(|l| l.contains("CapabilityLeak"));
        leaks
            .map(|l| l.split('`').nth(1).unwrap_or(l).to_string())
            .collect()
    };

    for source in [
        "with Alt by Plain { Self(c: Alt.Open(1)) }",
        "with Plain { with Alt by Counters { Self(c: Alt.Open(1)) } }",
        "with p = Plain { with Alt by p { Self(c: Alt.Open(1)) } }",
        "with p = Plain { with Counters by p { Self(c: Counters.Open(1)) } }",
        "with Alt by Plain { with Counters by Alt { Self(c: Counters.Open(1)) } }",
        "with p = Plain { with Beta by p { with Alt by Beta { Self(c: Alt.Open(1)) } } }",
        "with Alt by Beta, Beta by Counters, Plain { Self(c: Alt.Open(1)) }",
        "with Plains { with Alt by Counters { Self(c: Alt.Open(1)) } }",
        "with x = Alt { Self(c: x.Open(1)) }",
        "with x = Alt { with Counters by x { Self(c: Counters.Open(1)) } }",
        "with x = Counters { with Alt by x { Self(c: Alt.Open(1)) } }",
    ] {
        let found = leaks(source);
        assert_eq!(found.len(), 1, "{source}: {found:?}");
    }

    // The value of the with that opens the source.
    for source in [
        "c = with Alt by Plain { Alt.Open(1) }\n    Self(c:)",
        "c = with p = Plain { with Counters by p { Counters.Open(1) } }\n    Self(c:)",
    ] {
        assert!(!leaks(source).is_empty(), "{source}");
    }

    for kept in [
        "with Counters by cs { Self(c: Counters.Open(1)) }",
        "with Alt by cs { Self(c: Alt.Open(1)) }",
        "with Counters by Alt { Self(c: Counters.Open(1)) }",
        "with Alt by Counters { Self(c: Alt.Open(1)) }",
        "with Alt by Beta, Beta by cs { Self(c: Alt.Open(1)) }",
        "with Plain { Self(c: Alt.Open(1)) }",
        "with _p = Plain { with Counters by cs { Self(c: Counters.Open(1)) } }",
        "with p = Plain {
      c = with Counters by p { Counters.Open(1) }
      d = with Alt by p { Alt.Open(c.next()) }
      Self(c: cs.Open(d.next()))
    }",
    ] {
        assert_eq!(leaks(kept), Vec::<String>::new(), "{kept}");
    }
}

/// The capabilities that an init receives as arguments are captured by the item of a with that runs
/// the init, whatever the init does with them (`[effect.use]`, `[type.rules]`): the with that made
/// them removes them, and a capability parameter of the caller stays in the caller's R. A capability
/// that the init of an inner handler receives is not a requirement of the outer handler: opening
/// `Unused` does not require `src`.
#[test]
fn init_capability_parameters() {
    insta::assert_snapshot!(run(r#"
effect Openers {
  handler Open(src: use Counter): Logger
}

handler Unused(n: Int): Openers {
  init(c: use Counter) { Self(n: 0) }

  handler Open(n: Int): Logger {
    init(src: use Counter) { Self(n: src.next()) }
    fn info(msg) { () }
  }
}

fn unused(c: use Counter) {
  with o = Unused(c:) { () }
}

handler Counted(n: Int): Logger {
  init(c: use Counter) { Self(n: c.next()) }
  fn info(msg) { () }
}

handler Opened(c: use Counter): Logger {
  init(cs: use Counters) { Self(c: cs.Open(1)) }
  fn info(msg) { () }
}

handler OpenedThenUsed(n: Int): Logger {
  init(cs: use Counters) {
    c = cs.Open(1)
    Self(n: c.next())
  }
  fn info(msg) { () }
}

fn passed(c: use Counter, cs: use Counters) {
  with a = Counted(c:), b = Opened(cs:), d = OpenedThenUsed(cs:) {
    a.info("")
    b.info("")
    d.info("")
  }
}

fn provided_here() {
  with p = Plain {
    with c = p.Open(1) {
      with a = Counted(c:), b = Opened(cs: p), d = OpenedThenUsed(cs: p) {
        a.info("")
        b.info("")
        d.info("")
      }
    }
  }
}
"#));
}

/// The capabilities that an init receives are the arguments' capabilities at the item in the
/// other places too (#949): a handler on the right of `by` takes its arguments as an item does; an item missing the arguments of init (E4104) requires
/// none of them; and in a group of a handler and a fn that open each other, the fn requires the
/// capability it passes, not its capability parameter of the same index.
#[test]
fn init_capability_parameters_elsewhere() {
    insta::assert_snapshot!(run(r#"
effect Audit of Logger

handler Counted(n: Int): Logger {
  init(c: use Counter) { Self(n: c.next()) }
  fn info(msg) { () }
}

fn by_label(other: use Counter, c: use Counter) {
  with Audit by Counted(c:) {
    a <- Audit
    a.info("")
  }
}

fn missing(d: use Counter) {
  with a = Counted { a.info("") }
}

handler Again(n: Int, c: use Counter): Logger {
  init(c: use Counter, n: Int) { Self(n: n + c.next(), c:) }
  fn info(msg) {
    if self.n < 10 { again(self.c, self.c, self.n) } else { () }
  }
}

fn again(other: use Counter, c: use Counter, n: Int) {
  with r = Again(c:, n:) { r.info("") }
}
"#));
}

/// The capability parameters of the init of a handler member get fresh sets at each opening
/// through a capability, which the arguments decide, as at a call (`[type.rules]`, #1065): an
/// item of a with opens the member with a capability parameter or a capability of an enclosing
/// with, and an init opens it twice with two capabilities. A capability of another effect is
/// still E4403.
#[test]
fn member_capability_parameters() {
    insta::assert_snapshot!(run(r#"
effect Openers {
  handler Open(src: use Counter): Logger
}

handler Opening: Openers {
  handler Open(n: Int): Logger {
    init(src: use Counter) { Self(n: src.next()) }
    fn info(msg) { () }
  }
}

fn as_item(c: use Counter) {
  with o = Opening {
    with l = o.Open(src: c) { l.info("") }
  }
}

fn made_outside() {
  with p = Plain {
    with c = p.Open(1) {
      with o = Opening {
        with l = o.Open(c) { l.info("") }
      }
    }
  }
}

handler Twice(n: Int): Logger {
  init(os: use Openers, c: use Counter, d: use Counter) {
    a = os.Open(c)
    b = os.Open(d)
    a.info("")
    b.info("")
    Self(n: 0)
  }
  fn info(msg) { () }
}

fn other_effect(log: use Logger) {
  with o = Opening {
    with l = o.Open(src: log) { l.info("") }
  }
}
"#));
}

/// The capabilities of the parameters of an init and of the parameters of a function count as their
/// effect for Immediate (E4302, `[type.effect-bound]`).
#[test]
fn immediate_with_capabilities_of_parameters() {
    insta::assert_snapshot!(run(r#"
fn soon[R: Immediate](f: fn() -> () uses { R }) -> () { () }

effect Slow {
  suspend fn nap() -> ()
  fn tick() -> ()
}

handler Filled(start: Int): Counter {
  init(start: Int, log: use Logger, slow: use Slow) {
    soon(|| log.info("soon"))
    soon(|| slow.tick())
    Self(start:)
  }
  fn next() { self.start }
}

fn passed(log: use Logger, slow: use Slow) {
  soon(|| log.info("soon"))
  soon(|| slow.tick())
}
"#));
}

/// The type of a field of an error holds no capability (E4411, `[error.decl]`): a capability type,
/// a capability-bound type, or a type or an enum with a field that holds one, at any depth and also
/// through declarations that refer to each other. One written inside another type counts: a type
/// argument, a tuple, the result of a function type, the type argument of an effect in its uses.
#[test]
fn errors_hold_no_capability() {
    let held = |field: &str| {
        let src = format!(
            r#"
import Std.State.{{State}}
import Std.Task.{{Task}}

effect Counter {{
  fn next() -> Int
}}

effect Logger {{
  fn info(msg: String) -> ()
}}

type Box(c: use Counter)

type Outer(n: Int, boxes: List[Box])

enum Tried {{
  Fine(n: Int)
  Broken(c: use Counter)
}}

type Cell[A](s: use State[A])

type Ping(pong: Option[Pong], n: Int)

type Pong(ping: Option[Ping], c: use Counter)

type Node(next: Option[Node], n: Int)

type Handle(id: Int) uses Counter

type Pair[A, B](a: A, b: B)

type Called(f: fn(use Counter) -> Int)

type Wraps(e: Bare)

error Bare(n: Int)

error Bad(at: {field})
"#
        );
        let (p, _, errors) = crate::common::resolve_main(&src);
        assert_eq!(errors, [], "{field}");
        let types = crate::common::check_program_with(&p, &emela_types::CheckOptions::default());
        let found: Vec<_> = types
            .diags
            .iter()
            .map(|d| match &d.kind {
                emela_types::DiagnosticKind::CapabilityInError { ty, through } => {
                    let range = d.span.expect("the type of the field").range;
                    assert_eq!(&src[range], field);
                    match through {
                        Some(through) => format!("{ty} through {through}"),
                        None => ty.to_string(),
                    }
                }
                kind => panic!("{field}: {kind:?}"),
            })
            .collect();
        found.join(", ")
    };
    for (field, expected) in [
        ("use Counter", "use Counter"),
        ("use Counter + Logger", "use Counter + Logger"),
        ("use State[Int]", "use State[Int]"),
        ("Task[Int]", "Task[Int]"),
        ("Handle", "Handle"),
        ("List[use Counter]", "use Counter"),
        ("(Int, use Counter)", "use Counter"),
        ("Pair[Int, use Counter]", "use Counter"),
        ("fn() -> use Counter", "use Counter"),
        ("fn(Int) -> List[Task[Int]]", "Task[Int]"),
        ("fn() -> Int uses { State[use Counter] }", "use Counter"),
        ("Box", "use Counter through Box"),
        ("Option[Box]", "use Counter through Box"),
        ("Outer", "use Counter through Outer"),
        ("Tried", "use Counter through Tried"),
        ("Cell[Int]", "use State[A] through Cell"),
        ("Ping", "use Counter through Ping"),
        ("Pong", "use Counter through Pong"),
    ] {
        assert_eq!(held(field), expected, "{field}");
    }
    // The code that calls a function passes the capability of a parameter, and an error that a
    // type holds is checked where it is declared.
    for field in [
        "Int",
        "Node",
        "Wraps",
        "Called",
        "Pair[Int, String]",
        "fn(use Counter) -> Int",
        "fn(Box, Task[Int]) -> Int",
        "fn() -> Int uses { Counter }",
    ] {
        assert_eq!(held(field), "", "{field}");
    }
}

/// An error that holds a capability is reported at its declaration only: making it, catching it and
/// taking the capability out of it are not reported again (`[effect.escape]`).
#[test]
fn an_error_with_a_capability_is_reported_once() {
    let (p, _, errors) = crate::common::resolve_main(
        r#"
effect Counter {
  fn next() -> Int
}

handler One: Counter {
  fn next() { 1 }
}

error Bad(c: use Counter)

fn give(c: use Counter) -> Int fails Bad { fail Bad(c:) }

fn inferred(c: use Counter) { if c.next() > 1 { fail Bad(c:) } else { 0 } }

fn leak() {
  with c = One { give(c) + inferred(c) }
}

fn caught() {
  leak() escape { Bad(c:) -> c.next() }
}
"#,
    );
    assert_eq!(errors, []);
    let types = crate::common::check_program_with(&p, &emela_types::CheckOptions::default());
    assert_eq!(types.diags.len(), 1, "{:?}", types.diags);
    assert!(matches!(
        types.diags[0].kind,
        emela_types::DiagnosticKind::CapabilityInError { .. }
    ));
}

/// Handlers with type parameters and capabilities (`[effect.handler]`, `[effect.with]`,
/// `[type.rules]`, `[effect.escape]`):
///
/// 1. A handler with a capability field and a type parameter: each item decides the hidden set of
///    the field together with the type arguments. The R of `b.read()` has `b` only: `x` is in the
///    hidden set of `b`, which is in the R of the with that opens it (`[type.rules]`).
/// 2. `self` (of type `Box[A]`) is passed as `use Cell[A]`.
/// 3. A capability made by a `with` inside init cannot be put in a field of `Self(...)` (E4405).
/// 4. A capability as a type argument (`A = use Counter`): used inside the `with` that made it,
///    and leaving it (E4405).
/// 5. The hidden sets do not make the type arguments of an item ambiguous (E4107).
/// 6. A capability made inside the body cannot go into a type argument fixed at an outer item
///    (E4405).
#[test]
fn generic_handlers_and_capabilities() {
    insta::assert_snapshot!(run(r#"
effect Cell[A] {
  fn read() -> A
}

handler Box[A](c: use Counter, v: A): Cell[A] {
  init(c: use Counter, v: A) { Self(c:, v:) }
  fn read() {
    _ = self.c.next()
    _ = peek(self)
    self.v
  }
}

fn peek[A](cell: use Cell[A]) -> () { () }

handler Made[A](c: use Counter, v: A): Cell[A] {
  init(v: A) {
    with x = Counters.Open(1) { Self(c: x, v:) }
  }
  fn read() { self.v }
}

handler Keep[A](v: A): Cell[A] {
  init(v: A) { Self(v:) }
  fn read() { self.v }
}

effect Slot[A] {
  fn put(value: A) -> ()
}

handler Drop[A]: Slot[A] {
  fn put(value) { () }
}

fn boxed() -> Int {
  with Plain, x = Counters.Open(1) {
    with b = Box(c: x, v: 2) { b.read() }
  }
}

fn kept_inside() -> Int {
  with Plain, x = Counters.Open(1) {
    with k = Keep(v: x) { k.read().next() }
  }
}

fn kept_outside() {
  with Plain {
    with x = Counters.Open(1) {
      with k = Keep(v: x) { () }
    }
  }
}

fn taken() {
  with Plain {
    c = with x = Counters.Open(1) {
      with k = Keep(v: x) { k.read() }
    }
    ()
  }
}

fn not_ambiguous() -> Int {
  with Plain, x = Counters.Open(1), y = Counters.Open(2) {
    with b = Box(c: x, v: 1), d = Box(c: y, v: "a") { b.read() }
  }
}

fn into_outer() {
  with s = Drop {
    with l = Quiet {
      s.put(|| l.info("x"))
    }
  }
}
"#));
}

/// A capability held in a field of a handler belongs to a with around the handler's, which
/// removes it from R (`[effect.use]`). So does passing it, or a value that records it, to a
/// capability parameter of an operation called through the field, without leaving a set of the
/// field in R:
/// whether the value comes from an operation of the field or from a field, whether the field is
/// bound to a local variable first, in release, with the handler opened by an unnamed item, and
/// for a value of type `use E` (#866). Each fn is `uses {}`.
#[test]
fn field_capabilities_passed_to_operations() {
    insta::assert_snapshot!(run(r#"
type Id(n: Int) uses Pool

effect Pool {
  fn make() -> Id
  fn read(id: Id) -> Int
}

handler Ints: Pool {
  fn make() { Id(1) }
  fn read(id) { id.n }
}

effect Probe {
  fn get() -> Int
}

handler Made(pool: use Pool): Probe {
  init(pool: use Pool) { Self(pool:) }
  fn get() { self.pool.read(self.pool.make()) }
}

handler Held(pool: use Pool, id: Id): Probe {
  init(pool: use Pool, id: Id) { Self(pool:, id:) }
  fn get() { self.pool.read(self.id) }
}

handler Bound(pool: use Pool): Probe {
  init(pool: use Pool) { Self(pool:) }
  fn get() {
    p = self.pool
    p.read(p.make())
  }
}

handler Released(pool: use Pool): Probe {
  init(pool: use Pool) { Self(pool:) }
  release { _ = self.pool.read(self.pool.make()) }
  fn get() { 0 }
}

effect Store {
  fn keep(l: use Logger) -> ()
}

handler Keeper: Store {
  fn keep(l) { () }
}

handler Passes(store: use Store, log: use Logger): Probe {
  init(store: use Store, log: use Logger) { Self(store:, log:) }
  fn get() {
    self.store.keep(self.log)
    0
  }
}

fn made() -> Int {
  with pool = Ints {
    with probe = Made(pool:) { probe.get() }
  }
}

fn held() -> Int {
  with pool = Ints {
    id = pool.make()
    with probe = Held(pool:, id:) { probe.get() }
  }
}

fn bound() -> Int {
  with pool = Ints {
    with probe = Bound(pool:) { probe.get() }
  }
}

fn released() {
  with pool = Ints {
    with Released(pool:) { () }
  }
}

fn unnamed() -> Int {
  with pool = Ints {
    with Made(pool:) {
      p <- Probe
      p.get()
    }
  }
}

fn passes() -> Int {
  with s = Keeper, l = Quiet {
    with probe = Passes(store: s, log: l) { probe.get() }
  }
}
"#));
}

/// Unifying a quantified function type with a non-quantified one respects variance (`[type.rules]`,
/// `[effect.escape]`, #1137): in a contravariant position, a non-quantified consumer meets skolems
/// (so leaking a capability through `feed(call_with_fresh)` is E4405, including inside `List` and
/// for capability-bound types), while a quantified function supplied to a non-quantified consumer
/// is instantiated (so `h = |g| g(c1); feed_quant(h)` passes). Double-flipped positions stay
/// covariant.
#[test]
fn quantified_function_variance() {
    insta::assert_snapshot!(run(r#"
type Ticket(n: Int) uses Tickets

effect Tickets {
  fn issue() -> Ticket
}

handler Issuer: Tickets {
  fn issue() { Ticket(1) }
}

fn call_with_fresh(g: fn(use Counter) -> ()) -> () uses { Counters } {
  with c2 = Counters.Open(2) {
    g(c2)
  }
}

fn call_all_with_fresh(gs: List[fn(use Counter) -> ()]) -> () uses { Counters } {
  with c2 = Counters.Open(2) {
    _ = gs.map(|g| g(c2))
    ()
  }
}

fn feed_quant(f: fn(fn(use Counter) -> Int) -> Int) -> Int uses { Counters } {
  f(|c| c.next())
}

fn feed_quant_ret[T](f: fn(fn(use Counter) -> Int) -> T) -> T uses { Counters } {
  f(|c| c.next())
}

fn take_meta[E, R](
  m: fn(fn(fn(use Counter) -> Int fails E uses { R }) -> Int fails E uses { Counters, R }) -> Int,
) -> Int fails E uses { Counters, R } {
  m(|g| {
    with c2 = Counters.Open(2) {
      g(c2)
    }
  })
}

fn pass_quant_meta(f: fn(fn(use Counter) -> Int) -> Int) -> Int uses { Counters } {
  f(|c| c.next())
}

fn call_with_ticket(g: fn(Ticket) -> ()) -> () {
  with t = Issuer {
    g(t.issue())
  }
}

fn feed_ticket_quant(f: fn(fn(Ticket) -> Int) -> Int) -> Int {
  f(|tk| tk.n)
}

fn touch(c: use Counter) -> () {
  _ = c.next()
  ()
}

fn read_counter(c: use Counter) -> Int {
  c.next()
}

fn contra_leak() {
  with Plain {
    (leaked, _) = State.run([], || {
      s <- State[List[use Counter]]
      h = |c| s.update(|xs| [c, ..xs])
      feed = |f| f(h)
      feed(call_with_fresh)
      s.get()
    })
    _ = leaked.map(|c| c.next())
    ()
  }
}

fn contra_ok() -> () {
  with Plain {
    h = |c| touch(c)
    feed = |f| f(h)
    feed(call_with_fresh)
  }
}

fn contra_quant_capture(h: fn(use Counter) -> ()) -> () uses { Counters } {
  feed = |f| f(h)
  feed(call_with_fresh)
}

fn captured_fn_param_real_cap_leaks() {
  with Plain {
    f = with c1 = Counters.Open(1) {
      h = |c| touch(c)
      _ = h(c1)
      || {
        _ = h
        ()
      }
    }
    _ = f()
    ()
  }
}

fn contra_list_leak() {
  with Plain {
    (leaked, _) = State.run([], || {
      s <- State[List[use Counter]]
      h = |c| s.update(|xs| [c, ..xs])
      feed = |f| f([h])
      feed(call_all_with_fresh)
      s.get()
    })
    _ = leaked.map(|c| c.next())
    ()
  }
}

fn contra_supply_direct() -> Int {
  with Plain, c1 = Counters.Open(1) {
    feed_quant(|g| g(c1))
  }
}

fn contra_supply_via_binding() -> Int {
  with Plain, c1 = Counters.Open(1) {
    h = |g| g(c1)
    feed_quant(h)
  }
}

fn contra_supply_leak() {
  with Plain {
    f = with c1 = Counters.Open(1) {
      h = |g| || g(c1)
      feed_quant_ret(h)
    }
    _ = f()
    ()
  }
}

fn double_contra_ok() -> Int {
  with Plain {
    k = |f| f(|c| read_counter(c))
    take_meta(k)
  }
}

fn double_contra_leak() {
  with Plain {
    (leaked, _) = State.run([], || {
      s <- State[List[use Counter]]
      h = |c| {
        s.update(|xs| [c, ..xs])
        0
      }
      k = |f| f(h)
      _ = take_meta(k)
      s.get()
    })
    _ = leaked.map(|c| c.next())
    ()
  }
}

fn double_contra_supply_quant() -> Int {
  with Plain, c1 = Counters.Open(1) {
    k = |m| m(|g| g(c1))
    k(pass_quant_meta)
  }
}

fn ticket_contra_leak() {
  (leaked, _) = State.run([], || {
    s <- State[List[Ticket]]
    h = |tk| s.update(|xs| [tk, ..xs])
    feed = |f| f(h)
    feed(call_with_ticket)
    s.get()
  })
  _ = leaked
  ()
}

fn ticket_contra_supply_via_binding() -> Int {
  with t = Issuer {
    tk = t.issue()
    h = |g| g(tk)
    feed_ticket_quant(h)
  }
}
"#));
}

/// The type of an `if` or a `match` whose branches are functions of a quantified type is quantified
/// too, and where only one branch is, it is instantiated (`[type.rules]`, `[fn.if]`).
#[test]
fn quantified_functions_in_branches() {
    insta::assert_snapshot!(run(r#"
effect Desk {
  fn stamp() -> Ticket
}

type Ticket(n: Int) uses Desk

handler Clerk: Desk {
  fn stamp() { Ticket(1) }
}

fn called[Q](
  first: Bool,
  f: fn(Ticket) -> Int fails {} uses { Q },
  g: fn(Ticket) -> Int fails {} uses { Q },
) -> Int uses { Q } {
  with desk = Clerk {
    (if first { f } else { g })(desk.stamp())
  }
}

fn passed[Q](
  which: Int,
  f: fn(use Counter) -> Int fails {} uses { Q },
  g: fn(use Counter) -> Int fails {} uses { Q },
) -> Int uses { Q, Counters } {
  chosen = which match {
    0 -> f
    1 -> g
    _ -> f
  }
  with one = Counters.Open(1), two = Counters.Open(2) {
    chosen(one) + chosen(two)
  }
}

fn one_quantified[Q](first: Bool, f: fn(Ticket) -> Int fails {} uses { Q }) -> Int uses { Q } {
  with desk = Clerk {
    own = |t| {
      _ = t
      desk.stamp().n
    }
    (if first { f } else { own })(desk.stamp()) + (if first { own } else { f })(desk.stamp())
  }
}
"#));
}

/// Inside an invariant position (a type argument of a named type or of an effect), unifying a
/// quantified function type with a non-quantified one skolemizes whichever side is quantified
/// (`[type.rules]`, `[effect.escape]`, #1137).
///
/// `inv_consumer_with_c1` is rejected because `Holder` is invariant and `k` is not quantified (a
/// quantified type is never inferred; passing `|x| ...` directly to `feed_quant_holder` passes).
/// The diagnostic wording (`c1` leaves the `with`) is the existing E4405 message for an
/// unsatisfied capability subset constraint.
#[test]
fn quantified_function_invariant() {
    insta::assert_snapshot!(run(r#"
type Holder[T](val: T)

fn take_holder(x: Holder[fn(use Counter) -> ()]) -> () uses { Counters } {
  with c2 = Counters.Open(2) {
    (x.val)(c2)
  }
}

fn touch(c: use Counter) -> () {
  _ = c.next()
  ()
}

fn read_counter(c: use Counter) -> Int {
  c.next()
}

fn feed_quant_holder(f: fn(Holder[fn(use Counter) -> Int uses {}]) -> Int) -> Int uses { Counters } {
  f(Holder(val: read_counter))
}

fn inv_leak_direct() {
  with Plain {
    (leaked, _) = State.run([], || {
      s <- State[List[use Counter]]
      h = |c| s.update(|xs| [c, ..xs])
      take_holder(Holder(val: h))
      s.get()
    })
    _ = leaked.map(|c| c.next())
    ()
  }
}

fn inv_leak_via_feed() {
  with Plain {
    (leaked, _) = State.run([], || {
      s <- State[List[use Counter]]
      h = |c| s.update(|xs| [c, ..xs])
      feed = |f| f(Holder(val: h))
      feed(take_holder)
      s.get()
    })
    _ = leaked.map(|c| c.next())
    ()
  }
}

fn inv_ok_direct() -> () {
  with Plain {
    h = |c| touch(c)
    take_holder(Holder(val: h))
  }
}

fn inv_ok_via_feed() -> () {
  with Plain {
    h = |c| touch(c)
    feed = |f| f(Holder(val: h))
    feed(take_holder)
  }
}

fn inv_state_ok() -> () {
  with Plain {
    _ = State.run(touch, || {
      fs <- State[fn(use Counter) -> ()]
      with c2 = Counters.Open(2) {
        (fs.get())(c2)
      }
    })
    ()
  }
}

fn inv_state_ok_with_var() -> List[Int] {
  with Plain {
    h = |c| {
      touch(c)
      []
    }
    (xs, _) = State.run(h, || {
      fs <- State[fn(use Counter) -> List[Int]]
      with c2 = Counters.Open(2) {
        (fs.get())(c2)
      }
    })
    xs
  }
}

fn inv_consumer_with_c1() -> Int {
  with Plain, c1 = Counters.Open(1) {
    k = |x| x match {
      Holder(val: g) -> g(c1)
    }
    feed_quant_holder(k)
  }
}
"#));
}

/// A skolem in the parameters of a captured function value stands for the unknown set of a
/// quantified function type the value was checked against, not for a capability, so it is not in
/// the R of the closure that captures the value (`[effect.use]`, `[type.rules]`, #1137).
/// Capturing a function passed to a quantified parameter (`co_capture_passes`) passes, as
/// returning it does (`co_return_passes`), and so does capturing one inside a let-bound closure
/// checked against a quantified type (`bound_closure_capture_passes`). A lambda written at the
/// quantified type receives a capability, not a skolem, so capturing a function that took it still
/// leaves (`direct_lambda_capture_leaks`). Whether capabilities in the parameters of a captured
/// function value count at all is emela-lang/spec#29.
#[test]
fn skolems_in_captured_fn_params() {
    insta::assert_snapshot!(run(r#"
fn call_with_fresh_ret[T](g: fn(use Counter) -> T) -> T uses { Counters } {
  with c2 = Counters.Open(2) {
    g(c2)
  }
}

fn co_capture_passes() {
  with Plain {
    k = with c1 = Counters.Open(1) {
      h = |x| {
        _ = [x]
        ()
      }
      _ = call_with_fresh_ret(h)
      || {
        _ = h
        ()
      }
    }
    k()
  }
}

fn co_return_passes() {
  with Plain {
    k = with c1 = Counters.Open(1) {
      h = |x| {
        _ = [x]
        ()
      }
      _ = call_with_fresh_ret(h)
      h
    }
    _ = k
    ()
  }
}

fn bound_closure_capture_passes() {
  with Plain {
    g = |c| {
      h = |x| {
        _ = [x]
        ()
      }
      _ = h(c)
      || {
        _ = h
        ()
      }
    }
    f = call_with_fresh_ret(g)
    f()
  }
}

fn direct_lambda_capture_leaks() {
  with Plain {
    f = call_with_fresh_ret(|c| {
      h = |x| {
        _ = [x]
        ()
      }
      _ = h(c)
      || {
        _ = h
        ()
      }
    })
    f()
  }
}
"#));
}

/// A capability passed in its own type argument (`x.put(|| x.put(..))` with
/// `x: Sink[fn() -> Bool]`) leaves what made it (E4405, `[effect.with]`, `[effect.escape]`): the
/// type argument is fixed outside. The set of the function type then contains itself through the
/// capability, which ends neither inference nor the report (#1124).
#[test]
fn capability_in_its_own_type_argument() {
    insta::assert_snapshot!(run(r#"
effect Sink[A] {
  fn put(value: A) -> Bool
}

handler Ignore[A]: Sink[A] {
  fn put(value) { True }
}

effect Sinks[A] {
  handler Open(): Sink[A]
}

handler Sinks1[A]: Sinks[A] {
  handler Open(): Sink[A] {
    init() { Self() }
    fn put(value) { True }
  }
}

fn written() -> Bool {
  with x = Ignore[fn() -> Bool] {
    x.put(|| x.put(|| False))
  }
}

fn inferred() -> Bool {
  with x = Ignore {
    x.put(|| x.put(|| False))
  }
}

fn nested() -> Bool {
  with x = Ignore {
    x.put([|| x.put([])])
  }
}

fn each_other() -> Bool {
  with a = Ignore, b = Ignore {
    a.put(|| b.put(|| False))
    b.put(|| a.put(|| False))
  }
}

fn member() -> Bool {
  with o = Sinks1 {
    with i = o.Open() { i.put(|| i.put(|| False)) }
  }
}

fn apply[A](f: fn(use Sink[A]) -> Bool) -> Bool {
  False
}

fn quantified() -> Bool {
  apply(|s| s.put(|| s.put(|| False)))
}
"#));
}

/// An annotated parameter of a closure checked against a quantified function type (`[type.rules]`)
/// still receives the quantified capability set, so using it works and returning it is E4405.
#[test]
fn quantified_lambda_with_param_annotation() {
    insta::assert_snapshot!(run(r#"
fn with_all[T](n: Int, acc: List[use Counter], k: fn(List[use Counter]) -> T) -> T uses { Counters } {
  if n == 0 {
    k(acc)
  } else {
    with c = Counters.Open(n) { with_all(n - 1, [c, ..acc], k) }
  }
}

fn with_one[T](k: fn(use Counter) -> T) -> T uses { Counters } {
  with c = Counters.Open(1) { k(c) }
}

fn uses_list() -> Int {
  with Plain {
    with_all(3, [], |cs: List[use Counter]| cs.map(|c| c.next()).fold(from: 0, f: |a, b| a + b))
  }
}

fn returns_list() {
  with Plain {
    with_all(1, [], |cs: List[use Counter]| cs)
  }
}

fn uses_one() -> Int {
  with Plain {
    with_one(|c: use Counter| c.next())
  }
}

fn returns_one() {
  with Plain {
    with_one(|c: use Counter| c)
  }
}

fn bound_quantified() -> Int {
  with Plain {
    k: fn(use Counter) -> Int = |c: use Counter| c.next()
    a = with c1 = Counters.Open(1) { k(c1) }
    b = with c2 = Counters.Open(2) { k(c2) }
    a + b
  }
}
"#));
}

/// A function placed at a quantified function type cannot return what it receives (`[type.rules]`),
/// however it is written and whatever is done with the value (#1179).
#[test]
fn quantified_function_returns_what_it_receives() {
    insta::assert_snapshot!(run(r#"
effect Desk {
  fn stamp() -> Ticket
}

type Ticket(n: Int) uses Desk

type Pair[A](left: A, right: Int)

handler Clerk: Desk {
  fn stamp() { Ticket(1) }
}

fn asked[A, E, Q](f: fn(Ticket) -> A fails E uses { Q }) -> A fails E uses { Q } {
  with desk = Clerk {
    f(desk.stamp())
  }
}

fn with_counter[A](f: fn(use Counter) -> A) -> A uses { Counters } {
  with c = Counters.Open(1) {
    f(c)
  }
}

fn same(t: Ticket) -> Ticket { t }

fn worth(t: Ticket) -> Int { t.n }

fn top_level_fn() -> Int { asked(same).n }

fn bound_closure() {
  back = |t| same(t)
  _ = asked(back)
  ()
}

fn inside_a_type() {
  back = |t| Pair(left: same(t), right: 1)
  asked(back).right
}

fn inside_a_function() {
  back = |t| || worth(t)
  asked(back)()
}

fn a_capability() {
  with Plain {
    h = |c| c
    _ = with_counter(h)
    ()
  }
}

fn directly() {
  _ = asked(|t| t)
  ()
}

fn allowed() -> Int {
  with outer = Clerk {
    taken = outer.stamp()
    value = |t| worth(t)
    other = |t| {
      _ = worth(t)
      taken
    }
    asked(worth) + asked(value) + asked(other).n
  }
}
"#));
}

/// A function bound inside a function is not generalized over the capability that it takes
/// (`[fn.block]`): one placed at a quantified function type and used elsewhere too is E4405 at
/// each place where it was placed. One whose type is written, or a top-level fn, can be used any
/// number of times (#1179).
#[test]
fn quantified_function_used_elsewhere() {
    insta::assert_snapshot!(run(r#"
fn fresh[T](g: fn(use Counter) -> T) -> T uses { Counters } {
  with c2 = Counters.Open(2) {
    g(c2)
  }
}

fn top(c: use Counter) -> Int { c.next() }

fn then_called() -> Int {
  with Plain, c1 = Counters.Open(1) {
    h = |c: use Counter| c.next()
    fresh(h) + h(c1)
  }
}

fn placed_twice() -> Int {
  with Plain {
    h = |c: use Counter| c.next()
    fresh(h) + fresh(h)
  }
}

fn local_fn() -> Int {
  with Plain, c1 = Counters.Open(1) {
    fn h(c: use Counter) -> Int { c.next() }
    h(c1) + fresh(h)
  }
}

fn uses_written() -> Int uses { Counters } {
  h = |c: use Counter| c.next()
  fresh(h) + fresh(h)
}

fn inside_a_lambda() -> Int {
  with Plain {
    h = |c: use Counter| c.next()
    k = || fresh(h) + fresh(h)
    k()
  }
}

fn bound_outside_the_with() -> Int {
  h = |c: use Counter| c.next()
  with Plain {
    fresh(h)
  }
}

fn through_a_type_argument() -> Int {
  with Plain {
    h = |c: use Counter| c.next()
    (n, _) = State.run(h, || {
      s <- State[fn(use Counter) -> Int]
      fresh(s.get())
    })
    n + fresh(h)
  }
}

fn left_in_r() -> Int {
  h = |c: use Counter| c.next()
  fresh(h) + fresh(h)
}

fn calls_it() -> Int uses { Counters } {
  fresh(top) + left_in_r()
}

effect Run {
  fn go() -> Int
}

handler Runner: Run {
  fn go() { left_in_r() }
}

fn opens_its_handler() -> Int uses { Counters } {
  n = fresh(top)
  with r = Runner {
    n + r.go()
  }
}

fn returned_too() {
  with Plain {
    h = |c| c
    _ = fresh(h)
    _ = fresh(h).next()
    ()
  }
}

fn once() -> Int {
  with Plain {
    h = |c: use Counter| c.next()
    fresh(h)
  }
}

fn type_written() -> Int {
  with Plain, c1 = Counters.Open(1) {
    h: fn(use Counter) -> Int = |c| c.next()
    fresh(h) + fresh(h) + h(c1)
  }
}

fn top_level() -> Int {
  with Plain, c1 = Counters.Open(1) {
    fresh(top) + fresh(top) + top(c1)
  }
}
"#));
}

const FILES: &str = r#"
import Std.State
import Std.State.{State}
import Std.Task.{Spawn, Tasks}
import Std.Http
import Std.Http.Request.{Request}
import Std.Http.Response
import Std.Http.Response.{Response}

enum Handle uses Files {
  Handle(id: Int)
}

effect Files {
  fn open() -> Handle
}

handler FakeFiles(n: Int): Files {
  init(n: Int) { Self(n:) }

  fn open() { Handle(id: self.n) }
}

type Pair[A](left: A, right: Int)

type Maker(make: fn() -> Handle uses { Files })

fn opened() -> Handle uses { Files } {
  fs <- Files
  fs.open()
}

fn count() -> Int uses { Files } {
  Handle(id:) = opened()
  id
}

fn go[A, R](job: fn() -> A uses { Files, R }) -> A uses { R } {
  with FakeFiles(n: 2) { job() }
}
"#;

/// A function that writes E out in the R of a parameter and does not have E in its own R provides E
/// by name to the function passed there, whose result type does not contain the name E
/// (`[effect.escape]`), however that function is written (#1682).
#[test]
fn results_that_name_a_provided_effect() {
    insta::assert_snapshot!(render_bodies(&format!(
        "{FILES}{}",
        r#"
type Runner(n: Int)

fn run[A, R](r: Runner, job: fn() -> A uses { Files, R }) -> A uses { R } {
  _ = r
  with FakeFiles(n: 2) { job() }
}

fn called_in_a_closure() {
  _ = go(|| opened())
  ()
}

fn top_level_fn() {
  _ = go(opened)
  ()
}

fn bound_closure() {
  f = || opened()
  _ = go(f)
  ()
}

fn effect_alias() {
  _ = go(|| {
    fs <- Files
    fs.open()
  })
  ()
}

fn operation() uses { Files } {
  fs <- Files
  f = fs.open
  _ = go(f)
  ()
}

fn local_fn() {
  fn f() -> Handle uses { Files } { opened() }
  _ = go(f)
  ()
}

fn method_call() {
  _ = Runner(1).run(opened)
  ()
}

fn piped() {
  _ = opened |> go
  _ = opened |> go()
  ()
}

fn labelled() {
  _ = go(job: opened)
  ()
}

fn in_branches(b: Bool) {
  f = || opened()
  _ = go(if b { opened } else { f })
  ()
}

fn in_an_option() {
  f = || Some(opened())
  _ = go(f)
  ()
}

fn in_a_type() {
  f = || Pair(left: opened(), right: 1)
  _ = go(f)
  ()
}

fn in_a_function_type() {
  f = || opened
  _ = go(f)
  ()
}

fn inside_another_provider() {
  with FakeFiles(n: 1) {
    f = opened
    _ = go(opened)
    _ = go(f)
    _ = go(|| f())
    ()
  }
}

fn made_outside_the_call() uses { Files } {
  h = opened()
  _ = go(|| h)
  with FakeFiles(n: 1) {
    k = opened()
    f = || k
    _ = go(f)
    ()
  }
}

fn local_provider() {
  fn give(job: fn() -> Handle uses { Files }) -> Int uses {} {
    with FakeFiles(n: 2) {
      Handle(id:) = job()
      id
    }
  }
  _ = give(opened)
  ()
}

type Seen(n: Int) uses State

fn seen() -> Seen uses { State[Int] } { panic("no") }

fn state_run() {
  _ = State.run(1, seen)
  ()
}

type Job(n: Int) uses Spawn

fn job() -> Job uses { Spawn[{}, {}] } { panic("no") }

fn launch[A](app: fn() -> A uses { Spawn[{}, {}] }) -> A uses {} { panic("no") }

fn background() {
  _ = launch(job)
  ()
}
"#
    )));
}

/// Where the result type does not have the name, or the callee does not provide the effect, there
/// is no E4405 (`[effect.escape]`): the parameter does not write the effect out, or the R of the
/// callee has it.
#[test]
fn results_that_may_name_an_effect() {
    insta::assert_snapshot!(render_bodies(&format!(
        "{FILES}{}",
        r#"
fn plain_result() -> Int { go(count) }

fn bound_plain_result() -> Int {
  f = || count()
  go(f)
}

fn uses_only() -> Int uses { Files } {
  f = || count
  go(f)()
}

fn hidden(job: fn() -> Handle) -> Handle { job() }

fn hidden_set() -> Int uses { Files } {
  _ = hidden(opened)
  _ = hidden(|| opened())
  1
}

fn variable[A, R](job: fn() -> A uses { R }) -> A uses { R } { job() }

fn set_variable() -> Int uses { Files } {
  _ = variable(opened)
  1
}

fn has_it[A](job: fn() -> A uses { Files }) -> A uses { Files } { job() }

fn callee_has_the_effect() -> Int uses { Files } {
  _ = has_it(opened)
  _ = has_it(|| opened())
  _ = opened |> has_it
  1
}

fn callee_with_inferred_r() -> Int uses { Files } {
  fn apply(job: fn() -> Handle uses { Files }) { job() }
  _ = apply(opened)
  again = |job: fn() -> Handle uses { Files }| job()
  _ = again(opened)
  1
}

fn hello(request: Request) -> Response {
  _ = request
  Response.new(200, "hello")
}

fn service(incoming: Http.Incoming) -> Http.Outgoing uses { Async, ProcessHost } {
  Http.serve(hello, incoming)
}

fn in_state() -> Int {
  (n, _) = State.run(1, bump)
  n
}

fn bump() -> Int uses { State[Int] } {
  st <- State[Int]
  st.get()
}

fn constructor() -> Maker { Maker(make: opened) }

fn in_a_group(tasks: use Tasks[{}, { Files }]) -> () uses { Files } {
  _ = tasks.start(opened)
  _ = tasks.start(|| opened())
  ()
}
"#
    )));
}
