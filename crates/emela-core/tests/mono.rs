//! Tests for monomorphization (`emela_core::monomorphize`).

use crate::support;

use emela_core::{
    Module, Roots, Type, dump, monomorphize, monomorphize_from, monomorphize_traced,
    verify_monomorphic,
};
use support::{lower_files, try_lower_off};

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
/// the caller's `State[Int]` and `State[String]`, and `State.run`, a function written with the handler State, is copied per
/// state type.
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
        &[
            "fn main(",
            "fn modify[",
            "fn twice[",
            "fn both(",
            "fn Std.State.run[",
            "effect "
        ]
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
        Vec::<String>::new()
    );
}

/// An enum that contains itself at a different type argument (`Nest[List[T]]` in `Nest[T]`) with a
/// generic capability field (`use Cell[T]`), and a 9-step cyclic enum with `Queue[A]`, monomorphize
/// cleanly without adding synthetic type parameters to the enum (#1168).
#[test]
fn polymorphic_recursive_enum_with_capability_fields() {
    let src = "\
import Std.Queue.{Queue}

effect Cell[T] {
  fn get() -> T
}

enum Nest[T] {
  End(use Cell[T])
  More(Nest[List[T]])
}

enum Ring[A, B, C, D, E, F, G, H, I] {
  Stop(use Queue[A])
  Step(Ring[B, C, D, E, F, G, H, I, A])
}

handler Seven: Cell[Int] {
  fn get() { 7 }
}

handler Singleton: Cell[List[Int]] {
  fn get() { [42] }
}

fn main() {
  with c = Seven, s = Singleton, q = Queue(4) {
    a = End(c)
    a match {
      End(d) -> { _ = dbg(d.get()) }
      More(_) -> ()
    }
    b: Nest[Int] = More(End(s))
    b match {
      More(End(d)) -> { _ = dbg(d.get()) }
      _ -> ()
    }
    r: Ring[Int, Bool, String, Int, Bool, String, Int, Bool, String] = Stop(q)
    _ = dbg(r)
  }
}
";
    let m = mono(&lower_files(&[("main.emel", src)]));
    assert!(dump(&m).contains("End(handler Cell[A])"));
    assert!(dump(&m).contains("Stop(handler Std.Queue.Queue[A])"));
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

/// A `main` whose inferred type has a type parameter is instantiated at `Never` under its own name.
/// Lowering a trait function that takes a `Self` for `Never` leaves no call without an impl: the
/// function is never called.
#[test]
fn a_generic_main_is_instantiated_at_never() {
    let m = lower_files(&[("main.emel", "fn main() {\n  dbg(List.sort([]))\n}\n")]);
    insta::assert_snapshot!(parts(&mono(&m), &["fn main(", "fn Ord.compare["]));
    let roots: Vec<_> = (m.functions.iter())
        .filter(|(_, f)| f.exported)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(monomorphize_traced(&m, &roots).missing_impls, []);
}

/// The calls without an impl that monomorphizing the exported functions of `text` finds.
fn missing_impls(text: &str) -> Vec<(String, String)> {
    let m = lower_files(&[("main.emel", text)]);
    let roots: Vec<_> = (m.functions.iter())
        .filter(|(_, f)| f.exported)
        .map(|(id, _)| id)
        .collect();
    let out = monomorphize_traced(&m, &roots);
    assert_monomorphic(&out.module);
    out.missing_impls
}

/// `Never` has no impl of a trait it satisfies, which is an error only where the impl can be asked
/// for: not in what takes a value of `Never`, or of a type that needs one, not after a call that
/// never returns, and not in the `show` of an error that nothing fails with.
#[test]
fn an_impl_of_never_is_missing_only_where_it_can_be_called() {
    let decls = "\
trait Make {
  fn make() -> Self
  fn again(self) -> Self { Make.make() }
}

trait Work {
  fn work(self) -> Self
}

impl Never: Work {
  fn work(self) { Make.make() }
}

type Box[A](x: A, n: Int)

trait Tag {
  fn pair(p: (Self, Int)) -> Self
  fn box(b: Box[Self]) -> Self
}

error Bad

error Holds(x: Option[Never])

error Shown

impl Shown: Show {
  fn show(self) { missing() }
}

fn missing() -> Never { Make.make() }

fn hold() -> Int fails Holds { fail Holds(x: None) }

fn show_none(x: Never) -> Int fails Shown {
  _ = x
  fail Shown
}

fn show_one() -> Int fails Shown { fail Shown }

fn stop() -> Never fails Bad { fail Bad }

fn remake[A: Make](x: A) -> A {
  _ = x
  Make.make()
}

fn each[A: Make](xs: List[A]) -> List[A] { List.map(xs, |_| Make.make()) }

fn fill[A: Make](xs: List[A]) -> List[A] {
  xs match {
    []        -> []
    [_, ..ys] -> [Make.make(), ..fill(ys)]
  }
}

fn has[A: Make](x: Option[A]) -> Bool { [x, Some(Make.make())].length() > 0 }

fn guarded[A: Make](x: Option[A]) -> List[A] {
  x match {
    Some(_) where has(x) -> [Make.make()]
    _                    -> []
  }
}

fn after[A: Make]() -> List[A] fails Bad {
  x = (1, stop())
  _ = x
  [Make.make()]
}

fn beside[A: Make](n: Int) -> List[A] fails Bad {
  if n == 0 { (stop(), [Make.make()]) match { (_, xs) -> xs } } else {
    [stop(), Make.make(), ..[Make.make()]]
  }
}

fn shown[A: Make](x: Option[A]) -> List[A] fails Bad {
  _ = \"#{stop()} #{has(x)}\"
  []
}

fn compared[A: Make](x: Option[A]) -> List[A] fails Bad {
  _ = has(Some(stop())) == has(x)
  []
}

fn made[A: Make]() -> List[A] { [Make.make()] }

fn empty[A: Make](xs: List[A]) -> List[A] {
  xs match {
    [] -> [Make.make()]
    _  -> xs
  }
}

fn before[A: Make](xs: List[A]) -> List[A] fails Bad {
  _ = [Make.make(), ..xs]
  stop()
}

fn first[A: Make]() -> List[A] fails Bad {
  ([Make.make()], stop()) match { (xs, _) -> xs }
}

fn caught[A: Make]() -> List[A] { stop() escape { Bad -> [Make.make()] } }

fn either[A: Make](n: Int) -> List[A] {
  if n > 0 { [] } else { [Make.make()] }
}

fn both[A: Make](n: Int, x: Option[A]) -> Option[A] {
  _ = n > 0 && has(x)
  x
}
";
    let make = ("Make.make".to_owned(), "Never".to_owned());
    for (main, missing) in [
        ("List.map([], Work.work)", vec![]),
        ("List.map([], Make.again)", vec![]),
        ("List.map([], Tag.pair)", vec![]),
        ("List.map([], Tag.box)", vec![]),
        ("List.map([], remake)", vec![]),
        ("each([])", vec![]),
        ("fill([])", vec![]),
        ("guarded(None)", vec![]),
        ("after()", vec![]),
        ("beside(0)", vec![]),
        ("shown(None)", vec![]),
        ("compared(None)", vec![]),
        ("hold() escape { Holds(Some(_)) -> missing() }", vec![]),
        ("List.map([], show_none)", vec![]),
        ("made()", vec![make.clone()]),
        ("empty([])", vec![make.clone()]),
        ("before([])", vec![make.clone()]),
        ("first()", vec![make.clone()]),
        ("caught()", vec![make.clone()]),
        ("either(0)", vec![make.clone()]),
        ("both(0, None)", vec![make.clone()]),
        (
            "hold() escape { Holds(None) -> missing() }",
            vec![make.clone()],
        ),
        ("show_one()", vec![make]),
    ] {
        let text = format!("{decls}\nfn main() {{\n  {main}\n}}\n");
        assert_eq!(missing_impls(&text), missing, "{main}");
    }
}

