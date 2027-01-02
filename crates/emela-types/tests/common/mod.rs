//! Shared test setup: resolves a single source into a `Program`.
//!
//! Each test file uses different functions, so unused-function warnings are silenced.

#![allow(dead_code)]

use std::fmt::Write;
use std::path::Path;

use emela_resolve::hir::{DefId, DefKind, DefModule, Program};
use emela_resolve::{
    Diagnostic, MemoryFs, ModuleId, ModuleName, NoBuiltins, build_import_graph, collect_modules,
    implicit_import, imports, resolve,
};
use emela_types::{
    CheckOptions, Diagnostic as TypeDiagnostic, DiagnosticKind, IoSource, ProgramTypes, Signatures,
    TyCons, TyTable,
};
use la_arena::ArenaMap;

/// Whether `kind` is a warning about an effect with type parameters used or provided by name, or
/// about what of std changes with it (W4301, W4102, W4103, W5101). Many programs of the tests use
/// State and Tasks by name, which is accepted until 0.31. The tests of the diagnostics in
/// `emela-driver` (`generic_effects`) cover the warnings.
pub fn is_by_name_warning(kind: &DiagnosticKind) -> bool {
    matches!(
        kind,
        DiagnosticKind::GenericEffectByName(_)
            | DiagnosticKind::GenericEffectProvided(_)
            | DiagnosticKind::TestHandlerWithoutStates { .. }
            | DiagnosticKind::ServeWithoutBackground { .. }
    )
}

/// Resolves `main.emel` together with the bundled sources that it needs. Syntax errors are not
/// allowed. Returns the module of `main.emel`.
pub fn resolve_main(src: &str) -> (Program, ModuleId, Vec<Diagnostic>) {
    resolve_main_with(src, &[])
}

/// [`resolve_main`] with `extra` (module name and source) added as bundled core modules.
pub fn resolve_main_with(
    src: &str,
    extra: &[(&str, &str)],
) -> (Program, ModuleId, Vec<Diagnostic>) {
    let (program, main, diagnostics, syntax) = resolve_sources(src, extra, false);
    assert!(syntax.is_empty(), "main.emel: {syntax:?}");
    (program, main, diagnostics)
}

/// Resolves all the bundled sources, whatever imports them. Returns the module of an empty
/// `main.emel` too.
pub fn resolve_bundled() -> (Program, ModuleId, Vec<Diagnostic>) {
    let (program, main, diagnostics, _) = resolve_sources("", &[], true);
    (program, main, diagnostics)
}

/// Parses a bundled core module once per process, reusing the tree and its import list across
/// tests in the same binary. Keyed by source text, as core modules always see every feature
/// (`[intro.experimental]`, `ModuleMap::syntax_features`).
fn parse_core(text: &str) -> (emela_syntax::Parse, Vec<emela_resolve::Import>) {
    static PARSES: std::sync::Mutex<
        std::collections::BTreeMap<String, (emela_syntax::Parse, Vec<emela_resolve::Import>)>,
    > = std::sync::Mutex::new(std::collections::BTreeMap::new());
    let mut parses = PARSES.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(cached) = parses.get(text) {
        return cached.clone();
    }
    let parse = emela_syntax::parse_with(text, emela_syntax::SyntaxFeatures::new(|_| true));
    let import_list = imports(&parse.tree());
    let entry = (parse, import_list);
    parses.insert(text.to_owned(), entry.clone());
    entry
}

