//! Diagnostic-linked edits. All locations refer to the current analysis snapshot.

use emela_resolve::ModuleId;
use emela_resolve::hir::{
    DefId, DefKind, DefModule, ExprId, ExprKind, Item, LocalFn, RefTarget, Res, Span, Stmt,
};
use emela_syntax::ast::{self, AstNode};
use emela_syntax::{DiagnosticCode, SyntaxKind, SyntaxNode, rewrite};
use emela_types::{DiagnosticKind, EffectContext, FnTy, Row, RowElem, Ty, TyParam};
use line_index::{TextRange, TextSize};
use std::cell::OnceCell;
use std::collections::HashMap;

use super::edit::{Edit, Fix, append, indent, newline};
use super::{CodeAction, CodeActionKind, Names, clause_edit, mentions_hidden};
use crate::check::analysis::Analysis;
use crate::check::program::TypedProgram;
use crate::diagnostic::code;
use crate::diagnostic::{Diagnostic, Location};
use crate::ide::hover::enclosing_def;
use crate::source::FileId;

/// The quick fixes of the diagnostics of `file` that touch `range`. Without a range, only those of
/// the diagnostics whose fix can be automatic, in the whole file.
pub(super) fn quickfixes(
    program: &TypedProgram,
    analysis: &Analysis,
    module: ModuleId,
    file: FileId,
    range: Option<TextRange>,
) -> Vec<CodeAction> {
    let text = analysis.sources[file].text();
    let tree = emela_syntax::parse_file(analysis.sources[file].path(), text).tree();
    let local_fns = OnceCell::new();
    let mut actions = Vec::new();
    for diagnostic in &analysis.diagnostics {
        let Some(Location::Span(span)) = diagnostic.location else {
            continue;
        };
        let asked = match range {
            Some(range) => touches(span.range, range),
            None => has_automatic_fix(diagnostic),
        };
        if span.file != file || !asked {
            continue;
        }
        let edits = match diagnostic.code {
            Some(code::NON_EXHAUSTIVE_MATCH) => {
                missing_arms(program, analysis, module, span.range, &tree, text)
            }
            Some(code::INCOMPLETE_IMPL) => {
                super::impls::insert_stubs(&program.hir, module, span.range, &tree, text)
            }
            Some(code::UNDECLARED_ERRORS | code::UNDECLARED_EFFECTS) => {
                extend_annotation(program, analysis, module, diagnostic, &tree, &local_fns)
            }
            Some(c) if c == DiagnosticCode::OldImplHead.as_str() => {
                old_impl_head(tree.syntax(), span.range)
            }
            Some(c) if c == DiagnosticCode::OldHandlerHead.as_str() => {
                old_handler_head(tree.syntax(), span.range)
            }
            Some(c) if c == DiagnosticCode::OldLambda.as_str() => {
                old_lambda(tree.syntax(), span.range)
            }
            Some(c) if c == DiagnosticCode::OldUseClause.as_str() => {
                old_uses_clause(tree.syntax(), span.range)
            }
            Some(c) if c == DiagnosticCode::GuardAfterIf.as_str() => {
                guard_after_if(tree.syntax(), span.range)
            }
            Some(code::OMITTED_ANNOTATIONS) => {
                super::omitted_annotations(program, analysis, module, span.range, &tree)
            }
            Some(code::EXTERNAL_USES_NOTHING) => uses_nothing_external(tree.syntax(), span.range),
            Some(code::RENAMED_IN_STD) => renamed_in_std(analysis, tree.syntax(), diagnostic, file),
            Some(code::USE_EXPRESSION) => use_expression(tree.syntax(), diagnostic, span.range),
            Some(code::SUSPEND_IMPL) => super::handlers::suspend_impl(
                tree.syntax(),
                span.range,
                diagnostic.message.contains("take `resume`"),
            ),
            Some(code::HANDLER_NAME_AS_VALUE) => handler_name_to_self(tree.syntax(), span.range),
            Some(code::ITEM_WITHOUT_PARENS) => item_parens(tree.syntax(), span.range),
            Some(code::UNUSED_TYPE_PARAM) => {
                unused_type_param(program, module, span.range, tree.syntax())
            }
            Some(code::MISSING_HANDLER_OPS) => super::handlers::missing_operations(
                program,
                module,
                span.range,
                tree.syntax(),
                text,
            ),
            Some(code::MISSING_INIT) => {
                super::handlers::missing_init(&program.hir, module, span.range, tree.syntax(), text)
            }
            Some(code::UNREACHABLE_MATCH_ARM) => {
                super::cleanup::unreachable_arm(tree.syntax(), span.range, text)
            }
            Some(code::UNUSED_DERIVE) => {
                super::cleanup::unused_derive(tree.syntax(), span.range, text)
            }
            _ => None,
        };
        if let Some((title, edits)) = edits {
            actions.push(fix(title, diagnostic, edits));
        }
        if diagnostic.code == Some(code::USE_EXPRESSION)
            && let Some((title, edits)) =
                bind_use_expression(program, module, tree.syntax(), diagnostic, span.range, text)
        {
            actions.push(fix(title, diagnostic, edits));
        }
        if diagnostic.code == Some(code::MISSING_PATTERN_FIELDS) {
            actions.extend(
                super::cleanup::missing_pattern_fields(program, module, span.range, tree.syntax())
                    .into_iter()
                    .map(|(title, edits)| fix(title, diagnostic, edits)),
            );
        }
        if diagnostic.code == Some(code::UNDEFINED_NAME) {
            actions.extend(imports(
                program, analysis, module, diagnostic, span.range, &tree,
            ));
        }
        if matches!(
            diagnostic.code,
            Some(code::UNDEFINED_NAME | code::UNDEFINED_MEMBER)
        ) && !in_markup_text(tree.syntax(), span.range)
            && let Some(name) = nearby_name(program, analysis, file, span.range, tree.syntax())
        {
            // The name of a punned argument is also its label. A label that the callee has stays;
            // for one that it does not have (E3103), the name is what is misspelled.
            let label = !analysis
                .diagnostics
                .iter()
                .any(|d| d.code == Some(code::UNKNOWN_LABEL) && d.location == diagnostic.location);
            let end = TextRange::empty(span.range.end());
            let (new, edits) = if !label {
                (name.clone(), vec![(span.range, name)])
            } else if let Some(colon) = punned_colon(tree.syntax(), span.range) {
                (
                    format!("{}: {name}", &text[span.range]),
                    vec![(TextRange::empty(colon.end()), format!(" {name}"))],
                )
            } else if is_punned_attribute(tree.syntax(), span.range) {
                (
                    format!("{}={{{name}}}", &text[span.range]),
                    vec![(end, format!("={{{name}}}"))],
                )
            } else {
                let close = closing_tag_name(tree.syntax(), span.range);
                let ranges = std::iter::once(span.range).chain(close);
                let edits = ranges.map(|range| (range, name.clone())).collect();
                (name, edits)
            };
            actions.push(fix(format!("Replace with `{new}`"), diagnostic, edits));
        }
    }
    actions
}

