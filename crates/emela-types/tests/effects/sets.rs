//! Effect sets R: `use`, `with`, declared `uses` and closed definitions.

use emela_resolve::hir::DefModule;

use super::render_effects;
use crate::common::resolve_main;

/// `use X` puts X in R, even inside a branch, for the whole function's R (spec 8.2). Calls inherit
/// the callee's R.
#[test]
fn use_adds_to_r() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Logger {
  fn info(msg: String) -> ()
}

effect Clock {
  fn now() -> Int
}

fn log(msg: String) {
  logger <- Logger
  logger.info(msg)
}

fn maybe(c: Bool) -> Int {
  clock <- Clock
  if c { clock.now() } else { 0 }
}

fn both() {
  log("a")
  maybe(True)
}
"#
    ));
}

/// `with` removes the provided effects from R and adds the handlers' dependencies (spec 8.3, 9.4).
/// Handler dependencies may be met by handlers for other effects in the same `with` (spec 14.2).
#[test]
fn with_provides_effects() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Logger {
  fn info(msg: String) -> ()
}

effect Clock {
  fn now() -> Int
}

handler Quiet: Logger {
  fn info(msg) { () }
}

handler Stamped: Logger {
  fn info(msg) {
    clock <- Clock
    t = clock.now()
    ()
  }
}

handler Fixed: Clock {
  fn now() { 0 }
}

fn greet() {
  logger <- Logger
  logger.info("hi")
  clock <- Clock
  clock.now()
}

fn partly() {
  with Quiet { greet() }
}

fn needs_clock() {
  logger <- Logger
  with Stamped { logger.info("x") }
}

fn sibling() {
  with Stamped, Fixed { greet() }
}

fn main() {
  with Quiet, Fixed { greet() }
}
"#
    ));
}

/// Handlers in the same `with` depending on each other's effects form a cycle (E4101).
#[test]
fn handler_cycles() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Ping {
  fn ping() -> ()
}

effect Pong {
  fn pong() -> ()
}

handler HPing: Ping {
  fn ping() {
    pong <- Pong
    pong.pong()
  }
}

handler HPong: Pong {
  fn pong() {
    ping <- Ping
    ping.ping()
  }
}

fn f() {
  ping <- Ping
  with HPing, HPong { ping.ping() }
}
"#
    ));
}

/// Capability operation types come from the effect declaration, and an operation's fails adds to
/// the call's E (spec 8.1). Named arguments use the operation's parameter names. Unknown
/// operations are E4401.
#[test]
fn operations() {
    insta::assert_snapshot!(render_effects(
        r#"
error NotFound(id: Int)

effect Users {
  fn find(id: Int) -> String fails NotFound
}

fn by_label() {
  users <- Users
  users.find(id: 1)
}

fn wrong() {
  users <- Users
  a = users.find("x")
  users.fnd(1)
}
"#
    ));
}

/// A written `uses` clause is exactly that set (spec 9.3); a larger body R is E4301. A function
/// type with `uses {}` accepts only functions without effects (spec 9.2).
#[test]
fn declared_uses() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Logger {
  fn info(msg: String) -> ()
}

effect Clock {
  fn now() -> Int
}

fn declared() -> () uses { Logger } {
  logger <- Logger
  logger.info("a")
}

fn too_many() -> () uses { Logger } {
  clock <- Clock
  clock.now()
  ()
}

fn pure_only() -> () uses {} {
  logger <- Logger
  logger.info("a")
}

fn run_pure(f: fn() -> () uses {}) { f() }

fn callers() {
  run_pure(|| ())
  logger <- Logger
  run_pure(|| logger.info("x"))
  run_pure(declared)
}
"#
    ));
}

/// The R of the guards flows into the match or escape (`[type.rules]`: `Re ∪ Rgi ∪ Rei`), and
/// from there into the function and its callers: E4301 inside a function with a written
/// `uses {}`, and at a caller with `uses {}` of a function whose guard uses the effect.
#[test]
fn guard_effects_flow_out() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Gate {
  fn open(n: Int) -> Bool
}

error Bad(n: Int)

fn fy(n: Int) -> Int fails Bad { fail Bad(n:) }

fn by_match(o: Option[Int]) -> Int {
  gate <- Gate
  o match {
    Some(x) where gate.open(x) -> x
    _ -> 0
  }
}

fn by_escape() -> Int {
  gate <- Gate
  fy(1) escape {
    Bad(n:) where gate.open(n) -> n
    Bad(_) -> 0
  }
}

fn match_declared(o: Option[Int]) -> Int uses {} {
  gate <- Gate
  o match {
    Some(x) where gate.open(x) -> x
    _ -> 0
  }
}

