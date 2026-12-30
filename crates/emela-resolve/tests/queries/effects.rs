use super::*;

#[test]
fn external_is_per_module_and_only_the_host_provides_it() {
    let (p, modules) = program_with_core(&[("app.emel", "effect Log {}\n"), ("lib.emel", "")], &[]);
    let app = modules.lookup(&ModuleName::parse("App")).unwrap();
    let lib = modules.lookup(&ModuleName::parse("Lib")).unwrap();
    let external = p.external_effect(app).unwrap();
    assert_ne!(p.external_effect(lib).unwrap(), external);
    assert_eq!(p.external_module(external), Some(app));
    assert!(p.is_external_effect(external));
    assert!(p.is_provided_by_host(external));
    assert!(!p.is_host_effect(external));

    let log = def_named(&p, "Log", DefKind::Effect);
    assert_eq!(p.external_module(log), None);
    assert!(!p.is_external_effect(log));
    assert!(!p.is_provided_by_host(log));
    assert!(!p.is_host_kind(log));
    assert!(!p.is_host_effect(p.prelude_def("Int").unwrap()));

    for name in ["Io", "Async", "ProcessHost", "PageHost"] {
        let effect = p.prelude_def(name).unwrap();
        assert!(p.is_host_effect(effect));
        assert!(p.is_provided_by_host(effect));
        assert!(!p.is_external_effect(effect));
        assert_eq!(
            p.is_host_kind(effect),
            matches!(name, "ProcessHost" | "PageHost")
        );
    }
}

/// Only an external, non-suspending function can use the old spelling of `pure` (`[ext.decl]`).
#[test]
fn purity_of_external_functions() {
    let p = program(
        r#"@external(js, "Math.sin")
pure fn sine(x: Float) -> Float

@external(js, "Math.cos")
fn cosine(x: Float) -> Float uses {}

@external(js, "fetch")
suspend fn fetch(url: String) -> String uses {}

@external(js, "console.log")
fn log(s: String) -> ()

fn local() -> () uses {} { () }
"#,
    );
    let form = |name| {
        let Some(Item::Fn(f)) = p.item(def_named(&p, name, DefKind::Fn)) else {
            panic!("expected function {name}");
        };
        f.pure_form()
    };
    assert_eq!(form("sine"), Some(PureForm::Keyword));
    assert_eq!(form("cosine"), Some(PureForm::UsesNothing));
    assert_eq!(form("fetch"), None);
    assert_eq!(form("log"), None);
    assert_eq!(form("local"), None);
}

