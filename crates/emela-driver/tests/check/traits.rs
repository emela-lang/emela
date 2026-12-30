//! Type checking of traits and impls (spec 10.1–10.3).

use std::path::Path;

use emela_driver::{Analysis, Input, Location, MemoryFiles, Typecheck, check, code, render};

fn checked(files: &[(&str, &str)]) -> Analysis {
    let mut all = vec![("/app/Pome.toml", "")];
    all.extend_from_slice(files);
    let fs = MemoryFiles::new(all);
    let input = Input::resolve(&fs, Path::new("/app")).unwrap();
    check(&fs, &input, &mut Typecheck::default()).0
}

/// The errors and warnings of `main.emel` as `code message @ source text`.
fn diagnostics(main: &str) -> Vec<String> {
    let analysis = checked(&[("/app/src/main.emel", main)]);
    // W4401: the programs still write `use E` as an expression (deprecated).
    analysis
        .diagnostics
        .iter()
        .filter(|d| d.code != Some(emela_driver::code::DEPRECATED_USE))
        .map(|d| {
            let at = match d.location {
                Some(Location::Span(span)) => &main[span.range],
                _ => "",
            };
            format!("{} {} @ {at}", d.code.unwrap_or("-"), d.message)
        })
        .collect()
}

/// [`diagnostics`] without warnings (the unused derives of test programs, W3301).
fn errors(main: &str) -> Vec<String> {
    diagnostics(main)
        .into_iter()
        .filter(|d| !d.starts_with('W'))
        .collect()
}

fn assert_clean(files: &[(&str, &str)]) {
    let analysis = checked(files);
    assert!(
        !analysis.has_errors(),
        "{}",
        render(&analysis.diagnostics, &analysis.sources, false)
    );
}

const POINT: &str = "type Point(x: Int, y: Int)\n";

#[test]
fn impl_functions_take_their_types_from_the_trait() {
    let main = format!(
        "{POINT}trait Merge {{\n  fn merge(self, other: Self) -> Self\n  fn size(self, scale: Int) -> Int {{ scale }}\n}}\nimpl Point: Merge {{\n  fn merge(self, other) {{ Point(x: self.x + other.x, y: self.y) }}\n  fn size(self, scale) {{ self.x * scale }}\n}}\n"
    );
    assert_clean(&[("/app/src/main.emel", &main)]);
}

#[test]
fn impl_and_default_bodies_are_type_checked() {
    let main = format!(
        "{POINT}trait Label {{\n  fn label(self) -> String\n  fn twice(self) -> Int {{ Label.label(self) }}\n}}\nimpl Point: Label {{\n  fn label(self) {{ self.x }}\n}}\n"
    );
    assert_eq!(
        diagnostics(&main),
        [
            "E3001 type mismatch: expected `Int`, found `String` @ Label.label(self)",
            "E3001 type mismatch: expected `String`, found `Int` @ self.x",
        ]
    );
}

#[test]
fn written_parameter_types_must_be_the_traits() {
    let main = format!("{POINT}impl Point: Eq {{\n  fn eq(self, other: Int) {{ True }}\n}}\n");
    assert_eq!(
        diagnostics(&main),
        ["E3001 type mismatch: expected `Point`, found `Int` @ Int"]
    );
}

#[test]
fn impl_functions_take_as_many_parameters_as_the_trait() {
    let main = format!("{POINT}impl Point: Show {{\n  fn show(self, extra) {{ \"p\" }}\n}}\n");
    assert_eq!(
        diagnostics(&main),
        ["E3101 wrong number of parameters: `show` of `Show` takes 1, found 2 @ show"]
    );
}

#[test]
fn impl_errors_and_effects_stay_within_the_traits_declaration() {
    let main = format!(
        "{POINT}error Oops\neffect Log {{\n  fn write(line: String) -> ()\n}}\ntrait Check {{\n  fn check(self) -> Int fails Oops\n  fn quiet(self) -> Int\n}}\nimpl Point: Check {{\n  fn check(self) {{ fail Oops }}\n  fn quiet(self) {{\n    log = use Log\n    log.write(\"x\")\n    fail Oops\n  }}\n}}\n"
    );
    let found = diagnostics(&main);
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(found[0].starts_with("E4301 "), "{found:#?}");
    assert!(found[1].starts_with("E3201 "), "{found:#?}");
}

#[test]
fn heads_are_a_type_with_distinct_type_parameters() {
    let main = "type Pair[A, B](first: A, second: B)\ntrait Label { fn label(self) -> String }\nimpl List[Int]: Label {\n  fn label(self) { \"ints\" }\n}\nimpl Pair[A, A]: Label {\n  fn label(self) { \"pair\" }\n}\n";
    assert_eq!(
        diagnostics(main),
        [
            "E3303 impl head must be a type with distinct type parameters: `List[Int]` @ List[Int]",
            "E3303 impl head must be a type with distinct type parameters: `Pair[A, A]` @ Pair[A, A]",
        ]
    );
}

