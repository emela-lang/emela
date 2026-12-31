//! Snapshot tests of name resolution (HIR dumps and diagnostics).
//! Examples are taken from spec 4.4, chapters 5 and 6, 7.3, 8.2 to 8.5, and chapter 10.

use std::fmt::Write;
use std::path::Path;

use emela_resolve::{
    BuiltinKind, BuiltinTable, MemoryFs, ModuleName, build_import_graph, collect_modules,
    dump_module, imports, resolve, to_type_name,
};
use la_arena::ArenaMap;

mod queries;

/// [`resolve`] without the warnings of the deprecated forms of a handler (W4004). Many programs of
/// the tests keep these forms, which are accepted until 0.31. The tests of `emela-driver` cover the
/// warnings.
fn resolve_program(
    modules: &emela_resolve::ModuleMap,
    trees: &ArenaMap<emela_resolve::ModuleId, emela_syntax::ast::SourceFile>,
) -> (emela_resolve::hir::Program, Vec<emela_resolve::Diagnostic>) {
    let (program, mut diagnostics) = resolve(modules, trees, &builtins());
    diagnostics.retain(|d| {
        !matches!(
            d.kind,
            emela_resolve::DiagnosticKind::DeprecatedHandler { .. }
        )
    });
    (program, diagnostics)
}

/// A stand-in table of built-in modules, until the core table (#122) lands.
fn builtins() -> BuiltinTable {
    BuiltinTable::new()
        .functions("String", &["contains", "concat", "length"])
        .functions(
            "List",
            &["map", "filter", "fold", "partition", "get", "tail", "each"],
        )
        .functions("Option", &["or_fail", "or"])
        .module(
            "Map",
            &[("Map", BuiltinKind::Type), ("to_list", BuiltinKind::Fn)],
        )
        .functions("Int", &["to_string"])
        .module(
            "Time",
            &[("Instant", BuiltinKind::Type), ("now", BuiltinKind::Fn)],
        )
}

/// Resolves the files under `src/` and returns the dump and diagnostics per module. Syntax errors
/// are not allowed.
fn run(files: &[(&str, &str)]) -> String {
    run_with_core(files, &[])
}

/// `core` is the bundled core's sources (file name and contents), placed under `<core>/`.
/// Only the `src/` modules are dumped.
fn run_with_core(files: &[(&str, &str)], core: &[(&str, &str)]) -> String {
    let fs = MemoryFs::new(files.iter().map(|(path, _)| format!("src/{path}")));
    let (mut modules, diagnostics) = collect_modules(&fs, Path::new("src"), false);
    assert_eq!(diagnostics, []);
    for (file, _) in core {
        let stem = file.strip_suffix(".emel").unwrap();
        let name = ModuleName::new([to_type_name(stem).unwrap()]);
        let (_, shadowed) = modules.add_core(name, Path::new("<core>").join(file));
        assert_eq!(shadowed, None);
    }
    let text_of = |file: &Path| -> &str {
        if let Ok(path) = file.strip_prefix("<core>") {
            return core.iter().find(|(p, _)| Path::new(p) == path).unwrap().1;
        }
        let path = file.strip_prefix("src").unwrap();
        files.iter().find(|(p, _)| Path::new(p) == path).unwrap().1
    };
    // A source enables experimental features with lines `# experimental: <name>`
    // (`[intro.experimental]`).
    let enabled: Vec<_> = modules
        .iter()
        .map(|(id, data)| {
            let names: Vec<String> = text_of(&data.file)
                .lines()
                .filter_map(|line| line.strip_prefix("# experimental: "))
                .map(|name| name.trim().to_owned())
                .collect();
            (id, names)
        })
        .collect();
    for (id, names) in enabled {
        modules.set_features(id, names);
    }
    let mut trees = ArenaMap::default();
    let mut import_lists = ArenaMap::default();
    for (id, data) in modules.iter() {
        let path = data.file.to_str().unwrap();
        let text = text_of(&data.file);
        let parse = emela_syntax::parse_with(text, modules.syntax_features(id));
        assert!(
            parse.diagnostics().is_empty(),
            "{path}: {:?}",
            parse.diagnostics()
        );
        import_lists.insert(id, imports(&parse.tree()));
        trees.insert(id, parse.tree());
    }
    let (_, graph_diagnostics) = build_import_graph(&modules, &import_lists);
    assert_eq!(graph_diagnostics, []);
    let (program, diagnostics) = resolve_program(&modules, &trees);

    let mut out = String::new();
    for (id, data) in modules.iter().filter(|(id, _)| !modules.is_core(*id)) {
        writeln!(
            out,
            "== {} ({})",
            data.name,
            emela_resolve::shown_path(&data.file)
        )
        .unwrap();
        out.push_str(&dump_module(&program, &modules, id));
    }
    if !diagnostics.is_empty() {
        out.push_str("== diagnostics\n");
    }
    for d in &diagnostics {
        let text = text_of(&d.file);
        let range = d.range.unwrap();
        let level = if d.kind.is_warning() {
            "warning"
        } else {
            "error"
        };
        writeln!(
            out,
            "{level} {}@{:?} `{}`: {d}",
            emela_resolve::shown_path(&d.file),
            range,
            &text[range]
        )
        .unwrap();
    }
    out
}

fn diagnostics(files: &[(&str, &str)]) -> String {
    let out = run(files);
    match out.find("== diagnostics\n") {
        Some(i) => out[i + "== diagnostics\n".len()..].to_owned(),
        None => String::new(),
    }
}

#[test]
fn email_module_4_4() {
    insta::assert_snapshot!(run(&[
        (
            "email.emel",
            r##"pub opaque type Email(value: String)

pub error InvalidEmail(input: String)

pub fn parse(input: String) -> Email fails InvalidEmail {
  if String.contains(input, "@") {
    Email(value: input)
  } else {
    fail InvalidEmail(input:)
  }
}

pub fn to_string(email: Email) -> String {
  email.value
}
"##,
        ),
        (
            "main.emel",
            r##"import Email
import Email.{Email, InvalidEmail}

fn register(input: String) -> Email.Email fails InvalidEmail {
  Email.parse(input)
}

fn show(email: Email) -> String {
  Email.to_string(email)
}

fn safe(input: String) -> Option[Email] {
  Some(Email.parse(input)) escape {
    InvalidEmail(input: _) -> None
  }
}
"##,
        ),
    ]));
}

#[test]
fn data_chapter_5() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"type User(id: Int, name: String)

type Pair[A, B](first: A, second: B)

type Todo(
  id:        Int,
  title:     String,
  completed: Bool,
)

enum Shape {
  Circle(radius: Float)
  Rect(Float, Float)
  Empty
}

enum Tree[Item] {
  Leaf
  Node(Tree[Item], Item, Tree[Item])
}

type Config(port: Int)

const MAX_RETRY = 3
const DEFAULT_CONFIG = Config(port: 8080)

fn make() -> (User, Pair[Int, String], Shape, ()) {
  (User(id: 1, name: "a"), Pair(1, second: "b"), Circle(1.0), ())
}

fn retry(n: Int) -> Bool {
  n match {
    MAX_RETRY -> False
    _         -> True
  }
}
"##,
    )]));
}

#[test]
fn functions_chapter_6() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"fn add(x: Int, y: Int) -> Int {
  x + y
}

fn map[A, B](xs: List[A], f: fn(A) -> B) -> List[B] {
  xs match {
    []           -> []
    [x, ..rest]  -> [f(x), ..map(rest, f)]
  }
}

fn connect(host: String, port: Int) -> () { () }

fn apply(f: (fn(Int) -> Int), x: Int) -> Int { f(x) }

fn is_even(n: Int) -> Bool { n % 2 == 0 }

fn calls(xs: List[Int], scores: Map[String, Int]) {
  connect("localhost", 5432)
  connect("localhost", port: 5432)
  port = 1
  connect(host: "localhost", port:)
  count = 0
  count = count + 1
  (evens, odds) = List.partition(xs, is_even)
  pairs: List[(String, Int)] = Map.to_list(scores)
  label = if count > 0 { "あり" } else { "なし" }
  total = xs
    |> List.filter(is_even)
    |> List.fold(from: 0, f: add)
  doubled = List.map(xs, |x| x * 2)
  "#{label}: #{total}"
}

enum Shape {
  Circle(radius: Float)
  Rect(Float, Float)
  Empty
}

fn area(shape: Shape) -> Float {
  shape match {
    Circle(radius:) where radius > 0.0 -> 3.14 * radius * radius
    Circle(_)                          -> 0.0
    Rect(w, h)                         -> w * h
    Empty                              -> 0.0
  }
}

type User(id: Int, name: String)

fn name_of(user: User) -> String {
  User(name:, ..) = user
  name
}
"##,
    )]));
}

#[test]
fn errors_chapter_7() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"type User(id: Int)
type Data(id: Int)

error NotFound(id: Int)
error DbError(message: String)
error Unavailable(reason: String)

fn find_user(id: Int) -> User fails NotFound { fail NotFound(id:) }
fn guest_user() -> User { User(id: 0) }
fn load(id: Int) -> Data fails NotFound | DbError { fail DbError(message: "x") }
fn default_data() -> Data { Data(id: 0) }

fn rethrow(e: NotFound) -> User fails NotFound {
  fail e
}

