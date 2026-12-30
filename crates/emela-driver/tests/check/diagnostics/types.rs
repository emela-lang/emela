//! Diagnostics of type checking: method calls, names that stay free, closures, local functions
//! and type parameters.

use emela_driver::{Location, Lower, Target, Typecheck, render};

use super::check_files;

#[test]
fn type_checking_reports_in_source_order() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"type User(id: Int, name: String)

enum Shape {
  Circle(radius: Float)
  Rect(Float, Float)
  Empty
}

fn connect(host: String, port: Int) -> Bool { todo() }

fn area(s: Shape) -> Float {
  s match {
    Circle(radius:) -> radius
    Rect(w, h) -> w * h
    _ -> 0.0
    Empty -> 1.0
  }
}

fn main() {
  u = User(id: 1, name: "a")
  a: Int = u.name
  b = connect("x", prot: 1)
  c: Int = 3000000000
  Some(x) = Some(1)
  User(name:) = u
  d = u.nmae
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// A positional argument after a named one is only E1107, in a call and in a constructor
/// pattern alike ([`fn.args`]): it neither overwrites the named argument's slot nor adds
/// count and type cascades (#954).
#[test]
fn positional_after_named_is_only_e1107() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r##"type User(id: Int, name: String)

fn connect(host: String, port: Int) -> String {
  "#{host}:#{port}"
}

fn show(u: User) -> String {
  u match {
    User(id: x, n) -> "#{x} #{n}"
    _ -> ""
  }
}

fn main() {
  dbg(connect(host: "localhost", 5432))
  dbg(show(User(1, "Ada")))
  ()
}
"##,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// An expression on the left of a binding is E1111. What is wrong in it is not reported, and it
/// changes nothing of what is reported of the rest: `»` is at the binding, and the rest is compared
/// with the same program without it.
#[test]
fn an_expression_in_place_of_a_pattern_is_only_e1111() {
    let definitions = "import Std.Task\n\n\
         error Oops\n\n\
         effect Log {\n  fn write(line: String) -> ()\n}\n\n\
         type Pt(x: Int, y: Int)\n\n\
         fn size(xs: List[String]) -> Int { xs.length() }\n\n\
         fn logs() { ll <- Log\n  ll.write(\"a\") }\n\n";
    // The line, the code, the message and the notes of each diagnostic.
    let found = |text: &str| -> Vec<_> {
        let files = [("home/main.emel", text)];
        let analysis = check_files(&files, "home/main.emel", &mut Typecheck::default());
        let of = |d: emela_driver::Diagnostic| {
            let Some(Location::Span(span)) = d.location else {
                panic!("{d:?}");
            };
            let line = text[..usize::from(span.range.start())].lines().count();
            (line, d.code.unwrap(), d.message, d.notes)
        };
        analysis.diagnostics.into_iter().map(of).collect()
    };
    let check = |program: &str| {
        let (before, rest) = program.split_once('»').unwrap();
        let after = &rest[rest.find('\n').unwrap()..];
        let line = format!("{definitions}{before}").lines().count();
        let (at, others): (Vec<_>, Vec<_>) = found(&format!("{definitions}{before}{rest}"))
            .into_iter()
            .partition(|d| d.0 == line);
        assert!(!at.is_empty(), "{program}");
        assert!(at.iter().all(|d| d.1 == "E1111"), "{program}{at:#?}");
        let without = found(&format!("{definitions}{before}{after}"));
        assert_eq!(others, without, "{program}");
        others.iter().map(|d| d.1).collect::<Vec<_>>()
    };
    for line in [
        "xs.length() = 2",
        "xs.size = 2",
        "f(n, No, n, no.size) = 2",
        "1 + no = 2",
        "-no = 2",
        "no.map(|x| x + \"a\") = 2",
        "(n, if 1 { 2 } else { \"a\" }) = (1, 2)",
        "Pt(x: n, ..no) = Pt(x: 1, y: 2)",
        "(use Log) = 2",
        "f(|x: use Io| x).size = 2",
        "f(|x: use Task.Group| x).size = 2",
        "\"#{no.size}\" = \"2\"",
    ] {
        let program = format!("fn main() {{\n  xs = [1, 2]\n  »{line}\n  ()\n}}\n");
        assert_eq!(check(&program), [""; 0], "{line}");
    }
    for (program, others) in [
        // Neither its E nor its R is that of the function, which has the same error elsewhere.
        (
            "fn main() -> () {\n  »(fail Oops) = 2\n  fail Oops\n}\n",
            vec!["E3201"],
        ),
        (
            "fn f() -> () uses {} {\n  »logs().size = 1\n  logs()\n}\n",
            vec!["E4301"],
        ),
        (
            "fn f() {\n  »g(fail Oops, logs()).size = 1\n}\n\nfn main() -> () uses {} { f() }\n",
            vec![],
        ),
        // It does not decide a type.
        (
            "fn main() {\n  xs = []\n  »size(xs).no = 1\n  ys: List[Int] = xs\n  ()\n}\n",
            vec![],
        ),
        // Nor does it refer to anything.
        (
            "const ONE: Int = {\n  »TWO.size = 1\n  1\n}\n\nconst TWO: Int = ONE + ONE\n",
            vec![],
        ),
        (
            "@test\nfn works() { () }\n\nfn main() {\n  »works().size = 1\n}\n",
            vec![],
        ),
        (
            "fn main() {\n  loop go(i: 0) {\n    »go(i).size = 1\n    if i > 3 { () } else { go(i + 1) }\n  }\n}\n",
            vec![],
        ),
        (
            "fn f() {\n  log = use Log\n  »g(log).size = 1\n  log.write(\"a\")\n}\n",
            vec!["E4410"],
        ),
    ] {
        assert_eq!(check(program), others, "{program}");
    }

    for program in [
        // The names that the arguments of a call would bind are not reported after it.
        "fn main() {\n  f(a, (b, [c, d]), g.h(e)) = 1\n  _ = (a, b, c, d, e)\n}\n",
        // A binding inside such an expression has its own.
        "fn main() {\n  f(|x| {\n    g(x.no).size = 1\n    x + no\n  }).size = 2\n}\n",
    ] {
        let found = found(program);
        assert!(found.iter().all(|d| d.1 == "E1111"), "{program}{found:#?}");
    }
}

/// The diagnostics of method calls (`[type.rules]`, `[data.type]`): no field or function (E3106,
/// also for a function written without a call), a type without fields (E3107), an undetermined
/// type (E3005), a fn named like a field (E3109) and more than one candidate (E3110). A trait
/// reached only as `Traits.Named` is not looked up, and a private fn is not found outside its
/// module.
#[test]
fn method_call_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[
            ("app/Pome.toml", ""),
            (
                "app/src/traits.emel",
                r#"pub trait Seq {
  fn size(self) -> Int
}

pub trait Named {
  fn label(self) -> String
}
"#,
            ),
            (
                "app/src/shapes.emel",
                r#"import Traits.{Seq, Named}

pub type Square(side: Int)

pub type Box(width: Int)

pub fn area(s: Square) -> Int {
  s.side * s.side
}

fn secret(s: Square) -> Int {
  s.side
}

pub fn width(b: Box) -> Int {
  b.width
}

impl Square: Seq {
  fn size(self) { 4 }
}

impl Square: Named {
  fn label(self) { "square" }
}
"#,
            ),
            (
                "app/src/main.emel",
                r#"import Shapes
import Traits
import Traits.{Seq}

trait Big {
  fn size(self) -> Int
}

type Point(x: Int)

type Rec(size: Int)

impl Point: Seq {
  fn size(self) { 1 }
}

impl Rec: Seq {
  fn size(self) { 2 }
}

impl Shapes.Square: Big {
  fn size(self) { 3 }
}

fn size(p: Point) -> Int {
  p.x
}

fn private(s: Shapes.Square) -> Int {
  s.secret()
}

fn qualified_only(s: Shapes.Square) -> String {
  s.label()
}

fn not_called(s: Shapes.Square) -> Int {
  f = s.area
  0
}

fn misspelled(s: Shapes.Square) -> Int {
  s.aera()
}

fn no_fields(n: Int) -> Int {
  n.nmae()
}

fn unknown() -> Int {
  f = |x| x.area()
  0
}

fn module_and_trait(p: Point) -> Int {
  p.size()
}

fn field_and_trait(r: Rec) -> Int {
  r.size()
}

fn two_traits(s: Shapes.Square) -> Int {
  s.size()
}
"#,
            ),
        ],
        "app",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// E3110 (`[module.resolution]`): a candidate fn of the calling module itself is proposed
