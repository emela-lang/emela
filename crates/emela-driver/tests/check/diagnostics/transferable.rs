//! Experimental `transferable`, including the diagnostic at a constrained reference.

use emela_driver::{Analysis, Location, Typecheck, render};

use super::check_files;

const ENABLED: &str = "[experimental]\ntransferable = true\n";
const KEEP: &str = "fn keep[A: Transferable](x: A) -> A { x }\n";

fn checked(manifest: &str, main: &str) -> Analysis {
    check_files(
        &[("app/Pome.toml", manifest), ("app/src/main.emel", main)],
        "app",
        &mut Typecheck::default(),
    )
}

fn accepts(src: &str) {
    let analysis = checked(ENABLED, src);
    assert!(
        !analysis.has_errors(),
        "{}",
        render(&analysis.diagnostics, &analysis.sources, false)
    );
}

fn rejects(src: &str, expected: &[(&str, &str)]) -> Analysis {
    let analysis = checked(ENABLED, src);
    let errors: Vec<_> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.code.is_some_and(|c| c.starts_with('E')))
        .collect();
    let actual: Vec<_> = errors
        .iter()
        .map(|d| {
            let at = match d.location {
                Some(Location::Span(span)) => &src[span.range],
                _ => "",
            };
            (d.code.unwrap(), at)
        })
        .collect();
    assert_eq!(
        actual,
        expected,
        "{}",
        render(&analysis.diagnostics, &analysis.sources, false)
    );
    for diagnostic in errors {
        assert!(
            diagnostic
                .notes
                .iter()
                .any(|s| s == "experimental feature `transferable`"),
            "{diagnostic:?}"
        );
    }
    analysis
}

#[test]
fn opt_in() {
    let off = checked("", KEEP);
    assert!(off.diagnostics.iter().any(|d| d.code == Some("E2101")));
    assert!(
        !render(&off.diagnostics, &off.sources, false)
            .contains("experimental feature `transferable`")
    );
    accepts(KEEP);
}

#[test]
fn a_reference_as_a_value_is_checked_too() {
    let src = format!("{KEEP}fn bad() -> fn(fn(Int) -> Int) -> fn(Int) -> Int {{ keep }}\n");
    rejects(&src, &[("E3302", "keep")]);
}

#[test]
fn generalization_cannot_drop_the_bound() {
    let src = format!(
        r#"{KEEP}
fn alias() {{ keep }}
fn id(n: Int) -> Int {{ n }}
fn bad() {{ alias()(id) }}
const HOLD = keep
fn empty() {{ keep([]) }}
"#
    );
    let analysis = rejects(&src, &[("E3302", "keep"); 3]);
    let text = render(&analysis.diagnostics, &analysis.sources, false);
    assert!(text.contains("type annotation"), "{text}");
    accepts(&format!(
        r#"{KEEP}
fn typed() -> fn(Int) -> Int {{ keep }}
fn generic[A: Transferable]() -> fn(A) -> A {{ keep }}
fn empty() -> List[Int] {{ keep([]) }}
fn local() {{
  f = keep
  f(12)
}}
"#
    ));
}

#[test]
fn generalization_cannot_drop_an_inherited_bound() {
    let src = format!(
        r#"{KEEP}
trait Message: Transferable {{ fn id(self) -> Int }}
trait Request: Message {{ fn code(self) -> Int }}
fn forward[A: Request](x: A) {{ keep(x) }}
fn alias() {{ forward }}
"#
    );
    rejects(&src, &[("E3302", "forward")]);
}

#[test]
fn type_arguments_on_a_recursive_edge() {
    let src = format!(
        r#"{KEEP}
enum Growing[A] {{
  End(A)
  Next(Growing[List[A]])
}}
fn good(x: Growing[Int]) {{ keep(x) }}
"#
    );
    accepts(&src);
    let bad = src.replace("List[A]", "fn(A) -> Int");
    rejects(&bad, &[("E3302", "keep")]);
}

#[test]
fn mutually_recursive_types_check_every_variant() {
    let src = format!(
        r#"{KEEP}
enum Outer {{
  End
  Continue(Inner)
}}
enum Inner {{
  Step(Outer)
  Value(Int)
}}
fn forward(x: Outer) {{ keep(x) }}
"#
    );
    accepts(&src);
    let bad = src.replace("Value(Int)", "Value(job: fn() -> Int)");
    let analysis = rejects(&bad, &[("E3302", "keep")]);
    let text = render(&analysis.diagnostics, &analysis.sources, false);
    assert!(
        text.contains("Continue.0") && text.contains("Value.job"),
        "{text}"
    );
}

#[test]
fn even_unused_type_arguments_must_qualify() {
    let src = format!(
        "{KEEP}type Tagged[A, Tag](payload: A)\n\
         fn bad(x: Tagged[Int, fn() -> Int]) {{ keep(x) }}\n"
    );
    let analysis = rejects(&src, &[("E3302", "keep")]);
    let text = render(&analysis.diagnostics, &analysis.sources, false);
    assert!(text.contains("type argument 2 of `Tagged`"), "{text}");
}