fn escape_declared() -> Int uses {} {
  gate <- Gate
  fy(1) escape {
    Bad(n:) where gate.open(n) -> n
    Bad(_) -> 0
  }
}

fn calls_match() -> Int uses {} {
  by_match(None)
}

fn calls_escape() -> Int uses {} {
  by_escape()
}
"#
    ));
}

/// Omitting `uses` on a function-typed parameter gives an invisible set variable that joins the
/// caller's R (spec 9.2). Lambdas enclose their body's R. Type parameters in `uses { R }`
/// (spec 9.5).
#[test]
fn hidden_and_named_sets() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Logger {
  fn info(msg: String) -> ()
}

fn apply(f: fn(Int) -> Int, x: Int) -> Int { f(x) }

fn update[A, R](x: A, f: fn(A) -> A uses { R }) -> A uses { R } { f(x) }

fn make() {
  logger <- Logger
  || logger.info("later")
}

fn callers() {
  logger <- Logger
  a = apply(|n| { logger.info("n")
  n }, 1)
  b = update(1, |n| n + 1)
  c = List.map([1], |n| logger.info("m"))
  f = make()
}

fn caller() {
  |g| g()
}
"#
    ));
}

/// Capability values can be passed as arguments, stored in data structures, and returned, as any
/// other value (`[effect.use]`).
#[test]
fn capability_values_as_values() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Logger {
  fn info(msg: String) -> ()
}

type Box(log: Int)

fn f() {
  with log = Logger {
    xs = [log]
    p = (log, 1)
    s = Some(log)
    pipe = log |> Some
    id = |x| x
    id(log)
    ()
  }
}

fn g(log: use Logger) { || log }

fn h(log: use Logger) { || log.info("closure") }
"#
    ));
}

/// The R of `main` and test functions must be empty (spec 8.3, 13.3). A const's value cannot have
/// effects (spec 5.6).
#[test]
fn closed_definitions() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Logger {
  fn info(msg: String) -> ()
}

handler Quiet: Logger {
  fn info(msg) { () }
}

const C: () = {
  logger <- Logger
  logger.info("c")
}

fn main() {
  logger <- Logger
  logger.info("main")
}

fn test_inside() {
  logger <- Logger
  with Quiet { logger.info("ok") }
}

fn test_outside() -> () uses { Logger } {
  logger <- Logger
  logger.info("t")
}
"#
    ));
}

/// `uses { Quiet, R }` mixing an effect and a set type parameter (spec 8.3, 17.4), handled like the
/// error case `fails Timeout | E` (spec 7.4). The listed effect is removed by `with` and the set
/// type parameter remains. R gets the R of the passed function minus Quiet.
#[test]
fn mixed_effect_sets() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Quiet {
  fn hush() -> ()
}

effect Logger {
  fn info(msg: String) -> ()
}

handler Silent: Quiet {
  fn hush() { () }
}

fn run[R](f: fn() -> () uses { Quiet, R }) -> () uses { R } {
  with Silent { f() }
}

fn run_rev[R](f: fn() -> () uses { R, Quiet }) -> () uses { R } {
  with Silent { f() }
}

fn run_inferred[R](f: fn() -> () uses { Quiet, R }) {
  with Silent { f() }
}

fn run_hidden(f: fn() -> ()) {
  with Silent { f() }
}

fn not_provided[R](f: fn() -> () uses { Quiet, R }) -> () uses { R } {
  f()
}

fn wrap[R](f: fn() -> () uses { R }) -> fn() -> () uses { Quiet, R } {
  || {
    quiet <- Quiet
    quiet.hush()
    f()
  }
}

fn forward(g: fn() -> ()) {
  run(g)
}

fn callers() {
  logger <- Logger
  quiet <- Quiet
  a = run(|| {
    quiet.hush()
    logger.info("x")
  })
  b = run(|| quiet.hush())
  c = run(|| ())
  d = run_hidden(|| quiet.hush())
  e = run(wrap(|| logger.info("y")))
}
"#
    ));
}

/// A local fn encloses its body's R in its type, and the R surfaces where it is called. A written
/// `uses` is enforced as for a top-level fn (E4301). A local fn can return a capability value as
/// a fn can (`[fn.local]`, `[effect.use]`).
#[test]
fn local_fn_effects() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Log {
  fn info(msg: String) -> ()
}

fn inferred() {
  fn say(m: String) {
    log <- Log
    log.info(m)
  }
  say("a")
}

fn never_called() -> Int {
  fn say(m: String) {
    log <- Log
    log.info(m)
  }
  1
}