#[test]
fn one_impl_per_type_and_trait() {
    let main = "type Box[A](value: A)\ntrait Label { fn label(self) -> String }\nimpl Box[A]: Label {\n  fn label(self) { \"a\" }\n}\nimpl Box[B: Label]: Label {\n  fn label(self) { \"b\" }\n}\n";
    assert_eq!(
        diagnostics(main),
        ["E3305 `Label` is already implemented for `Box[B]` @ Box[B: Label]"]
    );
}

#[test]
fn impls_belong_with_their_type_or_trait() {
    let label = "pub trait Label { fn label(self) -> String }\nimpl Int: Label {\n  fn label(self) { \"int\" }\n}\n";
    let point = "pub type Point(x: Int)\n";
    let main = "import Labels.{Label}\nimport Points.{Point}\nimpl Point: Label {\n  fn label(self) { \"point\" }\n}\nimpl Int: Show {\n  fn show(self) { \"int\" }\n}\n";
    let analysis = checked(&[
        ("/app/src/main.emel", main),
        ("/app/src/labels.emel", label),
        ("/app/src/points.emel", point),
    ]);
    let found: Vec<(&str, &str)> = analysis
        .diagnostics
        .iter()
        .map(|d| (d.code.unwrap_or("-"), d.message.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            (
                code::ORPHAN_IMPL,
                "`Label` for `Point` can only be implemented in the module of `Label` or of `Point`"
            ),
            (
                code::ORPHAN_IMPL,
                "`Show` for `Int` can only be implemented in the module of `Show` or of `Int`"
            ),
        ]
    );
}

#[test]
fn supertraits_cannot_form_a_cycle() {
    let main = "trait Alpha: Beta { fn a(self) -> Int }\ntrait Beta: Gamma { fn b(self) -> Int }\ntrait Gamma: Alpha { fn c(self) -> Int }\ntrait Own: Own { fn o(self) -> Int }\n";
    assert_eq!(
        diagnostics(main),
        [
            "E3304 trait `Alpha` is its own supertrait: `Alpha` -> `Beta` -> `Gamma` -> `Alpha` @ Alpha",
            "E3304 trait `Own` is its own supertrait: `Own` -> `Own` @ Own",
        ]
    );
}

#[test]
fn an_impl_needs_the_supertraits_impls() {
    let main = format!(
        "{POINT}trait Named: Show {{ fn name(self) -> String }}\nimpl Point: Named {{\n  fn name(self) {{ \"p\" }}\n}}\n"
    );
    assert_eq!(
        diagnostics(&main),
        ["E3302 type `Point` does not implement `Show` @ Point"]
    );
    // A derive counts as the impl it generates.
    let main = "type Point(x: Int) derive Show\ntrait Named: Show { fn name(self) -> String }\nimpl Point: Named {\n  fn name(self) { \"p\" }\n}\n";
    assert_clean(&[("/app/src/main.emel", main)]);
}

#[test]
fn supertrait_constraints_follow_from_the_impls_constraints() {
    // `A: Ord` gives `A: Eq` (spec 10.1).
    let main = "type Pair[A, B](first: A, second: B)\nimpl Pair[A: Eq, B: Eq]: Eq {\n  fn eq(self, other) { True }\n}\nimpl Pair[A: Ord, B: Ord]: Ord {\n  fn compare(self, other) { Equal }\n}\n";
    assert_clean(&[("/app/src/main.emel", main)]);
    let main = "type Pair[A, B](first: A, second: B)\nimpl Pair[A: Eq, B: Eq]: Eq {\n  fn eq(self, other) { True }\n}\nimpl Pair[A: Ord, B]: Ord {\n  fn compare(self, other) { Equal }\n}\n";
    assert_eq!(
        diagnostics(main),
        ["E3302 type `B` does not implement `Eq` @ Pair[A: Ord, B]"]
    );
}

#[test]
fn self_in_trait_signatures_is_the_implementing_type() {
    let main = "type Box[A](value: A)\ntrait Swap {\n  fn swap(self, other: Self) -> (Self, Self)\n}\nimpl Box[A]: Swap {\n  fn swap(self, other) { (other, self) }\n}\nfn use_it(b: Box[Int]) -> (Box[Int], Box[Int]) { Swap.swap(b, b) }\n";
    assert_clean(&[("/app/src/main.emel", main)]);
}

