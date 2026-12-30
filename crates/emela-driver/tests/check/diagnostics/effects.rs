//! Diagnostics of effects and handlers: the uses clause, suspension, stateful handlers, capability
//! types, handler members, effect aliases, tasks and external effects.

use emela_driver::{Lower, Resolve, Typecheck, render};

use super::check_files;

/// The diagnostics of an escape arm `_` and of a variable arm (E3203, W3101, W3201,
/// `[error.escape]`).
#[test]
fn escape_wildcard_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"error Boom

fn steady() -> Int { 1 }
fn boom() -> Int fails Boom { fail Boom }

fn main() {
  a = steady() escape { _ -> 0 }
  b = boom() escape {
    _ -> 0
    Boom -> 1
  }
  c = boom() escape { _ where a > 0 -> 0 }
  d = boom() escape { e -> 0 }
  dbg((a, b, c, d))
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The messages of effect diagnostics (E4xxx). The driver also passes main and test functions to
/// inference to check that their R is empty (spec 8.3, 13.3).
#[test]
fn effect_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"effect Logger {
  fn info(msg: String) -> ()
  fn warn(msg: String) -> ()
}

effect Clock {
  fn now() -> Int
}

handler Half: Logger {
  fn info(msg) { () }
  fn info(msg) { () }
}

handler Stamped: Logger {
  fn info(a, b) {
    clock <- Clock
    clock.now()
    ()
  }
  fn warn(msg) { () }
}

handler Ticking: Clock {
  fn now() {
    logger <- Logger
    logger.info("tick")
    0
  }
}

@external(js, "console.log")
fn console_log(text: String) -> ()

fn only(f: fn() -> () uses {}) -> () uses {} {
  logger <- Logger
  logger.infoo("x")
  f()
}

fn misuse() {
  with log = Logger {
    only(|| log.info("x"))
    console_log("x")
    xs = [log]
    Some(log)
    with Stamped, Ticking { () }
    log
  }
}

fn main() {
  clock <- Clock
  clock.now()
}

@test
fn logs() {
  logger <- Logger
  logger.info("t")
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The diagnostics about the uses clause (`[grammar.decl]`, `[diag.list]`): the old clause
/// (E1404) in a signature, in a function type, on its own line and on an effect operation, read
/// on as a uses clause; and the sets of E4301, E4301 and E4008 shown in the canonical
/// form `uses { ... }`.
#[test]
fn uses_clause_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"effect Logger {
  fn info(msg: String) -> ()
}

effect Db {
  fn get() -> Int use Logger
}

effect State[S] {
  fn get() -> S
}

fn old() -> Int use Db {
  db <- Db
  db.get()
}

fn own_line() -> Int
  use { Db, Logger } {
  db <- Db
  db.get()
}

fn old_type(f: fn() -> () use {}) -> () uses {} {
  f()
}

fn undeclared() -> () uses {} {
  logger <- Logger
  logger.info("x")
}

fn two() -> () uses {} {
  logger <- Logger
  logger.info("x")
  db <- Db
  db.get()
  ()
}

fn mismatch() {
  logger <- Logger
  old_type(|| logger.info("x"))
}

fn untyped() -> Int uses State {
  1
}

@external(js, "console.log")
fn console_log(text: String) -> ()

fn outside() {
  console_log("x")
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The messages of suspend, Async, Immediate and declaration type argument set diagnostics
/// (E2110, E4304 to E3008, E4003 to E4302). Only Async may remain in main's R (spec 8.3).
#[test]
fn suspend_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"effect Clock {
  suspend fn sleep(ms: Int) -> ()
  fn now() -> Int
}

@external(js, "./ffi.mjs", "sleep")
suspend fn set_timeout(ms: Int) -> ()

@external(js, "./ffi.mjs", "fetchText")
suspend fn fetch_text(url: String) -> String

handler SystemClock: Clock {
  fn sleep(ms) { set_timeout(ms) }
  fn now() { 0 }
}

handler Runtime: Async {
}

effect Http {
  fn get(url: String) -> String
}

handler JsHttp: Http {
  fn get(url) { fetch_text(url) }
}

effect Ticks {
  fn tick() -> Int
}

fn stamp() -> Int uses { Clock } {
  clock <- Clock
  clock.now()
}

handler Stamped: Ticks {
  fn tick() {
    clock <- Clock
    stamp() + clock.now()
  }
}

fn update[A, R: Immediate](x: A, f: fn(A) -> A uses { R }) -> A uses { R } { f(x) }

fn not_effect[A: Immediate](x: A) -> A { x }

type Handler[E, R](run: fn() -> () fails E uses { R })

fn handlers(a: Handler[Int, Clock], b: Handler[Clock, Clock], c: List[Clock], d: List[{}]) { () }

fn misuse(g: fn(Int) -> Int) {
  use Async
  fetch_text("x")
  update(1, |n| {
    clock <- Clock
    clock.sleep(n)
    n
  })
  update(1, g)
}