fn declared() uses { Log } {
  fn say(m: String) -> () uses { Log } {
    log <- Log
    log.info(m)
  }
  say("a")
}

fn undeclared() {
  fn say(m: String) -> () uses {} {
    log <- Log
    log.info(m)
  }
  say("a")
}

fn returns_capability(log: use Log) {
  fn get() {
    log
  }
  get()
}
"#
    ));
}

/// The written `uses` of a local fn is enforced also when its parameters have sets of their own:
/// the capability set of a parameter `use E` and the R of a function parameter whose `uses` is
/// omitted. Those sets are part of the declared R, and they hold what the calls pass, not the
/// effects the body uses by name (E4301 at the call in the body, not where the local fn is
/// called). Calls through the parameters are allowed, and the sets of the parameters of a local
/// fn returned from a fn without a return type are generalized. A local fn that writes `-> T`
/// but not `uses` still has its R inferred (`[fn.local]`, `[type.inference]`).
#[test]
fn local_fn_declared_uses_with_parameter_sets() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Db {
  fn query(s: String) -> Int
}

effect Clock {
  fn now() -> Int
}

handler FakeDb: Db {
  fn query(s) { 1 }
}

fn use_db() -> Int uses { Db } {
  d <- Db
  d.query("a")
}

fn capability_of_the_effect(c: use Db) -> Int uses { Clock } {
  fn step(x: use Db) -> Int uses { Clock } {
    use_db() + x.query("b")
  }
  step(c)
}

fn capability_of_another_effect(c: use Clock) -> Int {
  fn step(x: use Clock) -> Int uses { Clock } {
    use_db() + x.now()
  }
  step(c)
}

fn function_parameter() -> Int uses { Clock } {
  fn step(f: fn() -> Int) -> Int uses { Clock } {
    use_db() + f()
  }
  step(|| 1)
}

fn through_the_parameters(c: use Db) -> Int uses { Db } {
  with d = FakeDb {
    fn step(x: use Db, f: fn() -> Int) -> Int uses {} {
      x.query("c") + f()
    }
    step(c, || use_db()) + step(d, || 2)
  }
}

fn returns_declared() {
  fn step(g: fn() -> Int, f: fn() -> Int) -> Int uses {} {
    g() + f()
  }
  step
}

fn calls_returned() -> Int uses { Db } {
  s = returns_declared()
  s(|| 1, || use_db())
}

fn fails_declared_uses_inferred() -> Int uses { Db } {
  fn step() -> Int {
    use_db()
  }
  step()
}
"#
    ));
}

/// An effect declared in source has at least one operation (E4010, `[effect.decl]`). A label has
/// the operations of the effect it stands for.
#[test]
fn effect_without_operations() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Marker {}

effect Console {
  fn print(text: String) -> ()
}

effect Audit of Console
"#
    ));
}

/// A reference from another definition of the same group to a fn whose E or R is inferred places
/// the referenced fn's type parameters and invisible sets in that E and R with the arguments of
/// the reference (spec 9.3, issue #684). `b` and `d` list their type parameters in a different
/// order from `a` and `c`, so an index of `a` or `c` taken as is would name another parameter of
/// `b` or `d`, or none.
#[test]
fn group_references_place_inferred_sets() {
    let src = r#"
fn a[A](x: A, f: fn(A) -> Bool, n: Int) -> Bool {
  if n == 0 { f(x) } else { b(0, x, f, n - 1) }
}

fn b[B, A](y: B, x: A, f: fn(A) -> Bool, n: Int) -> Bool {
  a(x, f, n)
}

fn c[A](x: A, f: fn(A) -> Bool, n: Int) {
  if n == 0 { f(x) } else { d(0, x, f, n - 1) }
}

fn d[B, A](y: B, x: A, f: fn(A) -> Bool, n: Int) {
  c(x, f, n)
}
"#;
    let (program, module, resolve_diagnostics) = resolve_main(src);
    assert_eq!(resolve_diagnostics, []);
    let types = crate::common::check_program(&program);
    let cons = &types.ty_table.cons;
    let sig = |name: &str| {
        let (def, _) = program
            .defs
            .iter()
            .find(|(_, d)| d.module == DefModule::Source(module) && d.name == name)
            .unwrap();
        types
            .sigs
            .get(def)
            .unwrap()
            .scheme
            .display(cons)
            .to_string()
    };
    assert!(types.diags.is_empty(), "{:?}", types.diags);
    assert_eq!(
        sig("b"),
        "∀ B, A, E(f), R(f). fn(B, A, fn(A) -> Bool fails E(f) uses { R(f) }, Int) -> Bool fails E(f) uses { R(f) }"
    );
    assert_eq!(
        sig("d"),
        "∀ B, A, E(f), R(f). fn(B, A, fn(A) -> Bool fails E(f) uses { R(f) }, Int) -> Bool fails E(f) uses { R(f) }"
    );
}

