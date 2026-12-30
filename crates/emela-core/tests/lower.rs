//! Tests for lowering (`emela_core::lower`).

use crate::support;

use emela_core::{EnumDef, Expr, Module, Roots, Type, TypeId, VariantFields, dump};
use support::{lower_files, lower_files_with, try_lower_off, try_lower_with_off};

/// Renders an enum definition as `Name[2] { Ctor(first: A, second: B), Unit }`, with type
/// parameters as `A`, `B`, ….
fn render_enum(m: &Module, def: &EnumDef) -> String {
    let variants: Vec<String> = def
        .variants
        .iter()
        .map(|v| {
            let tys = v.tys.iter().map(|t| render_ty(m, t));
            match &v.fields {
                VariantFields::Unit => v.name.clone(),
                VariantFields::Positional(_) => {
                    format!("{}({})", v.name, tys.collect::<Vec<_>>().join(", "))
                }
                VariantFields::Named(names) => {
                    let fields: Vec<String> = names
                        .iter()
                        .zip(tys)
                        .map(|(n, t)| format!("{n}: {t}"))
                        .collect();
                    format!("{}({})", v.name, fields.join(", "))
                }
            }
        })
        .collect();
    format!("{}[{}] {{ {} }}", def.name, def.params, variants.join(", "))
}

fn render_ty(m: &Module, ty: &TypeId) -> String {
    let list = |ts: &[TypeId]| {
        ts.iter()
            .map(|t| render_ty(m, t))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match m.ty(*ty) {
        Type::Param(i) => char::from(b'A' + *i as u8).to_string(),
        Type::Tuple(ts) => format!("({})", list(ts)),
        Type::List(t) => format!("List[{}]", render_ty(m, t)),
        Type::Enum(id, ts) if ts.is_empty() => m.enums[*id].name.clone(),
        Type::Enum(id, ts) => format!("{}[{}]", m.enums[*id].name, list(ts)),
        other => format!("{other:?}"),
    }
}

fn enum_named<'m>(m: &'m Module, name: &str) -> &'m EnumDef {
    m.enums
        .iter()
        .map(|(_, e)| e)
        .find(|e| e.name == name)
        .unwrap_or_else(|| panic!("no enum `{name}`"))
}

fn fn_names(m: &Module) -> Vec<&str> {
    m.functions.iter().map(|(_, f)| f.name.as_str()).collect()
}

fn enum_names(m: &Module) -> Vec<&str> {
    m.enums.iter().map(|(_, e)| e.name.as_str()).collect()
}

#[test]
fn names_are_qualified_except_in_the_entry() {
    let m = lower_files(&[
        (
            "main.emel",
            "import Shapes\n\nfn main() { helper() }\n\nfn helper() -> List[Int] { Shapes.count() }\n\nfn unused() -> Int { 2 }\n",
        ),
        (
            "shapes.emel",
            "pub enum Shape { Circle(Float), Square(Float) }\n\npub fn count() -> List[Int] { List.range(0, 2) }\n",
        ),
    ]);
    // Only fns reachable from `main` are lowered: not the unused `unused`, nor other core
    // functions. The private `List.range_onto` also gets its module name.
    let mut fns = fn_names(&m);
    fns.sort_unstable();
    assert_eq!(
        fns,
        [
            "List.range",
            "List.range_onto",
            "Shapes.count",
            "helper",
            "main"
        ]
    );

    let enums = enum_names(&m);
    assert!(enums.contains(&"Shapes.Shape"), "{enums:?}");
    // Only one Option, and Bool is not an IR enum.
    assert_eq!(
        enums.iter().filter(|&&e| e == "Option").count(),
        1,
        "{enums:?}"
    );
    assert!(!enums.iter().any(|e| e.ends_with("Bool")), "{enums:?}");
}

/// The roots of a normal build are `main` and the `@export` fns (`[ext.export]`); a `pub` fn is not
/// one (`[target.js.module]`). An exported fn carries its host names.
#[test]
fn entry_exports_main_and_export_fns() {
    let m = lower_files(&[(
        "main.emel",
        "fn main() { 0 }\n\n@export(js, \"api\")\n@export(js, \"default\", \"api\")\npub fn api() -> Int { 1 }\n\npub fn other() -> Int { 2 }\n",
    )]);
    let exported: Vec<&str> = m
        .functions
        .iter()
        .filter(|(_, f)| f.exported)
        .map(|(_, f)| f.name.as_str())
        .collect();
    assert_eq!(exported, ["main", "api"]);
    let (_, api) = m.functions.iter().find(|(_, f)| f.name == "api").unwrap();
    let names: Vec<(Option<&str>, &str)> = api
        .host_exports
        .iter()
        .map(|x| (x.interface.as_deref(), x.name.as_str()))
        .collect();
    assert_eq!(names, [(None, "api"), (Some("default"), "api")]);
}

/// External backends can still select the entry's public functions without host annotations.
#[test]
fn public_roots_remain_available_to_external_backends() {
    let m = try_lower_off(
        &[
            (
                "main.emel",
                "import Other\nfn main() {}\npub fn api() -> Int { helper() }\nfn helper() -> Int { 42 }\nfn unused() {}\n",
            ),
            ("other.emel", "pub fn unrelated() {}\n"),
        ],
        Roots::Public,
    )
    .unwrap();
    let mut names = fn_names(&m);
    names.sort_unstable();
    assert_eq!(names, ["api", "helper", "main"]);
    let exported: Vec<_> = m
        .functions
        .iter()
        .filter(|(_, f)| f.exported)
        .map(|(_, f)| f.name.as_str())
        .collect();
    assert_eq!(exported, ["main", "api"]);
}

#[test]
fn self_tail_calls_come_out_as_loops() {
    // Lowering loopifies for every backend (`[target.tail-call]`).
    let m = lower_files(&[(
        "main.emel",
        "fn main() -> Int { count(10, 0) }\n\nfn count(n: Int, acc: Int) -> Int {\n  if n == 0 { acc } else { count(n - 1, acc + 1) }\n}\n",
    )]);
    let (_, count) = m.functions.iter().find(|(_, f)| f.name == "count").unwrap();
    assert!(matches!(count.body, Expr::Loop { .. }), "{}", dump(&m));
}

/// A local fn becomes a function of the module (lambda lifting). The variables it captures are
/// passed first, and its self tail call comes out as a loop (`[fn.local]`, `[fn.loop]`).
#[test]
fn local_fns_are_lifted() {
    let m = lower_files(&[(
        "main.emel",
        "\
fn main() -> List[Int] {
  dbg(count(10))
  range(1, 4)
}

fn count(limit: Int) -> Int {
  fn go(n: Int, acc: Int) -> Int {
    if n == limit { acc } else { go(n + 1, acc + 1) }
  }
  go(0, 0)
}

fn range(from: Int, to: Int) -> List[Int] {
  fn onto(to: Int, acc: List[Int]) -> List[Int] {
    if to <= from { acc } else { onto(to - 1, [to - 1, ..acc]) }
  }
  f = onto
  f(to, [])
}
",
    )]);
    let (_, go) = m
        .functions
        .iter()
        .find(|(_, f)| f.name == "count$go")
        .unwrap_or_else(|| panic!("{}", dump(&m)));
    assert_eq!(go.params.len(), 3, "{}", dump(&m));
    assert!(matches!(go.body, Expr::Loop { .. }), "{}", dump(&m));
    insta::assert_snapshot!(dump(&m));
}

