//! Completion (LSP `textDocument/completion`).
//!
//! Source being edited is syntactically broken, so the context (inside an import, after a `.`)
//! is decided from the text before the cursor, and candidates come from the resolver and type
//! checker results.

use emela_resolve::hir::{
    DefId, DefKind, Expr, ExprId, ExprKind, Fields, Item, Literal, LocalId, LocalKind, Param,
    PatId, PatKind, Program, Res, Stmt,
};
use emela_resolve::{ModuleId, ModuleName};
use emela_syntax::SyntaxKind;
use emela_syntax::ast::AstNode;
use emela_types::Ty;
use line_index::{TextRange, TextSize};

use crate::check::analysis::Analysis;
use crate::check::program::TypedProgram;
use crate::ide::hover::DisplayScope;
use crate::source::FileId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    pub kind: CompletionKind,
    /// A description shown beside the candidate, such as a type or module name.
    pub detail: Option<String>,
    /// Text inserted when chosen; `None` means `label`.
    pub insert_text: Option<String>,
    /// The definition's `##` comment, as Markdown.
    pub documentation: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompletionKind {
    /// A local (parameter, binding, pattern variable).
    Local,
    Fn,
    Const,
    /// A constructor (a type's constructor, an enum variant).
    Ctor,
    Type,
    Enum,
    Error,
    Effect,
    Handler,
    Layer,
    Trait,
    /// An effect operation or a trait function.
    Method,
    Field,
    Module,
    Keyword,
    /// A named argument label (`h: `).
    Label,
}

/// Keywords (spec 3.1) offered at the start of a word. `as` has no syntax of its own, so it is
/// not offered.
const KEYWORDS: &[&str] = &[
    "fn", "type", "enum", "error", "const", "trait", "impl", "effect", "handler", "layer",
    "import", "pub", "opaque", "suspend", "if", "else", "match", "where", "fail", "escape", "use",
    "with", "assert", "loop", "for", "break", "self", "Self",
];

/// The reserved words of the experimental feature `ensure` (`[kw.reserved]`), offered with
/// [`KEYWORDS`] in a module that enables it.
const ENSURE_KEYWORDS: &[&str] = &["ensure", "instead"];

/// The reserved word of the experimental feature `dyn-handler` (`[kw.reserved]`), offered with
/// [`KEYWORDS`] in the body of a `dyn handler`.
const PROVIDE_KEYWORDS: &[&str] = &["provide"];

/// Filtering by the partially typed name is left to the editor.
pub(crate) fn complete(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    offset: TextSize,
) -> Vec<Completion> {
    let Some(module) = module_of(analysis, file) else {
        return Vec::new();
    };
    let text = analysis.sources[file].text();
    let Some(before) = text.get(..usize::from(offset)) else {
        return Vec::new();
    };
    let features = analysis.modules.syntax_features(module);
    if let Some(items) = lexical(analysis, module, before, features) {
        return items;
    }
    // In an opening tag of markup, the parameters of its fn that are not written yet. The children
    // are what is between the tags, not an attribute.
    if let Some(tag) = crate::ide::markup::start_tag(program, analysis, file, offset) {
        let typed = |range: &TextRange| range.start() < offset;
        let current = (tag.name)
            .filter(|(_, range)| typed(range))
            .map(|(name, _)| name);
        return crate::ide::markup::params(program, tag.callee)
            .into_iter()
            .filter(|(label, _)| {
                label != "children"
                    && (Some(label) == current.as_ref() || !tag.written.contains(label))
            })
            .map(|(label, ty)| Completion {
                label,
                kind: CompletionKind::Label,
                detail: Some(ty),
                insert_text: None,
                documentation: None,
            })
            .collect();
    }
    let cx = Context {
        program,
        analysis,
        module,
        path: analysis.sources[file].path(),
        text,
        docs: crate::ide::documentation::Documentation::default(),
    };
    // Before the partially typed name.
    let start = before.trim_end_matches(is_name_char).len();
    let line = &before[before[..start].rfind('\n').map_or(0, |i| i + 1)..start];
    let mut items = if let Some(rest) = line.trim_start().strip_prefix("import ") {
        cx.import(rest)
    } else if before[..start].ends_with('.') && !before[..start].ends_with("..") {
        let left = &before[..start - 1];
        if Tokens::new(left, features).path_of_item() {
            cx.item_members(left, offset)
        } else {
            cx.after_dot(left)
        }
    } else {
        let tokens = Tokens::new(&before[..start], features);
        match tokens.texts.last() {
            Some(&"use") => cx.in_scope(offset, |kind| kind == DefKind::Effect),
            Some(_) if tokens.clause_before(tokens.kinds.len(), "uses") => {
                cx.in_scope(offset, |kind| kind == DefKind::Effect)
            }
            Some(&"with") => cx.items(cx.scope_defs().into_iter().filter(|&def| {
                let hir = cx.hir();
                match hir.defs[def].kind {
                    DefKind::Handler | DefKind::Layer => true,
                    // The X of an item `X by S` (`[effect.label]`).
                    DefKind::Effect => !hir.is_provided_by_host(def),
                    _ => false,
                }
            })),
            _ if let Some(provided) = tokens.provided() => cx.sources(offset, &provided),
            _ => match tokens.slot() {
                Some(Slot::Effect) => cx.in_scope(offset, |kind| kind == DefKind::Effect),
                Some(Slot::Error) => cx.in_scope(offset, |kind| kind == DefKind::Error),
                Some(Slot::Trait) => cx.in_scope(offset, |kind| kind == DefKind::Trait),
                Some(Slot::Type) => {
                    let mut items = cx.in_scope(offset, is_type);
                    items.extend(cx.type_modules());
                    items
                }
                None => {
                    // At the start of a call argument, offer labels not yet written first.
                    let start = TextSize::of(&before[..start]);
                    let mut items = labels(program, analysis, file, start, &cx.docs);
                    items.extend(cx.in_scope(offset, |_| true));
                    let ensure = if analysis.modules.syntax_features(module).ensure {
                        ENSURE_KEYWORDS
                    } else {
                        &[]
                    };
                    let provide = if cx.in_dyn_handler(offset) {
                        PROVIDE_KEYWORDS
                    } else {
                        &[]
                    };
                    let keywords = KEYWORDS.iter().chain(ensure).chain(provide);
                    items.extend(keywords.map(|k| Completion {
                        label: (*k).to_owned(),
                        kind: CompletionKind::Keyword,
                        documentation: None,
                        detail: None,
                        insert_text: None,
                    }));
                    items
                }
            },
        }
    };
    // For duplicate names, keep the first found (the innermost).
    let mut seen = std::collections::HashSet::new();
    items.retain(|item| seen.insert(item.label.clone()));
    items
}

/// Whether a `{` just typed before `offset` opens a place for names: the names of an import, an
/// effect set, or the interpolation of a string. Elsewhere it mostly opens a block, where a list
/// shown unasked would take the Enter that starts the first line (`[lsp.capabilities]`).
#[must_use]
pub fn brace_opens_names(analysis: &Analysis, file: FileId, offset: TextSize) -> bool {
    let Some(module) = module_of(analysis, file) else {
        return false;
    };
    let text = analysis.sources[file].text();
    let Some(before) = text.get(..usize::from(offset)) else {
        return false;
    };
    let Some(head) = before.strip_suffix('{') else {
        return false;
    };
    let line = &before[before.rfind('\n').map_or(0, |i| i + 1)..];
    if head.ends_with('#') || line.trim_start().starts_with("import ") {
        return true;
    }
    let tokens = Tokens::new(before, analysis.modules.syntax_features(module));
    // `if uses {` opens a block after a variable named `uses` (`[kw.contextual]`), which `slot` does
    // not tell apart from the clause.
    // In a comment the brace is no token.
    let Some(open) = tokens.kinds.len().checked_sub(1) else {
        return false;
    };
    (!tokens.word_before(open, "uses") || tokens.clause_before(open, "uses"))
        && matches!(tokens.slot(), Some(Slot::Effect))
}

