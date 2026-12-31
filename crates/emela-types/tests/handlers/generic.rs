//! Handlers with type parameters (`[effect.handler]`, `[effect.with]`, `[effect.layer]`,
//! `[effect.label]`, `[type.rules]`). Checks where the type arguments of an item are inferred
//! from, that they are written where they cannot be inferred (E4107), and the errors of the
//! declaration (E4009, E1213, E4013, E3001) and of the item (E3101, E3302).
//!
//! The output shows declared types, local variable types, handler dependencies, the type
//! arguments of each item of a `with` and of a layer, diagnostics of `main.emel`, and expressions
//! with a non-empty R.

use crate::common;

use std::fmt::Write;

use crate::common::check_program_with;
use emela_resolve::hir::{DefKind, DefModule, ExprKind};
use emela_types::CheckOptions;

use common::{resolve_main, write_diagnostics};

fn render(src: &str) -> String {
    let (program, module, resolve_diagnostics) = resolve_main(src);
    let in_main =
        |def: emela_resolve::hir::DefId| program.defs[def].module == DefModule::Source(module);
    let types = check_program_with(&program, &CheckOptions::default());
    let cons = &types.ty_table.cons;

    let mut out = String::new();
    for (def, data) in program.defs.iter() {
        if !in_main(def) || data.kind != DefKind::Fn {
            continue;
        }
        match types.sigs.get(def) {
            Some(sig) => writeln!(out, "{}: {}", data.name, sig.scheme.display(cons)).unwrap(),
            None => writeln!(out, "{}: <no type>", data.name).unwrap(),
        }
        for (local, ty) in types.locals.iter() {
            if types.local_owner.get(local) == Some(&def) {
                let name = &program.locals[local].name;
                writeln!(out, "  {name}: {}", ty.display(cons)).unwrap();
            }
        }
    }
    for (def, row) in types.handler_uses.iter() {
        if in_main(def) {
            let name = &program.defs[def].name;
            writeln!(
                out,
                "handler {name}: use {}",
                row.display_effects(cons, &[])
            )
            .unwrap();
        }
    }
    let show = |args: &[emela_types::Ty]| -> String {
        let args: Vec<String> = args.iter().map(|t| t.display(cons).to_string()).collect();
        args.join(", ")
    };
    let mut withs: Vec<_> = types
        .with_ty_args
        .iter()
        .filter(|(expr, _)| program.exprs[*expr].span.module == module)
        .collect();
    withs.sort_by_key(|(expr, _)| program.exprs[*expr].span.range.start());
    for (expr, items) in withs {
        let ExprKind::With { handlers, .. } = &program.exprs[expr].kind else {
            continue;
        };
        for (item, args) in handlers.iter().zip(items) {
            if args.is_empty() {
                continue;
            }
            let range = item.span.range;
            let text = &src[usize::from(range.start())..usize::from(range.end())];
            writeln!(out, "item {text}: [{}]", show(args)).unwrap();
        }
    }
    for (layer, members) in types.layer_ty_args.iter() {
        if !in_main(layer) {
            continue;
        }
        for (i, args) in members.iter().enumerate() {
            if !args.is_empty() {
                let name = &program.defs[layer].name;
                writeln!(out, "layer {name} #{i}: [{}]", show(args)).unwrap();
            }
        }
    }
    for d in &resolve_diagnostics {
        writeln!(out, "resolve: {d}").unwrap();
    }
    write_diagnostics(&mut out, src, cons, &types.diags, module);

    let mut rows: Vec<_> = types
        .effects
        .iter()
        .filter(|(_, row)| !row.is_empty())
        .filter_map(|(expr, row)| {
            let span = program.exprs[expr].span;
            (span.module == module).then_some((span.range, row))
        })
        .collect();
    rows.sort_by_key(|(range, _)| (range.start(), std::cmp::Reverse(range.end())));
    out.push_str("--- R\n");
    for (range, row) in rows {
        let text = &src[usize::from(range.start())..usize::from(range.end())];
        let text = text.replace('\n', " ");
        writeln!(out, "{text}: {}", row.display_effects(cons, &[])).unwrap();
    }
    out
}

const REPO: &str = r#"
import Std.State.{State}

type UserId(n: Int) derive Eq
type User(name: String)

effect Repo[K, V] {
  fn find(key: K) -> Option[V]
  fn save(key: K, value: V) -> ()
}

handler InMemoryRepo[K: Eq, V]: Repo[K, V] {
  fn find(key) {
    st <- State[List[(K, V)]]
    List.find(st.get(), |(k, _)| k == key) |> Option.map(|(_, v)| v)
  }

  fn save(key, value) {
    st <- State[List[(K, V)]]
    st.update(|xs| [(key, value), ..xs])
  }
}

handler Constant[S](value: S): State[S] {
  init(value: S) { Self(value:) }

  fn get() { self.value }
  fn set(value) { () }
  fn update(f) { () }
}

