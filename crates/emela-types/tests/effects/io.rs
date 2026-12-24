//! `Io`, `uses { Async }` on external functions, and `Pure` (Experimental `generator`,
//! `[effect.host]`, `[ext.call]`, `[type.effect-bound]`).

use super::render_effects;

/// The source with the experimental feature `generator` enabled.
fn on(src: &str) -> String {
    render_effects(&format!("# experimental: generator\n{src}"))
}

const EXTERNALS: &str = r#"
effect Log {
  fn info(msg: String) -> ()
}

@external(js, "./h.mjs", "write")
fn host_write(s: String) -> ()

@external(js, "./h.mjs", "read")
fn host_read(path: String) -> String uses { ProcessHost }

@external(js, "./h.mjs", "wait")
fn wait() -> () uses { Async }

@external(js, "./h.mjs", "fold")
fn fold_case(s: String) -> String uses {}

@external(js, "./h.mjs", "back")
fn take_back() -> fn(String) -> ()

@external(js, "./h.mjs", "later")
fn take_later() -> fn(String) -> () fails {} uses {} uses { Async }

handler FileLog: Log {
  fn info(msg) { host_write(msg) }
}

fn as_value() { host_write }

fn greet() { with FileLog { (use Log).info("x") } }

fn folded() { fold_case("X") }

fn main() {
  greet()
  wait_and_read()
}

fn wait_and_read() {
  with FileLog { (use Log).info("x") }
}
"#;

/// The table of `[ext.call]`: no uses clause adds External and Io, a host kind is added to them,
/// Async too (Io is implied and not shown), and `uses {}` adds nothing. The functions an external
/// function returns have Io, and not Async, as they have External. The handler of the module
/// removes External, not Io, and `main` provides Io.
#[test]
fn external_functions_add_io() {
    insta::assert_snapshot!(on(EXTERNALS));
}