/// unqualified, since the current module's name is not one of the names usable there (#1676).
#[test]
fn ambiguous_method_help_writes_the_same_module_fn_unqualified() {
    let analysis = check_files(
        &[(
            "qualify_bad.emel",
            r#"type Meter(points: Int)

impl Meter: Show { fn show(self) { "trait" } }
fn show(meter: Meter) -> String { "free" }

fn text(meter: Meter) -> String { meter.show() }
"#,
        )],
        "qualify_bad.emel",
        &mut Typecheck::default(),
    );
    let output = render(&analysis.diagnostics, &analysis.sources, false);
    assert!(output.contains("error[E3110]"), "{output}");
    assert!(
        output.contains("help: write `show(meter)` or `Show.show(meter)`"),
        "{output}"
    );
    assert!(!output.contains("QualifyBad.show"), "{output}");
}

/// A method call needs no import of the module that defines the type (`[module.resolution]`),
/// and finds the traits imported by name, defined in the module, and of the Prelude.
#[test]
fn method_calls_without_imports_check_cleanly() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[
            ("app/Pome.toml", ""),
            (
                "app/src/shapes.emel",
                r#"pub type Square(side: Int)
  derive Show

pub fn area(s: Square) -> Int {
  s.side * s.side
}

pub fn grow(s: Square, by: Int) -> Square {
  Square(side: s.side + by)
}
"#,
            ),
            (
                "app/src/factory.emel",
                r#"import Shapes.{Square}

pub fn unit() -> Square {
  Square(side: 1)
}
"#,
            ),
            (
                "app/src/main.emel",
                r#"import Factory

trait Doubled {
  fn doubled(self) -> Int
}

impl Int: Doubled {
  fn doubled(self) { self * 2 }
}

fn main() {
  s = Factory.unit()
  t = s.grow(by: 2)
  label = t.show()
  label.length() + t.area().doubled() + ["a", "b"].join(", ").length()
  ()
}
"#,
            ),
        ],
        "app",
        &mut frontend,
    );
    assert_eq!(render(&analysis.diagnostics, &analysis.sources, false), "");
}

