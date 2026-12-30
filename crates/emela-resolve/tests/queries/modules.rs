use super::*;

/// `[intro.experimental]` gates the bundled definitions, including the variants
/// of `Result`. The same spelling in another module stays visible.
#[test]
fn experimental_names_are_scoped_to_their_owner() {
    use emela_resolve::experimental_feature;
    let feature = Some(OPTION_ERROR_OPERATORS);
    let option = ModuleName::parse("Option");
    let other = ModuleName::parse("Other");
    assert_eq!(experimental_feature(None, "Result"), feature);
    assert_eq!(experimental_feature(None, "Option"), None);
    assert_eq!(
        experimental_feature(Some(option.segments()), "Missing"),
        feature
    );
    assert_eq!(
        experimental_feature(Some(other.segments()), "Missing"),
        None
    );
    let bundled = [
        ("Prelude", "pub enum Result[A, E] { Ok(A), Err(E) }\n"),
        ("Option", "pub error Missing\n"),
        ("Other", "pub error Missing\n"),
    ];
    for (features, hidden) in [
        (&[emela_resolve::ENSURE][..], true),
        (&[OPTION_ERROR_OPERATORS][..], false),
    ] {
        let (p, modules, errors) = resolve_files(&[("main.emel", "")], &bundled, features);
        assert_eq!(errors, []);
        let main = modules.lookup(&ModuleName::parse("Main")).unwrap();
        let core = modules.lookup(&option).unwrap();
        let missing = p.option_missing().unwrap();
        assert_eq!(Some(missing), p.core_def("Option", "Missing"));
        assert_eq!(p.core_def("Option", "Other"), None);
        for def in [
            missing,
            p.prelude_def("Ok").unwrap(),
            p.prelude_def("Result").unwrap(),
        ] {
            assert_eq!(p.hides_experimental(main, def), hidden);
            assert!(!p.hides_experimental(core, def));
        }
        assert!(!p.hides_experimental(main, p.core_def("Other", "Missing").unwrap()));
    }
}

/// The name of a built-in pair stands for the effect in a bound and for the
/// handler at a call (`[module.resolution]`, `[task.group]`).
#[test]
fn task_effect_and_handler_have_distinct_uses() {
    let task = r#"@intrinsic
pub effect Tasks[E, R] {}
@intrinsic
pub type Task[A] uses Tasks
@intrinsic
pub handler Tasks[E, R]: Tasks[E, R]
"#;
    let src = "import Std.Task.{Tasks}\nfn f() { with Tasks() { () } }\n";
    let (p, modules, errors) = resolve_files(&[("main.emel", src)], &[("Std.Task", task)], &[]);
    assert_eq!(errors, []);
    let module = modules.lookup(&ModuleName::parse("Std.Task")).unwrap();
    assert!(modules.is_std(module));
    let app = modules.lookup(&ModuleName::parse("Main")).unwrap();
    assert!(!modules.is_std(app));
    assert!(!modules.is_rootstock(app));
    assert!(!modules.is_rootstock(module));
    let effect = def_named(&p, "Tasks", DefKind::Effect);
    let handler = def_named(&p, "Tasks", DefKind::Handler);
    let Some(Item::Handler(builtin)) = p.item(handler) else {
        panic!("expected Tasks handler");
    };
    assert!(builtin.is_intrinsic);
    assert_eq!(p.twin_handler(effect), Some(handler));
    assert_eq!(p.std_def("Task", "Tasks"), Some(effect));
    assert_eq!(p.core_def("Task", "Tasks"), None);
    let Some(Item::Type(ty)) = p.item(p.std_def("Task", "Task").unwrap()) else {
        panic!("expected Task type");
    };
    assert_eq!(ty.bound.as_ref().unwrap().res, Res::Def(effect));
    let uses = p
        .refs
        .iter()
        .filter(|r| r.target == RefTarget::Def(handler))
        .map(|r| &src[r.span.range])
        .collect::<Vec<_>>();
    assert_eq!(uses, ["Tasks"]);
    // The spelling alone is insufficient for E2115.
    let local = "enum Group { Local }\nfn id(x: Group) { x }\n";
    let (_, _, diagnostics) = resolve_files(&[("main.emel", local)], &[("Std.Task", task)], &[]);
    assert_eq!(diagnostics, []);
    let renamed = "import Std.Task.{TaskGroup}\nfn f() { with TaskGroup() { () } }\n";
    let (_, _, diagnostics) = resolve_files(&[("main.emel", renamed)], &[("Std.Task", task)], &[]);
    let ranges: Vec<_> = diagnostics
        .iter()
        .map(|d| {
            let DiagnosticKind::Renamed { old, new } = &d.kind else {
                panic!("{d:?}");
            };
            assert_eq!(old, "TaskGroup");
            assert_eq!(new, "Tasks");
            usize::from(d.range.unwrap().start())
        })
        .collect();
    assert_eq!(
        ranges,
        renamed
            .match_indices("TaskGroup")
            .map(|(i, _)| i)
            .collect::<Vec<_>>()
    );
}

