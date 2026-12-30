use super::*;

/// `[fn.loop]` distinguishes the evaluation of another loop's arguments from
/// recursion inside that loop. The call and the enclosing construct have separate labels.
#[test]
fn nested_loop_diagnostics_point_at_the_inner_loop() {
    use emela_resolve::NotTail;
    let src = "fn f() { loop go(i: 0) { loop inner(j: go(i)) { go(j) } } }\n";
    let (_, _, errors) = resolve_files(&[("main.emel", src)], &[], &[]);
    let reasons: Vec<_> = errors
        .iter()
        .map(|d| {
            let DiagnosticKind::LoopCallNotTail { reason, at, .. } = &d.kind else {
                panic!("{d:?}")
            };
            assert_eq!(&src[*at], "loop inner(j: go(i)) { go(j) }");
            (&src[d.range.unwrap()], reason.clone())
        })
        .collect();
    assert_eq!(
        reasons,
        [
            ("go(i)", NotTail::LoopInit),
            ("go(j)", NotTail::Loop("inner".into()))
        ]
    );
}

#[test]
fn tail_position_ends_at_the_next_statement_or_a_postfix_operator() {
    use emela_resolve::NotTail::*;
    let src = r#"error Bad
effect Cache {}
handler Memory(n: Int): Cache {
  init(n: Int) { Self(n:) }
}
fn f() {
  loop go(i: 1) {
    go(i)
    next = i + 1
    go(next)!
  }
  loop incr() { incr() + 1 }
  loop flip() { !flip() }
  loop neg() { -neg() }
  loop either() { either() || either() }
  loop fill() { with Memory(fill()) { fill() } }
  loop delayed() { || delayed() }
  loop again() { again()? }
  loop retry() { retry()?Bad? }
}
"#;
    let (_, _, errors) = resolve_files(&[("main.emel", src)], &[], &[OPTION_ERROR_OPERATORS]);
    let reasons: Vec<_> = errors
        .into_iter()
        .map(|d| match d.kind {
            DiagnosticKind::LoopCallNotTail { reason, at, .. } => (reason, &src[at]),
            _ => panic!("{d:?}"),
        })
        .collect();
    assert_eq!(
        reasons,
        [
            (LaterStatement, "next = i + 1"),
            (Divert, "go(next)!"),
            (Operator("+".into()), "incr() + 1"),
            (Operator("!".into()), "!flip()"),
            (Operator("-".into()), "-neg()"),
            (Operator("||".into()), "either() || either()"),
            (Argument, "with Memory(fill()) { fill() }"),
            (WithBody, "with Memory(fill()) { fill() }"),
            (Lambda, "|| delayed()"),
            (Rejoin { named: false }, "again()?"),
            (Rejoin { named: true }, "retry()?Bad?"),
        ]
    );
}

/// `[fn.loop]` permits a break only in the loop's own body.
#[test]
fn break_does_not_cross_a_function_boundary() {
    let src = "fn f(xs) {\n  break\n  for x <- xs { || break }\n}\n";
    let (_, _, errors) = resolve_files(&[("main.emel", src)], &[], &[]);
    let inside: Vec<_> = errors
        .into_iter()
        .map(|d| {
            assert_eq!(&src[d.range.unwrap()], "break");
            let DiagnosticKind::BreakOutsideFor { in_function } = d.kind else {
                panic!("{d:?}")
            };
            in_function
        })
        .collect();
    assert_eq!(inside, [false, true]);
}

/// `break` passes through a catch-all inside the loop, and stops at the
/// loop boundary (`[fn.loop]`). Its two generated arms point to different keywords.
#[test]
fn break_passes_through_a_wildcard_escape() {
    use emela_resolve::hir::PatKind;
    let generator = r#"pub enum Step[Y, A] { Yielded(Y), Done(A) }
@intrinsic
pub effect Generator {}
@intrinsic
pub handler Generator: Generator
error Break
"#;
    let src = "fn f(xs) {\n  for x <- xs {\n    if x { break }\n    () escape { _ -> () }\n    { break } escape { _ -> () }\n  }\n}\n";
    let (p, _, errors) = resolve_files(&[("main.emel", src)], &[("Std.Generator", generator)], &[]);
    assert_eq!(errors, []);
    let tag = def_named(&p, "Break", DefKind::Error);
    let mut arms = Vec::new();
    for expr in p.exprs.values() {
        let ExprKind::Escape { arms: cases, .. } = &expr.kind else {
            continue;
        };
        let first = &cases[0];
        let pat = &p.pats[first.pat];
        if matches!(pat.kind, PatKind::Wild) {
            arms.push((&src[pat.span.range], cases.len(), false));
            continue;
        }
        assert!(matches!(pat.kind, PatKind::Ctor { res: Res::Def(id), .. } if id == tag));
        arms.push((
            &src[pat.span.range],
            cases.len(),
            matches!(p.exprs[first.body].kind, ExprKind::Fail(_)),
        ));
    }
    arms.sort();
    assert_eq!(
        arms,
        [("_", 1, false), ("escape", 2, true), ("for", 1, false)]
    );
}

