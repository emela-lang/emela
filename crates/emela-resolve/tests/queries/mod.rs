//! Queries used by the stages after resolution, including information left out of the dump.

use super::{def_named, program, program_with_core, run};
use emela_resolve::hir::{DefKind, ExprKind, Item, Program, PureForm, RefTarget, Res};
use emela_resolve::{
    Diagnostic, DiagnosticKind, MemoryFs, ModuleMap, ModuleName, NoBuiltins,
    OPTION_ERROR_OPERATORS, collect_modules, resolve,
};
use la_arena::ArenaMap;
use std::path::Path;

mod control_flow;
mod effects;
mod handlers;
mod lowering;
mod modules;

/// Keep the ranges and fixes as well as the printed messages. Bundled modules
/// are specified by their full names, including the `Std` prefix.
fn resolve_files(
    files: &[(&str, &str)],
    bundled: &[(&str, &str)],
    features: &[&str],
) -> (Program, ModuleMap, Vec<Diagnostic>) {
    let fs = MemoryFs::new(files.iter().map(|(file, _)| format!("src/{file}")));
    let (mut modules, errors) = collect_modules(&fs, Path::new("src"), true);
    assert_eq!(errors, []);
    let mut trees = ArenaMap::default();
    for (name, src) in bundled {
        let (id, shadowed) =
            modules.add_core(ModuleName::parse(name), Path::new("<core>").join(name));
        assert_eq!(shadowed, None);
        let parsed = emela_syntax::parse_with(src, modules.syntax_features(id));
        assert_eq!(parsed.diagnostics(), [], "{name}");
        trees.insert(id, parsed.tree());
    }
    for &(file, src) in files {
        let path = Path::new("src").join(file);
        let id = modules.iter().find(|(_, m)| m.file == path).unwrap().0;
        modules.set_features(id, features.iter().copied());
        let parsed = emela_syntax::parse_with(src, modules.syntax_features(id));
        assert_eq!(parsed.diagnostics(), [], "{file}");
        trees.insert(id, parsed.tree());
    }
    let (p, mut errors) = resolve(&modules, &trees, &NoBuiltins);
    // Many programs keep the deprecated forms of a handler (W4004), as in `resolve_program`.
    errors.retain(|d| !matches!(d.kind, DiagnosticKind::DeprecatedHandler { .. }));
    (p, modules, errors)
}

fn resolve_recovered(src: &str) -> (Program, Vec<Diagnostic>) {
    let parsed = emela_syntax::parse(src);
    assert!(!parsed.diagnostics().is_empty());
    let fs = MemoryFs::new(["src/main.emel"]);
    let (modules, _) = collect_modules(&fs, Path::new("src"), false);
    let mut trees = ArenaMap::default();
    trees.insert(
        modules.lookup(&ModuleName::parse("Main")).unwrap(),
        parsed.tree(),
    );
    resolve(&modules, &trees, &NoBuiltins)
}

fn recovered(src: &str) -> Program {
    let (p, errors) = resolve_recovered(src);
    assert_eq!(errors, []);
    p
}
