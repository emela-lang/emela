//! Handler checks and stateful handlers.

use super::{render_effects, render_handlers};
use crate::common::render_bodies;

/// Handler checks (spec 8.4): every operation implemented exactly once, parameter counts from the
/// effect, operation body E within the declared fails. A handler with fields needs init.
#[test]
fn handler_checks() {
    insta::assert_snapshot!(render_effects(
        r#"
error Boom

effect Logger {
  fn info(msg: String) -> ()
  fn warn(msg: String) -> () fails Boom
}

effect Clock {
  suspend fn sleep(ms: Int) -> ()
}

handler Half: Logger {
  fn info(msg) { () }
}

handler Twice: Logger {
  fn info(msg) { () }
  fn info(msg) { () }
  fn warn(a, b) { () }
}

handler Fails: Logger {
  fn info(msg) { fail Boom }
  fn warn(msg) { fail Boom }
}

handler Typed: Logger {
  fn info(msg) { msg + 1 }
  fn warn(msg) { self }
}

handler Stateful(n: Int): Logger {
  fn info(msg) { () }
  fn warn(msg) { () }
}

handler Sleepy: Clock {
  suspend fn sleep(ms, resume) { resume(()) }
}
"#
    ));
}

/// Stateful handlers (spec 8.4): field types and `self`; init's value is the handler value; `use`
/// inside init and release are dependencies; init's E goes into the E of `with` (spec 9.4).
/// release may call suspend operations. The initialization order of `with` follows dependencies
/// (spec 14.2).
#[test]
fn stateful_handlers() {
    insta::assert_snapshot!(render_handlers(
        r#"
error DbDown

type Connection(url: String)

effect Config {
  fn db_url() -> String
}

effect Users {
  fn find(id: Int) -> String
}

effect Logger {
  fn info(msg: String) -> ()
}

effect Clock {
  suspend fn sleep(ms: Int) -> ()
}

fn connect(url: String) -> Connection fails DbDown {
  if url == "" { fail DbDown } else { Connection(url:) }
}

handler PostgresUsers(conn: Connection): Users {
  init {
    config = use Config
    Self(conn: connect(config.db_url()))
  }

  release {
    (use Logger).info(self.conn.url)
    (use Clock).sleep(10)
  }

  fn find(id) { self.conn.url }
}

handler EnvConfig: Config {
  fn db_url() { "postgres://" }
}

handler Quiet: Logger {
  init { Self }
  release { () }
  fn info(msg) { () }
}

handler Unit(): Logger {
  init { Self() }
  fn info(msg) { () }
}

fn lookup() {
  with EnvConfig, PostgresUsers() { (use Users).find(1) }
}

fn reversed() {
  with PostgresUsers(), EnvConfig { (use Users).find(1) }
}

fn logged() {
  with Quiet(), EnvConfig, PostgresUsers() { (use Users).find(1) }
}
"#
    ));
}

/// Stateful handler errors: building the handler value outside init (E4005), fields without init
/// (E4006), a release that can fail (E4007), the type of init's value, and unknown fields.
#[test]
fn stateful_handler_errors() {
    insta::assert_snapshot!(render_handlers(
        r#"
error Boom

effect Logger {
  fn info(msg: String) -> ()
}

fn risky() -> () fails Boom { fail Boom }

handler Counter(n: Int): Logger {
  init { Self(n: 0) }
  release { risky() }
  fn info(msg) {
    next = Counter(n: self.n + 1)
    ()
  }
}

handler Careful(n: Int): Logger {
  init { Self(n: 1) }
  release { risky() escape { Boom -> () } }
  fn info(msg) { () }
}

handler NoInit(n: Int): Logger {
  fn info(msg) { () }
}

handler WrongInit(n: Int): Logger {
  init { 1 }
  fn info(msg) { self.m }
}

handler Plain: Logger {
  fn info(msg) {
    me = self
    ()
  }
}

fn make() { Counter(n: 1) }

fn lambda() { || Counter(n: 1) }
"#
    ));
}

