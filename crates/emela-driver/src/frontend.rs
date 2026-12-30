//! Frontends plugging in emela-syntax's parser, name resolution and type checking.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use emela_resolve::hir::{DefId, DefKind, Program};
use emela_resolve::{BuiltinModules, Import, ModuleId, ModuleName, NoBuiltins};
use emela_syntax::ast::{self, AstNode};
use emela_syntax::{Parse, SyntaxFeatures, SyntaxKind};
use emela_types::{CheckOptions, ProgramTypes, check_program_with};
use la_arena::ArenaMap;

use crate::check::analysis::Analysis;
use crate::check::bundled::check_types;
use crate::check::external::check_external_in_dependencies;
use crate::check::program::TypedProgram;
use crate::check::test_fns::{collect_tests, resolve_tests};
use crate::diagnostic::{Diagnostic, Location, error_count};
use crate::ide::actions::CodeAction;
use crate::ide::complete::Completion;
use crate::ide::hints::InlayHint;
use crate::ide::hover::HoverInfo;
use crate::ide::nav::{NavTarget, RenameError};
use crate::ide::signature::SignatureInfo;
use crate::ide::tokens::SemanticToken;
use crate::library::Library;
use crate::pipeline::{CORE_DIR, Checked, CoreSource, Frontend, Parsed};
use crate::source::{FileId, SourceFile};
use crate::target::Target;

/// A frontend up to parsing. Keeps a syntax tree per module and returns the import list.
/// [`Frontend::check`] returns `()` without diagnostics.
#[derive(Debug, Default)]
pub struct ParseOnly {
    parses: ArenaMap<ModuleId, Parse>,
    /// The files of the core when it is read from a directory (`[cmd.lib-dir]`); its other
    /// sources are under [`CORE_DIR`].
    core_files: HashSet<PathBuf>,
}

impl ParseOnly {
    pub fn new() -> Self {
        Self::default()
    }

    /// `None` for modules that were not read.
    pub fn parse_of(&self, module: ModuleId) -> Option<&Parse> {
        self.parses.get(module)
    }
}

impl Frontend for ParseOnly {
    type Program = ();

    fn parse(
        &mut self,
        module: ModuleId,
        file: FileId,
        source: &SourceFile,
        features: SyntaxFeatures,
    ) -> Parsed {
        // A file of the directory may also be read as the entry of a single file, which sees no
        // feature of its own.
        let is_core = source.path().starts_with(CORE_DIR)
            || (self.core_files.contains(source.path()) && features == core_features());
        let parse = if is_core {
            parse_core(source.text())
        } else {
            emela_syntax::parse_with(source.text(), features)
        };
        let diagnostics = parse
            .diagnostics()
            .iter()
            .map(|d| Diagnostic::from_syntax(file, d))
            .collect();
        let (imports, mut also_read) = imports(&parse);
        also_read.extend(emela_resolve::implicit_import(&parse.tree()));
        self.parses.insert(module, parse);
        Parsed {
            imports,
            also_read,
            diagnostics,
        }
    }

    fn check(&mut self, _: &Analysis, _: &[ModuleId]) -> Checked<()> {
        Checked {
            program: Some(()),
            diagnostics: Vec::new(),
        }
    }
}

/// Parses a module of the core, reusing the tree from an earlier check in the process.
///
/// Every check reads bundled modules, and the language server checks again after each edit, so
/// parsing them would otherwise be repeated each time. Keyed by the text, since a parse
/// depends on nothing else: a frontend may be given other core sources, and the core sees every
/// feature (`[intro.experimental]`), as [`emela_resolve::ModuleMap::syntax_features`] says.
fn parse_core(text: &str) -> Parse {
    static PARSES: Mutex<BTreeMap<String, Parse>> = Mutex::new(BTreeMap::new());
    let mut parses = PARSES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(parse) = parses.get(text) {
        return parse.clone();
    }
    let parse = emela_syntax::parse_with(text, core_features());
    parses.insert(text.to_owned(), parse.clone());
    parse
}