/// A label sees its base's handler members (`[effect.label]`). Through a capability,
/// the receiver is kept for type inference, including on the right of `by`.
#[test]
fn with_records_the_provider_and_its_arguments() {
    let src = r#"effect ReadFile {}
effect Files {
  handler Open(path: String): ReadFile
}
effect Audit of Files
effect Source of ReadFile

handler Disk: Files {
  handler Open: ReadFile {
    init(path: String) {
      file = Audit.Open(path)
      Self
    }
  }
}

fn f(fs: use Files) {
  with a = Files, b = Disk, c = Audit.Open("c"), Source by fs.Open("d") { () }
}
"#;
    let p = program(src);
    let files = def_named(&p, "Files", DefKind::Effect);
    let audit = def_named(&p, "Audit", DefKind::Effect);
    let open = def_named(&p, "Open", DefKind::Member);
    let disk = def_named(&p, "Disk", DefKind::Handler);
    let inner = def_named(&p, "Open", DefKind::Handler);
    assert_eq!(p.effect_members(audit), [open]);
    assert_eq!(p.effect_member(audit, "Open"), Some(open));
    assert_eq!(p.effect_member(files, "Close"), None);
    assert_eq!(p.outermost_handler(inner), disk);
    assert_eq!(p.outermost_handler(disk), disk);
    let labels: Vec<_> = p
        .member_labels
        .iter()
        .map(|(id, label)| (&src[p.exprs[id].span.range], *label))
        .collect();
    assert_eq!(labels, [("Audit.Open", audit)]);

    let (id, handlers) = p
        .exprs
        .iter()
        .find_map(|(id, expr)| match &expr.kind {
            ExprKind::With { handlers, .. } => Some((id, handlers)),
            _ => None,
        })
        .unwrap();
    let [bound, opened, labeled, plugged] = handlers.as_slice() else {
        panic!("{handlers:?}");
    };
    assert_eq!(bound.bound_effect(&p), Some(files));
    assert_eq!(opened.bound_effect(&p), None);
    assert_eq!(opened.supplier(), (Res::Def(disk), None));
    assert_eq!(labeled.supplier_label(), Some(audit));
    assert_eq!(labeled.supplier().0, Res::Def(open));
    assert_eq!(plugged.supplier_cap().unwrap().1.name, "Open");
    assert_eq!(plugged.supplier().1.unwrap().args.len(), 1);
    let children: Vec<_> = p
        .child_exprs(id)
        .into_iter()
        .map(|e| &src[p.exprs[e].span.range])
        .collect();
    assert_eq!(children, [r#""c""#, "fs", r#""d""#, "{ () }"]);
}

/// A missing source in `X by S` must not turn X into its own supplier
/// (`[effect.label]`). Keep even misplaced arguments on X for diagnostics.
#[test]
fn an_incomplete_by_keeps_the_effect_separate_from_its_supplier() {
    for (target, args) in [("Store[Int]", None), ("Store[Int](1)", Some("(1)"))] {
        let src = format!("effect Store[A] {{}}\nfn f() {{ with {target} by {{ () }} }}\n");
        let p = recovered(&src);
        let handlers = p
            .exprs
            .values()
            .find_map(|e| match &e.kind {
                ExprKind::With { handlers, .. } => Some(handlers.as_slice()),
                _ => None,
            })
            .unwrap();
        let [item] = handlers else {
            panic!("{handlers:?}");
        };
        assert_eq!(item.res, Res::Def(def_named(&p, "Store", DefKind::Effect)));
        let [ty] = item.ty_args.as_slice() else {
            panic!("{item:?}");
        };
        assert_eq!(&src[p.types[*ty].span.unwrap().range], "Int");
        assert_eq!(item.args.as_ref().map(|a| &src[a.span.range]), args);
        assert_eq!(item.supplier(), (Res::Err, None));
        assert!(item.supplier_ty_args().is_empty());
    }
}

/// Even an unused alias must be checked. Each use of its sibling is
/// resolved separately but refers back to the same alias declaration.
#[test]
fn effect_aliases_keep_their_types_and_scopes() {
    let src = r#"effect Store[A] {
  fn get() -> A
}
fn f() {
  unused <- Store[String]
  st <- Store[Int]
  (st.get(), st.get())
}
"#;
    let p = program(src);
    let store = def_named(&p, "Store", DefKind::Effect);
    let args: Vec<_> = p
        .effect_aliases
        .iter()
        .map(|alias| {
            assert_eq!(alias.res, Res::Def(store));
            assert_eq!(&src[alias.span.range], "Store");
            &src[p.types[alias.args[0]].span.unwrap().range]
        })
        .collect();
    assert_eq!(args, ["String", "Int"]);
    let uses: Vec<_> = p
        .alias_uses
        .iter()
        .map(|(expr, &id)| {
            let range = p.exprs[expr].span.range;
            assert!(p.alias_scopes[id].contains_range(range));
            assert_eq!(&src[range], "st");
            id
        })
        .collect();
    assert_eq!(uses.len(), 2);
    assert_eq!(uses[0], uses[1]);
    assert_eq!(p.locals[uses[0]].name, "st");
}

/// An alias is safe for direct receiver calls. A closure may run under a
/// different handler and needs the original capability instead (E4410).
#[test]
fn use_expression_fixes_distinguish_capture() {
    use emela_resolve::UseRewrite::*;
    let src = r#"effect AppLog {
  fn info() -> ()
}
fn f() {
  (use AppLog).info()
  direct = use AppLog
  direct.info()
  saved = use AppLog
  || saved.info()
}
"#;
    let (_, _, errors) = resolve_files(&[("main.emel", src)], &[], &[]);
    assert!(errors.iter().all(|d| !d.kind.is_warning()));
    let fixes: Vec<_> = errors
        .into_iter()
        .map(|d| match d.kind {
            DiagnosticKind::UseExpression { effect, rewrite } => {
                assert_eq!(effect, "AppLog");
                rewrite
            }
            _ => panic!("{d:?}"),
        })
        .collect();
    assert_eq!(
        fixes,
        [
            InPlace {
                alias: "app_log".into(),
                op: "info".into()
            },
            Binding {
                alias: "direct".into()
            },
            Named {
                name: "saved".into()
            },
        ]
    );
}