/// `[effect.handler]`, `[grammar.expr]`: inside the init of a handler, `Self(...)` constructs its
/// value as the handler's name does: with fields, alone for a handler without parentheses, `Self()`
/// for `handler H()`, and inside an anonymous function inside init. Its type is the handler's, and
/// its fields are checked as for `H(...)`. Inside the handler but outside init it is E4005; outside
/// a handler (in a function, a trait or an impl) it is E2108. It is not a record update target.
#[test]
fn self_constructs_in_init() {
    insta::assert_snapshot!(render_handlers(
        r#"
effect Logger {
  fn info(msg: String) -> ()
}

trait Make {
  fn make() -> Self
}

type Box(n: Int)

impl Box: Make {
  fn make() { Self(n: 1) }
}

handler Counter(n: Int): Logger {
  init(start: Int) {
    value: Int = Self(n: start)
    Self(n: start)
  }
  release { Self(n: 0) }
  fn info(msg) {
    next = Self(n: self.n + 1)
    ()
  }
}

handler Plain: Logger {
  init { Self }
  fn info(msg) { () }
}

handler Empty(): Logger {
  init { Self() }
  fn info(msg) { () }
}

handler Lazy(n: Int): Logger {
  init {
    make = || Self(n: 1)
    make()
  }
  fn info(msg) { () }
}

handler Wrong(n: Int): Logger {
  init { Self(m: 1) }
  fn info(msg) { () }
}

handler Typed(n: Int): Logger {
  init { Self(n: "a") }
  fn info(msg) { () }
}

handler Updated(n: Int): Logger {
  init { Self(n: 1, ..Self(n: 2)) }
  fn info(msg) { () }
}

fn outside() { Self(n: 1) }

fn main() {
  with Counter(start: 1) { (use Logger).info("a") }
}
"#
    ));
}

/// An item that opens a handler member requires the effect that declares it, so it is
/// initialized after a provider of that effect in the same `with`; otherwise the items keep the
/// order they are written in (`[dyn.with]`). A bound item is never overridden, so it is
/// initialized even when a later item provides the same effect (`[effect.with]`).
#[test]
fn handler_member_items_in_initialization_order() {
    insta::assert_snapshot!(render_handlers(
        r#"
effect ReadFile {
  fn read(max: Int) -> Int
}

effect Files {
  handler Open(path: String): ReadFile
}

effect Logger {
  fn info(msg: String) -> ()
}

handler MemFiles: Files {
  handler Open(path: String): ReadFile {
    init(path: String) { Self(path:) }
    fn read(max) { max }
  }
}

handler Quiet: Logger {
  fn info(msg) { () }
}

handler Loud: Logger {
  fn info(msg) { () }
}

fn order() {
  with a = Files.Open("a"), MemFiles, quiet = Quiet, b = Files.Open("b"), Loud {
    quiet.info("x")
    (use Logger).info("y")
    a.read(1) + b.read(2)
  }
}

fn outside() {
  with a = Files.Open("a"), Quiet {
    a.read(1)
  }
}
"#
    ));
}