/// `[api.std.bytes]`, compatibility: `Bytes` is reached only through `import Std.Bytes`, so a
/// module `bytes.emel` and a user type named `Bytes` keep working. Outside `Std.Bytes`, a Bytes is
/// made only by its functions: it has no constructor to call or match.
#[test]
fn bytes_names_stay_free() {
    let files = [
        ("app/Pome.toml", ""),
        (
            "app/src/bytes.emel",
            "pub type Bytes(value: Int)\n\npub fn count(b: Bytes) -> Int { b.value }\n",
        ),
        (
            "app/src/main.emel",
            "import Bytes\n\nfn main() {\n  dbg(Bytes.count(Bytes.Bytes(value: 1)))\n  ()\n}\n",
        ),
    ];
    let analysis = check_files(&files, "app", &mut Typecheck::default());
    assert_eq!(render(&analysis.diagnostics, &analysis.sources, false), "");

    let files = [
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            r#"import Std.Bytes.{Bytes}

fn size(b: Bytes) -> Int {
  b match {
    Bytes() -> 0
  }
}

fn main() {
  dbg(Bytes())
}
"#,
        ),
    ];
    let analysis = check_files(&files, "app", &mut Typecheck::default());
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// `[api.std.array]`, compatibility: `Array` is reached only through `import Std.Array`, so a
/// module `array.emel` and a user type named `Array` keep working. Outside `Std.Array`, an Array
/// is made only by its functions: it has no constructor to call or match.
#[test]
fn array_names_stay_free() {
    let files = [
        ("app/Pome.toml", ""),
        (
            "app/src/array.emel",
            "pub type Array(n: Int)\n\npub fn count(a: Array) -> Int { a.n }\n",
        ),
        (
            "app/src/main.emel",
            "import Array\n\nfn main() {\n  dbg(Array.count(Array.Array(n: 1)))\n  ()\n}\n",
        ),
    ];
    let analysis = check_files(&files, "app", &mut Typecheck::default());
    assert_eq!(render(&analysis.diagnostics, &analysis.sources, false), "");

    let files = [
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            r#"import Std.Array.{Array}

fn size(a: Array[Int]) -> Int {
  a match {
    Array() -> 0
  }
}

fn main() {
  dbg(Array())
}
"#,
        ),
    ];
    let analysis = check_files(&files, "app", &mut Typecheck::default());
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// A guard written after `if` is E1406 at `if`, in a match arm and in an escape arm. It is read as
/// one written after `where`, so the program has no other error. A guard after `where` has no diagnostic, and `where` is
/// not an identifier (`[grammar.expr]`, `[kw.reserved]`, `[diag.list]`).
#[test]
fn guard_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"error Boom(code: Int)

fn f(o: Option[Int]) -> Int {
  o match {
    Some(x) if x > 0 -> x
    Some(x) where x < 0 -> -x
    _ -> 0
  }
}

fn g() -> Int fails Boom {
  fail Boom(code: 1)
}

fn h() -> Int {
  g() escape {
    Boom(code:) if code > 0 -> code
    Boom(_) -> 0
  }
}

fn main() {
  dbg(f(Some(1)) + h())
  ()
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    assert!(analysis.has_errors());
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));

    let analysis = check_files(
        &[(
            "home/main.emel",
            "fn where() -> Int {\n  1\n}\n\nfn main() -> Int {\n  where = 1\n  0\n}\n",
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    let codes: Vec<_> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.code)
        .collect();
    assert_eq!(codes, [Some("E1101"), Some("E1102"), Some("E1109")]);
}

/// A word of `[kw.future]` written as an identifier is E1101 where a name is expected and E1102
/// where an expression is: in a declaration, a parameter, a field, a local and a use
/// (`[diag.list]`).
#[test]
fn future_reserved_word_diagnostics() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"type Box(nil: Int)

fn typeof(a: Int) -> Int {
  a
}

fn parameter(finally: Int) -> Int {
  1
}

fn main() {
  null = 1
  x = 1 + continue
  y = x.ensure
  ()
}
"#,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The old form of an anonymous function (E1405) shows its rewrite; an anonymous function before
/// the last statement of a block is E1112; a line that starts with `||` gets a help on E1112 and
/// on E3001 (`[fn.decl]`, `[fn.block]`, `[diag.list]`).
#[test]
fn closure_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"fn old(xs: List[Int]) -> List[Int] {
  ys = List.map(xs, fn(x) { x + 1 })
  List.map(ys, fn(y) {
    z = y * 2
    z
  })
}

fn unused() -> Int {
  |x| x
  1
}

fn continued(a: Bool, b: Bool) -> Bool {
  x = a
  || b
  x
}

fn last(a: Bool, b: Bool) -> Bool {
  x = a
  || b
}

