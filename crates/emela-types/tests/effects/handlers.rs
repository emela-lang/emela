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
  fn sleep(ms) { () }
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
    config <- Config
    Self(conn: connect(config.db_url()))
  }

  release {
    logger <- Logger
    logger.info(self.conn.url)
    clock <- Clock
    clock.sleep(10)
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
  users <- Users
  with EnvConfig, PostgresUsers() { users.find(1) }
}

fn reversed() {
  users <- Users
  with PostgresUsers(), EnvConfig { users.find(1) }
}

fn logged() {
  users <- Users
  with Quiet(), EnvConfig, PostgresUsers() { users.find(1) }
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
  logger <- Logger
  with Counter(start: 1) { logger.info("a") }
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
    logger <- Logger
    logger.info("y")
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
/// the type arguments of either are inferred (`Holds(v: 41)` provides `Box[Int]`, `Tasks`
/// provides Tasks with the sets of its tasks, and `Task.Background` provides Spawn with the
/// error set of `on_failure`) or have sets written in another order (`Box[fn() -> Int uses { .. }]`),
/// and on a named item whose capability is in the type arguments of
/// `Tasks` or `Task.Background` (`[effect.with]`, `[task.group]`, `[task.background]`,
/// `[dyn.with]`, issue #1157). The dependency is initialized first and released last. A layer
/// orders its items, and leaves to the outside only what they do not meet, by the same rule.
#[test]
fn initialization_order_follows_inferred_requirements_and_capabilities() {
    insta::assert_snapshot!(render_handlers(
        r#"
import Std.Task.{Task, Tasks, Spawn}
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
    tasks <- Tasks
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
  with GroupStarter, Tasks() {
    s <- Starter
    s.kick()
  }
}

fn wider_sets() -> () uses { Async } {
  with Notes {
    with GroupStarter, Tasks() {
      tasks <- Tasks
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

/// Only the outer side meets a requirement of an item on its own effect (`[effect.with]`), whether the
/// type arguments of the item and of another that provides the effect are written or inferred, and
/// also while the requirements of the handler are being inferred (`again` and `Recursive`): `Box[Int]`
/// is in the R of each function but `other_effect`, whose item requires an effect that is not its
/// own. Such a requirement does not count either among the effects that determine the type
/// arguments of another item (`Forget` in `not_a_candidate`).
#[test]
fn requirements_on_its_own_effect_with_inferred_type_arguments() {
    insta::assert_snapshot!(render_handlers(
        r#"
effect Box[T] {
  fn get() -> T
}

effect Reader {
  fn read() -> Int
}

effect Store[T] {
  fn put(value: T) -> ()
}

handler Holds[T](v: T): Box[T] {
  init(v: T) { Self(v:) }
  fn get() { self.v }
}

handler Adds(n: Int): Box[Int] {
  init(n: Int) {
    b <- Box[Int]
    Self(n: n + b.get())
  }
  fn get() { self.n }
}

handler Again[T](v: T): Box[T] {
  init(v: T) {
    b <- Box[T]
    _ = b.get()
    Self(v:)
  }
  fn get() { self.v }
}

handler Maybe[A](v: Option[A]): Box[Int] {
  init(v: Option[A]) {
    b <- Box[A]
    _ = b.get()
    Self(v:)
  }
  fn get() { 0 }
}

handler Both(n: Int): Box[Int] + Reader {
  init(n: Int) {
    b <- Box[Int]
    Self(n: n + b.get())
  }
  fn get() { self.n }
  fn read() { self.n }
}

handler Reads(n: Int): Reader {
  init(n: Int) {
    b <- Box[Int]
    Self(n: n + b.get())
  }
  fn read() { self.n }
}

handler Recursive(n: Int): Box[Int] {
  init(n: Int) {
    b <- Box[Int]
    Self(n: n + b.get())
  }
  fn get() { self.n + again(0) }
}

handler Counted(n: Int): Store[Int] {
  init(n: Int) {
    s <- Store[Int]
    s.put(n)
    Self(n:)
  }
  fn put(value) { () }
}

handler Forget[T]: Store[T] {
  fn put(value) { () }
}

fn written() -> Int {
  with h = Adds(n: 1), Holds[Int](v: 41) { h.get() }
}

fn inferred() -> Int {
  with h = Adds(n: 1), Holds(v: 41) { h.get() }
}

fn both_inferred() -> Int {
  with h = Again(v: 1), Holds(v: 41) { h.get() }
}

fn inferred_from_the_other() -> Int {
  with h = Maybe(v: None), Holds(v: 41) { h.get() }
}

fn several_effects() -> Int {
  with h = Both(n: 1), Holds(v: 41) { h.read() }
}

fn again(n: Int) -> Int {
  if n == 0 {
    0
  } else {
    with h = Recursive(n: 1), Holds(v: 41) { h.get() }
  }
}

fn other_effect() -> Int {
  with h = Reads(n: 1), Holds(v: 41) { h.read() }
}

fn not_a_candidate() -> () {
  with c = Counted(n: 1), Forget {
    c.put(2)
    s <- Store[String]
    s.put("a")
  }
}

fn main() {
  dbg(inferred())
  ()
}
"#
    ));
}

/// A handler whose requirement a `Tasks` of the same `with` meets, while the tasks of that
/// group use the handler's capability, cannot be ordered: the group has to be initialized first
/// and released last (E4101, `[effect.with]`, issue #1157). The tasks of a group cannot use a
/// named item written after it (E4405, `[task.group]`), and that is not reported again as a
/// cycle.
#[test]
fn requirement_met_by_a_group_whose_tasks_use_it_is_a_cycle() {
    insta::assert_snapshot!(render_handlers(
        r#"
import Std.Task.{Task, Tasks}

effect Reader {
  fn get() -> Int
}

handler UsesGroup: Reader {
  fn get() {
    tasks <- Tasks
    _ = tasks.start(|| ())
    1
  }
}

fn main() -> () uses { Async } {
  with h = UsesGroup, Tasks() {
    tasks <- Tasks
    _ = tasks.start(|| h.get())
    ()
  }
}

fn written_after() -> () uses { Async } {
  with Tasks(), h = UsesGroup {
    tasks <- Tasks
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

/// `src` after the declarations that the tests of groups with an unknown R share, and the
/// initialization order of each `with` of it, in source order. `src` has no mistake.
fn unknown_task_orders(src: &str) -> Vec<String> {
    const DECLS: &str = r#"
import Std.Generator.{Generator, Yield}
import Std.Task.{Spawn, Tasks}

effect Logger {
  fn info(msg: String) -> ()
}

effect Audit of Logger

effect Clock {
  fn now() -> Int
}

effect Kick {
  fn kick() -> ()
}

handler Quiet: Logger {
  fn info(_) { () }
}

handler Fixed: Clock {
  fn now() { 0 }
}

handler Stamped: Logger {
  fn info(_) {
    clock <- Clock
    _ = clock.now()
    ()
  }
}

handler TaskKick: Kick {
  fn kick() {
    tasks <- Tasks[{}, {}]
    _ = tasks.start(|| ())
    ()
  }
}

handler SpawnKick: Kick {
  fn kick() {
    spawn <- Spawn[{}, {}]
    spawn.start(|| ())
  }
}

layer Both {
  Stamped
  Fixed
}
"#;
    let out = render_handlers(&format!("{DECLS}{src}"));
    let diagnostics: Vec<&str> = out
        .lines()
        .filter(|l| l.starts_with('`') || l.starts_with("resolve:"))
        .collect();
    assert_eq!(diagnostics, Vec::<&str>::new(), "{src}");
    out.lines()
        .filter(|l| l.starts_with("with "))
        .filter_map(|l| Some(l.split_once(": init ")?.1.to_owned()))
        .collect()
}

/// The tasks of a group or a background may have an R that the function does not know: that of a
/// function type without a uses clause, or a set parameter. Every item without a name of the same
/// with provides its effects to them wherever it is written (`[task.group]`,
/// `[task.background]`), so the group is initialized after all of them and released before them
/// (`[dyn.with]`, issue #1698).
#[test]
fn a_group_whose_tasks_have_an_unknown_requirement_follows_the_items_without_a_name() {
    let one = |items: &str, start: &str| {
        let of = |head: &str| {
            let found = unknown_task_orders(&format!(
                "{head} {{\n  with {items} {{\n    {start}\n    ()\n  }}\n}}\n"
            ));
            assert_eq!(found.len(), 1, "{found:?}");
            found[0].clone()
        };
        let hidden = of("fn go(job: fn() -> () fails {})");
        let param = of("fn go[R](job: fn() -> () fails {} uses { R })");
        assert_eq!(hidden, param, "{items}");
        hidden
    };
    let tasks = |items: &str| one(items, "t.start(job).join()");
    let background = |items: &str| one(items, "b.start(job)");
    const B: &str = "b = Task.Background(on_failure: |_| ())";

    assert_eq!(tasks("t = Tasks(), Quiet"), "[Quiet, Tasks]");
    assert_eq!(tasks("Quiet, t = Tasks()"), "[Quiet, Tasks]");
    assert_eq!(background(&format!("{B}, Quiet")), "[Quiet, Background]");
    assert_eq!(background(&format!("Quiet, {B}")), "[Quiet, Background]");
    // The requirements of the items keep their order among them.
    assert_eq!(
        tasks("t = Tasks(), Stamped, Fixed"),
        "[Fixed, Stamped, Tasks]"
    );
    assert_eq!(tasks("t = Tasks(), Both()"), "[Fixed, Stamped, Tasks]");
    assert_eq!(
        one(
            "t = Tasks(), Audit by Quiet",
            "t.start(job).join()\n    audit <- Audit\n    audit.info(\"a\")"
        ),
        "[Audit by Quiet, Tasks]"
    );
    // A named item provides nothing by name: the written order is kept.
    assert_eq!(tasks("t = Tasks(), q = Quiet"), "[Tasks, Quiet]");
    assert_eq!(tasks("q = Quiet, t = Tasks()"), "[Quiet, Tasks]");
    assert_eq!(
        tasks("q = Quiet, t = Tasks(), Fixed"),
        "[Quiet, Fixed, Tasks]"
    );
    // The function that on_failure calls is in the R of the tasks too.
    assert_eq!(
        one(
            "b = Task.Background(on_failure: |_| job()), Quiet",
            "b.start(|| ())"
        ),
        "[Quiet, Background]"
    );
}

/// Where the R of the tasks is known, the group waits only for the items that it needs.
#[test]
fn a_group_whose_tasks_have_a_known_requirement_follows_only_what_they_need() {
    assert_eq!(
        unknown_task_orders(
            r#"
fn go(job: fn() -> () uses { Clock }) {
  with t = Tasks(), Fixed, Quiet { t.start(job).join() }
}

fn none() {
  with t = Tasks(), Quiet { t.start(|| ()).join() }
}
"#
        ),
        ["[Fixed, Tasks, Quiet]", "[Tasks, Quiet]"]
    );
}

/// An unknown R is not a requirement on an effect that an item provides, so it makes no cycle
/// (E4101). An item that requires the group is initialized after it, and of two groups that each
/// have tasks with an unknown R, the one written first is initialized first.
#[test]
fn an_unknown_requirement_of_tasks_is_not_a_cycle() {
    assert_eq!(
        unknown_task_orders(
            r#"
fn requires_the_group(job: fn() -> () fails {}) {
  with TaskKick, Tasks(), Quiet {
    tasks <- Tasks
    kick <- Kick
    kick.kick()
    tasks.start(job).join()
  }
}

fn requires_the_background(job: fn() -> () fails {}) {
  with Task.Background(on_failure: |_| ()), SpawnKick, Quiet {
    spawn <- Spawn
    kick <- Kick
    kick.kick()
    spawn.start(job)
  }
}

fn two(job: fn() -> () fails {}) {
  with Tasks(), Task.Background(on_failure: |_| ()), Quiet {
    tasks <- Tasks
    spawn <- Spawn
    spawn.start(job)
    tasks.start(job).join()
  }
}
"#
        ),
        [
            "[Quiet, Tasks, TaskKick]",
            "[Quiet, Background, SpawnKick]",
            "[Quiet, Tasks, Background]",
        ]
    );
}

/// The R of the body of a generator is the requirements of the handler
/// (`[api.std.generator]`), and may be unknown as that of the tasks of a group.
#[test]
fn a_generator_whose_body_has_an_unknown_requirement_follows_the_items_without_a_name() {
    assert_eq!(
        unknown_task_orders(
            r#"
fn emit(out: use Yield[Int, ()], job: fn() -> () fails {}) {
  job()
  out.yield(1)
}

fn go(job: fn() -> () fails {}) {
  with g = Generator(|out, _: ()| emit(out, job)), Quiet {
    _ = g.next(())
    ()
  }
}
"#
        ),
        ["[Quiet, Generator]"]
    );
}