/// An item depends on the item of the same `with` that meets one of its requirements, also when
/// the type arguments of either are inferred (`Holds(v: 41)` provides `Box[Int]`, `Task.Group`
/// provides TaskGroup with the sets of its tasks, and `Task.Background` provides Spawn with the
/// error set of `on_failure`) or have sets written in another order (`Box[fn() -> Int uses { .. }]`),
/// and on a named item whose capability is in the type arguments of
/// `Task.Group` or `Task.Background` (`[effect.with]`, `[task.group]`, `[task.background]`,
/// `[dyn.with]`, issue #1157). The dependency is initialized first and released last. A layer
/// orders its items, and leaves to the outside only what they do not meet, by the same rule.
#[test]
fn initialization_order_follows_inferred_requirements_and_capabilities() {
    insta::assert_snapshot!(render_handlers(
        r#"
import Std.Task.{Task, TaskGroup, Spawn}
import Std.Cause.{Cause}

error Boom

effect Box[T] {
  fn get() -> T
}

handler Holds[T](v: T): Box[T] {
  init(v: T) { Self(v: v) }
  fn get() { self.v }
}

effect Reader {
  fn read() -> Int
}

handler UsesBox: Reader {
  fn read() {
    b <- Box[Int]
    b.get()
  }
}

fn boxed() -> Int uses { Box[String], Box[Int] } {
  b <- Box[Int]
  b.get()
}

handler UsesFnBox: Reader {
  fn read() {
    b <- Box[fn() -> Int uses { Box[Int], Box[String] }]
    b.get()()
  }
}

effect Starter {
  fn kick() -> ()
}

handler GroupStarter: Starter {
  fn kick() {
    tasks <- TaskGroup
    _ = tasks.start(|| ())
    ()
  }
}

effect Note {
  fn note() -> ()
}

handler Notes: Note {
  fn note() { () }
}

effect Db {
  fn read() -> String
}

handler RealDb: Db {
  fn read() { "data" }
}

effect Source {
  fn get() -> String
}

handler UsesDb: Source {
  fn get() {
    db <- Db
    db.read()
  }
}

effect Kick {
  fn kick() -> ()
}

handler SpawnKicker: Kick {
  fn kick() {
    sp <- Spawn
    sp.start(|| ())
  }
}

fn report(cause: Cause[Boom]) -> () {
  _ = Cause.to_string(cause)
}

fn inferred() -> Int {
  with UsesBox, Holds(v: 41) {
    r <- Reader
    r.read()
  }
}

fn function_sets() -> Int {
  with Holds(v: 41), Holds(v: "hi") {
    with UsesFnBox, Holds(v: boxed) {
      r <- Reader
      r.read()
    }
  }
}

fn same_sets() -> () uses { Async } {
  with GroupStarter, Task.Group() {
    s <- Starter
    s.kick()
  }
}

fn wider_sets() -> () uses { Async } {
  with Notes {
    with GroupStarter, Task.Group() {
      tasks <- TaskGroup
      _ = tasks.start(|| {
        n <- Note
        n.note()
      })
      s <- Starter
      s.kick()
    }
  }
}

layer Kicking {
  SpawnKicker
  Task.Background(on_failure: report)
}

fn background_sets() -> () uses { Async } {
  with SpawnKicker, Task.Background(on_failure: report) {
    k <- Kick
    k.kick()
  }
}

fn capability() -> () uses { Async } {
  with h = UsesDb, bg = Task.Background(on_failure: report), RealDb {
    bg.start(|| {
      _ = h.get()
      ()
    })
  }
}
"#
    ));
}

/// A handler whose requirement a `Task.Group` of the same `with` meets, while the tasks of that
/// group use the handler's capability, cannot be ordered: the group has to be initialized first
/// and released last (E4101, `[effect.with]`, issue #1157). The tasks of a group cannot use a
/// named item written after it (E4405, `[task.group]`), and that is not reported again as a
/// cycle.
#[test]
fn requirement_met_by_a_group_whose_tasks_use_it_is_a_cycle() {
    insta::assert_snapshot!(render_handlers(
        r#"
import Std.Task.{Task, TaskGroup}

effect Reader {
  fn get() -> Int
}

handler UsesGroup: Reader {
  fn get() {
    tasks <- TaskGroup
    _ = tasks.start(|| ())
    1
  }
}

fn main() -> () uses { Async } {
  with h = UsesGroup, Task.Group() {
    tasks <- TaskGroup
    _ = tasks.start(|| h.get())
    ()
  }
}

fn written_after() -> () uses { Async } {
  with Task.Group(), h = UsesGroup {
    tasks <- TaskGroup
    _ = tasks.start(|| h.get())
    ()
  }
}
"#
    ));
}

/// A handler member opened inside an init through a capability (`fs.Open(path: p)`) takes the
/// member's parameter names as argument names, as when it is opened through the name of its
/// effect (`[fn.args]`, `[effect.handler]`, issue #1064): written out of order, the arguments go
/// to the parameters of those names, and a name the member does not have is E3103.
#[test]
fn handler_members_opened_through_a_capability_take_argument_names() {
    insta::assert_snapshot!(render_bodies(
        r#"
effect ReadFile {
  fn read() -> Int
}

effect Files {
  handler Open(path: String, max: Int): ReadFile
}

handler Named(inner: use ReadFile): ReadFile {
  init(fs: use Files) {
    Self(inner: fs.Open(path: "kept", max: 1))
  }

  fn read() { self.inner.read() }
}

handler Reordered(inner: use ReadFile): ReadFile {
  init(fs: use Files) {
    Self(inner: fs.Open(max: 1, path: "kept"))
  }

  fn read() { self.inner.read() }
}

handler ByName(inner: use ReadFile): ReadFile {
  init {
    Self(inner: Files.Open(max: 1, path: "kept"))
  }

  fn read() { self.inner.read() }
}

handler Misnamed(inner: use ReadFile): ReadFile {
  init(fs: use Files) {
    Self(inner: fs.Open(pth: "kept", max: 1))
  }

  fn read() { self.inner.read() }
}
"#
    ));
}