/// Whether the quick fix of a diagnostic is automatic (`[lsp.code-action]`): there is one way to
/// fix it, the edit keeps the meaning of the program, and the edit does not hide a sign of a
/// mistake.
fn has_automatic_fix(diagnostic: &Diagnostic) -> bool {
    const FORMS: [DiagnosticCode; 5] = [
        DiagnosticCode::OldImplHead,
        DiagnosticCode::OldHandlerHead,
        DiagnosticCode::OldUseClause,
        DiagnosticCode::OldLambda,
        DiagnosticCode::GuardAfterIf,
    ];
    diagnostic.code.is_some_and(|c| {
        FORMS.iter().any(|form| form.as_str() == c)
            || matches!(
                c,
                code::OMITTED_ANNOTATIONS
                    | code::RENAMED_IN_STD
                    | code::HANDLER_NAME_AS_VALUE
                    | code::ITEM_WITHOUT_PARENS
                    | code::USE_EXPRESSION
                    | code::EXTERNAL_USES_NOTHING
            )
    })
}

fn fix(title: String, diagnostic: &Diagnostic, edits: Vec<Edit>) -> CodeAction {
    // Of the fixes of E4410, only the one that writes an effect alias is automatic. The title tells
    // it apart from the one that encloses statements in a `with`, which is manual.
    let alias = diagnostic.code != Some(code::USE_EXPRESSION) || title.starts_with("Rewrite as `");
    CodeAction {
        automatic: alias && has_automatic_fix(diagnostic),
        title,
        kind: CodeActionKind::QuickFix,
        diagnostics: vec![diagnostic.clone()],
        edits,
    }
}

/// `impl Show for User` -> `impl User: Show` (E1402, spec 10.2).
fn old_impl_head(root: &SyntaxNode, range: TextRange) -> Option<Fix> {
    let (range, head) = root
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::IMPL_DECL)
        .find_map(|n| rewrite::old_impl_head(&n).filter(|(r, _)| *r == range))?;
    Some((format!("Rewrite as `{head}`"), vec![(range, head)]))
}

/// `handler H implements E` -> `handler H: E` (E1403, spec 8.4).
fn old_handler_head(root: &SyntaxNode, range: TextRange) -> Option<Fix> {
    let (_, edit, head) = root
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::HANDLER_DECL)
        .find_map(|n| rewrite::old_handler_head(&n).filter(|(t, _, _)| t.text_range() == range))?;
    Some((format!("Rewrite as `{head}`"), vec![(edit, ":".to_owned())]))
}

/// `fn(x) { x + 1 }` -> `|x| x + 1` (E1405, `[fn.decl]`). The diagnostic covers `fn` and the
/// parameter list; the edit replaces the whole function.
fn old_lambda(root: &SyntaxNode, range: TextRange) -> Option<Fix> {
    let (edit, text, head) = root
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::LAMBDA_EXPR && n.text_range().start() == range.start())
        .find_map(|n| rewrite::old_lambda(&n))?;
    Some((format!("Rewrite as `{head} ...`"), vec![(edit, text)]))
}

/// `use Db` -> `uses { Db }` (E1404, `[lsp.code-action]`). The diagnostic points at `use`; the
/// whole clause is replaced with its canonical form.
fn old_uses_clause(root: &SyntaxNode, range: TextRange) -> Option<Fix> {
    let (clause, uses) = root
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::USES_CLAUSE)
        .find_map(|n| {
            rewrite::old_uses_clause(&n)
                .filter(|(t, _)| t.text_range() == range)
                .map(|(_, uses)| (n, uses))
        })?;
    Some((
        format!("Rewrite as `{uses}`"),
        vec![(clause.text_range(), uses)],
    ))
}

/// `fn f() uses {}` -> `pure fn f()` on an external function (W5001, `[lsp.code-action]`). The
/// diagnostic points at the clause, which is removed with the space before it.
fn uses_nothing_external(root: &SyntaxNode, range: TextRange) -> Option<Fix> {
    let (f, clause) = root.descendants().find_map(|n| {
        rewrite::uses_nothing_external(&n)
            .map(|c| (n, c))
            .filter(|(_, c)| c.text_range() == range)
    })?;
    let keyword = f
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == SyntaxKind::FN_KW)?;
    // The space and the newline right before the clause go with it; a comment there stays.
    let start = std::iter::successors(clause.prev_sibling_or_token(), |e| {
        e.prev_sibling_or_token()
    })
    .take_while(|e| matches!(e.kind(), SyntaxKind::WHITESPACE | SyntaxKind::NEWLINE_CONT))
    .last()
    .map_or(range.start(), |e| e.text_range().start());
    Some((
        "Write `pure fn`".to_owned(),
        vec![
            (
                TextRange::empty(keyword.text_range().start()),
                "pure ".to_owned(),
            ),
            (TextRange::new(start, range.end()), String::new()),
        ],
    ))
}

/// `Some(x) if x > 0` -> `Some(x) where x > 0` (E1406, `[lsp.code-action]`). The diagnostic
/// points at `if`, which is replaced.
fn guard_after_if(root: &SyntaxNode, range: TextRange) -> Option<Fix> {
    let keyword = root
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::MATCH_GUARD && n.text_range().contains_range(range))
        .find_map(|n| rewrite::guard_after_if(&n).filter(|t| t.text_range() == range))?;
    Some((
        "Replace `if` with `where`".to_owned(),
        vec![(keyword.text_range(), "where".to_owned())],
    ))
}

