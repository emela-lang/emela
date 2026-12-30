//! Rewrites shared by the formatter and diagnostics.

use emela_syntax::ast::AstNode;
use emela_syntax::{parse, rewrite};

/// An empty uses clause on a suspend fn does not declare purity (`[ext.decl]`).
#[test]
fn only_an_ordinary_external_can_be_rewritten_to_pure_fn() {
    let external = r#"@external(js, "read")"#;
    for (annotation, prefix, rewritable) in [
        (external, "", true),
        (external, "suspend ", false),
        (external, "pure ", false),
        ("@intrinsic", "", false),
    ] {
        let src = format!("{annotation}\n{prefix}fn read() -> Int uses {{}}\n");
        let parsed = parse(&src);
        assert_eq!(parsed.diagnostics(), []);
        let f = parsed.tree().fn_decls().next().unwrap();
        assert_eq!(f.is_suspend(), prefix == "suspend ");
        assert_eq!(f.is_pure(), prefix == "pure ");
        let clause = rewrite::uses_nothing_external(f.syntax());
        assert_eq!(
            clause.map(|n| n.text().to_string()).as_deref(),
            rewritable.then_some("uses {}"),
            "{src}"
        );
    }
}

#[test]
fn making_an_external_pure_must_not_lose_an_effect_or_a_comment() {
    for clause in ["uses { Db }", "uses { # retained\n}"] {
        let src = format!("@external(js, \"read\")\nfn read() -> Int {clause}\n");
        let parsed = parse(&src);
        assert_eq!(parsed.diagnostics(), []);
        let f = parsed.tree().fn_decls().next().unwrap();
        assert!(
            rewrite::uses_nothing_external(f.syntax()).is_none(),
            "{clause}"
        );
    }
}