fn main() -> Int {
  0
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// What a local fn cannot have (E1212, E1213), a local fn as the last statement of its block (E1214),
/// a parameter without a type (E3006), and its written `fails` and `uses` (E3201, E4301), as the
/// user sees them (`[fn.local]`, `[diag.list]`).
#[test]
fn local_fn_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"error Boom

effect Log {
  fn info(msg: String) -> ()
}

fn modifiers() -> Int {
  fn generic[A](x: A) -> A { x }
  @test
  fn annotated() -> Int { 1 }
  pub fn public() -> Int { 1 }
  suspend fn later() -> Int { 1 }
  1
}

fn last() {
  fn go(n: Int) -> Int { n }
}

fn untyped() -> Int {
  fn go(n) -> Int { 1 }
  go(1)
}

fn unhandled() -> Int {
  fn go() -> Int { fail Boom }
  go()
}

fn undeclared() {
  fn say() -> () uses {} {
    log <- Log
    log.info("x")
  }
  say()
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The elements of the parentheses of a loop expression that are not a name followed by `:`
/// (E1101), and a type written as an initial value (E1101 before `[`, E2106), each with its help
/// (`[fn.loop]`, `[diag.list]`).
#[test]
fn loop_head_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"fn shorthand(i: Int) -> Int {
  loop go(i) { 1 }
}

fn positional(x: Int) -> Int {
  a = loop go(0) { 1 }
  b = loop go(x + 1) { 1 }
  a + b
}

fn typed() -> Int {
  a = loop go(i: Int) { 1 }
  b = loop go(xs: List[Int]) { 1 }
  a + b
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The name of a loop expression called out of tail position (E3111, with the reason in the
/// label), written as a value (E3112), and a parameter written twice (E3104), as the user sees
/// them (`[fn.loop]`, `[diag.list]`).
#[test]
fn loop_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"error Timeout

fn fetch() -> Int fails Timeout { fail Timeout }

fn sum(xs: List[Int]) -> Int {
  loop go(xs:) {
    xs match {
      [] -> 0
      [x, ..rest] -> x + go(rest)
    }
  }
}

fn retry(n: Int) -> Int {
  loop go(n:) {
    fetch() escape { Timeout -> if n > 0 { go(n - 1) } else { 0 } }
  }
}

fn target(n: Int) -> Int {
  loop go(n:) {
    { fetch() escape { Timeout where n > 0 -> go(n - 1) } } escape { _ -> 0 }
  }
}

fn guard(n: Int) -> Int {
  loop go(n:) {
    fetch() escape {
      Timeout where go(n - 1) > 0 -> 1
      _ -> 0
    }
  }
}

fn statement(n: Int) -> Int {
  loop go(i: n) {
    go(i)
    i
  }
}

fn inside(n: Int) -> Int {
  loop go(i: n) {
    f = || go(i)
    f()
  }
}

fn as_value(xs: List[Int]) -> Int {
  loop go(i: 0) {
    ys = List.map(xs, go)
    i
  }
}

fn twice() -> Int {
  loop go(a: 1, a: 2) { a }
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// W3002 (`[fn.decl]`, `[trait.decl]`, `[ext.decl]`): a type parameter of a top-level fn, of a
/// trait function or of an `@external` fn that does not appear in the type of the fn. One that
/// appears only in a bound or in type annotations inside the body is warned about too, and set
/// type parameters are treated as ordinary ones. The warning points at the type parameter in the
/// list, once for a trait function and not at its impls.
#[test]
fn unused_type_parameters() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"fn f[A]() -> Int { 1 }

fn g[A](x: Int) -> Int {
  y: Option[A] = None
  x
}

fn h[A: Show]() -> Int { 1 }

fn e[E, R](x: Int) -> Int { x }

fn kept[A, B](x: A) -> A { x }

trait Describe {
  fn describe[A](self) -> String
}

type User(name: String)

impl User: Describe {
  fn describe(self) { self.name }
}

@external(js, "./x.mjs", "f")
pure fn ext[A](x: Int) -> Int

fn main() {
  dbg(f())
  dbg(g(1))
  dbg(h())
  dbg(e(1))
  dbg(kept(1))
  dbg(User("a").describe())
  ()
}
"#,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// No W3002 for a type parameter that appears in the type of the fn (`[fn.decl]`): in a
/// parameter, the return type, fails or uses, inside a function type or a type argument, or in a
/// return type, fails or uses inferred from the body. Nor for type parameters of types and enums
/// (phantom types), of an impl head, the `Self` of a trait function, or a fn whose signature
/// could not be read (the error is reported instead).
#[test]
fn used_type_parameters_without_warning() {
    let analysis = check_files(
        &[(
            "home/main.emel",
            r##"error Oops

effect Log {
  fn info(msg: String) -> ()
}

fn param[A](x: A) -> Int { 1 }

fn ret[A]() -> Option[A] { None }

fn fails_[E](f: fn() -> Int fails E) -> Int fails E { f() }

fn uses_[R](f: fn() -> Int uses { R }) -> Int uses { R } { f() }

fn inside[A, B](f: fn(A) -> B) -> List[fn(A) -> B] { [f] }

fn inferred[A](x: Int) {
  none: Option[A] = None
  none
}

fn bounded[A: Show](x: A) -> String { "#{x}" }

type Tagged[A](id: Int)

enum Phantom[A] {
  Mark
}

trait Describe {
  fn describe(self) -> String
  fn tag[A](self, x: A) -> A { x }
}

type Box[A](value: A)

impl Box[A]: Describe {
  fn describe(self) { "box" }
}

@external(js, "./x.mjs", "f")
pure fn ext[A](x: A) -> A

fn main() {
  dbg(param(1))
  o: Option[String] = inferred(1)
  dbg(o)
  t: Tagged[Int] = Tagged(1)
  dbg(t.id)
  ()
}
"##,
        )],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    let warnings: Vec<_> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.code == Some("W3002"))
        .collect();
    let rendered = render(&analysis.diagnostics, &analysis.sources, false);
    assert!(warnings.is_empty(), "{rendered}");
    assert!(!analysis.has_errors(), "{rendered}");
}

/// No W3002 when a type in the signature could not be read: the error is reported instead.
#[test]
fn unused_type_parameter_not_reported_for_a_broken_signature() {
    let analysis = check_files(
        &[("home/main.emel", "fn f[A](x: Lst[A]) -> Int { 1 }\n")],
        "home/main.emel",
        &mut Typecheck::default(),
    );
    let codes: Vec<_> = analysis.diagnostics.iter().map(|d| d.code).collect();
    assert!(!codes.contains(&Some("W3002")), "{codes:?}");
    assert!(codes.contains(&Some("E2101")), "{codes:?}");
}

/// `match` binds more loosely than `&&` and `||` (`[fn.operator]`), so `a && k match { ... }`
/// matches on `a && k`. When the right operand is not Bool, one E3001 is reported at it, with a
/// note naming the scrutinee and a help that encloses the intended `match` in parentheses. The arm
/// patterns are checked against the right operand, so they report no further E3001 and no W3101
/// (`[diag.list]`).
#[test]
fn match_on_logical_operator() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"enum Kind { Aa, Bb }

type Item(cap: Option[Int], res: Option[Int])

fn g(a: Bool, k: Kind) -> Bool {
  a && k match {
    Aa -> True
    Bb -> False
  }
}

fn h(item: Item) -> Bool {
  item.cap.is_some() || item.res match {
    Some(n) -> n > 0
    None -> False
  }
}

fn both(a: Bool, b: Bool) -> Bool {
  a && b match {
    True -> False
    False -> True
  }
}

fn main() {}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// E3003 for a non-numeric operand and for unary minus on an unsigned integer type
/// (`[fn.operator]`, `[diag.list]`). E3004 checks a literal against the unsigned type its context
/// requires (`[lex.literal]`).
#[test]
fn numeric_operand_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"fn number(s: String) -> String {
  s + s
}

fn negate(a: UInt8, b: UInt, c: UInt64) -> UInt {
  p = -a
  r = -c
  -b
}

fn ranges() -> UInt8 {
  b: UInt = 4294967296
  256
}

fn main() {}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// Outside its module, a constructor of an opaque type cannot be written, so an example of a missing
/// value shows `_` for it, once however many are missing (`[fn.match]`). The consts of the type still
/// count as their values: a match with all of them is exhaustive.
#[test]
fn examples_hide_the_constructors_of_opaque_types() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[
            ("app/Pome.toml", ""),
            (
                "app/src/color.emel",
                r#"pub opaque enum Color {
  Red
  Green
  Blue
}

pub const RED: Color = Red

pub const GREEN: Color = Green

pub const BLUE: Color = Blue

pub opaque type Paint(coat: Option[Color])

pub const BARE: Paint = Paint(None)

pub fn inside(c: Color) -> Int {
  c match {
    RED -> 1
  }
}
"#,
            ),
            (
                "app/src/main.emel",
                r#"import Color.{BARE, BLUE, Color, GREEN, Paint, RED}

fn all(c: Color) -> Int {
  c match {
    RED   -> 1
    GREEN -> 2
    BLUE  -> 3
  }
}

fn missing_two(c: Color) -> Int {
  c match {
    RED -> 1
  }
}

fn nested(c: Color, dark: Bool) -> Int {
  (Some(c), dark) match {
    (Some(RED), True) -> 1
  }
}

fn bare(paint: Paint) -> Int {
  paint match {
    BARE -> 1
  }
}

fn binding(c: Color) -> Int {
  RED = c
  1
}

fn main() {}
"#,
            ),
        ],
        "app/src/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// `step` of two modules are inferred together, since either can be the method that the other calls.
/// The constructors that a match cannot write are still those of the module that the match is in.
#[test]
fn examples_follow_the_module_of_the_match() {
    let color = r#"pub opaque enum Color {
  Red
  Green
}

pub const RED: Color = Red

fn step(c: Color, n: Int) {
  if n > 0 {
    c.step(n - 1)
  } else {
    c match {
      Red -> 1
    }
  }
}
"#;
    let main = r#"import Color.{Color, RED}

type Box(value: Color)

fn step(b: Box, n: Int) {
  if n > 0 {
    b.step(n - 1)
  } else {
    b.value match {
      RED -> 1
    }
  }
}

fn main() {}
"#;
    // Whichever of the two is inferred last.
    for name in ["color", "zcolor"] {
        let module = if name == "color" { "Color" } else { "Zcolor" };
        let main = main.replace("import Color", &format!("import {module}"));
        let path = format!("app/src/{name}.emel");
        let mut frontend = Typecheck::default();
        let analysis = check_files(
            &[
                ("app/Pome.toml", ""),
                (&path, color),
                ("app/src/main.emel", &main),
            ],
            "app/src/main.emel",
            &mut frontend,
        );
        let mut messages: Vec<(bool, &str)> = analysis
            .diagnostics
            .iter()
            .map(|d| {
                let Some(emela_driver::Location::Span(span)) = d.location else {
                    panic!("no location: {d:?}");
                };
                let inside = !analysis.sources[span.file].text().contains("fn main");
                (inside, d.message.as_str())
            })
            .collect();
        messages.sort();
        assert_eq!(
            messages,
            [
                (false, "non-exhaustive match: pattern `_` not covered"),
                (true, "non-exhaustive match: pattern `Green` not covered"),
            ],
            "{name}"
        );
    }
}

/// The parameters of the fns of impls and handlers are patterns (`[fn.decl]`): a refutable one is
/// E3108 at the pattern, a name bound twice is E2109, a written type that is not the declared one
/// is E3001 at the type, a type parameter of the trait fn itself cannot be written (E2101), and the
/// number of parameters is still that of the declaration (E3101) (`[trait.impl]`,
/// `[effect.handler]`).
#[test]
fn impl_and_handler_param_pattern_diagnostics() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"trait Merge {
  fn merge(self, pair: (Int, Bool), extra: Option[Int]) -> Int
}