/// The optional qualification in the suggested fix depends on the owner
/// of the enum (`[module.resolution]`), and is not part of the main message.
#[test]
fn hidden_variant_fix_qualifies_only_an_imported_enum() {
    let src = "import Color\nimport Shape\nimport Palette.{Color}\nenum Shape { Line }\nfn f() { (Color.Red, Shape.Line) }\n";
    let (_, _, errors) = resolve_files(
        &[
            ("main.emel", src),
            ("color.emel", ""),
            ("shape.emel", ""),
            ("palette.emel", "pub enum Color { Red }\n"),
        ],
        &[],
        &[],
    );
    let writes: Vec<_> = errors
        .iter()
        .map(|d| {
            let DiagnosticKind::VariantOfHiddenEnum { write, .. } = &d.kind else {
                panic!("{d:?}")
            };
            (&src[d.range.unwrap()], write.as_str())
        })
        .collect();
    assert_eq!(writes, [("Red", "Palette.Color.Red"), ("Line", "Line")]);
}

/// The receiver of a member names the effect. Other qualified names use
/// the module even when the effect has an operation of that name.
#[test]
fn module_and_effect_on_the_left_of_dot() {
    let src = r#"import Files
effect File {}
effect Files {
  handler Open(): File
  fn count() -> Int
}
fn f() {
  with Files.Open() { Files.count() }
}
"#;
    let (p, modules, errors) = resolve_files(
        &[
            ("main.emel", src),
            (
                "files.emel",
                "pub fn count() -> Int { 0 }\npub type Open(id: Int)\n",
            ),
        ],
        &[],
        &[],
    );
    assert_eq!(errors, []);
    let files = modules.lookup(&ModuleName::parse("Files")).unwrap();
    let main = modules.lookup(&ModuleName::parse("Main")).unwrap();
    let target = |s: &str| {
        let pos = src.find(s).unwrap();
        p.refs
            .iter()
            .find(|r| r.span.module == main && usize::from(r.span.range.start()) == pos)
            .unwrap()
            .target
    };
    assert_eq!(
        target("Files.Open"),
        RefTarget::Def(def_named(&p, "Files", DefKind::Effect))
    );
    assert_eq!(target("Files.count"), RefTarget::Module(files));
}

/// Imported names are local to the importing module (`[module.import]`).
#[test]
fn imports_do_not_reexport_their_names() {
    let (_, _, errors) = resolve_files(
        &[
            ("answers.emel", "pub fn answer() -> Int { 42 }\n"),
            ("bridge.emel", "import Answers.{answer}\n"),
            ("main.emel", "import Bridge.{answer, answr}\n"),
        ],
        &[],
        &[],
    );
    let names: Vec<_> = errors
        .iter()
        .map(|d| {
            let DiagnosticKind::UndefinedMember {
                name,
                owner,
                suggestion,
                ..
            } = &d.kind
            else {
                panic!("{d:?}");
            };
            assert_eq!(owner, "Bridge");
            assert_eq!(suggestion, &None);
            name.as_str()
        })
        .collect();
    assert_eq!(names, ["answer", "answr"]);
}