/// A type parameter that does not appear in the type of its fn (W3002, `[lsp.code-action]`) is
/// removed with its bound and the `,` next to it, and the brackets with it when it is the only
/// one. Not offered when it is named in the body of the fn: removing it would make that annotation
/// E2101.
fn unused_type_param(
    program: &TypedProgram,
    module: ModuleId,
    range: TextRange,
    root: &SyntaxNode,
) -> Option<Fix> {
    let hir = &program.hir;
    let span = Span { module, range };
    let (param, data) = hir
        .defs
        .iter()
        .find(|(_, d)| d.kind == DefKind::TypeParam && d.span == Some(span))?;
    let body = hir.defs.iter().find_map(|(def, _)| match hir.item(def) {
        Some(Item::Fn(item) | Item::TraitFn(item))
            if item.sig.type_params.iter().any(|tp| tp.def == param) =>
        {
            Some(item.body)
        }
        _ => None,
    })?;
    if let Some(body) = body {
        let body = hir.exprs[body].span;
        let named_in_body = hir.refs.iter().any(|r| {
            r.target == RefTarget::Def(param)
                && r.span.module == body.module
                && body.range.contains_range(r.span.range)
        });
        if named_in_body {
            return None;
        }
    }
    let node = root
        .descendants()
        .find(|n| n.kind() == SyntaxKind::TYPE_PARAM && n.text_range().start() == range.start())?;
    let list = node
        .parent()
        .filter(|n| n.kind() == SyntaxKind::TYPE_PARAM_LIST)?;
    let params: Vec<SyntaxNode> = list
        .children()
        .filter(|n| n.kind() == SyntaxKind::TYPE_PARAM)
        .collect();
    let at = params.iter().position(|n| *n == node)?;
    let removed = if params.len() == 1 {
        list.text_range()
    } else if let Some(next) = params.get(at + 1) {
        TextRange::new(node.text_range().start(), next.text_range().start())
    } else {
        TextRange::new(params[at - 1].text_range().end(), node.text_range().end())
    };
    Some((
        format!("Remove type parameter `{}`", data.name),
        vec![(removed, String::new())],
    ))
}

/// A name of the bundled std by its old name (E2115), rewritten to the
/// new one everywhere in the file: an import and the uses of what it imports change together. A
/// name that an import would then list twice (`{Group, TaskGroup}`) is taken out of it. Deferred
/// has no such edit, since a Queue has other operations.
fn renamed_in_std(
    analysis: &Analysis,
    root: &SyntaxNode,
    diagnostic: &Diagnostic,
    file: FileId,
) -> Option<Fix> {
    let new = new_name(diagnostic)?;
    let mut ranges: Vec<TextRange> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.code == Some(code::RENAMED_IN_STD) && new_name(d) == Some(new))
        .filter_map(|d| match d.location {
            Some(Location::Span(span)) if span.file == file => Some(span.range),
            _ => None,
        })
        .collect();
    ranges.sort_by_key(|r| r.start());
    ranges.dedup();
    // For each range: the import it stands in (if any) and whether it is repeated there.
    // The import already lists the new name, or another old name becomes it first.
    let mut imports: Vec<Option<TextRange>> = Vec::with_capacity(ranges.len());
    let mut repeated: Vec<bool> = Vec::with_capacity(ranges.len());
    for &range in &ranges {
        let token = root.token_at_offset(range.start()).right_biased()?;
        let import = token
            .parent_ancestors()
            .find(|n| n.kind() == SyntaxKind::IMPORT);
        imports.push(import.as_ref().map(|n| n.text_range()));
        repeated.push(import.is_some_and(|import| {
            import
                .descendants_with_tokens()
                .filter_map(|e| e.into_token())
                .any(|t| {
                    t.text() == new
                        || t.text_range().start() < range.start()
                            && ranges.contains(&t.text_range())
                })
        }));
    }
    // Between the name at `from` and the next one, only commas and whitespace may stand.
    let adjacent = |from: TextRange, to: TextRange| {
        let Some(mut token) = root
            .token_at_offset(from.start())
            .right_biased()
            .and_then(|t| t.next_token())
        else {
            return false;
        };
        loop {
            if token.text_range() == to {
                return true;
            }
            if !matches!(token.kind(), SyntaxKind::COMMA | SyntaxKind::WHITESPACE) {
                return false;
            }
            let Some(next) = token.next_token() else {
                return false;
            };
            token = next;
        }
    };
    let is_name = |kind: SyntaxKind| {
        matches!(
            kind,
            SyntaxKind::LOWER_NAME | SyntaxKind::TYPE_NAME | SyntaxKind::UPPER_NAME
        )
    };
    let mut edits: Vec<Edit> = Vec::new();
    let mut at = 0;
    while at < ranges.len() {
        let range = ranges[at];
        if !repeated[at] {
            edits.push((range, new.to_owned()));
            at += 1;
            continue;
        }
        // A run of consecutive repeated names in one import is taken out with a single
        // edit, so that no two edits overlap (#1297): with the comma after the run when a
        // name follows it, otherwise with the comma before the run.
        let mut last = at;
        while last + 1 < ranges.len()
            && repeated[last + 1]
            && imports[last + 1] == imports[at]
            && imports[at].is_some()
            && adjacent(ranges[last], ranges[last + 1])
        {
            last += 1;
        }
        let first = ranges[at];
        let run_last = ranges[last];
        let mut following = None;
        let mut token = root
            .token_at_offset(run_last.start())
            .right_biased()
            .and_then(|t| t.next_token());
        while let Some(t) = token {
            if matches!(t.kind(), SyntaxKind::COMMA | SyntaxKind::WHITESPACE) {
                token = t.next_token();
            } else {
                if is_name(t.kind()) {
                    following = Some(t.text_range().start());
                }
                break;
            }
        }
        let mut preceding = None;
        let mut token = root
            .token_at_offset(first.start())
            .right_biased()
            .and_then(|t| t.prev_token());
        while let Some(t) = token {
            if matches!(t.kind(), SyntaxKind::COMMA | SyntaxKind::WHITESPACE) {
                token = t.prev_token();
            } else {
                if is_name(t.kind()) {
                    preceding = Some(t.text_range().end());
                }
                break;
            }
        }
        let taken = match (following, preceding) {
            (Some(start), _) => TextRange::new(first.start(), start),
            (None, Some(end)) => TextRange::new(end, run_last.end()),
            (None, None) => TextRange::new(first.start(), run_last.end()),
        };
        edits.push((taken, String::new()));
        at = last + 1;
    }
    Some((format!("Write `{new}`"), edits))
}