type Box(n: Int)

impl Box: Merge {
  fn merge(self, (n, True), Some(x)) { n + x }
}

type Pair(n: Int)

impl Pair: Merge {
  fn merge(self, (n, _): (Int, Int), n) { 0 }
}

trait Conv {
  fn conv[B](self, f: fn(Int) -> B) -> B
}

impl Box: Conv {
  fn conv(self, f: fn(Int) -> B) { f(self.n) }
}

effect Kv {
  fn put(entry: (String, Int)) -> Int
  suspend fn get(key: String) -> Int
}

handler Store: Kv {
  fn put((_, 0): (String, Int)) { 0 }
  fn get(key: Int) { 0 }
}

handler Extra: Kv {
  fn put(_, _) { 0 }
  fn get() { 0 }
}

fn main() {}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// A const cannot be written in a binding pattern, or in the pattern of a parameter or a `for`, even
/// one whose value always matches (E3108 at the const, `[data.const]`). A pattern that can fail is
/// reported as a whole, and a match may compare with either const.
#[test]
fn consts_in_binding_patterns() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"import Std.Generator.{Yield}

type Origin(at: ())

const UNIT = ()

const ORIGIN = Origin(UNIT)

const LIMIT = 5

trait Place {
  fn place(self, at: ()) -> Int
}

impl Origin: Place {
  fn place(self, UNIT) { 1 }
}

effect Mark {
  fn mark(at: ()) -> Int
}

handler Marks: Mark {
  fn mark(UNIT) { 1 }
}

fn units(out: use Yield[(), ()]) { out.yield(()) }

fn bindings() {
  UNIT = ()
  (ORIGIN, x) = (Origin(()), 1)
  Origin(at: UNIT) = Origin(())
  (LIMIT, UNIT) = (5, ())
  x
}

fn parameters() {
  for UNIT <- units { () }
  |UNIT| 1
}

fn matches(at: ()) -> Int {
  at match {
    UNIT -> 1
  }
}

fn main() {}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// A type written on a parameter of an fn of an impl or a handler MUST be the type the declaration
/// gives (`[trait.impl]`, `[effect.handler]`): it is not placed where the declared type is
/// expected, so `Never` is no exception (E3001), and the E and R written in a function type are
/// those of the declaration (E3201, E4301), reported once also when neither set contains the
/// other. Sets left out of a written function type, and capability types, are the declared ones.
#[test]
fn impl_and_handler_written_param_types_are_exact() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"error Boom

error Bam

effect Ping {
  fn ping() -> ()
}

