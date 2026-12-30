//! Snapshot tests for converting type expressions (`TyTable::lower`).
//!
//! For each top-level fn of one module (`main.emel`), prints the declared type (`Signatures`) as
//! `∀ A. fn(List[A]) -> Option[A]`, quantifying the fn's type parameters.

use crate::common;

use emela_resolve::hir::DefKind;

use common::render_signatures;

/// Test fns write a return type and `uses {}`; fns without them get no declared type and are not
/// shown (spec 9.3).
fn run(src: &str) -> String {
    render_signatures(src, false, |program, def| {
        program.defs[def].kind == DefKind::Fn
    })
}

#[test]
fn smoke() {
    insta::assert_snapshot!(run("fn f(x: Int) -> Int uses {} { x }\n"));
}

#[test]
fn builtin_types() {
    insta::assert_snapshot!(run(r#"
fn prims(a: Int, b: Int64, c: Float, d: String, e: Bool) -> () uses {} { todo() }
fn never() -> Never uses {} { todo() }
fn tuple(p: (Int, String)) -> (Int, (Bool, Float)) uses {} { todo() }
fn func(f: fn(Int, String) -> Bool) -> fn() -> () fails {} uses {} uses {} { todo() }
fn list(xs: List[Int]) -> List[List[String]] uses {} { todo() }
"#));
}

#[test]
fn declared_types() {
    insta::assert_snapshot!(run(r#"
type User(id: Int, name: String)
type Pair[A, B](first: A, second: B)
enum Shape {
  Circle(radius: Float)
  Empty
}
error NotFound(id: Int)

fn user(u: User) -> Pair[User, Shape] uses {} { todo() }
fn option(x: Option[Int]) -> Option[Option[String]] uses {} { todo() }
fn err(e: NotFound) -> NotFound uses {} { todo() }
"#));
}

#[test]
fn type_params() {
    insta::assert_snapshot!(run(r#"
fn id[A](x: A) -> A uses {} { x }
fn swap[A, B](p: (A, B)) -> (B, A) uses {} { todo() }
fn map[A, B](xs: List[A], f: fn(A) -> B) -> List[B] uses {} { todo() }
"#));
}

#[test]
fn wrong_type_arg_count() {
    insta::assert_snapshot!(run(r#"
type Pair[A, B](first: A, second: B)

fn too_many(x: List[Int, Int]) -> Int[String] uses {} { todo() }
fn too_few(x: List) -> Option uses {} { todo() }
fn pair(p: Pair[Int]) -> Bool[Int] uses {} { todo() }
fn param[Item](x: Item[Int]) -> Int uses {} { todo() }
"#));
}

#[test]
fn errors_do_not_cascade() {
    insta::assert_snapshot!(run(r#"
fn undefined(x: Nope) -> List[Nope] uses {} { todo() }
"#));
}

/// Declarations referenced by a function field may come later in the
/// file. Their hidden sets must be known when lowering the field.
#[test]
fn a_function_field_can_return_a_later_capability_bearing_type() {
    use emela_types::TyTable;
    let src = r#"effect Store {}
type Factory(open: fn() -> Session)
type Session(storage: use Store)
"#;
    let (p, module, errors) = common::resolve_main(src);
    assert_eq!(errors, []);
    let table = TyTable::new(&p);
    let def = |name: &str| {
        p.defs
            .iter()
            .find(|(_, d)| {
                d.name == name
                    && d.kind == DefKind::Type
                    && d.module == emela_resolve::hir::DefModule::Source(module)
            })
            .unwrap()
            .0
    };
    for name in ["Session", "Factory"] {
        let caps = table
            .decl_caps(def(name))
            .unwrap_or_else(|| panic!("missing capability for {name}"));
        let [tag] = caps.hidden_effects(0).unwrap() else {
            panic!("expected one effect")
        };
        assert_eq!(p.defs[tag.def].name, "Store");
        assert_eq!(caps.hidden_effects(1), None);
    }
}