fn main(id: Int) {
  user = find_user(id) escape {
    NotFound(_) -> guest_user()
  }
  data = load(id) escape {
    NotFound(_) -> default_data()
  }
  other = load(id) escape {
    DbError(message:) -> fail Unavailable(reason: message)
  }
  found = Some(find_user(id)) escape {
    NotFound(_) -> None
  }
  user
}
"##,
    )]));
}

#[test]
fn effects_chapter_8() {
    insta::assert_snapshot!(run(&[
        (
            "app.emel",
            r##"import Effects.{Logger, Users, Clock, Config, User, NotFound}

pub handler ConsoleLogger: Logger {
  fn info(msg) { console_log(msg) }
}

@external(js, "console.log")
fn console_log(msg: String) -> ()

@external(js, "pg.connect")
fn pg_connect(url: String) -> Connection

@external(js, "pg.close")
fn pg_close(conn: Connection) -> ()

@external
type Connection

pub handler PostgresUsers(conn: Connection): Users {
  init {
    config <- Config
    Self(conn: pg_connect(config.db_url()))
  }

  release {
    pg_close(self.conn)
  }

  fn find(id) { todo() }
}

pub handler EnvConfig: Config {
  fn db_url() { "postgres://" }
}

pub handler JsClock: Clock {
  fn sleep(ms) {
    ()
  }
  fn now() { todo() }
}

pub layer AppLive {
  EnvConfig
  ConsoleLogger
  JsClock
  PostgresUsers
}

fn greet(id: Int) {
  log <- Logger
  users <- Users

  user = users.find(id) |> Option.or_fail(NotFound(id:))
  log.info("hello #{user.name}")

  clock <- Clock
  clock.sleep(1000)
  user
}

fn main() {
  with AppLive { greet(1) }
  with AppLive, ConsoleLogger {
    with primary = Logger {
      with ConsoleLogger {
        primary.info("x")
      }
    }
  }
}
"##,
        ),
        (
            "effects.emel",
            r##"pub type User(id: Int, name: String)

pub error NotFound(id: Int)

pub effect Logger {
  fn info(msg: String) -> ()
}

pub effect Users {
  fn find(id: Int) -> Option[User]
}

pub effect Config {
  fn db_url() -> String
}

pub effect Clock {
  suspend fn sleep(ms: Int) -> ()
  fn now() -> Time.Instant
}

fn update[A, R: Immediate](x: A, f: fn(A) -> A uses { R }) -> A uses { R } {
  f(x)
}
"##,
        ),
    ]));
}

#[test]
fn traits_chapter_10() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"pub trait Decode {
  fn decode(json: String) -> Self fails DecodeError
}

pub error DecodeError(message: String)

pub trait Compare: Eq {
  fn compare(self, other: Self) -> Ordering

  fn max(self, other: Self) -> Self {
    Compare.compare(self, other) match {
      Less -> other
      _    -> self
    }
  }
}

type User(id: Int, name: String)
  derive Eq, Show

impl User: Show {
  fn show(self) { "User(#{self.name})" }
}

type Pair[A, B](first: A, second: B)

impl Pair[A: Eq, B: Eq]: Eq {
  fn eq(self, other) { Eq.eq(self.first, other.first) }
}

fn largest[A: Ord + Show](xs: List[A]) -> Option[A] {
  todo()
}

fn describe(user: User) -> String {
  user |> Show.show
}
"##,
    )]));
}

#[test]
fn undefined_names() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"type User(id: Int)
error NotFound(id: Int)

fn f(count: Int) -> Strng {
  x = cout + 1
  y = Usr(id: 1)
  z = Lisst.map([], |a| a)
  w = List.mapp([], |a| a)
  v = Show.shw(1)
  u = Undefined
  x match {
    Nothing -> 1
    MISSING -> 2
  }
}

fn g[A](a: B) -> A fails NotFonud uses { Loger } { a }
"##,
    )]));
}

/// The top-level pattern of an escape arm is limited to errors (E2106); `_` and a variable pass
/// name resolution (`[module.resolution]`), and only the constructor that is not an error is
/// reported.
#[test]
fn escape_arm_patterns() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"type User(id: Int)
error NotFound(id: Int)

fn f() -> Int fails NotFound { fail NotFound(id: 1) }

fn g() {
  a = f() escape { _ -> 0 }
  b = f() escape { e -> 0 }
  c = f() escape { User(_) -> 0 }
}
"##,
    )]));
}

/// A pattern in place of a lambda parameter name becomes a hidden parameter and a binding at the
/// head of the body (spec 6.1).
#[test]
fn lambda_param_patterns() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"fn f(xs: List[(Int, Int)]) -> Int {
  List.fold(xs, from: 0, f: |acc, (a, _): (Int, Int)| acc + a)
}
"##,
    )]));
}

/// Names bound by different parameters of a lambda clash too (E2109, spec 6.1).
#[test]
fn lambda_param_duplicates() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"fn f() {
  g = |x, x| x
  h = |x, (x, y)| y
  k = |(a, b), [a, ..]| b
}
"##,
    )]));
}

/// A parameter of an fn of an impl or a handler is a pattern, lowered as one of a lambda: a hidden
/// parameter and a binding at the head of the body (`[fn.decl]`, `[trait.impl]`,
/// `[effect.handler]`). A name stays a parameter, and a written type stays on the parameter.
#[test]
fn impl_and_handler_param_patterns() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"trait Merge {
  fn merge(self, pair: (Int, Int), extra: Int) -> Int
}

type Box(n: Int)

impl Box: Merge {
  fn merge(self, (a, _): (Int, Int), _) { a + self.n }
}

effect Kv {
  fn insert(entry: (String, Int), m: Int) -> Int
  suspend fn get(key: String) -> Int
}

handler Store: Kv {
  fn insert((key, value), m: Int) { value + m }
  suspend fn get(_, _) { () }
}
"##,
    )]));
}

/// The body of an fn written `by e` is one call with e as the callee and the parameters of the
/// declaration as the arguments, `self` included, also for a trait of the prelude and an effect
/// declared later (`[trait.impl]`, `[effect.handler]`).
#[test]
fn impl_and_handler_delegations() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"trait Merge {
  fn merge(self, other: Int, extra: Int) -> Int
  fn make(n: Int) -> Self
}

type Inner(n: Int)

type Box(inner: Inner)

fn compare_boxes(a: Box, b: Box) -> Ordering { Ord.compare(a.inner.n, b.inner.n) }

impl Box: Merge {
  fn merge by self.inner.merge
  fn make by |n| Box(Inner(n))
}

impl Box: Ord {
  fn compare by compare_boxes
}

handler Store(inner: use Kv): Kv {
  init(inner: use Kv) { Self(inner:) }

  fn insert by self.inner.insert
  fn unknown by self.inner.insert

  handler Cursor(from: Int): Rows {
    fn next by self.from.step
  }
}

effect Kv {
  fn insert(key: String, value: Int) -> Int
  handler Cursor(from: Int): Rows
}

effect Rows {
  fn next(count: Int) -> Int
}
"##,
    )]));
}

/// Names bound by different parameters of an fn of an impl or a handler clash (E2109,
/// `[fn.decl]`).
#[test]
fn impl_and_handler_param_duplicates() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"trait Merge {
  fn merge(self, pair: (Int, Int), extra: Int) -> Int
}

type Box(n: Int)

impl Box: Merge {
  fn merge(self, (a, b), a) { a }
}

effect Kv {
  fn insert(entry: (String, Int), m: Int) -> Int
}

handler Store: Kv {
  fn insert((m, value), m) { value }
}
"##,
    )]));
}

#[test]
fn duplicates() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"type User(id: Int, id: Int)
enum User { Admin }
fn f() { 1 }
fn f() { 2 }
effect Log {
  fn info() -> ()
  fn info() -> ()
}
fn g[A, A](x: Int, x: Int) {
  (y, y) = (1, 2)
  (1, 2) match {
    (z, z) -> z
  }
}
"##,
    )]));
}

#[test]
fn private_items() {
    insta::assert_snapshot!(diagnostics(&[
        (
            "lib.emel",
            "pub fn open() { 1 }\nfn secret() { 2 }\ntype Hidden(x: Int)\npub type Shown(x: Int)\n",
        ),
        (
            "main.emel",
            "import Lib\nimport Lib.{open, secret, Hidden, Shown, Missing}\n\nfn f() {\n  Lib.secret()\n  Lib.open()\n  Lib.nothing()\n}\n",
        ),
    ]));
}

#[test]
fn opaque_outside_module() {
    insta::assert_snapshot!(diagnostics(&[
        (
            "email.emel",
            "pub opaque type Email(value: String)\npub opaque enum Token {\n  Raw(String)\n}\npub fn make() -> Email { Email(value: \"\") }\nfn inside(e: Email) -> String {\n  Email(value:) = e\n  value\n}\n",
        ),
        (
            "main.emel",
            "import Email\nimport Email.{Email, Raw}\n\nfn f(e: Email) {\n  a = Email(value: \"x\")\n  b = Email.Email(value: \"y\")\n  c = Raw(\"z\")\n  Email(value:) = e\n  Email.make() match {\n    Email(value: v) -> v\n  }\n}\n",
        ),
    ]));
}

#[test]
fn constructor_collisions() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"enum Color {
  Red
  Green
}

enum Light {
  Red
  Yellow
}

type Green(x: Int)

enum Maybe[A] {
  Some(A)
  None
}

fn f() -> Maybe[Int] {
  Some(1)
}
"##,
    )]));
}

#[test]
fn type_param_shadowing() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"type Item(id: Int)

