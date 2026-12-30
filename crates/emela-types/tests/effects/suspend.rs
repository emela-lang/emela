//! Suspending operations, `Async` and the `Immediate` constraint.

use super::render_effects;

/// suspend fn operations and implementations (`[effect.handler]`, spec 8.1, 8.7). An implementation
/// takes the parameters of the declaration and returns the result. One written `suspend fn`, with or
/// without `resume`, is E4017. What needs the host puts Async in the handler's dependencies. Only
/// Async may remain in the R of `main` and test functions.
#[test]
fn suspend_operations() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Clock {
  suspend fn sleep(ms: Int) -> ()
  fn now() -> Int
}

effect Ask {
  suspend fn ask() -> Int
}

@external(js, "./ffi.mjs", "sleep")
suspend fn set_timeout(ms: Int) -> ()

handler InstantClock: Clock {
  fn sleep(ms) { () }
  fn now() { 0 }
}

handler SystemClock: Clock {
  fn sleep(ms) { set_timeout(ms) }
  fn now() { 0 }
}

handler Stored: Clock {
  suspend fn sleep(ms, resume) {
    r = resume
    r(())
  }
  suspend fn now() { 0 }
}

handler WrongValue: Ask {
  fn ask() { "x" }
}

handler ReturnsValue: Ask {
  suspend fn ask() { 42 }
}

handler TakesResume: Ask {
  fn ask(resume) { 42 }
}

handler Mismatched: Clock {
  fn sleep(ms) { () }
  fn now() { 0 }
}

fn nap() {
  clock <- Clock
  clock.sleep(10)
  clock.now()
}

fn instant() { with InstantClock { nap() } }

fn waits() { with SystemClock { nap() } }

fn pure_only() -> Int uses {} { with SystemClock { nap() } }

fn main() {
  with SystemClock { nap() }
}

fn test_waits() {
  with SystemClock { nap() }
}
"#
    ));
}

/// Async is a built-in effect (spec 8.7). Handlers for it cannot be written (E4003), nor can
/// `use Async` (E4402). It may appear in uses clauses.
#[test]
fn async_effect() {
    insta::assert_snapshot!(render_effects(
        r#"
handler MyAsync: Async {
}

fn grab() { use Async }

fn declared() -> Int uses { Async } { 1 }

fn main() {
  with MyAsync { declared() }
}
"#
    ));
}

/// `use` of a host effect, a host kind or External is E4402 wherever a type is written, once at
/// each place, and so is an effect alias of one, at its declaration, whether it is used or not
/// (`[effect.host]`, `[effect.external]`). They can be written in a uses clause.
#[test]
fn use_of_host_effects() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Logger {
  fn info(msg: String) -> ()
}

effect Slot[A] {
  fn put(value: A) -> ()
}

effect Opens {
  fn give(io: use Io) -> ()
  handler Open(io: use Io): Logger
}

type Alone(io: use Io)

enum Either {
  Left(use Async)
  Right(other: use PageHost)
}

error Failed(io: use Io)

trait Shown {
  fn shown(self, io: use Io) -> ()
}

handler Held(io: use Io): Logger {
  init(given: use Async) { fail Failed(io: given) }
  fn info(msg) { () }
}

layer Live(io: use Io) {
  Held(io)
}

const NONE: Option[use Io] = None

@external(js, "./x.mjs", "x")
fn host(f: fn(use Io) -> ()) -> ()

fn params(a: use Async, b: use Io, c: use ProcessHost, d: use External) -> () { () }

fn result(io: Int) -> use Io { panic("x") }

fn nested(
  a: List[use Io],
  b: (Int, use Io),
  c: fn(use Io) -> use Async,
  d: use Slot[use Io],
  e: use Logger + Io,
) -> () uses { Slot[use Io] } {
  ()
}

fn body() {
  x: Option[use Io] = None
  f = |io: use Io| ()
  fn g(io: use Io) { () }
  h <- Slot[use Io]
  ()
}

fn called(io: use Io) { io.read() }

fn aliases() {
  unused <- Async
  called <- Io
  called.read()
  called.write()
  value <- ProcessHost
  value
  external <- External
  slot <- Logger
  ()
}

fn allowed(f: fn() -> () uses { Async, Io, ProcessHost, External }) -> () uses { Io } { () }
"#
    ));
}