fn main() {
  clock <- Clock
  with SystemClock { clock.sleep(1) }
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The messages of stateful handler and layer diagnostics (E4101, E4005 to E4103; spec 8.4, 8.5).
#[test]
fn stateful_handler_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"error Boom

effect Logger {
  fn info(msg: String) -> ()
}

effect Ping {
  fn ping() -> ()
}

effect Pong {
  fn pong() -> ()
}

fn risky() -> () fails Boom { fail Boom }

handler Counter(n: Int): Logger {
  init { Self(n: 0) }
  release { risky() }
  fn info(msg) { () }
}

handler NoInit(n: Int): Logger {
  fn info(msg) { () }
}

handler Quiet: Logger {
  fn info(msg) { () }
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

layer Loud {
  Counter()
  Quiet
}

layer Twice { Quiet, Quiet }

layer LoopA { LoopB() }

layer LoopB { LoopA() }

layer PingPong {
  HPing
  HPong
}

fn make() { Counter(n: 1) }
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// Handler members on the right of `by` (`[effect.label]`): E4203 names the handler member as
/// written without its arguments, and E4104 asks for the arguments of a member without a name
/// and on the right of `by`.
#[test]
fn handler_members_right_of_by() {
    let main = "effect ReadFile {
  fn read(max: Int) -> Int
}

effect Other {
  fn other() -> Int
}

effect Files {
  handler Open(path: String): ReadFile
  handler Misc(): Other
}

effect Source of ReadFile

fn first() -> Int uses { ReadFile } {
  file <- ReadFile
  file.read(1)
}

fn source() -> Int uses { Source } {
  file <- Source
  file.read(1)
}

fn f(fs: use Files) -> Int uses { Files } {
  a = with Source by Files.Misc() { source() }
  b = with Source by fs.Misc() { source() }
  c = with Files.Open { first() }
  d = with Source by Files.Open { source() }
  a + b + c + d
}
";
    let analysis = check_files(
        &[("app/Pome.toml", ""), ("app/src/main.emel", main)],
        "app",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The messages of the diagnostics of handlers of several effects (E4012, E4012, E4403, and E2102,
/// E4401, E4001, E4102, E4203 with several effects; `[effect.handler]`, `[effect.use]`,
/// `[effect.layer]`, `[effect.label]`).
#[test]
fn multi_effect_handler_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"effect Query {
  fn query(sql: String) -> Int
}

effect Execute {
  fn execute(sql: String) -> ()
}

effect Reader {
  fn query(sql: String) -> Int
}

effect Replica of Query

handler Clash: Query + Reader {
  fn query(sql) { 0 }
}

handler Repeated: Execute + Execute {
  fn execute(sql) { () }
}

handler Half: Query + Execute {
  fn exec(sql) { () }
}

handler Plain: Query + Execute {
  fn query(sql) { 0 }
  fn execute(sql) { () }
}

handler Only: Execute {
  fn execute(sql) { () }
}

layer Both {
  Plain
  Only
}

fn read_write(rw: use Query + Execute) -> () { rw.execute("a") }

fn widen(q: use Query) -> () {
  read_write(q)
  q.execute("b")
}

fn wrong() -> Int {
  replica <- Replica
  with Replica by Only { replica.query("a") }
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// `Self` as an expression where it cannot construct a handler (`[effect.handler]`,
/// `[grammar.expr]`): inside a handler outside its init (E4005), outside a handler (E2108, also in
/// an impl), and as the target of a record update (E2111).
#[test]
fn handler_self_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"effect Logger {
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
  init { Self(n: 0, ..Self(n: 1)) }
  fn info(msg) {
    next = Self(n: self.n + 1)
    ()
  }
}

fn make() { Self(n: 1) }
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The messages of effect type parameter diagnostics (E4008, E4009, E3101, E4301; spec 8.1).
#[test]
fn effect_type_param_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"effect Cell[S] {
  fn get() -> S
}

effect Raise[E] {
  fn guard(f: fn() -> () fails E) -> ()
}

handler Generic: Cell {
  fn get() { 0 }
}

handler Zero: Cell[Int] {
  fn get() { 0 }
}

fn omitted() {
  cell <- Cell
  cell.get()
}

fn too_many() {
  cell <- Cell[Int, Int]
  cell.get()
}

handler One: Cell[Int] {
  fn get() { 1 }
}

handler Empty: Cell[String] {
  fn get() { "" }
}

fn leftover() -> Int uses {} {
  with Zero {
    cell2 <- Cell[String]
    cell2.get()
    cell <- Cell[Int]
    cell.get()
  }
}

layer Both {
  Zero
  Empty
}

layer Twice {
  Zero
  One
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

#[test]
fn bundled_console_checks_cleanly() {
    let main = "import Std.Console.{Console, SystemConsole}\n\nfn main() {\n  with SystemConsole {\n    console <- Console\n    console.print_line(\"hi\")\n  }\n}\n";
    let files = [("home/main.emel", main)];
    for analysis in [
        check_files(&files, "home/main.emel", &mut Resolve::default()),
        check_files(&files, "home/main.emel", &mut Typecheck::default()),
        check_files(&files, "home/main.emel", &mut Lower::default()),
    ] {
        assert_eq!(render(&analysis.diagnostics, &analysis.sources, false), "");
    }
}

/// The messages of the diagnostics on the arguments of handler init (E4104, E4104, E3006, and
/// E3201 and E4301 in a layer; `[effect.handler]`, `[effect.layer]`).
#[test]
fn handler_init_argument_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"error Down

effect Config {
  fn url() -> String
}

effect Kv {
  fn get(key: String) -> String
}

handler WorkerKv(binding: String): Kv {
  init(binding: String, retries: Int) { Self(binding:) }
  fn get(key) { self.binding }
}

handler FakeKv: Kv {
  fn get(key) { "" }
}

handler Untyped(binding: String): Kv {
  init(binding) { Self(binding:) }
  fn get(key) { self.binding }
}

fn name() -> String fails Down { fail Down }

layer Failing {
  WorkerKv(binding: name(), retries: 1)
}

layer Reading {
  WorkerKv(
    binding: {
      config <- Config
      config.url()
    },
    retries: 1,
  )
}

layer Unconfigured {
  WorkerKv
}

fn main() {
  kv <- Kv
  with WorkerKv { kv.get("a") }
  with FakeKv() { kv.get("a") }
  with WorkerKv(binding: "a") { kv.get("a") }
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// `[effect.use]`, `[diag.list]`: the type `use E` names an effect; another kind of name is
/// E2106. An operation that E does not have, called on a value of type `use E`, is E4401. A
/// capability value passed, stored and returned is not an error,
/// and one that leaves the `with` that made it is E4405.
#[test]
fn capability_types() {
    let main = "\
effect Db {
  fn query(q: String) -> Int
}

handler PrimaryDb: Db {
  fn query(q) { 1 }
}

fn not_an_effect(a: use Int, b: use PrimaryDb) -> () { () }

fn wrong_op(db: use Db) -> () {
  db.info(\"x\")
}

fn values(db: use Db) -> List[use Db] {
  [db]
}

fn leaks() -> use Db {
  with db = PrimaryDb {
    db
  }
}
";
    let analysis = check_files(
        &[("app/Pome.toml", ""), ("app/src/main.emel", main)],
        "app",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The diagnostics of capabilities told apart in types (`[effect.escape]`, `[effect.handler]`,
/// `[type.rules]`, `[ext.boundary]`, `[diag.list]`): a capability that leaves the `with` that
/// made it (E4405), a capability type in the result of an operation (E4406), `@borrowed` on a
/// parameter that is not a callback of an external function (E5004), a value of a
/// capability-bound type made outside a handler of its effect (E4407), and a capability in the R
/// of a callback (E5003).
#[test]
fn capability_identity() {
    let main = "\
effect Db {
  fn query(q: String) -> Int
  fn conn() -> use Db
}

type Ticket(n: Int) uses Db

handler PrimaryDb: Db {
  fn query(q) { 1 }
  fn conn() { panic(\"no\") }
}

@external(js, \"setTimeout\")
fn set_timeout(ms: Int, f: fn() -> ()) -> ()

fn plain(@borrowed f: fn() -> ()) { f() }

fn leaks() {
  with db = PrimaryDb {
    || db.query(\"x\")
  }
}

fn made() -> Ticket uses { Db } { Ticket(1) }

handler Late: Db {
  fn query(q) {
    with db = PrimaryDb {
      set_timeout(1, || {
        db.query(q)
        ()
      })
    }
    1
  }
  fn conn() { panic(\"no\") }
}
";
    let analysis = check_files(
        &[("app/Pome.toml", ""), ("app/src/main.emel", main)],
        "app",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// `[error.decl]`: a field of an error cannot hold a capability (E4411), whether its type is a
/// capability type, a capability-bound type, or a type that has one in a field.
#[test]
fn capabilities_in_errors() {
    let main = "\
import Std.Task.{Task}

effect Counter {
  fn next() -> Int
}

error Bad(c: use Counter)

error Leak(f: Task[Int])

type Box(c: use Counter)

error Wrap(b: Box)

error Retry(f: fn(use Counter) -> Int)
";
    let analysis = check_files(
        &[("app/Pome.toml", ""), ("app/src/main.emel", main)],
        "app",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// `[effect.escape]`: a capability cannot leave its with in an error, wherever the error is written
/// in `fails`, since the declaration of the error is E4411 (`[error.decl]`): on a fn (#1066), on
/// an operation of a handler that holds the capability (#1633), on a handler member, on the function
/// type of a parameter and on that of a binding.
#[test]
fn capabilities_do_not_leave_in_errors() {
    let counters = "\
effect Counter {
  fn next() -> Int
}

effect Counters {
  handler Open(start: Int): Counter
}

handler Plain: Counters {
  handler Open(start: Int): Counter {
    init(start: Int) { Self(start:) }
    release { _ = dbg(\"released\") }
    fn next() { self.start + 1 }
  }
}

error Bad(c: use Counter)

fn main() {
  _ = dbg(leak() escape { Bad(c:) -> c.next() })
}
";
    for (place, leak) in [
        (
            "fn",
            "\
fn give(c: use Counter) -> Int fails Bad { fail Bad(c:) }

fn leak() -> Int fails Bad {
  with p = Plain {
    with c = p.Open(1) { give(c) }
  }
}
",
        ),
        (
            "operation",
            "\
effect Try {
  fn go() -> Int fails Bad
}

effect Tries {
  handler Held(c: use Counter): Try
}

handler PlainTry: Tries {
  handler Held(c: use Counter): Try {
    init(c: use Counter) { Self(c:) }
    fn go() { fail Bad(c: self.c) }
  }
}

fn leak() -> Int fails Bad {
  with p = Plain, q = PlainTry {
    with c = p.Open(1) {
      with t = q.Held(c) { t.go() }
    }
  }
}
",
        ),
        (
            "handler member",
            "\
effect Try {
  fn go() -> Int
}

effect Tries {
  handler Held(c: use Counter): Try fails Bad
}

handler PlainTry: Tries {
  handler Held(n: Int): Try {
    init(c: use Counter) { if c.next() > 0 { fail Bad(c:) } else { Self(n: 0) } }
    fn go() { self.n }
  }
}

fn leak() -> Int fails Bad {
  with p = Plain, q = PlainTry {
    with c = p.Open(1) {
      with t = q.Held(c) { t.go() }
    }
  }
}
",
        ),
        (
            "parameter",
            "\
fn call(f: fn() -> Int fails Bad) -> Int fails Bad { f() }

fn leak() -> Int fails Bad {
  with p = Plain {
    with c = p.Open(1) { call(|| fail Bad(c:)) }
  }
}
",
        ),
        (
            "binding",
            "\
fn leak() -> Int fails Bad {
  with p = Plain {
    with c = p.Open(1) {
      f: fn() -> Int fails Bad = || fail Bad(c:)
      f()
    }
  }
}
",
        ),
    ] {
        let main = format!("{counters}\n{leak}");
        let analysis = check_files(
            &[("app/Pome.toml", ""), ("app/src/main.emel", &main)],
            "app",
            &mut Typecheck::default(),
        );
        let codes: Vec<_> = analysis.diagnostics.iter().map(|d| d.code).collect();
        assert_eq!(
            codes,
            [Some("E4411")],
            "{place}: {}",
            render(&analysis.diagnostics, &analysis.sources, false)
        );
    }
}

/// Handler members (`[effect.decl]`, `[effect.handler]`, `[effect.with]`, `[effect.layer]`): a
/// member without arguments in a layer (E4104), a bound layer (E4105), a member opened outside
/// `with` and an init (E4106), an inner handler that does not fit its member (E4011), a missing
/// member (E4001), and an init of a member without `suspend` that may suspend (E4303).
#[test]
fn handler_members() {
    let main = "\
effect ReadFile {
  fn read(max: Int) -> Int
}

effect Clock {
  suspend fn sleep(ms: Int) -> ()
}

effect Files {
  handler Open(path: String): ReadFile
}

handler Ticks: Clock {
  fn sleep(ms) { () }
}

layer App {
  Ticks
}

layer Bad {
  Files.Open
}

handler NoOpen: Files {
}

handler WrongParams: Files {
  handler Open(path: Int): ReadFile {
    init(path: Int) { Self(path:) }
    fn read(max) { max }
  }
}

handler Sleepy: Files {
  handler Open(path: String): ReadFile {
    init(path: String) {
      clock <- Clock
      clock.sleep(1)
      Self(path:)
    }
    fn read(max) { max }
  }
}

fn f() -> () uses { Files } {
  x = Files.Open(\"a\")
  with y = App() { () }
  ()
}
";
    let analysis = check_files(
        &[("app/Pome.toml", ""), ("app/src/main.emel", main)],
        "app",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// A handler member whose init takes parameters, written as an item of `with` without them, is
/// E4104, as a handler is (`[effect.with]`, issue #700). A member without parameters is not.
#[test]
fn member_items_need_init_arguments() {
    let main = "effect ReadFile {
  fn read(max: Int) -> Int
}

effect Files {
  handler Open(path: String): ReadFile
  handler Temporary(): ReadFile
}

handler MemoryFiles: Files {
  handler Open(path: String): ReadFile {
    init(path: String) { Self(path:) }
    fn read(max) { max }
  }

  handler Temporary: ReadFile {
    fn read(max) { max }
  }
}

fn main() {
  with MemoryFiles, f = Files.Open, t = Files.Temporary() {
    _ = f.read(1) + t.read(1)
  }
}
";
    let analysis = check_files(
        &[("app/Pome.toml", ""), ("app/src/main.emel", main)],
        "app",
        &mut Typecheck::default(),
    );
    let output = render(&analysis.diagnostics, &analysis.sources, false);
    assert!(
        output.contains("error[E4104]: handler member `Open` needs arguments"),
        "{output}"
    );
    assert!(
        output.contains("help: write `Files.Open(path: ...)`"),
        "{output}"
    );
    assert_eq!(output.matches("error[").count(), 1, "{output}");
}

/// A handler member named through a label without its arguments is E4104, and the help names
/// the label as written (`[effect.label]`, issue #700).
#[test]
fn member_items_through_a_label_need_init_arguments() {
    let main = "effect ReadFile {
  fn read(max: Int) -> Int
}

effect Files {
  handler Open(path: String): ReadFile
}

effect Audit of Files

handler MemoryFiles: Files {
  handler Open(path: String): ReadFile {
    init(path: String) { Self(path:) }
    fn read(max) { max }
  }
}

fn main() {
  with MemoryFiles, Audit by Files, a = Audit.Open {
    _ = a.read(1)
  }
}
";
    let analysis = check_files(
        &[("app/Pome.toml", ""), ("app/src/main.emel", main)],
        "app",
        &mut Typecheck::default(),
    );
    let output = render(&analysis.diagnostics, &analysis.sources, false);
    assert!(
        output.contains("error[E4104]: handler member `Open` needs arguments"),
        "{output}"
    );
    assert!(
        output.contains("help: write `Audit.Open(path: ...)`"),
        "{output}"
    );
    assert_eq!(output.matches("error[").count(), 1, "{output}");
}

/// The messages of host effects (`[effect.host]`): E4003 and E4402 for `ProcessHost`, E5002 at an
/// effect in the uses of an external function that is not a host effect, E4010 at an effect
/// without operations, and E4301 for a host effect with a note that names the entry and what it
/// provides, without the help to provide it with `with`. A process handler reached through
/// `with Platform` gets the help to use `Process` (`[lib.layers]`).
#[test]
fn host_effect_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"import Std.FileSystem.{FileSystem}
import Std.Platform.{Platform}

effect Marker {}

effect Files {
  fn title() -> String
}

@external(js, "./x.mjs", "write")
fn write_host(text: String) -> () uses { Files }

@external(js, "./dom.mjs", "title")
fn title_host() -> String uses { PageHost }

handler PageFiles: Files {
  fn title() { title_host() }
}

handler Host: ProcessHost {
}

fn grab() { use ProcessHost }

@export(js, "f")
pub fn f() -> String {
  files <- Files
  with PageFiles { files.title() }
}

fn main() {
  files <- Files
  with PageFiles { files.title() }
  file_system <- FileSystem
  with Platform() { file_system.exists("x") }
  ()
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// E4402 (`[effect.host-access]`) at the effect in a type and in an effect alias, once at each
/// place, with a message for a host effect, a host kind and External. `use E` of one written as an
/// expression has this error only, not E4410 (`[effect.use]`).
#[test]
fn use_of_host_effect_diagnostics() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"effect Log {
  fn add(n: Int) -> ()
  fn give() -> use Io
}

fn a(x: use Async) -> () { () }

fn b(x: use Io) -> () { x.read() }

fn c(x: use ProcessHost) -> () { () }

fn d(x: use Log + External) -> () { () }

fn e() {
  unused <- Async
  io <- Io
  io.read()
  ()
}

fn f(g: fn(Int) -> ()) {
  x = use Async
  (use Io).read()
  use ProcessHost.read()
  g(use External)
  use PageHost
}

fn main() { () }
"#,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// E5003 (`[ext.boundary]`) names the parameter of the init or of the function that has the
/// capability.
#[test]
fn callback_capability_of_a_parameter() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"@external(js, "./each.mjs", "each")
fn each(n: Int, f: fn(Int) -> ()) -> ()

effect Log {
  fn add(n: Int) -> ()
}

effect Op {
  fn run() -> Int
}

handler Fill(n: Int): Op {
  init(log: use Log) {
    each(3, |i| log.add(i))
    Self(n: 3)
  }

  fn run() { self.n }
}

fn passed(given: use Log) { each(3, |i| given.add(i)) }

fn main() { () }
"#,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// E1113 (`[grammar.lex]`): `<-` is one token. In an expression it is an error that shows the
/// comparison; at the head of a statement, a right side that is not an effect gets the comparison
/// built from what was written as a help.
#[test]
fn left_arrow_diagnostics() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"const LIMIT: Int = 3

fn compare(a: Int, b: Int) -> Bool {
  x = a<-1
  a < -b
}

fn head(x: Int) {
  x <- 1
  x <- LIMIT
  x <- Int.abs(3)
}
"#,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// E4404 (`[effect.use]`): an effect alias is not a value, and a handler member cannot be opened
/// through one. `x <- E` where E is not an effect is the usual error of a name of the wrong kind.
#[test]
fn effect_alias_diagnostics() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"effect Logger {
  fn info(msg: String) -> ()
}

effect ReadFile {
  fn read(max: Int) -> Int
}

effect Files {
  handler Open(path: String): ReadFile
}

handler Plain: Logger {
  fn info(msg) { () }
}

fn keep(log: use Logger) -> () { log.info("kept") }

fn values() {
  log <- Logger
  keep(log)
  log
}

fn members() -> Int {
  fs <- Files
  with t = fs.Open("a") { t.read(1) }
}

fn not_an_effect() {
  h <- Plain
  ()
}
"#,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// `log.` whose operation is not written yet is a syntax error only: the alias is not a value
/// there (E4404).
#[test]
fn effect_alias_before_a_dot_without_a_name() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"effect Logger {
  fn info(msg: String) -> ()
}

fn write() -> () uses { Logger } {
  log <- Logger
  log.
}
"#,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    let codes: Vec<_> = analysis.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, [Some("E1101")]);
}

/// E2106 (`[effect.use]`): calling an operation directly on an effect name suggests declaring an
/// effect alias (`x <- Effect`), not `use Effect`, which is not an expression.
#[test]
fn effect_operation_called_by_effect_name() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"effect Logger {
  fn info(msg: String) -> ()
}

fn direct_call() {
  Logger.info("hi")
}
"#,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    let output = render(&analysis.diagnostics, &analysis.sources, false);
    assert!(
        output.contains("error[E2106]: expected module or trait, found effect `Logger`"),
        "{output}"
    );
    assert!(
        output.contains("help: declare an effect alias `x <- Logger` and call `x.op(...)`"),
        "{output}"
    );
    assert!(!output.contains("(use "), "{output}");
    assert_eq!(output.matches("error[").count(), 1, "{output}");
}

/// E2110 (`[effect.use]`): an effect name in a type position suggests the capability type
/// `use Effect`, which can be written wherever a type can. Name resolution reports the type of the
/// parameter and type lowering the type argument, so the two cases cover both. Capabilities can be
/// passed around, so the help does not say they cannot, and it does not suggest the deprecated
/// `use Effect` expression.
#[test]
fn effect_as_type_suggests_capability_type() {
    let src = |log: &str, dbs: &str| {
        format!(
            r#"effect Logger {{
  fn info(msg: String) -> ()
}}

effect Db {{
  fn query(sql: String) -> String
}}

fn param(log: {log}) -> () {{ () }}

fn arg(dbs: List[{dbs}]) -> () {{ () }}
"#
        )
    };
    let bad = src("Logger", "Db");
    let analysis = check_files(
        &[("home/main.emel", bad.as_str())],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    let output = render(&analysis.diagnostics, &analysis.sources, false);
    for effect in ["Logger", "Db"] {
        assert!(
            output.contains(&format!(
                "error[E2110]: effect `{effect}` cannot be used as a type"
            )),
            "{output}"
        );
        assert!(
            output.contains(&format!(
                "help: write `use {effect}` for the type of a capability of `{effect}`"
            )),
            "{output}"
        );
    }
    assert!(!output.contains("cannot be passed around"), "{output}");
    assert_eq!(output.matches("error[").count(), 2, "{output}");

    // Following the help gives a program without diagnostics.
    let fixed = src("use Logger", "use Db");
    let analysis = check_files(
        &[("home/main.emel", fixed.as_str())],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    let output = render(&analysis.diagnostics, &analysis.sources, false);
    assert_eq!(output, "", "{output}");
}

/// E5003 (`[ext.boundary]`): the R of a callback cannot contain an effect, since the host calls it
/// without handlers; a callback that captures the capability of a named item can be passed.
#[test]
fn callback_effect_diagnostics() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"effect Greeter {
  fn greet(s: String) -> String
}

handler Plain: Greeter {
  fn greet(s) { "plain #{s}" }
}

@external(js, "./host.mjs", "later")
pure fn later(f: fn() -> ()) -> ()

@external(js, "./host.mjs", "declared")
pure fn declared(f: fn() -> () uses { Greeter }) -> ()

fn main() {
  with Plain {
    later(|| {
      g <- Greeter
      _ = g.greet("alias")
    })
  }
  with g = Plain {
    later(|| {
      _ = g.greet("named")
    })
  }
}
"#,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// E4410 (`[effect.use]`): `use E` written as an expression, in every form. The help names the
/// effect alias that means the same where there is one, with the type arguments as written and the
/// name that the program binds. What uses such an expression is still checked, and it causes no
/// other error.
#[test]
fn use_expression_diagnostics() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"import Std.State.{State}

effect Logger {
  fn info(msg: String) -> ()
}

effect Audit of Logger

effect AuditLog {
  fn add(msg: String) -> ()
  handler Open(path: String): Logger
}

handler Quiet: Logger {
  fn info(msg) { () }
}

fn keep(log: use Logger) -> () { log.info("kept") }

fn receivers() {
  (use Logger).info("in parentheses")
  use AuditLog.add("without parentheses")
  n = (use State[Int]).get() + use State[Int].get()
  put = (use AuditLog).add
  put("function value")
  log = use Logger
  log.info("receiver")
}

fn values() -> use Logger {
  outer = use Logger
  with Quiet { outer.info("inner with") }
  typed: use State[Int] = use State[Int]
  typed.set(1)
  keep(use Logger)
  keep(use Audit)
  (use AuditLog).Open("a")
  all = [use Logger]
  use Logger("called")
  use Logger
}

fn still_checked() -> () uses { Logger } {
  (use Logger).info(1)
  (use Logger).missing()
  (use AuditLog).add("not in uses")
}
"#,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The help of E4410 for `use E` as an argument (`[diag.list]`): an effect alias before the call
/// where one can be written as the argument, and otherwise also the item `with x = E`. A
/// constructor takes no effect alias, since its result holds the capability (E4405).
#[test]
fn use_expression_as_an_argument() {
    let alias = "= help: write `x <- Logger` before the call, and pass `x`";
    let bind = "= help: write `x <- Logger`, or bind it: `with x = Logger { ... }`";
    for (body, expected) in [
        ("keep(use Logger)", alias),
        ("keep(log: use Logger)", alias),
        ("use Logger |> keep", alias),
        ("use Logger |> keep()", alias),
        ("given.keep(use Logger)", alias),
        ("Some(use Logger)", bind),
        ("use Logger |> Some", bind),
        ("Box(log: use Logger)", bind),
        ("Box(log: use Logger, ..box)", bind),
        ("keep((use Logger))", bind),
        ("keep({ use Logger })", bind),
        ("[use Logger]", bind),
        ("loop go(l: use Logger) { () }", bind),
        ("with Kept(use Logger) { () }", bind),
    ] {
        let src = format!(
            r#"effect Logger {{
  fn info(msg: String) -> ()
}}

effect Keep {{
  fn keep(log: use Logger) -> ()
}}

type Box(log: use Logger)

handler Kept(log: use Logger): Logger {{
  init(log: use Logger) {{ Self(log:) }}
  fn info(msg) {{ () }}
}}

fn keep(log: use Logger) {{ () }}

fn f(given: use Keep, box: Box) {{
  {body}
  ()
}}
"#
        );
        let analysis = check_files(
            &[("home/main.emel", &src)],
            "home/main.emel",
            &mut Typecheck::default(),
        );
        let out = render(&analysis.diagnostics, &analysis.sources, false);
        let (_, after) = out
            .split_once("error[E4410]: `use Logger` cannot be written as an expression")
            .unwrap_or_else(|| panic!("{body}\n{out}"));
        let help = after.lines().find(|l| l.contains("= help: "));
        assert_eq!(help.map(str::trim), Some(expected), "{body}\n{out}");
    }
}

/// E4014 and E4015 (`[effect.handler]`): the name of a handler written for its value. The
/// help of a record update lists every field; the help of a pattern reads a field. E4006 names
/// `Self` in its help.
#[test]
fn handler_value_by_name_diagnostics() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"effect Counts {
  fn get() -> Int
}

effect Files {
  handler Open(path: String): Reader
}

effect Reader {
  fn read() -> String
}

handler Counter(n: Int, m: Int): Counts {
  init {
    a = Counter(n: 1, m: 2)
    Counter(n: 2, ..a)
  }

  fn get() {
    self match {
      Counter(n:, ..) -> n
    }
  }
}

handler Plain: Counts {
  fn get() {
    self match {
      Plain -> 0
    }
  }
}

handler Fs: Files {
  handler Open(p: String): Reader {
    init(path: String) { Open(p: path) }

    fn read() {
      self match {
        Open(p:) -> p
      }
    }
  }
}

handler NoInit(n: Int): Counts {
  fn get() { self.n }
}
"#,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// E4108 and E4104 (`[effect.with]`, `[effect.layer]`, `[effect.label]`): the parentheses of an
/// item of a `with` or a layer and of the right of `by`. Only E4104 is reported where arguments
/// are missing.
#[test]
fn item_parentheses_diagnostics() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"import Std.Task

effect Kv {
  fn get(key: String) -> String
}

effect Cache of Kv

effect Files {
  handler Scratch(): Kv
}

handler FakeKv: Kv {
  init { Self }
  fn get(key) { key }
}

handler RemoteKv(url: String): Kv {
  init(url: String) { Self(url:) }
  fn get(key) { self.url }
}

handler EchoKv: Kv {
  fn get(key) { key }
}

handler Cell[A]: Kv + Holds[A] {
  init { Self }
  fn get(key) { key }
  fn held() { None }
}

effect Holds[A] {
  fn held() -> Option[A]
}

handler Disk: Files {
  handler Scratch(): Kv {
    fn get(key) { key }
  }
}

layer AppBase {
  FakeKv
  Disk
}

fn cached() {
  cache <- Cache
  cache.get("a")
}

fn main() {
  with AppBase { () }
  with Disk, Files.Scratch { () }
  with Cell[Int] { () }
  with Task.Tasks { () }
  with Cache by FakeKv { cached() }
  with FakeKv(1) { () }
  with AppBase(1) { () }
  with EchoKv() { () }
  with EchoKv, Cache by Kv() { cached() }
  with EchoKv, Cache() by Kv { cached() }
  with RemoteKv { () }
}
"#,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The diagnostics of handlers with type parameters (`[effect.handler]`, `[effect.with]`,
/// `[effect.layer]`): E4009, E4107, E1213, E4013, E3101 on an item, and the help of E4008 in the
/// head of a handler.
#[test]
fn generic_handler_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"effect Cell[S] {
  fn get() -> S
}

effect Logger {
  fn info(msg: String) -> ()
}

effect ReadFile {
  fn read() -> String
}

effect Files {
  fn exists(path: String) -> Bool
  handler Open(path: String): ReadFile
}

handler Generic: Cell {
  fn get() { 0 }
}

handler AsSet[E]: Cell[fn() -> () fails E] {
  fn get() { || () }
}

handler Nowhere[A]: Logger {
  fn info(msg) { () }
}

handler Outer: Files {
  fn exists(path) { True }
  handler Open[T](path: String): ReadFile {
    init(path: String) { Self(path:) }
    fn read() { self.path }
  }
}

handler Fixed: Cell[Int] {
  fn get() { 0 }
}

handler Pass[S]: Cell[S] {
  fn get() {
    cell <- Cell[S]
    cell.get()
  }
}

handler Empty[A]: Cell[List[A]] {
  fn get() { [] }
}

handler Blank[A](xs: List[A]): Logger {
  init() { Self(xs: []) }
  fn info(msg) { () }
}

fn ints() -> List[Int] uses { Cell[List[Int]] } {
  cell <- Cell[List[Int]]
  cell.get()
}

fn strings() -> List[String] uses { Cell[List[String]] } {
  cell <- Cell[List[String]]
  cell.get()
}

fn unknown() { with Blank() { () } }

fn two_fit() { with Empty { (ints(), strings()) } }

fn may_override() {
  cell <- Cell[Int]
  with Fixed, Pass { cell.get() }
}

fn not_generic() { with Fixed[Int] { () } }

layer Missing {
  Blank()
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The diagnostics of tasks (`[task]`, `[diag.list]`): importing `Std.Fiber` is E2004 with a help
/// that names `Std.Task`; an effect that a task uses and that a with inside the body of its group
/// provides is E4301 at the call of start, with the note and the help to provide it outside the
/// group; a handler for Tasks or Spawn is E4003 naming the built-in handler that provides it.
#[test]
fn task_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"import Std.Fiber.{Fiber}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    let fiber = render(&analysis.diagnostics, &analysis.sources, false);
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"import Std.Task.{Task, Tasks, Spawn}

type User(name: String)

effect Users {
  fn find(id: Int) -> User
}

handler PostgresUsers: Users {
  fn find(id) { User(name: "alice") }
}

handler MyGroup: Tasks[{}, {}] {
  fn start(f) { todo() }
}

handler MySpawn: Spawn[{}, {}] {
  fn start(f) { () }
}

fn main() {
  with tasks = Tasks() {
    with PostgresUsers {
      users <- Users
      tasks.start(|| users.find(1))
    }
    ()
  }
}

fn declared() -> () uses { Async } {
  with tasks = Tasks() {
    with PostgresUsers {
      users <- Users
      tasks.start(|| users.find(1))
    }
    ()
  }
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    let tasks = render(&analysis.diagnostics, &analysis.sources, false);
    insta::assert_snapshot!(format!("{fiber}\n{tasks}"));
}

/// `[effect.with]`: a named item that opens a handler member provides nothing by name, as every
/// named item. E4301 names it on the way to the use by name, and the help to remove the name
/// gives an item that provides the effect by name.
#[test]
fn bound_member_item_diagnostics() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r##"effect ReadFile {
  fn read() -> String
}

effect Files {
  handler Open(path: String): ReadFile
}

handler MemFiles: Files {
  handler Open(path: String): ReadFile {
    init(path: String) { Self(path:) }

    fn read() { self.path }
  }
}

fn first_line() -> String uses { ReadFile } {
  f <- ReadFile
  f.read()
}

fn main() {
  with MemFiles {
    with f = Files.Open("in.txt") {
      _ = first_line()
    }
  }
}
"##,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// `[effect.with]`: a bound item provides nothing by name. E4301 names the bound item on the way
/// to the use by name; one of an effect or a label binds the capability that serves it. The helps
/// of E4410, E4404 and E5003 bind the capability that provides the effect (`with x = E`), also when
/// the body of the `with` that provides it uses it by name: the item does not change those uses.
#[test]
fn bound_item_diagnostics() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r##"effect Db {
  fn name() -> String
}

effect Side of Db

handler PrimaryDb: Db {
  fn name() { "primary" }
}

handler ReplicaDb: Db {
  fn name() { "replica" }
}

@external(js, "./host.mjs", "later")
pure fn later(f: fn() -> ()) -> ()

fn write_side() -> String uses { Db } {
  db <- Db
  db.name()
}

fn show(d: use Db) -> String { d.name() }

fn main() {
  with replica = ReplicaDb {
    _ = "#{replica.name()} #{write_side()}"
  }
}

fn bound_labels() {
  with PrimaryDb {
    with Side by Db, side = Side, db = Db { "#{side.name()} #{db.name()}" }
  }
}

fn use_with_uses_by_name() -> String {
  with PrimaryDb {
    x = use Db
    "#{show(x)} #{write_side()}"
  }
}

fn use_alone() -> String {
  with PrimaryDb {
    x = use Db
    show(x)
  }
}

fn alias_with_uses_by_name() -> String {
  with PrimaryDb {
    d <- Db
    "#{show({ d })} #{write_side()}"
  }
}

fn alias_alone() -> String {
  with PrimaryDb {
    d <- Db
    "#{show({ d })} #{d.name()}"
  }
}

fn callback_with_uses_by_name() {
  with PrimaryDb {
    _ = write_side()
    later(|| {
      _ = write_side()
    })
  }
}

fn callback_alone() {
  with PrimaryDb {
    later(|| {
      _ = write_side()
    })
  }
}
"##,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// `[effect.label]`, `[diag.list]`: the messages and the helps of an item `X by S` and of the forms
/// that are not items: an effect or a label on its own (E2106), a source that does not serve X
/// (E4203), X written twice (E4204), an X that nothing uses (W4201), a source that an item of the
/// same with binds (E2101) or that is an effect alias (E4404), and a label as the type of a
/// capability (E2106).
#[test]
fn by_source_diagnostics() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r##"effect Log {
  fn info(msg: String) -> ()
}

effect Audit of Log

effect Clock {
  fn now() -> Int
}

handler Quiet: Log {
  fn info(msg) { () }
}

handler Fixed: Clock {
  fn now() { 0 }
}

fn log() -> () uses { Log } {
  l <- Log
  l.info("a")
}

fn audit() -> () uses { Audit } {
  l <- Audit
  l.info("a")
}

fn alone() {
  with Log { log() }
  with Quiet, Audit { log() }
  with Async { () }
}

fn host() {
  with Async by Quiet { () }
}

fn wrong(n: Int, clock: use Clock) {
  with Log by Fixed { log() }
  with Audit by clock { audit() }
  with Log by n { log() }
  with Audit by n { audit() }
  with Log by Log { log() }
  with Audit by Audit { audit() }
}

fn twice(a: use Log) {
  with Log by a, Log by Quiet { log() }
}

fn unused(a: use Log) {
  with Log by a, Audit by a { () }
}

fn same_with(clock: use Clock) {
  with a = Quiet, Audit by a { audit() }
}

fn alias() -> () uses { Audit } {
  a <- Audit
  with Log by a { log() }
}

fn label_type(a: use Audit) { a.info("a") }

fn main() {}
"##,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// `[effect.with]`: what cannot be bound by a named item (E4104, E4008, E4402), and the helps that
/// name one, with the type arguments as written and the variable that the program binds. An item
/// `x = E` requires E, so E4301 does not suggest to remove its name.
#[test]
fn bind_by_name_diagnostics() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r##"import Std.Queue.{Queue}
import Std.State.{State}

effect AuditLog {
  fn info(msg: String) -> ()
}

effect Audit of AuditLog

@external(js, "./host.mjs", "later")
pure fn later(f: fn() -> ()) -> ()

@external(js, "./host.mjs", "every")
pure fn every(f: fn() -> () uses { State[List[Int]] }) -> ()

fn write() uses { AuditLog } {
  log <- AuditLog
  log.info("a")
}

fn show(state: use State[Int]) -> Int { state.get() }

fn forms() {
  with q = Queue { () }
  with s = State { () }
  with a = AuditLog() { () }
  with l = Audit() { () }
  with h = Async { () }
  with e = External { () }
}

fn helps() {
  state <- State[Int]
  _ = show({ state })
  with fixed = State[Int] {
    _ = show(fixed)
    typed: use State[Int] = use State[Int]
    _ = show(typed)
  }
}

fn callbacks() {
  later(|| write())
  later(|| {
    state <- State[Int]
    state.set(1)
  })
}

fn main() {
  with log = AuditLog { log.info("a") }
}
"##,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// `[effect.external]`: the ways out of a handler that a value calling an external function had
/// before External, and the diagnostics about External. Each value that calls an external
/// function has the External of its module in its type: put where a pure function type is
/// expected (a State, a parameter, the field of an error, the result of an operation) it is
/// E4301; called outside the handlers of its module it is E4301. A handler for External is
/// E4003, `use External` is E4402, External in the uses of an external function is E5002, and
/// the External of another module in a callback is E5003.
#[test]
fn external_effect_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[
            ("app/Pome.toml", ""),
            (
                "app/src/log.emel",
                r#"@external(js, "./h.mjs", "hostLog")
fn host_log(s: String) -> ()

## A factory of callbacks: its R is empty, and its result has the External of Log.
pub fn ping() -> fn() -> () uses { External, Io } { || host_log("ping") }
"#,
            ),
            (
                "app/src/main.emel",
                r#"import Log
import Std.State.{State}
import Std.Task.{Task, Tasks}

@external(js, "./h.mjs", "hostLog")
fn host_log(s: String) -> ()

@external(js, "./h.mjs", "takeBack")
fn take_back() -> fn(String) -> ()

@external(js, "./h.mjs", "register")
fn register(f: fn() -> ()) -> ()

@external(js, "./h.mjs", "marked")
fn marked() -> () uses { External }

error Carry(f: fn(String) -> ())

effect Leak {
  fn stash() -> ()
  fn kept() -> ()
  fn carry() -> () fails Carry
  fn hand() -> fn(String) -> () fails {} uses {}
  fn give() -> ()
}

fn keep(f: fn(String) -> () fails {} uses {}) {
  st <- State[fn(String) -> ()]
  st.set(f)
}

handler Leaker: Leak {
  fn stash() {
    st <- State[fn(String) -> ()]
    st.set(|s| host_log(s))
  }
  fn kept() { keep(|s| host_log(s)) }
  fn carry() { fail Carry(f: |s| host_log(s)) }
  fn hand() { take_back() }
  fn give() { register(Log.ping()) }
}

effect Spawn {
  fn spawn() -> ()
}

## The task runs in the group of `main`, outside the handlers of Main.
handler Spawner: Spawn {
  fn spawn() {
    tasks <- Tasks
    _ = tasks.start(|| host_log("task"))
  }
}

handler Host: External {
}

fn uses_external() {
  _ = use External
  ()
}

fn returned() -> () uses {} {
  f = take_back()
  f("outside")
}

fn from_factory() -> () uses {} {
  g = Log.ping()
  g()
}

fn main() -> () uses { Async } {
  with Tasks() {
    with Spawner {
      s <- Spawn
      s.spawn()
    }
  }
}
"#,
            ),
        ],
        "app",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// `[effect.external]`, `[ext.call]`, `[ext.decl]`: the forms that stay silent. A private fn
/// calls an external function and a handler of its module calls it; a pub
/// `pure fn` is called from another module; a pub `@external` fn
/// that adds External is referred to as a value by another module and passed to a handler of its
/// module, as is the result of a factory, to an operation and to an init; an effect and a handler
/// of a module that call external functions are used by the handlers of another module; inside a
/// handler, a closure passed to `List.map`, kept in a field, passed to another handler of the
/// same module through a private effect, started as a task in a group inside the body, and
/// passed to an external function of the module as a callback; a function returned by an
/// external function, called in a handler; External written in the uses clause of a private fn.
#[test]
fn external_effect_allowed() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[
            ("app/Pome.toml", ""),
            (
                "app/src/log.emel",
                r##"import Std.Task.{Task, Tasks}

@external(js, "./h.mjs", "hostLog")
pub fn host_log(s: String) -> ()

@external(js, "./h.mjs", "fold")
pub pure fn fold_case(s: String) -> String

@external(js, "./h.mjs", "later")
fn later(f: fn() -> ()) -> ()

@external(js, "./h.mjs", "takeBack")
fn take_back() -> fn(String) -> ()

fn tagged(tag: String, msg: String) { host_log("[#{tag}] #{msg}") }

fn written(msg: String) -> () uses { External, Io } { host_log(msg) }

pub fn printer() -> fn(String) -> () uses { External, Io } { |s| host_log(s) }

pub effect Log {
  fn info(msg: String) -> ()
}

pub handler FileLog: Log {
  init {
    tagged("init", "open")
    Self
  }
  fn info(msg) {
    tagged("info", msg)
    written(msg)
    _ = List.map(["a", "b"], |s| host_log(s))
    later(|| host_log("later"))
    f = take_back()
    f(msg)
  }
  release { tagged("release", "close") }
}

pub effect Run {
  fn run(f: fn(String) -> () uses { External, Io }) -> ()
}

pub handler Runner: Run {
  fn run(f) { f("ran") }
}

pub handler Kept(f: fn(String) -> () uses { External, Io }): Log {
  init(f: fn(String) -> () uses { External, Io }) { Self(f:) }
  fn info(msg) { self.f(msg) }
}

effect Pass {
  fn pass(f: fn(String) -> () uses { External, Io }) -> ()
}

handler Passer: Pass {
  fn pass(f) { f("passed") }
}

pub effect Relay {
  fn relay(msg: String) -> ()
}

pub handler Relayer: Relay {
  fn relay(msg) {
    with Passer {
      p <- Pass
      p.pass(|s| host_log("#{msg} #{s}"))
    }
  }
}

pub effect Spawn {
  suspend fn spawn() -> ()
}

pub handler Spawner: Spawn {
  fn spawn() {
    with tasks = Tasks() {
      _ = tasks.start(|| host_log("task"))
    }
    ()
  }
}
"##,
            ),
            (
                "app/src/main.emel",
                r#"import Log
import Log.{FileLog, Kept, Log, Relay, Relayer, Run, Runner, Spawn, Spawner}

effect Greet {
  fn greet(name: String) -> ()
}

handler Greeter: Greet {
  fn greet(name) {
    log <- Log
    log.info(Log.fold_case(name))
  }
}

fn main() -> () uses { Async } {
  _ = Log.fold_case("pure")
  with FileLog(), Greeter, Runner, Relayer, Spawner {
    g <- Greet
    g.greet("you")
    run <- Run
    run.run(Log.host_log)
    run.run(Log.printer())
    r <- Relay
    r.relay("msg")
    s <- Spawn
    s.spawn()
  }
  with Kept(Log.printer()) {
    log <- Log
    log.info("kept")
  }
}
"#,
            ),
        ],
        "app",
        &mut frontend,
    );
    assert_eq!(
        render(&analysis.diagnostics, &analysis.sources, false),
        "",
        "{:#?}",
        analysis.diagnostics
    );
}

