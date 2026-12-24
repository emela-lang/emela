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

/// `for` in the old impl head `impl Show for User` is E1402 and not W1001; a `for` written as a
/// name in the body of the same impl is W1001 (`[kw.future]`, `[trait.impl]`, `[diag.list]`).
#[test]
fn 古い_impl_の頭の_for_には_w1001_を出さない() {
    let parse = parse("impl Show for User {\n  fn show(for) {\n    \"\"\n  }\n}\n");
    let dump = parse.debug_dump();
    let errors: Vec<_> = parse.diagnostics().iter().map(|d| d.code).collect();
    assert_eq!(errors, [DiagnosticCode::OldImplHead], "{dump}");
    let warnings: Vec<_> = parse
        .warnings()
        .iter()
        .map(|d| (d.code, d.range.start()))
        .collect();
    assert_eq!(
        warnings,
        [(DiagnosticCode::FutureReservedName, 31.into())],
        "{dump}"
    );
}

/// `for` starts a `for` where a pattern and `<-` follow it, and is a name elsewhere until 0.30
/// (W1001, `[kw.future]`). `yield` is a word of the grammar; whether the module may use it is
/// decided by name resolution.
#[test]
fn for_と_yield_の構文木() {
    let tree = |src: &str| {
        let parse = parse(src);
        assert!(parse.diagnostics().is_empty(), "{}", parse.debug_dump());
        (parse.debug_dump(), parse.warnings().len())
    };
    let (dump, warnings) = tree("fn f() {\n  for (i, Some(x)) <- g(a, b) { yield x + 1 }\n}\n");
    assert!(
        dump.contains("FOR_EXPR") && dump.contains("YIELD_EXPR"),
        "{dump}"
    );
    assert_eq!(warnings, 0, "{dump}");
    let (dump, warnings) = tree("fn f(for) {\n  x = for + 1\n  for(x)\n  y <- Eff\n}\n");
    assert!(!dump.contains("FOR_EXPR"), "{dump}");
    assert_eq!(warnings, 3, "{dump}");
}