const USER: &str = "type User(name: String)\nimpl User: Show {\n  fn show(self) { self.name }\n}\nimpl User: Eq {\n  fn eq(self, other) { True }\n}\nimpl User: Ord {\n  fn compare(self, other) { Equal }\n}\n";

#[test]
fn trait_functions_are_called_through_the_trait() {
    let main = format!(
        "{USER}fn main() -> () {{\n  u = User(name: \"a\")\n  s: String = Show.show(u)\n  o: Ordering = Ord.compare(u, u)\n  t = u |> Show.show\n  ()\n}}\n"
    );
    assert_clean(&[("/app/src/main.emel", &main)]);
}

#[test]
fn calls_need_an_impl() {
    let main = format!(
        "{POINT}fn main() -> () {{\n  s = Show.show(Point(x: 1, y: 2))\n  e = Eq.eq(Point(x: 1, y: 2), Point(x: 1, y: 2))\n  ()\n}}\n"
    );
    assert_eq!(
        diagnostics(&main),
        [
            "E3302 type `Point` does not implement `Show` @ Show.show",
            "E3302 type `Point` does not implement `Eq` @ Eq.eq",
        ]
    );
}

#[test]
fn constraints_are_checked_where_the_function_is_used() {
    let main = format!(
        "{USER}{POINT}type Tagged(id: Int) derive Show\nfn label[A: Show](x: A) -> String {{ Show.show(x) }}\nfn main() -> () {{\n  a = label(User(name: \"a\"))\n  b = label(Tagged(id: 1))\n  c = label(1)\n  d = label(Point(x: 1, y: 2))\n  f = label\n  ()\n}}\n"
    );
    assert_eq!(
        diagnostics(&main),
        ["E3302 type `Point` does not implement `Show` @ label"]
    );
}

#[test]
fn constraints_include_supertraits() {
    let main = format!(
        "{USER}fn same[A: Ord](a: A, b: A) -> Bool {{ Eq.eq(a, b) }}\nfn show_it[A: Ord](a: A) -> String {{ Show.show(a) }}\nfn main() -> () {{\n  b = same(User(name: \"a\"), User(name: \"b\"))\n  ()\n}}\n"
    );
    assert_eq!(
        diagnostics(&main),
        ["E3302 type `A` does not implement `Show` @ Show.show"]
    );
}

#[test]
fn impl_constraints_are_followed_into_type_arguments() {
    let main = format!(
        "{USER}{POINT}type Box[A](value: A)\nimpl Box[A: Show]: Show {{\n  fn show(self) {{ Show.show(self.value) }}\n}}\ntype Loose[A](value: A)\nimpl Loose[A]: Show {{\n  fn show(self) {{ Show.show(self.value) }}\n}}\nfn main() -> () {{\n  a = Show.show(Box(value: User(name: \"a\")))\n  b = Show.show(Box(value: Box(value: Point(x: 1, y: 2))))\n  ()\n}}\n"
    );
    assert_eq!(
        diagnostics(&main),
        [
            "E3302 type `A` does not implement `Show` @ Show.show",
            "E3302 type `Point` does not implement `Show` @ Show.show",
        ]
    );
}

#[test]
fn functions_without_self_are_chosen_by_the_expected_type() {
    let main = format!(
        "{USER}trait Parse {{\n  fn parse(text: String) -> Self\n}}\nimpl User: Parse {{\n  fn parse(text) {{ User(name: text) }}\n}}\nfn read(text: String) -> User {{ Parse.parse(text) }}\nfn main() -> () {{\n  u: User = Parse.parse(\"a\")\n  n: Int = Parse.parse(\"1\")\n  ()\n}}\n"
    );
    assert_eq!(
        diagnostics(&main),
        ["E3302 type `Int` does not implement `Parse` @ Parse.parse"]
    );
}

const PARSE: &str = "trait Parse {\n  fn parse(text: String) -> Self\n}\nimpl User: Parse {\n  fn parse(text) { User(name: text) }\n}\nimpl Int: Parse {\n  fn parse(text) { 1 }\n}\nfn greet(u: User) -> String { u.name }\n";

#[test]
fn self_can_be_inferred_from_later_use() {
    // Spec 10.3: `Parse.parse(s) + 1` is Int; passing the result on decides it too.
    let main = format!(
        "{USER}{PARSE}fn main() -> () {{\n  n = Parse.parse(\"1\")\n  m = n + 1\n  g = greet(Parse.parse(\"a\"))\n  u = Parse.parse(\"b\")\n  h = greet(u)\n  ()\n}}\n"
    );
    assert_clean(&[("/app/src/main.emel", &main)]);
}