fn core_features() -> SyntaxFeatures {
    SyntaxFeatures::new(|_| true)
}

/// A frontend that resolves names after parsing ([`ParseOnly`]) and returns the resolver's
/// output (HIR) as the program.
///
/// Builtin modules (`String`, `List`, ...) come from `B`.
pub struct Resolve<B = NoBuiltins> {
    parse: ParseOnly,
    builtins: B,
    core: Vec<CoreSource>,
    /// Where the host files of the core come from (its sources are `core`).
    library: Library,
}

/// Reads the bundled core sources (`emela_core::core_sources()`). The compiler's default.
impl Default for Resolve<NoBuiltins> {
    fn default() -> Self {
        Resolve::new(NoBuiltins).with_library(&Library::default())
    }
}

impl<B: BuiltinModules> Resolve<B> {
    pub fn new(builtins: B) -> Self {
        Resolve {
            parse: ParseOnly::new(),
            builtins,
            core: Vec::new(),
            library: Library::default(),
        }
    }

    /// `None` for modules that were not read.
    pub fn parse_of(&self, module: ModuleId) -> Option<&Parse> {
        self.parse.parse_of(module)
    }

    /// Passes the bundled core sources ([`Frontend::core_sources`]).
    pub fn with_core(mut self, core: Vec<CoreSource>) -> Self {
        self.parse.core_files = core.iter().filter_map(|c| c.file.clone()).collect();
        self.core = core;
        self
    }

    /// Resolves the names of the modules read.
    fn resolve(&self, analysis: &Analysis) -> (Program, Vec<emela_resolve::Diagnostic>) {
        // Modules not read (unreachable from the entry of a single file) count as empty.
        let mut trees = ArenaMap::default();
        for (module, _) in analysis.modules.iter() {
            if let Some(parse) = self.parse.parse_of(module) {
                trees.insert(module, parse.tree());
            }
        }
        emela_resolve::resolve(&analysis.modules, &trees, &self.builtins)
    }

    /// Reads the bundled core, std and their host files from `library` (`[cmd.lib-dir]`).
    pub fn with_library(mut self, library: &Library) -> Self {
        self.library = library.clone();
        self.with_core(library.sources())
    }
}

impl<B: BuiltinModules> Frontend for Resolve<B> {
    type Program = Program;

    fn parse(
        &mut self,
        module: ModuleId,
        file: FileId,
        source: &SourceFile,
        features: SyntaxFeatures,
    ) -> Parsed {
        self.parse.parse(module, file, source, features)
    }

    fn core_sources(&self) -> Vec<CoreSource> {
        self.core.clone()
    }

    fn check(&mut self, analysis: &Analysis, _: &[ModuleId]) -> Checked<Program> {
        let (program, diagnostics) = self.resolve(analysis);
        Checked {
            program: Some(program),
            diagnostics: diagnostics
                .iter()
                .map(|d| Diagnostic::from_resolve(d, &analysis.sources))
                .collect(),
        }
    }
}

/// Turns the tree's imports into pairs of module name and path range.
///
/// Both `import A.B` and `import A.B.{x, Y}` name the module `A.B`. Unreadable imports are
/// set apart (a syntax diagnostic has been reported), with the module only.
fn imports(parse: &Parse) -> (Vec<Import>, Vec<ModuleName>) {
    let mut imports = Vec::new();
    let mut broken = Vec::new();
    for import in parse.tree().imports() {
        let Some(path) = import.path() else { continue };
        let name = ModuleName::new(path.segments().map(|t| t.text().to_owned()));
        if is_broken(&import) {
            broken.push(name);
        } else {
            imports.push(Import {
                path: name,
                range: path.syntax().text_range(),
            });
        }
    }
    (imports, broken)
}