/// Attributes a user can write (spec `[kw.annotation]`), offered after `@`.
const ATTRIBUTES: &[&str] = &[
    "external",
    "export",
    "entry",
    "test",
    "deprecated",
    "key",
    "tag",
];

/// Attributes allowed only in the bundled core sources (E2201), offered there only.
const CORE_ATTRIBUTES: &[&str] = &["intrinsic"];

/// The language names of `@external` and `@export` (spec `[ext.decl]`, `[ext.export]`; others are
/// E1303).
const LANGUAGES: &[&str] = &["js", "wasm", "c"];

/// Contexts decided by the lexical position alone, before any name lookup: inside a comment or
/// a string nothing is offered; after `@`, attribute names; in the first argument of
/// `@external(` and `@export(`, language names. `None` leaves the position to the name contexts.
///
/// Only the text before the cursor is lexed, so what follows (often not yet written) cannot
/// change the answer. The lexer reports each string and interpolation still open at the end of
/// the input with a range ending there, so the innermost open one (the one opened last) tells
/// whether the cursor is in string text or in the code of an interpolation (`#{ }`). A single-line
/// string closed by a line break is reported with a range ending at that break, not at the end.
fn lexical(
    analysis: &Analysis,
    module: ModuleId,
    before: &str,
    features: emela_syntax::SyntaxFeatures,
) -> Option<Vec<Completion>> {
    use emela_syntax::{DiagnosticCode, SyntaxKind};
    // In a `.emelx` file, a `#` in the text of markup is a character and begins no comment.
    let lexed = emela_syntax::lex_with(before, features);
    let end = TextSize::of(before);
    let in_comment = lexed
        .tokens
        .iter()
        .rfind(|t| t.kind != SyntaxKind::EOF)
        .is_some_and(|t| {
            matches!(t.kind, SyntaxKind::COMMENT | SyntaxKind::DOC_COMMENT) && t.range.end() == end
        });
    let in_string = lexed
        .diagnostics
        .iter()
        .filter(|d| {
            d.range.end() == end
                && matches!(
                    d.code,
                    DiagnosticCode::UnterminatedString | DiagnosticCode::UnterminatedInterpolation
                )
        })
        .max_by_key(|d| d.range.start())
        .is_some_and(|d| d.code == DiagnosticCode::UnterminatedString);
    if in_comment || in_string {
        return Some(Vec::new());
    }
    let head = before.trim_end_matches(is_name_char);
    let keywords = |names: &mut dyn Iterator<Item = &&str>| {
        names
            .map(|name| Completion {
                label: (*name).to_owned(),
                kind: CompletionKind::Keyword,
                detail: None,
                insert_text: None,
                documentation: None,
            })
            .collect()
    };
    if head.ends_with('@') {
        // `intrinsic` outside core would only produce E2201.
        let core: &[&str] = if analysis.modules.is_core(module) {
            CORE_ATTRIBUTES
        } else {
            &[]
        };
        return Some(keywords(&mut ATTRIBUTES.iter().chain(core)));
    }
    let open = head.trim_end().strip_suffix('(')?;
    if ["@external", "@export"]
        .iter()
        .any(|attr| open.trim_end().ends_with(attr))
    {
        return Some(keywords(&mut LANGUAGES.iter()));
    }
    None
}

/// At the start of a call argument (after `f(` or a comma, with only a partial name), the
/// callee's labels not yet written. Choosing one inserts `label: `; the detail is the parameter
/// type. `start` is before the partial name.
fn labels(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    start: TextSize,
    docs: &crate::ide::documentation::Documentation,
) -> Vec<Completion> {
    let Some(call) = crate::ide::signature::call_at(program, analysis, file, start) else {
        return Vec::new();
    };
    if !call.args.last().is_some_and(|current| current.is_empty())
        || call.is_loop_head(&program.hir)
    {
        return Vec::new();
    }
    let Some((_, Ty::Fn(mut f), params, labels)) =
        crate::ide::signature::callee_type(program, call.callee)
    else {
        return Vec::new();
    };
    // The receiver of a method and the left side of a pipe fill the first parameters, so their
    // labels are not offered.
    let labels = crate::ide::signature::without_filled(call.filled, &mut f.params, labels);
    let cons = &program.types.ty_table.cons;
    let callee = crate::ide::signature::callee_def(program, call.callee);
    labels
        .iter()
        .zip(&f.params)
        .enumerate()
        .filter_map(|(i, (label, ty))| {
            let label = label.as_deref()?;
            (!call.is_given(i, label)).then(|| Completion {
                label: format!("{label}:"),
                kind: CompletionKind::Label,
                documentation: callee.and_then(|def| docs.field(program, analysis, def, label)),
                detail: Some(ty.display_with(cons, &params).to_string()),
                insert_text: Some(format!("{label}: ")),
            })
        })
        .collect()
}

struct Context<'a> {
    program: &'a TypedProgram,
    analysis: &'a Analysis,
    module: ModuleId,
    path: &'a std::path::Path,
    text: &'a str,
    docs: crate::ide::documentation::Documentation,
}