#[test]
fn undetermined_self_is_an_error() {
    // No type is chosen by default (spec 10.3), not even through the function's inferred type.
    let main = format!(
        "{USER}{PARSE}fn read(text: String) {{ Parse.parse(text) }}\nfn main() -> () {{\n  x = Parse.parse(\"1\")\n  f = Parse.parse\n  n: Int = Parse.parse(\"2\")\n  ()\n}}\n"
    );
    let message = "E3307 cannot infer which impl of `Parse` to use: add a type annotation";
    assert_eq!(
        diagnostics(&main),
        [
            format!("{message} @ Parse.parse"),
            format!("{message} @ Parse.parse"),
            format!("{message} @ Parse.parse"),
        ]
    );
}

#[test]
fn default_implementations_use_the_trait_on_self() {
    let main = format!(
        "{USER}trait Pretty: Show {{\n  fn pretty(self) -> String {{ \"<#{{Show.show(self)}}>\" }}\n}}\nimpl User: Pretty {{}}\nfn main() -> () {{\n  p = Pretty.pretty(User(name: \"a\"))\n  ()\n}}\n"
    );
    assert_clean(&[("/app/src/main.emel", &main)]);
}

const ONLY_DERIVABLE: &str =
    "only `Eq`, `Ord`, `Show`, `Encode`, `Decode`, `ObjectKey` and `Shaped` can be derived";

#[test]
fn only_the_traits_the_compiler_derives_can_be_derived() {
    let main = "trait Label { fn label(self) -> String }\ntype Point(x: Int) derive Eq, Label\n";
    assert_eq!(
        errors(main),
        [format!(
            "E3302 cannot derive `Label`: {ONLY_DERIVABLE} @ Label"
        )]
    );
    // A user trait with the name of a derivable trait of std is not derivable (`[trait.derive]`).
    let main = "trait Encode { fn to_dynamic(self) -> Int }\ntype Point(x: Int) derive Encode\n";
    assert_eq!(
        errors(main),
        [format!(
            "E3302 cannot derive `Encode`: {ONLY_DERIVABLE} @ Encode"
        )]
    );
}

const STD_TRAITS: &str =
    "import Std.Dynamic.{Decode, Encode, ObjectKey}\nimport Std.Shape.{Shaped}\n\n";

#[test]
fn encode_decode_object_key_and_shaped_of_std_can_be_derived() {
    // Every form: a type, an enum with each kind of contents, type parameters, a recursive
    // enum, `@key` and `@tag`, and the collections of std as fields (`[trait.derive]`).
    let main = format!(
        "{STD_TRAITS}import Std.Array.{{Array}}\nimport Std.Bytes.{{Bytes}}\nimport Std.Map.{{Map}}\nimport Std.Set.{{Set}}\n\n\
         pub type View(id: String, @key(\"dueAt\") due_at: Option[String], tags: Set[String], data: Bytes, xs: Array[Int])\n  derive Encode, Decode, Shaped\n\n\
         pub enum Tree[A] {{\n  Leaf\n  Node(left: Tree[A], value: A, right: Tree[A])\n  @tag(\"pair\")\n  Pair(A, A)\n}} derive Encode, Decode, Shaped\n\n\
         pub enum Status {{\n  @tag(\"open\")\n  Open\n  Done\n}} derive Eq, Ord, ObjectKey, Encode, Decode, Shaped\n\n\
         pub type Code(value: String) derive Eq, Ord, ObjectKey, Shaped\n\n\
         pub type Board(counts: Map[Status, Int], codes: Map[Code, Tree[Int]]) derive Encode, Decode, Shaped\n\n\
         pub opaque type Email(value: String) derive Encode, Shaped\n"
    );
    assert_clean(&[("/app/src/main.emel", &main)]);
}

#[test]
fn derived_fields_need_the_std_traits() {
    let main = format!(
        "{STD_TRAITS}type Plain(x: Int)\ntype Holder(p: Plain, f: fn() -> Int) derive Encode, Decode, Shaped\n"
    );
    assert_eq!(
        errors(&main),
        [
            "E3302 type `Plain` does not implement `Encode` @ Encode",
            "E3302 type `fn() -> Int` does not implement `Encode` @ Encode",
            "E3302 type `Plain` does not implement `Decode` @ Decode",
            "E3302 type `fn() -> Int` does not implement `Decode` @ Decode",
            "E3302 type `Plain` does not implement `Shaped` @ Shaped",
            "E3302 type `fn() -> Int` does not implement `Shaped` @ Shaped",
        ]
    );
    // ObjectKey has Ord as its supertrait, which a derive does not derive.
    let main = format!("{STD_TRAITS}type Code(value: String) derive ObjectKey\n");
    assert_eq!(
        errors(&main),
        ["E3302 type `Code` does not implement `Ord` @ ObjectKey"]
    );
}

