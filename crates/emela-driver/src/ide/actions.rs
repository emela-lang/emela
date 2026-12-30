//! Code actions (LSP `textDocument/codeAction`).
//!
//! Inserts inferred annotations (spec 4.5), generates impl stubs, and offers quick fixes. The
//! automatic quick fixes are also what `emela lint --fix` applies ([`fix_all`]), so an editor and
//! the command give the same edits.

mod cleanup;
mod edit;
mod handlers;
mod impls;
mod quickfix;

use emela_resolve::hir::{DefId, DefKind, DefModule, Item, Program};
use emela_resolve::{ModuleId, ModuleName};
use emela_syntax::ast::{self, AstNode};
use emela_syntax::{SyntaxKind, SyntaxNode};
use emela_types::{Row, RowElem, Ty};
use line_index::{TextRange, TextSize};

use self::edit::{Edit, Fix};
use crate::check::analysis::Analysis;
use crate::check::program::TypedProgram;
use crate::source::FileId;

/// `edits` are replacements within the same file (an insertion has an empty range).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeAction {
    pub title: String,
    pub kind: CodeActionKind,
    /// Snapshot diagnostics addressed by this action; empty for refactorings.
    pub diagnostics: Vec<crate::Diagnostic>,
    pub edits: Vec<(TextRange, String)>,
    /// Whether `emela lint --fix` and `source.fixAll.emela` apply it without asking. Only a quick
    /// fix can be automatic; the others are manual.
    pub automatic: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeActionKind {
    QuickFix,
    RefactorRewrite,
    /// `source.fixAll.emela`: one round of the automatic quick fixes of a file.
    FixAll,
}

pub(crate) use impls::incomplete_impl_diagnostics;

pub(crate) fn code_actions(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    range: TextRange,
) -> Vec<CodeAction> {
    let Some(module) = analysis
        .files
        .iter()
        .find(|(_, f)| **f == file)
        .map(|(m, _)| m)
    else {
        return Vec::new();
    };
    let text = analysis.sources[file].text();
    let parse = emela_syntax::parse_file(analysis.sources[file].path(), text);
    let mut actions = Vec::new();
    for item in parse.tree().items() {
        let ast::Item::Fn(f) = item else { continue };
        // Only when the range touches the header (from `fn` up to the body's `{`).
        let Some(body) = f.body() else { continue };
        let header = TextRange::new(
            f.syntax().text_range().start(),
            body.syntax().text_range().start(),
        );
        if header.intersect(range).is_none() && !header.contains_inclusive(range.start()) {
            continue;
        }
        if let Some((title, edits)) = insert_annotations(program, analysis, module, &f) {
            actions.push(CodeAction {
                title,
                kind: CodeActionKind::RefactorRewrite,
                diagnostics: Vec::new(),
                edits,
                automatic: false,
            });
        }
    }
    actions.extend(quickfix::quickfixes(
        program,
        analysis,
        module,
        file,
        Some(range),
    ));
    actions
}

/// One round of the automatic quick fixes of a file as one edit (`[lsp.code-action]`,
/// `[cmd.lint]`). `None` when there is none.
///
/// The edits are in the order of their positions and do not overlap.
pub(crate) fn fix_all(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
) -> Option<CodeAction> {
    let (module, _) = analysis.files.iter().find(|(_, f)| **f == file)?;
    let fixes = quickfix::quickfixes(program, analysis, module, file, None)
        .into_iter()
        .filter(|fix| fix.automatic)
        .map(|fix| fix.edits)
        .collect();
    let edits = select(fixes);
    (!edits.is_empty()).then(|| CodeAction {
        title: "Apply all automatic fixes".to_owned(),
        kind: CodeActionKind::FixAll,
        diagnostics: Vec::new(),
        edits,
        automatic: false,
    })
}