effect Pong {
  fn pong() -> ()
}

effect Log {
  fn info(msg: String) -> ()
}

type Holder[A](value: A)

type Logged(log: use Log)

trait Run {
  fn run(self, n: Int, f: fn(Int) -> Int fails Boom, log: Holder[use Log]) -> ()
}

type Narrow(n: Int)

impl Narrow: Run {
  fn run(self, n: Never, f: fn(Int) -> Int fails {}, log) { () }
}

type Apart(n: Int)

impl Apart: Run {
  fn run(self, n, f: fn(Int) -> Int fails Bam, log) { () }
}

type Same(n: Int)

impl Same: Run {
  fn run(self, n: Int, f: fn(Int) -> Int, log: Holder[use Log]) { () }
}

effect Jobs {
  fn first(n: Int) -> ()
  fn second(f: fn(Int) -> Int fails Boom) -> ()
  fn third(f: fn(Int) -> Int uses { Ping }) -> ()
  suspend fn fourth(log: Holder[use Log], logged: Logged) -> Int
}

handler Narrower: Jobs {
  fn first(n: Never) { () }
  fn second(f: fn(Int) -> Int fails {}) { () }
  fn third(f: fn(Int) -> Int uses {}) { () }
  fn fourth(_, _) { 0 }
}

handler Disjoint: Jobs {
  fn first(_) { () }
  fn second(f: fn(Int) -> Int fails Bam) { () }
  fn third(f: fn(Int) -> Int uses { Pong }) { () }
  fn fourth(_, _) { 0 }
}

handler Exact: Jobs {
  fn first(n: Int) { () }
  fn second(f: fn(Int) -> Int fails Boom) { () }
  fn third(f: fn(Int) -> Int) { () }
  fn fourth(log: Holder[use Log], logged: Logged) { 1 }
}

fn main() {}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// A fn or a type that would need copies for larger and larger type arguments without end is
/// reported by a build, at its name. The type checker accepts it (`[type.inference]`), so check
/// reports nothing.
#[test]
fn endless_instantiation_is_reported_by_a_build() {
    let sources = [
        r#"fn grow[A](n: Int, x: A) -> Int fails {} uses {} {
  if n == 0 { 0 } else { grow(n - 1, [x]) }
}

fn main() {
  dbg(grow(2, 1))
  ()
}
"#,
        // The default implementation of a trait function.
        r#"trait Deep {
  fn deep(self, n: Int) -> Int {
    if n == 0 { 0 } else { 1 + Deep.deep([self], n - 1) }
  }
}

impl Int: Deep {
}

impl List[A]: Deep {
}

fn main() {
  dbg(Deep.deep(1, 2))
  ()
}
"#,
        // A type that contains itself, without a recursive fn.
        r#"enum Nest[A] {
  End
  More(A, Nest[(A, A)])
}
  derive Eq

fn main() {
  dbg(More(1, End) == End)
  ()
}
"#,
    ];
    let mut out = String::new();
    for source in sources {
        let files = [("home/main.emel", source)];
        let checked = check_files(&files, "home/main.emel", &mut Typecheck::default());
        assert_eq!(render(&checked.diagnostics, &checked.sources, false), "");
        let [js, native, wasm] = [Target::Js, Target::Native, Target::Wasm].map(|target| {
            let mut frontend = Lower::default().with_target(target);
            let analysis = check_files(&files, "home/main.emel", &mut frontend);
            render(&analysis.diagnostics, &analysis.sources, false)
        });
        assert_eq!(js, native);
        assert_eq!(js, wasm);
        out.push_str(&js);
    }
    insta::assert_snapshot!(out);
}

/// "Did you mean" is the closest of the names that can be looked up at the place
/// (`spec/diagnostics.md`): at an import, as a type, after a module and after an enum. `UInt64` is
/// one edit from `Uint64`, and `Int64` is two.
#[test]
fn a_suggestion_is_the_closest_name() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"import Std.Dynamic
import Std.Shape.{Shape, Uint64}

fn main() {
  a: Uint64 = 1
  b = Dynamic.uin
  c = Shape.Uint64
  d = Shape.Shape.Uint64
  ()
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// `self` on the right of `by` outside the receiver of a method reference is E2108, whose help
/// writes the parameters of the trait function (`[trait.impl]`).
#[test]
fn self_on_the_right_of_by() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"type Id(value: Int, order: fn(Id, Id) -> Ordering)

impl Id: Eq {
  fn eq by |a, b| a.value == b.value
}

impl Id: Ord {
  fn compare by self.order
}

fn main() { () }
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// The right of `by` can be a function value whose type takes a value that records a capability,
/// in every form of expression: the body is `(e)(p1, ..., pn)` (`[trait.impl]`), so each call takes
/// the sets of its arguments (`[type.rules]`).
#[test]
fn function_values_that_take_capabilities_on_the_right_of_by() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"effect Log {
  fn info(m: String) -> ()
}

type Xx(k: Int, l: use Log)

type Flagged(on: Bool, x: Xx)

trait Tt {
  fn a(self, n: Int) -> Int
  fn b(self, n: Int) -> Int
  fn c(self, n: Int) -> Int
  fn d(self, n: Int) -> Int
  fn e(self, n: Int) -> Int
  fn f(self, n: Int) -> Int
  fn g(self, n: Int) -> Int
}

const FF: fn(Xx, Int) -> Int = |x, n| x.k + n

fn mkf() -> fn(Xx, Int) -> Int { FF }

fn plus(x: Xx, n: Int) -> Int { x.k + n }

fn on() -> Bool { True }

type Holder(run: fn(Xx, Int) -> Int)

const HH: Holder = Holder(run: FF)

impl Xx: Tt {
  fn a by FF
  fn b by mkf()
  fn c by { mkf() }
  fn d by if on() { FF } else { mkf() }
  fn e by plus
  fn f by HH.run
  fn g by |x, n| x.k + n
}

fn main() { () }
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    let shown = render(&analysis.diagnostics, &analysis.sources, false);
    assert!(analysis.diagnostics.is_empty(), "{shown}");
}