fn first[Item, A](xs: List[Item]) -> Option[Item] { todo() }

type Box[String](value: String)
"##,
    )]));
}

#[test]
fn wrong_kinds() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"type User(id: Int)
enum Shape {
  Empty
}
error NotFound(id: Int)
effect Logger {
  fn info(msg: String) -> ()
}
handler Console: User {
  fn info(msg) { self }
}
layer App { Logger, Console }

fn f(x: Logger) -> Int fails User uses { Console } {
  log <- User
  with Logger { 1 }
  fail Empty
  y = 1 escape {
    Empty -> 2
  }
  Logger.info("x")
  z = Int
  s = self
  1
}

fn g(self) -> Self { 1 }

impl User: Show {
  fn display(self) { "" }
}
"##,
    )]));
}

#[test]
fn ambiguous_module_and_trait() {
    insta::assert_snapshot!(diagnostics(&[
        ("codec.emel", "pub fn encode() { 1 }\n"),
        (
            "main.emel",
            "import Codec\n\ntrait Codec {\n  fn encode(self) -> String\n}\n\nfn f() { Codec.encode() }\n",
        ),
    ]));
}

#[test]
fn spans_point_at_source() {
    let text = "fn f(x: Int) -> Int { x + 1 }\n";
    let fs = MemoryFs::new(["src/main.emel"]);
    let (modules, _) = collect_modules(&fs, Path::new("src"), false);
    let (id, _) = modules.iter().next().unwrap();
    let mut trees = ArenaMap::default();
    trees.insert(id, emela_syntax::parse(text).tree());
    let (program, diagnostics) = resolve_program(&modules, &trees);
    assert_eq!(diagnostics, []);
    // Every node has a module and a range, and the range lies within the source.
    for (_, expr) in program.exprs.iter() {
        assert_eq!(expr.span.module, id);
        assert!(usize::from(expr.span.range.end()) <= text.len());
    }
    let texts: Vec<&str> = program
        .exprs
        .iter()
        .map(|(_, e)| &text[e.span.range])
        .collect();
    assert_eq!(texts, ["x", "1", "x + 1", "{ x + 1 }"]);
    let local = program.locals.iter().next().unwrap().1;
    assert_eq!(&text[local.span.range], "x");
}

#[test]
fn record_update_5_3() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"type User(id: Int, name: String)
error NotFound(id: Int, detail: String)
enum Shape {
  Circle(radius: Float)
}
effect Counter {
  fn get() -> Int
}
handler Fixed(value: Int): Counter {
  init { Self(value: 0) }
  fn get() {
    next = Fixed(value: 1, ..self)
    next.value
  }
}

fn rename(user: User) -> User {
  User(name: "b", ..user)
}

fn retag(e: NotFound) -> NotFound {
  NotFound(detail: "x", ..e)
}

fn bad(user: User, shape: Shape) {
  a = Circle(radius: 1.0, ..shape)
  b = rename(name: "c", ..user)
  c = User("c", ..user)
  d = user(name: "c", ..user)
  d
}
"##,
    )]));
}

/// A small core standing in for the bundled core sources.
const CORE: &[(&str, &str)] = &[
    (
        "option.emel",
        r##"pub fn or[A](o: Option[A], default: A) -> A {
  o match {
    Some(x) -> x
    None    -> default
  }
}

@intrinsic
pub fn is_some[A](o: Option[A]) -> Bool
"##,
    ),
    (
        "map.emel",
        r##"pub opaque type Map[K, V](entries: List[(K, V)])

@intrinsic
pub fn get[K, V](m: Map[K, V], key: K) -> Option[V]
"##,
    ),
    (
        "prelude.emel",
        r##"pub enum Ordering {
  Less
  Equal
  Greater
}

pub fn identity[A](x: A) -> A { x }
"##,
    ),
];

#[test]
fn core_modules_are_implicit() {
    insta::assert_snapshot!(run_with_core(
        &[
            ("util.emel", "pub fn twice(x: Int) -> Int { x + x }\n"),
            (
                "main.emel",
                r##"fn lookup(m: Map[String, Int]) -> Int {
  Option.or(Map.get(m, "a"), 0)
}

fn order(x: Int) -> Ordering {
  if Option.is_some(Some(x)) { Less } else { identity(Greater) }
}

fn not_imported() -> Int {
  Util.twice(1)
}
"##,
            ),
        ],
        CORE,
    ));
}

#[test]
fn intrinsic_only_in_core() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"@intrinsic
fn length(s: String) -> Int

@intrinsic
type Handle(id: Int)

@intrinsic
pub opaque type Raw

@intrinsic
fn with_body() -> Int { 1 }
"##,
    )]));
}

/// `[kw.annotation]`: in the bundled sources, `@intrinsic` may be put on a type without fields (a
/// built-in type such as `Bytes`), not on one with fields (E2202).
#[test]
fn intrinsic_types_in_core() {
    insta::assert_snapshot!(run_with_core(
        &[("main.emel", "fn size(b: Raw.Raw) -> Raw.Raw { b }\n",)],
        &[(
            "raw.emel",
            r##"@intrinsic
pub opaque type Raw

@intrinsic
pub type Cooked(n: Int)
"##,
        )],
    ));
}

/// `[kw.annotation]`, `[api.std.array]`: a built-in type of the bundled sources may take type
/// parameters (`Array[A]`).
#[test]
fn intrinsic_types_with_parameters_in_core() {
    insta::assert_snapshot!(run_with_core(
        &[(
            "main.emel",
            "fn first(s: Seq.Seq[Int]) -> Seq.Seq[Int] { s }\n",
        )],
        &[(
            "seq.emel",
            r##"@intrinsic
pub opaque type Seq[A]
"##,
        )],
    ));
}

/// `[effect.handler]`: the parameters of init are in scope in its body only. The arguments of
/// `with`, `layer` and the right of `by` are resolved where the item is written.
#[test]
fn handler_init_arguments() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"pub effect Kv {
  fn get(key: String) -> String
}

effect AuditKv of Kv

const NAME: String = "KV"

handler WorkerKv(binding: String): Kv {
  init(binding: String, retries: Int) { Self(binding:) }
  fn get(key) { self.binding }
}

layer AppLive {
  WorkerKv(binding: NAME, retries: 3)
}

fn main() {
  name = "KV"
  kv <- Kv
  with WorkerKv(binding: name, retries: 1) { kv.get("a") }
  audit_kv <- AuditKv
  with AppLive, AuditKv by WorkerKv(name, 2) { audit_kv.get("a") }
}
"##,
    )]));
}

/// `H(...)` at a `with` is a call of init, not a construction of the handler value, so it is not
/// a record update (E2111). The parameters of init are not seen outside it.
#[test]
fn handler_init_argument_errors() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"pub effect Kv {
  fn get(key: String) -> String
}

handler WorkerKv(binding: String): Kv {
  init(binding: String) { Self(binding:) }
  fn get(key) { binding }
}

fn main(base: Int) {
  kv <- Kv
  with WorkerKv(binding: "a", ..base) { kv.get("a") }
  with WorkerKv(binding: missing) { kv.get("a") }
}
"##,
    )]));
}

/// `@export` and `@entry` (spec 12.7, 12.8): the export names are kept, and the argument of
/// `@entry` is looked up as a value, in the module or through a module path.
#[test]
fn export_and_entry() {
    insta::assert_snapshot!(run(&[
        (
            "main.emel",
            r##"import Http

@export(js, "add")
@export(js, "default", "add")
@export(c, "add")
pub fn add(a: Int, b: Int) -> Int { a + b }

@export(js, "default", "run")
fn local(app: fn(Int) -> Int, x: Int) -> Int { app(x) }

@entry(local)
@entry(Http.serve)
fn app(x: Int) -> Int { x }

@entry(missing)
fn unknown(x: Int) -> Int { x }

@entry(Http.missing)
fn unknown_member(x: Int) -> Int { x }

@entry
fn no_arg(x: Int) -> Int { x }

@entry("serve")
fn string_arg(x: Int) -> Int { x }
"##,
        ),
        (
            "http.emel",
            r##"@export(js, "default", "fetch")
pub fn serve(app: fn(Int) -> Int, x: Int) -> Int { app(x) }
"##,
        ),
    ]));
}

/// In the module of a type, an fn whose first parameter has that type at its head cannot have
/// the name of one of its fields (E3109, `[data.type]`), so that a method call never finds both.
/// A fn of another module, or whose first parameter has another type, may.
#[test]
fn fn_named_like_a_field() {
    insta::assert_snapshot!(diagnostics(&[
        (
            "main.emel",
            r#"pub type Request(headers: List[String], url: String)

pub error NotFound(id: Int)

pub type Pair[A](left: A, right: A)

pub fn headers(req: Request, name: String) -> List[String] { req.headers }

fn url(n: Int) -> Int { n }

fn other(name: String, req: Request) -> Int { 0 }

fn id(e: NotFound) -> Int { e.id }

fn left[A](p: Pair[A]) -> A { p.left }
"#,
        ),
        (
            "other.emel",
            r#"import Main.{Request}

fn headers(req: Request) -> List[String] { req.headers }
"#,
        ),
    ]));
}

/// Every expression and pattern form lowers to its own HIR node: each operator, literal, string
/// shape, and each form a binding's left side takes as a pattern (spec 6.5, 17.6).
#[test]
fn lowering_forms() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"type Point(x: Int, y: Int)
const MAX: Int = 3