/// The edits of the fixes that one round applies (`[cmd.lint]`). `fixes` are in the order in which
/// their diagnostics are reported.
///
/// A fix is applied as a whole or not at all. Fixes are taken by where their first edit starts,
/// and one that overlaps a fix already taken is left out. What must not overlap are the edits, not
/// what lies between the edits of one fix: a rename has edits all over the file.
fn select(mut fixes: Vec<Vec<Edit>>) -> Vec<Edit> {
    // A stable sort: of two that start at the same position, the one reported first goes first.
    fixes.sort_by_key(|edits| edits.iter().map(|(range, _)| range.start()).min());
    let mut taken: Vec<Edit> = Vec::new();
    for edits in fixes {
        let waits = edits
            .iter()
            .any(|(a, _)| taken.iter().any(|(b, _)| overlap(*a, *b)));
        if !waits {
            taken.extend(edits);
        }
    }
    taken.sort_by_key(|(range, _)| (range.start(), range.end()));
    taken
}

/// Two edits that start at the same position overlap even when one of them is an insertion: which
/// text comes first would depend on the order they are applied in. An insertion right after a
/// replaced range does not overlap it.
fn overlap(a: TextRange, b: TextRange) -> bool {
    a.start() == b.start() || (a.start() < b.end() && b.start() < a.end())
}

/// `text` with `edits`, which are in the order of their positions and do not overlap.
pub(crate) fn apply_edits(text: &str, edits: &[Edit]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (range, inserted) in edits {
        out.push_str(&text[at..usize::from(range.start())]);
        out.push_str(inserted);
        at = usize::from(range.end());
    }
    out.push_str(&text[at..]);
    out
}

/// Inserts inferred results for omitted annotations (spec 4.5).
///
/// - If the return type is omitted, adds `-> T`, plus `fails E` if the inferred E is not empty.
///   Writing the return type fixes E to the written fails clause (spec 7.4), so both are added
///   together.
/// - If the `uses` clause is omitted, adds `uses { R }` if the inferred R is not empty (R is inferred
///   separately from E).
/// - Hidden sets of parameter function types cannot be written; they are implicitly added to the
///   written clauses (spec 9.2), so they are removed from E and R. If a hidden set appears in the
///   return type, the return type is not added.
/// - A clause mentioning a definition not writable unqualified in this file (a type or error of
///   another module not listed in an import) is not added.
fn insert_annotations(
    program: &TypedProgram,
    analysis: &Analysis,
    module: ModuleId,
    f: &ast::FnDecl,
) -> Option<Fix> {
    let hir = &program.hir;
    let name = f.name()?;
    let def = hir.defs.iter().find_map(|(def, data)| {
        (data.kind == DefKind::Fn
            && data
                .span
                .is_some_and(|s| s.module == module && s.range == name.text_range()))
        .then_some(def)
    })?;
    let Some(Item::Fn(item)) = hir.item(def) else {
        return None;
    };
    let sig = program.types.sigs.get(def)?;
    let Ty::Fn(fn_ty) = &sig.scheme.ty else {
        return None;
    };
    let declared = item.sig.type_params.len() as u32;
    let params = &sig.scheme.params;
    let cons = &program.types.ty_table.cons;
    let names = Names::new(program, analysis, module);

    let mut head = String::new();
    let mut parts = Vec::new();
    if item.sig.ret.is_none()
        && !mentions_hidden(&fn_ty.ret, declared)
        && names.writable_ty(&fn_ty.ret)
    {
        let fails = visible(&fn_ty.fails, declared);
        if names.writable_row(&fails) {
            head.push_str(&format!(" -> {}", fn_ty.ret.display_with(cons, params)));
            parts.push(format!("-> {}", fn_ty.ret.display_with(cons, params)));
            if !fails.is_empty() {
                let text = format!("fails {}", fails.display_with(cons, params));
                head.push_str(&format!(" {text}"));
                parts.push(text);
            }
        }
    }
    let mut uses_text = None;
    if item.sig.uses.is_none() {
        let uses = visible(&fn_ty.uses, declared);
        if !uses.is_empty() && names.writable_row(&uses) {
            let text = format!("uses {}", uses.display_uses(cons, params));
            parts.push(text.clone());
            uses_text = Some(text);
        }
    }
    if parts.is_empty() {
        return None;
    }
    // Where to insert: the return type and fails go after the parameter list; uses goes after the
    // fails clause or return type.
    let node = f.syntax();
    let end_of = |kind: SyntaxKind| {
        node.children()
            .find(|n| n.kind() == kind)
            .map(|n| n.text_range().end())
    };
    let after_params = end_of(SyntaxKind::PARAM_LIST)?;
    let mut edits: Vec<(TextSize, String)> = Vec::new();
    if !head.is_empty() {
        edits.push((after_params, head));
    }
    if let Some(text) = uses_text {
        let (range, _) = clause_edit(node, SyntaxKind::USES_CLAUSE, &text)?;
        let at = range.start();
        match edits.iter_mut().find(|(p, _)| *p == at) {
            Some((_, head)) => head.push_str(&format!(" {text}")),
            None => edits.push((at, format!(" {text}"))),
        }
    }
    Some((
        format!("Add inferred `{}`", parts.join(" ")),
        edits
            .into_iter()
            .map(|(at, text)| (TextRange::empty(at), text))
            .collect(),
    ))
}