/// A function value that lets the capability of a parameter out of an operation is E4405, or E4301
/// for its result, at the right of `by`, whether or not a `with` opens the handler
/// (`[effect.escape]`).
#[test]
fn capabilities_that_leave_on_the_right_of_by() {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[(
            "home/main.emel",
            r#"effect Log {
  fn info(m: String) -> ()
}

type Holder(k: Int, log: use Log)

const LOGS: fn(Holder, Int) -> Int = |h, n| {
  h.log.info("a")
  n
}

fn logs() -> fn(Holder, Int) -> Int { LOGS }

fn later(h: Holder, n: Int) -> fn() -> () { || h.log.info("b") }

effect Ops {
  fn constant(h: Holder, n: Int) -> Int
  fn returned(h: Holder, n: Int) -> Int
  fn block(h: Holder, n: Int) -> Int
  fn result(h: Holder, n: Int) -> fn() -> ()
}

handler Unopened: Ops {
  fn constant by LOGS
  fn returned by logs()
  fn block by { LOGS }
  fn result by later
}

handler Opened: Ops {
  fn constant by LOGS
  fn returned by logs()
  fn block by { LOGS }
  fn result by later
}

fn main() {
  with Opened { () }
}
"#,
        )],
        "home/main.emel",
        &mut frontend,
    );
    insta::assert_snapshot!(render(&analysis.diagnostics, &analysis.sources, false));
}

/// Check the complete list of errors, including the exact primary ranges.
/// Use the last occurrence of the marked text.
fn check_type_errors(src: &str, expected: &[(&str, &str)]) {
    let file = "home/main.emel";
    let analysis = check_files(&[(file, src)], file, &mut Typecheck::default());
    let errors: Vec<_> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.severity == emela_driver::Severity::Error)
        .collect();
    assert_eq!(errors.len(), expected.len(), "{errors:?}");
    for (d, &(code, text)) in errors.iter().zip(expected) {
        assert_eq!(d.code, Some(code), "{d:?}");
        let Some(emela_driver::Location::Span(span)) = &d.location else {
            panic!("missing primary span: {d:?}");
        };
        let start = src.rfind(text).unwrap();
        assert_eq!(
            std::ops::Range::<usize>::from(span.range),
            start..start + text.len(),
            "{d:?}"
        );
    }
}

/// [grammar.decl], [grammar.type] An empty `[]` is a syntax error at its `]`, and nothing is
/// reported on top of it: not the count of the type arguments (E3101, E4008), and not what
/// follows from an unknown type or effect. Each place is tried with a declaration that has type
/// parameters and with one that has none.
#[test]
fn empty_brackets_are_only_a_syntax_error() {
    let src = r#"import Std.State.{State}

type Pair[A, B](a: A, b: B)

type Point(x: Int)

effect Clock {
  fn now() -> Int
}

effect Hits of State[Int]

effect Ticks of Clock

handler Fixed: Clock {
  fn now() { 1 }
}

handler Zero: State[Int] {
  fn get() { 0 }
  fn set(value) { () }
  fn update(f) { () }
}

handler Memory[S](initial: S): State[S] {
  init(initial: S) { Self(initial:) }
  fn get() { self.initial }
  fn set(value) { () }
  fn update(f) { () }
}

layer App {
  Memory[Int](initial: 0)
  Fixed
}

fn size(xs: List[Int]) -> Int { xs.length() }

fn left(pair: Pair[Int, Int]) -> Int { pair.a }

fn across(point: Point) -> Int { point.x }

fn next() -> Int uses { State[Int], Clock } {
  state <- State[Int]
  clock <- Clock
  state.get() + clock.now()
}

fn hits() -> Int uses Hits {
  hits <- Hits
  hits.get()
}

fn ticks() -> Int uses Ticks {
  ticks <- Ticks
  ticks.now()
}

fn main() {
  _ = size([1]) + left(Pair(a: 1, b: 2)) + across(Point(x: 1))
  with App() { _ = next() }
  with State[Int] by Zero, Clock by Fixed { _ = next() }
  with Memory[Int](initial: 0), Fixed { _ = next() }
  with Hits by Memory[Int](initial: 0), Ticks by Fixed { _ = hits() + ticks() }
}
"#;
    let file = "home/main.emel";
    let check = |src: &str| check_files(&[(file, src)], file, &mut Typecheck::default());
    let analysis = check(src);
    let diagnostics = render(&analysis.diagnostics, &analysis.sources, false);
    assert!(analysis.diagnostics.is_empty(), "{diagnostics}");

    let mut places: Vec<(usize, usize)> = Vec::new();
    for list in ["[Int]", "[Int, Int]"] {
        places.extend(src.match_indices(list).map(|(at, _)| (at, list.len())));
    }
    for head in [
        "of Clock",
        "handler Fixed: Clock",
        "point: Point",
        "[Int], Clock",
        "clock <- Clock",
        "[Int] by Zero, Clock",
        "  Fixed",
        "Clock by Fixed",
        "(initial: 0), Fixed",
        "Ticks by Fixed",
    ] {
        let at = src.find(head).unwrap_or_else(|| panic!("{head}"));
        places.push((at + head.len(), 0));
    }
    assert_eq!(places.len(), 20);
    for (at, len) in places {
        let written = format!("{}[]{}", &src[..at], &src[at + len..]);
        let analysis = check(&written);
        let diagnostics = render(&analysis.diagnostics, &analysis.sources, false);
        let codes: Vec<_> = analysis.diagnostics.iter().map(|d| d.code).collect();
        assert_eq!(codes, [Some("E1102")], "{diagnostics}");
    }
}

