//! Lexes `test_data/lexer/*.emel` and snapshots the tokens and diagnostics.

use std::fmt::Write;

use emela_syntax::lex;

#[test]
fn lexer_snapshots() {
    insta::glob!("../test_data/lexer", "*.emel", |path| {
        let src = std::fs::read_to_string(path).unwrap();
        insta::assert_snapshot!(dump(&src));
    });
}

/// One token per line as `KIND@start..end "text"`, followed by the diagnostics as
/// `error[E1001]@start..end: message`.
fn dump(src: &str) -> String {
    let lexed = lex(src);
    let mut out = String::new();
    for token in &lexed.tokens {
        let range = token.range;
        let text = &src[range];
        writeln!(out, "{:?}@{:?} {text:?}", token.kind, range).unwrap();
    }
    for diagnostic in &lexed.diagnostics {
        let range = diagnostic.range;
        writeln!(
            out,
            "error[{}]@{range:?}: {}",
            diagnostic.code, diagnostic.message
        )
        .unwrap();
    }
    out
}

/// [lex.source], [lex.comment]: only CR followed by LF belongs to a line break.
#[test]
fn source_separators() {
    use emela_syntax::SyntaxKind::{COMMENT, NEWLINE};

    for newline in ["\n", "\r\n"] {
        let src = format!("# λ{newline}\tname");
        let lexed = lex(&src);
        assert!(lexed.diagnostics.is_empty());
        assert_eq!(lexed.tokens[0].kind, COMMENT);
        assert_eq!(&src[lexed.tokens[0].range], "# λ");
        assert_eq!(lexed.tokens[1].kind, NEWLINE);
        assert_eq!(&src[lexed.tokens[1].range], newline);
    }
    for separator in ["\r", "\u{a0}", "\u{3000}", ";"] {
        let src = format!("a{separator}b");
        let lexed = lex(&src);
        let [d] = lexed.diagnostics.as_slice() else {
            panic!("{}", dump(&src));
        };
        assert_eq!(d.code.as_str(), "E1005");
        assert_eq!(&src[d.range], separator);
    }
}

/// [grammar.lex], [lex.literal]: the first digit cannot be replaced by a separator.
#[test]
fn first_digit_after_prefix_or_exponent() {
    for (valid, invalid) in [
        ("0xA_f", "0x_f"),
        ("0b1_0", "0b_0"),
        ("1.0E+1_2", "1.0E_2"),
        ("1.0e-1_2", "1.0e_2"),
    ] {
        assert!(lex(valid).diagnostics.is_empty(), "{valid}");
        let src = format!("({invalid})");
        let lexed = lex(&src);
        let [d] = lexed.diagnostics.as_slice() else {
            panic!("{}", dump(&src));
        };
        assert_eq!(d.code.as_str(), "E1004");
        assert_eq!(&src[d.range], invalid);
    }
}
