//! Parser tests. Snapshots the tree and diagnostics for `test_data/parser/{ok,err}/*.emel`, and
//! checks that the ok inputs have no diagnostics.

use emela_syntax::{DiagnosticCode, parse};

#[test]
fn ok_snapshots() {
    insta::glob!("../test_data/parser/ok", "*.emel", |path| {
        let src = std::fs::read_to_string(path).unwrap();
        let parse = parse(&src);
        assert!(parse.diagnostics().is_empty(), "{}", parse.debug_dump());
        insta::assert_snapshot!(parse.debug_dump());
    });
}

#[test]
fn err_snapshots() {
    insta::glob!("../test_data/parser/err", "*.emel", |path| {
        let src = std::fs::read_to_string(path).unwrap();
        insta::assert_snapshot!(parse(&src).debug_dump());
    });
}
use proptest::prelude::*;

proptest! {
    #[test]
    fn 任意の文字列で無損失(src in any::<String>()) {
        let parse = parse(&src);
        prop_assert_eq!(parse.syntax().text().to_string(), src);
    }

    /// Input biased toward characters that tend to form tokens.
    #[test]
    fn コードらしい文字列で無損失(src in r##"[a-zA-Z_0-9 \t\n(){}\[\],.:=|>+\-*/%!<&"#\\]{0,64}"##) {
        let parse = parse(&src);
        prop_assert_eq!(parse.syntax().text().to_string(), src);
    }

    /// Input rich in declaration keywords and separators, to exercise declarations and recovery.
    #[test]
    fn 宣言らしい文字列で無損失(
        src in r##"(fn |pub |opaque |suspend |type |enum |error |const |effect |handler |layer |trait |impl |import |derive |init |release |@external|@test|## d\n|[A-Z][a-z]+|[a-z]+|[A-Z]|[(){}\[\],.:=|+\->]| |\n){0,40}"##
    ) {
        let parse = parse(&src);
        prop_assert_eq!(parse.syntax().text().to_string(), src);
    }

    /// Input biased toward pieces of multiline strings, interpolations and escapes.
    #[test]
    fn 文字列らしい文字列で無損失(
        src in r##"("""|"|#\{|\}|\\|u\{|0x|0b|\n|  |=|\(|\)|fn |[a-z0-9]){0,40}"##
    ) {
        let parse = parse(&src);
        prop_assert_eq!(parse.syntax().text().to_string(), src);
    }
}

/// The lexer's diagnostics come before the parser's, even when the parser's is earlier in the
/// source.
#[test]
fn 字句の診断を構文の診断より先に並べる() {
    let parse = parse("fn (\nü");
    let diagnostics = parse.diagnostics();
    let dump = parse.debug_dump();
    assert_eq!(
        diagnostics[0].code,
        DiagnosticCode::UnrecognizedCharacter,
        "{dump}"
    );
    assert!(diagnostics.len() > 1, "{dump}");
    assert!(
        diagnostics[1..]
            .iter()
            .any(|d| d.range.start() < diagnostics[0].range.start()),
        "{dump}"
    );
}

/// Telling an annotated variant from the next declaration looks over the whole argument list of
/// the attribute, which may be longer than the parser's fuel.
#[test]
fn 長い属性の引数を先読みしても止まらない() {
    let args = vec!["1"; 300].join(", ");
    for src in [
        format!("enum Status {{\n  @deprecated({args})\n  Open\n}}\n"),
        format!("enum Status {{\n  @deprecated({args}"),
    ] {
        let parse = parse(&src);
        assert!(
            parse.debug_dump().contains("VARIANT"),
            "{}",
            parse.debug_dump()
        );
    }
}

/// `for` in the old impl head `impl Show for User` is E1402 and nothing else (`[trait.impl]`,
/// `[diag.list]`).
#[test]
fn 古い_impl_の頭の_for_は_e1402_だけになる() {
    let parse = parse("impl Show for User {\n  fn show() {\n    \"\"\n  }\n}\n");
    let dump = parse.debug_dump();
    let errors: Vec<_> = parse.diagnostics().iter().map(|d| d.code).collect();
    assert_eq!(errors, [DiagnosticCode::OldImplHead], "{dump}");
    assert!(parse.warnings().is_empty(), "{dump}");
}

/// `for`, `break` and `yield` are reserved words (`[kw.reserved]`) with syntax of their own, and not
/// names.
#[test]
fn for_と_yield_の構文木() {
    let ok = parse(
        "fn f() {\n  for (i, Some(x)) <- g(a, b) { yield x + 1 }\n  for _ <- g() { break }\n}\n",
    );
    let dump = ok.debug_dump();
    assert!(ok.diagnostics().is_empty(), "{dump}");
    for kind in ["FOR_EXPR", "YIELD_EXPR", "BREAK_EXPR"] {
        assert!(dump.contains(kind), "{dump}");
    }
    for word in ["for", "break", "yield"] {
        let parse = parse(&format!("fn f({word}: Int) -> Int {{\n  1\n}}\n"));
        assert!(!parse.diagnostics().is_empty(), "{word}");
    }
}

/// `pure` is a keyword only before a top-level `fn` or `suspend fn` (`[kw.contextual]`): the name
/// of the declaration is still the name after `fn`, and `pure` stays a name elsewhere. On a fn that
/// is not external, or is a `suspend fn`, it is E5005 (`[ext.decl]`).
#[test]
fn pure_fn() {
    use emela_syntax::ast::AstNode;
    let ok = "@external(js, \"a\")\npub pure fn sin(x: Float) -> Float\n\n@external(js, \"b\")\npure fn cos(x: Float) -> Float\n\nfn pure(pure: Int) -> Int {\n  y = pure\n  pure\n}\n\nfn f() -> Int { pure(1) }\n";
    let parsed = parse(ok);
    assert!(
        parsed.diagnostics().is_empty(),
        "{:?}",
        parsed.diagnostics()
    );
    let found: Vec<_> = parsed
        .syntax()
        .descendants()
        .filter_map(emela_syntax::ast::FnDecl::cast)
        .map(|f| (f.name().unwrap().text().to_owned(), f.is_pure()))
        .collect();
    let expected = [("sin", true), ("cos", true), ("pure", false), ("f", false)];
    assert_eq!(found, expected.map(|(n, p)| (n.to_owned(), p)));

    for (src, message) in [
        (
            "pure fn f() -> Int { 1 }\n",
            "`pure` can only be written on an external function",
        ),
        (
            "@external(js, \"a\")\npure fn f() -> Int { 1 }\n",
            "`pure` can only be written on an external function",
        ),
        (
            "@external(js, \"a\")\npure suspend fn f() -> Int\n",
            "an external `suspend fn` cannot be `pure`",
        ),
    ] {
        let parsed = parse(src);
        let d = parsed
            .diagnostics()
            .iter()
            .find(|d| d.code == DiagnosticCode::MisplacedPure)
            .unwrap_or_else(|| panic!("{src}: {:?}", parsed.diagnostics()));
        assert_eq!(d.message, message);
        assert_eq!(&src[std::ops::Range::<usize>::from(d.range)], "pure");
        assert_eq!(d.help.as_deref(), Some("remove `pure`"));
    }

    // In a block, an impl and a handler it is not a keyword.
    for src in [
        "fn f() {\n  pure fn g() { 1 }\n}\n",
        "handler Host: Dice {\n  pure fn g() { 1 }\n}\n",
    ] {
        assert!(!parse(src).diagnostics().is_empty(), "{src}");
    }
}