/// Resolves `main.emel` and the bundled sources. The bundled sources must have no syntax error;
/// the syntax errors of `main.emel` are returned.
///
/// Resolving and checking all of std takes far longer than `main.emel` does. So, unless `all`, a
/// bundled module with a namespace is read only when an import reaches it ([`implicit_import`]
/// counts as one).
fn resolve_sources(
    src: &str,
    extra: &[(&str, &str)],
    all: bool,
) -> (
    Program,
    ModuleId,
    Vec<Diagnostic>,
    Vec<emela_syntax::Diagnostic>,
) {
    let fs = MemoryFs::new(["src/main.emel".to_string()]);
    let (mut modules, diagnostics) = collect_modules(&fs, Path::new("src"), false);
    assert_eq!(diagnostics, []);
    let (main, _) = modules.iter().next().unwrap();
    let mut texts: ArenaMap<ModuleId, &str> = ArenaMap::default();
    texts.insert(main, src);
    // `main.emel` enables experimental features with lines `# experimental: <name>`
    // (`[intro.experimental]`).
    modules.set_features(
        main,
        src.lines()
            .filter_map(|line| line.strip_prefix("# experimental: "))
            .map(str::trim),
    );
    for (name, text) in emela_core::core_sources().iter().chain(extra) {
        let (id, shadowed) =
            modules.add_core(ModuleName::parse(name), Path::new("<core>").join(name));
        assert_eq!(shadowed, None);
        texts.insert(id, text);
    }

    let mut work: Vec<ModuleId> = texts
        .iter()
        .map(|(id, _)| id)
        .filter(|&id| all || id == main || modules[id].name.segments().len() == 1)
        .collect();
    let mut trees = ArenaMap::default();
    let mut import_lists = ArenaMap::default();
    let mut syntax = Vec::new();
    while let Some(id) = work.pop() {
        if trees.contains_idx(id) {
            continue;
        }
        let text = texts[id];
        let (parse, import_list) = if modules.is_core(id) {
            let (parse, import_list) = parse_core(text);
            assert!(
                parse.diagnostics().is_empty(),
                "{}: {:?}",
                modules[id].file.display(),
                parse.diagnostics()
            );
            (parse, import_list)
        } else {
            let parse = emela_syntax::parse_with(text, modules.syntax_features(id));
            syntax = parse.diagnostics().to_vec();
            let import_list = imports(&parse.tree());
            (parse, import_list)
        };
        work.extend(import_list.iter().filter_map(|i| modules.lookup(&i.path)));
        work.extend(implicit_import(&parse.tree()).and_then(|name| modules.lookup(&name)));
        import_lists.insert(id, import_list);
        trees.insert(id, parse.tree());
    }
    let (_, graph_diagnostics) = build_import_graph(&modules, &import_lists);
    assert_eq!(graph_diagnostics, []);
    let (program, mut diagnostics) = resolve(&modules, &trees, &NoBuiltins);
    diagnostics.retain(|d| !is_deprecated_form(d));
    (program, main, diagnostics, syntax)
}

/// Whether `d` warns of a deprecated form of a handler (W4004, `[effect.handler]`). Many programs of
/// the tests keep these forms, which are accepted until 0.31. The tests of `emela-driver` cover the
/// warnings.
pub fn is_deprecated_form(d: &Diagnostic) -> bool {
    matches!(
        d.kind,
        emela_resolve::DiagnosticKind::DeprecatedHandler { .. }
    )
}

/// [`emela_types::check_program`] without the warnings of [`check_program_with`].
pub fn check_program(program: &Program) -> ProgramTypes {
    check_program_with(program, &CheckOptions::default())
}

/// [`emela_types::check_program_with`] without the warnings of the deprecated uses of a handler
/// (W4003, W4005), see [`is_deprecated_form`], and without those of [`is_by_name_warning`].
pub fn check_program_with(program: &Program, options: &CheckOptions) -> ProgramTypes {
    let mut types = emela_types::check_program_with(program, options);
    types.diags.retain(|d| match &d.kind {
        DiagnosticKind::UsedByName(used) => !used.deprecated,
        DiagnosticKind::MemberInInit { .. } => false,
        kind => !is_by_name_warning(kind),
    });
    types
}

