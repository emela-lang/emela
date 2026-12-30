//! The host effect Io, pure external functions, and the constraint Pure (`[effect.host-access]`,
//! `[ext.decl]`, `[ext.call]`, `[type.effect-bound]`).

use super::render_effects;

/// `[ext.call]`: what each external function adds to R. A `pure fn` adds nothing, and neither does
/// `uses {}` (W5001), except on a `suspend fn`. The functions an external function returns have
/// Io, and not Async, as they have External. The handler of the module removes External, not Io,
/// and `main` provides Io.
#[test]
fn external_functions_add_io() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Log {
  fn info(msg: String) -> ()
}

@external(js, "./h.mjs", "write")
fn host_write(s: String) -> ()

@external(js, "./h.mjs", "read")
fn host_read(path: String) -> String uses { ProcessHost }

@external(js, "./h.mjs", "wait")
suspend fn wait() -> ()

@external(js, "./h.mjs", "waitEmpty")
suspend fn wait_empty() -> () uses {}

@external(js, "./h.mjs", "waitBack")
suspend fn wait_back() -> (fn(String) -> ()) uses { ProcessHost }

@external(js, "./h.mjs", "fold")
pure fn fold_case(s: String) -> String

@external(js, "./h.mjs", "old")
fn old_fold(s: String) -> String uses {}

@external(js, "./h.mjs", "back")
fn take_back() -> fn(String) -> ()

@external(js, "./h.mjs", "pureBack")
pure fn pure_back() -> fn(String) -> ()

handler FileLog: Log {
  fn info(msg) { host_write(msg) }
}

fn greet() {
  with FileLog {
    log <- Log
    log.info("x")
  }
}

fn folded() { old_fold(fold_case("X")) }

fn main() { greet() }
"#
    ));
}

const RANDOM: &str = r#"
@external(js, "./h.mjs", "randomInt")
fn random_int() -> Int

effect Dice {
  fn roll() -> Int
}

handler HostDice: Dice {
  fn roll() { random_int() }
}

fn roll() -> Int {
  with HostDice {
    dice <- Dice
    dice.roll()
  }
}
"#;

/// `[effect.host-access]`: the places that ask for a pure function do not take one that reaches
/// the host (E4301), with where Io comes from. A handler for Io is E4003, and `use Io` E4402.
#[test]
fn io_is_not_removed() {
    insta::assert_snapshot!(render_effects(&format!(
        r#"import Std.State.{{State}}
{RANDOM}
const ROLLED: Int = roll()

const OPENED: Int = with HostDice {{
  dice <- Dice
  dice.roll()
}}

trait Sized {{
  fn size(self) -> Int
}}

type Box(n: Int)

impl Box: Sized {{
  fn size(self) {{ roll() }}
}}

handler Loaded(n: Int): Dice {{
  init(n: Int) {{ Self(n:) }}
  fn roll() {{ self.n }}
}}

layer Chosen {{
  Loaded(n: roll())
}}

fn declared() -> Int uses {{ Io }} {{ roll() }}

fn undeclared() -> Int uses {{}} {{ roll() }}

fn async_only() -> Int uses {{ Async }} {{ roll() }}

fn value() {{
  f: fn() -> Int uses {{}} = || roll()
  f()
}}

fn updated() {{
  State.run(0, || {{
    st <- State[Int]
    st.update(|_| roll())
  }})
}}

handler Host: Io {{
}}

fn grab() {{ use Io }}

fn main() uses {{}} {{ roll() }}
"#
    )));
}

/// `[effect.host-access]`: the note names the item of the innermost with whose handler requires
/// Io: the handler after `by`, the handler of a named item, or the layer; or the function called,
/// or `this call` for a callee without a name.
#[test]
fn where_io_comes_from() {
    insta::assert_snapshot!(render_effects(&format!(
        r#"
{RANDOM}
effect Loaded of Dice

layer Live {{
  HostDice
}}

fn by() -> Int uses {{}} {{
  with Loaded by HostDice {{
    dice <- Loaded
    dice.roll()
  }}
}}

fn named() -> Int uses {{}} {{
  with d = HostDice {{ d.roll() }}
}}

fn layered() -> Int uses {{}} {{
  with Live() {{
    dice <- Dice
    dice.roll()
  }}
}}

fn param(f: fn() -> Int uses {{ Io }}) -> Int uses {{}} {{ f() }}

type Roller(run: fn() -> Int uses {{ Io }})

fn field(r: Roller) -> Int uses {{}} {{ r.run() }}

fn unnamed(r: Roller) -> Int uses {{}} {{ (if True {{ r.run }} else {{ r.run }})() }}

fn rolled(r: Roller) -> Int uses {{ Io }} {{ roll() }}

fn method(r: Roller) -> Int uses {{}} {{ r.rolled() }}

fn printed() -> Int uses {{}} {{ 1 |> dbg }}
"#
    )));
}