fn ops(a: Int, b: Bool, f: Float) -> Bool {
  c = a + a - a * a / a % a
  d = a == a && a != a || a < a && a <= a && a > a && a >= a
  e = !b
  g = -f
  h = a |> ops
  assert b
  i = 1_000 + 2
  j = 2.5
  k = ""
  l = "plain"
  m = "x #{a} y #{f}"
  b
}

fn binding_patterns(p: Point, xs: List[Int], s: String, n: Int, o: Option[Int]) {
  _ = p
  Option.None = o
  MAX = n
  "s" = s
  -1 = n
  () = ()
  Point(x:, y: _) = p
  [first, ..rest] = xs
  [only] = xs
}

fn match_patterns(n: Int, xs: List[Int], u: (), f: Float, p: Point, s: String) -> Int {
  n match {
    -1 -> 0
    0 -> 1
    MAX -> 2
    _ -> 3
  }
  xs match {
    [a, ..] -> a
    [] -> 0
  }
  f match {
    -1.5 -> 0
    _ -> 1
  }
  u match {
    () -> 0
  }
  p match {
    Point(x:, ..) -> x
  }
  s match {
    "a" -> 1
    _ -> 2
  }
}

fn update(p: Point) -> Point {
  Point(x: 1, ..p)
}
"##,
    )]));
}

/// Resolves one `main.emel` with no syntax or resolution errors.
fn program(src: &str) -> emela_resolve::hir::Program {
    let fs = MemoryFs::new(["src/main.emel"]);
    let (modules, _) = collect_modules(&fs, Path::new("src"), false);
    let mut trees = ArenaMap::default();
    for (id, _) in modules.iter() {
        let parse = emela_syntax::parse(src);
        assert!(parse.diagnostics().is_empty(), "{:?}", parse.diagnostics());
        trees.insert(id, parse.tree());
    }
    let (program, diagnostics) = resolve_program(&modules, &trees);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    program
}

/// The source definition named `name` of kind `kind`.
fn def_named(
    program: &emela_resolve::hir::Program,
    name: &str,
    kind: emela_resolve::hir::DefKind,
) -> emela_resolve::hir::DefId {
    program
        .defs
        .iter()
        .find(|(_, d)| d.name == name && d.kind == kind)
        .map(|(id, _)| id)
        .unwrap_or_else(|| panic!("no {kind:?} `{name}`"))
}

/// The queries type inference makes of the HIR: prelude names, the impl of an impl fn, and the
/// operations of an effect and of a label (spec 8.6).
#[test]
fn program_queries() {
    use emela_resolve::hir::{DefKind, Item};
    let program = program(
        r##"type User(id: Int)
impl User: Show {
  fn show(self) { "" }
}
fn show(u: User) -> String { "" }
effect Console {
  fn print(s: String) -> ()
}
effect Audit of Console
trait Named {}
fn make() -> User { User(id: 1) }
"##,
    );
    // Prelude names, constructors included; a source name is not one.
    let option = program.prelude_def("Option").unwrap();
    let some = program.prelude_def("Some").unwrap();
    assert_eq!(program.defs[option].name, "Option");
    assert!(matches!(program.item(some), Some(Item::Ctor(c)) if c.owner == option));
    assert_eq!(program.prelude_def("User"), None);
    // A variant without payload is a constructor of its enum too.
    let none = program.prelude_def("None").unwrap();
    assert!(matches!(program.item(none), Some(Item::Ctor(c)) if c.owner == option));

    let impl_show = def_named(&program, "show", DefKind::ImplFn);
    let (owner, f) = program.impl_fn(impl_show).unwrap();
    assert_eq!(program.defs[owner].kind, DefKind::Impl);
    assert_eq!(f.def, impl_show);
    assert_eq!(
        program.impl_fn(def_named(&program, "show", DefKind::Fn)),
        None
    );

    let console = def_named(&program, "Console", DefKind::Effect);
    let audit = def_named(&program, "Audit", DefKind::Effect);
    let print = def_named(&program, "print", DefKind::Op);
    assert_eq!(program.label_base(audit), Some(console));
    assert_eq!(program.label_base(console), None);
    assert_eq!(program.effect_ops(console), [print]);
    assert_eq!(program.effect_ops(audit), [print]);

    // The module sees its own trait and the Prelude's.
    let main = program.modules.iter().next().unwrap().1;
    let named = def_named(&program, "Named", DefKind::Trait);
    let show = program.prelude_def("Show").unwrap();
    assert!(main.traits.contains(&named) && main.traits.contains(&show));

    // Each written name records where it points: in a signature and in a body.
    let user = def_named(&program, "User", DefKind::Type);
    let user_ctor = def_named(&program, "User", DefKind::Ctor);
    let refs_to = |target| {
        program
            .refs
            .iter()
            .filter(|r| r.target == emela_resolve::hir::RefTarget::Def(target))
            .count()
    };
    // `impl User`, `u: User`, `-> User`.
    assert_eq!(refs_to(user), 3);
    // `User(id: 1)`.
    assert_eq!(refs_to(user_ctor), 1);
}

/// A name of the wrong kind in a with item, a label of `by`, the right of `by`, a trait position,
/// a type argument, and `use` of a type parameter.
#[test]
fn wrong_kinds_in_effect_and_trait_positions() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"type User(id: Int)
effect Log {
  fn info(msg: String) -> ()
}
effect Audit of Log
handler Quiet: Log {
  fn info(msg) { () }
}
layer App { Quiet }
fn helper() { 1 }

fn f[Eff]() -> Int uses { Eff } {
  with User { 1 }
  with User by Quiet { 1 }
  with Audit by User { 1 }
  with Audit by Quiet { 1 }
  with Quiet by Audit { 1 }
  with Audit by App { 1 }
  eff <- Eff
  xs: List[Quiet] = []
  1
}

trait Named: User {}
impl User: User {}
fn g[A: User](a: A) -> Int { 1 }
"##,
    )]));
}

/// An effect or a label as an item of a with on its own, a label as a capability type, and an X of
/// `X by S` that only the host provides, are E2106 (`[effect.label]`). In a layer, an effect is
/// E2106 without those helps.
#[test]
fn effects_and_labels_in_with_items() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"effect Log {
  fn info(msg: String) -> ()
}
effect Audit of Log
effect Hits of Pair[Int]
effect Pair[A] {
  fn get() -> A
}
handler Quiet: Log {
  fn info(msg) { () }
}

fn alone() {
  with Log { () }
  with Quiet, Audit { () }
  with Hits { () }
  with Async { () }
}

fn host() {
  with Async by Quiet { () }
  with Io by Quiet { () }
  with External by Quiet { () }
}

fn types(a: use Audit, h: use Hits, b: use Log + Audit) -> Audit { () }

fn aliases(log: use Log) {
  a <- Audit
  with b = Audit {
    with Log by a { b.info("a") }
    with c = Audit { c.info("a") }
  }
}
"##,
    )]));
}

/// The items of a with are evaluated outside it: a name that an item of the same with binds is not
/// in scope in the arguments of an item, nor right of `by` (E2101, `[effect.with]`). One of an outer
/// with of the same name is.
#[test]
fn names_of_the_items_of_the_same_with() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"effect Log {
  fn info(msg: String) -> ()
}
effect Audit of Log
handler Kept(log: use Log): Log {
  init(log: use Log) { Self(log:) }
  fn info(msg) { self.log.info(msg) }
}

fn f(outer: use Log) {
  with log = Kept(log: outer), Audit by log { () }
  with Audit by log, log = Kept(log: outer) { () }
  with log = Kept(log: outer), Kept(log:) { () }
  with log = Kept(log: outer), Kept(log: with Audit by log { log }) { () }
  with outer = Kept(log: outer), Audit by outer { outer.info("a") }
  with log = Kept(log: outer) {
    with Audit by log { log.info("a") }
  }
  with Audit by logs { () }
}
"##,
    )]));
}

/// Types in every position: a function type with an error set and an effect set, set type
/// arguments (spec 9.2), and type arguments of an effect in uses.
#[test]
fn type_forms() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"error Timeout
error Refused
effect Log {
  fn info(msg: String) -> ()
}
effect State[S] {
  fn get() -> S
}
type Box[A](value: A)

fn run[E, R](
  f: fn(Int) -> Box[Int] fails E | Timeout uses { R, Log },
  h: Handler[Timeout | Refused, { Log, State[Int] }],
) -> Int fails E uses { R, State[Box[Int]] } {
  1
}
"##,
    )]));
}

/// "Did you mean" for a name imported from a module looks at the module's own definitions, not at
/// what it imports; for the left of `.`, traits are candidates too.
#[test]
fn suggestions_for_imports_and_qualified_names() {
    insta::assert_snapshot!(diagnostics(&[
        ("lib.emel", "import Util.{opener}\npub fn open() { 1 }\n",),
        ("util.emel", "pub fn opener() { 1 }\n"),
        (
            "main.emel",
            "import Lib.{opne, openr}\n\nfn f() {\n  Shw.show(1)\n}\n",
        ),
    ]));
}

/// A built-in module with a type of its own name gives that type (`Map[K, V]`); one without
/// does not.
#[test]
fn eponymous_types_of_builtin_modules() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        "fn f(m: Map[Int, Int], t: Time) -> Int { 1 }\n",
    )]));
}