#[test]
fn prelude_shadowing_only_warns_for_enabled_names() {
    let src = "type Result(code: Int)\nenum Answer { Ok, Fail }\n";
    let prelude = "pub enum Result[A, E] { Ok(A), Err(E) }\n";
    for (features, expected) in [
        (&[][..], &[][..]),
        (&[OPTION_ERROR_OPERATORS][..], &["Result", "Ok"][..]),
    ] {
        let (_, _, errors) =
            resolve_files(&[("main.emel", src)], &[("Prelude", prelude)], features);
        let shadowed: Vec<_> = errors
            .iter()
            .map(|d| {
                let DiagnosticKind::ShadowsPrelude { name } = &d.kind else {
                    panic!("{d:?}")
                };
                assert!(d.kind.is_warning());
                name.as_str()
            })
            .collect();
        assert_eq!(shadowed, expected);
    }
}

/// Both a built-in Prelude and a bundled source Prelude can supply
/// experimental names. This exercises the HIR query without a source file
/// for the definition itself.
#[test]
fn builtin_prelude_observes_the_callers_feature_set() {
    use emela_resolve::hir::{DefData, DefModule};
    for (features, hidden) in [(&[][..], true), (&[OPTION_ERROR_OPERATORS][..], false)] {
        let (mut p, modules, errors) = resolve_files(&[("main.emel", "")], &[], features);
        assert_eq!(errors, []);
        let main = modules.lookup(&ModuleName::parse("Main")).unwrap();
        let result = p.defs.alloc(DefData {
            name: "Result".into(),
            kind: DefKind::Enum,
            module: DefModule::Prelude,
            span: None,
            parent: None,
            is_pub: true,
            is_opaque: false,
        });
        assert_eq!(p.hides_experimental(main, result), hidden);
        assert!(!p.hides_experimental(main, p.prelude_def("Option").unwrap()));
    }
}

/// One import introduces both the enum in the type namespace and a
/// variant of a different enum in the constructor namespace.
#[test]
fn importing_a_variant_preserves_a_type_of_the_same_name() {
    let lib = "pub enum State { Ready, Waiting }\npub enum Ready { Next }\n";
    let src = "import Lib.{Ready}\nfn f(x: Ready) { Ready }\n";
    let (p, modules, errors) = resolve_files(&[("lib.emel", lib), ("main.emel", src)], &[], &[]);
    assert_eq!(errors, []);
    let main = modules.lookup(&ModuleName::parse("Main")).unwrap();
    let ty = def_named(&p, "Ready", DefKind::Enum);
    let variant = def_named(&p, "Ready", DefKind::Ctor);
    let at = |pos| {
        p.refs
            .iter()
            .filter(|r| r.span.module == main && usize::from(r.span.range.start()) == pos)
            .map(|r| r.target)
            .collect::<Vec<_>>()
    };
    assert_eq!(at(src.find("Ready)").unwrap()), [RefTarget::Def(ty)]);
    assert_eq!(at(src.find("Ready }").unwrap()), [RefTarget::Def(variant)]);
}

/// An imported module can qualify its definitions. The module itself
/// cannot serve as a type or as a value (`[module.resolution]`).
#[test]
fn a_module_in_scope_has_the_wrong_kind_in_type_and_value_positions() {
    use emela_resolve::Expected;
    let src = "import Store\nfn f(x: Store) { Store }\n";
    let (_, _, errors) = resolve_files(&[("main.emel", src), ("store.emel", "")], &[], &[]);
    let found: Vec<_> = errors
        .into_iter()
        .map(|d| {
            let DiagnosticKind::WrongKind {
                name,
                expected,
                found,
            } = d.kind
            else {
                panic!("{d:?}")
            };
            assert_eq!(name, "Store");
            assert_eq!(found, "module");
            expected
        })
        .collect();
    assert_eq!(found, [Expected::Type, Expected::Constructor]);
}