/// An import unreadable due to syntax errors: it contains an ERROR, its `.{` is unclosed, or
/// something is left right after the statement (the `.` of `import A.` becomes an ERROR outside
/// the statement).
fn is_broken(import: &ast::Import) -> bool {
    let node = import.syntax();
    let has_error = node.descendants().any(|n| n.kind() == SyntaxKind::ERROR);
    let unclosed = node
        .children()
        .find(|n| n.kind() == SyntaxKind::IMPORT_LIST)
        .is_some_and(|list| {
            !list
                .children_with_tokens()
                .any(|e| e.kind() == SyntaxKind::R_BRACE)
        });
    let trailing =
        std::iter::successors(node.next_sibling_or_token(), |e| e.next_sibling_or_token())
            .find(|e| !e.kind().is_trivia())
            .is_some_and(|e| e.kind() == SyntaxKind::ERROR);
    has_error || unclosed || trailing
}

/// A frontend that type-checks after name resolution ([`Resolve`]). The default for
/// `emela check` and others.
///
/// Type checking runs even with resolution errors (inference treats unresolved names as
/// `Ty::Error` and does not pile up errors). The program pairs the HIR with the type checking
/// results.
pub struct Typecheck<B = NoBuiltins> {
    resolve: Resolve<B>,
    /// Whether the entry module had a `main` fn in the last `check`. `None` without an entry or
    /// HIR.
    entry_main: Option<bool>,
    /// Whether the last `check` found `@entry(Http.serve)` in the entry module
    /// (`[lib.http-service]`).
    http_service: bool,
}

impl Default for Typecheck<NoBuiltins> {
    fn default() -> Self {
        Typecheck {
            resolve: Resolve::default(),
            entry_main: None,
            http_service: false,
        }
    }
}

impl<B: BuiltinModules> Typecheck<B> {
    pub fn new(resolve: Resolve<B>) -> Self {
        Typecheck {
            resolve,
            entry_main: None,
            http_service: false,
        }
    }

    /// Reads the bundled core, std and their host files from `library` (`[cmd.lib-dir]`).
    pub fn with_library(mut self, library: &Library) -> Self {
        self.resolve = self.resolve.with_library(library);
        self
    }

    pub(crate) fn library(&self) -> &Library {
        &self.resolve.library
    }

    /// `None` for modules that were not read.
    pub fn parse_of(&self, module: ModuleId) -> Option<&Parse> {
        self.resolve.parse_of(module)
    }
}

impl<B: BuiltinModules> Frontend for Typecheck<B> {
    type Program = TypedProgram;

    fn parse(
        &mut self,
        module: ModuleId,
        file: FileId,
        source: &SourceFile,
        features: SyntaxFeatures,
    ) -> Parsed {
        self.resolve.parse(module, file, source, features)
    }

    fn core_sources(&self) -> Vec<CoreSource> {
        self.resolve.core_sources()
    }

    fn hover(
        program: &TypedProgram,
        analysis: &Analysis,
        file: FileId,
        offset: line_index::TextSize,
    ) -> Option<HoverInfo> {
        crate::ide::hover::hover(program, analysis, file, offset)
    }

    fn has_entry_main(&self) -> Option<bool> {
        self.entry_main
    }

    fn is_http_service(&self) -> bool {
        self.http_service
    }

    fn document_highlights(
        program: &TypedProgram,
        analysis: &Analysis,
        file: FileId,
        offset: line_index::TextSize,
    ) -> Vec<line_index::TextRange> {
        crate::ide::nav::document_highlights(program, analysis, file, offset)
    }

    fn type_definition(
        program: &TypedProgram,
        analysis: &Analysis,
        file: FileId,
        offset: line_index::TextSize,
    ) -> Option<NavTarget> {
        crate::ide::nav::type_definition(program, analysis, file, offset)
    }

    fn implementations(
        program: &TypedProgram,
        analysis: &Analysis,
        file: FileId,
        offset: line_index::TextSize,
    ) -> Vec<NavTarget> {
        crate::ide::nav::implementations(program, analysis, file, offset)
    }