/// The quick fix of W3003 (`[lsp.code-action]`): the insertion of [`insert_annotations`] for the
/// fn whose name is at `range`, or that of the fails clause of the `dyn handler` there.
fn omitted_annotations(
    program: &TypedProgram,
    analysis: &Analysis,
    module: ModuleId,
    range: TextRange,
    tree: &ast::SourceFile,
) -> Option<Fix> {
    tree.items().find_map(|item| match item {
        ast::Item::Fn(f) if f.name().is_some_and(|n| n.text_range() == range) => {
            insert_annotations(program, analysis, module, &f)
        }
        ast::Item::Handler(h) if h.name().is_some_and(|n| n.text_range() == range) => {
            omitted_handler_fails(program, analysis, module, &h)
        }
        _ => None,
    })
}

/// `pub dyn handler H() -> E {` -> `pub dyn handler H() -> E fails Err {`. Not offered when an
/// error cannot be written in this file.
fn omitted_handler_fails(
    program: &TypedProgram,
    analysis: &Analysis,
    module: ModuleId,
    h: &ast::HandlerDecl,
) -> Option<Fix> {
    let def = crate::ide::documentation::def_at(program, module, h.name()?.text_range())?;
    let fails = crate::check::lints::omitted_fails(program, def)?;
    if !Names::new(program, analysis, module).writable_row(program.types.handler_fails.get(def)?) {
        return None;
    }
    let body = h.dyn_body()?.syntax().clone();
    let before = std::iter::successors(body.prev_sibling_or_token(), |e| e.prev_sibling_or_token())
        .find(|e| !e.kind().is_trivia() && e.kind() != SyntaxKind::NEWLINE)?;
    let at = TextRange::empty(before.text_range().end());
    Some((
        format!("Add inferred `{fails}`"),
        vec![(at, format!(" {fails}"))],
    ))
}

/// Replace a written clause of `f` (a FN_DECL, LOCAL_FN or LOOP_EXPR), or insert it in header order
/// after the preceding annotation.
fn clause_edit(f: &SyntaxNode, kind: SyntaxKind, text: &str) -> Option<(TextRange, String)> {
    if let Some(node) = f.children().find(|n| n.kind() == kind) {
        return Some((node.text_range(), text.to_owned()));
    }
    let after = f
        .children()
        .filter(|n| {
            matches!(
                n.kind(),
                SyntaxKind::PARAM_LIST | SyntaxKind::LOOP_PARAM_LIST | SyntaxKind::RET_TYPE
            ) || (kind == SyntaxKind::USES_CLAUSE && n.kind() == SyntaxKind::FAILS_CLAUSE)
        })
        .last()?;
    Some((
        TextRange::empty(after.text_range().end()),
        format!(" {text}"),
    ))
}

