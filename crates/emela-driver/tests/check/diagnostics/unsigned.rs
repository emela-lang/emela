//! What a module sees of the unsigned integer types (Experimental `unsigned-int`) with and without
//! the feature (`[intro.experimental]`, `[data.basic]`, `[api.std.shape]`).

use emela_driver::{Typecheck, render};

use super::check_files;

/// The diagnostics of `src` as `app/src/main.emel` of a project whose `Pome.toml` is `manifest`.
fn rendered(manifest: &str, src: &str) -> String {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[("app/Pome.toml", manifest), ("app/src/main.emel", src)],
        "app",
        &mut frontend,
    );
    render(&analysis.diagnostics, &analysis.sources, false)
}

const ENABLED: &str = "[experimental]\nunsigned-int = true\n";

/// A match on `Shape` that names every variant but the unsigned ones.
const SHAPE_MATCH: &str = r#"fn kind(s: Shape) -> String {
  s match {
    Shape.Bool -> "Bool"
    Shape.Int -> "Int"
    Shape.Int64 -> "Int64"
    Shape.Float -> "Float"
    Shape.String -> "String"
    Shape.Bytes -> "Bytes"
    Shape.Any -> "Dynamic"
    Shape.List(_) -> "List"
    Shape.Option(_) -> "Option"
    Shape.Map(key: _, value: _) -> "Map"
    Shape.Record(name:, fields: _) -> name
    Shape.Variants(name:, variants: _) -> name
    Shape.Ref(name) -> name
    Shape.Named(name:, shape: _) -> name
    Shape.Annotated(shape: _, notes: _) -> "annotated"
  }
}
"#;

/// Without the feature, the Prelude types, the core modules `UInt8`, `UInt` and `UInt64`, the
/// functions of `Std.Dynamic` and `Std.Dynamic.Number` for them, and the variants of `Shape` are
/// not found; a program's own `UInt` shadows nothing (no W2102); and a match on `Shape` without
/// the unsigned variants is exhaustive.
#[test]
fn without_the_feature() {
    insta::assert_snapshot!(rendered(
        "",
        &format!(
            r#"import Std.Dynamic
import Std.Dynamic.Number
import Std.Shape.{{Shape}}
import UInt64

type UInt(n: Int)

{SHAPE_MATCH}
fn main() {{
  a: UInt8 = 1
  b = UInt8.parse("1")
  c = Dynamic.uint
  d = Number.from_uint64
  e = Shape.UInt
  f = UInt(1)
  ()
}}
"#
        )
    ));
}

/// With the feature, the names are found, a program's own `UInt` shadows the Prelude's (W2102),
/// and the match on `Shape` misses the unsigned variants (E3102).
#[test]
fn with_the_feature() {
    insta::assert_snapshot!(rendered(
        ENABLED,
        &format!(
            r#"import Std.Dynamic
import Std.Dynamic.Number
import Std.Shape.{{Shape}}

type UInt(n: Int)

{SHAPE_MATCH}
fn main() {{
  a: UInt8 = 1
  b = UInt8.parse("1")
  c = Dynamic.uint
  d = Number.from_uint64
  e = Shape.UInt
  f = UInt(1)
  ()
}}
"#
        )
    ));
}

/// "Did you mean" is the closest of the names that can be looked up at the place
/// (`spec/diagnostics.md`). Without the feature it is never an unsigned type, function or variant:
/// not at an import, as a type, after a module and after an enum. `UInt64` is one edit from
/// `Uint64`, and `Int64` is two.
#[test]
fn a_suggestion_is_a_name_that_the_module_sees() {
    let src = r#"import Std.Dynamic
import Std.Shape.{Shape, Uint64}

fn main() {
  a: Uint64 = 1
  b = Dynamic.uin
  c = Shape.Uint64
  d = Shape.Shape.Uint64
  ()
}
"#;
    insta::assert_snapshot!("suggestions_without_the_feature", rendered("", src));
    insta::assert_snapshot!("suggestions_with_the_feature", rendered(ENABLED, src));
}
