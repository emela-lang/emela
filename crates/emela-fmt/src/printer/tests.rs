use super::{Printer, render};
use emela_syntax::{SyntaxKind, parse};

#[test]
fn verbatim_claims_internal_comments_and_prints_the_trailing_one_once() {
    let src = "fn f() {\n  call(1, # first\n    2) # result\n}\n";
    let tree = parse(src).syntax();
    let call = tree
        .descendants()
        .find(|n| n.kind() == SyntaxKind::CALL_EXPR)
        .unwrap();
    let mut printer = Printer::new(&tree, 80);
    assert_eq!(
        render(&printer.verbatim(&call), 80),
        "call(1, # first\n    2) # result"
    );
    assert_eq!(printer.remaining_comments(), 0);
}

#[test]
fn a_bare_effect_name_prints_at_any_width_without_a_trailing_comma() {
    for (name, expected, width) in [
        ("Storage", "Storage", 1),
        ("Storage [ Int ]", "Storage[Int]", 80),
    ] {
        let tree = parse(&format!("type Handle(id: Int) uses {name}\n"));
        assert_eq!(tree.diagnostics(), []);
        let tree = tree.syntax();
        let effect = tree
            .descendants()
            .find(|n| n.kind() == SyntaxKind::EFFECT_SET)
            .unwrap();
        let mut printer = Printer::new(&tree, width);
        assert_eq!(render(&printer.node(&effect), width), expected);
    }
}

/// Before the final whitespace pass, the printer itself terminates a
/// nonempty file with a newline, including a file containing only comments.
#[test]
fn root_terminates_its_output_and_consumes_comments() {
    for (src, count) in [
        ("fn f() {}", 0),
        ("# header\n# footer", 2),
        ("fn f() {} # note", 1),
    ] {
        let root = parse(src).syntax();
        let mut printer = Printer::new(&root, 80);
        assert_eq!(printer.remaining_comments(), count);
        assert_eq!(render(&printer.root(&root), 80), format!("{src}\n"));
        assert_eq!(printer.remaining_comments(), 0);
    }
}