/// The new name of an E2115 with one.
fn new_name(diagnostic: &Diagnostic) -> Option<&str> {
    diagnostic
        .message
        .split_once("` was renamed `")?
        .1
        .strip_suffix('`')
}

/// `x = use E` whose x is not only a receiver (E4410, `[lsp.code-action]`): the statements after
/// it, up to the end of its block, go into `with x = E { ... }`. This fix is applied only when
/// it is chosen: x may leave the block, and then the result is E4405. It is not offered when no
/// statement follows, nor when E lacks type arguments that a named item needs (E4008).
fn bind_use_expression(
    program: &TypedProgram,
    module: ModuleId,
    root: &SyntaxNode,
    diagnostic: &Diagnostic,
    range: TextRange,
    text: &str,
) -> Option<Fix> {
    let hir = &program.hir;
    let use_expr = root
        .descendants()
        .find(|n| n.kind() == SyntaxKind::USE_EXPR && n.text_range() == range)?;
    let binding = ast::Binding::cast(use_expr.parent()?)?;
    if binding.ty().is_some() {
        return None;
    }
    let name = binding.lhs()?.syntax().text().to_string();
    let effect = use_expr
        .text()
        .to_string()
        .trim_start_matches("use")
        .trim()
        .to_owned();
    // The help names x only when it is a single name that an effect alias cannot replace.
    let help = format!("help: write `{name} <- {effect}`, or bind it: `with {name} = ");
    if !diagnostic.notes.iter().any(|n| n.starts_with(&help)) {
        return None;
    }
    let (def, args) = hir.exprs.iter().find_map(|(_, e)| match &e.kind {
        ExprKind::Use {
            effect: Res::Def(def),
            args,
        } if e.span.module == module && e.span.range == range => Some((*def, args)),
        _ => None,
    })?;
    let Some(Item::Effect(item)) = hir.item(def) else {
        return None;
    };
    let may_omit = ["Tasks", "Spawn"]
        .iter()
        .any(|name| hir.std_def("Task", name) == Some(def));
    if args.is_empty() && !item.type_params.is_empty() && !may_omit {
        return None;
    }
    let binding = binding.syntax();
    let block = binding
        .parent()
        .filter(|p| p.kind() == SyntaxKind::BLOCK_EXPR)?;
    binding.next_sibling()?;
    let close = block
        .children_with_tokens()
        .filter(|e| e.kind() == SyntaxKind::R_BRACE)
        .last()?
        .text_range()
        .start();
    let start = binding.text_range().end();
    // Comments after the last statement stay in the block with it.
    let rest = text[usize::from(start)..usize::from(close)].trim_end();
    let end = start + TextSize::of(rest);
    let head = format!("with {name} = {effect}");
    let mut edits = vec![(binding.text_range(), format!("{head} {{"))];
    for (i, _) in rest.match_indices('\n') {
        let at = start + TextSize::try_from(i + 1).ok()?;
        let blank = text[usize::from(at)..]
            .lines()
            .next()
            .is_none_or(|line| line.trim().is_empty());
        // The lines of a string are its value.
        let in_string = root.token_at_offset(at).right_biased().is_some_and(|t| {
            t.parent_ancestors()
                .any(|n| n.kind() == SyntaxKind::STRING && n.text_range().start() < at)
        });
        if !blank && !in_string {
            edits.push((TextRange::empty(at), "  ".to_owned()));
        }
    }
    let line = indent(text, binding.text_range().start());
    edits.push((TextRange::empty(end), format!("{}{line}}}", newline(text))));
    Some((format!("Bind `{name}` with `{head}`"), edits))
}

/// `use E` written as an expression (E4410, `[effect.use]`), rewritten to an effect alias when
/// the help names one: name resolution gives that help only where the alias means the same.
///
/// - `x = use E` -> `x <- E`.
/// - `(use E).op(...)` and `use E.op(...)` -> `a.op(...)`, with `a <- E` inserted before the
///   statement of the innermost block that contains it. An effect alias resolves at the call, so
///   the call reaches the same handler wherever the alias is declared in the function. If the name
///   is taken in the function, a number is added to it.
fn use_expression(root: &SyntaxNode, diagnostic: &Diagnostic, range: TextRange) -> Option<Fix> {
    let help = diagnostic
        .notes
        .iter()
        .find_map(|n| n.strip_prefix("help: "))?;
    let use_expr = root
        .descendants()
        .find(|n| n.kind() == SyntaxKind::USE_EXPR && n.text_range() == range)?;
    let effect = use_expr
        .text()
        .to_string()
        .trim_start_matches("use")
        .trim()
        .to_owned();
    if !help.contains(" before the statement") {
        // `write `x <- E``: the binding `x = use E`.
        let binding = use_expr
            .parent()
            .filter(|p| p.kind() == SyntaxKind::BINDING)?;
        let name = ast::Binding::cast(binding.clone())?
            .lhs()?
            .syntax()
            .text()
            .to_string();
        if help != format!("write `{name} <- {effect}`") {
            return None;
        }
        let text = format!("{name} <- {effect}");
        return Some((
            format!("Rewrite as `{text}`"),
            vec![(binding.text_range(), text)],
        ));
    }
    let receiver = use_expr
        .parent()
        .filter(|p| p.kind() == SyntaxKind::PAREN_EXPR)
        .unwrap_or(use_expr);
    let stmt = receiver.ancestors().find(|n| {
        n.parent()
            .is_some_and(|p| p.kind() == SyntaxKind::BLOCK_EXPR)
    })?;
    let base = help
        .strip_prefix("write `")?
        .split(" <- ")
        .next()?
        .to_owned();
    let function = stmt
        .ancestors()
        .find(|n| matches!(n.kind(), SyntaxKind::FN_DECL | SyntaxKind::LOCAL_FN))
        .unwrap_or_else(|| root.clone());
    let taken: std::collections::HashSet<String> = function
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == SyntaxKind::LOWER_NAME)
        .map(|t| t.text().to_owned())
        .collect();
    let name = std::iter::once(base.clone())
        .chain((2..).map(|i| format!("{base}{i}")))
        .find(|n| !taken.contains(n))?;
    let text = root.text().to_string();
    let at = stmt.text_range().start();
    let line = indent(&text, at);
    // A statement that does not start its line (`with H { (use E).op() }`) gets the alias on the
    // same line, and the statement moves to the next.
    let starts_line = text[..usize::from(at)]
        .rsplit('\n')
        .next()
        .is_some_and(|before| before.chars().all(|c| matches!(c, ' ' | '\t')));
    let newline = newline(&text);
    let inserted = if starts_line {
        format!("{name} <- {effect}{newline}{line}")
    } else {
        format!("{name} <- {effect}{newline}{line}  ")
    };
    // When the statement starts with `use E`, one edit does both, so that they do not touch.
    let edits = if receiver.text_range().start() == at {
        vec![(receiver.text_range(), format!("{inserted}{name}"))]
    } else {
        vec![
            (TextRange::empty(at), inserted),
            (receiver.text_range(), name.clone()),
        ]
    };
    Some((format!("Rewrite as `{name} <- {effect}`"), edits))
}