#[test]
fn decode_and_object_key_cannot_be_derived_for_an_opaque_type() {
    let main = format!(
        "{STD_TRAITS}pub opaque type Email(value: String) derive Eq, Ord, Encode, Decode, ObjectKey, Shaped\n"
    );
    assert_eq!(
        errors(&main),
        [
            "E3308 cannot derive `Decode` for opaque type `Email` @ Decode",
            "E3308 cannot derive `ObjectKey` for opaque type `Email` @ ObjectKey",
        ]
    );
    let analysis = checked(&[("/app/src/main.emel", &main)]);
    let rendered = render(&analysis.diagnostics, &analysis.sources, false);
    assert!(
        rendered.contains(
            "= help: write `impl Email: Decode` that builds the value with a function that checks it"
        ),
        "{rendered}"
    );
}

#[test]
fn object_key_is_derived_only_for_enums_without_contents_and_types_with_one_field() {
    let main = format!(
        "{STD_TRAITS}enum Shape {{\n  Circle(Float)\n  Empty\n}} derive Eq, Ord, ObjectKey\n\
         enum Named {{\n  Some(x: Int)\n}} derive Eq, Ord, ObjectKey\n\
         type Point(x: Int, y: Int) derive Eq, Ord, ObjectKey\n\
         error Nothing derive ObjectKey\n"
    );
    let errors: Vec<String> = errors(&main)
        .into_iter()
        .filter(|e| e.starts_with("E3311"))
        .collect();
    assert_eq!(
        errors,
        [
            "E3311 cannot derive `ObjectKey` for `Shape`: variant `Circle` has contents @ ObjectKey",
            "E3311 cannot derive `ObjectKey` for `Named`: variant `Some` has contents @ ObjectKey",
            "E3311 cannot derive `ObjectKey` for `Point`: it has 2 fields @ ObjectKey",
            "E3311 cannot derive `ObjectKey` for `Nothing`: it has no fields @ ObjectKey",
        ]
    );
}

#[test]
fn encode_decode_object_key_and_shaped_cannot_be_derived_for_a_host_type() {
    let main = format!(
        "{STD_TRAITS}@external\ntype Handle derive Eq, Encode, Decode, ObjectKey, Shaped\n"
    );
    let errors: Vec<String> = errors(&main)
        .into_iter()
        .filter(|e| e.starts_with("E3308"))
        .collect();
    assert_eq!(
        errors,
        [
            "E3308 cannot derive `Encode` for host type `Handle` @ Encode",
            "E3308 cannot derive `Decode` for host type `Handle` @ Decode",
            "E3308 cannot derive `ObjectKey` for host type `Handle` @ ObjectKey",
            "E3308 cannot derive `Shaped` for host type `Handle` @ Shaped",
        ]
    );
}

#[test]
fn key_and_tag_take_one_string_literal_in_their_place() {
    let main = "type Bad(@key(x) a: Int, @key(\"a\", \"b\") b: Int, @key(\"#{1}\") c: Int, @key(1) d: Int, @tag(\"t\") e: Int)\n\
         enum Status {\n  @key(\"k\")\n  Open\n  @tag\n  Done\n  @tag(\"a\")\n  @tag(\"b\")\n  Twice\n}\n\
         error Oops(@key(\"x\") a: Int, @key(\"y\") @key(\"z\") b: Int)\n\
         @tag(\"f\")\nfn f() {}\n";
    assert_eq!(
        errors(main),
        [
            "E3310 `@key` takes one string literal @ @key(x)",
            "E3310 `@key` takes one string literal @ @key(\"a\", \"b\")",
            "E3310 `@key` takes one string literal @ @key(\"#{1}\")",
            "E3310 `@key` takes one string literal @ @key(1)",
            "E3310 `@tag` can only be placed on a variant @ @tag(\"t\")",
            "E3310 `@key` can only be placed on a field @ @key(\"k\")",
            "E3310 `@tag` takes one string literal @ @tag",
            "E3310 `@tag` can only be placed once @ @tag(\"b\")",
            "E3310 `@key` can only be placed once @ @key(\"z\")",
            "E3310 `@tag` can only be placed on a variant @ @tag(\"f\")",
        ]
    );
}

