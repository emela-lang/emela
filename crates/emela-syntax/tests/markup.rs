//! Markup in `.emelx` files (experimental `markup`, `[grammar.markup]`). Snapshots the tree and
//! diagnostics of `test_data/parser/markup/*.emelx`; the `ok_` inputs have no diagnostics.

use emela_syntax::{Parse, SyntaxFeatures, SyntaxKind, parse, parse_with};
use proptest::prelude::*;

const MARKUP: SyntaxFeatures = SyntaxFeatures {
    ensure: false,
    dyn_handler: false,
    scoped_with: false,
    default_arguments: false,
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

#[test]
fn features_follow_the_extension_without_resetting_ensure() {
    use std::path::Path;
    for ensure in [true, false] {
        let features = SyntaxFeatures::new(|name| name == emela_syntax::ENSURE && ensure);
        let view = features.in_file(Path::new("page.emelx"));
        assert_eq!(
            view,
            SyntaxFeatures {
                markup: true,
                ensure,
                ..Default::default()
            }
        );
        assert_eq!(view.in_file(Path::new("page.emel")), features);
        assert_eq!(view.in_file(Path::new("page")), features);
    }
}

/// Braces of an Emela block do not end the surrounding markup hole.
#[test]
fn nested_blocks_in_markup_holes() {
    let expr = "if ready { name } else { other }";
    let src = format!("fn f() {{ <p title={{{expr}}}>{{{expr}}}!</p> }}");
    let parsed = parse_markup(&src);
    assert_eq!(parsed.diagnostics(), [], "{}", parsed.debug_dump());
    let holes: Vec<_> = parsed
        .syntax()
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::MARKUP_HOLE)
        .map(|n| n.text().to_string())
        .collect();
    assert_eq!(holes, [format!("{{{expr}}}"), format!("{{{expr}}}")]);
}

/// At EOF keep the first bad character in *each* open tag. Later errors
/// may just be code that was misread as part of the tag.
#[test]
fn unclosed_tags_keep_their_first_lexical_error() {
    use emela_syntax::{DiagnosticCode, lex_with};
    let src = "<outer// ><inner?? ";
    let lexed = lex_with(src, MARKUP);
    let errors: Vec<_> = lexed
        .diagnostics
        .iter()
        .map(|d| (d.code, usize::from(d.range.start()), &src[d.range]))
        .collect();
    assert_eq!(
        errors,
        [
            (DiagnosticCode::MarkupText, src.find('/').unwrap(), "/"),
            (DiagnosticCode::MarkupText, src.find('?').unwrap(), "?"),
        ]
    );
}

#[test]
fn unclosed_elements_and_fragments_point_to_the_opening_delimiter() {
    for opening in ["<title", "<"] {
        let src = format!("fn f() {{ {opening}>text");
        let parsed = parse_markup(&src);
        let ranges: Vec<_> = parsed
            .diagnostics()
            .iter()
            .filter(|d| d.code == emela_syntax::DiagnosticCode::MarkupUnclosed)
            .map(|d| &src[d.range])
            .collect();
        assert_eq!(ranges, [opening], "{}", parsed.debug_dump());
    }
}

#[test]
fn literal_less_than_in_text_is_an_error_not_a_new_element() {
    let src = "<p>1 < 2</p>";
    let lexed = emela_syntax::lex_with(src, MARKUP);
    let [error] = lexed.diagnostics.as_slice() else {
        panic!("{lexed:?}")
    };
    assert_eq!(error.code, emela_syntax::DiagnosticCode::MarkupText);
    assert_eq!(&src[error.range], "<");
    assert_eq!(usize::from(error.range.start()), src.find("< 2").unwrap());
}

/// Recovery from a comma inside a hole can stop at the next attribute's
/// closing brace. Spaces between empty holes in the tag must not become
/// content of the surrounding paragraph.
#[test]
fn recovered_tag_spacing_is_not_markup_text() {
    use emela_syntax::{MarkupText::Text, markup_text};
    let text = "fn f() { <p>left{first, <b x={value} {} {}/>}right</p> }";
    let parsed = parse_markup(text);
    assert!(!parsed.diagnostics().is_empty());
    let parts: Vec<_> = parsed
        .syntax()
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::MARKUP_TEXT_RUN)
        .flat_map(|run| markup_text(&run))
        .collect();
    assert_eq!(parts, [Text("left".into()), Text("right".into())]);
}

#[test]
fn a_digit_can_follow_but_cannot_start_a_tag_name() {
    let src = "<h1></1h>";
    let lexed = emela_syntax::lex_with(src, MARKUP);
    let [error] = lexed.diagnostics.as_slice() else {
        panic!("{lexed:?}");
    };
    assert_eq!(error.code, emela_syntax::DiagnosticCode::MarkupText);
    assert_eq!(&src[error.range], "1");
    let names: Vec<_> = lexed
        .tokens
        .iter()
        .filter(|t| t.kind == SyntaxKind::MARKUP_NAME)
        .map(|t| &src[t.range])
        .collect();
    assert_eq!(names, ["h1", "h"]);
}

/// Validation reports an incomplete tag. The lexer has no character
/// to diagnose at EOF and must keep the final token within the source.
#[test]
fn eof_inside_a_tag_does_not_create_a_bad_character() {
    for (src, last) in [("<title", "title"), ("<p>雪</", "</"), ("<p>雪</p", "p")] {
        let lexed = emela_syntax::lex_with(src, MARKUP);
        assert!(lexed.diagnostics.is_empty(), "{src}: {lexed:?}");
        let token = lexed.tokens.last().unwrap();
        assert_eq!(usize::from(token.range.end()), src.len());
        assert_eq!(&src[token.range], last);
    }
}