/// An item of `with` or `layer`, or the right of `by`, without the parentheses it has to have
/// (E4108, `[lsp.code-action]`): `()` goes after the name and its type arguments.
fn item_parens(root: &SyntaxNode, range: TextRange) -> Option<Fix> {
    // An item without type arguments is the PATH itself; with them, a SUPPLY around it.
    let path = root
        .descendants()
        .find(|n| n.kind() == SyntaxKind::PATH && n.text_range() == range)?;
    let item = path
        .parent()
        .filter(|p| p.kind() == SyntaxKind::SUPPLY)
        .unwrap_or(path);
    let title = format!("Write `{}()`", item.text());
    let at = TextRange::empty(item.text_range().end());
    Some((title, vec![(at, "()".to_owned())]))
}

/// The name of a handler written for its value inside its init (E4014, `[lsp.code-action]`)
/// becomes `Self`. For a record update `H(n: 2, ..a)`, `..a` becomes the fields not written, each
/// read from `a`, in the order of the declaration (`Self(n: 2, m: a.m)`), and goes with its `,`
/// when every field is written. A record update whose expression after `..` is not a name gets no
/// fix: the rewrite would evaluate it once for each field.
///
/// The handler is the innermost one around the name: the diagnostic is reported only inside its
/// own init, and an inner handler is a declaration of its own inside the outer one.
fn handler_name_to_self(root: &SyntaxNode, range: TextRange) -> Option<Fix> {
    let token = root
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.text_range() == range)?;
    let path_expr = token
        .parent_ancestors()
        .find(|n| n.kind() == SyntaxKind::PATH_EXPR)?;
    let title = format!("Write `Self` in place of `{}`", token.text());
    let mut edits = vec![(path_expr.text_range(), "Self".to_owned())];
    let list = path_expr
        .parent()
        .filter(|p| p.kind() == SyntaxKind::CALL_EXPR)
        .and_then(|call| call.children().find(|c| c.kind() == SyntaxKind::ARG_LIST));
    let spread = list
        .as_ref()
        .and_then(|list| list.children().find(|c| c.kind() == SyntaxKind::SPREAD_ARG));
    if let (Some(list), Some(spread)) = (list, spread) {
        let base = spread.children().next()?;
        if base.kind() != SyntaxKind::NAME_REF {
            return None;
        }
        let base = base.text().to_string();
        let written: Vec<String> = list
            .children()
            .filter(|a| a.kind() == SyntaxKind::NAMED_ARG)
            .filter_map(|a| {
                a.children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .find(|t| t.kind() == SyntaxKind::LOWER_NAME)
                    .map(|t| t.text().to_owned())
            })
            .collect();
        let handler = path_expr.ancestors().find_map(ast::HandlerDecl::cast)?;
        let fields: Vec<ast::Field> = handler
            .field_list()
            .map(|l| l.fields().collect())
            .unwrap_or_default();
        let missing: Vec<String> = fields
            .iter()
            .filter_map(|f| f.name().map(|t| t.text().to_owned()))
            .filter(|f| !written.contains(f))
            .map(|f| format!("{f}: {base}.{f}"))
            .collect();
        if missing.is_empty() {
            // `, ..a`: from the end of the argument before it.
            let start = list
                .children()
                .take_while(|c| *c != spread)
                .last()
                .map_or(spread.text_range().start(), |c| c.text_range().end());
            edits.push((
                TextRange::new(start, spread.text_range().end()),
                String::new(),
            ));
        } else {
            edits.push((spread.text_range(), missing.join(", ")));
        }
    }
    Some((title, edits))
}

fn nearby_name(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    range: TextRange,
    root: &SyntaxNode,
) -> Option<String> {
    use crate::ide::complete::CompletionKind;

    let text = analysis.sources[file].text();
    let name = &text[range];
    let uppercase = name.chars().next()?.is_uppercase();
    // In an opening tag only the names of attributes are offered, but this one is a variable too:
    // one in scope at the element.
    let at = markup_name(root, range)
        .filter(|n| n.kind() == SyntaxKind::MARKUP_ATTR)
        .and_then(|attribute| attribute.parent())
        .map_or(range.start(), |element| element.text_range().start());
    let candidates: Vec<smol_str::SmolStr> =
        crate::ide::complete::complete(program, analysis, file, at)
            .into_iter()
            .filter(|c| !matches!(c.kind, CompletionKind::Keyword | CompletionKind::Label))
            .filter(|c| {
                c.label
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_uppercase() == uppercase)
            })
            .map(|c| c.label.into())
            .collect();
    emela_resolve::best_match(name, &candidates).map(|s| s.to_string())
}

/// The `:` after the name at `range`, when the name is an argument written without its value: the
/// `name` of `User(name:)` (`[fn.args]`), or an initial value of a loop expression (`[fn.loop]`).
fn punned_colon(root: &SyntaxNode, range: TextRange) -> Option<TextRange> {
    let name = root.covering_element(range).into_token()?;
    let argument = name
        .parent()
        .filter(|n| matches!(n.kind(), SyntaxKind::NAMED_ARG | SyntaxKind::LOOP_PARAM))?;
    if argument.children().next().is_some() {
        return None;
    }
    argument
        .children_with_tokens()
        .find(|e| e.kind() == SyntaxKind::COLON)
        .map(|colon| colon.text_range())
}

