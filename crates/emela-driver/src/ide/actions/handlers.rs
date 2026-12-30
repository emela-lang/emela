//! Quick fixes for the declarations of handlers (`[effect.handler]`, `[lsp.code-action]`).

use emela_resolve::ModuleId;
use emela_resolve::hir::{DefId, DefKind, HandlerItem, Item, Program, Res, Span};
use emela_syntax::ast::{self, AstNode};
use emela_syntax::{SyntaxKind, SyntaxNode};
use emela_types::DiagnosticKind;
use line_index::{TextRange, TextSize};

use super::edit::{Fix, append, indent, newline};
use crate::check::program::TypedProgram;

/// E4001: the missing operations, at the end of the handler body, in the order of the
/// diagnostic. Each takes the parameter names of the effect's declaration, and
/// has the body `todo()`. Missing handler members are not stubbed: an inner
/// handler needs fields and an init that only its author can choose.
pub(super) fn missing_operations(
    program: &TypedProgram,
    module: ModuleId,
    range: TextRange,
    root: &SyntaxNode,
    text: &str,
) -> Option<Fix> {
    let ops = program.types.diags.iter().find_map(|d| match &d.kind {
        DiagnosticKind::MissingHandlerOps { ops, .. } if d.span == Some(Span { module, range }) => {
            Some(ops)
        }
        _ => None,
    })?;
    let hir = &program.hir;
    let (_, handler) = handler_at(hir, module, range)?;
    let stubs: Vec<String> = ops
        .iter()
        .filter_map(|name| {
            let op = declared_op(hir, handler, name)?;
            let Some(Item::Op(item)) = hir.item(op) else {
                return None;
            };
            let params: Vec<&str> = item
                .sig
                .params
                .iter()
                .map(|p| hir.locals[p.local].name.as_str())
                .collect();
            Some(format!("fn {name}({}) {{ todo() }}", params.join(", ")))
        })
        .collect();
    if stubs.is_empty() {
        return None;
    }
    let list = item_list(root, range)?;
    Some((
        "Implement missing operations".to_owned(),
        vec![append(&list, None, &stubs, text)?],
    ))
}

/// E4017: `suspend fn sleep(ms, resume) { ...; resume(()) }` →
/// `fn sleep(ms) { ...; () }`. Offered when `resume` is called directly once at the end of the
/// body and is used nowhere else, or when the implementation does not take it.
pub(super) fn suspend_impl(root: &SyntaxNode, range: TextRange, takes_resume: bool) -> Option<Fix> {
    let name = root.token_at_offset(range.start()).right_biased()?;
    let node = name
        .parent_ancestors()
        .find(|n| n.kind() == SyntaxKind::FN_DECL)?;
    let decl = ast::FnDecl::cast(node.clone())?;
    let suspend = node
        .children_with_tokens()
        .find(|e| e.kind() == SyntaxKind::SUSPEND_KW)?;
    let keyword = node
        .children_with_tokens()
        .find(|e| e.kind() == SyntaxKind::FN_KW)?;
    let mut edits = vec![(
        TextRange::new(suspend.text_range().start(), keyword.text_range().start()),
        String::new(),
    )];
    let title = format!("Write `fn {name}`, which returns its result");
    if !takes_resume {
        return Some((title, edits));
    }
    let params: Vec<SyntaxNode> = decl.param_list()?.syntax().children().collect();
    let body = decl.body()?.syntax().clone();
    let last = params.last()?;
    let resume = ast::Param::cast(last.clone())?.name()?.text().to_owned();
    let uses: Vec<_> = body
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == SyntaxKind::LOWER_NAME && t.text() == resume)
        .collect();
    let tail = body.children().last()?;
    let callee = tail.children().next()?;
    if tail.kind() != SyntaxKind::CALL_EXPR || callee.text() != resume.as_str() || uses.len() != 1 {
        return None;
    }
    let args = tail.children().find(|n| n.kind() == SyntaxKind::ARG_LIST)?;
    let mut values = args.children();
    let value = values.next()?;
    if values.next().is_some() || value.kind() == SyntaxKind::NAMED_ARG {
        return None;
    }
    edits.push((
        TextRange::new(callee.text_range().start(), value.text_range().start()),
        String::new(),
    ));
    edits.push((
        TextRange::new(value.text_range().end(), tail.text_range().end()),
        String::new(),
    ));
    // With a trailing comma after the sole parameter (`fn now(resume,)`), so that no
    // comma is left behind in the parameter list (#1297).
    let mut end = last.text_range().end();
    if params.len() == 1
        && let Some(mut token) = last.last_token().and_then(|t| t.next_token())
    {
        loop {
            match token.kind() {
                SyntaxKind::COMMA => {
                    end = token.text_range().end();
                    break;
                }
                SyntaxKind::WHITESPACE => {
                    let Some(next) = token.next_token() else {
                        break;
                    };
                    token = next;
                }
                _ => break,
            }
        }
    }
    let start = match params.len() {
        1 => last.text_range().start(),
        n => params[n - 2].text_range().end(),
    };
    edits.push((TextRange::new(start, end), String::new()));
    Some((title, edits))
}

