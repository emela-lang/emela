//! Markup in `.emelx` files (experimental, Project Calyx). Snapshots the tree and diagnostics of
//! `test_data/parser/markup/*.emelx`; the `ok_` inputs have no diagnostics.

use emela_syntax::{SyntaxKind, parse, parse_markup};
use proptest::prelude::*;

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