/// `[effect.use]`, `[type.rules]`: a call through an effect alias adds E to
/// the R of the innermost function that contains it, a closure or a local fn included. A `with`
/// around the closure removes E only from the R of its own body; the closure's type keeps it.
/// `x.op` without a call is a function value whose R contains E.
#[test]
fn effect_aliases_in_closures() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Greeter {
  fn greet(s: String) -> String
}

handler Plain: Greeter {
  fn greet(s) { "plain #{s}" }
}

fn made_inside() -> fn(String) -> String uses { Greeter } {
  with Plain {
    g <- Greeter
    |s| g.greet(s)
  }
}

fn in_place() -> fn(String) -> String uses { Greeter } {
  greeter <- Greeter
  with Plain { |s| greeter.greet(s) }
}

fn op_value() -> fn(String) -> String uses { Greeter } {
  with Plain {
    g <- Greeter
    g.greet
  }
}

fn local() -> String {
  with Plain {
    fn go(s: String) -> String {
      g <- Greeter
      g.greet(s)
    }
    go("x")
  }
}
"#
    ));
}

/// A loop expression is not a function value: its R is part of the R of the enclosing body, the
/// `with` around it provides its handlers, and a written `uses` is enforced (E4301,
/// `[fn.loop]`, `[effect.with]`).
#[test]
fn loop_effects() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Log {
  fn info(msg: String) -> ()
}

handler Quiet: Log {
  fn info(msg) { () }
}

fn inferred(n: Int) {
  loop go(i: n) {
    log <- Log
    log.info("x")
    if i > 0 { go(i - 1) } else { () }
  }
}

fn provided(n: Int) {
  with Quiet {
    loop go(i: n) {
      log <- Log
      log.info("x")
      if i > 0 { go(i - 1) } else { () }
    }
  }
}

fn undeclared(n: Int) {
  with Quiet {
    loop go(i: n) -> () uses {} {
      log <- Log
      log.info("x")
    }
  }
}
"#
    ));
}

/// An effect set that contains itself through the type argument of one of its effects has no
/// finite type (E3002): `A = fn() -> Bool uses { Sink[A] }` (#1124). `no_with` has one, since the
/// function `g` itself does not need the Sink that the other argument needs.
#[test]
fn set_containing_itself() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Sink[A] {
  fn put(value: A) -> Bool
}

fn put_it[A](x: A) -> Bool uses { Sink[A] } {
  s <- Sink[A]
  s.put(x)
}

fn use_same[A](x: A, y: A) -> Bool uses { Sink[A] } {
  put_it(x)
  put_it(y)
}

fn change[A](x: A, f: fn(A) -> A) -> A { f(x) }

fn wrapped() {
  g = || False
  change(g, |f| || put_it(f))
}

fn no_with() {
  g = || False
  use_same(g, || put_it(g))
}
"#
    ));
}

/// A function value can be used where a larger E or R is expected (`[type.rules]`), whether it is
/// a name, the result of a call or a field, and in any order of the arguments. Only that use gets
/// the larger set: `reused` calls `f` where there is no Clock.
#[test]
fn uses_of_a_function_value_widen_apart() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Clock {
  fn now() -> Int
}

effect Name {
  fn name() -> String
}

handler Fixed: Clock {
  fn now() { 7 }
}

handler Ann: Name {
  fn name() { "Ann" }
}

error Oops

type Job(run: fn() -> Int)

fn now() -> Int uses { Clock } {
  clock <- Clock
  clock.now()
}

fn oops() -> Int fails Oops { fail Oops }

fn one() -> fn() -> Int { || 1 }

fn work(job: Job) -> fn() -> Int { job.run }

fn pair[A](a: A, b: A) -> (A, A) { (a, b) }

fn named() {
  f = one()
  (pair(f, now), pair(f, oops))
}

fn called() { (pair(one(), now), pair(now, one()), pair(one(), oops)) }

fn fields(job: Job) { (pair(job.run, now), pair(job.work(), now)) }

fn branches(b: Bool) { pair(if b { one() } else { now }, oops) }

fn listed() { [one(), now, oops] }

fn inside(b: Bool) { if b { [(one(), 1)] } else { [(now, 2)] } }

fn inside_a_name(b: Bool) {
  fs = [one()]
  gs = (one(), 1)
  (if b { fs } else { [now] }, [gs, (oops, 2)])
}