    fn definition(
        program: &TypedProgram,
        analysis: &Analysis,
        file: FileId,
        offset: line_index::TextSize,
    ) -> Option<NavTarget> {
        crate::ide::nav::definition(program, analysis, file, offset)
    }

    fn inlay_hints(
        program: &TypedProgram,
        analysis: &Analysis,
        file: FileId,
        range: line_index::TextRange,
    ) -> Vec<InlayHint> {
        crate::ide::hints::inlay_hints(program, analysis, file, range)
    }

    fn semantic_tokens(
        program: &TypedProgram,
        analysis: &Analysis,
        file: FileId,
        range: line_index::TextRange,
    ) -> Vec<SemanticToken> {
        crate::ide::tokens::semantic_tokens(program, analysis, file, range)
    }

    fn code_actions(
        program: &TypedProgram,
        analysis: &Analysis,
        file: FileId,
        range: line_index::TextRange,
    ) -> Vec<CodeAction> {
        crate::ide::actions::code_actions(program, analysis, file, range)
    }

    fn fix_all(program: &TypedProgram, analysis: &Analysis, file: FileId) -> Option<CodeAction> {
        crate::ide::actions::fix_all(program, analysis, file)
    }

    fn lints(program: &TypedProgram, analysis: &Analysis) -> Vec<Diagnostic> {
        crate::check::lints::lints(program, analysis)
    }

    fn signature_help(
        program: &TypedProgram,
        analysis: &Analysis,
        file: FileId,
        offset: line_index::TextSize,
    ) -> Option<SignatureInfo> {
        crate::ide::signature::signature_help(program, analysis, file, offset)
    }

    fn prepare_rename(
        program: &TypedProgram,
        analysis: &Analysis,
        file: FileId,
        offset: line_index::TextSize,
    ) -> Option<line_index::TextRange> {
        crate::ide::nav::prepare_rename(program, analysis, file, offset)
    }

    fn rename(
        program: &TypedProgram,
        analysis: &Analysis,
        file: FileId,
        offset: line_index::TextSize,
        new_name: &str,
    ) -> Result<Vec<(NavTarget, String)>, RenameError> {
        crate::ide::nav::rename(program, analysis, file, offset, new_name)
    }

    fn complete(
        program: &TypedProgram,
        analysis: &Analysis,
        file: FileId,
        offset: line_index::TextSize,
    ) -> Vec<Completion> {
        crate::ide::complete::complete(program, analysis, file, offset)
    }

    fn references(
        program: &TypedProgram,
        analysis: &Analysis,
        file: FileId,
        offset: line_index::TextSize,
        declaration: bool,
    ) -> Vec<NavTarget> {
        crate::ide::nav::references(program, analysis, file, offset, declaration)
    }

    fn check(&mut self, analysis: &Analysis, _: &[ModuleId]) -> Checked<TypedProgram> {
        self.check_with(analysis, check_types)
    }
}

/// Checks the types of a program whose bundled modules are from the given sources.
type CheckTypes = fn(&Analysis, &[CoreSource], &Program, &CheckOptions) -> ProgramTypes;

impl<B: BuiltinModules> Typecheck<B> {
    /// [`Frontend::check`] for lowering, which reads the types of the expressions in every module.
    pub(crate) fn check_to_lower(&mut self, analysis: &Analysis) -> Checked<TypedProgram> {
        self.check_with(analysis, |_, _, hir, options| {
            check_program_with(hir, options)
        })
    }

