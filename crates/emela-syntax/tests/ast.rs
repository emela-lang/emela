//! Uses the typed AST through the public API.

use emela_syntax::ast::{AstNode, Expr, LoopExpr, ParamList, Stmt};
use emela_syntax::parse;

#[test]
fn 部分更新の_spread() {
    let parse = parse("fn f() {\n  User(name: \"b\", ..user)\n  g(x)\n}");
    assert!(parse.diagnostics().is_empty(), "{}", parse.debug_dump());
    let body = parse.tree().fn_decls().next().unwrap().body().unwrap();
    let calls: Vec<_> = body
        .stmts()
        .map(|s| match s {
            Stmt::Expr(Expr::CallExpr(call)) => call,
            _ => panic!("expected a call"),
        })
        .collect();
    let spread = calls[0].spread().expect("expected `..user`");
    assert_eq!(spread.syntax().text().to_string(), "user");
    assert_eq!(calls[0].args().count(), 2);
    assert!(calls[1].spread().is_none());
}

#[test]
fn 無名関数の引数のパターン() {
    let parse = parse("fn f() {\n  g = |x: Int, (a, b): (Int, Int), _| a\n}");
    assert!(parse.diagnostics().is_empty(), "{}", parse.debug_dump());
    let list = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ParamList::cast)
        .last()
        .unwrap();
    let params: Vec<(String, String, String)> = list
        .params()
        .map(|p| {
            let text = |n: Option<String>| n.unwrap_or_default();
            (
                text(p.name().map(|t| t.text().to_owned())),
                text(p.pattern().map(|n| n.text().to_string())),
                text(p.ty().map(|n| n.text().to_string())),
            )
        })
        .collect();
    let s = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
    assert_eq!(
        params,
        [
            s("x", "", "Int"),
            s("", "(a, b)", "(Int, Int)"),
            s("", "_", ""),
        ]
    );
}

#[test]
fn 局所関数は文になる() {
    let src = "fn f() -> Int {\n  ## 説明\n  fn go(n: Int) -> Int { n }\n  go(1)\n}";
    let parse = parse(src);
    assert!(parse.diagnostics().is_empty(), "{}", parse.debug_dump());
    let body = parse.tree().fn_decls().next().unwrap().body().unwrap();
    let stmts: Vec<_> = body.stmts().collect();
    let Stmt::LocalFn(local) = &stmts[0] else {
        panic!("expected a local fn: {stmts:?}");
    };
    assert_eq!(local.name().unwrap().text(), "go");
    assert_eq!(local.param_list().unwrap().params().count(), 1);
    assert_eq!(local.ret_type().unwrap().text().to_string(), "Int");
    assert_eq!(local.body().unwrap().syntax().text().to_string(), "{ n }");
    assert!(local.syntax().text().to_string().starts_with("## 説明"));
    assert!(matches!(stmts[1], Stmt::Expr(Expr::CallExpr(_))));
    // A local fn is not a declaration of the module.
    assert_eq!(parse.tree().fn_decls().count(), 1);
}

#[test]
fn ループ式は名前と初期値と本体を持つ() {
    let src = "fn f(to: Int) -> Int {\n  loop go(to:, acc: 0) -> Int { acc }\n}";
    let parse = parse(src);
    assert!(parse.diagnostics().is_empty(), "{}", parse.debug_dump());
    let body = parse.tree().fn_decls().next().unwrap().body().unwrap();
    let Some(Stmt::Expr(Expr::Other(node))) = body.stmts().next() else {
        panic!("expected an expression");
    };
    let lp = LoopExpr::cast(node).unwrap();
    assert_eq!(lp.name().unwrap().text(), "go");
    let params: Vec<_> = lp
        .params()
        .map(|p| {
            (
                p.name().unwrap().text().to_owned(),
                p.value().map(|v| v.syntax().text().to_string()),
            )
        })
        .collect();
    assert_eq!(
        params,
        [
            ("to".to_owned(), None),
            ("acc".to_owned(), Some("0".to_owned()))
        ]
    );
    assert_eq!(lp.ret_type().unwrap().text().to_string(), "Int");
    assert_eq!(lp.body().unwrap().syntax().text().to_string(), "{ acc }");
}

#[test]
fn a_delegation_has_a_callee_instead_of_a_body() {
    use emela_syntax::ast::HandlerDecl;
    let src =
        "handler Proxy[A](target: use Log[A]): Log[A] {\n  fn write by self.target.write\n}\n";
    let parsed = parse(src);
    assert_eq!(parsed.diagnostics(), []);
    let handler = parsed
        .syntax()
        .descendants()
        .find_map(HandlerDecl::cast)
        .unwrap();
    assert_eq!(handler.name().unwrap().text(), "Proxy");
    assert_eq!(handler.type_param_list().unwrap().text(), "[A]");
    assert_eq!(
        handler.field_list().unwrap().syntax().text(),
        "(target: use Log[A])"
    );
    let f = handler.fns().next().unwrap();
    assert_eq!(f.name().unwrap().text(), "write");
    assert!(f.body().is_none());
    assert!(f.param_list().is_none());
    let callee = f.delegation().unwrap().callee().unwrap();
    assert_eq!(callee.syntax().text(), "self.target.write");
}