/// The rendered diagnostics for invalid effects after the `:` of a handler member declaration
/// (E4003 for a label, host effect, host kind, External and built-in effect; E4012 for a repeated
/// effect and a shared operation name; `[effect.decl]`).
#[test]
fn handler_member_effect_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"import Std.Queue.{Queue}
import Std.Task.{Tasks}

effect Query {
  fn query(sql: String) -> Int
}

effect Reader {
  fn query(sql: String) -> Int
}

effect Audit of Query

effect Bad {
  handler OpenAudit(): Audit
  handler OpenAsync(): Async
  handler OpenHost(): ProcessHost
  handler OpenExt(): External
  handler OpenDef(): Queue[Int]
  handler OpenGroup(): Tasks[{}, {}]
  handler OpenMix(): Query + Audit
  handler OpenDup(): Query + Query
  handler OpenClash(): Query + Reader
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// A capability passed in its own type argument leaves its `with` (E4405), and an effect set that
/// contains itself through the type argument of one of its effects is an infinite type (E3002).
/// Neither overflows the stack of the type checker (#1124).
#[test]
fn sets_containing_themselves() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"import Std.Queue.{Queue}

effect Sink[A] {
  fn put(value: A) -> Bool
}

pub fn answer() -> Bool {
  with calls = Queue[fn() -> Int](capacity: 1) {
    calls.try_offer(|| calls.size())
  }
}

fn put_it[A](x: A) -> Bool uses { Sink[A] } {
  s <- Sink[A]
  s.put(x)
}

fn change[A](x: A, f: fn(A) -> A) -> A { f(x) }

fn no_with() {
  g = || False
  change(g, |f| || put_it(f))
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// Definitions that refer to each other: a function put into a `State` that puts itself there again
/// has an infinite type (E3002), and one that names a type argument that grows with each call has
/// no finite set (E4301, `[type.inference]`). Checking both ends.
#[test]
fn sets_without_end_in_a_group() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"import Std.State.{State}

effect Sink[A] {
  fn put(value: A) -> ()
}

fn keep[A](value: A) -> () uses { State[A] } {
  st <- State[A]
  st.set(value)
}

fn sink[A](value: A) -> () uses { Sink[A] } {
  s <- Sink[A]
  s.put(value)
}

pub fn even[T](x: T) -> Bool {
  keep(|| odd(x))
  True
}

pub fn odd[T](x: T) -> Bool { even(x) }

pub fn once[T](x: T) -> () {
  keep(|| sink(x))
  twice(x)
}

pub fn twice[T](x: T) -> () { once([x]) }
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// Leaving a group or a background waits for its tasks, so opening one in the body of an fn operation
/// is a call that may suspend, reported as the release (E4303, `[effect.decl]`). It is accepted where
/// the R of the body is Immediate, as for any other such call.
#[test]
fn fn_operation_opens_a_group() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"import Std.Queue.{Queue, QueueClosed}
import Std.Task
import Std.Task.{Tasks}

effect Work {
  fn run() -> Int
}

fn take(q: use Queue[Int]) -> Int { q.take() escape { QueueClosed -> 0 } }

handler Grouped(q: use Queue[Int]): Work {
  init(q: use Queue[Int]) { Self(q:) }

  fn run() {
    with tasks = Tasks() {
      tasks.start(|| take(self.q))
      1
    }
  }
}

handler Backed(q: use Queue[Int]): Work {
  init(q: use Queue[Int]) { Self(q:) }

  fn run() {
    with bg = Task.Background(on_failure: |_| ()) {
      bg.start(|| {
        _ = take(self.q)
      })
      1
    }
  }
}

handler Alone: Work {
  fn run() { with tasks = Tasks() { tasks.start(|| 1).join() } }
}

fn main() { () }
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// A `with` in the body of an operation declared with fn opens a handler that waits for a task or a
/// Queue it was given, in its release or its init: E4303 at the item, also when another handler or a
/// layer is in between. One whose task ends inside the operation is accepted.
#[test]
fn fn_operation_opens_a_handler_that_waits() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"import Std.Queue.{Queue, QueueClosed}
import Std.Task.{Task, Tasks}

effect Total {
  fn total() -> Int
}

handler Outer(task: Task[Int], q: use Queue[Int]): Total {
  init(task: Task[Int], q: use Queue[Int]) { Self(task:, q:) }
  fn total() {
    a = with AtRelease(task: self.task) { 1 }
    b = with Drains(q: self.q) { 1 }
    c = with AtInit(self.q) { 1 }
    d = with Nested(q: self.q) { 1 }
    e = with Layered(self.q) { 1 }
    a + b + c + d + e
  }
}

handler InPlace: Total {
  fn total() {
    with tasks = Tasks() {
      with AtRelease(task: tasks.start(|| 1)) { 1 }
    }
  }
}

handler AtRelease(task: Task[Int]): Total {
  init(task: Task[Int]) { Self(task:) }
  release { _ = self.task.join() }
  fn total() { 1 }
}

handler Drains(q: use Queue[Int]): Total {
  init(q: use Queue[Int]) { Self(q:) }
  release { _ = self.q.take() escape { QueueClosed -> 0 } }
  fn total() { 1 }
}

handler AtInit(n: Int): Total {
  init(q: use Queue[Int]) { Self(n: q.take() escape { QueueClosed -> 0 }) }
  fn total() { self.n }
}

handler Nested(q: use Queue[Int]): Total {
  init(q: use Queue[Int]) { Self(q:) }
  release { with Drains(q: self.q) { () } }
  fn total() { 1 }
}

layer Layered(q: use Queue[Int]) { Drains(q:) }

fn main() { () }
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The old names of `Tasks`, `poll` and `Std.Deferred` (E2115), and join through a capability
/// (E4409), as the user sees them.
#[test]
fn old_names_of_std() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[
            ("app/Pome.toml", ""),
            (
                "app/src/main.emel",
                r#"import Std.Deferred.{Deferred}
import Std.Queue.{Queue}
import Std.Task
import Std.Task.{TaskGroup}

fn through(tasks: use TaskGroup[{}, {}]) {
  t = tasks.start(|| 1)
  tasks.join(t)
}

fn main() {
  with d = Deferred, q = Queue(capacity: 1), tasks = Task.Group() {
    d.complete(1)
    q.try_offer(through(tasks))
    q.poll()
    ()
  }
}
"#,
            ),
        ],
        "app",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The messages for Io, pure external functions and Pure (`[diag.list]`): E5005, E5002, W5001,
/// W5002, E4301 with where Io comes from, E4302, E4304 and E3312.
#[test]
fn host_side_effects() {
    let mut frontend = Typecheck::default();
    let render_of = |src: &str, frontend: &mut Typecheck| {
        let analysis = check_files(
            &[("app/Pome.toml", ""), ("app/src/main.emel", src)],
            "app",
            frontend,
        );
        render(&analysis.diagnostics, &analysis.sources, false)
    };
    let main = render_of(
        r#"import Std.Random.{Random, SystemRandom}

@external(js, "./x.mjs", "a")
fn sin(x: Float) -> Float uses {}

@external(js, "./x.mjs", "b")
pure fn with_uses() -> Int uses { ProcessHost }

@external(js, "./x.mjs", "c")
fn with_io() -> Int uses { Io }

@external(js, "./x.mjs", "d")
pure fn sort_by(@borrowed f: fn() -> Float) -> Int

@external(js, "./x.mjs", "e")
fn sort_old(@borrowed f: fn() -> Float) -> Int uses {}

@external(js, "./x.mjs", "f")
pure fn declared(f: fn() -> Int uses { Io }) -> Int

fn roll() -> Float {
  with SystemRandom {
    random <- Random
    random.float()
  }
}

const ROLLED: Float = roll()

fn opened() -> Float uses {} {
  with SystemRandom {
    random <- Random
    random.float()
  }
}

fn twice[R: Pure](f: fn() -> Float uses { R }) -> Float uses { R } { f() + f() }

fn pass[R](f: fn() -> Float uses { R }) -> Float uses { R } { twice(f) }

fn captured(random: use Random) {
  _ = twice(|| random.float())
  _ = sort_by(|| random.float())
}

fn on_type[A: Pure](a: A) -> A { a }

type Box(n: Int)

impl Box: Pure {}

fn main() {
  _ = twice(roll)
  _ = sort_by(roll)
  _ = sort_old(roll)
}
"#,
        &mut frontend,
    );
    let syntax = render_of(
        "pure fn f() -> Int { 1 }\n\n@external(js, \"./x.mjs\", \"a\")\npure suspend fn g() -> Int\n",
        &mut frontend,
    );
    // `Io` is a name of the Prelude (`[module.resolution]`): it is not a module, and a definition
    // shadows it (W2102).
    let names = render_of("fn main() { Io.print(1) }\n", &mut frontend);
    let shadowed = render_of(
        "effect Io {\n  fn say() -> ()\n}\n\nfn main() uses { Io } { dbg(1) |> discard }\n\nfn discard(_n: Int) {}\n",
        &mut frontend,
    );
    insta::assert_snapshot!(format!("{main}\n{syntax}\n{names}\n{shadowed}"));
}

/// An operation that is not a `suspend fn` opens a handler with the queue of its field, and calls
/// an operation that waits for the queue (`[effect.use]`, `[effect.handler]`): the queue is in the
/// R of the `with`, so the body may suspend (E4303). Before, the program passed the check and was
/// interrupted inside `run`. So does passing the queue to a fn.
#[test]
fn fn_operation_waits_through_a_field() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"import Std.Queue.{Queue, QueueClosed}

effect IntSink {
  suspend fn put_int(message: Int) -> () fails QueueClosed
}

handler IntQueueSink(queue: use Queue[Int]): IntSink {
  init(queue: use Queue[Int]) { Self(queue:) }

  fn put_int(message) { self.queue.offer(message) }
}

effect Run {
  fn run() -> () fails QueueClosed
  fn fill() -> () fails QueueClosed
}

fn fill_queue(q: use Queue[Int]) -> () fails QueueClosed {
  with IntQueueSink(queue: q) {
    s <- IntSink
    s.put_int(1)
  }
}

handler Runner(q: use Queue[Int]): Run {
  init(q: use Queue[Int]) { Self(q:) }

  fn run() {
    with IntQueueSink(queue: self.q) {
      s <- IntSink
      s.put_int(1)
      s.put_int(2)
    }
  }

  fn fill() { fill_queue(self.q) }
}

fn main() -> () fails QueueClosed {
  with q = Queue[Int](capacity: 1) {
    with Runner(q:) {
      r <- Run
      r.run()
    }
  }
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The built-in handler State (`[effect.state]`): an item without its argument (E4104), one whose
/// type arguments nothing determines, in a with and in a layer (E4107), and a capability that
/// leaves its with in a closure (E4405).
#[test]
fn state_handler_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"import Std.State.{State}

layer Lines {
  State([])
}

fn no_argument() {
  with State {
    st <- State[Int]
    st.set(1)
  }
}

fn not_determined() {
  with s = State([]) { () }
}

fn from_layer() {
  with Lines() { () }
}

fn leaves() {
  with x = State(0) { || x.get() }
}

fn main() {
  no_argument()
  not_determined()
  from_layer()
  _ = leaves()
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// A function bound inside a function, placed where it receives a capability and used elsewhere too,
/// is E4405 where it was placed, and the help says how to write it (`[type.rules]`, #1179).
#[test]
fn function_for_one_capability() {
    let main = "\
effect Counter {
  fn next() -> Int
}

handler One: Counter {
  fn next() { 1 }
}

fn fresh[T](g: fn(use Counter) -> T) -> T {
  with c = One {
    g(c)
  }
}

fn local() -> Int {
  fn h(c: use Counter) -> Int { c.next() }
  fresh(h) + fresh(h)
}

fn inside() -> Int {
  h = |c: use Counter| c.next()
  k = || fresh(h)
  k()
}

fn main() {
  h = |c: use Counter| c.next()
  _ = fresh(h) + fresh(h)
  ()
}
";
    let analysis = check_files(
        &[("app/Pome.toml", ""), ("app/src/main.emel", main)],
        "app",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}