/// `[api.prelude]`: `dbg` has Io in its R, so a const, a function with a written uses clause and
/// an impl of a trait function cannot call it without Io (E4301).
#[test]
fn dbg_has_io() {
    insta::assert_snapshot!(render_effects(
        r#"
const SHOWN: Int = dbg(1)

fn written() -> Int uses {} { dbg(1) }

fn with_io() -> Int uses { Io } { dbg(1) }

trait Sized {
  fn size(self) -> Int
}

type Box(n: Int)

impl Box: Sized {
  fn size(self) { dbg(self.n) }
}

fn main() {
  _ = dbg(with_io())
}
"#
    ));
}

/// `[ext.call]`, `[ext.decl]`: the uses clause of an external function has host kinds only (E5002),
/// a pure fn has none (E5002), and `uses {}` is W5001 except on a `suspend fn`.
#[test]
fn external_uses() {
    insta::assert_snapshot!(render_effects(
        r#"
@external(js, "./x.mjs", "a")
fn a() -> () uses { Io }

@external(js, "./x.mjs", "b")
fn b() -> () uses { External, ProcessHost }

@external(js, "./x.mjs", "c")
pure fn c() -> () uses { ProcessHost }

@external(js, "./x.mjs", "d")
pure fn d() -> () uses {}

@external(js, "./x.mjs", "e")
fn e() -> () uses {}

@external(js, "./x.mjs", "f")
suspend fn f() -> () uses {}

@external(js, "./x.mjs", "g")
suspend fn g() -> () uses { Async }

@external(js, "./x.mjs", "h")
fn h() -> () uses { Async, ProcessHost }

@external(js, "./x.mjs", "i")
pure fn i() -> () uses { Async }
"#
    ));
}

/// `[effect.async]`: a set with Async has Io, in a uses clause, a function type and the type
/// arguments of a built-in effect. Io is not shown next to Async, and a call that adds both is
/// E4301 for Async alone. Io does not have Async.
#[test]
fn async_has_io() {
    insta::assert_snapshot!(render_effects(
        r#"
import Std.Task.{Tasks}

@external(js, "./x.mjs", "wait")
suspend fn host_wait() -> Int

@external(js, "./x.mjs", "say")
fn host_say() -> Int

effect Host {
  suspend fn wait() -> Int
}

effect Voice {
  fn say() -> Int
}

handler JsHost: Host {
  fn wait() { host_wait() }
}

handler JsVoice: Voice {
  fn say() { host_say() }
}

fn wait() {
  with JsHost {
    host <- Host
    host.wait()
  }
}

fn say() {
  with JsVoice {
    voice <- Voice
    voice.say()
  }
}

fn both() { wait() + say() }

fn declared() -> Int uses { Async } { wait() + say() }

fn takes(f: fn() -> Int uses { Async }) -> Int uses { Async } { f() }

fn gives() { takes(|| say()) + takes(|| wait()) }

fn starts(tasks: use Tasks[{}, { Async }]) { tasks.start(|| say()) }

fn io_only() -> Int uses { Io } { wait() }

fn nothing() -> Int uses {} { wait() }

fn takes_io(f: fn() -> Int uses { Io }) -> Int uses { Io } { f() }

fn too_much() { takes_io(|| wait()) }
"#
    ));
}

