//! Markup in `.emelx` files (experimental `markup`, `[grammar.markup]`). Snapshots the tree and
//! diagnostics of `test_data/parser/markup/*.emelx`; the `ok_` inputs have no diagnostics.

use emela_syntax::{Parse, SyntaxFeatures, SyntaxKind, parse, parse_with};
use proptest::prelude::*;

const MARKUP: SyntaxFeatures = SyntaxFeatures {
    ensure: false,
    dyn_handler: false,
    scoped_with: false,
    markup: true,
};

fn parse_markup(src: &str) -> Parse {
    parse_with(src, MARKUP)
}

#[test]
fn markup_snapshots() {
    insta::glob!("../test_data/parser/markup", "*.emelx", |path| {
        let src = std::fs::read_to_string(path).unwrap();
        let parse = parse_markup(&src);
        let name = path.file_name().unwrap().to_string_lossy();
        if name.starts_with("ok_") {
            assert!(parse.diagnostics().is_empty(), "{}", parse.debug_dump());
        }
        insta::assert_snapshot!(parse.debug_dump());
    });
}

/// In a `.emel` file `<` is always the comparison operator.
#[test]
fn emel_has_no_markup() {
    let src = "fn f(a: Int, b: Int) -> Bool {\n  a <b\n}\n";
    let tree = parse(src).syntax();
    assert!(
        !tree
            .descendants()
            .any(|n| n.kind() == SyntaxKind::MARKUP_ELEMENT)
    );
    let tree = parse("x = <p></p>\n").syntax();
    assert!(
        !tree
            .descendants()
            .any(|n| n.kind() == SyntaxKind::MARKUP_ELEMENT)
    );
}

/// Without markup, `.emelx` reads the same tree as `.emel`.
#[test]
fn same_tree_without_markup() {
    let src = "fn f(a: Int, b: Int) -> Bool {\n  c = a < b\n  a\n    < b\n}\n";
    assert_eq!(parse(src).debug_dump(), parse_markup(src).debug_dump());
}

/// `[grammar.markup]`: a `<` right before a name begins markup where an operand can stand, also
/// after a line break that ends a statement, and is the operator elsewhere.
#[test]
fn where_markup_begins() {
    let elements = |body: &str| {
        let parse = parse_markup(&format!("fn f() {{\n{body}\n}}\n"));
        assert!(parse.diagnostics().is_empty(), "{}", parse.debug_dump());
        (parse.syntax().descendants())
            .filter(|n| n.kind() == SyntaxKind::MARKUP_ELEMENT)
            .count()
    };
    for (body, expected) in [
        ("a <b", 0),
        ("a()<b", 0),
        ("[a] <b", 0),
        ("\"a\" <b", 0),
        ("(a) <b", 0),
        ("(\n  a\n    <b\n)", 0),
        ("g(\n  a # why\n    <b,\n)", 0),
        ("\"#{\n  a\n    <b\n}\"", 0),
        ("a\n<b />", 1),
        ("(\n  <b />\n)", 1),
        ("[\n  <b />,\n  <b />,\n]", 2),
        ("!<b />", 1),
        ("a |> g(<b />)", 1),
        ("|x| <b />", 1),
        ("if a { <b /> } else { <b /> }", 2),
        ("<b />\n<b />", 2),
        ("g(|| {\n  a\n  <b />\n})", 1),
    ] {
        assert_eq!(elements(body), expected, "{body}");
    }
}

/// Whether a line break ends a statement is known without reading the tokens before it again:
/// that took a time quadratic in the length of a list.
#[test]
fn a_long_list_of_elements() {
    let src = format!("x = [\n{}]\n", "  <b />,\n".repeat(60_000));
    let start = std::time::Instant::now();
    let elements = emela_syntax::lex_with(&src, MARKUP)
        .tokens
        .iter()
        .filter(|t| t.kind == SyntaxKind::MARKUP_L_ANGLE)
        .count();
    assert_eq!(elements, 60_000);
    assert!(start.elapsed().as_secs() < 10);
}

proptest! {
    #[test]
    fn lossless(src in any::<String>()) {
        prop_assert_eq!(parse_markup(&src).syntax().text().to_string(), src);
    }

    #[test]
    fn lossless_markup_like(src in "[<>/{}a-z =\"#\n ]{0,40}") {
        prop_assert_eq!(parse_markup(&src).syntax().text().to_string(), src);
    }
}