/// E4006: `init { Self(f: todo(), ...) }` at the start of the handler body. Not offered for an
/// inner handler, whose init takes the parameters of its handler member (E4011).
pub(super) fn missing_init(
    hir: &Program,
    module: ModuleId,
    range: TextRange,
    root: &SyntaxNode,
    text: &str,
) -> Option<Fix> {
    let (_, handler) = handler_at(hir, module, range)?;
    if handler.member.is_some() || handler.fields.is_empty() {
        return None;
    }
    let fields: Vec<String> = handler
        .fields
        .iter()
        .map(|f| format!("{}: todo()", f.name))
        .collect();
    let init = format!("init {{ Self({}) }}", fields.join(", "));
    let list = item_list(root, range)?;
    let open = list
        .children_with_tokens()
        .find(|e| e.kind() == SyntaxKind::L_BRACE)?;
    let at = open.text_range().end();
    let newline = newline(text);
    let base = indent(text, list.text_range().start());
    let inner = list
        .children()
        .next()
        .map(|n| indent(text, n.text_range().start()))
        .filter(|s| s.len() > base.len())
        .unwrap_or_else(|| format!("{base}  "));
    let rest = text[usize::from(at)..].trim_start_matches([' ', '\t']);
    let mut inserted = format!("{newline}{inner}{init}");
    if rest.starts_with('}') {
        inserted.push_str(&format!("{newline}{base}"));
    } else if !rest.starts_with('\n') && !rest.starts_with("\r\n") {
        inserted.push_str(&format!("{newline}{inner}"));
    }
    let trimmed = TextSize::try_from(text[usize::from(at)..].len() - rest.len()).ok()?;
    let replaced = if rest.starts_with(['}', '\n', '\r']) {
        TextRange::empty(at)
    } else {
        TextRange::at(at, trimmed)
    };
    Some(("Add `init`".to_owned(), vec![(replaced, inserted)]))
}

/// The handler whose name is at `range`: the span of a handler's definition is its name.
fn handler_at(hir: &Program, module: ModuleId, range: TextRange) -> Option<(DefId, &HandlerItem)> {
    let span = Span { module, range };
    hir.defs.iter().find_map(|(def, data)| {
        if data.kind != DefKind::Handler || data.span != Some(span) {
            return None;
        }
        match hir.item(def) {
            Some(Item::Handler(h)) => Some((def, h)),
            _ => None,
        }
    })
}

/// The operation named `name` among the effects after the handler's colon.
fn declared_op(hir: &Program, handler: &HandlerItem, name: &str) -> Option<DefId> {
    handler.effects.iter().find_map(|effect| {
        let Res::Def(effect) = effect.res else {
            return None;
        };
        let Some(Item::Effect(e)) = hir.item(effect) else {
            return None;
        };
        e.ops.iter().copied().find(|&op| hir.defs[op].name == name)
    })
}

/// The body of the handler declaration whose name is at `range`, or the items of the `provide`
/// whose word is there.
fn item_list(root: &SyntaxNode, range: TextRange) -> Option<SyntaxNode> {
    root.descendants()
        .find(|n| {
            // The tree is read without the features of the module, where `provide` is a name.
            let is_name = |kind| match n.kind() {
                SyntaxKind::HANDLER_DECL => kind == SyntaxKind::TYPE_NAME,
                SyntaxKind::PROVIDE_EXPR => {
                    matches!(kind, SyntaxKind::PROVIDE_KW | SyntaxKind::LOWER_NAME)
                }
                _ => false,
            };
            n.children_with_tokens()
                .any(|e| is_name(e.kind()) && e.text_range() == range)
        })?
        .children()
        .find(|n| n.kind() == SyntaxKind::ITEM_LIST)
}