#[test]
fn tasks_and_capabilities_in_fields_stay_local() {
    let src = format!(
        r#"import Std.Task.{{Task}}
{KEEP}
effect Log {{ fn line(s: String) -> () }}
type Message(log: use Log)
fn task(t: Task[Int]) {{ keep(t) }}
fn field(x: Message) {{ keep(x) }}
"#
    );
    let analysis = rejects(&src, &[("E3302", "keep"); 2]);
    let text = render(&analysis.diagnostics, &analysis.sources, false);
    assert!(
        text.contains("`Task` is capability-bound") && text.contains("Message.log"),
        "{text}"
    );
}

#[test]
fn an_impl_must_satisfy_its_supertraits() {
    rejects(
        "type Local(f: fn() -> Int)\ntrait Message: Transferable { fn id(self) -> Int }\n\
         impl Local: Message { fn id(self) { 1 } }\n",
        &[("E3302", "Local")],
    );
}

#[test]
fn the_same_name_in_user_code_has_no_special_meaning() {
    let src = "trait Transferable { fn id(self) -> Int }\n\
               type Local(f: fn() -> Int)\n\
               impl Local: Transferable { fn id(self) { 1 } }\n\
               fn test[A: Transferable](x: A) -> Int { x.id() }\n\
               fn ok(x: Local) -> Int { test(x) }\n";
    let analysis = checked("", src);
    assert!(
        !analysis.has_errors(),
        "{}",
        render(&analysis.diagnostics, &analysis.sources, false)
    );
}

#[test]
fn value_data_including_recursive_types() {
    accepts(&format!(
        r#"import Std.Bytes.{{Bytes}}
import Std.Array.{{Array}}
{KEEP}
type Frame(sequence: Int, data: Bytes)
enum Tree[A] {{
  Leaf(A)
  Branch(List[Tree[A]])
}}
error Missing(frame: Frame)
fn tree[A: Transferable](t: Tree[A]) {{ keep(t) }}
fn pixels(xs: Array[Option[Frame]]) {{ keep(xs) }}
fn failure(x: Missing) {{ keep(x) }}
fn basic(x: (Int, Int64, UInt8, UInt, UInt64, Float, Bool, String, ())) {{ keep(x) }}
fn never(x: Never) -> Never {{ keep(x) }}
fn uninhabited(xs: List[Never]) {{ keep(xs) }}
"#
    ));
}

#[test]
fn all_variants_and_fields_even_below_recursion() {
    let src = format!(
        r#"{KEEP}
enum Message {{
  More(List[Message])
  Deferred(job: fn(Int) -> Int)
  Done
}}
type Envelope(payload: Message)
fn bad() {{ keep(Envelope(payload: Done)) }}
"#
    );
    let analysis = rejects(&src, &[("E3302", "keep")]);
    let text = render(&analysis.diagnostics, &analysis.sources, false);
    assert!(
        text.contains("Envelope.payload")
            && text.contains("Deferred.job")
            && text.contains("function"),
        "{text}"
    );
}

#[test]
fn pure_functions_external_types_and_capabilities_are_local() {
    let src = format!(
        r#"{KEEP}
effect Log {{ fn line(s: String) -> () }}
@external
type Handle
type Ticket(id: Int) uses Log
error Failed(handle: Handle)
fn id(n: Int) -> Int {{ n }}
fn direct() {{ keep(id) }}
fn nested() {{ keep((1, [Some(id)])) }}
fn capability(l: use Log) {{ keep(l) }}
fn bound(t: Ticket) {{ keep(t) }}
fn host(h: Handle) {{ keep(h) }}
fn failed(e: Failed) {{ keep(e) }}
"#
    );
    rejects(&src, &[("E3302", "keep"); 6]);
}

#[test]
fn ordinary_bounds_and_supertraits() {
    accepts(&format!(
        r#"{KEEP}
trait Message: Transferable {{ fn number(self) -> Int }}
fn forward[A: Message](x: A) {{ keep(x) }}
"#
    ));
    rejects(
        &format!("{KEEP}fn any[A](x: A) {{ keep(x) }}\n"),
        &[("E3302", "keep")],
    );
    rejects(
        "fn effects[R: Transferable](f: fn() -> Int uses { R }) -> Int uses { R } { f() }\n\
         fn failures[E: Transferable](f: fn() -> Int fails E) -> Int fails E { f() }\n",
        &[("E4408", "Transferable"), ("E4408", "Transferable")],
    );
}

#[test]
fn cannot_opt_a_type_in() {
    rejects(
        "type Id(value: Int)\nimpl Id: Transferable {}\n",
        &[("E3312", "Id")],
    );
    rejects(
        "type Id(value: Int) derive Transferable\n",
        &[("E3302", "Transferable")],
    );
}

#[test]
fn the_bundled_definition_matters() {
    let src = format!("{KEEP}type Bytes(callback: fn() -> Int)\nfn bad(x: Bytes) {{ keep(x) }}\n");
    rejects(&src, &[("E3302", "keep")]);
    let src =
        format!("{KEEP}pub opaque type Private(value: Int)\nfn bad(x: Private) {{ keep(x) }}\n");
    rejects(&src, &[("E3302", "keep")]);
}