    fn check_with(
        &mut self,
        analysis: &Analysis,
        check_types: CheckTypes,
    ) -> Checked<TypedProgram> {
        self.entry_main = None;
        self.http_service = false;
        let (mut hir, mut resolve_diagnostics) = self.resolve.resolve(analysis);
        // `@test` errors (E2203) and test function reference errors (E2204) are checked here too,
        // so `check` and the LSP report them.
        let (tests, mut test_diagnostics) = collect_tests(analysis, |m| self.parse_of(m));
        let (tests, ref_diagnostics) = resolve_tests(analysis, &hir, tests);
        test_diagnostics.extend(ref_diagnostics);
        // Placement and arguments of `@key` and `@tag` (E3310), and repeated keys and tags (E3309).
        test_diagnostics.extend(crate::check::attributes::check_key_tag(analysis, |m| {
            self.parse_of(m)
        }));
        test_diagnostics.extend(check_external_in_dependencies(analysis, |m| {
            self.parse_of(m)
        }));
        // The R of main and test functions must be empty (spec 8.3, 13.3).
        // A library's fn named `main` is an ordinary function, not an executable boundary.
        let main = analysis
            .entry
            .filter(|_| !analysis.library_only)
            .and_then(|entry| entry_main(&hir, entry))
            // A `@test fn main` is a test, not the entry's main.
            .filter(|def| !tests.iter().any(|t| t.def == *def));
        self.entry_main = analysis.entry.map(|_| main.is_some());
        let options = CheckOptions {
            // A library-only build produces no `main.mjs`, so its launcher names cannot
            // collide with an export.
            entry: analysis.entry.filter(|_| !analysis.library_only),
            main,
            tests: tests.iter().map(|t| t.def).collect(),
        };
        // The exports `@entry` makes are fns that type checking infers (`[ext.entry]`).
        let export_diagnostics = emela_types::add_entry_exports(&mut hir, analysis.entry);
        self.http_service = emela_types::is_http_service(&hir);
        let mut types = check_types(analysis, &self.resolve.core, &hir, &options);
        // Only type inference knows what a `with` provides (`[effect.dyn-handler]`).
        for alias in &types.by_name {
            let file = &analysis.modules[alias.module].file;
            for d in &mut resolve_diagnostics {
                if d.range == Some(alias.range) && d.file == *file {
                    d.open_by_name();
                }
            }
        }
        let mut diagnostics: Vec<Diagnostic> = resolve_diagnostics
            .iter()
            .map(|d| Diagnostic::from_resolve(d, &analysis.sources))
            .collect();
        types.diags.extend(export_diagnostics);
        // Inference proceeds in call order, so sort by file and position like name resolution.
        let mut type_diagnostics: Vec<Diagnostic> = types
            .diags
            .iter()
            .map(|d| {
                let out = Diagnostic::from_type(d, &types.ty_table.cons, &analysis.files);
                let at_or_line = d.span.is_some_and(|s| {
                    self.parse_of(s.module)
                        .is_some_and(|parse| last_lambda_after_or_line(parse, s.range))
                });
                if at_or_line && out.code == Some(crate::diagnostic::code::TYPE_MISMATCH) {
                    return out.with_help(emela_syntax::rewrite::OR_AT_LINE_START_HELP);
                }
                if out.code == Some(crate::diagnostic::code::TYPE_MISMATCH)
                    && let Some(s) = d.span
                    && let Some(parse) = self.parse_of(s.module)
                    && let Some(help) = rejoin_comparison_help(parse, s.range)
                {
                    return out
                        .with_note(crate::diagnostic::OPTION_ERROR_OPERATORS_NOTE)
                        .with_help(help);
                }
                if let (emela_types::DiagnosticKind::MatchOnLogical(m), Some(rhs)) =
                    (&d.kind, d.span)
                {
                    return match self.parse_of(rhs.module) {
                        Some(parse) => with_match_on_logical(out, parse, m.op, m.scrutinee, rhs),
                        None => out,
                    };
                }
                out
            })
            .chain(test_diagnostics)
            .chain(crate::ide::actions::incomplete_impl_diagnostics(
                &hir,
                analysis,
                |m| self.parse_of(m),
            ))
            .collect();
        type_diagnostics.sort_by_key(|d| match &d.location {
            Some(Location::Span(span)) => (Some(span.file), span.range.start()),
            _ => (None, 0.into()),
        });
        diagnostics.extend(type_diagnostics);
        Checked {
            program: Some(TypedProgram { hir, types, tests }),
            diagnostics,
        }
    }
}

