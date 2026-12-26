//! Tests for monomorphization (`emela_core::monomorphize`).

use crate::support;

use emela_core::{Module, Roots, Type, dump, monomorphize, monomorphize_from, verify_monomorphic};
use support::{lower_files, try_lower_mono_off, try_lower_off};

/// Monomorphizes from the exported functions and checks the result with the verifier.
fn mono(m: &Module) -> Module {
    let out = monomorphize(m);
    assert_monomorphic(&out);
    out
}

fn assert_monomorphic(m: &Module) {
    if let Err(errors) = verify_monomorphic(m) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("not monomorphic:\n{}", lines.join("\n"));
    }
}

/// The parts of the dump whose first line contains one of `keys` (functions and effects).
fn parts(m: &Module, keys: &[&str]) -> String {
    let out = dump(m);
    let mine: Vec<&str> = out
        .split("\n\n")
        .filter(|part| {
            let first = part.lines().next().unwrap_or_default();
            keys.iter().any(|k| first.contains(k))
        })
        .collect();
    mine.join("\n\n")
}

/// Pure and effectful lambdas passed to the same generic function get different copies: the pure
/// one is called without the evidence table, and the copy for it takes none.
#[test]
fn list_map_with_pure_and_effectful_lambdas() {
    let m = mono(&lower_files(&[(
        "main.emel",
        "\
effect Clock {
  fn now() -> Int
}

handler Fixed: Clock {
  fn now() { 42 }
}

fn main() {
  dbg(List.map([1, 2], |x| x + 1))
  dbg(List.map([\"a\"], String.length))
  with Fixed {
    dbg(List.map([1], |x| x + (use Clock).now()))
  }
}
",
    )]));
    insta::assert_snapshot!(parts(&m, &["fn main(", "fn List.map[", "fn List.fold["]));
}

/// A trait function call becomes a call of the impl function for the type, with the impl's type
/// parameters taken from the type (`Box[Point]` gives `A = Point`). A default implementation is
/// copied per type, and calls inside it pick the impl too (spec 10.3).
#[test]
fn trait_calls_pick_the_impl() {
    let m = mono(&lower_files(&[(
        "main.emel",
        "\
type Point(x: Int)
type Box[A](value: A)

trait Size {
  fn size(self) -> Int

  fn double(self) -> Int { Size.size(self) * 2 }
}

impl Point: Size {
  fn size(self) { self.x }
}

impl Box[A: Size]: Size {
  fn size(self) { Size.size(self.value) + 1 }
}

fn main() {
  dbg(Size.size(Box(value: Point(x: 1))))
  dbg(Size.double(Point(x: 2)))
}
",
    )]));
    insta::assert_snapshot!(parts(&m, &["fn main(", "Size."]));
}

/// A derived impl is generated per type (spec 10.5). Eq of a type that reaches no written impl
/// compares the structure as a whole; Show of a type with a field that has a written impl goes
/// field by field; Ord compares the constructors' indices, then the fields.
#[test]
fn derived_impls_are_generated_per_type() {
    let m = mono(&lower_files(&[(
        "main.emel",
        "\
type Name(value: String)

impl Name: Show {
  fn show(self) { self.value }
}

type User(id: Int, name: Name, nick: String) derive Show

type Point(x: Int, y: Int) derive Eq, Ord

enum Shape {
  Dot
  Line(Point, Point)
}
  derive Eq, Ord

fn main() {
  dbg(Show.show(User(id: 1, name: Name(value: \"a\"), nick: \"b\")))
  dbg(Eq.eq(Point(x: 1, y: 2), Point(x: 1, y: 2)))
  dbg(Ord.compare(Dot, Line(Point(x: 1, y: 2), Point(x: 3, y: 4))))
}
",
    )]));
    insta::assert_snapshot!(parts(&m, &["fn main(", ": Eq.", ": Ord.", ": Show."]));
}

/// A value whose type argument is a function is shown through a written Show impl that does not
/// need the argument's Show (spec 10.6). Lowering used to reject it ("showing a function").
#[test]
fn written_show_of_a_type_holding_a_function() {
    let m = mono(&lower_files(&[(
        "main.emel",
        "\
type Box[A](value: A)

impl Box[A]: Show {
  fn show(self) { \"box\" }
}

fn twice(n: Int) -> Int { n * 2 }

fn main() -> String {
  b = Box(value: twice)
  \"#{b}\"
}
",
    )]));
    insta::assert_snapshot!(parts(&m, &["fn main("]), @r"
    export fn main() -> String {
      let b%0: Box[fn(Int) -> Int ev] = Box.Box[fn(Int) -> Int ev](value: twice$ev)
      concat(Box: Show.show[fn(Int) -> Int ev](b%0) as String)
    }
    ");
}

/// Option, nested generic types and a generic function calling another with its own type
/// parameters.
#[test]
fn option_and_nested_generics() {
    let m = mono(&lower_files(&[(
        "main.emel",
        "\
type Pair[A, B](first: A, second: B)

fn swap[A, B](p: Pair[A, B]) -> Pair[B, A] {
  Pair(first: p.second, second: p.first)
}

fn wrap[T](x: T) -> Option[Pair[T, List[T]]] {
  Some(swap(Pair(first: [x], second: x)))
}

fn main() {
  dbg(wrap(1))
  dbg(wrap(\"s\"))
  dbg(swap(Pair(first: Some(1.5), second: [None, Some(True)])))
}
",
    )]));
    insta::assert_snapshot!(parts(&m, &["fn main(", "fn swap[", "fn wrap["]));
}

/// A generic function with State[S] in its R: the evidence table key `State[$modify.0]` becomes
/// the caller's `State[Int]` and `State[String]`, and State.run's handler is built per state type.
#[test]
fn state_run_and_effects_with_type_arguments() {
    let m = mono(&lower_files(&[(
        "main.emel",
        "\
import Std.State.{State}

fn modify[S](f: fn(S) -> S fails {} uses {}) -> S uses { State[S] } {
  (use State[S]).update(f)
  (use State[S]).get()
}

fn twice[T](f: fn(T) -> T fails {} uses {}) -> T uses { State[T] } {
  modify(f)
  modify(f)
}

fn both() -> String uses { State[Int], State[String] } {
  n = modify(|n| n + 1)
  (use State[String]).set(\"n=#{n}\")
  twice(|s| String.append(s, \"!\"))
}

fn main() {
  dbg(State.run(10, || State.run(\"\", || both())))
  g = modify
  dbg(State.run(1, || g(|x| x * 2)))
}
",
    )]));
    insta::assert_snapshot!(parts(
        &m,
        &["fn main(", "fn modify[", "fn twice[", "fn both(", "effect "]
    ));
}

/// The functions of an inner handler have the type parameters of its outer handler
/// (`[effect.handler]`): each copy of the outer handler opens a handler member through the copies
/// of the inner handler's init, handler function and release for its own type arguments, with and
/// without state.
#[test]
fn handler_members_of_generic_handlers() {
    let m = mono(&lower_files(&[(
        "main.emel",
        "\
effect Cell[T] {
  fn get() -> T
}

effect Log[T] {
  fn put(x: T) -> ()
}

effect Store[T] {
  handler Open(v: T): Cell[T]
  handler Logger(): Log[T]
}

handler Mem[T]: Store[T] {
  handler Open(v: T): Cell[T] {
    init(v: T) { Self(v:) }

    release { _ = dbg(self.v) }

    fn get() { self.v }
  }

  handler Logger(): Log[T] {
    fn put(x) { _ = dbg(x) }
  }
}

fn main() {
  with Mem[Int] {
    with c = Store.Open(1), l = Store.Logger() { l.put(c.get()) }
  }
  with Mem[String] {
    with c = Store.Open(\"a\"), l = Store.Logger() { l.put(c.get()) }
  }
}
",
    )]));
    let mut names: Vec<&str> = m
        .functions
        .iter()
        .map(|(_, f)| f.name.as_str())
        .filter(|n| n.starts_with("Mem."))
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "Mem.Logger[Int]",
            "Mem.Logger[String]",
            "Mem.Open$init[Int]",
            "Mem.Open$init[String]",
            "Mem.Open$release[Int]",
            "Mem.Open$release[String]",
            "Mem.Open[Int]",
            "Mem.Open[String]",
        ]
    );
}

/// A capability type with a type parameter in a field (`[effect.use]`) becomes a type parameter of
/// the enum, so the output has only concrete effect instances, whether or not the handler or type
/// is used. Monomorphizing the output again changes nothing, also for an effect instance and a type
/// that mention each other.
#[test]
fn capability_fields_of_generic_types() {
    let declarations = "\
effect Cell[T] {
  fn get() -> T
}

handler Seven: Cell[Int] {
  fn get() { 7 }
}

handler Forward[T](inner: use Cell[T]): Cell[T] {
  init(inner: use Cell[T]) { Self(inner:) }

  fn get() { self.inner.get() }
}

type Outer[T](held: List[Held[(T, T)]])

type Held[T](cell: use Cell[T], next: Option[Held[T]])

enum Node[T] {
  Leaf(T)
  Inner(use Cell[Node[T]])
}
";
    let effects = |body: &str| {
        let src = format!("{declarations}\nfn main() {{\n{body}}}\n");
        let m = mono(&lower_files(&[("main.emel", &src)]));
        assert_eq!(dump(&mono(&m)), dump(&m));
        let mut args: Vec<String> = m
            .effects
            .iter()
            .filter(|(_, e)| e.name.contains("Cell["))
            .map(|(_, e)| e.name.clone())
            .collect();
        args.sort_unstable();
        args
    };
    assert_eq!(effects("  _ = dbg(1)\n"), Vec::<String>::new());
    assert_eq!(
        effects("  with c = Seven {\n    with f = Forward(inner: c) { _ = dbg(f.get()) }\n  }\n"),
        ["Cell[Int]"]
    );
    assert_eq!(
        effects(
            "  n = Leaf(1)\n  n match {\n    Leaf(x) -> { _ = dbg(x) }\n    Inner(_) -> ()\n  }\n"
        ),
        ["Cell[Node[Int]]"]
    );
}

/// An exported fn with a type parameter that its boundary types do not use is instantiated at
/// `Any` under its own name.
#[test]
fn generic_exports_are_instantiated_at_any() {
    let m = mono(&lower_files(&[(
        "main.emel",
        "\
@export(js, \"count\")
pub fn count[A](n: Int) -> Int {
  xs: List[A] = []
  n + List.length(xs)
}

fn main() {
  dbg(count(1))
}
",
    )]));
    insta::assert_snapshot!(parts(&m, &["fn main(", "fn count"]));
}

/// Build, run and test hand monomorphized IR to the C and WASM pipelines, which monomorphize it
/// again; that changes nothing.
#[test]
fn monomorphizing_twice_changes_nothing() {
    let m = mono(&lower_files(&[(
        "main.emel",
        "\
import Std.State.{State}

fn modify[S](f: fn(S) -> S fails {} uses {}) -> S uses { State[S] } {
  (use State[S]).update(f)
  (use State[S]).get()
}

pub fn keep[A](x: A) -> A {
  x
}

fn main() {
  dbg(State.run(10, || modify(|n| n + 1)))
  dbg(List.map([\"a\"], |s| keep(s)))
}
",
    )]));
    assert_eq!(dump(&mono(&m)), dump(&m));
}

/// Suspending copies (`List.map$suspend8`) are copied per instantiation too; the suspend bit of
/// the summary agrees with the copy.
#[test]
fn suspending_copies() {
    let m = mono(&lower_files(&[(
        "main.emel",
        "\
effect Clock {
  suspend fn sleep(ms: Int) -> Int
}

handler InstantClock: Clock {
  suspend fn sleep(ms, resume) { resume(ms) }
}

fn naps(xs: List[Int]) -> List[Int] uses { Clock } {
  clock = use Clock
  List.map(xs, |ms| clock.sleep(ms))
}

fn main() {
  with InstantClock { dbg(naps([1, 2])) }
  dbg(List.map([1], |x| x))
}
",
    )]));
    insta::assert_snapshot!(parts(&m, &["fn main(", "fn naps(", "fn List.map"]));
}

/// A tail call of a function to itself for other type arguments, also in a default implementation
/// for another type, calls the copy for them. A call that stays in its copy is a loop
/// (`[target.tail-call]`), also one that goes through a trait function. So is one that passes a
/// function on that fails or uses more than the one given: there is one copy for both.
#[test]
fn self_tail_calls_for_another_instantiation() {
    let m = try_lower_mono_off(&[(
        "main.emel",
        "\
trait Describe {
  fn describe(self, n: Int) -> String {
    Describe.describe(\"a value\", n + 1)
  }
}

impl String: Describe {
  fn describe(self, n) {
    if n == 0 { self } else { Describe.describe(self, n - 1) }
  }
}

impl Int: Describe {
}

error Boom(n: Int)

fn last[A: Describe](n: Int, x: A) -> String fails {} uses {} {
  if n == 0 { Describe.describe(x, 0) } else { last(n - 1, \"s\") }
}

fn run[E](n: Int, f: fn() -> Int fails E) -> Int fails E | Boom uses {} {
  if n == 0 {
    x = f()
    x + 1
  } else {
    run(n - 1, || {
      k = f()
      fail Boom(k)
    })
  }
}

fn main() {
  dbg(last(3, 5))
  dbg(run(2, || 1) escape {
    Boom(n) -> n
  })
  ()
}
",
    )])
    .unwrap();
    insta::assert_snapshot!(parts(&m, &["Describe.describe", "fn last[", "fn run["]));
}

/// Asserts that the program needs copies without end and that this is reported at the source text
/// `at`.
fn assert_endless(source: &str, at: &str, what: &str) {
    let errors = try_lower_mono_off(&[("main.emel", source)]).map(|m| dump(&m));
    let expected = format!("`{at}` {what} with ever larger type arguments");
    assert_eq!(errors, Err(vec![expected]), "{source}");
}

/// A function that calls itself with larger and larger type arguments needs copies without end.
#[test]
fn recursion_without_end_is_reported() {
    // By a list, by a tuple of ten, and in eight ways at once.
    let calls = |xs: &[&str]| {
        let calls: Vec<String> = xs.iter().map(|x| format!("grow(n - 1, {x})")).collect();
        format!(
            "\
fn grow[A](n: Int, x: A) -> Int uses {{}} {{
  if n == 0 {{ 1 }} else {{ 0 + {} }}
}}
fn main() {{ dbg(grow(2, 1)) }}
",
            calls.join(" + ")
        )
    };
    let ways = [
        "[x]",
        "Some(x)",
        "(x, x)",
        "|| x",
        "(1, x)",
        "(x, 1)",
        "[[x]]",
        "Some([x])",
    ];
    for xs in [&["[x]"][..], &["(x, x, x, x, x, x, x, x, x, x)"], &ways] {
        assert_endless(&calls(xs), "grow", "recursion of `grow`");
    }
    // Just two calls would expand to more than a billion occurrences of Int in the name.
    let source = format!(
        "fn eight[A](x: A) -> (A, A, A, A, A, A, A, A) {{ (x, x, x, x, x, x, x, x) }}\n{}",
        calls(&["eight(eight(eight(eight(eight(x)))))"])
    );
    assert_endless(&source, "grow", "recursion of `grow`");
    // Moving an existing type is cheap, but this pair keeps getting larger as it moves.
    assert_endless(
        "\
fn grow[A, B](n: Int, a: A, b: B) -> Int uses {} {
  if n == 0 { 0 } else { grow(n - 1, (b, b), a) }
}
fn main() { dbg(grow(2, 1, 1)) }
",
        "grow",
        "recursion of `grow`",
    );
    // In tail position, where each argument is made from the one before it or from the other one.
    assert_endless(
        "\
fn grow[A, B](n: Int, a: A, b: B) -> Int uses {} {
  if n == 0 { 0 } else { grow(n - 1, b, [a]) }
}
fn main() { dbg(grow(2, 1, \"s\")) }
",
        "grow",
        "recursion of `grow`",
    );
    // Through another function: it is reported at the one that makes the type arguments larger, not
    // at one that only passes more of them.
    assert_endless(
        "\
fn ping[A](n: Int, x: A) -> Int uses {} { if n == 0 { 0 } else { pong(n - 1, x, 1, \"s\") } }
fn pong[A, B, C](n: Int, x: A, _y: B, _z: C) -> Int uses {} { ping(n, Some(x)) }
fn main() { dbg(ping(2, 1)) }
",
        "pong",
        "recursion of `pong`",
    );
    // Through a local fn and through the init of a handler, which have no definition of their own.
    assert_endless(
        "\
fn grow[A](n: Int, x: A) -> Int uses {} {
  fn again(m: Int) -> Int { 1 + grow(m, [x]) }
  if n == 0 { 0 } else { again(n - 1) }
}
fn main() { dbg(grow(2, 1)) }
",
        "grow",
        "recursion of `grow`",
    );
    assert_endless(
        "\
effect Depth {
  fn depth() -> Int
}
handler Deep[T](depth: Int): Depth {
  init(x: T, n: Int) {
    depth = if n == 0 { 0 } else { with Deep([x], n - 1) { (use Depth).depth() + 1 } }
    Self(depth:)
  }
  fn depth() { self.depth }
}
fn main() { with Deep(1, 2) { dbg((use Depth).depth()) } }
",
        "Deep",
        "recursion of `Deep`",
    );
    // Through a trait function.
    assert_endless(
        "\
trait Deep {
  fn deep(self, n: Int) -> Int
}
impl List[A]: Deep {
  fn deep(self, n) { if n == 0 { 0 } else { 1 + Deep.deep([self], n - 1) } }
}
fn main() { dbg(Deep.deep([1], 2)) }
",
        "deep",
        "recursion of `List: Deep.deep`",
    );
}

/// Inspecting the parts of a type and making their debug functions must not use the compiler's
/// stack for each field along the way, even through several list types per copy.
#[test]
fn nested_lists_do_not_hide_endless_instantiation() {
    let source = "\
type Mark()
impl Mark: Show {
  fn show(self) { \"mark\" }
}
enum Ring[A] {
  End
  More(Mark, A, List[List[List[List[List[List[List[List[List[Ring[List[A]]]]]]]]]]])
}
fn main() {
  x: Ring[Int] = More(Mark(), 1, [])
  dbg(x)
  ()
}
";
    let what = "the debug representation of `Ring`, which contains itself";
    assert_endless(source, "Ring", what);
    let plain = source.replace("Mark, ", "").replace("Mark(), ", "");
    assert_endless(&plain, "Ring", what);
}

/// A type that contains itself with larger and larger type arguments needs copies without end of
/// what shows, compares or encodes it.
#[test]
fn types_without_end_are_reported() {
    let nest = "enum Nest[A] {\n  End\n  More(A, Nest[(A, A)])\n}\n";
    let what = |f: &str| format!("`{f}` for `Nest`, which contains itself");
    let main = |body: &str| format!("fn main() {{ dbg({body}) }}\n");
    for (derive, body, f) in [
        ("  derive Show\n", "\"#{More(1, End)}\"", "Show.show"),
        ("  derive Eq\n", "More(1, End) == End", "Eq.eq"),
        ("  derive Eq, Ord\n", "More(1, End) < End", "Ord.compare"),
    ] {
        assert_endless(&format!("{nest}{derive}{}", main(body)), "Nest", &what(f));
    }
    // `dbg` needs no Show. It shows the value by its structure, or by a function for each type in
    // it if one has a Show of its own.
    let debug = "the debug representation of `Nest`, which contains itself";
    assert_endless(&format!("{nest}{}", main("More(1, End)")), "Nest", debug);
    let point = "type Point(x: Int)\nimpl Point: Show {\n  fn show(self) { \"P\" }\n}\n";
    let source = format!("{nest}{point}{}", main("More(Point(1), End)"));
    assert_endless(&source, "Nest", debug);
    let show = "\
impl Nest[A: Show]: Show {
  fn show(self) {
    self match {
      End -> \".\"
      More(a, rest) -> \"#{a} #{[rest]}\"
    }
  }
}
";
    let source = format!("{nest}{show}{}", main("\"#{More(1, End)}\""));
    assert_endless(&source, "show", "recursion of `Nest: Show.show`");
    // With a type in between that only holds what it is given.
    let holder = "enum Holder[A] {\n  Holder(A)\n}\n  derive Eq\n";
    let nest = "enum Nest[A] {\n  End\n  More(A, Holder[Nest[(A, A)]])\n}\n  derive Eq\n";
    let source = format!("{holder}{nest}{}", main("More(1, Holder(End)) == End"));
    assert_endless(&source, "Nest", &what("Eq.eq"));
    let source = "\
import Std.Dynamic.{Encode}
import Std.Json
enum Nest[A] {
  End
  More(A, Option[Nest[List[A]]])
}
  derive Encode
fn main() { dbg(Json.encode(More(1, None))) }
";
    assert_endless(source, "Nest", &what("Std.Dynamic.Encode.to_dynamic"));
    // With a bundled type that adds more to the type arguments than the one of the program: `Map`
    // compares a list of pairs.
    let source = "\
import Std.Map.{Map}
enum Nest[A] {
  End
  More(A, Map[(Int, Int, Int), Nest[List[A]]])
}
  derive Eq
fn main() { dbg(More(1, Map.from_list([])) == End) }
";
    assert_endless(source, "Nest", &what("Eq.eq"));
}

/// Each type is gone into once, however many ways there are to it. Here there are far more than a
/// build could follow: through types that contain each other, and through a `Show` that needs two
/// traits of the type inside.
#[test]
fn types_are_gone_into_once() {
    let types: String = (0..24)
        .map(|i| {
            let variants: String = (0..24)
                .map(|j| format!("  To{i}x{j}(Option[Node{j}], List[Node{j}])\n"))
                .collect();
            format!("enum Node{i} {{\n  End{i}\n{variants}}}\n  derive Eq, Ord, Show\n\n")
        })
        .collect();
    let source = format!(
        "{types}fn main() {{\n  dbg(End0 == End0 && End0 < End0)\n  dbg(\"#{{End0}}\")\n  dbg(End0)\n}}\n"
    );
    try_lower_mono_off(&[("main.emel", &source)]).unwrap();
    let wrap = "\
type Wrap[A](x: A)
impl Wrap[A: Show + Eq]: Show {
  fn show(self) { \"W(#{self.x})\" }
}
impl Wrap[A: Show + Eq]: Eq {
  fn eq(self, other) { self.x == other.x }
}
";
    let x = (0..60).fold("1".to_owned(), |x, _| format!("Wrap({x})"));
    let source = format!("{wrap}fn main() {{\n  dbg({x})\n  ()\n}}\n");
    try_lower_mono_off(&[("main.emel", &source)]).unwrap();
}

/// Recursion through other instantiations that has an end is not reported: one that takes a type
/// apart, however deep, also while another argument grows, and one whose type arguments stay the
/// same after a while.
#[test]
fn copies_with_an_end_are_made() {
    // So deep that all these type arguments together would pass the limit.
    let deep = (0..110).fold("Zero()".to_owned(), |n, _| format!("Succ({n})"));
    let source = format!(
        "\
type Zero()
type Succ[N](n: N)

trait Build {{
  fn build[A: Show](self, acc: A) -> Int
}}

impl Zero: Build {{
  fn build(self, acc) {{ String.length(\"#{{acc}}\") }}
}}

impl Succ[N: Build]: Build {{
  fn build(self, acc) {{ Build.build(self.n, [acc]) }}
}}

enum Ends[A, B] {{
  End
  More(A, Ends[B, List[Int]])
}}
  derive Show

fn go[A: Show, B: Show](n: Int, a: A, b: B) -> String uses {{}} {{
  if n == 0 {{ \"#{{a}} #{{b}}\" }} else {{ \"-\" |> String.append(go(n - 1, b, [1])) }}
}}

fn main() {{
  dbg(Build.build({deep}, 7))
  dbg(go(5, 1, \"s\"))
  dbg(\"#{{More(1, More(\"s\", End))}}\")
}}
"
    );
    try_lower_mono_off(&[("main.emel", &source)]).unwrap();
    // Each part is wrapped once before it is taken apart. The types are large, but grow by little.
    let view = (0..110).fold("Text()".to_owned(), |rest, _| {
        format!("Column(Text(), {rest})")
    });
    let source = format!(
        "\
trait View {{
  fn paint(self) -> Int
  fn draw(self) -> Int {{ render(Framed(self)) }}
}}

fn render[V: View](view: V) -> Int uses {{}} {{ View.draw(view) }}

type Framed[V](view: V)
type Text()
type Column[A, B](top: A, rest: B)

impl Framed[V: View]: View {{
  fn paint(self) {{ View.paint(self.view) }}
  fn draw(self) {{ View.paint(self) }}
}}

impl Text: View {{
  fn paint(self) {{ 1 }}
}}

impl Column[A: View, B: View]: View {{
  fn paint(self) {{ render(self.top) + render(self.rest) }}
}}

fn main() {{ dbg(render({view})) }}
"
    );
    try_lower_mono_off(&[("main.emel", &source)]).unwrap();
    // The next type is far larger, but was not made from the one before it.
    let source = "\
trait Stage {
  fn next(self) -> Int
}

fn advance[S: Stage](stage: S) -> Int uses {} { Stage.next(stage) }

fn eight[A](x: A) -> (A, A, A, A, A, A, A, A) { (x, x, x, x, x, x, x, x) }

type First[A](x: A)
type Second[A](x: A)

impl First[A]: Stage {
  fn next(self) { advance(Second(eight(eight(eight(eight((1, 2))))))) }
}

impl Second[A]: Stage {
  fn next(self) { 0 }
}

fn main() { dbg(advance(First(1))) }
";
    try_lower_mono_off(&[("main.emel", source)]).unwrap();
}

/// The type arguments of a call can be much larger than those of its caller without the call
/// being repeated at larger and larger types.
#[test]
fn a_large_change_of_type_can_have_an_end() {
    // Only two copies of stop: the large argument is the same on every subsequent call.
    let source = "\
fn eight[A](x: A) -> (A, A, A, A, A, A, A, A) { (x, x, x, x, x, x, x, x) }
fn stop[A](n: Int, x: A) -> Int uses {} {
  if n == 0 { 0 } else { 1 + stop(n - 1, eight(eight(eight(eight((1, 2)))))) }
}
fn main() { dbg(stop(2, 1)) }
";
    try_lower_mono_off(&[("main.emel", source)]).unwrap();

    // Once the fixed type is in the second position, moving it to the first one does not
    // make a type any larger. Wrapping it on the way adds only one List.
    let two = source
        .replace("stop[A](n: Int, x: A)", "stop[A, B](n: Int, a: A, b: B)")
        .replace("stop(n - 1, eight", "stop(n - 1, b, eight")
        .replace("stop(2, 1)", "stop(5, 1, 1)");
    try_lower_mono_off(&[("main.emel", &two)]).unwrap();
    let wrapped = two.replace("stop(n - 1, b,", "stop(n - 1, [b],");
    try_lower_mono_off(&[("main.emel", &wrapped)]).unwrap();
    let paired = two.replace("stop(n - 1, b,", "stop(n - 1, (b, b),");
    try_lower_mono_off(&[("main.emel", &paired)]).unwrap();

    // The same for a recursive field. Ring has only two instantiations, even for its display.
    let fixed = (0..4).fold("(Int, Int)".to_owned(), |t, _| {
        format!("({})", vec![t; 8].join(", "))
    });
    let source = format!(
        "enum Ring[A] {{\n  End\n  More(A, List[Ring[{fixed}]])\n}}\n\
         fn main() {{\n  x: Ring[Int] = End\n  dbg(x)\n  ()\n}}\n"
    );
    try_lower_mono_off(&[("main.emel", &source)]).unwrap();

    // Each implementation asks for one more copy of next, but no implementation recurs.
    let mut source = String::from(
        "\
trait Go {
  fn go(self) -> Int
}
fn next[A: Go](x: A) -> Int uses {} { 1 + Go.go(x) }
",
    );
    for i in 0..13 {
        source.push_str(&format!("type Stage{i}[A](x: A)\n"));
        let body = if i == 12 {
            "0".to_string()
        } else {
            format!("next(Stage{}((self, self)))", i + 1)
        };
        source.push_str(&format!(
            "impl Stage{i}[A]: Go {{ fn go(self) {{ {body} }} }}\n"
        ));
    }
    source.push_str("fn main() { dbg(next(Stage0(1))) }\n");
    try_lower_mono_off(&[("main.emel", &source)]).unwrap();

    // The two helpers also call each other along the way, through a different impl each time.
    let mut forwarded = source.replace("1 + Go.go(x)", "1 + forward(x)");
    forwarded.push_str("fn forward[A: Go](x: A) -> Int uses {} { Go.go(x) }\n");
    try_lower_mono_off(&[("main.emel", &forwarded)]).unwrap();
}

/// Tasks: TaskGroup's generic operation keeps its own type parameter, and start and attempt get
/// concrete types.
#[test]
fn tasks() {
    let m = mono(&lower_files(&[(
        "main.emel",
        "\
import Std.Task.{Task}
import Std.Exit.{Exit}
import Std.Deferred.{Deferred}

fn main() -> Int uses { Async } {
  with d = Deferred() {
    with s = Task.Group() {
      a = s.start(|| [1])
      b = s.start(|| 2)
      d.complete(\"x\")
      e = Exit.attempt(|| 3)
      List.length(a.join()) + b.join()
    }
  }
}
",
    )]));
    insta::assert_snapshot!(parts(&m, &["fn main(", "effect "]));
}

/// A generic function returning a closure over its argument function: inside the copy for a pure
/// argument, the closure takes no evidence table.
#[test]
fn closures_from_generic_functions() {
    let m = mono(&lower_files(&[(
        "main.emel",
        "\
effect Log {
  fn info(msg: String) -> ()
}

handler Quiet: Log {
  fn info(msg) { () }
}

fn compose[A, B, C](f: fn(A) -> B, g: fn(B) -> C) -> fn(A) -> C {
  |x| g(f(x))
}

fn main() {
  h = compose(|x| x + 1, |y| y * 2)
  dbg(h(1))
  with Quiet {
    k = compose(|x| { (use Log).info(\"x\")
      x }, |y| y)
    dbg(k(2))
  }
}
",
    )]));
    insta::assert_snapshot!(parts(&m, &["fn main(", "fn compose["]));
}

/// Roots that take no arguments and whose inferred types have type parameters are instantiated,
/// not skipped: `Never` for an ordinary type parameter (a test that joins a child that only
/// panics). A generic root that takes arguments (`List.map`) has no instantiation.
#[test]
fn generic_roots_are_instantiated() {
    let m = try_lower_off(
        &[(
            "main.emel",
            "import Std.Task.{Task}\n\
             fn child_defect() {\n\
               with tasks = Task.Group() {\n\
                 h = tasks.start(|| panic(\"child\"))\n\
                 h.join()\n\
               }\n\
             }\n\
             fn main() { 0 }\n",
        )],
        Roots::All,
    )
    .unwrap_or_else(|errors| panic!("{errors:#?}"));
    let find = |name: &str| {
        m.functions
            .iter()
            .find(|(_, f)| f.name.ends_with(name))
            .map(|(id, _)| id)
            .unwrap_or_else(|| panic!("{name} is lowered"))
    };
    let roots = [find("child_defect"), find("List.map")];
    for &r in &roots {
        let f = &m.functions[r];
        assert!(f.type_params > f.set_params.len(), "{} is generic", f.name);
    }
    let (out, copies) = monomorphize_from(&m, &roots);
    assert_monomorphic(&out);
    assert!(copies[1].is_none(), "List.map takes arguments");
    let child_defect = &out.functions[copies[0].unwrap()];
    assert!(child_defect.params.is_empty() && !child_defect.fails);
    assert_eq!(out.types[child_defect.ret], Type::Never);
}

/// Every function of the bundled core and std, as roots, monomorphizes to a module the verifier
/// accepts.
#[test]
fn every_core_function_monomorphizes() {
    let m = try_lower_off(&[("main.emel", "fn main() { 0 }\n")], Roots::All)
        .unwrap_or_else(|errors| panic!("{errors:#?}"));
    let roots: Vec<_> = m.functions.iter().map(|(id, _)| id).collect();
    let (out, new_roots) = monomorphize_from(&m, &roots);
    assert_monomorphic(&out);
    // Generic roots that take arguments have no instantiation; the others (generic or not) get
    // one each.
    for (&old, new) in roots.iter().zip(&new_roots) {
        let f = &m.functions[old];
        let inputs = f.params.len() - usize::from(m.takes_ev(old));
        assert_eq!(new.is_none(), f.type_params > 0 && inputs > 0, "{}", f.name);
    }
    let distinct: std::collections::HashSet<_> = new_roots.iter().flatten().collect();
    assert_eq!(distinct.len(), new_roots.iter().flatten().count());
}

/// Prints function counts and times for lowering and monomorphizing the program at
/// `EMELA_MONO_BENCH` (a path to an `.emel` file). Not a timing test: run it by hand with
/// `cargo test --release -p emela-core --test tests mono::measure -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, run by hand"]
fn measure() {
    let Some(path) = std::env::var_os("EMELA_MONO_BENCH") else {
        return;
    };
    let src = std::fs::read_to_string(&path).expect("EMELA_MONO_BENCH names a readable file");
    for roots in [Roots::Exported, Roots::All] {
        let start = std::time::Instant::now();
        let m = try_lower_off(&[("main.emel", &src)], roots).unwrap_or_else(|e| panic!("{e:?}"));
        let lowered = start.elapsed();
        let fn_roots: Vec<_> = match roots {
            Roots::All => m.functions.iter().map(|(id, _)| id).collect(),
            _ => m
                .functions
                .iter()
                .filter(|(_, f)| f.exported)
                .map(|(id, _)| id)
                .collect(),
        };
        let start = std::time::Instant::now();
        let (out, _) = monomorphize_from(&m, &fn_roots);
        let monomorphized = start.elapsed();
        let start = std::time::Instant::now();
        assert_monomorphic(&out);
        let verified = start.elapsed();
        let generic = m
            .functions
            .iter()
            .filter(|(_, f)| f.type_params > 0)
            .count();
        println!(
            "{roots:?}: functions {} before ({generic} generic), {} after; locals {} before, {} \
             after; types {} before, {} after",
            m.functions.len(),
            out.functions.len(),
            m.locals.len(),
            out.locals.len(),
            m.types.len(),
            out.types.len(),
        );
        println!(
            "{roots:?}: check + lower + verify {lowered:?}, monomorphize {monomorphized:?}, \
             verify_monomorphic {verified:?}"
        );
    }
}