/// The pub definitions of a bundled `Prelude` replace the built-in Prelude's names; private ones
/// and the ones it imports do not.
#[test]
fn core_prelude_overrides_the_builtin_prelude() {
    insta::assert_snapshot!(run_with_core(
        &[(
            "main.emel",
            "fn f(o: Option[Int], h: Helper, s: Secret) -> Ordering { Less }\n",
        )],
        &[
            (
                "prelude.emel",
                "import Extra.{Helper}\npub enum Option[A] {\n  Some(A)\n  None\n}\ntype Secret(x: Int)\n",
            ),
            ("extra.emel", "pub type Helper(x: Int)\n"),
        ],
    ));
}

/// A number keeps its kind (an integer or a float), and the last expression of a block is its
/// value, not a statement (spec 6.3).
#[test]
fn literals_keep_their_kind_and_a_block_ends_in_its_value() {
    use emela_resolve::hir::{DefKind, ExprKind, Item, Literal};
    let program = program(
        "fn f() -> Float {\n  n = 1_000\n  2.5\n}\nfn g(x: Float) -> Int {\n  x match {\n    -1.5 -> 1\n    _ -> 2\n  }\n}\n",
    );
    let f = def_named(&program, "f", DefKind::Fn);
    let Some(Item::Fn(item)) = program.item(f) else {
        panic!("expected an fn")
    };
    let ExprKind::Block(block) = &program.exprs[item.body.unwrap()].kind else {
        panic!("expected a block")
    };
    assert_eq!(block.stmts.len(), 1);
    let tail = block.tail.expect("the last expression is the value");
    assert_eq!(
        program.exprs[tail].kind,
        ExprKind::Lit(Literal::Float("2.5".into()))
    );
    let ints: Vec<_> = program
        .exprs
        .iter()
        .filter_map(|(_, e)| match &e.kind {
            ExprKind::Lit(Literal::Int(n)) => Some(n.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(ints, ["1000", "1", "2"]);
    let float_pats: Vec<_> = program
        .pats
        .iter()
        .filter_map(|(_, p)| match &p.kind {
            emela_resolve::hir::PatKind::Lit(Literal::Float(n)) => Some(n.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(float_pats, ["-1.5"]);
}

/// Scopes and declarations at their edges: type parameters do not outlive their declaration, a
/// handler's field and an fn of the same name clash (E3109), `self` in a lambda inside an impl, a
/// duplicate operation keeps the first signature, a handler of a label does not look up its
/// operations, qualified traits, and the type arguments of `use` and of `by`.
#[test]
fn scopes_and_declarations() {
    insta::assert_snapshot!(run(&[
        ("lib.emel", "pub trait Named {}\npub type Thing(x: Int)\n",),
        (
            "main.emel",
            r##"import Lib
type User(id: Int)
effect Log {
  fn info(msg: String) -> ()
  fn info(code: Int) -> Int
}
effect Audit of Log
effect State[S] {
  fn get() -> S
}
handler Quiet: Audit {
  fn info(msg) { () }
}
handler Pg(conn: Int): Log {
  fn info(msg) { () }
}
enum Shape {
  Dot
}
effect Spawn {
  fn fork[T](x: T) -> T
  fn join(x: T) -> Int
}
@intrinsic
type Raw
@intrinsic
effect Hidden {}

@entry(Lib.Thing.make)
fn serve() { 1 }

fn first[A](a: A) -> A { a }
fn second(x: A) -> Int { 1 }
fn conn(p: Pg) -> Int { 1 }

impl User: Lib.Named {
  fn name(self) {
    f = |self| self
    1
  }
}
impl User: Lib.Thing {}

fn effects(o: Option[Int], p: User) -> Int uses { State[Int], Audit } {
  s <- State[Int]
  Some(v) = o
  q = Nope(id: 1, ..p)
  r = Dot(id: 1, ..p)
  with Audit by State[Int] { 1 }
  1
}
"##,
        ),
    ]));
}

/// The import paths of a file, for the import graph: one per `import`, with its segments.
#[test]
fn imports_lists_each_import_path() {
    let parse = emela_syntax::parse("import Http.Client\nimport Json.{decode}\n");
    let paths: Vec<String> = imports(&parse.tree())
        .iter()
        .map(|i| i.path.to_string())
        .collect();
    assert_eq!(paths, ["Http.Client", "Json"]);
}

/// Two imports that give the same name to different modules clash; importing one module twice
/// does not.
#[test]
fn import_aliases() {
    insta::assert_snapshot!(diagnostics(&[
        ("aa/item.emel", "pub fn f() { 1 }\n"),
        ("bb/item.emel", "pub fn g() { 1 }\n"),
        ("cc.emel", "pub fn h() { 1 }\n"),
        (
            "main.emel",
            "import Aa.Item\nimport Bb.Item\nimport Cc\nimport Cc\n"
        ),
    ]));
}

/// `@intrinsic` is allowed on effects and types without fields of the bundled sources; a core
/// module's type of its own name is its eponymous type only if it is pub and its own.
#[test]
fn core_intrinsics_and_eponymous_types() {
    insta::assert_snapshot!(run_with_core(
        &[("main.emel", "fn f(s: Sec[Int], b: Box) -> Int { 1 }\n",)],
        &[
            (
                "scope.emel",
                "@intrinsic\npub effect Scope {}\n@intrinsic\npub type Bytes\n"
            ),
            ("sec.emel", "type Sec[A](a: A)\n"),
            ("box.emel", "import Other.{Box}\n"),
            ("other.emel", "pub type Box(x: Int)\n"),
        ],
    ));
}

/// Resolves the files under `src/` with `core` bundled (as in [`run_with_core`]), and returns the
/// program and the module map.
fn program_with_core(
    files: &[(&str, &str)],
    core: &[(&str, &str)],
) -> (emela_resolve::hir::Program, emela_resolve::ModuleMap) {
    let fs = MemoryFs::new(files.iter().map(|(path, _)| format!("src/{path}")));
    let (mut modules, _) = collect_modules(&fs, Path::new("src"), false);
    for (file, _) in core {
        let stem = file.strip_suffix(".emel").unwrap();
        let name = ModuleName::new([to_type_name(stem).unwrap()]);
        modules.add_core(name, Path::new("<core>").join(file));
    }
    let mut trees = ArenaMap::default();
    for (id, data) in modules.iter() {
        let name = data.file.file_name().unwrap().to_str().unwrap();
        let text = files
            .iter()
            .chain(core)
            .find(|(p, _)| p.ends_with(name))
            .unwrap()
            .1;
        trees.insert(id, emela_syntax::parse(text).tree());
    }
    let (program, diagnostics) = resolve_program(&modules, &trees);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    (program, modules)
}

/// A bundled `Prelude` that defines a Prelude name replaces the built-in definition in
/// [`hir::Prelude::defs`], so the name is looked up there once.
#[test]
fn a_core_prelude_definition_replaces_the_builtin_one() {
    let (program, _) = program_with_core(
        &[("main.emel", "fn f(o: Option[Int]) -> Int { 1 }\n")],
        &[(
            "prelude.emel",
            "pub enum Option[A] {\n  Some(A)\n  None\n}\n",
        )],
    );
    let options: Vec<_> = program
        .prelude
        .defs
        .iter()
        .filter(|&&d| program.defs[d].name == "Option")
        .collect();
    assert_eq!(options.len(), 1);
    let option = program.prelude_def("Option").unwrap();
    assert!(matches!(
        program.defs[option].module,
        emela_resolve::hir::DefModule::Source(_)
    ));
}

/// Each segment of an import path records the module it names.
#[test]
fn import_paths_refer_to_their_modules() {
    use emela_resolve::hir::RefTarget;
    let (program, modules) = program_with_core(
        &[
            ("http/client.emel", "pub fn get() { 1 }\n"),
            ("http.emel", "pub fn h() { 1 }\n"),
            ("main.emel", "import Http.Client\n"),
        ],
        &[],
    );
    let named: Vec<String> = program
        .refs
        .iter()
        .filter_map(|r| match r.target {
            RefTarget::Module(m) => Some(modules[m].name.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(named, ["Http", "Http.Client"]);
}

/// A local fn binds its name from the declaration to the end of its block and inside its own
/// body, captures what is visible at the declaration, and can write the type parameters of the
/// enclosing fn (`[fn.local]`, `[module.resolution]`).
#[test]
fn local_fn_scopes() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"fn zip[A, B](xs: List[A], ys: List[B], from: Int) -> List[(A, B)] {
  fn onto(xs: List[A], ys: List[B], acc: List[(A, B)]) -> List[(A, B)] {
    x = from
    onto(xs, ys, acc)
  }
  onto(xs, ys, [])
}

fn length(xs: List[Int]) -> Int {
  # A parameter of the same name hides the local fn in its body.
  fn go(go: Int) -> Int { go }
  # A later binding hides the local fn.
  go = 1
  go
}

fn hides_top_level() -> Int {
  fn length(n: Int) -> Int { n }
  length(1)
}
"##,
    )]));
}

/// A local fn is not visible before its declaration, so two local fns cannot call each other, and
/// its body does not see bindings that come after it (`[fn.local]`).
#[test]
fn local_fn_not_hoisted() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"fn f() -> Int {
  a = before(1)
  fn even(n: Int) -> Bool { if n == 0 { True } else { odd(n - 1) } }
  fn odd(n: Int) -> Bool { if n == 0 { False } else { even(n - 1) } }
  fn before(n: Int) -> Int { later }
  later = 1
  inner = {
    fn hidden() -> Int { 1 }
    hidden()
  }
  hidden()
}
"##,
    )]));
}

