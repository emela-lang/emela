//! Lowering helpers shared by the integration tests.

#![allow(dead_code)]

use std::path::Path;

use emela_core::{LowerError, LowerInput, Module, Roots, lower_with};
use emela_resolve::hir::Program;
use emela_resolve::{
    MemoryFs, ModuleId, ModuleMap, ModuleName, NoBuiltins, build_import_graph, collect_modules,
    implicit_import, imports, resolve,
};
use emela_types::{CheckOptions, check_program_with};
use la_arena::ArenaMap;

/// The experimental features a test program enables, one per line `# experimental: <name>`.
pub fn experimental_of(src: &str) -> Vec<String> {
    src.lines()
        .filter_map(|line| line.strip_prefix("# experimental: "))
        .map(|name| name.trim().to_owned())
        .collect()
}

/// Parses a bundled core module once per process, reusing the tree and its import list across
/// tests in the same binary. Keyed by source text, as core modules always see every feature
/// (`[intro.experimental]`, `ModuleMap::syntax_features`).
pub fn parse_core(text: &str) -> (emela_syntax::Parse, Vec<emela_resolve::Import>) {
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

/// Resolves `files` (paths from `src` and sources) together with the bundled sources `core`
/// (module names and sources). The first file is the entry. Syntax and resolution errors are not
/// allowed.
///
/// Resolving and checking all of std takes far longer than a test program does. So, unless `all`,
/// a module of `core` with a namespace is read only when an import reaches it
/// ([`implicit_import`] counts as one), and those under `Rootstock` also when lowering may call the
/// scheduler ([`emela_core::may_need_scheduler`]).
pub fn resolve_files<'s>(
    files: &[(&str, &'s str)],
    core: &[(&str, &'s str)],
    all: bool,
) -> (Program, ModuleMap, ModuleId, ArenaMap<ModuleId, &'s str>) {
    let fs = MemoryFs::new(files.iter().map(|(path, _)| format!("src/{path}")));
    let (mut modules, diagnostics) = collect_modules(&fs, Path::new("src"), false);
    assert_eq!(diagnostics, []);
    let mut texts: ArenaMap<ModuleId, &str> = ArenaMap::default();
    for (path, src) in files {
        let (id, _) = modules
            .iter()
            .find(|(_, m)| m.file == Path::new("src").join(path))
            .unwrap();
        texts.insert(id, *src);
    }
    let entry = modules
        .iter()
        .find(|(_, m)| m.file == Path::new("src").join(files[0].0))
        .unwrap()
        .0;
    // A test program enables experimental features with lines `# experimental: <name>`
    // (`[intro.experimental]`): it is a single file, without a `Pome.toml`.
    let enabled: Vec<(ModuleId, Vec<String>)> = texts
        .iter()
        .map(|(id, text)| (id, experimental_of(text)))
        .collect();
    for (id, names) in enabled {
        modules.set_features(id, names);
    }
    for (name, text) in core {
        let (id, shadowed) =
            modules.add_core(ModuleName::parse(name), Path::new("<core>").join(name));
        assert_eq!(shadowed, None);
        texts.insert(id, text);
    }

    let mut work: Vec<ModuleId> = texts
        .iter()
        .map(|(id, _)| id)
        .filter(|&id| all || !modules.is_core(id) || modules[id].name.segments().len() == 1)
        .collect();
    let mut trees = ArenaMap::default();
    let mut import_lists = ArenaMap::default();
    while let Some(id) = work.pop() {
        if trees.contains_idx(id) {
            continue;
        }
        let text = texts[id];
        let (parse, import_list) = if modules.is_core(id) {
            parse_core(text)
        } else {
            let parse = emela_syntax::parse_with(text, modules.syntax_features(id));
            let import_list = imports(&parse.tree());
            (parse, import_list)
        };
        assert!(parse.diagnostics().is_empty(), "{:?}", parse.diagnostics());
        work.extend(import_list.iter().filter_map(|i| modules.lookup(&i.path)));
        work.extend(implicit_import(&parse.tree()).and_then(|name| modules.lookup(&name)));
        if emela_core::may_need_scheduler(&modules[id].name.to_string(), text) {
            let rootstock = modules.iter().map(|(id, _)| id);
            work.extend(rootstock.filter(|&id| modules.is_rootstock(id)));
        }
        import_lists.insert(id, import_list);
        trees.insert(id, parse.tree());
    }
    let (_, graph_diagnostics) = build_import_graph(&modules, &import_lists);
    assert_eq!(graph_diagnostics, []);
    let (program, diagnostics) = resolve(&modules, &trees, &NoBuiltins);
    // E1204 is still allowed: it used to be reported on the `@intrinsic` declarations of the
    // bundled sources. The syntax check exempts them now (`emela_syntax` validation).
    // Many programs keep the deprecated forms of a handler (W4004), which are accepted until 0.31.
    let diagnostics: Vec<_> = diagnostics
        .iter()
        .filter(|d| !d.to_string().contains("E1204"))
        .filter(|d| {
            !matches!(
                d.kind,
                emela_resolve::DiagnosticKind::DeprecatedHandler { .. }
            )
        })
        .collect();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    (program, modules, entry, texts)
}

/// Lowers from the exported roots with the Core IR optimisations off.
///
/// This is the shape lowering produces, which the snapshots pin: an optimisation must not be
/// baked into them (plan §4.4). Tests of the passes use [`lower_files_with`] with
/// `optimize = true`.
pub fn lower_files(files: &[(&str, &str)]) -> Module {
    try_lower_off(files, Roots::Exported).unwrap_or_else(|e| panic!("{e:?}"))
}

/// Lowers after type checking with the Core IR optimisations on (the build's default path).
/// Errors are formatted as `` `source text` what ``.
pub fn try_lower(files: &[(&str, &str)], roots: Roots) -> Result<Module, Vec<String>> {
    try_lower_with(
        files,
        roots,
        emela_core::core_sources(),
        emela_core::bundled_files(),
    )
}

/// [`try_lower`] for the target of `language`, with the Core IR optimisations on or off.
pub fn try_lower_for(
    files: &[(&str, &str)],
    roots: Roots,
    language: &str,
    optimize: bool,
) -> Result<Module, Vec<String>> {
    let (core, bundled) = (emela_core::core_sources(), emela_core::bundled_files());
    try_lower_rooted_lowered_lang(files, roots, core, bundled, optimize, Some(language))
        .map(|l| l.module)
}

/// [`try_lower`] with the Core IR optimisations off: the shape of lowering, for its snapshots.
pub fn try_lower_off(files: &[(&str, &str)], roots: Roots) -> Result<Module, Vec<String>> {
    try_lower_with_off(
        files,
        roots,
        emela_core::core_sources(),
        emela_core::bundled_files(),
    )
}

/// [`try_lower`] with the bundled core sources (`core`) and host files (`bundled_files`) replaced.
pub fn try_lower_with(
    files: &[(&str, &str)],
    roots: Roots,
    core: &[(&str, &str)],
    bundled_files: &[(&str, &str)],
) -> Result<Module, Vec<String>> {
    try_lower_rooted(files, roots, core, bundled_files, true)
}

/// [`try_lower_with`] with the Core IR optimisations off.
pub fn try_lower_with_off(
    files: &[(&str, &str)],
    roots: Roots,
    core: &[(&str, &str)],
    bundled_files: &[(&str, &str)],
) -> Result<Module, Vec<String>> {
    try_lower_rooted(files, roots, core, bundled_files, false)
}

/// [`try_lower_with`] with the Core IR optimisations turned on or off.
pub fn try_lower_with_opt(
    files: &[(&str, &str)],
    roots: Roots,
    core: &[(&str, &str)],
    bundled_files: &[(&str, &str)],
    optimize: bool,
) -> Result<Module, Vec<String>> {
    try_lower_rooted(files, roots, core, bundled_files, optimize)
}

/// Lowers everything of `src` and of the bundled sources for the target `language`, before
/// monomorphisation and with the Core IR optimisations off.
pub fn lower_all(src: &str, language: &str) -> Module {
    let files = [("main.emel", src)];
    let core = emela_core::core_sources();
    let bundled = emela_core::bundled_files();
    try_lower_rooted_lowered_lang(&files, Roots::All, core, bundled, false, Some(language))
        .unwrap_or_else(|e| panic!("{e:?}"))
        .module
}

/// Lowers from the exported roots, with the Core IR optimisations turned on or off.
pub fn lower_files_with(files: &[(&str, &str)], optimize: bool) -> Module {
    try_lower_with_opt(
        files,
        Roots::Exported,
        emela_core::core_sources(),
        emela_core::bundled_files(),
        optimize,
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
}

/// [`lower_files_with`], also returning what the Core IR passes changed.
pub fn lower_files_with_stats(
    files: &[(&str, &str)],
    optimize: bool,
) -> (Module, emela_core::opt::Stats) {
    let lowered = try_lower_rooted_lowered(
        files,
        Roots::Exported,
        emela_core::core_sources(),
        emela_core::bundled_files(),
        optimize,
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    (lowered.module, lowered.stats)
}

/// Lowers from the exported roots with a target language, so the result is monomorphised as a
/// build's lowering is, and returns what the Core IR passes and the post-monomorphisation δ stage
/// changed.
pub fn lower_files_mono_with_stats(
    files: &[(&str, &str)],
    language: &str,
    optimize: bool,
) -> (Module, emela_core::opt::Stats) {
    let lowered = try_lower_rooted_lowered_lang(
        files,
        Roots::Exported,
        emela_core::core_sources(),
        emela_core::bundled_files(),
        optimize,
        Some(language),
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    (lowered.module, lowered.stats)
}

/// Lowers from the exported roots for the target language `js`, as a build does, with the Core IR
/// optimisations off. Errors are formatted as by [`try_lower`].
pub fn try_lower_mono_off(files: &[(&str, &str)]) -> Result<Module, Vec<String>> {
    try_lower_rooted_lowered_lang(
        files,
        Roots::Exported,
        emela_core::core_sources(),
        emela_core::bundled_files(),
        false,
        Some("js"),
    )
    .map(|l| l.module)
}

/// Lowers with the Core IR passes off, then runs the reduction pipeline with `rules`.
///
/// This is how a rule's tests isolate it: the module arrives at the pipeline as lowering made it,
/// and only the requested reduction rules are on. The loop unswitch has no flag and still runs,
/// and the fusion laws use their own defaults. `core_fns` is empty, so a fusion that matches a bundled
/// `List` function does not fire; a rule test does not depend on one.
pub fn lower_files_with_rules(
    files: &[(&str, &str)],
    rules: emela_core::opt::Rules,
) -> (Module, emela_core::opt::Stats) {
    let mut module = lower_files(files);
    let core_fns = emela_core::opt::CoreFns::default();
    let stats = emela_core::opt::run_with(
        &mut module,
        &core_fns,
        emela_core::opt::Options {
            rules,
            ..emela_core::opt::Options::default()
        },
    );
    (module, stats)
}

fn try_lower_rooted(
    files: &[(&str, &str)],
    roots: Roots,
    core: &[(&str, &str)],
    bundled_files: &[(&str, &str)],
    optimize: bool,
) -> Result<Module, Vec<String>> {
    try_lower_rooted_lowered(files, roots, core, bundled_files, optimize).map(|l| l.module)
}

fn try_lower_rooted_lowered(
    files: &[(&str, &str)],
    roots: Roots,
    core: &[(&str, &str)],
    bundled_files: &[(&str, &str)],
    optimize: bool,
) -> Result<emela_core::Lowered, Vec<String>> {
    try_lower_rooted_lowered_lang(files, roots, core, bundled_files, optimize, None)
}

/// [`try_lower_rooted_lowered`] with a target language. `Some` selects the build's path: the
/// result is monomorphised, and lowering runs the δ stage after monomorphisation.
fn try_lower_rooted_lowered_lang(
    files: &[(&str, &str)],
    roots: Roots,
    core: &[(&str, &str)],
    bundled_files: &[(&str, &str)],
    optimize: bool,
    language: Option<&str>,
) -> Result<emela_core::Lowered, Vec<String>> {
    let (program, modules, entry, texts) = resolve_files(files, core, roots == Roots::All);
    // `main` of the entry module is an entry: what the host gives it is checked, not its `uses`
    // clause (`[effect.with]`).
    let main = program.modules[entry].items.iter().copied().find(|&def| {
        let data = &program.defs[def];
        data.name == "main" && data.kind == emela_resolve::hir::DefKind::Fn
    });
    let options = CheckOptions {
        main,
        ..CheckOptions::default()
    };
    let mut types = check_program_with(&program, &options);
    // A test that keeps its IR small declares in the `uses` of `main` an effect that no entry is
    // given. Such a `main` is checked as an ordinary function, against its clause.
    if types.diags.iter().any(|d| {
        matches!(
            d.kind,
            emela_types::DiagnosticKind::UnhandledEffects {
                context: emela_types::EffectContext::Main,
                ..
            }
        )
    }) {
        types = check_program_with(&program, &CheckOptions::default());
    }
    // A program that tests how a type parameter that no call determines is instantiated gets
    // W3002 (`[fn.decl]`). A `main` that returns the value a test looks at gets W3001. A program
    // that tests what becomes of code that nothing reaches gets W3101 for an arm that the arms
    // above it leave nothing to, and W3201 for the arm of an error that is never raised. The
    // deprecated forms of a handler get W4003 and W4005, and State and Tasks used or provided by
    // name, which is accepted until 0.31, get W4301, W4102 and W4103, and the app of `Http.serve`
    // gets W5101.
    let diags: Vec<_> = types
        .diags
        .iter()
        .filter(|d| match &d.kind {
            emela_types::DiagnosticKind::UsedByName(used) => !used.deprecated,
            kind => !matches!(
                kind,
                emela_types::DiagnosticKind::UnusedTypeParam { .. }
                    | emela_types::DiagnosticKind::MemberInInit { .. }
                    | emela_types::DiagnosticKind::MainValueDiscarded { .. }
                    | emela_types::DiagnosticKind::UnreachableArm
                    | emela_types::DiagnosticKind::UnraisedError { .. }
                    | emela_types::DiagnosticKind::GenericEffectByName(_)
                    | emela_types::DiagnosticKind::GenericEffectProvided(_)
                    | emela_types::DiagnosticKind::TestHandlerWithoutStates { .. }
                    | emela_types::DiagnosticKind::ServeWithoutBackground { .. }
            ),
        })
        .collect();
    assert!(diags.is_empty(), "{diags:?}");
    // The files under `src`, as diagnostics would show them (the bundled sources have none).
    let shown_paths = modules
        .iter()
        .filter(|(_, m)| m.file.starts_with("src"))
        .map(|(id, m)| (id, emela_resolve::shown_path(&m.file)))
        .collect();
    let input = LowerInput {
        hir: &program,
        types: &types,
        modules: &modules,
        sources: texts.clone(),
        entry: Some(entry),
        tests: Vec::new(),
        paths: Default::default(),
        shown_paths,
        bundled_files,
        language,
    };
    let lowered = lower_with(&input, roots, optimize);
    if let Ok(l) = &lowered {
        assert_well_typed(&l.module);
        if language.is_some()
            && roots != Roots::All
            && let Err(errors) = emela_core::verify_monomorphic(&l.module)
        {
            let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
            panic!("not monomorphic:\n{}", lines.join("\n"));
        }
    }
    lowered.map_err(|errors| {
        errors
            .iter()
            .map(|e| {
                let (what, span) = match e {
                    LowerError::Unsupported { what, span } => (what.clone(), span),
                    LowerError::MissingExternal {
                        name,
                        language,
                        span,
                    } => (format!("missing {language} external {name}"), span),
                    LowerError::MissingCoreFile { path, span } => {
                        (format!("missing core file {path}"), span)
                    }
                    LowerError::SuspendingExport { name, span } => {
                        (format!("suspending export {name}"), span)
                    }
                    LowerError::WasmExport { name, span } => (format!("wasm export {name}"), span),
                    LowerError::HttpServiceOnC { span } => ("HTTP service on c".to_owned(), span),
                };
                let Some(span) = span else {
                    return format!("<no span> {what}");
                };
                let range = usize::from(span.range.start())..usize::from(span.range.end());
                let text = &texts[span.module][range];
                if span.module == entry {
                    format!("`{text}` {what}")
                } else {
                    // Errors in other modules show the module name and the first line of the
                    // expression.
                    let first = text.lines().next().unwrap_or_default();
                    format!("{}: `{first}` {what}", modules[span.module].name)
                }
            })
            .collect()
    })
}

/// Checks with the verifier that the lowered module is well typed, before and after self tail call
/// loopification.
pub fn assert_well_typed(m: &Module) {
    let report = |errors: Vec<emela_core::VerifyError>| {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("ill-typed IR:\n{}", lines.join("\n"));
    };
    if let Err(errors) = emela_core::verify(m) {
        report(errors);
    }
    let mut looped = m.clone();
    emela_core::tail::loopify(&mut looped);
    if let Err(errors) = emela_core::verify(&looped) {
        report(errors);
    }
}