/// Formats type diagnostics as `` `List[Int, Int]` WrongTypeArgCount { ... } ``, and mismatches
/// as `` `"a"` mismatch: expected `Int`, found `String` ``.
pub fn describe(src: &str, cons: &TyCons, d: &TypeDiagnostic) -> String {
    let text = d.span.map_or("<no span>", |s| {
        let range = s.range;
        &src[usize::from(range.start())..usize::from(range.end())]
    });
    match &d.kind {
        DiagnosticKind::Mismatch(e) => format!(
            "`{text}` mismatch: expected `{}`, found `{}`",
            e.expected.display(cons),
            e.actual.display(cons)
        ),
        DiagnosticKind::NoField { ty, field } => {
            format!("`{text}` no field `{field}` on type `{}`", ty.display(cons))
        }
        DiagnosticKind::NoFieldOrFunction { ty, name } => format!(
            "`{text}` no field or function `{name}` for type `{}`",
            ty.display(cons)
        ),
        DiagnosticKind::NoFields { ty, field } => {
            format!(
                "`{text}` type `{}` has no fields (`{field}`)",
                ty.display(cons)
            )
        }
        DiagnosticKind::AmbiguousMethod {
            ty,
            name,
            field,
            qualified,
            receiver,
        } => format!(
            "`{text}` ambiguous method `{name}` on type `{}`: {}{} (receiver: {receiver:?})",
            ty.display(cons),
            if *field { "a field, " } else { "" },
            qualified.join(", ")
        ),
        DiagnosticKind::OpaqueField { ty, field } => format!(
            "`{text}` cannot access field `{field}` of opaque type `{}`",
            ty.display(cons)
        ),
        DiagnosticKind::NotNumeric { found, integer } => format!(
            "`{text}` not numeric (integer: {integer}): `{}`",
            found.display(cons)
        ),
        DiagnosticKind::NegateUnsigned { ty } => {
            format!("`{text}` unary minus on unsigned `{}`", ty.display(cons))
        }
        DiagnosticKind::IntLiteralOutOfRange { literal, ty } => format!(
            "`{text}` integer literal `{literal}` out of range for `{}`",
            ty.display(cons)
        ),
        DiagnosticKind::NonExhaustiveMatch { missing, .. } => {
            format!(
                "`{text}` non-exhaustive match: {} not covered",
                missing.join(", ")
            )
        }
        DiagnosticKind::RefutableBinding { missing, ensure } => {
            format!(
                "`{text}` refutable pattern in binding: {} not covered{}",
                missing.join(", "),
                if *ensure { " (or `ensure`)" } else { "" }
            )
        }
        DiagnosticKind::ConstInBinding { name } => format!("`{text}` const `{name}` in a binding"),
        DiagnosticKind::UnreachableArm => format!("`{text}` warning: unreachable match arm"),
        DiagnosticKind::UnreachableInstead => {
            format!("`{text}` warning: unreachable instead block")
        }
        DiagnosticKind::MissingPatternFields { ctor, fields } => {
            format!(
                "`{text}` pattern `{ctor}` does not mention {}",
                fields.join(", ")
            )
        }
        DiagnosticKind::PatternFieldCount {
            ctor,
            expected,
            found,
        } => format!("`{text}` pattern `{ctor}` has {expected} fields, found {found}"),
        DiagnosticKind::Unsupported { what } => format!("`{text}` not supported yet: {what}"),
        DiagnosticKind::UnhandledErrors {
            errors,
            declared,
            layer_arg: None,
            ..
        } => format!(
            "`{text}` unhandled errors {} (fails written: {declared})",
            errors.join(" | ")
        ),
        DiagnosticKind::UnhandledErrors {
            errors,
            layer_arg: Some(arg),
            ..
        } => format!(
            "`{text}` unhandled errors {} (in the arguments of `{}` in layer `{}`)",
            errors.join(" | "),
            arg.handler,
            arg.layer
        ),
        DiagnosticKind::NotAnError { found } => {
            format!("`{text}` not an error type: `{}`", found.display(cons))
        }
        DiagnosticKind::EscapeArmNotError => format!("`{text}` escape arm is not an error or `_`"),
        DiagnosticKind::EscapeWildcardGuard => format!("`{text}` `_` escape arm has a guard"),
        DiagnosticKind::ErrorSetMismatch { expected, found } => format!(
            "`{text}` error set mismatch: expected `fails {expected}`, found `fails {found}`"
        ),
        DiagnosticKind::UnraisedError { error } => {
            format!("`{text}` warning: `{error}` is never raised here")
        }
        DiagnosticKind::NoErrorRaised => format!("`{text}` warning: no error is raised here"),
        DiagnosticKind::UnhandledEffects {
            effects,
            context,
            in_task,
            hosts,
            process,
            bound,
            external,
            io,
        } => {
            let mut note = if *in_task {
                " [provide outside the group]".to_owned()
            } else {
                String::new()
            };
            if !hosts.is_empty() {
                note.push_str(&format!(" [host {}]", hosts.join(", ")));
            }
            if *process {
                note.push_str(" [use Process]");
            }
            if let Some(bound) = bound {
                note.push_str(&format!(" [bound item `{}`]", bound.name));
            }
            if let Some(module) = external {
                note.push_str(&format!(" [External of {module}]"));
            }
            if let Some(io) = io {
                let from = match &**io {
                    IoSource::Named(name) => format!("`{name}`"),
                    IoSource::Call => "this call".to_owned(),
                };
                note.push_str(&format!(" [Io from {from}]"));
            }
            format!(
                "`{text}` unhandled effects {} ({context:?}){note}",
                effects.join(", ")
            )
        }
        DiagnosticKind::EffectSetMismatch {
            expected,
            found,
            external,
            ..
        } => {
            let note = match external {
                Some(module) => format!(" [External of {module}]"),
                None => String::new(),
            };
            format!(
                "`{text}` effect set mismatch: expected `uses {expected}`, found `uses {found}`{note}"
            )
        }
        DiagnosticKind::InfiniteSet { set, .. } => format!(
            "`{text}` infinite type: the set occurs in `{}`",
            set.display_uses(cons, &[])
        ),
        kind => format!("`{text}` {kind:?}"),
    }
}