#[test]
fn keys_and_tags_are_distinct_after_the_attributes() {
    let main = "type View(due: Int, @key(\"due\") due_at: Int, @key(\"x\") a: Int, @key(\"x\") b: Int)\n\
         enum Status {\n  @tag(\"done\")\n  Done\n  @tag(\"done\")\n  Closed\n  Open\n  @tag(\"Open\")\n  Again(@key(\"k\") p: Int, k: Int)\n}\n\
         error Oops(@key(\"b\") a: Int, b: Int)\n";
    assert_eq!(
        errors(main),
        [
            "E3309 key `due` is used by both `due` and `due_at` @ @key(\"due\") due_at: Int",
            "E3309 key `x` is used by both `a` and `b` @ @key(\"x\") b: Int",
            "E3309 tag `done` is used by both `Done` and `Closed` @ @tag(\"done\")\n  Closed",
            "E3309 tag `Open` is used by both `Open` and `Again` @ @tag(\"Open\")\n  Again(@key(\"k\") p: Int, k: Int)",
            "E3309 key `k` is used by both `p` and `k` @ k: Int",
            "E3309 key `b` is used by both `a` and `b` @ b: Int",
        ]
    );
}

#[test]
fn derived_std_impls_count_as_used_when_a_bound_needs_them() {
    // W3301 (`[trait.derive]`): `Json.encode(view)` requires Encode; Decode is required nowhere.
    let main = format!(
        "{STD_TRAITS}import Std.Json\n\ntype View(id: String) derive Encode, Decode, Shaped\n\nfn main() {{\n  Json.encode(View(id: \"a\"))\n  ()\n}}\n"
    );
    assert_eq!(
        diagnostics(&main),
        [
            "W3301 derived `Decode` for `View` is never used @ Decode",
            "W3301 derived `Shaped` for `View` is never used @ Shaped",
        ]
    );
}

#[test]
fn derived_fields_need_the_trait() {
    // A Float field rules out Ord (spec 10.6), a function rules out everything, and a type
    // without the trait rules it out.
    let main = "type Plain(x: Int)\ntype Celsius(value: Float) derive Eq, Ord\ntype Callback(f: fn(Int) -> Int) derive Show\ntype Holder(p: Plain) derive Eq\n";
    assert_eq!(
        errors(main),
        [
            "E3302 type `Float` does not implement `Ord` @ Ord",
            "E3302 type `fn(Int) -> Int` does not implement `Show` @ Show",
            "E3302 type `Plain` does not implement `Eq` @ Eq",
        ]
    );
    // A field's own impl, written or derived, counts.
    let main = "type Email(value: String)\nimpl Email: Show {\n  fn show(self) { self.value }\n}\ntype Id(n: Int) derive Show\ntype User(id: Id, email: Email, tags: List[String]) derive Show\n";
    assert_clean(&[("/app/src/main.emel", main)]);
}

#[test]
fn deriving_ord_needs_eq() {
    // A derive does not derive the supertraits.
    let main = "type Point(x: Int) derive Ord\n";
    assert_eq!(
        errors(main),
        ["E3302 type `Point` does not implement `Eq` @ Ord"]
    );
    let main =
        "type Point(x: Int) derive Ord\nimpl Point: Eq {\n  fn eq(self, other) { True }\n}\n";
    assert_clean(&[("/app/src/main.emel", main)]);
}

#[test]
fn a_derive_and_an_impl_of_the_same_trait_conflict() {
    let main = "type Point(x: Int) derive Show, Eq, Eq\nimpl Point: Show {\n  fn show(self) { \"p\" }\n}\n";
    assert_eq!(
        errors(main),
        [
            "E3305 `Show` is already implemented for `Point` @ Show",
            "E3305 `Eq` is already implemented for `Point` @ Eq",
        ]
    );
}

#[test]
fn a_derive_constrains_every_type_parameter() {
    // `enum Tree[A] { ... } derive Eq` is `impl Tree[A: Eq]: Eq`, even for a parameter that no
    // field mentions (spec 10.5).
    let main = "type Plain(x: Int)\nenum Tree[A] {\n  Leaf\n  Node(Tree[A], A, Tree[A])\n}\n  derive Eq\ntype Tag[A](name: String) derive Eq\nfn same[A: Eq](a: A, b: A) -> Bool { Eq.eq(a, b) }\nfn main() -> () {\n  a = same(Leaf, Node(Leaf, 1, Leaf))\n  b = same(Node(Leaf, Plain(x: 1), Leaf), Leaf)\n  t: Tag[Plain] = Tag(name: \"a\")\n  c = same(t, t)\n  ()\n}\n";
    assert_eq!(
        diagnostics(main),
        [
            "E3302 type `Plain` does not implement `Eq` @ same",
            "E3302 type `Plain` does not implement `Eq` @ same",
        ]
    );
}

#[test]
fn opaque_types_can_derive() {
    let types = "pub opaque type Secret(value: String) derive Eq, Show\n";
    let main = "import Types.{Secret}\nfn label(s: Secret) -> String { Show.show(s) }\n";
    assert_clean(&[("/app/src/types.emel", types), ("/app/src/main.emel", main)]);
}