#[test]
fn ensure_separates_the_pattern_value_guard_and_alternative() {
    use emela_syntax::{SyntaxFeatures, parse_with};
    let src = "\
fn f(x) {
  ensure Some(n) = x where n > 0 instead { 0 }
  ensure ready(n) instead { 1 }
  n
}
";
    let parsed = parse_with(
        src,
        SyntaxFeatures {
            ensure: true,
            ..Default::default()
        },
    );
    assert_eq!(parsed.diagnostics(), []);
    let body = parsed.tree().fn_decls().next().unwrap().body().unwrap();
    let mut stmts = body.stmts();
    let Some(Stmt::Ensure(pattern)) = stmts.next() else {
        panic!("expected pattern ensure")
    };
    assert!(pattern.is_pattern_form());
    assert_eq!(pattern.pattern().unwrap().syntax().text(), "Some(n)");
    assert_eq!(pattern.value().unwrap().syntax().text(), "x");
    assert_eq!(pattern.guard().unwrap().text(), "where n > 0");
    assert_eq!(pattern.instead_token().unwrap().text(), "instead");
    assert_eq!(pattern.instead().unwrap().syntax().text(), "{ 0 }");
    let Some(Stmt::Ensure(condition)) = stmts.next() else {
        panic!("expected condition ensure")
    };
    assert!(!condition.is_pattern_form());
    assert!(condition.pattern().is_none());
    assert_eq!(condition.value().unwrap().syntax().text(), "ready(n)");
    assert!(condition.guard().is_none());
    assert_eq!(condition.instead().unwrap().syntax().text(), "{ 1 }");
}

#[test]
fn an_effect_alias_needs_a_path_and_nothing_after_it() {
    for (rhs, valid) in [("Store", true), ("Store.open()", false), ("42", false)] {
        let src = format!("fn f() {{\n  db <- {rhs}\n  ()\n}}\n");
        let parsed = parse(&src);
        assert_eq!(parsed.diagnostics().is_empty(), valid, "{rhs}");
        let body = parsed.tree().fn_decls().next().unwrap().body().unwrap();
        let mut stmts = body.stmts();
        let Some(Stmt::EffectAlias(alias)) = stmts.next() else {
            panic!("{}", parsed.debug_dump());
        };
        assert!(matches!(stmts.next(), Some(Stmt::Expr(_))));
        assert_eq!(alias.name().unwrap().text(), "db");
        assert_eq!(alias.is_malformed(), !valid, "{rhs}");
    }
}

#[test]
fn the_capability_bound_belongs_to_the_type_declaration() {
    use emela_syntax::{SyntaxKind, ast::TypeDecl};
    let parsed = parse("@intrinsic\npub type Task[A] uses Tasks\n");
    assert_eq!(parsed.diagnostics(), []);
    let ty = parsed
        .syntax()
        .descendants()
        .find_map(TypeDecl::cast)
        .unwrap();
    let bound = ty
        .syntax()
        .children()
        .find(|n| n.kind() == SyntaxKind::USES_CLAUSE)
        .unwrap();
    assert_eq!(bound.text(), "uses Tasks");
}

/// A missing colon should be diagnosed without losing the member's
/// effect list or consuming the next declaration.
#[test]
fn handler_member_effects_survive_a_missing_colon() {
    use emela_syntax::{DiagnosticCode, ast::EffectDecl};
    for colon in [":", ""] {
        let src = format!(
            "\
effect Files[A] {{
  handler Open(path: String){colon} Read[A] + Write[A]
  suspend handler Wait(): Ready
}}
"
        );
        let parsed = parse(&src);
        if colon.is_empty() {
            let [d] = parsed.diagnostics() else {
                panic!("{}", parsed.debug_dump())
            };
            assert_eq!(d.code, DiagnosticCode::ExpectedToken);
        } else {
            assert_eq!(parsed.diagnostics(), []);
        }
        let files = parsed
            .syntax()
            .descendants()
            .find_map(EffectDecl::cast)
            .unwrap();
        assert_eq!(files.type_params().unwrap().text(), "[A]");
        let members: Vec<_> = files.members().collect();
        let [open, wait] = members.as_slice() else {
            panic!("{members:?}")
        };
        assert!(!open.is_suspend());
        assert!(wait.is_suspend());
        assert_eq!(open.name().unwrap().text(), "Open");
        assert_eq!(wait.name().unwrap().text(), "Wait");
        assert_eq!(open.param_list().unwrap().syntax().text(), "(path: String)");
        let effects: Vec<_> = open
            .effects()
            .map(|e| e.syntax().text().to_string())
            .collect();
        assert_eq!(effects, ["Read[A]", "Write[A]"]);
        assert_eq!(
            wait.effects()
                .next()
                .unwrap()
                .path()
                .unwrap()
                .syntax()
                .text(),
            "Ready"
        );
    }
}