/// [effect.label], [effect.with] What an empty `[]` leaves unknown is not reported as an unused
/// provider (W4201), however deep in a type argument it is, nor as type arguments that nothing
/// determines (E4107). Both are still reported where the types are known, also next to an empty
/// `[]` that has nothing to do with them.
#[test]
fn empty_brackets_and_what_is_inferred_from_them() {
    let definitions = r#"import Std.State.{State}

effect Repo[K, V] {
  fn find(key: K) -> Option[V]
}

handler Table[K, V]: Repo[K, V] {
  fn find(key) { None }
}

handler Fixed: Repo[Int, Int] {
  fn find(key) { None }
}

effect Clock {
  fn now() -> Int
}

handler Stopped: Clock {
  fn now() { 0 }
}

handler Memory[S](initial: S): State[S] {
  init(initial: S) { Self(initial:) }
  fn get() { self.initial }
  fn set(value) { () }
  fn update(f) { () }
}

fn ints() -> () uses Repo[Int, Int] {
  repo <- Repo[Int, Int]
  _ = repo.find(1)
}

fn strings() -> () uses Repo[String, Int] {
  repo <- Repo[String, Int]
  _ = repo.find("a")
}

"#;
    let file = "home/main.emel";
    let nested = |provided: &str, used: &str| {
        format!(
            "fn main() {{\n  with State[{provided}] by Memory[List[Int]](initial: []) {{\n    \
             state <- State[{used}]\n    _ = state.get()\n  }}\n}}\n"
        )
    };
    let cases: Vec<(String, &[&str])> = vec![
        // W4201.
        (nested("List[Int]", "List[Int]"), &[]),
        (nested("List[Int]", "List[]"), &["E1102"]),
        (nested("List[]", "List[Int]"), &["E1102"]),
        (
            "fn main() {\n  with Clock by Stopped { () }\n}\n".to_owned(),
            &["W4201"],
        ),
        (
            "fn use_state() -> () uses State[List[]] { () }\n\n\
             fn main() {\n  with Clock by Stopped, Memory[List[Int]](initial: []) { use_state() }\n}\n"
                .to_owned(),
            &["E1102", "W4201"],
        ),
        // E4107: nothing determines them, two effects fit, and an override. An item provides one
        // of the two effects at most, so the other is E4301 whatever the type arguments are.
        ("layer Bad {\n  Table\n}\n".to_owned(), &["E4107"]),
        ("layer Bad {\n  Table[]\n}\n".to_owned(), &["E1102"]),
        (
            "layer Bad {\n  Table[]\n}\n\nlayer Other {\n  Table\n}\n".to_owned(),
            &["E1102", "E4107"],
        ),
        ("fn main() { with Table { () } }\n".to_owned(), &["E4107"]),
        ("fn main() { with Table[] { () } }\n".to_owned(), &["E1102"]),
        (
            "fn main() { with Table { ints()\n strings() } }\n".to_owned(),
            &["E4107", "E4301"],
        ),
        (
            "fn main() { with Table[] { ints() } }\n".to_owned(),
            &["E1102"],
        ),
        (
            "fn main() { with Table[] { ints()\n strings() } }\n".to_owned(),
            &["E1102", "E4301"],
        ),
        (
            "fn main() { with Fixed, Table { ints() } }\n".to_owned(),
            &["E4107"],
        ),
        (
            "fn main() { with Fixed, Table[] { ints() } }\n".to_owned(),
            &["E1102"],
        ),
    ];
    let mut wrong = String::new();
    for (body, expected) in cases {
        let src = format!("{definitions}{body}");
        let analysis = check_files(&[(file, &src)], file, &mut Typecheck::default());
        let codes: Vec<_> = analysis.diagnostics.iter().filter_map(|d| d.code).collect();
        if codes != expected || codes.len() != analysis.diagnostics.len() {
            let diagnostics = render(&analysis.diagnostics, &analysis.sources, false);
            wrong += &format!("{body}\nexpected {expected:?}, got {codes:?}\n{diagnostics}\n");
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// [trait.decl], [trait.impl] A default can call a required method. Overriding
/// the default alone does not satisfy the requirement, even in a generic impl.
#[test]
fn default_does_not_supply_its_dependency() {
    let src = r#"
trait Score {
  fn points(self) -> Int
  fn twice(self) -> Int { Score.points(self) * 2 }
}
type Boxed[A](item: A)
impl Boxed[A]: Score   {
  fn twice(self) { 2 }
}
"#;
    check_type_errors(src, &[("E3301", "impl Boxed[A]: Score")]);
    check_type_errors(
        &src.replace("fn twice(self) { 2 }", "fn points(self) { 1 }"),
        &[],
    );
}

/// [trait.derive] The conflict belongs to the derive, even when the
/// hand-written impl has a different parameter bound.
#[test]
fn generic_derive_overlaps_a_more_constrained_impl() {
    let src = r#"
impl Key[A: Ord]: Eq {
  fn eq(self, other) { self.value == other.value }
}
type Key[A](value: A)
  derive Eq
"#;
    check_type_errors(&src.replace("derive Eq", ""), &[]);
    check_type_errors(src, &[("E3305", "Eq")]);
}

/// [data.type] Omitting the list makes its element type constrain A again.
#[test]
fn inherited_list_prevents_changing_the_element_type() {
    let src = r#"
type Batch[A, B](first: A, rest: List[A], meta: Option[B])
fn swap_out(batch: Batch[Int, Bool]) {
  Batch(rest: ["b"], first: "a", ..batch)
}
"#;
    check_type_errors(src, &[]);
    let inherited = src.replace("rest: [\"b\"], ", "");
    check_type_errors(&inherited, &[("E3001", "batch")]);
}

/// [error.escape], [type.inference] When only one payload has a guard,
/// the inferred error set retains that tag alongside the untouched tag.
#[test]
fn guarded_hole_in_an_inferred_union() {
    let src = r#"
error Flag(value: Option[Bool])
error Lost
fn read() -> Int fails Flag | Lost { fail Lost }
fn recover() {
  read() escape {
    Flag(None) -> 0
    Flag(Some(True)) -> 1
    Flag(Some(False)) where True -> 2
  }
}
fn check() -> Int fails Lost { recover() }
"#;
    check_type_errors(src, &[("E3201", "recover()")]);
    check_type_errors(&src.replace(" where True", ""), &[]);
}