/// The parameters of a local fn share one binder, as those of a top-level fn do (E2109).
#[test]
fn local_fn_param_duplicates() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"fn f() -> Int {
  fn go(x: Int, x: Int) -> Int { x }
  go(1, 2)
}
"##,
    )]));
}

/// A loop expression is a local fn called in place with its initial values (`[fn.loop]`). The
/// initial values are resolved outside the loop, so the parameters are not visible in them; the
/// name is visible only in the body; a parameter, binding or local fn of the same name in the
/// body hides it, and the name and the parameters hide a top-level fn of the same name
/// (`[module.resolution]`).
#[test]
fn loop_scopes() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"fn range(from: Int, to: Int) -> List[Int] {
  loop onto(to:, acc: []) {
    if to <= from { acc } else { onto(to - 1, [to - 1, ..acc]) }
  }
}

fn outer_values(a: Int) -> Int {
  loop go(a: 1, b: a) { b }
}

fn hidden(n: Int) -> Int {
  x = loop go(go: n) { go }
  y = loop go(i: n) {
    go = i
    go
  }
  x + y
}

fn hides_top_level() -> Int {
  loop range(from: 0) { from }
}
"##,
    )]));
}

/// The name of a loop expression is not visible in its parentheses nor after it (`[fn.loop]`).
#[test]
fn loop_name_scope() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"fn f() -> Int {
  a = loop go(i: go) { i }
  b = loop again(i: 0) { i }
  again(1)
}
"##,
    )]));
}

/// The name of a loop expression can be written only as the callee of a call in tail position of
/// its body (E3111), and not as a value (E3112, `[fn.loop]`). A pipe into it is a call; an
/// `escape` or `with` around the whole loop does not count; a name that hides it is not checked.
#[test]
fn loop_name_uses() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"error Boom

fn tail(n: Int, xs: List[Int]) -> Int {
  a = loop go(i: n) {
    if i > 0 { go(i - 1) } else { i }
  }
  b = loop go(i: n, acc: 0) {
    xs match {
      [] -> acc
      _ where i > 0 && acc > 0 -> go(i - 1, acc + 1)
      _ -> go(acc: 1, i: 0)
    }
  }
  even = loop go(i: n) { i == 0 || i > 1 && go(i - 2) }
  c = loop go(i: n) {
    x = 1
    { i |> go }
  }
  d = loop go(i: n) { (i - 1) |> go() } escape { Boom -> 0 }
  e = loop go(i: n) {
    go = |k| k
    go(go(i))
  }
  a + b + c + d + e
}

fn not_tail(n: Int) -> Int {
  a = loop go(i: n) { go(i) + 1 }
  b = loop go(i: n) { go(go(i)) }
  c = loop go(i: n) {
    x = go(i)
    x
  }
  d = loop go(i: n) {
    go(i)
    i
  }
  e = loop go(i: n) { !go(i) }
  f = loop go(i: n) { go(i) |> g }
  g = loop go(i: n) { if go(i) > 0 { 1 } else { 0 } }
  a + b + c + d + e + f + g
}

fn not_tail_constructs(n: Int) -> Int {
  a = loop go(i: n) { go(i) escape { Boom -> 0 } }
  b = loop go(i: n) { boom() escape { Boom where go(i) > 0 -> 0 } }
  c = loop go(i: n) { with Quiet { go(i) } }
  d = loop go(i: n) { (|| go(i))() }
  e = loop go(i: n) {
    fn inner() -> Int { go(i) }
    inner()
  }
  f = loop go(i: n) {
    loop inner(j: i) { go(j) }
  }
  g = loop go(i: n) {
    loop inner(j: go(i)) { j }
  }
  a + b + c + d + e + f + g
}

fn as_value(xs: List[Int]) -> Int {
  a = loop go(i: 0) {
    f = go
    List.map(xs, go)
    g(go:)
    i
  }
  a
}

fn boom() -> Int fails Boom { fail Boom }
fn g(go: Int) -> Int { go }
handler Quiet: Log {
  fn info() { () }
}
effect Log {
  fn info() -> ()
}
"##,
    )]));
}

/// The body of each arm of an `escape` in tail position is a tail position (`[fn.loop]`): of an arm
/// with a guard, a partial pattern, `_`, and of an `escape` in an arm of another. When the `escape`
/// itself is not in tail position, a call in an arm is E3111 with the reason of the `escape`.
#[test]
fn loop_calls_in_escape_arms() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"error Boom(at: Int)
error Other

fn tail(n: Int) -> Int {
  a = loop go(i: n) {
    boom(i) escape {
      Boom(at: 1) -> go(0)
      Boom(at:) where at > 5 -> go(at - 1)
      Boom(at:) -> {
        x = at - 1
        x |> go()
      }
      _ -> if i > 0 { go(i - 1) } else { 0 }
    }
  }
  b = loop go(i: n) {
    boom(i) escape {
      Boom(_) -> boom(i) escape { _ -> go(i - 1) }
      Other -> i match {
        0 -> 0
        _ -> go(i - 1)
      }
    }
  }
  c = loop go(i: n) {
    with Quiet { boom(i) } escape { _ -> go(i - 1) }
  }
  a + b + c
}

fn not_tail(n: Int) -> Int {
  a = loop go(i: n) { with Quiet { boom(i) escape { _ -> go(i) } } }
  b = loop go(i: n) { boom(i) escape { _ -> with Quiet { go(i) } } }
  c = loop go(i: n) { { boom(i) escape { Other -> go(i) } } escape { _ -> 0 } }
  d = loop go(i: n) { (boom(i) escape { _ -> go(i) }) + 1 }
  e = loop go(i: n) {
    x = boom(i) escape { _ -> go(i) }
    x
  }
  f = loop go(i: n) { boom(i) escape { _ -> go(i) + 1 } }
  a + b + c + d + e + f
}

fn boom(n: Int) -> Int fails Boom | Other { fail Boom(at: n) }
handler Quiet: Log {
  fn info() { () }
}
effect Log {
  fn info() -> ()
}
"##,
    )]));
}

/// A type written as an initial value (E2106), and a parameter written twice, which is reported
/// by type inference as an argument given twice (E3104), not here (`[fn.loop]`).
#[test]
fn loop_head_errors() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"fn f() -> Int {
  a = loop go(i: Int) { 1 }
  b = loop go(a: 1, a: 2) { a }
  a + b
}
"##,
    )]));
}

/// The type of a capability `use E` (`[effect.use]`, `[grammar.type]`) names an effect with its
/// type arguments, wherever a type can be written.
#[test]
fn capability_types() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"effect Db {
  fn query(q: String) -> Int
}

effect State[S] {
  fn get() -> S
}

type Pool(dbs: List[use Db])

fn pick(primary: use Db, replica: use Db, write: Bool) -> use Db {
  if write { primary } else { replica }
}

fn take(f: fn(use State[Int]) -> Int, s: (use State[Int], Int)) -> Int { 0 }
"##,
    )]));
}

/// `use E` where E is not an effect is E2106, as for `use E` in an expression: a type, a type
/// parameter, a handler.
#[test]
fn capability_type_of_a_non_effect() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"effect Db {
  fn query(q: String) -> Int
}

handler PrimaryDb: Db {
  fn query(q) { 1 }
}

fn f[A](a: use Int, b: use A, c: use PrimaryDb, d: use Missing) { () }
"##,
    )]));
}

/// A handler that implements several effects (`[effect.handler]`): each operation resolves to
/// the effect that declares it, and an inner handler to the handler member of whichever listed
/// effect has it. A handler member and the type of a capability list several effects too
/// (`[grammar.decl]`, `[grammar.type]`).
#[test]
fn multi_effect_handlers() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"effect Query {
  fn query(sql: String) -> Int
}

effect Execute {
  fn execute(sql: String) -> ()
}

effect State[S] {
  fn get() -> S
}

effect Files {
  handler Lock(path: String): Query + Execute
}

effect Pool {
  fn size() -> Int
}

handler SystemTx(conn: Int): Query + Execute + State[Int] {
  init(conn: Int) { Self(conn:) }
  fn query(sql) { self.conn }
  fn execute(sql) { () }
  fn get() { self.conn }
}

handler SystemFiles: Files + Pool {
  handler Lock(path: String): Query + Execute {
    init(path: String) { Self(path:) }
    fn query(sql) { 0 }
    fn execute(sql) { () }
  }

  fn size() { 1 }
}

fn copy(src: use Query, dst: use Query + Execute + State[Int]) -> () {
  dst.execute(src.query(""))
}
"##,
    )]));
}

/// An operation or an inner handler that none of the listed effects has is E2102, which names
/// all of them.
#[test]
fn multi_effect_handler_unknown_operation() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"effect Query {
  fn query(sql: String) -> Int
}

effect Execute {
  fn execute(sql: String) -> ()
}

handler SystemTx: Query + Execute {
  fn query(sql) { 0 }
  fn execute(sql) { () }
  fn quer(sql) { 0 }

  handler Open(path: String): Query {
    init(path: String) { Self(path:) }
  }
}

fn f(x: use Query + Int) { () }
"##,
    )]));
}

/// Handler members of an effect (`[effect.decl]`), inner handlers that implement them
/// (`[effect.handler]`), and the items of `with` that open them and bind names
/// (`[effect.with]`): `Files.Open` names the handler member, `fs.Open` keeps the capability for
/// type inference, and a bound name is in scope in the body only.
#[test]
fn handler_members() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"effect ReadFile {
  fn read(max: Int) -> Int
}