/// Whether `range` is text in markup, or a `<>`: what is undefined there is the fn that the markup
/// calls without writing its name (`[fn.markup]`), and not what is written.
fn in_markup_text(root: &SyntaxNode, range: TextRange) -> bool {
    use SyntaxKind::{MARKUP_FRAGMENT, MARKUP_L_ANGLE, MARKUP_TEXT, MARKUP_TEXT_RUN};
    let kind = root.covering_element(range).kind();
    matches!(
        kind,
        MARKUP_TEXT | MARKUP_TEXT_RUN | MARKUP_FRAGMENT | MARKUP_L_ANGLE
    )
}

/// The name in markup at `range`, and the node it names.
fn markup_name(root: &SyntaxNode, range: TextRange) -> Option<SyntaxNode> {
    let name = root.covering_element(range).into_token()?;
    (name.kind() == SyntaxKind::MARKUP_NAME).then(|| name.parent())?
}

/// Whether `range` is the name of an attribute without a value, `count` for `count={count}`.
fn is_punned_attribute(root: &SyntaxNode, range: TextRange) -> bool {
    markup_name(root, range).is_some_and(|n| {
        n.kind() == SyntaxKind::MARKUP_ATTR
            && !(n.children_with_tokens()).any(|e| e.kind() == SyntaxKind::EQ)
    })
}

/// The name in the closing tag of the element whose tag is at `range`, if it is the same.
fn closing_tag_name(root: &SyntaxNode, range: TextRange) -> Option<TextRange> {
    let element = markup_name(root, range).filter(|n| n.kind() == SyntaxKind::MARKUP_ELEMENT)?;
    let name = |node: &SyntaxNode| {
        (node.children_with_tokens())
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == SyntaxKind::MARKUP_NAME)
    };
    let close = (element.children()).find(|n| n.kind() == SyntaxKind::MARKUP_CLOSE)?;
    let close =
        name(&close).filter(|c| Some(c.text()) == name(&element).as_ref().map(|t| t.text()));
    close.map(|c| c.text_range())
}

fn touches(target: TextRange, range: TextRange) -> bool {
    if range.is_empty() {
        target.contains(range.start()) || target == range
    } else {
        target.intersect(range).is_some_and(|r| !r.is_empty())
    }
}

fn missing_arms(
    program: &TypedProgram,
    analysis: &Analysis,
    module: ModuleId,
    range: TextRange,
    tree: &ast::SourceFile,
    text: &str,
) -> Option<Fix> {
    let missing = program.types.diags.iter().find_map(|d| {
        let span = d.span?;
        match &d.kind {
            DiagnosticKind::NonExhaustiveMatch { arms, .. }
                if span.module == module && span.range == range =>
            {
                Some(arms)
            }
            _ => None,
        }
    })?;
    let expr = program.hir.exprs.iter().find_map(|(_, e)| {
        if e.span.module != module {
            return None;
        }
        let ExprKind::Match { scrutinee, .. } = &e.kind else {
            return None;
        };
        (program.hir.exprs[*scrutinee].span.range == range).then_some(e)
    })?;
    let node = tree
        .syntax()
        .descendants()
        .find(|n| n.kind() == SyntaxKind::MATCH_EXPR && n.text_range() == expr.span.range)?;
    let list = node
        .children()
        .find(|n| n.kind() == SyntaxKind::MATCH_ARM_LIST)?;
    let ExprKind::Match { scrutinee, .. } = expr.kind else {
        return None;
    };
    let constructors = pattern_constructors(program, program.types.exprs.get(scrutinee)?);
    let names = Names::new(program, analysis, module);
    let mut arms = missing
        .iter()
        .map(|p| {
            Some(format!(
                "{} -> todo()",
                qualify_pattern(&names, p, tree, &constructors)?
            ))
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default();
    // Witnesses are examples, not necessarily an exhaustive list (spec 6.5).
    if arms.is_empty() || missing.len() >= emela_types::WITNESS_LIMIT {
        arms.push("_ -> todo()".to_owned());
    }
    Some((
        "Insert missing match arms".to_owned(),
        vec![append(&list, Some(SyntaxKind::MATCH_ARM), &arms, text)?],
    ))
}

/// Constructors reachable through the scrutinee's shape, including nested payloads.
fn pattern_constructors(program: &TypedProgram, ty: &Ty) -> Vec<DefId> {
    let mut pending = vec![ty.clone()];
    let mut seen = Vec::new();
    let mut result = Vec::new();
    while let Some(ty) = pending.pop() {
        let (def, args) = match ty {
            Ty::Named(con, args) => (program.types.ty_table.def(con), args),
            Ty::Prim(emela_types::Prim::Bool) => {
                let Some(def) = program.hir.prelude_def("Bool") else {
                    continue;
                };
                (def, Vec::new())
            }
            Ty::Tuple(elems) => {
                pending.extend(elems);
                continue;
            }
            Ty::List(elem) => {
                pending.push(*elem);
                continue;
            }
            _ => continue,
        };
        pending.extend(args.iter().cloned());
        if seen.contains(&def) {
            continue;
        }
        seen.push(def);
        let ctors = match program.hir.item(def) {
            Some(Item::Enum(e)) => e.variants.clone(),
            Some(Item::Type(t)) => t.ctor.into_iter().collect(),
            Some(Item::Handler(h)) => h.ctor.into_iter().collect(),
            Some(Item::Error(_)) => vec![def],
            _ => Vec::new(),
        };
        for &ctor in &ctors {
            if let Some(sig) = program.types.sigs.get(ctor)
                && let Ty::Fn(f) = &sig.scheme.ty
            {
                pending.extend(
                    f.params
                        .iter()
                        .map(|t| emela_types::substitute_bound(t, &args)),
                );
            }
        }
        result.extend(ctors);
    }
    result
}

/// Witnesses use bare constructor names; qualify those not imported into this file.
fn qualify_pattern(
    names: &Names<'_>,
    pattern: &str,
    tree: &ast::SourceFile,
    constructors: &[DefId],
) -> Option<String> {
    let mut result = pattern.to_owned();
    for token in emela_syntax::lex(pattern).tokens.into_iter().rev() {
        if !matches!(token.kind, SyntaxKind::UPPER_NAME | SyntaxKind::TYPE_NAME) {
            continue;
        }
        let name = &pattern[token.range];
        let mut candidates = constructors
            .iter()
            .copied()
            .filter(|&def| names.hir().defs[def].name == name);
        let def = candidates.next()?;
        let data = &names.hir().defs[def];
        // The displayed witness does not identify which of two same-named constructors it is.
        if candidates.next().is_some() {
            return None;
        }
        if names.writable(def) {
            continue;
        }
        let DefModule::Source(module) = data.module else {
            return None;
        };
        let path = names.qualifier(module, tree)?;
        result.replace_range(
            std::ops::Range::<usize>::from(token.range),
            &format!("{}.{name}", path.last()),
        );
    }
    Some(result)
}

/// A function whose `fails` and `uses` clauses the program writes: a top-level fn, a local fn
/// (`[fn.local]`) or a loop expression (`[fn.loop]`).
struct Function<'a> {
    /// FN_DECL, LOCAL_FN or LOOP_EXPR.
    node: SyntaxNode,
    body: ExprId,
    ty: &'a FnTy,
    /// The type parameters of the top-level fn that it is or is in, whose first `declared` ones
    /// are written and can be named in a clause.
    params: &'a [TyParam],
    declared: u32,
}

/// The local fns and the loop expressions of a module by the ranges of their names, collected when
/// the first one is looked up.
type LocalFns<'a> = OnceCell<HashMap<TextRange, &'a LocalFn>>;

/// The innermost function whose body contains `range`. An E3201 or E4301 there is about its
/// clauses: that of a function around it is at the call that the error or the effect comes from.
fn function_around<'a>(
    program: &'a TypedProgram,
    module: ModuleId,
    root: &SyntaxNode,
    range: TextRange,
    local_fns: &LocalFns<'a>,
) -> Option<Function<'a>> {
    let hir = &program.hir;
    let types = &program.types;
    // The initial values of a loop expression are not in its body.
    let node = root.covering_element(range).ancestors().find(|n| {
        matches!(
            n.kind(),
            SyntaxKind::FN_DECL | SyntaxKind::LOCAL_FN | SyntaxKind::LOOP_EXPR
        ) && n
            .children()
            .any(|c| c.kind() == SyntaxKind::BLOCK_EXPR && c.text_range().contains_range(range))
    })?;
    let (body, ty) = if node.kind() == SyntaxKind::FN_DECL {
        // The fns of traits, impls and handlers are not items: their clauses are not written there.
        let def = enclosing_def(program, module, range.start())?;
        let Some(Item::Fn(item)) = hir.item(def) else {
            return None;
        };
        (item.body?, &types.sigs.get(def)?.scheme.ty)
    } else {
        let name = node
            .children_with_tokens()
            .find(|e| e.kind() == SyntaxKind::LOWER_NAME)?;
        let local_fns = local_fns.get_or_init(|| {
            let blocks = hir.exprs.iter().filter_map(|(_, e)| match &e.kind {
                ExprKind::Block(block) if e.span.module == module => Some(&block.stmts),
                _ => None,
            });
            blocks
                .flatten()
                .filter_map(|stmt| match stmt {
                    Stmt::LocalFn(f) => Some((hir.locals[f.local].span.range, &**f)),
                    _ => None,
                })
                .collect()
        });
        let local = local_fns.get(&name.text_range())?;
        (local.body, types.locals.get(local.local)?)
    };
    let (params, declared) = type_params_at(program, module, range.start());
    let Ty::Fn(ty) = ty else {
        return None;
    };
    Some(Function {
        node,
        body,
        ty,
        params,
        declared,
    })
}