/// The fn of a default value (Experimental `default-arguments`, `[fn.args]`) and a local fn with the
/// name of the parameter have names of their own, also when the local fn is lifted first. The origin
/// of the default value is under its fn.
#[test]
fn a_default_value_and_a_local_fn_of_the_same_name() {
    let m = lower_files(&[(
        "main.emel",
        "\
# experimental: default-arguments
fn main() { dbg(g() + f(1)) }

fn g() -> Int { f() }

fn f(x: Int = 1) -> Int {
  fn x(n: Int) -> Int { n + 1 }
  x(2)
}
",
    )]);
    let origin = |name: &str| {
        let (_, f) = (m.functions.iter().find(|(_, f)| f.name == name))
            .unwrap_or_else(|| panic!("{name}: {}", dump(&m)));
        f.origin.as_ref().unwrap().path.clone()
    };
    assert_eq!(origin("f$x"), "Main.f.x");
    assert_eq!(origin("f.x$default"), "Main.f.x");
}

/// A loop expression is lowered as a local fn called in place: it becomes a function of the
/// module that takes what it captures first, and its calls to itself come out as a loop
/// (`[fn.loop]`).
#[test]
fn loop_exprs_are_lifted() {
    let m = lower_files(&[(
        "main.emel",
        "\
fn main() -> Int { count(10) }

fn count(limit: Int) -> Int {
  loop go(n: 0, acc: 0) {
    if n == limit { acc } else { go(n + 1, acc + 1) }
  }
}
",
    )]);
    let (_, go) = m
        .functions
        .iter()
        .find(|(_, f)| f.name == "count$go")
        .unwrap_or_else(|| panic!("{}", dump(&m)));
    assert_eq!(go.params.len(), 3, "{}", dump(&m));
    assert!(matches!(go.body, Expr::Loop { .. }), "{}", dump(&m));
    insta::assert_snapshot!(dump(&m));
}

#[test]
fn ctors_carry_field_names_and_types() {
    let m = lower_files(&[(
        "main.emel",
        "\
type Pair[A, B](first: A, second: B)

enum Shape {
  Circle(Float),
  Rect(width: Float, height: Float),
  Empty,
}

type Wrapper(items: List[Option[Shape]], pair: Pair[Int, (Bool, String)])

error NotFound(id: Int)

fn main() { 0 }
",
    )]);
    let rendered: Vec<String> = ["Pair", "Shape", "Wrapper", "NotFound", "Option"]
        .iter()
        .map(|name| render_enum(&m, enum_named(&m, name)))
        .collect();
    assert_eq!(
        rendered,
        [
            "Pair[2] { Pair(first: A, second: B) }",
            "Shape[0] { Circle(Float), Rect(width: Float, height: Float), Empty }",
            "Wrapper[0] { Wrapper(items: List[Option[Shape]], pair: Pair[Int, (Bool, String)]) }",
            "NotFound[0] { NotFound(id: Int) }",
            "Option[1] { Some(A), None }",
        ]
    );
}

#[test]
fn dbg_of_arithmetic() {
    let m = lower_files(&[(
        "main.emel",
        "\
fn main() {
  x = 1 + 2 * 3
  big: Int64 = 0x7FFF_FFFF_FF
  _ = dbg(x)
  dbg(-big)
  greet(name: \"emela\", times: 2)
}

fn greet(times: Int, name: String) -> Bool {
  if times > 0 && String.length(name) != 0 { True } else { False }
}
",
    )]);
    insta::assert_snapshot!(dump(&m));
}

/// With every fn as a root, checks that all core functions lower. Unreachable fns are not lowered
/// in a normal build, so errors in unused core functions are only caught here.
#[test]
fn every_core_function_lowers() {
    let m = match try_lower_off(&[("main.emel", "fn main() { 0 }\n")], Roots::All) {
        Ok(m) => m,
        Err(errors) => panic!("{errors:#?}"),
    };
    let names = fn_names(&m);
    assert!(names.contains(&"List.map"));
    // Handlers and external functions are lowered too (the bundled SystemConsole).
    assert!(names.contains(&"Std.Console.SystemConsole"), "{names:?}");
    assert!(names.contains(&"Std.Console.console_log"));
}

/// Everything of the bundled modules that do not need the scheduler, by
/// [`emela_core::may_need_scheduler`], lowers without it.
#[test]
fn std_that_does_not_wait_lowers_without_the_scheduler() {
    let mut modules = emela_core::core_sources().to_vec();
    modules.retain(|(name, text)| {
        !emela_core::may_need_scheduler(name, text)
            && (!name.starts_with("Rootstock.") || *name == "Rootstock.Repr")
    });
    // Without the modules that import one that is left out.
    loop {
        let names: Vec<&str> = modules.iter().map(|(name, _)| *name).collect();
        let before = modules.len();
        modules.retain(|(_, text)| {
            let (_, imports) = support::parse_core(text);
            imports
                .iter()
                .all(|i| names.contains(&i.path.to_string().as_str()))
        });
        if modules.len() == before {
            break;
        }
    }
    let names: Vec<&str> = modules.iter().map(|(name, _)| *name).collect();
    for name in ["List", "Std.Console", "Std.Json", "Std.Map", "Std.State"] {
        assert!(names.contains(&name), "{name} is not in {names:?}");
    }
    let files = [("main.emel", "fn main() { 0 }\n")];
    let bundled = emela_core::bundled_files();
    if let Err(errors) = try_lower_with_off(&files, Roots::All, &modules, bundled) {
        panic!("{errors:#?}");
    }
}

/// `Cause.raise` calls the scheduler, also in a program that imports nothing else that needs it.
#[test]
fn raising_a_cause_reads_the_scheduler() {
    let main = "\
import Std.Cause
import Std.Cause.{Cause}

fn again(c: Cause[{}]) -> Int { Cause.raise(c) }

fn main() {
  dbg(List.length([again]))
}
";
    let m = dump(&lower_files(&[("main.emel", main)]));
    assert!(m.contains("Rootstock.Scheduler.renew"), "{m}");
}

/// `for` is lowered to definitions of `Std.Generator`, which a program need not import.
#[test]
fn for_needs_no_import() {
    let lower = |first: &str| {
        let main = "fn main() {\n  for x <- |out| { out.yield(1) } { dbg(x) }\n}\n";
        dump(&lower_files(&[("main.emel", &format!("{first}\n{main}"))]))
    };
    assert_eq!(lower("# No import"), lower("import Std.Generator"));
}