/// The fallback of a pattern ensure has a synthetic wildcard. The guard
/// and remainder see the new binding, but the fallback sees the parameter.
#[test]
fn instead_span_and_binding_scope() {
    use emela_resolve::hir::PatKind;
    let src = "fn f(x) {\n  ensure Some(x) = x where x > 0 instead { x }\n  x\n}\n";
    let (p, _, errors) = resolve_files(&[("main.emel", src)], &[], &[emela_resolve::ENSURE]);
    assert_eq!(errors, []);
    let patterns: Vec<_> = p
        .instead_pats
        .iter()
        .map(|(id, _)| {
            assert_eq!(p.pats[id].kind, PatKind::Wild);
            &src[p.pats[id].span.range]
        })
        .collect();
    assert_eq!(patterns, ["instead { x }"]);
    let mut uses: Vec<_> = p
        .refs
        .iter()
        .filter_map(|r| match r.target {
            RefTarget::Local(id) => Some((r.span.range.start(), id)),
            _ => None,
        })
        .collect();
    uses.sort_by_key(|u| u.0);
    let locals: Vec<_> = uses.iter().map(|u| u.1).collect();
    let [value, guard, fallback, rest] = locals.as_slice() else {
        panic!("{uses:?}")
    };
    assert_eq!(value, fallback);
    assert_eq!(guard, rest);
    assert_ne!(value, rest);
    assert_eq!(p.locals[*value].kind, emela_resolve::hir::LocalKind::Param);
    assert_eq!(
        p.locals[*rest].kind,
        emela_resolve::hir::LocalKind::ArmBinding
    );
}

/// An invalid `?T?` revises just the error from resolving T. An earlier
/// kind error in the same function must keep its own diagnostic and span.
#[test]
fn rejoin_diagnostics_do_not_relabel_earlier_errors() {
    let src = "type File(id: Int)\nfn f() {\n  Int\n  1?File?\n}\n";
    let (_, _, errors) = resolve_files(&[("main.emel", src)], &[], &[OPTION_ERROR_OPERATORS]);
    let [value, tag] = errors.as_slice() else {
        panic!("{errors:?}")
    };
    assert_eq!(&src[value.range.unwrap()], "Int");
    assert!(
        matches!(value.kind, DiagnosticKind::WrongKind { .. }),
        "{value:?}"
    );
    assert_eq!(&src[tag.range.unwrap()], "File");
    assert!(
        matches!(tag.kind, DiagnosticKind::RejoinNotError { .. }),
        "{tag:?}"
    );
}

/// Only a one-argument lambda is already in generator form. For other
/// arities the generated call must remain for type checking.
#[test]
fn an_invalid_generator_arity_is_not_silently_adapted() {
    use emela_resolve::hir::LocalKind;
    for (source, wrapped) in [("|out| 1", false), ("|| 1", true), ("|a, b| 1", true)] {
        let src = format!("fn f() {{ for x <- {source} {{ () }} }}\n");
        let p = program(&src);
        let (params, body) = p
            .exprs
            .values()
            .filter_map(|expr| match &expr.kind {
                ExprKind::Lambda { params, body } if &src[expr.span.range] == source => {
                    Some((params, *body))
                }
                _ => None,
            })
            .next_back()
            .unwrap();
        assert_eq!(params.len(), 2, "{source}");
        let out = &p.locals[params[0].local];
        assert_eq!(out.kind == LocalKind::ForSource, wrapped, "{source}");
        assert_eq!(
            matches!(p.exprs[body].kind, ExprKind::Call { .. }),
            wrapped,
            "{source}"
        );
    }
}

/// E2106 explains which parameter needs an initial value. An unrelated
/// use of a type in the same expression keeps the ordinary kind error.
#[test]
fn loop_initializer_help_is_limited_to_the_whole_initializer() {
    let src = "fn f() { loop go(i: Int, j: 1 + Int) { i + j } }\n";
    let (_, _, errors) = resolve_files(&[("main.emel", src)], &[], &[]);
    let [init, operand] = errors.as_slice() else {
        panic!("{errors:?}")
    };
    assert_eq!(
        init.kind,
        DiagnosticKind::TypeAsLoopInit {
            name: "Int".into(),
            found: "type",
            param: "i".into()
        }
    );
    assert!(
        matches!(operand.kind, DiagnosticKind::WrongKind { .. }),
        "{operand:?}"
    );
}