/// A type has values if one can be made in finitely many steps, whatever holds what and whichever
/// type is looked at first. The program makes the values in `made`, at other types.
#[test]
fn which_types_need_a_value_of_never() {
    let chain = "enum Chain[A] {\n  Link(Chain[A])\n  End(A)\n}\n";
    let ended = "enum Chain[A] {\n  Link(Chain[A])\n  End(A)\n  Empty\n}\n";
    let even = "enum Even[A] {\n  Even(Odd[A])\n  Zero\n}\n\nenum Odd[A] {\n  Odd(Even[A])\n}\n";
    let boxed = "type Box[A](x: A)\n";
    // Holds itself with ever larger arguments.
    let grown = "enum Tree[A] {\n  Branch(Tree[List[A]], Tree[Option[A]])\n  Leaf(A)\n}\n";
    // Need a value of `Never` too. The target makes values of them.
    let given = "@external(c, \"./host.c\", \"tree\")\nfn given() -> List[Tree[Int]]\n";
    let first = format!("enum Tree[A] {{\n  Branch(Never, Tree[List[A]])\n}}\n\n{given}");
    let last = format!("enum Tree[A] {{\n  Branch(Tree[List[A]], Never)\n}}\n\n{given}");
    for (decls, made, ty, has_values) in [
        (chain, "Link(End(1))", "Chain[A]", false),
        (chain, "Link(End(1))", "(Int, Chain[(A, Int)])", false),
        (chain, "Link(End(None))", "Chain[Option[A]]", true),
        (ended, "[Link(End(1)), Empty]", "Chain[A]", true),
        (even, "Even(Odd(Zero))", "Even[A]", true),
        (even, "Even(Odd(Zero))", "(Even[A], Odd[A])", true),
        (even, "Even(Odd(Zero))", "(Odd[A], Even[A])", true),
        (boxed, "Box(Box(1))", "Box[Box[Box[Box[A]]]]", false),
        (boxed, "Box(|x: Int| x)", "Box[fn(A) -> A]", true),
        (grown, "Branch(Leaf([1]), Leaf(None))", "Tree[A]", true),
        (&first, "given()", "Tree[A]", false),
        (&last, "given()", "Tree[A]", false),
    ] {
        let text = format!(
            "trait Make {{\n  fn make() -> Self\n}}\n\n{decls}\n\
             fn remake[A: Make](x: {ty}) -> A {{\n  _ = x\n  Make.make()\n}}\n\n\
             fn main() {{\n  _ = {made}\n  List.map([], remake)\n}}\n"
        );
        assert_eq!(!missing_impls(&text).is_empty(), has_values, "{decls}{ty}");
    }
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
  fn sleep(ms) { ms }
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

/// Tasks: Tasks's generic operation keeps its own type parameter, and start and attempt get
/// concrete types.
#[test]
fn tasks() {
    let m = mono(&lower_files(&[(
        "main.emel",
        "\
import Std.Task.{Task, Tasks}
import Std.Exit.{Exit}
import Std.Queue.{Queue}

fn main() -> Int uses { Async } {
  with d = Queue(capacity: 1) {
    with s = Tasks() {
      a = s.start(|| [1])
      b = s.start(|| 2)
      d.try_offer(\"x\")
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
            "import Std.Task.{Task, Tasks}\n\
             fn child_defect() {\n\
               with tasks = Tasks() {\n\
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

/// Monomorphizing trait calls on a type with error and effect set type parameters binds the
/// impl's set parameters from `Self` and verifies cleanly (issue #1132).
#[test]
fn impl_with_set_type_params() {
    let m = try_lower_off(
        &[(
            "main.emel",
            r##"
error Timeout

effect Clock {
  suspend fn tick() -> ()
}

trait Describe {
  fn describe(self) -> String
}

trait Runner {
  fn with_fn[E2](self, f: fn() -> () fails E2) -> () fails E2
}

type Job[E](name: String, run: fn() -> () fails E)

impl Job[E]: Describe {
  fn describe(self) { self.name }
}

impl Job[E]: Runner {
  fn with_fn(self, f) { f() }
}

type Server[A, E, R](meta: A, run: fn() -> () fails E uses { R })

impl Server[A: Show, E, R]: Show {
  fn show(self) { "#{self.meta}" }
}

fn call_generic[T: Describe](x: T) -> String { x.describe() }

fn main() -> String {
  job = Job(name: "a", run: || fail Timeout)
  a = job.describe()
  b = call_generic(job)
  _ = job.with_fn(|| fail Timeout) escape { Timeout -> () }
  srv = Server(meta: 42, run: || {
    (use Clock).tick()
    fail Timeout
  })
  _ = dbg(srv)
  "#{a}-#{b}-#{srv}"
}
"##,
        )],
        Roots::Exported,
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    let main = m
        .functions
        .iter()
        .find(|(_, f)| f.exported)
        .map(|(id, _)| id)
        .unwrap();
    let (out, _) = monomorphize_from(&m, &[main]);
    assert_monomorphic(&out);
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