/// The type parameters of the definition whose body contains `offset`, and how many of them, from
/// the first, are written and can be named there.
fn type_params_at(program: &TypedProgram, module: ModuleId, offset: TextSize) -> (&[TyParam], u32) {
    let hir = &program.hir;
    let types = &program.types;
    let around = |body: ExprId| {
        let span = hir.exprs[body].span;
        span.module == module && span.range.contains(offset)
    };
    let sig = |def| types.sigs.get(def).map_or(&[][..], |s| &s.scheme.params);
    let found = hir.defs.iter().find_map(|(def, _)| match hir.item(def)? {
        Item::Fn(item) if item.body.is_some_and(around) => {
            Some((sig(def), item.sig.type_params.len()))
        }
        // `Self`, and those of the fn.
        Item::TraitFn(item) if item.body.is_some_and(around) => {
            Some((sig(def), 1 + item.sig.type_params.len()))
        }
        // Those of the impl. The trait names the others, which follow.
        Item::Impl(item) => {
            let f = item.fns.iter().find(|f| f.body.is_some_and(around))?;
            Some((sig(f.def), item.type_params.len()))
        }
        Item::Handler(item) => {
            let release = item.release.map(|(_, body)| body);
            let mut bodies = item.ops.iter().filter_map(|op| op.body);
            if !(item.init.into_iter().chain(release).any(around) || bodies.any(around)) {
                return None;
            }
            let params = &types.ty_table.cons[types.ty_table.con(def)?].params;
            Some((&params[..], params.len()))
        }
        _ => None,
    });
    let (params, declared) = found.unwrap_or_default();
    (params, declared as u32)
}

fn extend_annotation<'a>(
    program: &'a TypedProgram,
    analysis: &Analysis,
    module: ModuleId,
    diagnostic: &Diagnostic,
    tree: &ast::SourceFile,
    local_fns: &LocalFns<'a>,
) -> Option<Fix> {
    let Some(Location::Span(span)) = diagnostic.location else {
        return None;
    };
    let effects = diagnostic.code == Some(code::UNDECLARED_EFFECTS);
    // main, tests, constants, and handler operations cannot propagate effects this way, and the
    // same codes are given to a function value whose E or R does not fit, which has no clause to
    // extend.
    let missing = program.types.diags.iter().find_map(|d| {
        d.span
            .filter(|s| s.module == module && s.range == span.range)?;
        match &d.kind {
            DiagnosticKind::UnhandledEffects {
                effects: missing,
                context: EffectContext::Declared,
                ..
            } if effects => Some(missing),
            DiagnosticKind::UnhandledErrors {
                errors: missing, ..
            } if !effects => Some(missing),
            _ => None,
        }
    })?;
    let f = function_around(program, module, tree.syntax(), span.range, local_fns)?;
    let (body_row, declared_row, kind) = if effects {
        (
            program.types.effects.get(f.body)?,
            &f.ty.uses,
            SyntaxKind::USES_CLAUSE,
        )
    } else {
        (
            program.types.errors.get(f.body)?,
            &f.ty.fails,
            SyntaxKind::FAILS_CLAUSE,
        )
    };
    let cons = &program.types.ty_table.cons;
    let names = Names::new(program, analysis, module);
    let mut added = Vec::new();
    // The declared set has the sets of the function-typed parameters too, which no clause names.
    for e in body_row.elems() {
        if declared_row.contains(e) || !in_clause(program, e, f.declared) {
            continue;
        }
        let e = Row::from_elems([e.clone()]);
        if !names.writable_row(&e) {
            return None;
        }
        added.push(if effects {
            e.display_effects(cons, f.params).to_string()
        } else {
            e.display_with(cons, f.params).to_string()
        });
    }
    // The clause of a local fn cannot name a capability that the fn captures, nor the hidden set
    // of a parameter of the fn around it.
    if !added.iter().any(|a| missing.iter().any(|m| m == a)) {
        return None;
    }
    added.sort();
    let (edit, clause) = add_to_clause(&f.node, kind, &added)?;
    let name = if effects { "uses" } else { "fails" };
    Some((format!("Add missing {name}: `{clause}`"), vec![edit]))
}

