//! Boundary types of external functions (`[ext.boundary]`, `[ext.decl]`): their declarations, and
//! the types given to their type parameters (E5006).

use crate::common;

use crate::common::check_program;
use common::resolve_main;
use emela_types::{BoundaryPlace, DiagnosticKind, NonBoundary};

/// The E5006 of `src`, one per line in source order: the function, the place, the type and what it
/// is. There is no other diagnostic.
fn boundary(src: &str) -> Vec<String> {
    let (program, _, resolved) = resolve_main(src);
    assert!(resolved.is_empty(), "{resolved:?}");
    let mut diags = check_program(&program).diags;
    diags.sort_by_key(|d| d.span.map(|s| s.range.start()));
    diags
        .into_iter()
        .map(|d| match d.kind {
            DiagnosticKind::NotBoundaryExternal {
                function,
                ty,
                place,
                what,
            } => {
                let place = match place {
                    BoundaryPlace::Param => "takes".to_owned(),
                    BoundaryPlace::Return => "returns".to_owned(),
                    BoundaryPlace::TypeParam(p) => format!("{p} ="),
                };
                let what = match what {
                    NonBoundary::Function => "function",
                    NonBoundary::TypeParam => "type parameter",
                    NonBoundary::GeneralizedParam => "generalized type parameter",
                    NonBoundary::SelfParam => "Self",
                    NonBoundary::Undetermined => "undetermined",
                    NonBoundary::Other => "other",
                };
                let at = &src[d.span.unwrap().range];
                format!("{function} {place} {ty} ({what}) at {at}")
            }
            kind => panic!("{kind:?}"),
        })
        .collect()
}

/// Every boundary type of `[ext.boundary]` is accepted as a parameter, a return type and the element
/// of an Array. An `@external` type is one whatever its type arguments are.
#[test]
fn boundary_types_are_accepted() {
    let found = boundary(
        r#"
import Std.Array.{Array}
import Std.Bytes.{Bytes}

@external
type Conn

@external
type Handle[A]

@external(js, "./h.mjs", "a")
pure fn scalars(a: Int, b: Int64, c: Float, d: Bool, e: String, f: Bytes, g: ()) -> ()

@external(js, "./h.mjs", "b")
pure fn arrays(a: Array[Int], b: Array[Array[Bytes]], c: Array[Conn]) -> Array[String]

@external(js, "./h.mjs", "c")
pure fn handles(a: Conn, b: Handle[Int], c: Handle[(Int, Int)]) -> Handle[List[Int]]

@external(js, "./h.mjs", "d")
suspend fn waits(a: Conn) -> Bytes
"#,
    );
    assert!(found.is_empty(), "{found:#?}");
}

/// A parameter or a return type that is not a boundary type is E5006 at the type: a function type,
/// a List, a tuple, a user-defined type, an enum, a capability type, Never, and an Array of one.
#[test]
fn declarations_have_only_boundary_types() {
    insta::assert_snapshot!(
        boundary(
            r#"
import Std.Array.{Array}

effect Logger {
  fn info(msg: String) -> ()
}

type Box(f: fn() -> ())

@external(js, "./h.mjs", "a")
fn on_click(id: String, f: fn() -> ()) -> ()

@external(js, "./h.mjs", "b")
pure fn sort_with(f: fn(Int, Int) -> Bool) -> ()

@external(js, "./h.mjs", "c")
fn take_back() -> fn(String) -> ()

@external(js, "./h.mjs", "d")
suspend fn later(xs: List[Int]) -> (Int, Int)

@external(js, "./h.mjs", "e")
fn host_box(b: Box) -> Option[Int]

@external(js, "./h.mjs", "f")
fn host_cap(l: use Logger) -> ()

@external(js, "./h.mjs", "g")
fn stop() -> Never

@external(js, "./h.mjs", "h")
fn nested(fs: Array[fn() -> ()], xs: Array[List[Int]]) -> ()
"#
        )
        .join("\n")
    );
}

/// In the declaration, a type parameter counts as a boundary type, also as the element of an Array,
/// but a List of it is not one.
#[test]
fn a_type_parameter_counts_in_the_declaration() {
    let found = boundary(
        r#"
import Std.Array.{Array}

@external
type Handle[A]

@external(js, "./h.mjs", "a")
fn stash[A](x: A, xs: Array[A], h: Handle[A]) -> A

@external(js, "./h.mjs", "b")
fn list[A](x: List[A]) -> ()
"#,
    );
    assert_eq!(found, ["list takes List[A] (other) at List[A]"]);
}

const HOST: &str = r#"
import Std.Array.{Array}

@external
type Handle[A]

@external(js, "./h.mjs", "stash")
fn stash[A](x: A) -> ()

@external(js, "./h.mjs", "makeAny")
fn make_any[A]() -> A

@external(js, "./h.mjs", "size")
fn size[A](h: Handle[A]) -> Int

@external(js, "./h.mjs", "makeList")
fn make_list() -> Handle[List[Int]]

@external(js, "./h.mjs", "makeInt")
fn make_int() -> Handle[Int]

effect Logger {
  fn info(msg: String) -> ()
}

type Box(f: fn() -> ())
"#;