impl Context<'_> {
    fn hir(&self) -> &Program {
        &self.program.hir
    }

    /// The module an import path names, unless it does not exist for this module (one under
    /// `Rootstock`, `[lsp.completion]`).
    fn module_named(&self, path: &ModuleName) -> Option<ModuleId> {
        let modules = &self.analysis.modules;
        modules
            .lookup(path)
            .filter(|&m| modules.can_see(self.module, m))
    }

    /// After `import`: inside `{`, the module's pub names; before it, the next segment of the
    /// module name.
    fn import(&self, rest: &str) -> Vec<Completion> {
        if let Some((path, _)) = rest.split_once('{') {
            let name = ModuleName::parse(path.trim().trim_end_matches('.'));
            let Some(target) = self.module_named(&name) else {
                return Vec::new();
            };
            return self.members(target);
        }
        // For `import Http.`, the next segment of module names starting with `Http.`.
        let typed: Vec<&str> = rest.trim().split('.').collect();
        let typed = &typed[..typed.len() - 1];
        let mut items: Vec<Completion> = self
            .analysis
            .modules
            .iter()
            .filter(|&(id, _)| id != self.module && self.analysis.modules.can_see(self.module, id))
            .filter_map(|(_, data)| {
                let segments = data.name.segments();
                if segments.len() <= typed.len() || segments.iter().zip(typed).any(|(s, t)| s != t)
                {
                    return None;
                }
                Some(Completion {
                    label: segments[typed.len()].to_string(),
                    kind: CompletionKind::Module,
                    documentation: None,
                    detail: Some(data.name.to_string()),
                    insert_text: None,
                })
            })
            .collect();
        items.sort_by(|a, b| a.label.cmp(&b.label));
        items
    }

    /// After `.`: if the left is a run of uppercase names, the contents of a module or trait;
    /// otherwise, from the expression's type, operations of a capability value, or fields and
    /// methods. `left` is the text before the `.`.
    fn after_dot(&self, left: &str) -> Vec<Completion> {
        let name = left.trim_end();
        let path = &name[name.trim_end_matches(|c| is_name_char(c) || c == '.').len()..];
        let segments: Vec<&str> = path.split('.').collect();
        match self.dot_left(&segments) {
            Some(Left::Module(m)) => self.members(m),
            Some(Left::Trait(t)) => self.trait_fns(t),
            Some(Left::Enum(e)) => self.variants(e),
            None => self.expr_members(TextSize::of(left)),
        }
    }

    /// The handler members that an item of a `with` or a `layer`, or the right of `by`, can open
    /// after the `.` that follows `left` (`[lsp.completion]`): those of an effect or a label, or of
    /// the effects of a capability in a variable. Empty when `left` is neither.
    fn members_of_effect(&self, left: &str, offset: TextSize) -> Vec<Completion> {
        let hir = self.hir();
        let types = &self.program.types;
        let name = left.trim_end();
        let path = &name[name.trim_end_matches(|c| is_name_char(c) || c == '.').len()..];
        let segments: Vec<&str> = path.split('.').collect();
        let effect = match &segments[..] {
            [name] => self.in_scope_named(name, DefKind::Effect),
            [.., module, name] => self
                .imported_module(module)
                .and_then(|m| self.pub_named(m, name, DefKind::Effect)),
            [] => None,
        };
        let effects: Vec<DefId> = match (effect, &segments[..]) {
            (Some(effect), _) => vec![effect],
            (None, [name]) => visible_locals(hir, self.module, self.text, offset)
                .into_iter()
                .find(|&local| hir.locals[local].name == *name)
                .and_then(|local| match types.locals.get(local)? {
                    Ty::Cap(effects, _) => Some(effects.iter().map(|e| e.def).collect()),
                    _ => None,
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        self.items(
            effects
                .iter()
                .flat_map(|&effect| hir.effect_members(effect))
                .copied(),
        )
    }

    /// What can follow the `.` after `left` in an item: the handler members, then the pub
    /// definitions of a module of the same name, where a member is looked up first
    /// (`[module.resolution]`). An item names no operation, so those of a capability are left out.
    fn item_members(&self, left: &str, offset: TextSize) -> Vec<Completion> {
        let mut members = self.members_of_effect(left, offset);
        if members.is_empty() {
            return self.after_dot(left);
        }
        let name = left.trim_end();
        let path = &name[name.trim_end_matches(|c| is_name_char(c) || c == '.').len()..];
        if let Some(Left::Module(m)) = self.dot_left(&path.split('.').collect::<Vec<_>>()) {
            members.extend(self.members(m));
        }
        members
    }

    /// Whether the position is in the body of a `dyn handler` (`[effect.dyn-handler]`).
    fn in_dyn_handler(&self, offset: TextSize) -> bool {
        let hir = self.hir();
        hir.items.iter().any(|(_, item)| match item {
            Item::Handler(h) if h.is_dyn() => h.init.is_some_and(|body| {
                let span = hir.exprs[body].span;
                span.module == self.module && span.range.contains_inclusive(offset)
            }),
            _ => false,
        })
    }

    /// The name left of `.` (`[module.resolution]`): an imported name or core module, otherwise
    /// an enum in scope or a trait. From the second segment on, pub traits and enums of the
    /// module. A module comes first, so an enum of the name of a module is not looked at.
    fn dot_left(&self, segments: &[&str]) -> Option<Left> {
        if !segments
            .iter()
            .all(|s| s.starts_with(|c: char| c.is_ascii_uppercase()))
        {
            return None;
        }
        let (first, rest) = segments.split_first()?;
        let mut left = if let Some(m) = self.imported_module(first) {
            Left::Module(m)
        } else if let Some(m) = self
            .analysis
            .modules
            .lookup(&ModuleName::new([*first]))
            .filter(|&m| self.analysis.modules.is_core(m))
        {
            Left::Module(m)
        } else if let Some(e) = self.in_scope_named(first, DefKind::Enum) {
            Left::Enum(e)
        } else {
            Left::Trait(self.in_scope_named(first, DefKind::Trait)?)
        };
        for segment in rest {
            let Left::Module(m) = left else { return None };
            left = match self.pub_named(m, segment, DefKind::Trait) {
                Some(t) => Left::Trait(t),
                None => Left::Enum(self.pub_named(m, segment, DefKind::Enum)?),
            };
        }
        Some(left)
    }

    /// The definition `name` of the kind (an enum or a trait) that this module can write
    /// unqualified: its own, one imported by name, or one of the Prelude.
    fn in_scope_named(&self, name: &str, kind: DefKind) -> Option<DefId> {
        let hir = self.hir();
        let is_it = |def: DefId| hir.defs[def].kind == kind && hir.defs[def].name == name;
        let mut own = hir.modules.get(self.module)?.items.iter().copied();
        if let Some(def) = own.find(|&d| is_it(d)) {
            return Some(def);
        }
        for (path, names) in imports(self.path, self.text) {
            if !names.iter().any(|n| n == name) {
                continue;
            }
            let module = self.module_named(&path);
            if let Some(def) = module.and_then(|m| self.pub_named(m, name, kind)) {
                return Some(def);
            }
        }
        hir.prelude.defs.iter().copied().find(|&d| is_it(d))
    }

    /// The pub definition `name` of the kind in `module`.
    fn pub_named(&self, module: ModuleId, name: &str, kind: DefKind) -> Option<DefId> {
        let hir = self.hir();
        hir.modules.get(module)?.items.iter().copied().find(|&def| {
            let data = &hir.defs[def];
            data.kind == kind && data.name == name && data.is_pub
        })
    }

    /// The variants of the enum `def`, offered after `E.` (`[data.enum]`).
    fn variants(&self, def: DefId) -> Vec<Completion> {
        match self.hir().item(def) {
            Some(Item::Enum(e)) => e
                .variants
                .iter()
                .filter_map(|&v| self.def_item(v))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The module `B` brought in by this file's `import A.B`.
    fn imported_module(&self, alias: &str) -> Option<ModuleId> {
        imports(self.path, self.text)
            .into_iter()
            .find(|(path, _)| path.last() == alias)
            .and_then(|(path, _)| self.module_named(&path))
    }

    /// pub definitions of the module (names other modules can reach), including enum variants.
    fn members(&self, module: ModuleId) -> Vec<Completion> {
        let hir = self.hir();
        let Some(items) = hir.modules.get(module) else {
            return Vec::new();
        };
        let mut defs = Vec::new();
        for &def in &items.items {
            defs.push(def);
            if let Some(Item::Enum(e)) = hir.item(def) {
                defs.extend(e.variants.iter().copied());
            }
        }
        defs.into_iter()
            .filter(|&def| hir.defs[def].is_pub)
            .filter_map(|def| self.def_item(def))
            .collect()
    }

    fn trait_fns(&self, def: DefId) -> Vec<Completion> {
        match self.hir().item(def) {
            Some(Item::Trait(t)) => t.fns.iter().filter_map(|&f| self.def_item(f)).collect(),
            _ => Vec::new(),
        }
    }

    /// From the type of the expression left of the `.` at `dot` (`[lsp.completion]`): operations
    /// of a capability value, or fields of a type or error followed by the functions that can be
    /// called as methods.
    fn expr_members(&self, dot: TextSize) -> Vec<Completion> {
        let hir = self.hir();
        let types = &self.program.types;
        // The `.` is between the left expression and the name, which is empty when it is not
        // written yet.
        let base = hir.exprs.iter().find_map(|(_, e)| match &e.kind {
            ExprKind::Field { base, name }
                if e.span.module == self.module
                    && hir.exprs[*base].span.range.end() <= dot
                    && dot < name.span.range.start() =>
            {
                Some(*base)
            }
            _ => None,
        });
        let ty = base.and_then(|base| match hir.exprs[base].kind {
            // The `.` after an integer literal is a decimal point.
            ExprKind::Lit(Literal::Int(_)) => None,
            // Also where type inference does not reach the expression: `dbg(x., ..y)`.
            ExprKind::Path(Res::Local(local)) => types.locals.get(local),
            _ => types.exprs.get(base),
        });
        let Some(ty) = ty else {
            return Vec::new();
        };
        let mut items = self.fields_of(ty);
        // Then the functions that can be called as methods (`[type.rules]`).
        let scope = DisplayScope::at(self.program, self.module, dot);
        let ty = &scope.shift_ty(ty);
        let cons = &types.ty_table.cons;
        for def in emela_types::methods_of(hir, types, self.module, ty, &scope.params) {
            let Some(sig) = types.sigs.get(def) else {
                continue;
            };
            let Ty::Fn(f) = &sig.scheme.ty else {
                continue;
            };
            // The first parameter is x of `x.f(...)`.
            let called = Ty::func_sets(
                f.params.iter().skip(1).cloned(),
                f.ret.clone(),
                f.fails.clone(),
                f.uses.clone(),
            );
            items.push(Completion {
                label: hir.defs[def].name.to_string(),
                kind: CompletionKind::Method,
                detail: Some(called.display_with(cons, &sig.scheme.params).to_string()),
                documentation: self.docs.definition(self.program, self.analysis, def),
                insert_text: None,
            });
        }
        items
    }

    /// The operations of a capability value, or the fields of a type, an error or a handler.
    fn fields_of(&self, ty: &Ty) -> Vec<Completion> {
        let hir = self.hir();
        let types = &self.program.types;
        match ty {
            // The operations of every effect of the capability (`[effect.use]`).
            Ty::Cap(effects, _) => effects
                .iter()
                .flat_map(|effect| hir.effect_ops(effect.def))
                .filter_map(|&op| self.def_item(op))
                .collect(),
            Ty::Named(con, _) => {
                let def = types.ty_table.def(*con);
                let fields = match hir.item(def) {
                    Some(Item::Type(t)) => match &t.fields {
                        Fields::Named(fields) => fields,
                        _ => return Vec::new(),
                    },
                    Some(Item::Error(e)) => match &e.fields {
                        Fields::Named(fields) => fields,
                        _ => return Vec::new(),
                    },
                    // A handler value (`self.`, spec 8.4).
                    Some(Item::Handler(h)) => &h.fields,
                    _ => return Vec::new(),
                };
                fields
                    .iter()
                    .map(|f| Completion {
                        label: f.name.to_string(),
                        kind: CompletionKind::Field,
                        documentation: self.docs.field(self.program, self.analysis, def, &f.name),
                        detail: hir.types[f.ty].span.and_then(|s| self.source_text(s)),
                        insert_text: None,
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// Names visible from the position: locals (innermost first), this module's definitions,
    /// imported names and modules, core modules, and the Prelude, in that order. `want` filters
    /// definitions by kind (locals and modules are offered only when nothing is filtered).
    fn in_scope(&self, offset: TextSize, want: impl Fn(DefKind) -> bool) -> Vec<Completion> {
        let hir = self.hir();
        let all = want(DefKind::Fn) && want(DefKind::Type);
        let mut items = Vec::new();
        if all {
            items.extend(self.locals(offset, |_| true));
        }
        let defs = self.scope_defs().into_iter();
        items.extend(self.items(defs.filter(|&def| want(hir.defs[def].kind))));
        if all {
            items.extend(self.modules(&imports(self.path, self.text), None));
        }
        items
    }

    /// The variables visible from the position (innermost first) for which `want` holds.
    fn locals(&self, offset: TextSize, want: impl Fn(LocalId) -> bool) -> Vec<Completion> {
        let hir = self.hir();
        let scope = DisplayScope::at(self.program, self.module, offset);
        visible_locals(hir, self.module, self.text, offset)
            .into_iter()
            .filter(|&local| want(local))
            .map(|local| Completion {
                label: hir.locals[local].name.to_string(),
                kind: CompletionKind::Local,
                documentation: None,
                detail: self.program.types.locals.get(local).map(|ty| {
                    let ty = scope.shift_ty(ty);
                    ty.display_with(&self.program.types.ty_table.cons, &scope.params)
                        .to_string()
                }),
                insert_text: None,
            })
            .collect()
    }

    fn items(&self, defs: impl Iterator<Item = DefId>) -> Vec<Completion> {
        defs.filter_map(|def| self.def_item(def)).collect()
    }

    /// What can be the source S of an item `X by S` whose X is written `provided`
    /// (`[effect.label]`): the handlers that implement the effect of X, that effect and its labels
    /// other than X, and the variables that are capabilities of that effect.
    fn sources(&self, offset: TextSize, provided: &[&str]) -> Vec<Completion> {
        let types = &self.program.types;
        let x = match provided {
            [name] => self.in_scope_named(name, DefKind::Effect),
            [.., module, name] => self
                .imported_module(module)
                .and_then(|m| self.pub_named(m, name, DefKind::Effect)),
            [] => None,
        };
        let Some(x) = x else {
            return Vec::new();
        };
        let base = |def: DefId| types.sigs.label_base(def).map_or(def, |tag| tag.def);
        let effect = base(x);
        let mut items =
            self.items(self.scope_defs().into_iter().filter(
                |&def| match self.hir().defs[def].kind {
                    DefKind::Handler => {
                        let effects = types.sigs.handler_effects(def);
                        effects.iter().any(|tag| tag.def == effect)
                    }
                    DefKind::Effect => def != x && base(def) == effect,
                    _ => false,
                },
            ));
        items.extend(self.locals(offset, |local| {
            matches!(types.locals.get(local), Some(Ty::Cap(effects, _))
                if effects.iter().any(|tag| tag.def == effect))
        }));
        items
    }

    /// The definitions that can be written unqualified, with the variants of enums: this module's,
    /// the imported ones, and those of the Prelude, in that order.
    fn scope_defs(&self) -> Vec<DefId> {
        let hir = self.hir();
        let mut defs: Vec<DefId> = Vec::new();
        if let Some(own) = hir.modules.get(self.module) {
            for &def in &own.items {
                defs.push(def);
                if let Some(Item::Enum(e)) = hir.item(def) {
                    defs.extend(e.variants.iter().copied());
                }
            }
        }
        let imports = imports(self.path, self.text);
        for (path, names) in &imports {
            let Some(target) = self.module_named(path) else {
                continue;
            };
            let Some(module) = hir.modules.get(target) else {
                continue;
            };
            let mut found: Vec<DefId> = module.items.clone();
            for &def in &module.items {
                if let Some(Item::Enum(e)) = hir.item(def) {
                    found.extend(e.variants.iter().copied());
                }
            }
            defs.extend(found.into_iter().filter(|&def| {
                let data = &hir.defs[def];
                data.is_pub && names.iter().any(|n| *n == data.name)
            }));
        }
        defs.extend(hir.prelude.defs.iter().copied());
        defs
    }

    /// Imported modules, and core modules that can be written left of `.` without an import.
    /// With `keep`, only the modules found for which it holds.
    fn modules(
        &self,
        imports: &[(ModuleName, Vec<String>)],
        keep: Option<&dyn Fn(ModuleId) -> bool>,
    ) -> Vec<Completion> {
        let modules = &self.analysis.modules;
        let imported = imports
            .iter()
            .map(|(path, _)| (self.module_named(path), path.clone()))
            // The name of an import that is E2004 is still shown, but not of one under `Rootstock`.
            .filter(|(id, path)| id.is_some() || !path.is_under_rootstock());
        let core = modules
            .iter()
            .filter(|&(id, data)| {
                modules.is_core(id)
                    && data.name.segments().len() == 1
                    && data.name.last() != emela_resolve::PRELUDE
            })
            .map(|(id, data)| (Some(id), data.name.clone()));
        imported
            .chain(core)
            .filter(|&(id, _)| keep.is_none_or(|keep| id.is_some_and(keep)))
            .map(|(_, name)| Completion {
                label: name.last().to_string(),
                kind: CompletionKind::Module,
                documentation: None,
                detail: Some(name.to_string()),
                insert_text: None,
            })
            .collect()
    }

    /// The modules that can be written at the head of a type (`Shapes.Shape`): those with a pub
    /// type, enum or error.
    fn type_modules(&self) -> Vec<Completion> {
        let hir = self.hir();
        let has_types = |module: ModuleId| {
            hir.modules.get(module).is_some_and(|m| {
                m.items.iter().any(|&def| {
                    let data = &hir.defs[def];
                    data.is_pub && is_type(data.kind)
                })
            })
        };
        self.modules(&imports(self.path, self.text), Some(&has_types))
    }

    /// Definitions without a kind (impls and their functions, type parameters) are not offered,
    /// nor are those of an experimental feature that the module does not enable
    /// (`[intro.experimental]`). A constructor named like its type is offered as the type (they
    /// merge later since the names match).
    fn def_item(&self, def: DefId) -> Option<Completion> {
        if self.hir().hides_experimental(self.module, def) {
            return None;
        }
        let data = &self.hir().defs[def];
        let kind = match data.kind {
            DefKind::Fn => CompletionKind::Fn,
            DefKind::Const => CompletionKind::Const,
            DefKind::Ctor => CompletionKind::Ctor,
            DefKind::Type | DefKind::BuiltinType => CompletionKind::Type,
            DefKind::Enum => CompletionKind::Enum,
            DefKind::Error => CompletionKind::Error,
            DefKind::Effect => CompletionKind::Effect,
            DefKind::Handler | DefKind::Member => CompletionKind::Handler,
            DefKind::Layer => CompletionKind::Layer,
            DefKind::Trait => CompletionKind::Trait,
            DefKind::Op | DefKind::TraitFn => CompletionKind::Method,
            DefKind::Impl | DefKind::ImplFn | DefKind::TypeParam => return None,
        };
        let types = &self.program.types;
        let detail = types
            .sigs
            .get(def)
            .map(|sig| sig.scheme.display(&types.ty_table.cons).to_string());
        Some(Completion {
            label: data.name.to_string(),
            kind,
            detail,
            documentation: self.docs.definition(self.program, self.analysis, def),
            insert_text: None,
        })
    }

    fn source_text(&self, span: emela_resolve::hir::Span) -> Option<String> {
        let file = *self.analysis.files.get(span.module)?;
        let text = self.analysis.sources[file].text();
        text.get(std::ops::Range::<usize>::from(span.range))
            .map(str::to_owned)
    }
}

enum Left {
    Module(ModuleId),
    Trait(DefId),
    Enum(DefId),
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Kinds of definitions whose names can be written as a type (`[grammar.type]`). A trait is
/// written only in bounds, impl heads and derive, so it is not one of them.
fn is_type(kind: DefKind) -> bool {
    matches!(
        kind,
        DefKind::Type | DefKind::BuiltinType | DefKind::Enum | DefKind::Error
    )
}

/// A position in a signature, a declaration head or a type where only names of one kind can be
/// written (`[lsp.completion]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    /// An item of `uses { … }`, an effect set in type arguments, or the effect after
    /// `handler H:`.
    Effect,
    /// After `fails`, and after `|` in its error set.
    Error,
    /// The trait of an impl head, a supertrait, a bound of a declared type parameter, or a
    /// derive.
    Trait,
    /// The type of a parameter, a field, a binding or a const, a return type, a parameter of a
    /// function type, and a type argument.
    Type,
}

/// The tokens of the text before the cursor, without trivia and newlines, and the brackets they
/// leave open.
struct Tokens<'a> {
    kinds: Vec<SyntaxKind>,
    texts: Vec<&'a str>,
    /// Whether the token starts a line (a newline that is not a continuation is before it). One
    /// more at the end is for the token that would come next.
    line_start: Vec<bool>,
    /// For a closing bracket, its opening bracket.
    opener: Vec<Option<usize>>,
    /// The brackets still open at the end, outermost first.
    open: Vec<usize>,
}

impl<'a> Tokens<'a> {
    fn new(text: &'a str, features: emela_syntax::SyntaxFeatures) -> Self {
        use SyntaxKind as K;
        let mut tokens = Tokens {
            kinds: Vec::new(),
            texts: Vec::new(),
            line_start: Vec::new(),
            opener: Vec::new(),
            open: Vec::new(),
        };
        let mut line_start = true;
        for token in emela_syntax::lex_with(text, features).tokens {
            if token.kind.is_trivia() || token.kind == K::EOF {
                continue;
            }
            if token.kind == K::NEWLINE {
                line_start = true;
                continue;
            }
            let index = tokens.kinds.len();
            let opener = match token.kind {
                K::L_PAREN | K::L_BRACK | K::L_BRACE | K::INTERP_START | K::MARKUP_HOLE_START => {
                    tokens.open.push(index);
                    None
                }
                K::R_PAREN | K::R_BRACK | K::R_BRACE | K::INTERP_END | K::MARKUP_HOLE_END => {
                    tokens.open.pop()
                }
                _ => None,
            };
            tokens.kinds.push(token.kind);
            tokens
                .texts
                .push(&text[std::ops::Range::<usize>::from(token.range)]);
            tokens.line_start.push(std::mem::take(&mut line_start));
            tokens.opener.push(opener);
        }
        tokens.line_start.push(line_start);
        tokens
    }

    /// The slot at the end of these tokens (of the text before the partially typed name). The
    /// source being edited does not parse, so this reads only the shape of the tokens before the
    /// cursor. A position that this shape cannot tell apart from an expression (the parameters
    /// of a lambda or of `init`, a pattern before `:`) gets `None`, and with it the general
    /// candidates.
    ///
    /// One shape is read wrongly: after a lambda whose last parameter has a function type with a
    /// `fails` clause (`|f: fn() -> A fails E| `), the body is taken as the error set.
    fn slot(&self) -> Option<Slot> {
        use SyntaxKind as K;
        let end = self.kinds.len();
        let last = end.checked_sub(1).map(|i| self.kinds[i]);

        // `fails E1 | E2 | `.
        if self.clause_before(self.list_before(end, K::PIPE), "fails") {
            return Some(Slot::Error);
        }

        // `impl T:`, `impl T[A]:`, `trait T: A + `, `[A: B + ` in declared type parameters, and
        // `handler H:`, `handler H(…):`, `handler H[…]:`, `handler H[…](…):`.
        let list = self.list_before(end, K::PLUS);
        if let Some(colon) = list.checked_sub(1).filter(|&i| self.kinds[i] == K::COLON) {
            let head = self.group_before(colon).unwrap_or(colon);
            if self
                .type_ref_before(head)
                .is_some_and(|name| self.kind(name.wrapping_sub(1)) == Some(K::IMPL_KW))
                || (self.kind(colon.wrapping_sub(1)) == Some(K::TYPE_NAME)
                    && self.kind(colon.wrapping_sub(2)) == Some(K::TRAIT_KW))
            {
                return Some(Slot::Trait);
            }
            // The type parameters of a handler come before its fields (`[grammar.decl]`).
            let head = match self.kind(head.wrapping_sub(1)) {
                Some(K::R_BRACK) => self.group_before(head).unwrap_or(head),
                _ => head,
            };
            if list == end
                && self.kind(head.wrapping_sub(1)) == Some(K::TYPE_NAME)
                && self.kind(head.wrapping_sub(2)) == Some(K::HANDLER_KW)
            {
                return Some(Slot::Effect);
            }
            if let Some(&open) = self.open.last()
                && self.declares_params(open)
                && matches!(
                    self.kind(colon.wrapping_sub(1)),
                    Some(K::TYPE_NAME | K::UPPER_NAME)
                )
                && (colon - 2 == open || self.kind(colon - 2) == Some(K::COMMA))
            {
                return Some(Slot::Trait);
            }
        }

        // `dyn handler H(…) -> ` and `dyn handler H[…](…) -> ` (`[effect.dyn-handler]`).
        if last == Some(K::THIN_ARROW)
            && let Some(params) = self.group_before(end - 1)
        {
            let head = match self.kind(params.wrapping_sub(1)) {
                Some(K::R_BRACK) => self.group_before(params).unwrap_or(params),
                _ => params,
            };
            if self.kind(head.wrapping_sub(2)) == Some(K::HANDLER_KW)
                && self.word_before(head.wrapping_sub(2), "dyn")
            {
                return Some(Slot::Effect);
            }
        }

        // `derive A, B, ` after the fields or the variants of a declaration (`[trait.derive]`).
        let list = self.list_before(end, K::COMMA);
        if self.word_before(list, "derive")
            && list.checked_sub(2).is_some_and(|i| {
                matches!(
                    self.kinds[i],
                    K::TYPE_NAME | K::R_PAREN | K::R_BRACE | K::R_BRACK
                )
            })
        {
            return Some(Slot::Trait);
        }

        // At the start of an item inside a bracket still open.
        if let Some(&open) = self.open.last() {
            let item = self.item_start(open, end);
            let enclosing = self.open.len().checked_sub(2).map(|i| self.open[i]);
            match self.kinds[open] {
                K::L_BRACE if item == end => {
                    if self.word_before(open, "uses") {
                        return Some(Slot::Effect);
                    }
                    // `Tasks[E, { `: an effect set as a type argument.
                    if enclosing.is_some_and(|e| self.type_args(e))
                        && matches!(self.kind(open - 1), Some(K::L_BRACK | K::COMMA))
                    {
                        return Some(Slot::Effect);
                    }
                }
                // `List[`, `Map[K, `, and an error set `E1 | ` as a type argument.
                K::L_BRACK if self.type_args(open) && (item == end || last == Some(K::PIPE)) => {
                    return Some(Slot::Type);
                }
                // The parameters of a function type, `fn(A, `.
                K::L_PAREN if item == end && self.kind(open.wrapping_sub(1)) == Some(K::FN_KW) => {
                    return Some(Slot::Type);
                }
                // A variant with positional fields, `V(A, ` in an enum.
                K::L_PAREN
                    if item == end
                        && self.variant(open.wrapping_sub(1), enclosing)
                        && !self.kinds[open + 1..end].contains(&K::COLON) =>
                {
                    return Some(Slot::Type);
                }
                _ => {}
            }
        }

        match last {
            // `name: ` in the parameters of a function, the fields of a type, an error, a handler
            // or a variant, a binding at the start of a statement, and `const C: `. A label in a call
            // (`f(x: `) is a value position and is not matched.
            Some(K::COLON) => {
                let name = end.checked_sub(2)?;
                match self.kinds[name] {
                    K::UPPER_NAME if self.kind(name.wrapping_sub(1)) == Some(K::CONST_KW) => {
                        Some(Slot::Type)
                    }
                    K::LOWER_NAME => {
                        let open = self.open.last().copied();
                        let enclosing = self.open.len().checked_sub(2).map(|i| self.open[i]);
                        let first_in =
                            |open: usize| name - 1 == open || self.kind(name - 1) == Some(K::COMMA);
                        let field = open.is_some_and(|open| {
                            self.kinds[open] == K::L_PAREN
                                && first_in(open)
                                && self.declares_fields(open, enclosing)
                        });
                        let binding = (self.line_start[name]
                            || open.is_some_and(|o| name - 1 == o))
                            && open.is_none_or(|open| self.kinds[open] == K::L_BRACE);
                        (field || binding).then_some(Slot::Type)
                    }
                    _ => None,
                }
            }
            // A return type: `->` after the parameters of a function or a function type. After a
            // pattern (`Some(x) ->` in a match arm) it is a value position.
            Some(K::THIN_ARROW) => {
                let close = end.checked_sub(2)?;
                let open = self.opener[close]?;
                (self.kind(open.wrapping_sub(1)) == Some(K::FN_KW) || self.fn_params(open))
                    .then_some(Slot::Type)
            }
            _ => None,
        }
    }

    /// The X of an item of a `with` whose `by` ends these tokens (`with X by `,
    /// `with (H, X[A] by `), as the names of its path. `by` after the name of a function
    /// (`[grammar.decl]`) has no type name before it.
    fn provided(&self) -> Option<Vec<&'a str>> {
        use SyntaxKind as K;
        let end = self.kinds.len();
        if !self.word_before(end, "by") {
            return None;
        }
        let by = end - 1;
        let name_end = match self.kind(by.wrapping_sub(1)) {
            Some(K::R_BRACK) => self.group_before(by)?,
            _ => by,
        };
        let start = self.type_ref_before(name_end)?;
        let starts_item = match self.kind(start.wrapping_sub(1))? {
            K::WITH_KW | K::COMMA => true,
            K::L_PAREN => self.kind(start.wrapping_sub(2)) == Some(K::WITH_KW),
            _ => false,
        };
        let names = (start..name_end).step_by(2);
        starts_item.then(|| names.map(|i| self.texts[i]).collect())
    }

    /// Whether the names that end these tokens (`Files`, `fs`, `Util.Files`) are the head of an item
    /// of a `with` or a `layer`, or of the source on the right of `by`.
    fn path_of_item(&self) -> bool {
        use SyntaxKind as K;
        let is_name = |i: usize| {
            matches!(
                self.kind(i),
                Some(K::TYPE_NAME | K::UPPER_NAME | K::LOWER_NAME)
            )
        };
        let end = self.kinds.len();
        let mut start = end.wrapping_sub(1);
        if !is_name(start) {
            return false;
        }
        while self.kind(start.wrapping_sub(1)) == Some(K::DOT) && is_name(start.wrapping_sub(2)) {
            start -= 2;
        }
        if self.word_before(start, "by") {
            return true;
        }
        // The name that the item is bound to.
        if self.kind(start.wrapping_sub(1)) == Some(K::EQ) && is_name(start.wrapping_sub(2)) {
            start -= 2;
        }
        if let Some(&open) = self.open.last()
            && self.kinds[open] == K::L_BRACE
            && self.opens_layer(open)
        {
            return self.line_start[start] || self.item_start(open, start) == start;
        }
        // Back over the items before it, to `with` or `with (`.
        let mut i = start;
        while let Some(before) = i.checked_sub(1) {
            if self.kinds[before] == K::WITH_KW {
                return i == start || self.kinds[start - 1] == K::COMMA;
            }
            if self.open.contains(&before) {
                return self.kinds[before] == K::L_PAREN
                    && self.kind(before.wrapping_sub(1)) == Some(K::WITH_KW)
                    && (i == start || self.kinds[start - 1] == K::COMMA);
            }
            if self.kinds[before] == K::R_BRACE {
                return false;
            }
            i = self.opener[before].unwrap_or(before);
        }
        false
    }

    /// Whether the bracket `open` (`{`) is the body of a `layer L` or `layer L(…)`.
    fn opens_layer(&self, open: usize) -> bool {
        let name = match self.kind(open.wrapping_sub(1)) {
            Some(SyntaxKind::R_PAREN) => self.group_before(open).unwrap_or(open),
            _ => open,
        };
        self.kind(name.wrapping_sub(2)) == Some(SyntaxKind::LAYER_KW)
    }

    /// The kind at `i`, if there is a token there (an index below zero wraps and is out of range).
    fn kind(&self, i: usize) -> Option<SyntaxKind> {
        self.kinds.get(i).copied()
    }

    /// Whether the token right before `i` is the contextual keyword `word`.
    fn word_before(&self, i: usize, word: &str) -> bool {
        i.checked_sub(1)
            .is_some_and(|i| self.kinds[i] == SyntaxKind::LOWER_NAME && self.texts[i] == word)
    }

    /// Whether the token right before `i` is `fails` or `uses` (`word`) at the head of a clause of a
    /// signature or a function type, not a variable of that name (`[kw.contextual]`): the clause
    /// follows a type or the parameters, and its set starts on the same line
    /// (`[lex.continuation]`).
    fn clause_before(&self, i: usize, word: &str) -> bool {
        use SyntaxKind as K;
        self.word_before(i, word)
            && !self.line_start[i]
            && i.checked_sub(2).is_some_and(|i| {
                matches!(
                    self.kinds[i],
                    K::TYPE_NAME | K::UPPER_NAME | K::R_BRACK | K::R_PAREN | K::SELF_TYPE_KW
                )
            })
    }

    /// The start of the type reference (`Timeout`, `Http.Timeout`) that ends right before `end`.
    fn type_ref_before(&self, end: usize) -> Option<usize> {
        use SyntaxKind as K;
        let mut start = end.checked_sub(1)?;
        if !matches!(self.kinds[start], K::TYPE_NAME | K::UPPER_NAME) {
            return None;
        }
        while start >= 2 && self.kinds[start - 1] == K::DOT && self.kinds[start - 2] == K::TYPE_NAME
        {
            start -= 2;
        }
        Some(start)
    }

    /// The start of a run of type references each followed by `sep` (`A | B | `) that ends
    /// right before `end`; `end` itself when there is none.
    fn list_before(&self, end: usize, sep: SyntaxKind) -> usize {
        let mut start = end;
        while start > 0 && self.kinds[start - 1] == sep {
            match self.type_ref_before(start - 1) {
                Some(item) => start = item,
                None => break,
            }
        }
        start
    }

    /// The opening bracket of the group that ends right before `end`.
    fn group_before(&self, end: usize) -> Option<usize> {
        self.opener[end.checked_sub(1)?]
    }

    /// The start of the current item inside the bracket `open`: right after its last comma at
    /// that depth, or after `open`.
    fn item_start(&self, open: usize, end: usize) -> usize {
        let mut i = end;
        while i > open + 1 {
            i -= 1;
            if let Some(opener) = self.opener[i] {
                i = opener;
            } else if self.kinds[i] == SyntaxKind::COMMA {
                return i + 1;
            }
        }
        open + 1
    }

    /// Whether the bracket `open` (`[`) holds type arguments: it follows a type reference that
    /// is not the name being declared (`type Box[`, `impl Box[` declare type parameters).
    fn type_args(&self, open: usize) -> bool {
        use SyntaxKind as K;
        self.kinds[open] == K::L_BRACK
            && self.type_ref_before(open).is_some_and(|name| {
                !matches!(
                    self.kind(name.wrapping_sub(1)),
                    Some(
                        K::TYPE_KW
                            | K::ENUM_KW
                            | K::EFFECT_KW
                            | K::IMPL_KW
                            | K::TRAIT_KW
                            | K::HANDLER_KW
                    )
                )
            })
    }

    /// Whether the bracket `open` (`[`) declares type parameters: `fn f[`, `type T[`,
    /// `enum T[`, `effect T[`, `impl T[` or `handler H[`.
    fn declares_params(&self, open: usize) -> bool {
        use SyntaxKind as K;
        self.kinds[open] == K::L_BRACK
            && match self.kind(open.wrapping_sub(1)) {
                Some(K::LOWER_NAME) => self.kind(open.wrapping_sub(2)) == Some(K::FN_KW),
                Some(K::TYPE_NAME) => matches!(
                    self.kind(open.wrapping_sub(2)),
                    Some(K::TYPE_KW | K::ENUM_KW | K::EFFECT_KW | K::IMPL_KW | K::HANDLER_KW)
                ),
                _ => false,
            }
    }

    /// Whether the bracket `open` (`(`) holds the parameters of a declared function:
    /// `fn f(` or `fn f[A](`.
    fn fn_params(&self, open: usize) -> bool {
        use SyntaxKind as K;
        let name = match self.kind(open.wrapping_sub(1)) {
            Some(K::R_BRACK) => self.opener[open - 1].map_or(usize::MAX, |o| o.wrapping_sub(1)),
            _ => open.wrapping_sub(1),
        };
        self.kind(name) == Some(K::LOWER_NAME) && self.kind(name.wrapping_sub(1)) == Some(K::FN_KW)
    }

    /// Whether the bracket `open` (`(`) holds `name: type` pairs of a declaration: the
    /// parameters of a function, or the fields of a type, an error, a handler or a variant.
    /// `enclosing` is the bracket around `open`.
    fn declares_fields(&self, open: usize, enclosing: Option<usize>) -> bool {
        use SyntaxKind as K;
        if self.fn_params(open) || self.variant(open.wrapping_sub(1), enclosing) {
            return true;
        }
        let name = match self.kind(open.wrapping_sub(1)) {
            Some(K::R_BRACK) => self.opener[open - 1].map_or(usize::MAX, |o| o.wrapping_sub(1)),
            _ => open.wrapping_sub(1),
        };
        self.kind(name) == Some(K::TYPE_NAME)
            && matches!(
                self.kind(name.wrapping_sub(1)),
                Some(K::TYPE_KW | K::ERROR_KW | K::HANDLER_KW)
            )
    }

    /// Whether `name` is the name of a variant in the body of an enum, the bracket `enclosing`.
    fn variant(&self, name: usize, enclosing: Option<usize>) -> bool {
        use SyntaxKind as K;
        let Some(body) = enclosing else {
            return false;
        };
        if self.kind(name) != Some(K::TYPE_NAME)
            || !(name - 1 == body || self.kinds[name - 1] == K::COMMA || self.line_start[name])
            || self.kinds[body] != K::L_BRACE
        {
            return false;
        }
        let head = match self.kind(body.wrapping_sub(1)) {
            Some(K::R_BRACK) => self.opener[body - 1].map_or(usize::MAX, |o| o.wrapping_sub(1)),
            _ => body.wrapping_sub(1),
        };
        self.kind(head) == Some(K::TYPE_NAME) && self.kind(head.wrapping_sub(1)) == Some(K::ENUM_KW)
    }
}

fn module_of(analysis: &Analysis, file: FileId) -> Option<ModuleId> {
    analysis
        .files
        .iter()
        .find(|(_, f)| **f == file)
        .map(|(m, _)| m)
}

/// The file's imports: module names and the names listed in braces.
fn imports(path: &std::path::Path, text: &str) -> Vec<(ModuleName, Vec<String>)> {
    emela_syntax::parse_file(path, text)
        .tree()
        .imports()
        .filter_map(|import| {
            let path = import.path()?;
            let name = ModuleName::new(path.segments().map(|t| t.text().to_owned()));
            if name.segments().is_empty() || path.syntax().text_range().is_empty() {
                return None;
            }
            Some((name, import.names().map(|t| t.text().to_owned()).collect()))
        })
        .collect()
}

/// Locals visible from the position, innermost (bound later) first. Only the innermost of each
/// name.
pub(super) fn visible_locals(
    hir: &Program,
    module: ModuleId,
    text: &str,
    offset: TextSize,
) -> Vec<LocalId> {
    let mut visible: Vec<LocalId> = Vec::new();
    let mut add = |locals: Vec<LocalId>, range: TextRange| {
        if range.contains_inclusive(offset) {
            visible.extend(locals.into_iter().filter(|&local| {
                let data = &hir.locals[local];
                // A parameter in place of a pattern has no name in scope; the names of the
                // pattern come from the binding at the head of the body. What a `for` makes has
                // none either: the loop is named with the reserved word. Nor does the capability
                // that an effect alias written as an argument stands for.
                data.span.module == module
                    && !matches!(
                        data.kind,
                        LocalKind::PatParam | LocalKind::ForSource | LocalKind::AliasArgument
                    )
                    && data.name != "for"
            }));
        }
    };
    let span_of = |expr: ExprId| hir.exprs[expr].span.range;
    let of_params = |params: &[Param]| params.iter().map(|p| p.local).collect::<Vec<_>>();
    for (_, item) in hir.items.iter() {
        match item {
            Item::Fn(f) | Item::TraitFn(f) => {
                if let Some(body) = f.body {
                    add(of_params(&f.sig.params), span_of(body));
                }
            }
            Item::Handler(h) => {
                for op in &h.ops {
                    if let Some(body) = op.body {
                        let mut locals = vec![op.self_local];
                        locals.extend(of_params(&op.params));
                        add(locals, span_of(body));
                    }
                }
                if let Some(body) = h.init {
                    add(of_params(&h.init_params), span_of(body));
                }
                if let Some((local, body)) = h.release {
                    add(vec![local], span_of(body));
                }
            }
            Item::Impl(i) => {
                for f in &i.fns {
                    if let Some(body) = f.body {
                        add(of_params(&f.params), span_of(body));
                    }
                }
            }
            Item::Layer(l) if !l.params.is_empty() => {
                let params = of_params(&l.params);
                for m in &l.members {
                    if let Some(args) = &m.args {
                        add(params.clone(), args.span.range);
                    }
                    add(params.clone(), m.span.range);
                }
            }
            _ => {}
        }
    }
    for (expr, Expr { kind, span }) in hir.exprs.iter() {
        if span.module != module {
            continue;
        }
        // The names of the pattern of an ensure statement: in the guard, and from after the
        // instead block to the end of the block it is in, where the rest is written (`[fn.ensure]`).
        if let ExprKind::Match { arms, .. } = kind
            && let [arm, instead] = &arms[..]
            && hir.instead_pats.get(instead.pat).is_some()
        {
            let instead = hir.pats[instead.pat].span.range;
            if let Some(guard) = arm.guard {
                let range = TextRange::new(span_of(guard).start(), instead.start());
                add(pat_locals(hir, arm.pat), range);
            }
            let rest = TextRange::new(instead.end(), span_of(arm.body).end());
            add(pat_locals(hir, arm.pat), rest);
            continue;
        }
        match kind {
            ExprKind::Block(block) => {
                for stmt in &block.stmts {
                    if let Stmt::Let { pat, value, .. } = stmt {
                        // From after the right-hand side to the end of the block (spec 6.3). The
                        // pattern of a parameter or of a `for` is bound to a hidden local, before
                        // the block that is written.
                        let end = span_of(*value).end();
                        let start = if is_hidden(hir, *value) {
                            end
                        } else {
                            written_end(text, end)
                        };
                        if start < offset {
                            add(pat_locals(hir, *pat), span.range);
                        }
                    }
                    // A local fn's name from its declaration to the end of the block, its own
                    // body included; its parameters in its body (`[fn.local]`).
                    // A loop expression's name only in its body (`[fn.loop]`).
                    if let Stmt::LocalFn(f) = stmt {
                        let start = hir.locals[f.local].span.range.start();
                        if hir.locals[f.local].kind == LocalKind::Loop {
                            add(vec![f.local], span_of(f.body));
                        } else if start <= span.range.end() {
                            add(vec![f.local], TextRange::new(start, span.range.end()));
                        }
                        add(of_params(&f.sig.params), span_of(f.body));
                    }
                }
            }
            ExprKind::With { handlers, body } => {
                let names = handlers.iter().filter_map(|item| item.bind).collect();
                // Those of a `scoped with` from after the statement, where its body is written.
                let body = span_of(*body);
                let start = (hir.scoped_withs.get(expr)).map_or(body.start(), |stmt| stmt.end());
                add(names, TextRange::new(start, body.end()));
            }
            ExprKind::Lambda { params, body } => {
                let mut names = of_params(params);
                // `|p| body` binds the names of the pattern p at the head of its body.
                if let ExprKind::Block(block) = &hir.exprs[*body].kind {
                    for stmt in &block.stmts {
                        if let Stmt::Let { pat, value, .. } = stmt
                            && is_hidden(hir, *value)
                        {
                            names.extend(pat_locals(hir, *pat));
                        }
                    }
                }
                let body = span_of(*body);
                // The range of a missing body is that of the function.
                let is_missing = body.start() == span.range.start();
                let start = if is_missing { body.end() } else { body.start() };
                add(names, TextRange::new(start, written_end(text, body.end())));
            }
            ExprKind::Match { arms, .. } | ExprKind::Escape { arms, .. } => {
                for arm in arms {
                    let start = hir.pats[arm.pat].span.range.start();
                    let end = written_end(text, span_of(arm.body).end());
                    add(pat_locals(hir, arm.pat), TextRange::new(start, end));
                }
            }
            _ => {}
        }
    }
    for (alias, &scope) in hir.alias_scopes.iter() {
        if hir.locals[alias].span.module == module && written_end(text, scope.start()) < offset {
            add(vec![alias], scope);
        }
    }
    // Innermost (bound later) first.
    visible.sort_by_key(|&l| std::cmp::Reverse(hir.locals[l].span.range.start()));
    let mut seen = std::collections::HashSet::new();
    visible.retain(|&l| seen.insert(hir.locals[l].name.clone()));
    visible
}

/// Whether `value` is a hidden local: the parameter that a pattern in place of a name stands for, or
/// a value that a `for` takes from its generator.
fn is_hidden(hir: &Program, value: ExprId) -> bool {
    matches!(hir.exprs[value].kind, ExprKind::Path(Res::Local(local))
        if matches!(hir.locals[local].kind, LocalKind::PatParam | LocalKind::ForSource))
}

/// Where the place to write an expression ends, for one whose range ends at `end`: the end of the
/// line. One that is not written yet (`|x| `, `P -> `, `x = `) or not finished (`x + `) goes on to
/// the next token, which is on a line of its own unless it closes what the expression is in.
fn written_end(text: &str, end: TextSize) -> TextSize {
    let (written, rest) = text.split_at(usize::from(end));
    let next = rest.trim_start();
    let blank = &rest[..rest.len() - next.len()];
    let is_finished =
        written.ends_with(|c| is_name_char(c) || matches!(c, ')' | ']' | '}' | '"' | '!' | '?'));
    let line_break = if is_finished {
        blank.find('\n')
    } else if next.is_empty() || next.starts_with([')', ']', '}']) {
        None
    } else {
        blank.rfind('\n')
    };
    end + TextSize::of(&blank[..line_break.unwrap_or(blank.len())])
}

fn pat_locals(hir: &Program, pat: PatId) -> Vec<LocalId> {
    let mut locals = Vec::new();
    let mut stack = vec![pat];
    while let Some(pat) = stack.pop() {
        match &hir.pats[pat].kind {
            PatKind::Bind(local) => locals.push(*local),
            PatKind::Ctor {
                args: Some(args), ..
            } => stack.extend(args.iter().map(|a| a.pat)),
            PatKind::Tuple(pats) => stack.extend(pats.iter().copied()),
            PatKind::List { elems, rest } => {
                stack.extend(elems.iter().copied());
                if let Some(binding) = rest.and_then(|r| r.binding) {
                    locals.push(binding);
                }
            }
            _ => {}
        }
    }
    locals
}