#[test]
fn unused_derives_of_private_types_are_reported() {
    // Uses: `==`, `<`, interpolation, a constrained function, a field of another derive, and a
    // supertrait (removing Eq would break Ord), and inspect. dbg and the sides of an assert need
    // no Show, and a type's own field is no use of it. A `pub` type is left alone, and so is an
    // error's Show, its display when it reaches `main` (spec 10.5, 14.3).
    let main = "type Unused(x: Int) derive Eq, Show\npub type Public(x: Int) derive Eq\ntype ByEq(x: Int) derive Eq\ntype ByLt(x: Int) derive Eq, Ord\ntype ByInterp(x: Int) derive Show\ntype ByCall(x: Int) derive Show\ntype Inner(x: Int) derive Eq\ntype Outer(i: Inner) derive Eq\nenum Tree {\n  Leaf\n  Node(Tree, Int)\n}\n  derive Eq\ntype ByDbg(x: Int) derive Show\ntype ByInspect(x: Int) derive Show\ntype ByAssert(x: Int) derive Eq, Show\nerror Down(x: Int) derive Eq, Show\nfn label[A: Show](x: A) -> String { Show.show(x) }\nfn main() -> () {\n  a = ByEq(x: 1) == ByEq(x: 2)\n  b = ByLt(x: 1) < ByLt(x: 2)\n  c = \"#{ByInterp(x: 1)}\"\n  d = label(ByCall(x: 1))\n  dbg(ByDbg(x: 1))\n  e = inspect(ByInspect(x: 1))\n  assert ByAssert(x: 1) == ByAssert(x: 1)\n  o = Outer(i: Inner(x: 1))\n  t = Leaf\n  ()\n}\n";
    assert_eq!(
        diagnostics(main),
        [
            "W3301 derived `Eq` for `Unused` is never used @ Eq",
            "W3301 derived `Show` for `Unused` is never used @ Show",
            "W3301 derived `Eq` for `Outer` is never used @ Eq",
            "W3301 derived `Eq` for `Tree` is never used @ Eq",
            "W3301 derived `Show` for `ByDbg` is never used @ Show",
            "W3301 derived `Show` for `ByAssert` is never used @ Show",
            "W3301 derived `Eq` for `Down` is never used @ Eq",
        ]
    );
}

#[test]
fn a_derive_used_through_a_generic_type_counts() {
    let main = "type Point(x: Int) derive Eq\ntype Box[A](value: A) derive Eq\nfn main() {\n  Eq.eq(Box(value: Point(x: 1)), Box(value: Point(x: 2)))\n  ()\n}\n";
    assert_eq!(diagnostics(main), Vec::<String>::new());
}

#[test]
fn operators_and_interpolation_need_the_traits() {
    // `==` needs Eq, comparisons Ord (but Float's are built in), interpolation and inspect Show
    // (spec 10.3, 10.6). A function is none of them. dbg needs no Show.
    let main = format!(
        "{POINT}fn f(x: Int) -> Int {{ x }}\nfn main() {{\n  p = Point(x: 1, y: 2)\n  a = \"#{{p}}\"\n  b = p == p\n  c = f == f\n  d = [1.0] < [2.0]\n  e = 1.0 < 2.0\n  g = p < p\n  h = inspect([p])\n  i = inspect(f)\n  j = dbg((p, f))\n}}\n"
    );
    assert_eq!(
        diagnostics(&main),
        [
            "E3302 type `Point` does not implement `Show` @ p",
            "E3302 type `Point` does not implement `Eq` @ p == p",
            "E3302 type `fn(Int) -> Int` does not implement `Eq` @ f == f",
            "E3302 type `Float` does not implement `Ord` @ [1.0] < [2.0]",
            "E3302 type `Point` does not implement `Ord` @ p < p",
            "E3302 type `Point` does not implement `Show` @ inspect",
            "E3302 type `fn(Int) -> Int` does not implement `Show` @ inspect",
        ]
    );
}

#[test]
fn constraints_and_derives_give_the_operators() {
    let main = "type Pt(x: Int)\n  derive Eq, Ord, Show\nfn big[A: Ord](x: A, y: A) -> Bool { x < y && x == y }\nfn say[A: Show](x: A) -> String { \"#{x}\" }\nfn main() {\n  p = Pt(x: 1)\n  a = \"#{p} #{[p]} #{(1, Some(p))}\"\n  b = p == p && [p] < [p] && big(p, p)\n}\n";
    assert_clean(&[("/app/src/main.emel", main)]);
}

const CAPABILITY_EFFECTS: &str = "effect Db {\n  fn query(q: String) -> Int\n}\n\neffect Replica of Db\n\neffect State[S] {\n  fn get() -> S\n}\n\neffect Logger {\n  fn info(msg: String) -> ()\n}\n";