/// `[type.effect-bound]`: a set given to `R: Pure` has host kinds only (E4302). An effect that is
/// not Immediate is reported for Pure too, a Pure set satisfies Immediate, and an Immediate one
/// does not satisfy Pure. Pure on another type parameter is E4304, and an impl of it E3312.
#[test]
fn pure_sets() {
    insta::assert_snapshot!(render_effects(&format!(
        r#"
{RANDOM}
@external(js, "./x.mjs", "wait")
suspend fn wait() -> Int

@external(js, "./x.mjs", "home")
fn home() -> Int uses {{ ProcessHost }}

fn twice[R: Pure](f: fn() -> Int uses {{ R }}) -> Int uses {{ R }} {{ f() + f() }}

fn now[R: Immediate](f: fn() -> Int uses {{ R }}) -> Int uses {{ R }} {{ f() }}

fn kinds(f: fn() -> Int uses {{ ProcessHost }}) {{ twice(f) }}

fn rolled() {{ twice(roll) }}

fn asked() {{
  dice <- Dice
  twice(|| dice.roll())
}}

fn waited() {{ twice(wait) }}

fn waited_and_rolled() {{ twice(|| wait() + roll()) }}

fn both() {{
  dice <- Dice
  twice(|| roll() + dice.roll())
}}

fn captured(d: use Dice) {{ twice(|| d.roll()) }}

fn passes[R: Pure](f: fn() -> Int uses {{ R }}) -> Int uses {{ R }} {{ now(f) + twice(f) }}

fn immediate[R: Immediate](f: fn() -> Int uses {{ R }}) -> Int uses {{ R }} {{ twice(f) }}

fn inferred(f: fn() -> Int) {{ twice(f) }}

fn on_type[A: Pure](a: A) -> A {{ a }}

type Box(n: Int)

impl Box: Pure {{
}}
"#
    )));
}

/// `[type.effect-bound]`, `[ext.boundary]`: a callback of a pure fn is Pure (E4302), also when the
/// function is declared with `uses {}`. What is reported already is not reported again: an effect
/// of the program and a capability without `@borrowed` (E5003), and an effect that is not
/// Immediate (E4302 for Immediate).
#[test]
fn callbacks_of_pure_fns() {
    insta::assert_snapshot!(render_effects(&format!(
        r#"
{RANDOM}
@external(js, "./x.mjs", "wait")
suspend fn wait() -> Int

@external(js, "./x.mjs", "sort")
pure fn sort_with(f: fn() -> Int) -> Int

@external(js, "./x.mjs", "sortBy")
pure fn sort_by(@borrowed f: fn() -> Int) -> Int

@external(js, "./x.mjs", "old")
fn sort_old(f: fn() -> Int) -> Int uses {{}}

@external(js, "./x.mjs", "each")
fn each(f: fn() -> Int) -> Int

fn plain() {{ sort_with(|| 1) }}

fn io() {{ sort_with(roll) }}

fn external() {{ sort_with(random_int) }}

fn old() {{ sort_old(roll) }}

fn allowed() {{ each(random_int) }}

fn borrowed(d: use Dice) {{ sort_by(|| d.roll()) }}

fn kept() {{
  with d = HostDice {{ sort_with(|| d.roll()) }}
}}

fn lent() {{
  with d = HostDice {{ sort_by(|| d.roll()) }}
}}

fn by_name() {{
  dice <- Dice
  sort_with(|| dice.roll())
}}

fn suspends() {{ sort_with(|| wait()) }}

fn pass[R](f: fn() -> Int uses {{ R }}) -> Int uses {{ R }} {{ sort_with(f) }}
"#
    )));
}

/// `[type.effect-bound]`: a uses clause written in a parameter type of a pure fn is Pure (E4302),
/// reported once with what else is wrong there. `@borrowed` on such a parameter is W5002, and on a
/// parameter that is not a function E5004.
#[test]
fn declared_callbacks_of_pure_fns() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Db {
  fn get() -> Int
}

@external(js, "./x.mjs", "a")
pure fn io(f: fn() -> Int uses { Io }) -> Int

@external(js, "./x.mjs", "b")
pure fn external(f: fn() -> Int uses { External }) -> Int

@external(js, "./x.mjs", "c")
pure fn waits(f: fn() -> Int uses { Async, Io }) -> Int

@external(js, "./x.mjs", "d")
pure fn db(f: fn() -> Int uses { Db }) -> Int

@external(js, "./x.mjs", "e")
pure fn set[R](f: fn() -> Int uses { R }) -> Int

@external(js, "./x.mjs", "f")
pure fn immediate[R: Immediate](f: fn() -> Int uses { R }) -> Int

@external(js, "./x.mjs", "g")
pure fn pure_set[R: Pure](f: fn() -> Int uses { R }) -> Int

@external(js, "./x.mjs", "h")
pure fn kinds(f: fn() -> Int uses { ProcessHost }) -> Int

@external(js, "./x.mjs", "i")
fn old(f: fn() -> Int uses { Io }) -> Int uses {}

@external(js, "./x.mjs", "j")
pure fn borrowed(@borrowed f: fn() -> Int, @borrowed n: Int) -> Int

@external(js, "./x.mjs", "k")
fn old_borrowed(@borrowed f: fn() -> Int) -> Int uses {}