/// A frontend that lowers to Core IR after type checking ([`Typecheck`]). The default for
/// `emela build` and `run`.
///
/// Lowering is skipped if any stage (lexing, parsing, imports, name resolution, type checking)
/// reported an error (lowering assumes an error-free program), or for library-only directory
/// inputs (build is only a check). Only fns reachable from the fns the entry module exports are
/// lowered. Every target receives monomorphized Core.
pub struct Lower<B = NoBuiltins> {
    typecheck: Typecheck<B>,
    target: Target,
    optimize: bool,
}

impl Default for Lower<NoBuiltins> {
    fn default() -> Self {
        Lower {
            typecheck: Typecheck::default(),
            target: Target::Js,
            optimize: true,
        }
    }
}

impl<B: BuiltinModules> Lower<B> {
    pub fn new(typecheck: Typecheck<B>) -> Self {
        Lower {
            typecheck,
            target: Target::Js,
            optimize: true,
        }
    }

    /// Reads the bundled core, std and their host files from `library` (`[cmd.lib-dir]`).
    pub fn with_library(mut self, library: &Library) -> Self {
        self.typecheck = self.typecheck.with_library(library);
        self
    }

    /// Selects the build target whose external functions are checked during lowering (spec 12.1).
    pub fn with_target(mut self, target: Target) -> Self {
        self.target = target;
        self
    }

    /// Turns the Core IR optimisation passes on or off (`emela build --no-opt`).
    pub fn with_optimize(mut self, optimize: bool) -> Self {
        self.optimize = optimize;
        self
    }
}

impl<B: BuiltinModules> Frontend for Lower<B> {
    type Program = emela_core::Module;

    fn parse(
        &mut self,
        module: ModuleId,
        file: FileId,
        source: &SourceFile,
        features: SyntaxFeatures,
    ) -> Parsed {
        self.typecheck.parse(module, file, source, features)
    }

    fn core_sources(&self) -> Vec<CoreSource> {
        self.typecheck.core_sources()
    }

    fn has_entry_main(&self) -> Option<bool> {
        self.typecheck.has_entry_main()
    }

    fn is_http_service(&self) -> bool {
        self.typecheck.is_http_service()
    }

    fn check(&mut self, analysis: &Analysis, _: &[ModuleId]) -> Checked<emela_core::Module> {
        let checked = self.typecheck.check_to_lower(analysis);
        let mut diagnostics = checked.diagnostics;
        let program = checked.program.and_then(|typed| {
            // Library-only builds are checks, so do not lower exports or validate backend-
            // specific external functions. `LowerTests` still lowers the selected test roots.
            if analysis.library_only {
                return None;
            }
            lower_typed(
                analysis,
                &typed,
                self.typecheck.library(),
                emela_core::Roots::Exported,
                self.target,
                self.optimize,
                &mut diagnostics,
            )
            .map(|lowered| lowered.module)
        });
        Checked {
            program,
            diagnostics,
        }
    }
}