fn makers() { [|| one(), || now] }

fn or_default() { Some(one()).or(now) }

fn reused() -> Int {
  f = || 1
  with Fixed { _ = pair(f, now) }
  with Ann { f() }
}
"#
    ));
}

/// The effects that the tests about the sets inside `State[fn() -> Int uses { .. }]` use.
const FUNCTION_STATE: &str = r#"
import Std.State.{State}

effect Clock {
  fn now() -> Int
}

fn read() -> Int uses { Clock } {
  clock <- Clock
  clock.now()
}

fn put[A](value: A) -> () uses { State[A] } {
  st <- State[A]
  st.set(value)
}
"#;

/// Where a definition of a group refers to another, the sets inside the type arguments of its
/// effects (`State[fn() -> Int uses { .. }]`) are those that this one has, with the arguments of the
/// reference: also when they come from the referring one, are inside one another, or are of an effect
/// that a `with` on the way provides.
#[test]
fn sets_inside_effects_of_a_group() {
    insta::assert_snapshot!(render_effects(&format!(
        r#"{FUNCTION_STATE}
fn plan[T](x: T, n: Int) {{
  put(|| finish(x, n))
}}

fn finish[T](x: T, n: Int) -> Int {{
  if n <= 0 {{ read() }} else {{
    with State(|| read()) {{
      plan(x, n - 1)
      0
    }}
  }}
}}

fn first[T](x: T) {{ put(|| second(x)) }}

fn second[T](x: T) -> Int {{
  put(|| third(x))
  1
}}

fn third[T](x: T) -> Int {{
  put(|| read())
  _ = || first(x)
  2
}}

fn passed[T](x: T, f: fn() -> Int) -> Int {{
  put(|| f())
  _ = || passes(x)
  3
}}

fn passes[T](x: T) -> Int {{
  with State(|| read()) {{ passed(x, || read()) }}
}}
"#
    )));
}

/// The same where the sets of a group are solved again (`body/nested.rs`) and the one inside a type
/// argument, the one of `both`, comes out in another order.
#[test]
fn sets_inside_effects_of_a_group_in_another_order() {
    insta::assert_snapshot!(render_effects(&format!(
        r#"{FUNCTION_STATE}
fn both[T](x: T) -> () uses {{ State[String], State[T] }} {{
  put("a")
  put(x)
}}

fn first[T](x: T, n: Int) -> () {{
  put(|| both(x))
  with State(|| ()) {{ second(x, n) }}
}}

fn second[T](x: T, n: Int) -> () {{
  if n > 0 {{ put(|| first(x, n - 1)) }}
}}
"#
    )));
}

/// Like `set_containing_itself`, where the set goes through references between definitions of a
/// group: as it is, as the set of a function that one passes to another, also when that one puts it
/// two levels deep, and as the set of a function taken from a `State`. One definition can also have
/// such a set without the others.
#[test]
fn sets_containing_themselves_in_a_group() {
    insta::assert_snapshot!(render_effects(&format!(
        r#"{FUNCTION_STATE}
fn even[T](x: T) -> Int {{
  put(|| odd(x))
  0
}}

fn odd[T](x: T) -> Int {{ even(x) }}

fn again[T](x: T) -> Int {{
  put(|| again(x))
  _ = || asks(x)
  0
}}

fn asks[T](x: T) -> Int {{ again(x) }}

fn keep[T](x: T, f: fn() -> Int) -> Int {{
  put(|| f())
  _ = || pass(x)
  0
}}

fn pack[T](x: T) -> Int {{
  put(|| pass(x))
  0
}}

fn pass[T](x: T) -> Int {{ keep(x, || pack(x)) }}

fn keep_deep[T](x: T, f: fn() -> Int) -> Int {{
  put(|| {{
    put(|| f())
    0
  }})
  _ = || pass_deep(x)
  0
}}

fn pack_deep[T](x: T) -> Int {{
  put(|| pass_deep(x))
  0
}}

fn pass_deep[T](x: T) -> Int {{ keep_deep(x, || pack_deep(x)) }}

effect Cell[A] {{
  fn hold(value: A) -> ()
}}

fn hold[A](value: A) -> () uses {{ Cell[A] }} {{
  c <- Cell[A]
  c.hold(value)
}}

fn get[A]() -> A uses {{ State[A] }} {{
  st <- State[A]
  st.get()
}}

fn starts[T](x: T) -> Int {{
  put(|| goes_on(x))
  0
}}

fn goes_on[T](x: T) -> Int {{ takes(x) }}

fn takes[T](x: T) -> Int {{
  with State(|| 0) {{
    _ = starts(x)
    f = get()
    hold(|| f())
  }}
  0
}}
"#
    )));
}