effect Files {
  suspend handler Open(path: String): ReadFile
  fn count() -> Int
}

effect Logger {
  fn info(msg: String) -> ()
}

handler ConsoleLogger: Logger {
  fn info(msg) { () }
}

handler SystemFiles: Files {
  handler Open(path: String): ReadFile {
    init(path: String) { Self(path:) }
    fn read(max) { max }
  }

  fn count() { 0 }
}

handler TracedFiles: Files {
  handler Open(inner: use ReadFile): ReadFile {
    init(path: String) { Self(inner: Files.Open(path)) }
    fn read(max) { self.inner.read(max) }
  }

  fn count() { 0 }
}

fn open_in(fs: use Files, path: String) -> Int {
  with f = fs.Open(path), g = Files.Open("b"), log = ConsoleLogger {
    log.info(path)
    f.read(g.read(1))
  }
}
"##,
    )]));
}

/// Items that open a handler member without a name, and on the right of `by`
/// (`[grammar.expr]`, `[effect.with]`, `[effect.label]`): `Files.Open` and `Audit.Open` (through
/// a label) name the handler member, and `fs.Open` keeps the capability for type inference, on
/// either side of `by`.
#[test]
fn handler_members_without_a_name_and_right_of_by() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"effect ReadFile {
  fn read(max: Int) -> Int
}

effect Files {
  handler Open(path: String): ReadFile
}

effect Audit of Files

effect Source of ReadFile

effect Sink of ReadFile

type Pair(first: use Files, second: use ReadFile)

fn open_in(fs: use Files, path: String) -> Int {
  with Files.Open(path), fs.Open("b"), Audit.Open("c") {
    file <- ReadFile
    file.read(1)
  }
}

fn plugged(fs: use Files, path: String) -> Int {
  with Source by Files.Open(path), Sink by fs.Open("b"), ReadFile by Audit.Open("c"), s = Source {
    file <- Sink
    s.read(file.read(1))
  }
}

fn by_capability(fs: use Files, pair: Pair) -> Int {
  with Audit by fs, Files by pair.first, Source by pair.second {
    file <- Source
    file.read(1)
  }
}
"##,
    )]));
}

/// A name that is not a handler member after an effect, and an inner handler named by its name
/// outside its init.
#[test]
fn handler_member_names() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"effect ReadFile {
  fn read(max: Int) -> Int
}

effect Files {
  handler Open(path: String): ReadFile
}

fn f() -> Int {
  with x = Files.Opn("a") { x.read(1) }
}

fn g() -> Int {
  with x = Files.Open("a") { 0 }
  x
}
"##,
    )]));
}

/// An effect alias `x <- E` is not a value: each reference is lowered to its own `use E`
/// (`[effect.use]`), which the HIR shows.
#[test]
fn effect_alias() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"effect Logger {
  fn info(msg: String) -> ()
}

fn greet() {
  log <- Logger
  log.info("a")
  f = log.info
  log.info("b")
  g = |s| log.info(s)
  g("c")
}
"##,
    )]));
}

/// E4404: an effect alias written as a value, and a handler member opened through one
/// (`[effect.use]`).
#[test]
fn effect_alias_misuse() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r##"effect Logger {
  fn info(msg: String) -> ()
}

effect ReadFile {
  fn read(max: Int) -> Int
}

effect Files {
  handler Open(path: String): ReadFile
}

type Box(log: Int)

fn pass(x: Int) -> Int { x }

fn values() {
  log <- Logger
  a = log
  pass(log)
  b = [log]
  c = Box(log:)
  d = "#{log}"
  log
}

fn members() -> Int {
  fs <- Files
  with t = fs.Open("a") { t.read(1) }
}

handler Quiet: Logger {
  init {
    fs <- Files
    r = fs.Open("a")
    Self
  }

  fn info(msg) { () }
}
"##,
    )]));
}

/// E4410: `use E` written as an expression, in every form (`[effect.use]`). The help names an
/// effect alias where it means the same: for `(use E).op(...)` and `use E.op(...)`, and for
/// `x = use E` whose x is only the receiver of operations in the same function and outside later
/// `with`s. An effect that only the host provides is left to type checking (E4402).
#[test]
fn use_expression() {
    let src = r##"effect Logger {
  fn info(msg: String) -> ()
}

effect LogStore {
  fn put(msg: String) -> ()
}

handler Quiet: Logger {
  fn info(msg) { () }
}

fn keep(x: use Logger) -> use Logger { x }

fn forms() {
  (use Logger).info("a")
  use Logger.info("without parentheses")
  f = (use LogStore).put
  receiver = use Logger
  receiver.info("b")
  passed = use Logger
  keep(passed).info("c")
  captured = use Logger
  g = || captured.info("d")
  inner = use Logger
  with Quiet { inner.info("e") }
  keep(use Logger)
  annotated: use Logger = use Logger
  annotated.info("f")
  in_parens = (use Logger)
  use Logger(1)
  _ = use External
}
"##;
    let out = run(&[("main.emel", src)]);
    let diagnostics = out.split("== diagnostics\n").nth(1).unwrap_or_default();
    insta::assert_snapshot!(diagnostics);
}

/// Handlers with type parameters (`[effect.handler]`): the type parameters are in scope in the
/// fields, the effects after `:`, init, the operation bodies and the inner handlers, and type
/// arguments can be written on an item of `with`, of a layer and on the right of `by`
/// (`[effect.with]`, `[effect.layer]`, `[effect.label]`). A type parameter is not in scope outside
/// its handler.
#[test]
fn generic_handlers() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r##"effect Store[A] {
  fn get() -> A
  handler Open(path: String): Store[A]
}

effect Hits of Store[Int]

handler Memory[S: Eq](value: S): Store[S] {
  init(value: S) { Self(value:) }
  fn get() {
    x: S = self.value
    x
  }
  handler Open(path: String): Store[S] {
    fn get() {
      y: S = self.path
      y
    }
  }
}

layer Both {
  Memory[Int](value: 0)
}

fn main() {
  with m = Memory[Int](value: 0), Hits by Memory[Int](value: 1) { m.get() }
}

fn outside(x: S) -> () { () }
"##,
    )]));
}

/// `External` names the External of the module where it is written, and `M.External` that of
/// M. A definition or an import named `External` shadows it (W2102), and `M.External` then names
/// that definition of M (`[effect.external]`).
#[test]
fn external_effect_names() {
    insta::assert_snapshot!(run(&[
        ("log.emel", "pub fn helper() uses { External } { () }\n",),
        ("shadow.emel", "pub effect External {\n  fn op() -> ()\n}\n",),
        (
            "main.emel",
            "import Log\nimport Shadow\n\nfn own() uses { External } { () }\nfn other(f: fn() -> () uses { Log.External }) uses { Log.External } { f() }\nfn defined() uses { Shadow.External } { () }\n",
        ),
        (
            "mine.emel",
            "type External(x: Int)\n\nfn f(e: External) -> Int { e.x }\n",
        ),
    ]));
}

/// The name of a handler does not stand for its value (`[effect.handler]`). Inside its own init,
/// a constructor or a record update with the name is E4014; a constructor pattern that names a
/// handler is E4015, wherever it is written. `Self` is not reported. An inner handler, whose name
/// is in no scope, is reported with the same codes instead of an undefined name (E2101), and so is
/// a pattern of a handler without parentheses that has no constructor (E4015, in place of E2106).
#[test]
fn handler_value_by_name() {
    let src = r##"effect Counts {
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
    b = Counter(n: 2, ..a)
    c = Self(n: 3, m: 4)
    Counter(n:, m:) = b
    f = || Counter(n: 5, m: 6)
    c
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

handler Started: Counts {
  init { Started }

  fn get() {
    self match {
      Started -> 0
    }
  }
}

handler Empty(): Counts {
  init { Empty() }

  fn get() {
    self match {
      Empty() -> 0
    }
  }
}

handler Fs: Files {
  handler Open(p: String): Reader {
    init(path: String) {
      a = Open(p: path)
      Open(p: "b", ..a)
    }

    fn read() {
      self match {
        Open(p:) -> p
      }
    }
  }
}
"##;
    let out = run(&[("main.emel", src)]);
    let diagnostics = out.split("== diagnostics\n").nth(1).unwrap_or_default();
    insta::assert_snapshot!(diagnostics);
}