/// Whether a clause can name `e`, an element of the E or R of a body. The hidden set of a
/// function-typed parameter has no name. In a local fn, whose type is not generalized, it is a set
/// variable, and R has the capabilities themselves. The E of a loop expression also has the
/// `break`s that leave it, which are no errors (`[fn.loop]`).
fn in_clause(program: &TypedProgram, e: &RowElem, declared: u32) -> bool {
    match e {
        RowElem::Tag(tag) => {
            Some(tag.def) != program.hir.std_def("Generator", "Break")
                && !tag.args.iter().any(|t| mentions_hidden(t, declared))
        }
        RowElem::Of(ty) => !mentions_hidden(ty, declared),
        RowElem::Bound(i) => *i < declared,
        RowElem::Var(_) | RowElem::Cap(_) => false,
    }
}

/// Adds `names` to the `fails` or `uses` clause of `f` (a FN_DECL, LOCAL_FN or LOOP_EXPR), after
/// what it says, which stays as it is written, comments included. Also returns what the clause then
/// says, on one line.
fn add_to_clause(f: &SyntaxNode, kind: SyntaxKind, names: &[String]) -> Option<(Edit, String)> {
    let effects = kind == SyntaxKind::USES_CLAUSE;
    let (keyword, separator) = if effects {
        ("uses", ", ")
    } else {
        ("fails", " | ")
    };
    let clause_of = |names: &[String]| match names.join(separator) {
        names if effects => format!("{keyword} {{ {names} }}"),
        names => format!("{keyword} {names}"),
    };
    let Some(clause) = f.children().find(|n| n.kind() == kind) else {
        let text = clause_of(names);
        return Some((clause_edit(f, kind, &text)?, text));
    };
    let set = clause.children().next()?;
    let token = |kind| set.children_with_tokens().find(|e| e.kind() == kind);
    let added = names.join(separator);
    let elements: Vec<SyntaxNode> = set.children().collect();
    // Where they go in the text of the set, and with what.
    let (at, inserted) = match elements.last() {
        Some(last) => (last.text_range().end(), format!("{separator}{added}")),
        None if token(SyntaxKind::COMMENT).is_none() => {
            let text = clause_of(names);
            return Some(((clause.text_range(), text.clone()), text));
        }
        None if effects => {
            let brace = token(SyntaxKind::L_BRACE)?;
            (brace.text_range().end(), format!(" {added}"))
        }
        // `fails` takes no braces around errors.
        None => return None,
    };
    // The keyword is written anew: an old clause may say `use` (E1404).
    let source = clause.text();
    let start = clause.text_range().start();
    let after_keyword = clause.first_token()?.text_range().end() - start;
    let (from, at) = (set.text_range().start() - start, at - start);
    let (open, close) = if effects && token(SyntaxKind::L_BRACE).is_none() {
        ("{ ", " }")
    } else {
        ("", "")
    };
    let text = format!(
        "{keyword}{}{open}{}{inserted}{}{close}",
        source.slice(after_keyword..from),
        source.slice(from..at),
        source.slice(at..),
    );
    let written = elements.iter().map(|e| {
        let text = e.text().to_string();
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    });
    let all: Vec<String> = written.chain(names.iter().cloned()).collect();
    Some(((clause.text_range(), text), clause_of(&all)))
}

fn imports(
    program: &TypedProgram,
    analysis: &Analysis,
    module: ModuleId,
    diagnostic: &Diagnostic,
    range: TextRange,
    tree: &ast::SourceFile,
) -> Vec<CodeAction> {
    let text = analysis.sources[*analysis.files.get(module).unwrap()].text();
    let name = &text[range];
    let qualified = text[usize::from(range.end())..]
        .trim_start()
        .starts_with('.');
    let existing: Vec<_> = tree
        .imports()
        .filter_map(|i| {
            let p = i.path()?;
            Some(emela_resolve::ModuleName::new(
                p.segments().map(|t| t.text().to_owned()),
            ))
        })
        .collect();
    // After the last import, past a comment on its line.
    let at = tree.imports().last().map(|i| {
        let end = usize::from(i.syntax().text_range().end());
        let rest = text[end..].split(['\r', '\n']).next().unwrap_or("");
        TextSize::try_from(end + rest.len()).expect("a position in the file")
    });
    let newline = newline(text);
    let mut paths = Vec::new();
    if qualified {
        for (target, data) in analysis.modules.iter() {
            if target != module
                && data.name.last() == name
                && analysis.modules.lookup_from(module, &data.name) == Some(target)
                && !existing.contains(&data.name)
            {
                paths.push(data.name.to_string());
            }
        }
    } else {
        for (_, data) in program.hir.defs.iter() {
            let DefModule::Source(target) = data.module else {
                continue;
            };
            if target == module || data.name != name || !data.is_pub || data.parent.is_some() {
                continue;
            }
            let path = &analysis.modules[target].name;
            if analysis.modules.lookup_from(module, path) == Some(target) {
                paths.push(format!("{path}.{{{name}}}"));
            }
        }
    }
    paths.sort();
    paths.dedup();
    paths
        .into_iter()
        .map(|path| {
            let (at, inserted) = match at {
                Some(at) => (at, format!("{newline}import {path}")),
                None => (TextSize::from(0), format!("import {path}{newline}")),
            };
            fix(
                format!("Import `{path}`"),
                diagnostic,
                vec![(TextRange::empty(at), inserted)],
            )
        })
        .collect()
}