/// The effect of `pair` makes the type of `f` contain itself in `single`, and has the set of
/// `single` in its own type arguments. It is not placed again once these have no end, and the set
/// that would then be finite is still reported.
#[test]
fn set_containing_itself_by_an_effect_with_it() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Both[A, B] {
  fn both(a: A, b: B) -> ()
}

effect Cell[A] {
  fn hold(value: A) -> ()
}

handler Keep[A, B](kept: A): Both[A, B] {
  init(kept: A) { Self(kept:) }

  fn both(a, b) { () }
}

fn both[A, B](a: A, b: B) -> () uses { Both[A, B] } {
  e <- Both[A, B]
  e.both(a, b)
}

fn hold[A](value: A) -> () uses { Cell[A] } {
  c <- Cell[A]
  c.hold(value)
}

fn pair[T](x: T) -> () { both(x, || single()) }

fn single() -> Int {
  f = Some(|| 5)
  hold(f)
  g = Some(|| {
    hold(f)
    1
  })
  with Keep[Option[fn() -> Int], fn() -> Int](g) { pair(f) }
  0
}
"#
    ));
}

/// An effect that two set parameters can take goes into the one that has it already (`[type.rules]`).
/// Whether the effect of `puts` is the same one depends on the set inside it, which is solved with
/// the others of the group. In the second program, the group has a set inside itself too.
#[test]
fn sets_inside_effects_for_one_of_several_parameters_in_a_group() {
    let src = |next: &str| {
        format!(
            r#"{FUNCTION_STATE}
effect Cell[A] {{
  fn hold(value: A) -> ()
}}

fn split[A, B](
  f: fn() -> () uses {{ A, B }},
  g: fn() -> () uses {{ B }},
  h: fn() -> () fails {{}} uses {{ A }},
) -> () uses {{ Cell[fn() -> () uses {{ A }}] }} {{
  _ = (f, g)
  c <- Cell[fn() -> () uses {{ A }}]
  c.hold(h)
}}

fn kept() -> () uses {{ State[fn() -> Int uses {{ Clock }}] }} {{ put(read) }}

fn splits[T](x: T) -> Int {{
  split(kept, || puts(x), || ())
  0
}}

fn puts[T](x: T) -> () {{ put(|| ticks(x)) }}

fn ticks[T](x: T) -> Int {{ reads(x) }}

fn reads[T](x: T) -> Int {{
  _ = || {next}(x)
  read()
}}
"#
        )
    };
    insta::assert_snapshot!(render_effects(&src("splits")));

    let again = r#"
fn again[T](x: T) -> Int {
  put(|| again_too(x))
  splits(x)
}

fn again_too[T](x: T) -> Int { again(x) }
"#;
    insta::assert_snapshot!(render_effects(&(src("again") + again)));
}

/// The sets of a group inside one another, 30 levels.
#[test]
fn sets_inside_many_sets_of_a_group() {
    let mut src = FUNCTION_STATE.to_string();
    for i in 0..30 {
        let next = i + 1;
        src += &format!("\nfn f{i}[T](x: T) -> Int {{\n  put(|| f{next}(x))\n  0\n}}\n");
    }
    src += "\nfn f30[T](x: T) -> Int {\n  _ = || f0(x)\n  read()\n}\n";
    let rendered = render_effects(&src);
    let of = |name: &str| {
        let line = rendered
            .lines()
            .find(|l| l.starts_with(&format!("{name}: ")));
        line.unwrap_or_else(|| panic!("`{name}` is not in\n{rendered}"))
    };
    assert_eq!(of("f0").matches("State[").count(), 30);
    assert_eq!(of("f29").matches("State[").count(), 1);
}

/// An annotated parameter of an anonymous function follows the contravariant direction of function
/// parameters for `uses` (`[type.rules]`, `[type.fn]`): an omitted `uses` receives the expected
/// parameter's effects, a narrower `uses` is E4301, and a wider `uses` is accepted.
#[test]
fn lambda_param_annotation_uses() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Log {
  fn log(msg: String) -> ()
}

handler Quiet: Log {
  fn log(msg) { () }
}

fn feed_log(f: fn(fn() -> () uses { Log }) -> ()) {
  f(|| {
    log <- Log
    log.log("hi")
  })
}

fn feed_pure(f: fn(fn() -> () uses {}) -> () uses { Log }) -> () uses { Log } {
  f(|| ())
}

fn main() {
  feed_log(|g: fn() -> ()| g())
}

fn omitted_propagates_handled() -> () {
  with Quiet {
    feed_log(|g: fn() -> ()| g())
  }
}