/// Lowers type checking results to Core IR. Returns `None` without calling lowering if
/// `diagnostics` or the earlier stages in `analysis` (lexing, parsing, imports) have any error,
/// or if there is no entry outside the tests (a project without
/// `main.emel` and `lib.emel` still runs its tests). Lowering errors are added to `diagnostics`,
/// returning `None`.
///
/// External functions are checked (spec 12.1) for `target`. Only build, run and test call
/// lowering (check and the LSP do not).
///
/// `optimize` reaches the Core IR optimisation passes (`emela_core::lower_with`); lowering itself
/// is the same either way.
///
/// Lowering also gets each module's source path (`LowerInput::paths`), so that the file an
/// `@external` names is resolved next to its source.
pub(crate) fn lower_typed(
    analysis: &Analysis,
    typed: &TypedProgram,
    library: &Library,
    roots: emela_core::Roots,
    target: Target,
    optimize: bool,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<emela_core::Lowered> {
    let entry = analysis.entry;
    if entry.is_none() && !matches!(roots, emela_core::Roots::Tests) {
        return None;
    }
    // A syntax error leaves a recovered tree that type checking may accept, but lowering would
    // not (#682).
    if analysis.has_errors() || error_count(diagnostics) > 0 {
        return None;
    }
    let mut sources = ArenaMap::default();
    let mut paths = ArenaMap::default();
    let mut shown_paths = ArenaMap::default();
    for (module, &file) in analysis.files.iter() {
        let source = &analysis.sources[file];
        sources.insert(module, source.text());
        paths.insert(module, source.path());
        shown_paths.insert(module, analysis.sources.display_path(source.path()));
    }
    let host_files = library.host_files();
    let input = emela_core::LowerInput {
        hir: &typed.hir,
        types: &typed.types,
        modules: &analysis.modules,
        sources,
        entry,
        tests: typed.tests.iter().map(|t| t.def).collect(),
        paths,
        shown_paths,
        bundled_files: &host_files,
        language: Some(target.language()),
    };
    match emela_core::lower_with(&input, roots, optimize) {
        Ok(lowered) => {
            // Ill-typed IR is a lowering bug, not an error in the program.
            #[cfg(debug_assertions)]
            if let Err(errors) = emela_core::verify_monomorphic(&lowered.module) {
                let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
                panic!(
                    "lowering produced ill-typed IR (a compiler bug):\n{}",
                    lines.join("\n")
                );
            }
            Some(lowered)
        }
        Err(errors) => {
            diagnostics.extend(
                errors
                    .iter()
                    .map(|e| Diagnostic::from_lower(e, &analysis.files)),
            );
            None
        }
    }
}

/// The entry module's `main` (a top-level fn).
fn entry_main(hir: &Program, entry: ModuleId) -> Option<DefId> {
    hir.modules.get(entry)?.items.iter().copied().find(|&def| {
        let data = &hir.defs[def];
        data.name == "main" && data.kind == DefKind::Fn
    })
}

/// Whether `range` is an anonymous function that starts a line with `||` and is the last
/// statement of its block. A type mismatch there gets the help of E1112 (`[diag.list]`): the line
/// was probably meant to continue the previous one with the logical or.
fn last_lambda_after_or_line(parse: &Parse, range: line_index::TextRange) -> bool {
    let root = parse.syntax();
    let Some(lambda) = root
        .descendants()
        .find(|n| n.kind() == SyntaxKind::LAMBDA_EXPR && n.text_range() == range)
    else {
        return false;
    };
    let last_in_block = lambda.parent().is_some_and(|block| {
        block.kind() == SyntaxKind::BLOCK_EXPR
            && block
                .children()
                .filter(|n| n.kind() != SyntaxKind::ERROR)
                .last()
                .as_ref()
                == Some(&lambda)
    });
    last_in_block && emela_syntax::rewrite::starts_line_with_or(&lambda)
}

/// The help of E3001 at a postfix `?` or `?T?` that is the right operand of a comparison and
/// binds more tightly than what the program meant (`x == e?T?`): apply the operator to the
/// parenthesized comparison, `(x == e)?T?` (Experimental `option-error-operators`,
/// `[fn.operator]`, `[diag.list]`). Postfix `!` gets no such help: `(x == opt)!` would apply it
/// to a Bool.
///
/// `None` elsewhere, or when the source is not on one line.
fn rejoin_comparison_help(parse: &Parse, range: line_index::TextRange) -> Option<String> {
    use emela_syntax::SyntaxKind::*;
    let root = parse.syntax();
    let element = root.covering_element(range);
    let node = match element.as_node() {
        Some(n) => n.clone(),
        None => element.as_token()?.parent()?,
    };
    let node = node
        .ancestors()
        .find(|n| n.text_range() == range && n.kind() == REJOIN_EXPR)?;
    let operand = node.first_child()?;
    // The operator as written: `?` or `?T?`.
    let op = root
        .text()
        .slice(line_index::TextRange::new(
            operand.text_range().end(),
            node.text_range().end(),
        ))
        .to_string();
    let parent = node.parent()?;
    let text = |r: line_index::TextRange| {
        let t = root.text().slice(r).to_string();
        (!t.contains('\n')).then_some(t)
    };
    if parent.kind() != BIN_EXPR {
        return None;
    }
    let is_comparison = parent
        .children_with_tokens()
        .any(|e| matches!(e.kind(), EQ2 | NEQ | LT | LTEQ | GT | GTEQ));
    let rhs = parent.children().nth(1)?;
    if !is_comparison || rhs != node {
        return None;
    }
    let compared = text(line_index::TextRange::new(
        parent.text_range().start(),
        operand.text_range().end(),
    ))?;
    Some(format!(
        "`{op}` applies to the right operand only; to apply it to the comparison, write `({compared}){op}`"
    ))
}

/// The note and help of E3001 at the right operand of `&&` or `||` that is the scrutinee of a
/// `match` ([`emela_types::DiagnosticKind::MatchOnLogical`]). `match` binds more loosely than the
/// operator (`[fn.operator]`), so the note names the whole scrutinee and the help encloses the
/// right operand and the `match` in parentheses. The source text is quoted only when the
/// operator expression is on one line; otherwise the operator stands for it.
fn with_match_on_logical(
    out: Diagnostic,
    parse: &Parse,
    op: &str,
    scrutinee: emela_resolve::hir::Span,
    rhs: emela_resolve::hir::Span,
) -> Diagnostic {
    let text = parse.syntax().text();
    let quote = |range: line_index::TextRange| {
        let source = text.slice(range).to_string();
        (!source.contains('\n')).then_some(source)
    };
    let lhs = line_index::TextRange::new(scrutinee.range.start(), rhs.range.start());
    let lhs = quote(lhs).map(|s| s.trim_end().trim_end_matches(op).trim_end().to_owned());
    match (quote(scrutinee.range), lhs, quote(rhs.range)) {
        (Some(whole), Some(lhs), Some(rhs)) => out
            .with_note(format!(
                "the scrutinee of this `match` is `{whole}`, because `match` binds more loosely than `{op}`"
            ))
            .with_help(format!(
                "to match on `{rhs}` only, write `{lhs} {op} ({rhs} match {{ ... }})`"
            )),
        _ => out
            .with_note(format!(
                "the scrutinee of this `match` is the whole `{op}` expression, because `match` binds more loosely than `{op}`"
            ))
            .with_help(format!(
                "to match on the right operand of `{op}` only, enclose it and the `match` in parentheses"
            )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (module name, range text) for each import.
    fn imports_of(src: &str) -> Vec<(String, String)> {
        let (imports, _) = imports(&emela_syntax::parse(src));
        imports
            .into_iter()
            .map(|i| (i.path.to_string(), src[i.range].to_owned()))
            .collect()
    }

    #[test]
    fn path_with_and_without_names() {
        assert_eq!(
            imports_of("import Http.Client\nimport Data.Json.{Json, decode}\nimport Util\n"),
            [
                ("Http.Client".into(), "Http.Client".into()),
                ("Data.Json".into(), "Data.Json".into()),
                ("Util".into(), "Util".into()),
            ]
        );
    }

    #[test]
    fn broken_imports_are_set_apart() {
        let src = "import http\nimport Http.\nimport\nimport Json.{x\nimport Ok\n";
        let parse = emela_syntax::parse(src);
        assert!(!parse.diagnostics().is_empty());
        assert_eq!(imports_of(src), [("Ok".into(), "Ok".into())]);
        let (_, broken) = imports(&parse);
        assert_eq!(
            broken,
            [ModuleName::parse("Http"), ModuleName::parse("Json")]
        );
    }

    #[test]
    fn import_after_declaration_still_counts() {
        // E1201 is a placement error; the import itself is readable.
        let src = "let x = 1\nimport Json\n";
        assert_eq!(imports_of(src), [("Json".into(), "Json".into())]);
    }
}
