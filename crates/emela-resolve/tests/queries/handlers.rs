use super::*;

/// E4014 suggests a complete construction. Copy just the omitted fields,
/// parenthesizing a complex base. `Self` cannot take `..` (`[effect.handler]`).
#[test]
fn handler_record_update_fixes() {
    let src = r#"effect Count {}
handler Counter(n: Int, m: Int): Count {
  init {
    a = Self(n: 1, m: 2)
    b = Counter(n: 3, ..a)
    c = Counter(m: 4, ..if True { a } else { b })
    Counter(m:, ..) = c
    c match { Counter(m:, ..) -> m }
    Self(n: 5, ..c)
  }
}
"#;
    let (_, _, errors) = resolve_files(&[("main.emel", src)], &[], &[]);
    let [simple, complex, binding, arm, invalid] = errors.as_slice() else {
        panic!("{errors:?}")
    };
    for (d, expected) in [
        (simple, "Self(n: 3, m: a.m)"),
        (complex, "Self(m: 4, n: (if True { a } else { b }).n)"),
    ] {
        assert!(!d.kind.is_warning());
        assert_eq!(&src[d.range.unwrap()], "Counter");
        assert_eq!(
            d.kind,
            DiagnosticKind::HandlerNameAsValue {
                handler: "Counter".into(),
                update: Some(expected.into()),
            }
        );
    }
    for pattern in [binding, arm] {
        assert!(!pattern.kind.is_warning());
        assert_eq!(&src[pattern.range.unwrap()], "Counter");
        assert_eq!(
            pattern.kind,
            DiagnosticKind::HandlerNamePattern {
                handler: "Counter".into(),
                field: "m".into(),
            }
        );
    }
    assert_eq!(invalid.kind, DiagnosticKind::SelfUpdate);
    assert_eq!(&src[invalid.range.unwrap()], "Self");
}

#[test]
fn a_handler_implementing_an_operation_cannot_be_the_builtin_twin() {
    let src = "pub effect Logger { fn log() -> () }\n@intrinsic\npub handler Logger: Logger { fn log() { () } }\n";
    let (p, _, errors) = resolve_files(&[("main.emel", "")], &[("Logger", src)], &[]);
    let effect = def_named(&p, "Logger", DefKind::Effect);
    let Some(Item::Handler(handler)) = p.item(def_named(&p, "Logger", DefKind::Handler)) else {
        panic!("missing handler");
    };
    assert!(!handler.is_intrinsic);
    assert_eq!(p.twin_handler(effect), None);
    assert!(
        errors
            .iter()
            .any(|d| matches!(d.kind, DiagnosticKind::MisplacedIntrinsic))
    );
    assert!(
        errors
            .iter()
            .any(|d| matches!(d.kind, DiagnosticKind::Duplicate { .. }))
    );
}

#[test]
fn layer_dump_includes_parameter_type_and_local_reference() {
    let dump = run(&[(
        "main.emel",
        r#"effect Log {}
handler Sink(path: String): Log {
  init(path: String) { Self(path:) }
}
layer App(log_path: String) {
  Sink(path: log_path)
}
"#,
    )]);
    assert!(!dump.contains("== diagnostics"), "{dump}");
    assert_eq!(
        dump.split_once("layer ").unwrap().1,
        "Main.App { Main.Sink(..) }
  param log_path#1: String
  args Main.Sink
    path:
      log_path#1
"
    );
}

/// The help for a malformed positional update keeps the written argument
/// so that replacing the handler name with `Self` preserves that argument.
#[test]
fn update_with_a_positional_argument_reports_both_problems() {
    let src = "effect Read {}\nhandler Reader(n: Int): Read {\n  init {\n    a = Self(n: 1)\n    Reader(2, ..a)\n  }\n}\n";
    let (_, _, errors) = resolve_files(&[("main.emel", src)], &[], &[]);
    assert!(
        errors.iter().any(|d| matches!(
            &d.kind,
            DiagnosticKind::HandlerNameAsValue { update: Some(s), .. } if s == "Self(2, n: a.n)"
        )),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|d| d.kind == DiagnosticKind::PositionalInUpdate),
        "{errors:?}"
    );
}

#[test]
fn updating_a_local_inside_a_handler_does_not_target_self() {
    let src = "effect Count {}\nhandler Counter(n: Int): Count {\n  init {\n    con = Self(n: 1)\n    con(n: 2, ..con)\n  }\n}\n";
    let (_, _, errors) = resolve_files(&[("main.emel", src)], &[], &[]);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        matches!(
            &errors[0].kind,
            DiagnosticKind::InvalidUpdateTarget { name: Some(n), .. } if n == "con"
        ),
        "{errors:?}"
    );
}

/// A delegated operation has no written parameter list. Only its generated
/// arguments point at the delegated expression (`Program::delegations`).
#[test]
fn delegated_operation_forwards_unwritten_parameters() {
    let src = r#"effect Kv {
  fn insert(key: String, value: Int) -> Int
}
handler Store(inner: use Kv): Kv {
  init(inner: use Kv) { Self(inner:) }

  fn insert by self.inner.insert
}
"#;
    let p = program(src);
    let Some(Item::Handler(store)) = p.item(def_named(&p, "Store", DefKind::Handler)) else {
        panic!("expected the Store handler");
    };
    let op = &store.ops[0];
    let body = op.body.unwrap();
    assert!(p.delegations.contains_idx(body));
    let call = &p.exprs[body];
    assert_eq!(&src[call.span.range], "self.inner.insert");
    let ExprKind::Call { args, .. } = &call.kind else {
        panic!("expected a call to self.inner.insert");
    };
    assert_eq!(op.params.len(), 2);
    assert_eq!(args.len(), 2);
    for ((param, arg), name) in op.params.iter().zip(args).zip(["key", "value"]) {
        let local = &p.locals[param.local];
        assert_eq!(local.name, name);
        assert!(local.span.range.is_empty());
        assert_eq!(local.span.range.start(), call.span.range.start());
        assert_eq!(
            p.exprs[arg.value].kind,
            ExprKind::Path(Res::Local(param.local))
        );
        assert_eq!(p.exprs[arg.value].span, call.span);
    }
}