#[test]
fn intrinsic_handlers_can_declare_their_init_without_implementing_it() {
    use emela_syntax::ast::Item;
    let parsed = parse(include_str!(
        "../test_data/parser/ok/intrinsic_handler.emel"
    ));
    assert_eq!(parsed.diagnostics(), []);
    let tree = parsed.tree();
    let mut handlers = tree.items().map(|item| {
        let Item::Handler(handler) = item else {
            panic!("{item:?}")
        };
        handler
    });
    for _ in 0..2 {
        let queue = handlers.next().unwrap();
        assert_eq!(queue.name().unwrap().text(), "Queue");
        assert!(!queue.has_body());
        assert!(queue.declares_only());
        assert!(queue.init_params().is_none());
    }
    let background = handlers.next().unwrap();
    assert!(background.has_body());
    assert!(background.declares_only());
    assert!(background.init().is_none());
    assert!(background.init_params().is_some());
}

#[test]
fn operations_and_lifecycle_blocks_belong_to_their_own_handler() {
    use emela_syntax::ast::Item;
    let parsed = parse(include_str!("../test_data/parser/ok/handler_member.emel"));
    assert_eq!(parsed.diagnostics(), []);
    let Some(Item::Handler(files)) = parsed.tree().items().nth(1) else {
        panic!("{}", parsed.debug_dump());
    };
    let names: Vec<_> = files
        .fns()
        .map(|f| f.name().unwrap().text().to_owned())
        .collect();
    assert_eq!(names, ["count"]);
    assert!(!files.declares_only());
    assert!(files.init().is_none());
    assert!(files.release().is_none());
    let children: Vec<_> = files.inner_handlers().collect();
    let [open, memory] = children.as_slice() else {
        panic!("{children:?}")
    };
    assert_eq!(open.name().unwrap().text(), "Open");
    assert!(!open.declares_only());
    assert!(open.init().is_some());
    assert_eq!(
        open.init_params().unwrap().syntax().text(),
        "(path: String)"
    );
    assert_eq!(
        open.release().unwrap().syntax().text(),
        "{ host_close(self.handle) }"
    );
    assert_eq!(memory.name().unwrap().text(), "Memory");
    assert!(memory.init().is_none());
    assert!(memory.release().is_none());
}

/// An invalid type after a pattern still identifies the pattern form.
/// Other skipped tokens, such as a guard on a condition, do not.
#[test]
fn ensure_retains_its_form_during_recovery() {
    use emela_syntax::{SyntaxFeatures, parse_with};
    let features = SyntaxFeatures {
        ensure: true,
        ..Default::default()
    };
    for (head, pattern, value) in [
        ("x: Int", Some("x"), None),
        ("x: Int = y", Some("x"), Some("y")),
        ("x where y", None, Some("x")),
    ] {
        let src = format!("fn f() {{\n  ensure {head} instead {{ 0 }}\n  1\n}}\n");
        let parsed = parse_with(&src, features);
        assert!(!parsed.diagnostics().is_empty());
        let body = parsed.tree().fn_decls().next().unwrap().body().unwrap();
        let mut stmts = body.stmts();
        let Some(Stmt::Ensure(e)) = stmts.next() else {
            panic!("{}", parsed.debug_dump())
        };
        let text = |expr: Expr| expr.syntax().text().to_string();
        assert_eq!(e.is_pattern_form(), pattern.is_some(), "{head}");
        assert_eq!(e.pattern().map(text).as_deref(), pattern, "{head}");
        assert_eq!(e.value().map(text).as_deref(), value, "{head}");
        assert!(matches!(stmts.next(), Some(Stmt::Expr(_))));
    }
}

#[test]
fn layer_members_keep_type_arguments_separate_from_init_arguments() {
    use emela_syntax::ast::LayerDecl;
    let parsed = parse(include_str!("../test_data/parser/ok/generic_handler.emel"));
    assert_eq!(parsed.diagnostics(), []);
    let layer = parsed
        .syntax()
        .descendants()
        .find_map(LayerDecl::cast)
        .unwrap();
    let expected = [
        ("InMemoryRepo", Some("[UserId, User]"), None),
        ("Constant", None, Some("(value: 0)")),
        ("Memory", Some("[Int]"), Some("(initial: 0)")),
    ];
    let members: Vec<_> = layer.members().collect();
    assert_eq!(members.len(), expected.len());
    for (member, (path, types, args)) in members.iter().zip(expected) {
        assert_eq!(member.path().unwrap().syntax().text(), path);
        assert_eq!(
            member.type_args().map(|n| n.text().to_string()).as_deref(),
            types
        );
        assert_eq!(
            member.arg_list().map(|n| n.text().to_string()).as_deref(),
            args
        );
    }
}

#[test]
fn handler_type_parameters_and_effects_do_not_implement_operations() {
    use emela_syntax::ast::Item;
    let parsed = parse("handler Empty[T]: Marker[T] {}\n");
    assert_eq!(parsed.diagnostics(), []);
    let Some(Item::Handler(handler)) = parsed.tree().items().next() else {
        panic!("{}", parsed.debug_dump());
    };
    assert!(handler.has_body());
    assert!(handler.declares_only());
    assert_eq!(handler.fns().count(), 0);
}