/// `[trait.builtin]`, `[effect.use]`: Capability is satisfied only by capability types, with
/// their type arguments and labels. A type that contains one, a function type and other types do
/// not satisfy it (E3302).
#[test]
fn capability_is_satisfied_only_by_capability_types() {
    let main = format!(
        "{CAPABILITY_EFFECTS}
fn keep[C: Capability](c: C) -> C {{ c }}

fn effects(db: use Db, r: use Replica, s: use State[Int], both: use Db + Logger) -> () {{
  keep(db)
  keep(r)
  keep(s)
  keep(both)
  ()
}}

fn others(db: use Db) -> () {{
  keep(42)
  keep([db])
  keep((db, 1))
  keep(|x: Int| x)
  ()
}}
"
    );
    assert_eq!(
        errors(&main),
        [
            "E3302 type `Int` does not implement `Capability` @ keep",
            "E3302 type `List[use Db]` does not implement `Capability` @ keep",
            "E3302 type `(use Db, Int)` does not implement `Capability` @ keep",
            "E3302 type `fn(Int) -> Int` does not implement `Capability` @ keep",
        ]
    );
}

/// `[trait.builtin]`: a value of a type parameter with `[C: Capability]` is used as the value of
/// any other type parameter: passed, stored and returned. An ordinary type parameter without the
/// constraint does not satisfy Capability (E3302, `[trait.call]`).
#[test]
fn capability_type_parameters_pass_store_and_return_their_values() {
    let main = format!(
        "{CAPABILITY_EFFECTS}
fn keep[C: Capability](c: C) -> C {{ c }}

fn forward[C: Capability](c: C) -> C {{ keep(c) }}

fn stored[C: Capability](c: C) -> (C, List[C]) {{ (c, [c]) }}

fn any[A](a: A) -> A {{ keep(a) }}

fn uses_them(db: use Db) -> Int {{
  forward(db).query(\"x\")
  (kept, _) = stored(db)
  kept.query(\"y\")
}}
"
    );
    assert_eq!(
        errors(&main),
        ["E3302 type `A` does not implement `Capability` @ keep"]
    );
}

/// `[trait.builtin]`: Capability can be put only on an ordinary type parameter. On an error set
/// or an effect set type parameter it is a compile error (E4408).
#[test]
fn capability_constrains_only_ordinary_type_parameters() {
    let main = "fn effects[R: Capability](f: fn() -> Int uses { R }) -> Int uses { R } { f() }

fn failures[E: Capability](f: fn() -> Int fails E) -> Int fails E { f() }
";
    assert_eq!(
        errors(main),
        [
            "E4408 `Capability` can only constrain ordinary type parameters, but `R` is used in `uses` @ Capability",
            "E4408 `Capability` can only constrain ordinary type parameters, but `E` is used in `fails` @ Capability",
        ]
    );
    assert!(
        errors(&format!(
            "{CAPABILITY_EFFECTS}fn keep[C: Capability](c: C) -> C {{ c }}\n"
        ))
        .is_empty()
    );
}

/// `[trait.builtin]`: Capability and Immediate are determined automatically, and an impl of
/// either is a compile error (E3312).
#[test]
fn capability_and_immediate_cannot_be_implemented() {
    let main = format!("{POINT}impl Point: Capability {{}}\n\nimpl Point: Immediate {{}}\n");
    assert_eq!(
        errors(&main),
        [
            "E3312 `Capability` is determined automatically and cannot be implemented @ Point",
            "E3312 `Immediate` is determined automatically and cannot be implemented @ Point",
        ]
    );
}

/// [trait.impl] A default-only impl still has an owner. A local bound
/// on the type parameter does not make the generic type local.
#[test]
fn local_bound_does_not_own_the_impl() {
    let remote = "pub type Boxed[A](value: A)\n";
    let labels = "pub trait Label { fn label(self) -> Int { 1 } }\n";
    let main = "import Boxes.{Boxed}\nimport Labels.{Label}\ntrait Local { fn n(self) -> Int }\nimpl Boxed[A: Local]: Label {}\n";
    let analysis = checked(&[
        ("/app/src/main.emel", main),
        ("/app/src/boxes.emel", remote),
        ("/app/src/labels.emel", labels),
    ]);
    let errors: Vec<_> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.severity == emela_driver::Severity::Error)
        .collect();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].code, Some("E3306"));
    let Some(Location::Span(span)) = errors[0].location else {
        panic!("missing span");
    };
    assert_eq!(&main[span.range], "Boxed[A: Local]");

    let local = main
        .replace("import Boxes.{Boxed}\n", "")
        .replace("trait Local", &format!("{remote}trait Local"));
    assert_clean(&[
        ("/app/src/main.emel", &local),
        ("/app/src/labels.emel", labels),
    ]);
}