#[test]
fn match_and_binding_patterns() {
    let m = lower_files(&[(
        "main.emel",
        "\
enum Shape {
  Circle(Float)
  Rect(width: Float, height: Float)
  Empty
}

type Pair[A, B](first: A, second: B)

fn main() {
  dbg(area(Rect(height: 2.0, width: 3.0)))
  dbg(describe([1, 2, 3]))
  (a, b) = (1, \"x\")
  Pair(second:, ..) = Pair(first: a, second: b)
  dbg(second)
}

fn area(s: Shape) -> Float {
  s match {
    Circle(r) -> r * r * 3.0
    Rect(width: w, ..) where w > 10.0 -> 0.0
    Rect(width: w, height: h) -> w * h
    Empty -> 0.0
  }
}

fn describe(xs: List[Int]) -> String {
  xs match {
    [] -> \"empty\"
    [1, ..] -> \"one first\"
    [_, ..rest] -> if rest == [] { \"single\" } else { \"many\" }
  }
}
",
    )]);
    insta::assert_snapshot!(dump(&m));
}

/// A pattern's `-` and number are one literal value (spec 6.5); Int64 and Float keep their sign.
#[test]
fn negative_number_patterns() {
    let m = lower_files(&[(
        "main.emel",
        "\
fn main() {
  dbg(int(-1))
  dbg(long(-5))
  dbg(float(-0.0))
}

fn int(n: Int) -> Int {
  n match {
    -2147483648 -> 0
    -0x10 -> 1
    _ -> 2
  }
}

fn long(n: Int64) -> Int {
  n match {
    -9223372036854775808 -> 0
    _ -> 1
  }
}

fn float(x: Float) -> Int {
  x match {
    -0.0 -> 0
    -1.5 -> 1
    _ -> 2
  }
}
",
    )]);
    insta::assert_snapshot!(dump(&m));
}