/// Writes the type diagnostics of `module` to `out` in source order, one per line as [`describe`]
/// formats them. A diagnostic without a span is written too, as `<no span>` before the others,
/// so that a diagnostic that lost its position shows in the snapshot instead of disappearing.
pub fn write_diagnostics(
    out: &mut String,
    src: &str,
    cons: &TyCons,
    diags: &[TypeDiagnostic],
    module: ModuleId,
) {
    let mut diags: Vec<_> = diags
        .iter()
        .filter(|d| d.span.is_none_or(|s| s.module == module))
        .collect();
    diags.sort_by_key(|d| d.span.map(|s| s.range.start()));
    for d in diags {
        writeln!(out, "{}", describe(src, cons, d)).unwrap();
    }
}

/// Collects the declared types of `main.emel` and renders the types and diagnostics of the
/// definitions `include` selects.
///
/// One `name: type` per line. With `show_labels`, labels follow as `(id:, name:)`; positional
/// fields are labelled `_`.
pub fn render_signatures(
    src: &str,
    show_labels: bool,
    include: impl Fn(&Program, DefId) -> bool,
) -> String {
    let (program, module, resolve_diagnostics) = resolve_main(src);
    let table = TyTable::new(&program);
    let mut diags = Vec::new();
    let sigs = Signatures::collect(&program, &table, &mut diags);

    let mut out = String::new();
    for (def, data) in program.defs.iter() {
        if data.module != DefModule::Source(module) || !include(&program, def) {
            continue;
        }
        let Some(sig) = sigs.get(def) else {
            continue;
        };
        write!(out, "{}: {}", data.name, sig.scheme.display(&table.cons)).unwrap();
        if show_labels && !sig.labels.is_empty() {
            let labels: Vec<String> = sig
                .labels
                .iter()
                .map(|l| l.as_ref().map_or("_".to_string(), |l| format!("{l}:")))
                .collect();
            write!(out, "  ({})", labels.join(", ")).unwrap();
        }
        out.push('\n');
    }
    for d in &resolve_diagnostics {
        writeln!(out, "resolve: {d}").unwrap();
    }
    for d in &diags {
        writeln!(out, "{}", describe(src, &table.cons, d)).unwrap();
    }
    out
}

/// Type-checks the whole program for `main.emel` and renders each fn's declared type, its local
/// variables' types, and the type diagnostics as [`write_diagnostics`] writes them: those without
/// a span, then those of `main.emel` in source order.
pub fn render_bodies(src: &str) -> String {
    let (program, module, resolve_diagnostics) = resolve_main(src);
    render_resolved_bodies(src, &program, module, &resolve_diagnostics)
}

/// [`render_bodies`] for a `main.emel` with syntax errors: the syntax errors come first, each as
/// its code, its line and byte column, and the source it points at; then the bodies of the tree
/// the parser recovered.
pub fn render_bodies_recovering(src: &str) -> String {
    let (program, module, resolve_diagnostics, syntax) = resolve_sources(src, &[], false);
    let mut out = String::new();
    for d in syntax {
        let before = &src[..usize::from(d.range.start())];
        let line = before.matches('\n').count() + 1;
        let column = before.len() - before.rfind('\n').map_or(0, |i| i + 1) + 1;
        let text = &src[std::ops::Range::<usize>::from(d.range)];
        writeln!(out, "syntax: {} {line}:{column} `{text}`", d.code.as_str()).unwrap();
    }
    out + &render_resolved_bodies(src, &program, module, &resolve_diagnostics)
}

fn render_resolved_bodies(
    src: &str,
    program: &Program,
    module: ModuleId,
    resolve_diagnostics: &[Diagnostic],
) -> String {
    let types = check_program(program);
    let cons = &types.ty_table.cons;

    let mut out = String::new();
    for (def, data) in program.defs.iter() {
        if data.module != DefModule::Source(module) || data.kind != DefKind::Fn {
            continue;
        }
        match types.sigs.get(def) {
            Some(sig) => writeln!(out, "{}: {}", data.name, sig.scheme.display(cons)).unwrap(),
            None => writeln!(out, "{}: <no type>", data.name).unwrap(),
        }
        for (local, ty) in types.locals.iter() {
            if types.local_owner.get(local) == Some(&def) {
                writeln!(
                    out,
                    "  {}: {}",
                    program.locals[local].name,
                    ty.display(cons)
                )
                .unwrap();
            }
        }
    }
    for d in resolve_diagnostics {
        writeln!(out, "resolve: {d}").unwrap();
    }
    write_diagnostics(&mut out, src, cons, &types.diags, module);
    out
}
