//! Diagnostic codes and source ranges at the boundaries of syntax recovery.

use emela_syntax::{DiagnosticCode, SyntaxFeatures, parse_with};

/// E1116 needs a complete alternative. While the user is still writing
/// it, the parser already reports the missing keyword or block.
#[test]
fn a_final_ensure_needs_both_instead_and_its_block() {
    let features = SyntaxFeatures {
        ensure: true,
        ..Default::default()
    };
    for (tail, complete) in [
        ("instead { 0 }", true),
        ("{ 0 }", false),
        ("instead", false),
        ("instead 0", false),
    ] {
        let src = format!("fn f(x) {{ ensure x {tail} }}\n");
        let parsed = parse_with(&src, features);
        let ranges: Vec<_> = parsed
            .diagnostics()
            .iter()
            .filter(|d| d.code == DiagnosticCode::EnsureWithoutRest)
            .map(|d| &src[d.range])
            .collect();
        if complete {
            assert_eq!(ranges, ["ensure"]);
        } else {
            assert!(ranges.is_empty(), "{tail}");
            assert!(!parsed.diagnostics().is_empty(), "{tail}");
        }
    }
}

/// Report the misplaced attribute once (`[fn.local]`), while still
/// checking the expression in the body.
#[test]
fn a_local_fn_skips_export_validation_but_not_body_validation() {
    let src = r#"fn outer() {
  @export(js, "inner")
  fn inner() { _ }
  inner()
}
"#;
    let parsed = emela_syntax::parse(src);
    let diagnostics: Vec<_> = parsed
        .diagnostics()
        .iter()
        .map(|d| (d.code, &src[d.range]))
        .collect();
    assert_eq!(
        diagnostics,
        [
            (DiagnosticCode::LocalFnModifier, r#"@export(js, "inner")"#),
            (DiagnosticCode::PatternFormOutsidePattern, "_"),
        ]
    );
}

/// Validation finds the old guard after the parser has already found
/// the reserved word. Both diagnostics follow the order of the source.
#[test]
fn a_guard_and_a_reserved_word_are_reported_in_source_order() {
    let src = "fn f(x) {\n  x match {\n    a if a > 0 -> 1\n    a where a < 0 -> -1\n    _ -> nil\n  }\n}\n";
    let parsed = emela_syntax::parse(src);
    let [guard, reserved] = parsed.diagnostics() else {
        panic!("{}", parsed.debug_dump());
    };
    assert_eq!(guard.code, DiagnosticCode::GuardAfterIf);
    assert_eq!(&src[guard.range], "if");
    assert_eq!(reserved.code, DiagnosticCode::ExpectedNode);
    assert_eq!(&src[reserved.range], "nil");
}

/// A constructor, with or without arguments, is an initializer. Only
/// the brackets of the type written in the third position need a fix.
#[test]
fn loop_initializers_distinguish_constructors_from_type_arguments() {
    let src = "fn f() { loop go(head: Some(1), tail: None, rest: List[Int]) { head } }\n";
    let parsed = emela_syntax::parse(src);
    let [error] = parsed.diagnostics() else {
        panic!("{}", parsed.debug_dump());
    };
    assert_eq!(error.code, DiagnosticCode::ExpectedToken);
    assert_eq!(&src[error.range], "[");
    assert!(error.help.as_deref().unwrap().contains("`rest`"));
}