#[test]
fn lambdas_and_wrapped_functions() {
    let m = lower_files(&[(
        "main.emel",
        "\
fn main() {
  k = 10
  add_k = |x| x + k
  dbg(add_k(1))
  dbg(List.map([1, 2], Some))
  dbg(List.map([\"a\", \"bc\"], String.length))
  dbg(apply(f: add_k, x: 2))
}

fn apply(x: Int, f: fn(Int) -> Int) -> Int {
  f(x)
}
",
    )]);
    let out = dump(&m);
    // Core functions are long, so only look at the entry module's functions.
    let mine: Vec<&str> = out
        .split("\n\n")
        .filter(|f| f.contains("fn main(") || f.contains("fn apply("))
        .collect();
    insta::assert_snapshot!(mine.join("\n\n"));
}

#[test]
fn fields_updates_and_interpolation() {
    let m = lower_files(&[(
        "main.emel",
        "\
type User(id: Int, name: String, tags: List[String])

type Pair[A, B](first: A, second: B)
  derive Show

fn main() {
  u = User(id: 1, name: \"a\", tags: [])
  renamed = User(tags: [\"x\"], name: String.append(u.name, \"!\"), ..u)
  p = Pair(first: 1, second: True)
  q = Pair(first: \"s\", ..p)
  \"#{renamed.name} has #{renamed.tags} and #{q}, id #{u.id}\"
}
",
    )]);
    let out = dump(&m);
    let main = out.split("\n\n").find(|f| f.contains("fn main(")).unwrap();
    insta::assert_snapshot!(main);
}

#[test]
fn asserts_and_consts() {
    let m = lower_files(&[(
        "main.emel",
        "\
const LIMIT: Int = 3
const ORIGIN: (Int, Int) = (0, 0)
const EMPTY = []

fn main() {
  assert LIMIT == 3
  assert classify(2) != \"big\"
  assert ORIGIN == (0, 0)
  assert List.length(EMPTY) == 0
  assert same(1, 1)
  assert is_small(LIMIT)
}

fn classify(n: Int) -> String {
  n match {
    LIMIT -> \"limit\"
    0 -> \"zero\"
    m where m > 100 -> \"big\"
    _ -> \"other\"
  }
}

fn same[A: Eq](a: A, b: A) -> Bool {
  assert a == b
  True
}

fn is_small(n: Int) -> Bool {
  n < LIMIT + 1
}
",
    )]);
    let out = dump(&m);
    let mine: Vec<&str> = out
        .split("\n\n")
        .filter(|f| {
            ["main(", "classify(", "same(", "LIMIT(", "ORIGIN(", "EMPTY("]
                .iter()
                .any(|name| f.contains(&format!("fn {name}")))
        })
        .collect();
    insta::assert_snapshot!(mine.join("\n\n"));
}

/// fail and escape (spec 7.2, 7.3). Fallible calls get `?`, and errors become `error enum`.
#[test]
fn fail_and_escape() {
    let m = lower_files(&[(
        "main.emel",
        "\
error NotFound(id: Int)
error Unauthorized

fn find(id: Int) -> Int fails NotFound | Unauthorized {
  if id > 0 { id } else if id == 0 { fail NotFound(id:) } else { fail Unauthorized }
}

fn main() {
  a = find(1) escape {
    NotFound(id:) where id > 5 -> id
    Unauthorized -> fail NotFound(id: 0)
  }
  b = Some(1) |> Option.or_fail(Unauthorized)
  c = pure(a) + b
  dbg(c)
}

fn pure(n: Int) -> Int {
  n + 1
}
",
    )]);
    let out = dump(&m);
    let mine: Vec<&str> = out
        .split("\n\n")
        .filter(|f| {
            [
                "fn main(",
                "fn find(",
                "fn pure(",
                "fn Option.or_fail(",
                "error enum",
            ]
            .iter()
            .any(|k| f.contains(k))
        })
        .collect();
    insta::assert_snapshot!(mine.join("\n\n"));
}

/// Experimental `option-error-operators` (`[error.escape]`): `e!` lowers to the match and `fail`
/// it stands for (on an Option and a Result), and `e?` and `e?T?` to the escape: `?T?`
/// catches the error by its constructor and builds `Err` from its fields.
#[test]
fn postfix_divert_and_rejoin() {
    let m = lower_files(&[(
        "main.emel",
        "\
# experimental: option-error-operators
error Late(after: Int)

fn late(n: Int) -> Int fails Late {
  if n > 1 { fail Late(after: n) } else { n }
}

fn divert(o: Option[Int], r: Result[Int, Late]) -> Int fails Option.Missing | Late {
  o! + r!
}

fn rejoin(o: Option[Int]) -> (Option[Int], Result[Int, Late]) {
  ({ o! }?, late(2)?Late?)
}

fn main() {
  dbg(rejoin(Some(1)))
  dbg(divert(Some(1), Ok(2)) escape { _ -> 0 })
}
",
    )]);
    let out = dump(&m);
    let mine: Vec<&str> = out
        .split("\n\n")
        .filter(|f| f.contains("fn divert(") || f.contains("fn rejoin("))
        .collect();
    insta::assert_snapshot!(mine.join("\n\n"));
}

/// An escape arm `_` lowers to an arm with the pattern `_`, after the arms above it
/// (`[error.escape]`). The core verifier accepts it.
#[test]
fn escape_wildcard_arm() {
    let m = lower_files(&[(
        "main.emel",
        "\
error NotFound(id: Int)
error Unauthorized

fn find(id: Int) -> Int fails NotFound | Unauthorized {
  if id > 0 { id } else if id == 0 { fail NotFound(id:) } else { fail Unauthorized }
}

fn main() {
  a = find(1) escape {
    NotFound(id: 3) -> 3
    _ -> 0
  }
  dbg(a)
}
",
    )]);
    let out = dump(&m);
    let main = out.split("\n\n").find(|f| f.contains("fn main(")).unwrap();
    insta::assert_snapshot!(main);
}

/// use, with, handlers, and operations on capability values (spec 8.2 to 8.4). Functions and
/// lambdas with a non-empty R take the evidence table as their last argument, and `with` extends
/// the table. The Clock in the same `with` satisfies Stamp's dependency.
#[test]
fn effects_and_handlers() {
    let m = lower_files(&[(
        "main.emel",
        "\
error Late

effect Clock {
  fn now() -> Int
}

effect Stamp {
  fn stamp(s: String) -> String fails Late
}

handler Fixed: Clock {
  fn now() { 42 }
}

handler ClockStamp: Stamp {
  fn stamp(s) {
    clock <- Clock
    t = clock.now()
    if t > 100 { fail Late }
    \"#{s}@#{t}\"
  }
}

fn stamped(s: String) {
  stamp <- Stamp
  stamp.stamp(s)
}

fn apply(f: fn() -> Int) -> Int {
  f()
}

fn main() {
  with Fixed, ClockStamp {
    with clock = Clock {
      dbg(stamped(\"a\") escape { Late -> \"late\" })
      clock2 <- Clock
      dbg(apply(|| clock.now() + clock2.now()))
      dbg(List.map([1], |x| x + clock2.now()))
      f = clock.now
      dbg(f())
    }
  }
}
",
    )]);
    let out = dump(&m);
    let mine: Vec<&str> = out
        .split("\n\n")
        .filter(|f| {
            [
                "fn main(",
                "fn stamped(",
                "fn apply(",
                "fn Fixed(",
                "fn ClockStamp(",
                "effect ",
            ]
            .iter()
            .any(|k| f.contains(k))
        })
        .collect();
    insta::assert_snapshot!(mine.join("\n\n"));
}

/// Stateful handlers and layers (spec 8.4, 8.5, 14.2). A stateful handler becomes three functions:
/// init (`$init`), one that builds the handler value (taking the state as its first argument), and
/// release (`$release`). `with` expands the layer and orders it by dependency (Env, Pool), binding
/// init values without release and handler values with release. AppLive's Pool is overridden by
/// the later Spare, so it is not initialized.
#[test]
fn stateful_handlers_and_layers() {
    let m = lower_files(&[(
        "main.emel",
        "\
error Down

effect Config {
  fn url() -> String
}

effect Users {
  fn find(id: Int) -> String
}

handler Env: Config {
  fn url() { \"db\" }
}

handler Pool(url: String, n: Int): Users {
  init {
    config <- Config
    u = config.url()
    if u == \"\" { fail Down }
    Self(url: u, n: 1)
  }
  release { dbg(self.url) }
  fn find(id) { self.url }
}

handler Spare: Users {
  init { Self }
  fn find(id) { \"spare\" }
}

layer AppLive {
  Pool()
  Env
}

fn main() {
  users <- Users
  dbg(with AppLive() { users.find(1) } escape { Down -> \"down\" })
  with AppLive(), Spare() { dbg(users.find(2)) }
}
",
    )]);
    let out = dump(&m);
    let mine: Vec<&str> = out
        .split("\n\n")
        .filter(|f| {
            ["fn main(", "Pool", "Spare", "fn Env("]
                .iter()
                .any(|k| f.contains(k))
        })
        .collect();
    insta::assert_snapshot!(mine.join("\n\n"));
}

/// A handler of several effects (`[effect.handler]`, `[effect.with]`, `[effect.use]`). The
/// function that returns its value returns the tuple of its handlers, in the order of the
/// effects' definitions, whose operations share the state. A `with` runs its init once, binds the
/// tuple with its release, and takes each handler from it. A name bound to it is the tuple, and
/// passing it as fewer effects keeps only their handlers.
#[test]
fn handlers_of_several_effects() {
    let m = lower_files(&[(
        "main.emel",
        "\
effect Query {
  fn query(sql: String) -> Int
}

effect Execute {
  fn execute(sql: String) -> ()
}

handler Tx(conn: Int): Execute + Query {
  init { Self(conn: 1) }
  release { dbg(self.conn) }
  fn query(sql) { self.conn }
  fn execute(sql) { () }
}

fn read_only(q: use Query) -> Int { q.query(\"a\") }

fn main() {
  query <- Query
  dbg(with Tx() { query.query(\"b\") })
  dbg(with tx = Tx() { read_only(tx) + tx.query(\"c\") })
}
",
    )]);
    let out = dump(&m);
    let mine: Vec<&str> = out
        .split("\n\n")
        .filter(|f| {
            ["fn main(", "Tx", "fn read_only("]
                .iter()
                .any(|k| f.contains(k))
        })
        .collect();
    insta::assert_snapshot!(mine.join("\n\n"));
}

/// The arguments of handler init (`[effect.handler]`, `[dyn.with]`). init takes its parameters
/// before the table. A `with` binds the arguments first, in the order the items are written and
/// without release, then runs the inits in the order of the dependencies. The arguments of a
/// handler a later item overrides are not bound. An argument written in a layer becomes a const
/// (`AppLive$arg0`), called where the layer is expanded.
#[test]
fn handler_init_arguments() {
    let m = lower_files(&[(
        "main.emel",
        "\
effect Config {
  fn url() -> String
}

effect Users {
  fn find(id: Int) -> String
}

handler Env(url: String): Config {
  init(url: String) { Self(url:) }
  fn url() { self.url }
}

handler Pool(url: String): Users {
  init(n: Int) {
    config <- Config
    Self(url: config.url())
  }
  fn find(id) { self.url }
}

handler Spare: Users {
  fn find(id) { \"spare\" }
}

fn port() -> Int { 5432 }

layer AppLive {
  Env(url: \"db\")
}

fn main() {
  users <- Users
  with Pool(n: port()), Env(url: \"a\") { dbg(users.find(1)) }
  with AppLive(), Pool(n: 2) { dbg(users.find(2)) }
  with Pool(n: port()), Spare { dbg(users.find(3)) }
}
",
    )]);
    let out = dump(&m);
    let mine: Vec<&str> = out
        .split("\n\n")
        .filter(|f| {
            ["fn main(", "Pool$init", "Env$init", "AppLive"]
                .iter()
                .any(|k| f.contains(k))
        })
        .collect();
    insta::assert_snapshot!(mine.join("\n\n"));
}

/// The built-in handler State (`[effect.state]`) and effects with type arguments (`[effect.decl]`).
/// An item creates a cell and a handler value that reads and writes it, and provides it under the
/// key `State[S]`. A generic fn body looks it up by its own type parameter's key
/// (`State[$modify.0]`), and the caller adds the handler for the instantiated key (`State[Int]`)
/// under that key.
#[test]
fn state_handler_and_effect_type_args() {
    let m = lower_files(&[(
        "main.emel",
        "\
import Std.State.{State}\n\nfn modify[S](f: fn(S) -> S fails {} uses {}) -> S uses { State[S] } {
  state <- State[S]\n  state.update(f)
  state.get()
}

fn main() {
  with State(\"\"), n = State(1), State(2) {
    state <- State[String]\n    state.set(\"x\")
    n.set(modify(|n| n + 1))
  }
}
",
    )]);
    let out = dump(&m);
    let mine: Vec<&str> = out
        .split("\n\n")
        .filter(|f| {
            f.starts_with("effect ") || ["fn main(", "fn modify("].iter().any(|k| f.contains(k))
        })
        .collect();
    insta::assert_snapshot!(mine.join("\n\n"));
}

/// The proposal `exhaustion`: a with names what its items make, by the item or else by the effect,
/// for the notes of an exhaustion, and begins and ends for the runtime, whatever its items make.
#[test]
fn exhaustion_names_the_items_of_a_with() {
    let src = "\
import Std.Queue.{Queue, QueueClosed}
import Std.Task.{Task, Tasks}

fn main() -> Int uses { Async } {
  with d = Queue[Int](capacity: 1), Queue[Int](1), group = Tasks() {
    group.start(|| d.take() escape { QueueClosed -> panic(\"closed\") }).join()
  }
}
";
    let m = lower_files(&[("main.emel", src)]);
    let count = |m: &Module, call: &str| {
        let text = dump(m);
        let calls = text.lines().filter(|l| !l.contains("fn Rootstock"));
        calls.filter(|l| l.contains(call)).count()
    };
    assert_eq!(count(&m, "Scheduler.owner(\"d\", false)"), 1);
    assert_eq!(count(&m, "Scheduler.owner(\"Queue[Int]\", false)"), 1);
    assert_eq!(count(&m, "Scheduler.with_begin()"), 1);
    assert_eq!(count(&m, "Scheduler.with_end("), 1);

    // What a public function of std makes is named after the function, its group included.
    let std = lower_files(&[(
        "main.emel",
        "\
import Std.Task.{Task}

fn main() -> Int uses { Async } { Task.race([|| 1]) }
",
    )]);
    // The group of the function has its name, and so has its queue.
    let name = "Scheduler.Name.Name(text: \"Task.race\", std: true)";
    assert_eq!(count(&std, name), 1);
    assert_eq!(count(&std, "Scheduler.owner(\"Task.race\", true)"), 1);
}

/// Concurrency (spec chapter 11). An item `Tasks` runs the rest of the with in a run-time
/// scope and binds the handler of the group (start), and start wraps the task function.
/// `with d = Queue(capacity: 1)` makes the Queue and binds a handler value over it (`[task.queue]`). A
/// task runs with the table at the with plus the starting capability value as Tasks
/// (`[task.group]`). attempt wraps a function with an R into one that calls it with the current
/// table.
#[test]
fn task_group_start_and_attempt() {
    let m = lower_files(&[(
        "main.emel",
        "\
import Std.Queue.{Queue, QueueClosed}
import Std.Task.{Task, Tasks}
import Std.Exit.{Exit}

effect Log { fn info(msg: String) -> () }

fn main() -> Int uses { Log, Async } {
  with d = Queue(capacity: 1) {
    with s = Tasks() {
      log <- Log
      a = s.start(|| log.info(\"a\"))
      b = s.start(|| 2)
      d.try_offer(1)
      a.join()
      e = Exit.attempt(|| log.info(\"e\"))
      b.join() + d.take() escape { QueueClosed -> panic(\"closed\") }
    }
  }
}
",
    )]);
    let out = dump(&m);
    let mine: Vec<&str> = out
        .split("\n\n")
        .filter(|f| f.starts_with("effect ") || ["fn main("].iter().any(|k| f.contains(k)))
        .collect();
    insta::assert_snapshot!(mine.join("\n\n"));
}

/// An item `Task.Background` runs the rest of the with in a run-time scope in background mode
/// (`[task.background]`). Its start runs the task inside attempt and passes a `Failure` to
/// `on_failure`, with the table of the tasks; it returns `()`.
#[test]
fn task_background_item() {
    let m = lower_files(&[(
        "main.emel",
        "\
import Std.Task.{Task}
import Std.Cause.{Cause}

effect Log { fn info(msg: String) -> () }

error Oops

fn main() -> () uses { Log, Async } {
  log <- Log
  with bg = Task.Background(on_failure: |c| log.info(Cause.to_string(c))) {
    bg.start(|| log.info(\"a\"))
    bg.start(|| fail Oops)
    ()
  }
}
",
    )]);
    let out = dump(&m);
    let mine: Vec<&str> = out
        .split("\n\n")
        .filter(|f| f.contains("fn main("))
        .collect();
    insta::assert_snapshot!(mine.join("\n\n"));
}

/// The built-in handlers Semaphore and Queue (`[task.semaphore]`, `[task.queue]`): an item makes
/// the runtime object and binds a handler value over it. The handler member `Permits` waits for
/// the permits and pairs a `Permit` with the function that gives them back; `TryPermits` takes
/// them first or fails with `NoPermits`. `offer` and `take` turn a closed queue into the failure
/// `QueueClosed`.
#[test]
fn semaphore_and_queue() {
    let m = lower_files(&[(
        "main.emel",
        "\
import Std.Task.{Task}
import Std.Semaphore.{Semaphore}
import Std.Queue.{Queue, QueueClosed}

effect Log { fn info(msg: String) -> () }

fn limited(s: use Semaphore) -> Int uses { Log, Async } {
  with p = s.Permits(n: 2) {
    log <- Log
    log.info(\"in\")
    p.count()
  }
}

fn tried(s: use Semaphore) -> Option[Int] {
  Semaphore.try_with_permits(s, 1, || s.available())
}

fn passed(q: use Queue[String]) -> String fails QueueClosed uses { Async } {
  q.offer(\"x\")
  q.take()
}

fn main() -> Int fails QueueClosed uses { Log, Async } {
  with s = Semaphore(permits: 2) {
    with q = Queue(capacity: 1) {
      passed(q)
      tried(s)
      limited(s)
    }
  }
}
",
    )]);
    let out = dump(&m);
    let mine: Vec<&str> = out
        .split("\n\n")
        .filter(|f| {
            ["fn limited", "fn tried", "fn passed", "fn main("]
                .iter()
                .any(|k| f.contains(k))
        })
        .collect();
    insta::assert_snapshot!(mine.join("\n\n"));
}

/// External functions (spec chapter 12). A module that names a file is rewritten to a path next to
/// the source.
#[test]
fn external_functions() {
    let m = lower_files(&[(
        "main.emel",
        "\
effect Host {
  fn get() -> String
}

@external(js, \"./ffi.mjs\", \"get\")
@external(wasm, \"env\", \"get\")
fn host_get() -> String

handler JsHost: Host {
  fn get() { host_get() }
}

fn main() {
  host <- Host
  with JsHost { dbg(host.get()) }
}
",
    )]);
    let out = dump(&m);
    let ext: Vec<&str> = out
        .split("\n\n")
        .filter(|f| f.contains("external fn host_get"))
        .collect();
    assert_eq!(ext.len(), 1, "{out}");
    // Test sources have no path, so the file specifier is left as is.
    assert_eq!(
        ext[0].trim(),
        "external fn host_get() -> String = js[\"./ffi.mjs\", \"get\"] wasm[\"env\", \"get\"]"
    );
}

/// A test core module `HostTest` with an external function pointing to a bundled JS file.
const HOST_TEST: &str = "\
@external(js, \"./host/../host_test.mjs\", \"now\")
@external(wasm, \"env\", \"now\")
pub pure fn now() -> Int

@external(js, \"./missing.mjs\", \"gone\")
pub pure fn gone() -> Int
";

/// Bundled JS files. `host_test.mjs` imports `helper.mjs` relatively.
const HOST_TEST_JS: &[(&str, &str)] = &[
    (
        "core/host_test.mjs",
        "import { base } from \"./helper.mjs\";\nexport const now = () => base;\n",
    ),
    ("core/helper.mjs", "export const base = 42;\n"),
];

/// Lowers with `HostTest` added to the bundled core.
fn lower_with_host_test(main: &str) -> Result<Module, Vec<String>> {
    let mut core = emela_core::core_sources().to_vec();
    core.push(("HostTest", HOST_TEST));
    try_lower_with_off(&[("main.emel", main)], Roots::Exported, &core, HOST_TEST_JS)
}

/// A bundled core external function's file specifier points to the bundled file, by its path
/// relative to `lib/`. Once used, all bundled files go into `bundled_files` (for relative imports).
#[test]
fn core_external_points_to_bundled_file() {
    let m = lower_with_host_test("fn main() { dbg(HostTest.now()) }\n")
        .unwrap_or_else(|e| panic!("{e:?}"));
    let out = dump(&m);
    let ext: Vec<&str> = out
        .split("\n\n")
        .filter(|f| f.contains("external fn HostTest.now"))
        .collect();
    assert_eq!(ext.len(), 1, "{out}");
    assert_eq!(
        ext[0].trim(),
        "external fn HostTest.now() -> Int = js[bundled \"core/host_test.mjs\", \"now\"] wasm[\"env\", \"now\"]"
    );
    let files: Vec<(&str, &str)> = m
        .bundled_files
        .iter()
        .map(|f| (f.path.as_str(), f.contents.as_str()))
        .collect();
    assert_eq!(files, HOST_TEST_JS);
}

/// If no external function pointing to a bundled file is used, no bundled file is written.
#[test]
fn unused_bundled_files_are_not_output() {
    let m = lower_with_host_test("fn main() { dbg(1) }\n").unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(m.bundled_files, []);
}

/// A specifier not among the bundled files is an error in the bundled sources.
#[test]
fn missing_core_js_file_is_an_error() {
    let errors = lower_with_host_test("fn main() { dbg(HostTest.gone()) }\n").unwrap_err();
    assert_eq!(errors, ["HostTest: `gone` missing core file ./missing.mjs"]);
}

/// suspend (spec 8.1, 8.4, 12.2, 16.5). Suspending functions, lambdas and calls are marked. A
/// function with a polymorphic R (`List.map`) gets a suspending copy (`List.map$suspend…`) where a
/// suspending function is passed. Async left in main's R needs no evidence table (the runtime
/// provides it).
#[test]
fn suspend_marks_and_copies() {
    let m = lower_files(&[(
        "main.emel",
        "\
effect Clock {
  suspend fn sleep(ms: Int) -> Int
  fn now() -> Int
}

@external(js, \"setTimeout\")
suspend fn after(ms: Int) -> Int

@external(js, \"./ffi.mjs\", \"fetchText\")
suspend fn fetch_text(url: String) -> String

handler SystemClock: Clock {
  fn sleep(ms) { after(ms) }
  fn now() { 0 }
}

handler InstantClock: Clock {
  fn sleep(ms) { 0 }
  fn now() { 0 }
}

handler FetchingClock: Clock {
  fn sleep(ms) { String.length(fetch_text(\"x\")) }
  fn now() { 0 }
}

fn naps(xs: List[Int]) -> List[Int] uses { Clock } {
  with clock = Clock {
    List.map(xs, |ms| clock.sleep(ms) + clock.now())
  }
}

fn main() {
  with SystemClock { dbg(naps([1, 2])) }
  clock <- Clock
  with InstantClock { dbg(clock.sleep(1)) }
  with FetchingClock { dbg(clock.sleep(1)) }
  dbg(List.map([1], |x| x))
}
",
    )]);
    let out = dump(&m);
    let mine: Vec<&str> = out
        .split("\n\n")
        .filter(|f| {
            [
                "fn main(",
                "fn naps(",
                "fn SystemClock(",
                "fn InstantClock(",
                "fn FetchingClock(",
                "fn fetch_text(",
                "fn List.map",
                "effect ",
            ]
            .iter()
            .any(|k| f.contains(k))
        })
        .collect();
    insta::assert_snapshot!(mine.join("\n\n"));
}

/// An fn-operation implementation may suspend depending on the calls in its body (E4303, spec 8.1).
/// Even with a Clock that has a suspend fn in the body's R, it is not a generator if it only calls
/// the fn operation `now`, and the `now` call is not marked as suspending. If the body's R is
/// Immediate, calling sleep inside a `with` of PureClock, which does not wait, does not make
/// it a generator either (the call itself is marked as suspending).
#[test]
fn fn_op_calling_fn_ops_is_not_a_generator() {
    let m = lower_files(&[(
        "main.emel",
        "\
effect Clock {
  suspend fn sleep(ms: Int) -> Int
  fn now() -> Int
}

@external(js, \"setTimeout\")
suspend fn after(ms: Int) -> Int

handler SystemClock: Clock {
  fn sleep(ms) { after(ms) }
  fn now() { 42 }
}

handler InstantClock: Clock {
  fn sleep(ms) { 0 }
  fn now() {
    clock <- Clock
    clock.now() + 1
  }
}

handler CapturedClock: Clock {
  fn sleep(ms) { 0 }
  fn now() {
    clock <- Clock
    clock.now()
  }
}

handler PureClock: Clock {
  fn sleep(ms) { 0 }
  fn now() { 0 }
}

handler LocalSleep: Clock {
  fn sleep(ms) { 0 }
  fn now() {
    clock <- Clock
    with PureClock { clock.sleep(1) }
  }
}

fn main() {
  with SystemClock {
    clock <- Clock
    with InstantClock { dbg(clock.now()) }
    with CapturedClock { dbg(clock.now()) }
    with LocalSleep { dbg(clock.now()) }
  }
}
",
    )]);
    let out = dump(&m);
    let mine: Vec<&str> = out
        .split("\n\n")
        .filter(|f| {
            ["fn InstantClock(", "fn CapturedClock(", "fn LocalSleep("]
                .iter()
                .any(|k| f.contains(k))
        })
        .collect();
    insta::assert_snapshot!(mine.join("\n\n"));
}

/// An init or a release suspends only if its R is not Immediate and it contains a call that may
/// suspend, or a `with` that opens a handler with such a part (`[effect.decl]`): `clock.now()` does
/// not. So an fn operation that opens a handler whose parts do not is not a generator either.
#[test]
fn init_and_release_suspend_only_when_they_wait() {
    let m = lower_files(&[(
        "main.emel",
        "\
effect Clock {
  suspend fn sleep(ms: Int) -> ()
  fn now() -> Int
}

effect Get {
  fn get() -> Int
}

effect Run {
  fn run() -> Int
}

handler PureClock: Clock {
  fn sleep(ms) { () }
  fn now() { 0 }
}

handler Reads(x: Int): Get {
  init {
    clock <- Clock
    Self(x: clock.now())
  }
  release {
    clock <- Clock
    _ = clock.now()
    ()
  }
  fn get() { self.x }
}

handler Holds(clock: use Clock): Get {
  init(clock: use Clock) {
    _ = clock.now()
    Self(clock:)
  }
  release {
    _ = self.clock.now()
    ()
  }
  fn get() { 0 }
}

handler Sleeps(x: Int): Get {
  init {
    clock <- Clock
    clock.sleep(1)
    Self(x: 0)
  }
  release {
    clock <- Clock
    clock.sleep(1)
  }
  fn get() { self.x }
}

handler OpensSleeps(x: Int): Get {
  init {
    x = with Sleeps() {
      g <- Get
      g.get()
    }
    Self(x:)
  }
  fn get() { self.x }
}

handler OpensReads(clock: use Clock): Run {
  init(clock: use Clock) { Self(clock:) }
  fn run() {
    a = with Reads() {
      g <- Get
      g.get()
    }
    a + with g = Holds(clock: self.clock) { g.get() }
  }
}

fn main() {
  with clock = PureClock {
    with PureClock, OpensReads(clock:), Sleeps(), OpensSleeps() {
      r <- Run
      dbg(r.run())
      ()
    }
  }
}
",
    )]);
    let mut parts: Vec<(&str, bool)> = m
        .functions
        .iter()
        .filter(|(_, f)| f.name.ends_with("$init") || f.name.ends_with("$release"))
        .map(|(_, f)| (f.name.as_str(), f.suspends))
        .collect();
    parts.sort_unstable();
    assert_eq!(
        parts,
        [
            ("Holds$init", false),
            ("Holds$release", false),
            ("OpensReads$init", false),
            ("OpensSleeps$init", true),
            ("Reads$init", false),
            ("Reads$release", false),
            ("Sleeps$init", true),
            ("Sleeps$release", true),
        ]
    );
}

/// A method call is lowered as the call of the function it finds (`[type.rules]`): `x.f(a)` as
/// `M.f(x, a)` and `x.g()` of a trait as `Trait.g(x)`, with the receiver evaluated first.
#[test]
fn method_calls_lower_as_calls() {
    let module = |body: &str| {
        let main = format!(
            "type User(name: String)\n  derive Show\n\nfn rename(u: User, name: String) -> User {{ User(name:, ..u) }}\n\nfn main() {{\n  u = User(name: \"a\")\n  {body}\n}}\n"
        );
        let m = lower_files(&[("main.emel", &main)]);
        emela_core::dump(&m)
    };
    assert_eq!(
        module("u.rename(\"b\").show()"),
        module("Show.show(rename(u, \"b\"))")
    );
    assert_eq!(
        module("[u.show()].map(|s| s.append(\"!\")).join(\",\")"),
        module("List.join(List.map([Show.show(u)], |s| String.append(s, \"!\")), \",\")")
    );
}

/// The functions of `dump` whose names contain `part`, in the order of the dump.
fn dumped_fns(m: &Module, part: &str) -> String {
    let mut out = String::new();
    let mut on = false;
    for line in dump(m).lines() {
        if !line.starts_with(' ') && line.contains("fn ") {
            on = line.contains(part);
        }
        if on {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Derived Encode, Decode, ObjectKey and Shaped (`[trait.derive]`) are generic functions that
/// call the trait functions for the fields and the `derived_` functions of std, with the keys and
/// tags of `@key` and `@tag`.
#[test]
fn std_derives_are_generic_functions() {
    let m = try_lower_off(
        &[(
            "src/main.emel",
            r#"import Std.Dynamic.{Decode, Encode, ObjectKey}
import Std.Shape.{Shaped}

pub type View[A](id: String, @key("dueAt") due_at: Option[A]) derive Encode, Decode, Shaped

pub enum Tree {
  Leaf
  Node(left: Tree, value: Int)
  @tag("pair")
  Pair(Int, Int)
} derive Encode, Decode, Shaped

pub enum Status {
  @tag("open")
  Open
  Done
} derive Eq, Ord, ObjectKey

pub type Code(value: String) derive Eq, Ord, ObjectKey
"#,
        )],
        Roots::All,
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    support::assert_well_typed(&m);
    let names: Vec<&str> = fn_names(&m)
        .into_iter()
        .filter(|n| {
            !n.starts_with("Std.") && {
                [": Encode.", ": Decode.", ": ObjectKey.", ": Shaped."]
                    .iter()
                    .any(|t| n.contains(t))
            }
        })
        .collect();
    assert_eq!(names.len(), 12, "{names:?}");
    let view = dumped_fns(&m, "View: ");
    let tree = dumped_fns(&m, "Tree: ");
    let keys = [dumped_fns(&m, "Status: "), dumped_fns(&m, "Code: ")].concat();
    insta::assert_snapshot!([view, tree, keys].join("\n"));
}

/// A handler member is an operation of its effect after the declared ones, returning the handler
/// value opened and the function that releases it; a `suspend handler` is a suspend fn
/// operation (`lower/member.rs`). The inner handler is a handler of its own, named after its
/// outer handler, and an init that opens a member takes the cell of their releases.
#[test]
fn handler_members_are_operations_of_their_effect() {
    let m = lower_files(&[(
        "main.emel",
        r#"
effect ReadFile {
  fn read(max: Int) -> Int
}

effect Files {
  fn count() -> Int
  suspend handler Open(path: String): ReadFile
}

handler MemFiles: Files {
  fn count() { 0 }
  handler Open(path: String): ReadFile {
    init(path: String) { Self(path:) }
    fn read(max) { max }
  }
}

handler TracedFiles: Files {
  fn count() { 1 }
  handler Open(inner: use ReadFile): ReadFile {
    init(path: String) { Self(inner: Files.Open(path)) }
    fn read(max) { self.inner.read(max) }
  }
}

fn main() {
  with MemFiles, TracedFiles {
    with f = Files.Open("a") {
      _ = f.read(1)
    }
  }
}
"#,
    )]);
    let files = m
        .effects
        .iter()
        .map(|(_, e)| e)
        .find(|e| e.name == "Files")
        .expect("the effect Files");
    let ops: Vec<String> = files
        .ops
        .iter()
        .map(|op| {
            let params: Vec<String> = op.params.iter().map(|t| render_ty(&m, t)).collect();
            format!(
                "{}{}({}) -> {}",
                if op.suspend { "suspend " } else { "" },
                op.name,
                params.join(", "),
                render_ty(&m, &op.ret)
            )
        })
        .collect();
    assert_eq!(ops.len(), 2);
    assert_eq!(ops[0], "count() -> Int");
    // The pair of the handler value of ReadFile and its release, which may suspend.
    assert!(
        ops[1].starts_with("suspend Open(String) -> (Handler("),
        "{}",
        ops[1]
    );
    assert!(fn_names(&m).contains(&"TracedFiles.Open$init"));
    let init = m
        .functions
        .iter()
        .map(|(_, f)| f)
        .find(|f| f.name == "TracedFiles.Open$init")
        .expect("the init of the inner handler");
    // `path`, the cell of what it opens, and the evidence table.
    assert_eq!(init.params.len(), 3);
}

/// The optimisation switch reaches lowering (`lower_with`): with the Core IR passes off the IR is
/// the shape lowering produces (the call is still there), and with them on the pass rewrites it.
/// The off shape is what the lowering snapshots pin and is stable across two runs (T01).
#[test]
fn the_optimize_switch_keeps_the_lowered_ir() {
    let files = [(
        "main.emel",
        "\
fn inc(x: Int) -> Int {
  x + 1
}

fn main() {
  dbg(inc(1))
}
",
    )];
    let off = dump(&lower_files_with(&files, false));
    let on = dump(&lower_files_with(&files, true));
    let off_main = off
        .split("export fn main")
        .nth(1)
        .expect("main is in the dump");
    let on_main = on
        .split("export fn main")
        .nth(1)
        .expect("main is in the dump");
    // Off is lowering's own shape: the call to `inc` is there, not its body.
    assert!(off_main.contains("inc(1)"), "{off_main}");
    // On runs the inlining pass: the call is gone and the body is at the call site.
    assert!(!on_main.contains("inc(1)"), "{on_main}");
    assert!(on_main.contains("+[Int] 1"), "{on_main}");
    assert_ne!(off, on);
    // Lowering twice gives the same off shape, which is what the snapshots fix.
    assert_eq!(off, dump(&lower_files_with(&files, false)));
}

/// An ensure statement and its rest lower to what the if or the match they stand for lowers to
/// (Experimental `ensure`, `[fn.ensure]`): several in one block, one in the instead block of
/// another, and one in a loop expression, whose calls stay jumps (`[fn.loop]`).
#[test]
fn ensure_statements_lower_to_if_and_match() {
    let feature = "# experimental: ensure\n";
    let main = "
fn find(xs: List[Int], n: Int) -> Option[Int] { if n > 1 { xs.get(n) } else { None } }

fn main() {
  dbg(f([1, 2], 3))
}
";
    let written = "
fn f(xs: List[Int], n: Int) -> Int {
  before = n + 1
  ensure n > 0 instead { before }
  ensure Some(x) = find(xs, n) where x > before instead {
    ensure [first, ..] = xs instead { -1 }
    first
  }
  y = x + before
  loop go(i: y) {
    ensure i > 9 instead { i }
    ensure Some(j) = find(xs, i) instead { go(i - 2) }
    go(j - 1)
  }
}
";
    let rewritten = "
fn f(xs: List[Int], n: Int) -> Int {
  before = n + 1
  if n > 0 {
    find(xs, n) match {
      Some(x) where x > before -> {
        y = x + before
        loop go(i: y) {
          if i > 9 {
            find(xs, i) match {
              Some(j) -> { go(j - 1) }
              _ -> { go(i - 2) }
            }
          } else { i }
        }
      }
      _ -> {
        xs match {
          [first, ..] -> { first }
          _ -> { -1 }
        }
      }
    }
  } else { before }
}
";
    for optimize in [false, true] {
        let lowered = |f: &str| {
            let src = format!("{feature}{f}{main}");
            dump(&lower_files_with(&[("main.emel", &src)], optimize))
        };
        assert_eq!(lowered(written), lowered(rewritten));
    }
}

/// A `scoped with` and its rest lower to what the with that they stand for lowers to (Experimental
/// `scoped-with`, `[fn.block]`): several in one block, with a binding, an effect alias, a local fn and
/// an ensure statement between them, and around a `provide` (`[effect.dyn-handler]`).
#[test]
fn scoped_with_lowers_to_with() {
    let head = "# experimental: scoped-with
# experimental: dyn-handler
# experimental: ensure
import Std.State.{State}
effect Logger { fn info(msg: String) -> () }
handler Quiet: Logger { fn info(_) { () } }
";
    let main = "
fn main() {
  with Counted(1) {
    log <- Logger
    log.info(\"a\")
  }
  dbg(f(3))
}
";
    let written = "
fn f(n: Int) -> Int {
  before = n + 1
  scoped with a = State(before), Quiet
  log <- Logger
  log.info(\"a\")
  ensure n > 0 instead { a.get() }
  fn twice(k: Int) -> Int { k * 2 }
  scoped with (
    b = State(twice(a.get())),
  )
  b.update(|k| k + 1)
  a.get() + b.get()
}

dyn handler Counted(from: Int) -> Logger {
  scoped with n = State(from)
  start = n.get()
  scoped with log = Quiet
  provide {
    fn info(msg) { n.update(|k| k + start) }
    release { log.info(\"end\") }
  }
}
";
    let rewritten = "
fn f(n: Int) -> Int {
  before = n + 1
  with a = State(before), Quiet {
    log <- Logger
    log.info(\"a\")
    ensure n > 0 instead { a.get() }
    fn twice(k: Int) -> Int { k * 2 }
    with b = State(twice(a.get())) {
      b.update(|k| k + 1)
      a.get() + b.get()
    }
  }
}

dyn handler Counted(from: Int) -> Logger {
  with n = State(from) {
    start = n.get()
    with log = Quiet {
      provide {
        fn info(msg) { n.update(|k| k + start) }
        release { log.info(\"end\") }
      }
    }
  }
}
";
    for optimize in [false, true] {
        let lowered = |f: &str| {
            let src = format!("{head}{f}{main}");
            dump(&lower_files_with(&[("main.emel", &src)], optimize))
        };
        assert_eq!(lowered(written), lowered(rewritten));
    }
}

/// A `const` holding a function value returns that function type itself, takes no parameters
/// (including no evidence table), and never fails or suspends when referenced (issue #1335,
/// `[data.const]`).
#[test]
fn const_fn_value() {
    let src = r#"
error Negative

effect Prefix {
  fn get() -> String
}

handler FixedPrefix(s: String): Prefix {
  init(s: String) { Self(s:) }
  fn get() { self.s }
}

effect AsyncTick {
  suspend fn next() -> Int
}

handler FixedTick(n: Int): AsyncTick {
  init(n: Int) { Self(n:) }
  fn next() { self.n }
}

fn inc(n: Int) -> Int { n + 1 }
fn adder(k: Int) -> fn(Int) -> Int { |n| n + k }

const LAMBDA = |n: Int| n + 1
const NAMED = inc
const CLOSURE = adder(10)
const ANNOTATED: fn(Int) -> Int = |n| n * 2
const FAILING: fn(Int) -> Int fails Negative = |n| if n < 0 { fail Negative } else { n }
const USING_EFFECT: fn(String) -> String uses { Prefix } = |s| {
  p <- Prefix
  p.get()
}
const SUSPENDING: fn() -> Int uses { AsyncTick } = || {
  t <- AsyncTick
  t.next()
}

fn main() {
  _ = dbg(LAMBDA(3))
  _ = dbg(NAMED(3))
  _ = dbg(CLOSURE(3))
  _ = dbg(ANNOTATED(3))
  _ = dbg(List.map([1, 2], LAMBDA))
  _ = dbg(FAILING(5) escape { Negative -> -1 })
  with FixedPrefix(s: "hi") { _ = dbg(USING_EFFECT("ok")) }
  with FixedTick(n: 9) { _ = dbg(SUSPENDING()) }
}
"#;
    for optimize in [false, true] {
        let m = lower_files_with(&[("main.emel", src)], optimize);
        for name in [
            "LAMBDA",
            "NAMED",
            "CLOSURE",
            "ANNOTATED",
            "FAILING",
            "USING_EFFECT",
            "SUSPENDING",
        ] {
            let f = m
                .functions
                .values()
                .find(|f| f.name == name)
                .unwrap_or_else(|| panic!("missing const {name} (optimize={optimize})"));
            assert!(f.constant, "{name} should be constant");
            assert!(f.params.is_empty(), "{name} should take no params");
            assert!(!f.fails, "{name} should not fail");
            assert!(!f.suspends, "{name} should not suspend");
        }
    }
}