/// `[effect.layer]`: layer parameters are in scope in the layer's item arguments and `c.M(...)`
/// receivers; duplicate parameters are E2109; trailing `..` in layer arguments is E2111; label
/// handler members (`L.M(...)`) are rejected in a layer.
#[test]
fn layer_parameters_and_member_items() {
    let ok = run(&[(
        "main.emel",
        r##"effect ReadFile {
  fn read() -> String
}

effect Files {
  handler Open(path: String): ReadFile
  handler Scratch(): ReadFile
}

handler MemFiles: Files {
  handler Open(path: String): ReadFile {
    init(path: String) { Self(path:) }
    fn read() { self.path }
  }
  handler Scratch(): ReadFile {
    init { Self }
    fn read() { "" }
  }
}

layer AppFiles(conf: String, fs: use Files) {
  MemFiles
  Files.Open(path: conf)
  fs.Scratch()
}
"##,
    )]);
    assert!(
        !ok.contains("== diagnostics"),
        "expected no diagnostics, got:\n{ok}"
    );
    assert!(ok.contains("Main.Files.Open(..)"));
    assert!(ok.contains("fs#4.Scratch(..)"));

    let errs = run(&[(
        "main.emel",
        r##"effect ReadFile {
  fn read() -> String
}

effect Files {
  handler Open(path: String): ReadFile
}

effect AuditFiles of Files

layer Dup(x: String, x: Int) {
  Files.Open(path: x)
}

layer LabelMember(p: String) {
  AuditFiles.Open(path: p)
}

fn main() {
  u = "a"
  with LabelMember(p: u, ..u) { () }
}
"##,
    )]);
    let diags = errs.split("== diagnostics\n").nth(1).unwrap_or_default();
    assert!(
        diags.contains("`x` is bound twice"),
        "missing E2109:\n{diags}"
    );
    assert!(
        diags.contains("expected handler or layer, found effect `AuditFiles`"),
        "missing label member error:\n{diags}"
    );
    assert!(
        diags.contains("layer `LabelMember` cannot be updated"),
        "missing E2111:\n{diags}"
    );
}

/// Experimental `option-error-operators` (`[error.escape]`, `[fn.loop]`): `e!` and `e?` keep
/// their operand, the `T` of `e?T?` is resolved as an error of a fails clause (a type parameter
/// or another kind of name is E2106), and a call to the name of a loop expression in the operand
/// is E3111. Without the feature, each operator is reported (E1109 in the driver).
#[test]
fn postfix_divert_and_rejoin() {
    insta::assert_snapshot!(run(&[
        (
            "main.emel",
            r#"# experimental: option-error-operators
error Boom
type User(id: Int)

fn f[E](o: Option[Int], g: fn() -> Int fails Boom) {
  a = o!
  b = { o! }?
  c = g()?Boom?
  d = g()?User?
  e = g()?E?
  loop go(i: 0) {
    if i > 3 { Some(i) } else { go(i + 1)? }
  }
}
"#,
        ),
        ("off.emel", "fn h(o: Option[Int]) {\n  { o! }?\n}\n"),
    ]));
}

/// Experimental `ensure` (`[fn.ensure]`): an ensure statement and its rest are an if (the Bool
/// form) or a match with a `_` arm (the pattern form), as the last statement of the block, and
/// several of them nest. The names of the pattern are visible in the guard and in the rest, and
/// hide the same names there; the value and the instead block see the names from before. The rest
/// is in tail position when the block is (`[fn.loop]`).
#[test]
fn ensure_statements() {
    insta::assert_snapshot!(run(&[(
        "main.emel",
        r#"# experimental: ensure
const MAX = 9

fn bool_form(n: Int) -> Int {
  before = n
  ensure n > 0 instead { before }
  after = before
  after
}

fn pattern_form(x: Option[Int]) -> Int {
  ensure Some(x) = x where x > 0 instead {
    y = x
    0
  }
  ensure (a, _) = (x, x) instead { x }
  a + x
}

fn nested(x: Int, y: Int) -> Int {
  ensure x > 0 instead {
    ensure y > 0 instead { 0 }
    y
  }
  ensure MAX = x instead { 1 }
  y
}

fn count(xs: List[Int], n: Int) -> Int {
  loop go(i: 0) {
    ensure i < n instead { i }
    ensure [x, ..] = xs instead { go(i + 1) }
    go(i + x)
  }
}

fn declarations(n: Int) -> Int {
  fn twice(k: Int) -> Int { k * 2 }
  ensure n > 0 instead { twice(n) }
  fn thrice(k: Int) -> Int { twice(k) + k }
  thrice(n)
}
"#,
    )]));
}

/// Names that an ensure statement does not bring into scope (`[fn.ensure]`): those of the pattern
/// in the value and in the instead block, those of the rest in the instead block, and any name of
/// an inner block after that block. A name bound twice in the pattern is E2109, as in every pattern.
#[test]
fn ensure_scope_errors() {
    insta::assert_snapshot!(diagnostics(&[(
        "main.emel",
        r#"# experimental: ensure
fn f(o: Option[(Int, Int)], c: Bool) -> Int {
  ensure Some((a, b)) = pair(a) instead { b }
  ensure c instead { later }
  later = a
  ensure Some((d, d)) = o instead { 0 }
  if c {
    first = 1
    ensure Some((inner, _)) = o instead { () }
    second = 2
  }
  if c {
    third = 3
    ensure c instead { () }
    fourth = 4
  }
  (first, inner, second, third, fourth)
}

fn pair(n: Int) -> Option[(Int, Int)] { Some((n, n)) }
"#,
    )]), @r"
    error src/main.emel@98..99 `a`: undefined value `a` (did you mean `o`?)
    error src/main.emel@111..112 `b`: undefined value `b` (did you mean `o`?)
    error src/main.emel@136..141 `later`: undefined value `later`
    error src/main.emel@174..175 `d`: `d` is bound twice
    error src/main.emel@358..363 `first`: undefined value `first`
    error src/main.emel@365..370 `inner`: undefined value `inner`
    error src/main.emel@372..378 `second`: undefined value `second`
    error src/main.emel@380..385 `third`: undefined value `third`
    error src/main.emel@387..393 `fourth`: undefined value `fourth`
    ");
}

/// A variant qualified by its enum (`[data.enum]`, `[module.resolution]`): `E.V` in an expression
/// and in a pattern, with E unqualified (defined, imported by name, or of the Prelude) or
/// qualified by its module (`Lexer.Token.Word`). It names the same definition as the unqualified
/// variant. Two enums of one module have variants with the same name without E2103.
#[test]
fn variants_qualified_by_enum() {
    insta::assert_snapshot!(run(&[
        (
            "lexer.emel",
            "pub enum Token {\n  Word\n  Space\n}\n\npub enum Kind {\n  Word\n  Number\n}\n",
        ),
        (
            "main.emel",
            r##"import Lexer
import Lexer.{Kind}

enum Shape {
  Circle(radius: Float)
  Empty
}

enum Mark {
  Empty
  Full
}

fn f(s: Shape, k: Kind) -> Int {
  a = Shape.Circle(radius: 1.0)
  b = Mark.Empty
  c = Lexer.Token.Word
  d = Kind.Word
  e = Ordering.Less
  s match {
    Shape.Circle(radius: _) -> 1
    Shape.Empty -> 2
  }
  k match {
    Kind.Word -> 3
    Lexer.Kind.Number -> 4
  }
}
"##,
        ),
    ]));
}

/// On the left of `.`, a module comes first (`[module.resolution]`): an enum is looked up only
/// when no module of that name is in scope, the built-in modules included. When the module has no
/// such definition and the enum has that variant, E2102 carries a help with the form to write.
#[test]
fn module_comes_first_on_the_left_of_dot() {
    insta::assert_snapshot!(run(&[
        ("hir.emel", "pub enum PatKind {\n  Wild\n  Bind\n}\n"),
        ("lexer.emel", "pub enum Token {\n  Word\n  Space\n}\n"),
        ("token.emel", "pub type Space(n: Int)\n"),
        (
            "main.emel",
            r##"import Hir.{PatKind}
import Lexer.{Token}
import Token

fn main() {
  p = PatKind.Wild
  k = Token.Space(n: 1)
  t = Lexer.Token.Word
  w = Token.Word
  o = Option.Some(1)
  ()
}
"##,
        ),
    ]));
}

/// Only variants are scoped under an enum: a lower name after it is E2106, as is an enum on the
/// left of `.` in a type position. `E.V` where E has no variant V is E2102. Variants follow the
/// pub and opaque of their enum (E2104, E2105).
#[test]
fn variants_qualified_by_enum_errors() {
    insta::assert_snapshot!(diagnostics(&[
        (
            "lib.emel",
            "enum Hidden {\n  Hid\n}\n\npub opaque enum Closed {\n  Shut\n}\n",
        ),
        (
            "main.emel",
            r##"import Lib

enum Kind {
  Whitespace
  Newline
}

fn from_text(s: String) -> Kind { Kind.Whitespace }

fn f(x: Kind.Whitespace) -> Int {
  a = Kind.from_text("")
  b = Kind.Tab
  c = Lib.Hidden.Hid
  d = Lib.Closed.Shut
  Kind.Nope match {
    Kind.Missing -> 1
    _ -> 2
  }
}
"##,
        ),
    ]));
}

/// Variants with the same name in two enums of one module (`[module.resolution]`): the unqualified
/// V and `M.V` are E2114 where both are visible, `import M.{V}` imports two definitions (E2103),
/// and `E.V` is never ambiguous. A variant that is not pub does not count outside its module. A
/// variant still collides with another constructor of the module and with a variant of its own
/// enum (E2103).
#[test]
fn variants_with_the_same_name() {
    insta::assert_snapshot!(diagnostics(&[
        (
            "mail.emel",
            "pub enum Email {\n  Plain\n  Html\n}\n\npub enum Attachment {\n  Plain\n  Binary\n}\n\nenum Draft {\n  Html\n}\n\nfn inside() {\n  a = Plain\n  b = Email.Plain\n  c = Html\n}\n",
        ),
        (
            "main.emel",
            r##"import Mail
import Mail.{Email, Plain, Html}

enum Dup {
  Same
  Same
}

type Binary(x: Int)

enum Other {
  Binary
}

fn f() {
  a = Mail.Plain
  b = Email.Plain
  c = Mail.Html
  d = Html
  e = Plain
}
"##,
        ),
    ]));
}