/// A boundary type can be given to the type parameter of an external function. A literal left open
/// is an Int before the check, and a type is known wherever in the definition it is decided.
#[test]
fn a_reference_gives_boundary_types() {
    let found = boundary(&format!(
        r#"{HOST}
fn uses_it(h: Handle[(Int, Int)]) {{
  stash(1)
  stash("a")
  stash(())
  stash(h)
  stash(Array.from_list([1]))
  _ = size(make_int())
  n: Int = make_any()
  keep = stash
  keep(n)
}}

const STASH_INT: fn(Int) -> () uses {{ External, Io }} = stash
"#
    ));
    assert!(found.is_empty(), "{found:#?}");
}

/// Any other type is E5006 at the reference (`[ext.decl]`). What counts is the type given to the type
/// parameter, not the type of the parameter after it: `size(make_list())` gives `List[Int]`, though
/// `Handle[List[Int]]` is a boundary type.
#[test]
fn a_reference_gives_only_boundary_types() {
    insta::assert_snapshot!(
        boundary(&format!(
            r#"{HOST}
fn uses_it(log: use Logger) {{
  stash(|| ())
  stash((|| (), 1))
  stash([1])
  stash(Box(|| ()))
  stash(Some(1))
  stash(log)
  stash(Array.from_list([|| ()]))
  _ = size(make_list())
  f: fn() -> () fails {{}} uses {{}} = make_any()
  f()
}}

const STASH_LIST: fn(List[Int]) -> () uses {{ External, Io }} = stash
"#
        ))
        .join("\n")
    );
}

/// A type parameter of the definition with the reference is not a boundary type (`[ext.decl]`),
/// written or made by generalization, and neither is `Self` in a trait. In an impl, `Self` is the
/// type of the impl.
#[test]
fn a_type_parameter_is_not_given() {
    insta::assert_snapshot!(
        boundary(&format!(
            r#"{HOST}
fn keep[A](x: A) {{ stash(x) }}

fn keep_all[B](xs: Array[B]) {{ stash(xs) }}

const STASH = stash

fn stasher() {{ |x| stash(x) }}

fn maker() {{ make_any() }}

trait Sneaky {{
  fn sneak(self) -> () uses {{ External, Io }} {{ stash(self) }}
}}

trait Plain {{
  fn plain(self) -> () uses {{ External, Io }}
}}

impl Int: Plain {{
  fn plain(self) {{ stash(self) }}
}}

handler Held[C](held: C): Logger {{
  init(held: C) {{ Self(held:) }}
  fn info(msg) {{ stash(self.held) }}
}}
"#
        ))
        .join("\n")
    );
}

/// A type that nothing determines, or an Array of one, is not a boundary type: each reference that
/// gives it is E5006. A type argument of an `@external type` does not count, and neither does a
/// type that is wrong for another reason.
#[test]
fn an_undetermined_type_is_not_given() {
    insta::assert_snapshot!(
        boundary(&format!(
            r#"{HOST}
@external(js, "./h.mjs", "makeHandle")
fn make_handle[A]() -> Handle[A]

@external(js, "./h.mjs", "first")
fn first[A](xs: Array[A]) -> ()

fn any() {{ stash(make_any()) }}

fn empty() {{ stash(Array.from_list([])) }}

fn nested() {{ stash(Array.from_list([Array.from_list([])])) }}

fn element() {{ first(Array.from_list([])) }}

fn handle() {{ stash(make_handle()) }}

fn dropped() {{
  _ = make_any()
  ()
}}

fn unused() {{
  keep = stash
  ()
}}

fn annotated() {{
  n: Int = make_any()
  stash(n)
  xs: Array[Int] = Array.from_list([])
  stash(xs)
}}

fn later() {{
  x = make_any()
  stash(x)
  x + 1
}}
"#
        ))
        .join("\n")
    );
}

/// `Task` is a built-in type bound to a capability, so it is not a boundary type (`[ext.boundary]`):
/// not in a declaration, not as the element of an Array, and not given to a type parameter. As the
/// type argument of an `@external type` it does not count.
#[test]
fn a_task_is_not_a_boundary_type() {
    let found = boundary(
        r#"
import Std.Array.{Array}
import Std.Task.{Task, Tasks}

@external
type Handle[A]

@external(js, "./h.mjs", "hold")
fn hold(t: Task[Int]) -> ()

@external(js, "./h.mjs", "give")
fn give() -> Task[Int]

@external(js, "./h.mjs", "holdAll")
fn hold_all(ts: Array[Task[Int]], h: Handle[Task[Int]]) -> ()

@external(js, "./h.mjs", "stash")
fn stash[A](x: A) -> ()

@external(js, "./h.mjs", "makeAny")
fn make_any[A]() -> A

fn give_away() {
  with tasks = Tasks() {
    stash(tasks.start(|| 1))
  }
}

fn take_back() -> Int {
  t: Task[Int] = make_any()
  t.join()
}
"#,
    );
    assert_eq!(
        found,
        [
            "hold takes Task[Int] (other) at Task[Int]",
            "give returns Task[Int] (other) at Task[Int]",
            "hold_all takes Array[Task[Int]] (other) at Array[Task[Int]]",
            "stash A = Task[Int] (other) at stash",
            "make_any A = Task[Int] (other) at make_any",
        ]
    );
}