handler Pass[S]: State[S] {
  fn get() {
    state <- State[S]
    state.get()
  }
  fn set(value) {
    state <- State[S]
    state.set(value)
  }
  fn update(f) {
    state <- State[S]
    state.update(f)
  }
}
"#;

fn repo(rest: &str) -> String {
    render(&format!("{REPO}{rest}"))
}

/// The declaration (`[effect.handler]`): the type parameters are visible in the fields, the
/// effects, init and the operation bodies; a bound's functions can be called; `self` has the type
/// of the handler applied to them; the requirements keep them.
#[test]
fn declaration() {
    insta::assert_snapshot!(repo(""));
}

/// The type arguments of an item are inferred from the arguments of init, from the R of the
/// body, from the requirements of the other items of the same `with`, from how `x` is used, and
/// from what the outside provides; or written (`[effect.with]`). `provides(H)` and `requires(H)`
/// are instantiated (`[type.rules]`).
#[test]
fn items_of_with() {
    insta::assert_snapshot!(repo(
        r#"
fn count() -> Int uses { State[Int] } {
  state <- State[Int]
  state.get()
}

fn names() -> List[String] uses { State[List[String]] } {
  state <- State[List[String]]
  state.get()
}

fn repo_test() -> Option[User] uses { Repo[UserId, User] } {
  repo <- Repo[UserId, User]
  repo.find(UserId(n: 1))
}

handler UserService: Logger {
  fn info(msg) {
    repo <- Repo[UserId, User]
    _ = repo.find(UserId(n: 1))
    ()
  }
}

effect Logger {
  fn info(msg: String) -> ()
}

fn log() -> () uses { Logger } {
  logger <- Logger
  logger.info("a")
}

fn from_init() { with Constant(value: 0) { count() } }

fn from_body() { State.run([], || with InMemoryRepo { repo_test() }) }

fn written() { State.run([], || with repo = InMemoryRepo[UserId, User] { repo.find(UserId(n: 1)) }) }

fn from_other_item() { State.run([], || with InMemoryRepo, UserService { log() }) }

fn from_binding() -> String { with x = Constant(value: "a") { x.get() } }

fn from_use() -> Int { with x = Pass { x.get() + 1 } }

fn from_outside() -> (Int, List[String]) { State.run(["a"], || with Pass { names() }) |> |(_, s)| (0, s) }

fn written_with_args() { with Constant[Int](value: 0) { count() } }
"#
    ));
}

/// A type argument left as a variable that appears in the type of the enclosing declaration is
/// generalized with it (`[effect.with]`).
#[test]
fn generalized() {
    insta::assert_snapshot!(repo(
        r#"
fn peek() { with x = Pass { x.get() } }

fn use_peek() -> Int uses { State[Int] } { peek() }
"#
    ));
}

/// Type arguments that are not determined are E4107: nothing determines them, two effects of
/// the body fit, or the item may override another item of the same `with`. A bound item provides
/// nothing by name (`[effect.with]`): neither of the last two applies to it, and its type
/// arguments come from how its capability is used.
#[test]
fn not_determined() {
    insta::assert_snapshot!(repo(
        r#"
handler Fixed: State[Int] {
  fn get() { 0 }
  fn set(value) { () }
  fn update(f) { () }
}

handler Empty[A]: State[List[A]] {
  fn get() { [] }
  fn set(value) { () }
  fn update(f) { () }
}

fn ints() -> List[Int] uses { State[List[Int]] } {
  state <- State[List[Int]]
  state.get()
}

fn strings() -> List[String] uses { State[List[String]] } {
  state <- State[List[String]]
  state.get()
}

handler Blank[A](xs: List[A]): Logger {
  init() { Self(xs: []) }
  fn info(msg) { () }
}

effect Logger {
  fn info(msg: String) -> ()
}

fn nothing() { with Pass { () } }

fn unknown() { with Blank() { () } }

fn declared() -> () uses { State[Int] } { with Pass { () } }

fn two_fit() { with Empty { (ints(), strings()) } }

fn may_override() {
  state <- State[Int]
  with Fixed, Pass { state.get() }
}

fn written_override() {
  state <- State[Int]
  with Fixed, Pass[Int] { state.get() }
}

fn init_narrows() { with Constant(value: [1]) { (ints(), strings()) } }

fn bound_two_fit() {
  with x = Empty {
    x.set(["s"])
    (ints(), strings())
  }
}

fn bound_may_override() { with Fixed, x = Pass { x.get() + 1 } }
"#
    ));
}

/// The elements of a set have no order, also inside a type argument: `both` has one effect.
#[test]
fn sets_in_another_order() {
    insta::assert_snapshot!(repo(
        r#"
fn count_first() -> () uses { State[Int], State[String] } { () }

fn text_first() -> () uses { State[String], State[Int] } { () }

fn put[A](value: A) -> () uses { State[A] } {
  state <- State[A]
  state.set(value)
}

fn both() {
  put(count_first)
  put(text_first)
}

fn provided() { with Pass { both() } }
"#
    ));
}