/// An effect and a built-in handler sharing a name form a pair only if
/// the handler implements that very effect.
#[test]
fn a_handler_for_another_effect_cannot_be_the_builtin_twin() {
    let core = "pub effect Cache {}\npub effect State {}\n@intrinsic\npub handler Cache: State\n";
    let (p, _, errors) = resolve_files(&[("main.emel", "")], &[("Store", core)], &[]);
    let effect = def_named(&p, "Cache", DefKind::Effect);
    assert_eq!(p.twin_handler(effect), None);
    assert!(
        errors
            .iter()
            .any(|d| matches!(&d.kind, DiagnosticKind::Duplicate { name, .. } if name == "Cache")),
        "{errors:?}"
    );
}

#[test]
fn a_builtin_handler_cannot_pair_with_a_record_type() {
    let core = "pub type Cache(id: Int)\n@intrinsic\npub handler Cache: Cache\n";
    let (p, _, errors) = resolve_files(&[("main.emel", "")], &[("Store", core)], &[]);
    let ty = def_named(&p, "Cache", DefKind::Type);
    assert_eq!(p.twin_handler(ty), None);
    assert!(
        errors
            .iter()
            .any(|d| matches!(&d.kind, DiagnosticKind::Duplicate { name, .. } if name == "Cache")),
        "{errors:?}"
    );
}

/// After reporting the duplicate, lowering must retain the first member's
/// signature for callers and editor queries.
#[test]
fn duplicate_handler_member_keeps_the_first_signature() {
    let src = r#"effect Stream {}
effect Files {
  handler Open(path: String): Stream
  handler Open(id: Int): Stream
}
"#;
    let (p, _, errors) = resolve_files(&[("main.emel", src)], &[], &[]);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        matches!(&errors[0].kind, DiagnosticKind::Duplicate { name, .. } if name == "Open"),
        "{errors:?}"
    );
    let Some(Item::Member(open)) = p.item(def_named(&p, "Open", DefKind::Member)) else {
        panic!("expected the Open handler member");
    };
    assert_eq!(p.locals[open.sig.params[0].local].name, "path");
}

/// An intrinsic handler's fields are parameters of the initializer
/// implemented by the runtime (`[task.queue]`).
#[test]
fn queue_capacity_is_an_init_parameter() {
    use emela_resolve::hir::LocalKind;
    let queue = r#"@intrinsic
pub effect Queue[A] {}
@intrinsic
pub handler Queue[A](capacity: Int): Queue[A]
"#;
    let src = r#"import Std.Queue.{Queue}

effect Inbox of Queue[String]

fn f() {
  with q = Queue[Int](capacity: 1), Inbox by Queue[String](capacity: 2) { () }
}
"#;
    let (p, _, errors) = resolve_files(&[("main.emel", src)], &[("Std.Queue", queue)], &[]);
    assert_eq!(errors, []);
    let id = def_named(&p, "Queue", DefKind::Handler);
    let Some(Item::Handler(h)) = p.item(id) else {
        panic!("missing Queue handler");
    };
    assert!(h.fields.is_empty());
    let [capacity] = h.init_params.as_slice() else {
        panic!("{:?}", h.init_params);
    };
    let local = &p.locals[capacity.local];
    assert_eq!(local.kind, LocalKind::Param);
    assert_eq!(local.name, "capacity");
    assert_eq!(
        &queue[p.types[capacity.ty.unwrap()].span.unwrap().range],
        "Int"
    );

    let supplied: Vec<_> = p
        .exprs
        .values()
        .filter_map(|expr| match &expr.kind {
            ExprKind::With { handlers, .. } => Some(handlers),
            _ => None,
        })
        .flatten()
        .map(|item| {
            assert_eq!(item.supplier().0, Res::Def(id));
            let [ty] = item.supplier_ty_args() else {
                panic!("expected one argument for Queue");
            };
            &src[p.types[*ty].span.unwrap().range]
        })
        .collect();
    assert_eq!(supplied, ["Int", "String"]);
}

/// An unparseable argument has no value to forward into the suggested
/// constructor. Keep the rest of the fields from the spread.
#[test]
fn an_update_fix_does_not_copy_a_syntax_error() {
    let src = r#"effect Read {}
handler Reader(n: Int): Read {
  init {
    a = Self(n: 1)
    Reader(+, ..a)
  }
}
"#;
    let (_, errors) = resolve_recovered(src);
    let updates: Vec<_> = errors
        .iter()
        .filter_map(|d| match &d.kind {
            DiagnosticKind::HandlerNameAsValue { update, .. } => update.as_deref(),
            _ => None,
        })
        .collect();
    assert_eq!(updates, ["Self(n: a.n)"], "{errors:?}");
}