#[test]
fn an_unknown_variant_suggests_a_name_from_its_enum() {
    let src = "enum Color { Red, Green }\nenum Shape { Gren }\nfn f() { Color.Gren }\n";
    let (_, _, errors) = resolve_files(&[("main.emel", src)], &[], &[]);
    assert_eq!(errors.len(), 1, "{errors:?}");
    let DiagnosticKind::UndefinedMember {
        name,
        owner,
        owner_kind,
        suggestion,
    } = &errors[0].kind
    else {
        panic!("{errors:?}");
    };
    assert_eq!(name, "Gren");
    assert_eq!(owner, "Color");
    assert_eq!(*owner_kind, "enum");
    assert_eq!(suggestion.as_deref(), Some("Green"));
}

/// Relative paths are displayed with slash separators. Rooted paths
/// retain their spelling, even without a drive on Windows.
#[test]
fn displayed_paths_preserve_a_root() {
    use emela_resolve::shown_path;
    assert_eq!(
        shown_path(&Path::new("src").join("main.emel")),
        "src/main.emel"
    );
    let rooted = "/project//src/main.emel";
    assert_eq!(shown_path(Path::new(rooted)), rooted);
}

#[test]
fn shadowing_a_prelude_enum_also_hides_qualified_variants() {
    let src = "type Ordering(id: Int)\nfn f() { Ordering.Less }\n";
    let (_, _, errors) = resolve_files(&[("main.emel", src)], &[], &[]);
    assert!(
        errors.iter().any(|d| matches!(&d.kind,
            DiagnosticKind::WrongKind { name, found: "type", .. } if name == "Ordering"
        )),
        "{errors:?}"
    );
}

#[test]
fn rootstock_is_a_namespace_prefix() {
    for (name, inside) in [
        ("Rootstock", false),
        ("Rootstock.Runtime", true),
        ("Rootstock.Task.Runtime", true),
        ("App.Rootstock", false),
    ] {
        assert_eq!(
            ModuleName::parse(name).is_under_rootstock(),
            inside,
            "{name}"
        );
    }
}

/// A typo cannot be fixed by a module that requires an import or is
/// private to the bundled sources (`[lib.layers]`).
#[test]
fn module_suggestions_only_offer_visible_names() {
    let src = "fn f() { (Windo.read(), Runtim.run(), Logge.info()) }\n";
    let (_, modules, errors) = resolve_files(
        &[
            ("main.emel", src),
            ("window.emel", "pub fn read() { () }\n"),
        ],
        &[("Rootstock.Runtime", ""), ("Logger", "")],
        &[],
    );
    let runtime = modules
        .lookup(&ModuleName::parse("Rootstock.Runtime"))
        .unwrap();
    assert!(modules.is_rootstock(runtime));
    assert!(!modules.is_std(runtime));
    let suggestions: Vec<_> = errors
        .iter()
        .map(|d| {
            let DiagnosticKind::UndefinedName {
                name, suggestion, ..
            } = &d.kind
            else {
                panic!("{d:?}")
            };
            (name.as_str(), suggestion.as_deref())
        })
        .collect();
    assert_eq!(
        suggestions,
        [("Windo", None), ("Runtim", None), ("Logge", Some("Logger"))]
    );
}

/// A disabled markup file in the test root is a possible import only
/// from another test. A project file is visible from either root.
#[test]
fn markup_hints_respect_test_root_visibility() {
    let fs = MemoryFs::new([
        "src/main.emel",
        "src/view.emelx",
        "test/check.emel",
        "test/fixture.emelx",
    ]);
    let (mut modules, errors) = collect_modules(&fs, Path::new("src"), false);
    assert_eq!(errors, []);
    assert_eq!(modules.add_test_root(&fs, Path::new("test"), false), []);
    for (name, is_test) in [("Main", false), ("Check", true)] {
        let importer = modules.lookup(&ModuleName::parse(name)).unwrap();
        assert!(modules.needs_markup(importer, &ModuleName::parse("View")));
        assert_eq!(
            modules.needs_markup(importer, &ModuleName::parse("Fixture")),
            is_test
        );
        assert!(!modules.needs_markup(importer, &ModuleName::parse("Absent")));
    }
}