/// `[effect.host]`: Io can be written in a uses clause; a handler for it is E4003, and `use Io`
/// is E4402. A uses clause that lacks it is E4301, and one that names Async has it.
#[test]
fn io_is_a_host_effect() {
    insta::assert_snapshot!(on(r#"
@external(js, "./h.mjs", "write")
fn host_write(s: String) -> ()

effect Log {
  fn info(msg: String) -> ()
}

handler FileLog: Log {
  fn info(msg) { host_write(msg) }
}

handler Host: Io {
}

fn grab() { use Io }

fn undeclared() -> () uses {} { with FileLog { (use Log).info("x") } }

fn declared() -> () uses { Io } { with FileLog { (use Log).info("x") } }

fn implied() -> () uses { Async } { with FileLog { (use Log).info("x") } }

fn value() {
  f: fn() -> () uses {} = || with FileLog { (use Log).info("x") }
  g: fn() -> () uses { Async } = || with FileLog { (use Log).info("x") }
  f()
  g()
}

const LOGGED: () = with FileLog { (use Log).info("x") }
"#));
}

/// `[ext.call]`: the uses clause of an external function may have Async, and not Io, another
/// effect or a set type parameter (E5002).
#[test]
fn external_uses() {
    insta::assert_snapshot!(on(r#"
effect Marker {
  fn mark() -> ()
}

@external(js, "./x.mjs", "a")
fn with_async() -> () uses { Async, ProcessHost }

@external(js, "./x.mjs", "b")
fn with_io() -> () uses { Io }

@external(js, "./x.mjs", "c")
fn with_marker() -> () uses { Marker }

@external(js, "./x.mjs", "d")
fn with_set[R](f: fn() -> () uses { R }) -> () uses { R }

@external(js, "./x.mjs", "e")
suspend fn old() -> ()
"#));
}

/// A call of an external function declared with `uses { Async }` may suspend, so a fn operation
/// cannot make it (E4303); Io is Immediate, so a callback may call an external function that does
/// not wait, and not one that does (E4302).
#[test]
fn io_is_immediate_and_async_is_not() {
    insta::assert_snapshot!(on(r#"
effect Blocking {
  fn get() -> ()
}

@external(js, "./h.mjs", "wait")
fn wait() -> () uses { Async }

@external(js, "./h.mjs", "write")
fn host_write(s: String) -> ()

@external(js, "./h.mjs", "on")
fn on_event(f: fn() -> ()) -> ()

handler Waits: Blocking {
  fn get() { wait() }
}

handler Writes: Blocking {
  fn get() {
    on_event(|| host_write("x"))
    on_event(|| wait())
  }
}
"#));
}

const PURE: &str = r#"
effect Log {
  fn info(msg: String) -> ()
}

effect AuditLog of Log

@external(js, "./h.mjs", "write")
fn host_write(s: String) -> ()

@external(js, "./h.mjs", "wait")
fn wait() -> () uses { Async }

@external(js, "./h.mjs", "fold")
fn fold_case(s: String) -> String uses {}

handler FileLog: Log {
  fn info(msg) { host_write(msg) }
}

handler NoLog: Log {
  fn info(msg) { () }
}

fn isolated[A, E, R: Pure](f: fn() -> A fails E uses { R }) -> A fails E uses { R } { f() }

fn at_once[A, R: Immediate](f: fn() -> A uses { R }) -> A uses { R } { f() }
"#;

/// `[type.effect-bound]`: a set is Pure when it has no effect, label or capability; a host kind
/// does not count, and Io, Async and External do (E4302).
#[test]
fn pure_sets() {
    insta::assert_snapshot!(on(&format!(
        "{PURE}{}",
        r#"
fn needs_process() -> Int uses { ProcessHost } { 1 }

fn accepted() {
  isolated(|| fold_case("X"))
  isolated(|| needs_process())
  isolated(|| with NoLog { (use Log).info("x") })
}

fn rejected() {
  isolated(|| (use Log).info("x"))
  isolated(|| (use AuditLog).info("x"))
  isolated(|| with FileLog { (use Log).info("x") })
  isolated(host_write_x)
  isolated(|| with SystemWait { (use Wait).go() })
  with log = NoLog { isolated(|| log.info("x")) }
}

fn host_write_x() { host_write("x") }

effect Wait {
  suspend fn go() -> ()
}

handler SystemWait: Wait {
  fn go() { wait() }
}
"#
    )));
}

/// `[type.effect-bound]`: the constraint is written on a set type parameter, or inferred when a
/// set variable is generalized; a Pure set is Immediate, an Immediate one is not Pure, and a
/// hidden set has no constraint (E4302).
#[test]
fn pure_set_type_parameters() {
    insta::assert_snapshot!(on(&format!(
        "{PURE}{}",
        r#"
fn passes[A, R: Pure](f: fn() -> A uses { R }) -> A uses { R } { isolated(f) }

fn is_immediate[A, R: Pure](f: fn() -> A uses { R }) -> A uses { R } { at_once(f) }

fn only_immediate[A, R: Immediate](f: fn() -> A uses { R }) -> A uses { R } { isolated(f) }

fn unconstrained[A, R](f: fn() -> A uses { R }) -> A uses { R } { isolated(f) }

fn hidden(f: fn() -> Int) { isolated(f) }

fn inferred() { |f| isolated(f) }

fn both() {
  |f| {
    at_once(f)
    isolated(f)
  }
}
"#
    )));
}

/// Pure only on type parameters written in a uses clause (E4304), and no impl of it (E3312).
#[test]
fn pure_positions() {
    insta::assert_snapshot!(on(r#"
type Box(value: Int)

fn on_type[A: Pure](a: A) -> A { a }

fn on_errors[E: Pure](f: fn() -> Int fails E) -> Int fails E { f() }

impl Box: Pure {
}
"#));
}

/// Without the feature nothing changes: Io is not tracked, `Io` and `Pure` are not names, and
/// Async in the uses clause of an external function is E5002.
#[test]
fn without_the_feature() {
    insta::assert_snapshot!(render_effects(&format!(
        "{EXTERNALS}{}",
        r#"
fn named() -> () uses { Io } { () }

fn bound[R: Pure](f: fn() -> () uses { R }) -> () uses { R } { f() }
"#
    )));
}

/// Without the feature a program may use the names for its own declarations, without W2102.
#[test]
fn the_names_are_free_without_the_feature() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Io {
  fn print(s: String) -> ()
}

trait Pure {
  fn pure(self) -> Int
}

fn f() { (use Io).print("x") }
"#
    ));
}

/// std declares its R with Io where it needs it: it type-checks when the program tracks Io.
/// `Process` and `Platform` leave Io in R (`[api.std.platform]`).
#[test]
fn std_with_io() {
    let src = r#"# experimental: generator
import Std.Clock.{Clock, SystemClock}
import Std.Console.{Console, SystemConsole}
import Std.Platform.{Platform}
import Std.Process.{Process}
import Std.Task

fn hello() { with SystemConsole { (use Console).print_line("hi") } }

fn hello_platform() { with Platform { (use Console).print_line("hi") } }

fn nap() { with SystemClock { (use Clock).sleep(1) } }

fn joined() { Task.all([|| 1]) }

fn main() {
  with Process { (use Console).print_line("hi") }
}
"#;
    insta::assert_snapshot!(render_effects(src));
    let (program, _, resolved) = crate::common::resolve_main(src);
    assert_eq!(resolved, []);
    let types = emela_types::check_program(&program);
    assert_eq!(types.diags, [], "std included");
}

/// Generators have no rule of their own for Io and Pure (`[api.std.generator]`): what the body of a
/// `for` reaches is in R, Yield is an effect that a Pure set does not have, and the `with` of a
/// generator that only computes leaves a Pure set.
#[test]
fn generators() {
    insta::assert_snapshot!(on(r#"
import Std.Generator.{Yield}
import Std.Seq

@external(js, "./h.mjs", "read")
fn read() -> Int

@external(js, "./h.mjs", "poll")
fn poll() -> Int uses { Async }

fn counted() -> () uses { Yield[Int, ()] } {
  yield 1
  yield 2
}

fn reads() {
  _: () = yield read()
}

fn polls() {
  _: () = yield poll()
}

fn isolated[A, E, R: Pure](f: fn() -> A fails E uses { R }) -> A fails E uses { R } { f() }

fn collected() { Seq.to_list(counted) }

fn collected_reads() { Seq.to_list(reads) }

fn collected_polls() { Seq.to_list(polls) }

fn looped() {
  for _ <- counted() { read() }
}

fn main() {
  isolated(collected)
  isolated(|| for _ <- counted() { () })
  isolated(collected_reads)
  isolated(collected_polls)
  isolated(looped)
}
"#));
}