/// The items of a layer determine their type arguments from the arguments of init, or write
/// them (`[effect.layer]`); otherwise E4107.
#[test]
fn layers() {
    insta::assert_snapshot!(repo(
        r#"
layer AppTest {
  InMemoryRepo[UserId, User]
  Constant(value: 0)
}

layer Missing {
  InMemoryRepo
}

fn count() -> Int uses { State[Int] } {
  state <- State[Int]
  state.get()
}

fn main() { State.run([], || with AppTest() { count() }) }
"#
    ));
}

/// A layer whose item has undetermined type arguments (E4107) is opened by a definition of a
/// later group: the error is reported once, at the layer.
#[test]
fn opened_layer_not_determined() {
    insta::assert_snapshot!(repo(
        r#"
layer Empty {
  Constant(value: [])
}

fn main() { with Empty() { () } }
"#
    ));
}

/// The right of `by` (`[effect.label]`): type arguments can be written, and are inferred from the
/// arguments of init and from the underlying effect of the label.
#[test]
fn labels() {
    insta::assert_snapshot!(repo(
        r#"
effect Hits of State[Int]

effect Names of State[List[String]]

fn hits() -> Int uses { Hits } {
  hits2 <- Hits
  hits2.get()
}

fn names() -> List[String] uses { Names } {
  names2 <- Names
  names2.get()
}

fn from_label() { State.run(0, || with Hits by Pass { hits() }) }

fn written() { with Hits by Constant[Int](value: 0) { hits() } }

fn from_init() { with Names by Constant(value: ["a"]) { names() } }
"#
    ));
}

/// Errors in the declaration: a type parameter used as a set (E4009), one that appears in none
/// of the effects, fields and init parameters (E4013), type parameters on an inner handler
/// (E1213), and building the value with other type arguments in init (E3001).
#[test]
fn declaration_errors() {
    insta::assert_snapshot!(render(
        r#"
import Std.State.{State}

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

handler AsSet[E]: State[fn() -> () fails E] {
  fn get() { || () }
  fn set(value) { () }
  fn update(f) { () }
}

handler Recording[A]: Logger {
  fn info(msg) {
    st <- State[List[A]]
    ()
  }
}

handler Nowhere[A]: Logger {
  fn info(msg) { () }
}

handler InInit[A]: Logger {
  init(x: A) { Self }
  fn info(msg) { () }
}

handler Memory[S](value: S): State[S] {
  init(value: S) { Self(value: 1) }
  fn get() { self.value }
  fn set(value) { () }
  fn update(f) { () }
}

handler Outer[S](value: S): Files {
  init(value: S) { Self(value:) }
  fn exists(path) { True }
  handler Open[T](path: String): ReadFile {
    init(path: String) { Self(path:) }
    fn read() { self.path }
  }
}

handler Sees[S](value: S): Files {
  init(value: S) { Self(value:) }
  fn exists(path) { True }
  handler Open(path: String): ReadFile {
    init(path: String) {
      none: Option[S] = None
      Self(path:)
    }
    fn read() { self.path }
  }
}

handler Generic: State {
  fn get() { 0 }
  fn set(value) { () }
  fn update(f) { () }
}
"#
    ));
}

/// Errors at an item: type arguments on a handler without type parameters, or a wrong number of
/// them (E3101), and unmet bounds (E3302).
#[test]
fn item_errors() {
    insta::assert_snapshot!(repo(
        r#"
handler Fixed: State[Int] {
  fn get() { 0 }
  fn set(value) { () }
  fn update(f) { () }
}

type Opaque(n: Int)

fn not_generic() { with Fixed[Int] { () } }

fn too_many() {
  state <- State[Int]
  with Pass[Int, String] { state.get() }
}

fn unbound() { State.run([], || with InMemoryRepo[Opaque, User] { () }) }

fn mismatch() { with Constant[Int](value: "a") { () } }
"#
    ));
}

/// A handler with type parameters and a `with` that lists it in the same group of definitions
/// that refer to each other: its requirements are not solved yet when the item is inferred, and
/// are placed with the item's type arguments once solved (`[type.rules]`).
#[test]
fn same_group() {
    insta::assert_snapshot!(render(
        r#"
import Std.State.{State}

handler Pass[S]: State[S] {
  fn get() {
    _ = helper()
    st <- State[S]
    st.get()
  }

  fn set(value) {
    st <- State[S]
    st.set(value)
  }

  fn update(f) {
    st <- State[S]
    st.update(f)
  }
}

fn helper() -> Int {
  (n, _) = State.run(1, || with x = Pass { 0 })
  n
}

fn outside() -> Int { helper() }
"#
    ));
}