fn narrower_rejected() -> () uses { Log } {
  feed_log(|g: fn() -> () uses {}| g())
}

fn wider_accepted() -> () uses { Log } {
  feed_pure(|g: fn() -> () uses { Log }| g())
}

fn wider_accepted_via_binding() -> () uses { Log } {
  h = |g: fn() -> () uses { Log }| g()
  feed_pure(h)
}
"#
    ));
}

/// In a function type inside a type argument of an effect, omitted `fails` and `uses` are empty
/// (`[effect.decl]`), and type arguments are equal, not contained (`[type.rules]`). The sets of
/// the function that the body gives are compared with those of a declared `uses` too, whether the
/// type argument is known from the call or only once the sets are solved. The mistake is reported
/// at the expression that requires the effect.
#[test]
fn sets_inside_the_type_arguments_of_a_declared_effect() {
    insta::assert_snapshot!(render_effects(
        r#"
error Oops

effect Cell[A] {
  fn get() -> A
  fn put(value: A) -> ()
}

effect Clock {
  fn now() -> Int
}

fn put[A](value: A) -> () uses { Cell[A] } {
  cell <- Cell[A]
  cell.put(value)
}

fn now() -> Int uses { Clock } {
  clock <- Clock
  clock.now()
}

fn oops() -> Int fails Oops { fail Oops }

fn needs_clock() -> () uses { Cell[fn() -> Int] } {
  _ = 1
  put(|| now())
}

fn may_fail() -> () uses { Cell[fn() -> Int] } { put(|| oops()) }

fn named() -> () uses { Cell[fn() -> Int] } { put(oops) }

fn parameter(f: fn() -> Int) -> () uses { Cell[fn() -> Int] } { put(f) }

fn in_a_list() -> () uses { Cell[List[fn(Int) -> Int]] } { put([|n| n + now()]) }

fn inferred() { put(|| now()) }

fn through_inferred() -> () uses { Cell[fn() -> Int] } { inferred() }

fn pure() { put(|| 5) }

fn needs_less() -> () uses { Cell[fn() -> Int uses { Clock }] } { pure() }

fn local() {
  fn install() -> () uses { Cell[fn() -> Int] } { put(|| now()) }
  install()
}

fn read() -> Int uses { Cell[fn() -> Int] } {
  cell <- Cell[fn() -> Int]
  f = cell.get()
  f()
}

fn reads_what_fails() -> Int uses { Cell[fn() -> Int fails Oops] } { read() }

fn run(f: fn() -> () uses { Cell[fn() -> Int] }) -> () uses { Cell[fn() -> Int] } { f() }

fn argument() { run(|| put(|| now())) }

trait Installs {
  fn install(self) -> () uses { Cell[fn() -> Int] }
}

impl Int: Installs {
  fn install(self) { put(|| self + now()) }
}

fn fits() -> () uses { Cell[fn() -> Int] } { put(|| 5) }

fn fits_what_fails() -> () uses { Cell[fn() -> Int fails Oops] } {
  put(|| 5)
  put(|| oops())
  put(oops)
}

fn fits_its_sets[E, R](f: fn() -> Int fails E uses { R }) -> () uses {
  Cell[fn() -> Int fails E uses { R }]
} {
  put(f)
  put(|| f() + 1)
}
"#
    ));
}

/// The type argument of an effect that a body requires can be determined only by the declared
/// `uses` (`Slot[A]` for `taken()`). The sets that come with the type are compared as well: what
/// is taken out of one effect fits the other only with equal sets.
#[test]
fn sets_of_a_type_that_the_declared_uses_determines() {
    insta::assert_snapshot!(render_effects(
        r#"
error Late

error Oops

effect Cell[A] {
  fn put(value: A) -> ()
}

effect Slot[A] {
  fn take() -> A
}

effect Clock {
  fn now() -> Int
}

fn put[A](value: A) -> () uses { Cell[A] } {
  cell <- Cell[A]
  cell.put(value)
}

fn taken[A]() -> A uses { Slot[A] } {
  slot <- Slot[A]
  slot.take()
}

fn moved() -> () uses { Cell[fn() -> Int], Slot[fn() -> Int uses { Clock }] } {
  f = taken()
  put(f)
}

fn moved_in_a_list() -> () uses { Cell[List[fn() -> Int]], Slot[fn() -> Int uses { Clock }] } {
  put([taken()])
}

fn may_fail_otherwise() -> () uses { Cell[fn() -> Int fails Late], Slot[fn() -> Int fails Oops] } {
  put(taken())
}

fn fits() -> () uses { Cell[fn() -> Int uses { Clock }], Slot[fn() -> Int uses { Clock }] } {
  put(taken())
}
"#
    ));
}