/// The body of an fn operation implementation must either have an Immediate R or contain no call
/// that may suspend (E4303, spec 8.1), the latter judged per call. Operation calls are decided by
/// the operation's declaration, so the fn operation `now` of Clock (which has a suspend fn) may be
/// called (Clock lands in the body's R and becomes a handler dependency). Calls of functions and
/// function values are decided by their type's R, so going through a function that only calls fn
/// operations, a closure capturing the capability, or an operation taken out as a value stays
/// E4303. Calls of suspend fn operations are E4303 too. But if the body's R is Immediate, the
/// calls are not looked at (sleep inside a `with` of PureClock, which does not wait). Mixing
/// the outer Clock's now with sleep inside the inner `with` satisfies neither and is E4303.
#[test]
fn fn_op_bodies_are_checked_per_call() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Clock {
  suspend fn sleep(ms: Int) -> ()
  fn now() -> Int
}

effect Logger {
  fn info(msg: String) -> ()
}

handler InstantClock: Clock {
  fn sleep(ms) { () }
  fn now() {
    clock <- Clock
    clock.now()
  }
}

handler CapturedClock: Clock {
  fn sleep(ms) { () }
  fn now() {
    clock <- Clock
    logger <- Logger
    logger.info("now")
    clock.now() + (clock.now() |> (|x| x))
  }
}

handler LazyClock: Clock {
  fn sleep(ms) { () }
  fn now() {
    with clock = Clock {
      later = || clock.sleep(1)
      1
    }
  }
}

fn stamp() -> Int uses { Clock } {
  clock <- Clock
  clock.now()
}

handler ViaFn: Clock {
  fn sleep(ms) { () }
  fn now() { stamp() }
}

handler ViaClosure: Clock {
  fn sleep(ms) { () }
  fn now() {
    with clock = Clock {
      f = || clock.now()
      f()
    }
  }
}

handler ViaValue: Clock {
  fn sleep(ms) { () }
  fn now() {
    clock <- Clock
    g = clock.now
    g()
  }
}

handler Sleeping: Clock {
  fn sleep(ms) { () }
  fn now() {
    clock <- Clock
    clock.sleep(1)
    0
  }
}

handler PureClock: Clock {
  fn sleep(ms) { () }
  fn now() { 0 }
}

handler LocalSleep: Clock {
  fn sleep(ms) { () }
  fn now() {
    clock <- Clock
    with PureClock { clock.sleep(1) }
    0
  }
}

handler MixedSleep: Clock {
  fn sleep(ms) { () }
  fn now() {
    clock <- Clock
    t = clock.now()
    with PureClock { clock.sleep(1) }
    t
  }
}
"#
    ));
}

/// `R: Immediate` (spec 9.5). An effect is Immediate when it has no suspend fn and is not Async; a
/// set type parameter only when it has the bound. Callbacks passed to external functions must be
/// Immediate too, and their R cannot contain an effect other than a host effect at all (E5003,
/// `[ext.boundary]`).
#[test]
fn immediate_constraint() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Logger {
  fn info(msg: String) -> ()
}

effect Clock {
  suspend fn sleep(ms: Int) -> ()
}

@external(js, "setTimeout")
fn set_timeout(ms: Int, f: fn() -> ()) -> ()

@external(js, "./ffi.mjs", "fetchText")
suspend fn fetch_text(url: String) -> String

@external(js, "onTick")
fn on_tick(f: fn() -> () uses { Clock }) -> ()

fn update[A, R: Immediate](x: A, f: fn(A) -> A uses { R }) -> A uses { R } { f(x) }

fn logs() -> Int {
  update(1, |x| {
    logger <- Logger
    logger.info("x")
    x
  })
}

fn sleeps() -> Int {
  update(1, |x| {
    clock <- Clock
    clock.sleep(1)
    x
  })
}

fn hidden(f: fn(Int) -> Int) -> Int { update(1, f) }

fn named[R: Immediate](f: fn(Int) -> Int uses { R }) -> Int uses { R } { update(1, f) }

fn unnamed[R](f: fn(Int) -> Int uses { R }) -> Int uses { R } { update(1, f) }

fn inferred() { |g| update(1, g) }

fn not_effect[A: Immediate](x: A) -> A { x }

fn trait_bound[R: Show](f: fn() -> () uses { R }) -> () uses { R } { f() }

handler Ticking: Logger {
  fn info(msg) {
    logger <- Logger
    set_timeout(1, || logger.info(msg))
    clock <- Clock
    set_timeout(1, || clock.sleep(1))
    set_timeout(1, || {
      fetch_text(msg)
      ()
    })
  }
}
"#
    ));
}