/// The set without hidden set type parameters (`Bound`s after the declared type parameters).
pub(crate) fn visible(row: &Row, declared: u32) -> Row {
    Row::from_elems(
        row.elems()
            .iter()
            .filter(|e| !matches!(e, RowElem::Bound(i) if *i >= declared))
            .cloned(),
    )
}

/// Whether a hidden set type parameter appears in the type.
fn mentions_hidden(ty: &Ty, declared: u32) -> bool {
    let row = |row: &Row| {
        row.elems().iter().any(|e| match e {
            RowElem::Bound(i) => *i >= declared,
            RowElem::Of(ty) => mentions_hidden(ty, declared),
            _ => false,
        })
    };
    match ty {
        Ty::Bound(i) => *i >= declared,
        Ty::Fn(f) => {
            f.params.iter().any(|p| mentions_hidden(p, declared))
                || mentions_hidden(&f.ret, declared)
                || row(&f.fails)
                || row(&f.uses)
        }
        Ty::Tuple(tys) | Ty::Named(_, tys) => tys.iter().any(|t| mentions_hidden(t, declared)),
        Ty::List(t) => mentions_hidden(t, declared),
        Ty::Set(_, r) => row(r),
        _ => false,
    }
}

/// Definitions writable unqualified in this file.
struct Names<'a> {
    program: &'a TypedProgram,
    analysis: &'a Analysis,
    module: ModuleId,
    /// (module, name) pairs listed in `import A.{x}`.
    imported: Vec<(ModuleId, String)>,
}

impl<'a> Names<'a> {
    fn new(program: &'a TypedProgram, analysis: &'a Analysis, module: ModuleId) -> Self {
        let imported = analysis
            .files
            .get(module)
            .map(|&file| {
                let source = &analysis.sources[file];
                emela_syntax::parse_file(source.path(), source.text())
            })
            .unwrap_or_else(|| emela_syntax::parse(""))
            .tree()
            .imports()
            .filter_map(|import| {
                let path = import.path()?;
                let name = ModuleName::new(path.segments().map(|t| t.text().to_owned()));
                let target = analysis.modules.lookup(&name)?;
                Some(
                    import
                        .names()
                        .map(|t| (target, t.text().to_owned()))
                        .collect::<Vec<_>>(),
                )
            })
            .flatten()
            .collect();
        Names {
            program,
            analysis,
            module,
            imported,
        }
    }

    fn hir(&self) -> &Program {
        &self.program.hir
    }

    /// Definitions of this module, the Prelude, names listed in imports, and same-named types of
    /// single-segment core modules (`Map`). Not one whose name means another definition here: a
    /// name of this module or of an import shadows that of the Prelude (W2102).
    fn writable(&self, def: DefId) -> bool {
        let data = &self.hir().defs[def];
        let own = DefModule::Source(self.module);
        if data.module != own && data.parent.is_none() {
            let shadowed = self.hir().defs.iter().any(|(_, other)| {
                other.module == own && other.parent.is_none() && other.name == data.name
            }) || self.imported.iter().any(|(target, name)| {
                *name == data.name && data.module != DefModule::Source(*target)
            });
            if shadowed {
                return false;
            }
        }
        match &data.module {
            DefModule::Prelude | DefModule::Builtin(_) => true,
            DefModule::Source(m) if *m == self.module => true,
            DefModule::Source(m) => {
                let name = &self.analysis.modules[*m].name;
                let core = self.analysis.modules.is_core(*m);
                (core && name.last() == emela_resolve::PRELUDE)
                    || (core && name.segments().len() == 1 && *name.last() == data.name)
                    || self
                        .imported
                        .iter()
                        .any(|(target, n)| target == m && *n == data.name)
            }
        }
    }