/// E4404 needs the declared effect as well as the spelling of the alias
/// to suggest a valid receiver for the handler member.
#[test]
fn opening_a_member_through_an_alias_names_the_effect() {
    let src = r#"effect ReadFile {}
effect Files {
  handler Open(path: String): ReadFile
}

fn f() {
  fs <- Files
  with fs.Open("data") { () }
}
"#;
    let (_, _, errors) = resolve_files(&[("main.emel", src)], &[], &[]);
    assert_eq!(errors.len(), 1, "{errors:?}");
    let DiagnosticKind::MemberThroughEffectAlias {
        alias,
        effect,
        member,
        ..
    } = &errors[0].kind
    else {
        panic!("{errors:?}");
    };
    assert_eq!(alias, "fs");
    assert_eq!(effect, "Files");
    assert_eq!(member, "Open");
}

/// A handler member is not an operation. Its receiver is a capability
/// value and cannot be replaced by an effect alias (`[effect.use]`).
#[test]
fn opening_a_member_on_a_capability_keeps_the_receiver() {
    use emela_resolve::UseRewrite;
    let src = r#"effect ReadFile {}
effect Files {
  handler Open(path: String): ReadFile
}
fn f() { (use Files).Open("a") }
"#;
    let (p, _, errors) = resolve_files(&[("main.emel", src)], &[], &[]);
    assert_eq!(p.alias_uses.iter().count(), 0);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(!errors[0].kind.is_warning());
    assert!(
        matches!(
            errors[0].kind,
            DiagnosticKind::UseExpression {
                rewrite: UseRewrite::Named { .. },
                ..
            }
        ),
        "{errors:?}"
    );
}

/// The span identifying the borrowed callback is needed to check the
/// effect boundary (`[ext.boundary]`).
#[test]
fn borrowed_annotation_belongs_to_one_parameter() {
    let src = "@external(js, \"run\")\nfn run(@other n: Int, @borrowed f: fn(Int) -> ()) -> ()\n";
    let p = program(src);
    let Some(Item::Fn(run)) = p.item(def_named(&p, "run", DefKind::Fn)) else {
        panic!("expected the run function");
    };
    let annotations: Vec<_> = run
        .sig
        .params
        .iter()
        .map(|param| param.borrowed.map(|span| &src[span.range]))
        .collect();
    assert_eq!(annotations, [None, Some("@borrowed")]);
}

#[test]
fn a_source_effect_named_io_is_not_provided_by_the_host() {
    use emela_resolve::hir::DefModule;
    let (p, modules, _) = resolve_files(&[("main.emel", "effect Io {}\n")], &[], &[]);
    let main = modules.lookup(&ModuleName::parse("Main")).unwrap();
    let local = p
        .defs
        .iter()
        .find(|(_, def)| def.name == "Io" && def.module == DefModule::Source(main))
        .unwrap()
        .0;
    assert!(!p.is_host_effect(local));
    assert!(!p.is_provided_by_host(local));
}

#[test]
fn a_capability_type_requires_an_effect_name_even_with_arguments() {
    let src = "fn f[Eff](x: use Eff, y: use Eff[Int]) { () }\n";
    let (_, _, errors) = resolve_files(&[("main.emel", src)], &[], &[]);
    assert_eq!(errors.len(), 2, "{errors:?}");
    for d in errors {
        assert_eq!(&src[d.range.unwrap()], "Eff");
        assert!(
            matches!(
                d.kind,
                DiagnosticKind::WrongKind {
                    expected: emela_resolve::Expected::Effect,
                    found: "type parameter",
                    ..
                }
            ),
            "{d:?}"
        );
    }
}

/// Completion after the dot still needs the receiver type. Even in an
/// incomplete operation the alias serves as a receiver.
#[test]
fn an_incomplete_alias_receiver_still_supports_completion() {
    let src = "effect Store {}\nfn f() {\n  db <- Store\n  db.\n}\n";
    let p = recovered(src);
    let (base, name) = p
        .exprs
        .values()
        .find_map(|expr| match &expr.kind {
            ExprKind::Field { base, name } => Some((*base, name)),
            _ => None,
        })
        .unwrap();
    assert!(name.name.is_empty());
    assert!(name.span.range.is_empty());
    assert_eq!(
        usize::from(name.span.range.start()),
        src.find("db.").unwrap() + 3
    );
    let alias = p.alias_uses[base];
    assert_eq!(p.locals[alias].name, "db");
}