/// With several effects that differ only in the sets inside their type arguments, a function goes
/// into the one with its own sets, or else into one that it can be used in, whichever is written
/// first.
#[test]
fn sets_that_fit_one_of_several_declared_effects() {
    insta::assert_snapshot!(render_effects(&format!(
        r#"{FUNCTION_STATE}
error Oops

fn oops() -> Int fails Oops {{ fail Oops }}

fn smaller_first() -> () uses {{ State[fn() -> Int], State[fn() -> Int uses {{ Clock }}] }} {{
  put(|| 5)
  put(read)
}}

fn larger_first() -> () uses {{ State[fn() -> Int uses {{ Clock }}], State[fn() -> Int] }} {{
  put(|| 5)
  put(read)
}}

fn one_is_larger() -> () uses {{
  State[fn() -> Int fails Oops],
  State[fn() -> Int fails Oops uses {{ Clock }}],
}} {{
  put(read)
}}

fn in_a_list() -> () uses {{
  State[List[fn() -> Int]],
  State[List[fn() -> Int fails Oops]],
}} {{
  put([|| 5, oops])
}}

fn other_types() -> () uses {{ State[Int], State[fn() -> Int], State[fn(Int) -> Int] }} {{
  put(1)
  put(|n| n + read())
}}

fn none() -> () uses {{ State[fn() -> Int], State[fn() -> Int fails Oops] }} {{ put(read) }}
"#
    )));
}

/// The same where a definition of a group passes the function. What `picks` passes is known once the
/// references between the definitions are solved. When the sets of a group are solved again
/// (`body/nested.rs`), as for `outer`, a function goes into the effect written first each time.
#[test]
fn sets_that_fit_one_of_several_effects_in_a_group() {
    insta::assert_snapshot!(render_effects(&format!(
        r#"{FUNCTION_STATE}
fn smaller_first(
  f: fn() -> () uses {{ State[fn() -> Int], State[fn() -> Int uses {{ Clock }}] }},
) -> () {{ _ = f }}

fn larger_first(
  f: fn() -> () uses {{ State[fn() -> Int uses {{ Clock }}], State[fn() -> Int] }},
) -> () {{ _ = f }}

fn picks[T](x: T) -> Int {{
  smaller_first(|| put(|| ticks(x)))
  0
}}

fn ticks[T](x: T) -> Int {{
  _ = || picks(x)
  read()
}}

fn outer[T](x: T) -> Int {{
  put(|| inner(x))
  0
}}

fn inner[T](x: T) -> Int {{
  g = || put(|| 5)
  larger_first(g)
  g()
  later(x)
}}

fn later[T](x: T) -> Int {{ more(x) }}

fn more[T](x: T) -> Int {{
  _ = || outer(x)
  read()
}}
"#
    )));
}

/// The sets of a function whose type is determined after its use are not made larger: `f` is what
/// `State[fn() -> Int]` has. With its type written, each use of it can be.
#[test]
fn sets_of_a_function_of_a_declared_effect_joined_with_another() {
    insta::assert_snapshot!(render_effects(&format!(
        r#"{FUNCTION_STATE}
fn get[A]() -> A uses {{ State[A] }} {{
  st <- State[A]
  st.get()
}}

fn written(b: Bool) -> Int uses {{ State[fn() -> Int], Clock }} {{
  f: fn() -> Int = get()
  g = if b {{ f }} else {{ read }}
  g()
}}

fn not_written(b: Bool) -> Int uses {{ State[fn() -> Int], Clock }} {{
  f = get()
  g = if b {{ f }} else {{ read }}
  g()
}}
"#
    )));
}

/// A capability that leaves the `with` that made it through a set inside the type arguments of a
/// declared effect. It is reported as that (E4405), and not again as sets that do not fit.
#[test]
fn a_capability_leaves_through_a_declared_effect() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Cell[A] {
  fn put(value: A) -> ()
}

effect Counter {
  fn next() -> Int
}

handler One: Counter {
  fn next() { 1 }
}

fn put[A](value: A) -> () uses { Cell[A] } {
  cell <- Cell[A]
  cell.put(value)
}

fn run(f: fn() -> () uses { Cell[fn() -> Int] }) -> () uses { Cell[fn() -> Int] } { f() }

fn leaves() -> () uses { Cell[fn() -> Int] } {
  with c = One { put(|| c.next()) }
}

fn leaves_in_an_argument() {
  run(|| {
    with c = One { put(|| c.next()) }
  })
}
"#
    ));
}
