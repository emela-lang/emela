use super::*;

/// `[kw.annotation]` has just one positional string for `@key` and `@tag`.
/// Malformed arguments do not supply names to derives.
#[test]
fn field_keys_and_variant_tags() {
    use emela_resolve::hir::Fields;
    let p = program(
        r##"type Record(@key("due\u{41}t") due_at: Int, plain: Int)
enum State {
  @tag("open") Open
  @tag("") Blank
  @tag(a: "named") Named
  @tag("a", "b") Pair
  @tag("a#{x}") Interpolated
  @tag(42) Number
  Other
}
"##,
    );
    let Some(Item::Type(record)) = p.item(def_named(&p, "Record", DefKind::Type)) else {
        panic!("expected the Record type");
    };
    let Fields::Named(fields) = &record.fields else {
        panic!("expected named fields for Record");
    };
    assert_eq!(fields[0].key.as_deref(), Some("dueAt"));
    assert_eq!(fields[1].key, None);
    let Some(Item::Enum(state)) = p.item(def_named(&p, "State", DefKind::Enum)) else {
        panic!("expected the State enum");
    };
    let tags: Vec<_> = state.tags.iter().map(Option::as_deref).collect();
    assert_eq!(tags, [Some("open"), Some(""), None, None, None, None, None]);
}

/// `[fn.markup]` specifies the expansion, including the difference between
/// paired and self-closing tags. Only written names are rename targets.
#[test]
fn markup_expands_to_thunks_and_references_written_tags() {
    let defs = "fn fragment(children) { children }\nfn text(s) { s }\nfn box(title, n, active, children) { children }\nfn leaf() { () }\n";
    let view = |body| format!("{defs}fn view(n, active) {{ {body} }}\n");
    let src = view(r##"<><box title="hi" n={n + 1} active>Hello #{n}<leaf />{n}end</box></>"##);
    let expanded = view(
        r##"fragment(children: [|| box(title: || "hi", n: || n + 1, active: || active, children: [|| text("Hello #{n}"), || leaf(), || n, || text("end")])])"##,
    );
    let read = |s| {
        let (p, modules, errors) =
            resolve_files(&[("view.emelx", s)], &[], &[emela_syntax::MARKUP]);
        assert_eq!(errors, []);
        let view = modules.lookup(&ModuleName::parse("View")).unwrap();
        (emela_resolve::dump_module(&p, &modules, view), p)
    };
    let (dump, p) = read(&src);
    assert_eq!(dump, read(&expanded).0);
    let names: Vec<_> = p
        .refs
        .iter()
        .filter_map(|r| {
            let RefTarget::Def(id) = r.target else {
                return None;
            };
            (p.defs[id].kind == DefKind::Fn).then(|| &src[r.span.range])
        })
        .collect();
    assert_eq!(names, ["box", "box", "leaf"]);
    let lists: Vec<_> = p
        .exprs
        .values()
        .filter_map(|expr| match &expr.kind {
            ExprKind::List { elems, .. } => Some((&src[expr.span.range], elems.len())),
            _ => None,
        })
        .collect();
    assert_eq!(lists, [("</box>", 4), ("</>", 1)]);
}

/// While editing an invalid binding, resolving the recovered tree should
/// still link later uses to the name inside the parentheses.
#[test]
fn recovered_binding_retains_the_inner_name() {
    let src = "fn f() {\n  (value) = 1\n  value\n}\n";
    let p = recovered(src);
    assert!(p.refs.iter().any(
        |r| matches!(r.target, RefTarget::Local(id) if p.locals[id].name == "value")
            && &src[r.span.range] == "value"
    ));
}

/// Recovery can leave an ERROR in a constructor's pattern arguments.
/// A later valid binding is still the only argument for type inference.
#[test]
fn recovery_skips_invalid_pattern_arguments() {
    use emela_resolve::hir::PatKind;
    for src in [
        "fn f(x) { x match { Some(+, value) -> value } }\n",
        "fn f(x) {\n  Some(+, value) = x\n  value\n}\n",
    ] {
        let p = recovered(src);
        let some = p.prelude_def("Some").unwrap();
        let args = p
            .pats
            .values()
            .find_map(|pat| match &pat.kind {
                PatKind::Ctor {
                    res: Res::Def(id),
                    args,
                    ..
                } if *id == some => args.as_ref(),
                _ => None,
            })
            .unwrap();
        assert_eq!(args.len(), 1);
        assert!(
            matches!(p.pats[args[0].pat].kind, PatKind::Bind(id) if p.locals[id].name == "value")
        );
    }
}

/// The E1101 reported for a type in place of an initial value must not
/// produce a second name resolution error on the name of that type.
#[test]
fn loop_recovery_marks_an_initializer_written_as_a_type() {
    let src = "fn f() { loop go(xs: List[Int]) { xs } }\n";
    let p = recovered(src);
    let missing: Vec<_> = p
        .exprs
        .values()
        .filter(|e| e.kind == ExprKind::Missing)
        .map(|e| &src[e.span.range])
        .collect();
    assert_eq!(missing, ["xs"]);
}

#[test]
fn an_invalid_effect_alias_does_not_resolve_the_prefix_as_an_effect() {
    let p = recovered("effect Store {}\nfn f() {\n  x <- Store.open()\n  ()\n}\n");
    assert_eq!(p.effect_aliases.len(), 1);
    assert_eq!(p.effect_aliases[0].res, Res::Err);
}

/// The parser reports the forbidden type parameter list on a local fn.
/// Resolving its signature must not report the same parameter as undefined.
#[test]
fn recovered_local_function_type_parameters_do_not_cascade() {
    recovered("fn f() {\n  fn id[A](x: A) -> A { x }\n  id(1)\n}\n");
    let src = "fn f() {\n  fn id(x: A) { x }\n  id(1)\n}\n";
    let (_, _, errors) = resolve_files(&[("main.emel", src)], &[], &[]);
    assert_eq!(errors.len(), 1);
    assert!(matches!(&errors[0].kind, DiagnosticKind::UndefinedName { name, .. } if name == "A"));
}

/// Syntax validation rejects both receiver names on the left of a
/// binding. Recovery must not look them up as constants as well.
#[test]
fn receiver_names_do_not_become_constant_patterns() {
    use emela_resolve::hir::PatKind;
    for name in ["self", "Self"] {
        let src = format!("fn f() {{\n  {name} = 1\n  ()\n}}\n");
        let p = recovered(&src);
        let pat = p
            .pats
            .values()
            .find(|pat| &src[pat.span.range] == name)
            .unwrap();
        assert!(matches!(pat.kind, PatKind::Missing), "{pat:?}");
    }
}