    /// The name of `module` when `tree` can qualify a name with its last segment: a
    /// single-segment core module, or a module `tree` imports.
    fn qualifier(&self, module: ModuleId, tree: &ast::SourceFile) -> Option<&ModuleName> {
        let path = &self.analysis.modules[module].name;
        let available = (self.analysis.modules.is_core(module) && path.segments().len() == 1)
            || tree.imports().filter_map(|i| i.path()).any(|p| {
                let imported = ModuleName::new(p.segments().map(|t| t.text().to_owned()));
                self.analysis.modules.lookup_from(self.module, &imported) == Some(module)
            });
        available.then_some(path)
    }

    fn writable_ty(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Prim(_) | Ty::Never | Ty::Bound(_) => true,
            Ty::Var(_) | Ty::Cap(..) | Ty::Error => false,
            Ty::Fn(f) => {
                f.params.iter().all(|p| self.writable_ty(p))
                    && self.writable_ty(&f.ret)
                    && self.writable_row(&f.fails)
                    && self.writable_row(&f.uses)
            }
            // A tuple of one element comes only from source with a syntax error and cannot be
            // written (`[data.tuple]`).
            Ty::Tuple(tys) => tys.len() >= 2 && tys.iter().all(|t| self.writable_ty(t)),
            Ty::List(t) => self.writable_ty(t),
            Ty::Set(_, row) => self.writable_row(row),
            Ty::Named(con, args) => {
                self.writable(self.program.types.ty_table.def(*con))
                    && args.iter().all(|t| self.writable_ty(t))
            }
        }
    }

    fn writable_row(&self, row: &Row) -> bool {
        row.elems().iter().all(|e| match e {
            RowElem::Tag(tag) => {
                self.writable(tag.def) && tag.args.iter().all(|t| self.writable_ty(t))
            }
            RowElem::Bound(_) => true,
            RowElem::Of(ty) => self.writable_ty(ty),
            // A capability cannot be written in source (`[type.fn]`).
            RowElem::Var(_) | RowElem::Cap(_) => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(start: u32, end: u32, text: &str) -> Edit {
        (TextRange::new(start.into(), end.into()), text.to_owned())
    }

    /// `[cmd.lint]`: of two fixes that overlap, the one that starts first is applied.
    #[test]
    fn the_fix_that_starts_first_is_taken() {
        let fixes = vec![vec![edit(4, 8, "b")], vec![edit(2, 6, "a")]];
        assert_eq!(select(fixes), [edit(2, 6, "a")]);
        // The one that is left out does not hold back a fix that only overlaps it.
        let fixes = vec![
            vec![edit(0, 4, "a")],
            vec![edit(2, 8, "b")],
            vec![edit(6, 9, "c")],
        ];
        assert_eq!(select(fixes), [edit(0, 4, "a"), edit(6, 9, "c")]);
    }

    /// `[cmd.lint]`: of two that start at the same position, the one reported first is applied,
    /// insertions included.
    #[test]
    fn the_fix_reported_first_is_taken_at_the_same_position() {
        for other in [edit(3, 3, "b"), edit(3, 5, "b")] {
            assert_eq!(
                select(vec![vec![edit(3, 3, "a")], vec![other.clone()]]),
                [edit(3, 3, "a")]
            );
            assert_eq!(
                select(vec![vec![other.clone()], vec![edit(3, 3, "a")]]),
                [other]
            );
        }
    }

    /// A fix with two edits is applied whole or not at all, and a fix between them is applied.
    #[test]
    fn a_fix_is_not_split() {
        let two = vec![edit(0, 0, "a"), edit(8, 10, "a")];
        assert_eq!(
            select(vec![vec![edit(9, 12, "b")], two.clone()]),
            [edit(0, 0, "a"), edit(8, 10, "a")]
        );
        assert_eq!(
            select(vec![two, vec![edit(4, 5, "c")]]),
            [edit(0, 0, "a"), edit(4, 5, "c"), edit(8, 10, "a")]
        );
    }

    #[test]
    fn edits_that_touch_are_both_applied() {
        let edits = select(vec![vec![edit(4, 4, "()")], vec![edit(0, 4, "New")]]);
        assert_eq!(apply_edits("Name rest", &edits), "New() rest");
    }
}