@external(js, "./x.mjs", "l")
fn reaches(f: fn() -> Int uses { Io }, @borrowed g: fn() -> Int) -> Int
"#
    ));
}

/// `[task]`: a task that reaches the host has Io in its R, which the Spawn or the group must have,
/// itself or by Async, and the note names where Io comes from.
#[test]
fn tasks_that_reach_the_host() {
    insta::assert_snapshot!(render_effects(&format!(
        r#"import Std.Task.{{Spawn, Task, Tasks}}
{RANDOM}
fn small() -> () uses {{ Spawn[{{}}, {{}}] }} {{
  spawn <- Spawn
  spawn.start(|| {{
    _ = roll()
  }})
}}

fn enough() -> () uses {{ Spawn[{{}}, {{ Async }}] }} {{
  spawn <- Spawn
  spawn.start(|| {{
    _ = roll()
  }})
}}

fn grouped() -> () uses {{}} {{
  with g = Tasks() {{
    _ = g.start(|| roll())
  }}
}}
"#
    )));
}

/// `[type.rules]`, `[effect.host-access]`: the R of a with has both the capabilities given to the
/// init of the handler it opens (captures(H)) and the Io that the handler requires (requires(H)),
/// also through a layer, a member and the right of `by`. Io is not listed beside Async.
#[test]
fn captured_capabilities_and_io() {
    insta::assert_snapshot!(render_effects(&format!(
        r#"import Std.Clock.{{Clock, SystemClock}}
{RANDOM}
@external(js, "./h.mjs", "wait")
suspend fn host_wait() -> ()

effect Wait {{
  suspend fn wait() -> Int
}}

effect Dices {{
  handler Open(d: use Dice): Dice
}}

effect Loaded of Dice

handler Both(d: use Dice): Dice {{
  init(d: use Dice) {{ Self(d:) }}
  fn roll() {{ self.d.roll() + random_int() }}
}}

handler Waits(d: use Dice): Wait {{
  init(d: use Dice) {{ Self(d:) }}
  fn wait() {{
    host_wait()
    self.d.roll()
  }}
}}

handler Closes(c: use Clock): Dice {{
  init(c: use Clock) {{ Self(c:) }}
  release {{ self.c.sleep(1) }}
  fn roll() {{ 1 }}
}}

layer Live(d: use Dice) {{
  Both(d:)
}}

fn item(d: use Dice) {{ with b = Both(d:) {{ b.roll() }} }}

fn layered(d: use Dice) {{ with Live(d:) {{ 0 }} }}

fn labelled(d: use Dice) {{ with Loaded by Both(d:) {{ 0 }} }}

fn waits(d: use Dice) {{ with w = Waits(d:) {{ w.wait() }} }}

fn closes(c: use Clock) {{ with Closes(c:) {{ 0 }} }}

fn missing(d: use Dice) -> Int uses {{}} {{ with b = Both(d:) {{ b.roll() }} }}

fn missing_async(d: use Dice) -> Int uses {{}} {{ with w = Waits(d:) {{ w.wait() }} }}
"#
    )));
}

/// `[type.effect-bound]`, `[ext.boundary]`: a capability in a field of a handler, or given to its
/// init, is not Pure (E4302). A callback of a pure fn that E5003 or Immediate reports is not
/// reported again.
#[test]
fn captured_capabilities_are_not_pure() {
    insta::assert_snapshot!(render_effects(&format!(
        r#"
{RANDOM}
effect Wait {{
  suspend fn wait() -> Int
}}

@external(js, "./x.mjs", "a")
pure fn sort_with(f: fn() -> Int) -> Int

@external(js, "./x.mjs", "b")
pure fn sort_by(@borrowed f: fn() -> Int) -> Int

fn twice[R: Pure](f: fn() -> Int uses {{ R }}) -> Int uses {{ R }} {{ f() + f() }}

handler Fields(d: use Dice, w: use Wait): Dice {{
  init(d: use Dice, w: use Wait) {{ Self(d:, w:) }}
  fn roll() {{
    _ = twice(|| self.d.roll())
    _ = sort_with(|| self.d.roll())
    sort_by(|| self.d.roll())
  }}
  release {{
    _ = sort_by(|| self.w.wait())
  }}
}}

handler Given(n: Int): Dice {{
  init(given: use Dice) {{
    _ = twice(|| given.roll())
    _ = sort_with(|| given.roll())
    Self(n: sort_by(|| given.roll()))
  }}
  fn roll() {{ self.n }}
}}
"#
    )));
}
