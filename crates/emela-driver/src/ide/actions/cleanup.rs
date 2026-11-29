//! Quick fixes that remove what a warning reports, and the fields of a constructor pattern
//! (`[lsp.code-action]`).

use emela_resolve::ModuleId;
use emela_resolve::hir::Span;
use emela_syntax::{SyntaxKind, SyntaxNode};
use emela_types::DiagnosticKind;
use line_index::{TextRange, TextSize};

use super::edit::{Edit, Fix};
use crate::check::program::TypedProgram;

/// W3101: the arm whose pattern is at `range`, in a match or an escape. When the arm is alone on
/// its lines, the lines go with it, so no blank line is left.
pub(super) fn unreachable_arm(root: &SyntaxNode, range: TextRange, text: &str) -> Option<Fix> {
    let arm = root
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::MATCH_ARM)
        .find(|arm| {
            arm.children()
                .next()
                .is_some_and(|p| p.text_range() == range)
        })?;
    Some((
        "Remove unreachable arm".to_owned(),
        vec![(whole_lines(arm.text_range(), text), String::new())],
    ))
}

/// W3301: the trait at `range` is removed from `derive`, with the `,` that separates it from its
/// neighbour, or the whole clause, with the space before it, when it is the only trait.
pub(super) fn unused_derive(root: &SyntaxNode, range: TextRange, text: &str) -> Option<Fix> {
    let clause = root
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::DERIVE_CLAUSE)
        .find(|n| n.text_range().contains_range(range))?;
    let traits: Vec<SyntaxNode> = clause
        .children()
        .filter(|n| n.kind() == SyntaxKind::PATH)
        .collect();
    let at = traits.iter().position(|n| n.text_range() == range)?;
    let removed = if traits.len() == 1 {
        let start = clause.text_range().start();
        let before = text[..usize::from(start)].trim_end_matches([' ', '\t']);
        TextRange::new(
            TextSize::try_from(before.len()).ok()?,
            clause.text_range().end(),
        )
    } else if let Some(next) = traits.get(at + 1) {
        TextRange::new(range.start(), next.text_range().start())
    } else {
        TextRange::new(traits[at - 1].text_range().end(), range.end())
    };
    let name = &text[range];
    Some((
        format!("Remove `{name}` from `derive`"),
        vec![(removed, String::new())],
    ))
}

/// E3105: `..` after the fields written, and, as a second fix, the missing fields written as
/// fields that bind their names (`name:`), in the order of the declaration.
pub(super) fn missing_pattern_fields(
    program: &TypedProgram,
    module: ModuleId,
    range: TextRange,
    root: &SyntaxNode,
) -> Vec<Fix> {
    let Some(fields) = program.types.diags.iter().find_map(|d| match &d.kind {
        DiagnosticKind::MissingPatternFields { fields, .. }
            if d.span == Some(Span { module, range }) =>
        {
            Some(fields)
        }
        _ => None,
    }) else {
        return Vec::new();
    };
    let Some(list) = root
        .descendants()
        .find(|n| n.text_range() == range && n.kind() == SyntaxKind::VARIANT_PAT)
        .and_then(|p| p.children().find(|n| n.kind() == SyntaxKind::PAT_ARG_LIST))
    else {
        return Vec::new();
    };
    let Some(close) = list
        .children_with_tokens()
        .find(|e| e.kind() == SyntaxKind::R_PAREN)
    else {
        return Vec::new();
    };
    // After the last field, so that a trailing `,` stays where it is.
    let after = |items: &str| -> Edit {
        match list.children().last() {
            Some(last) => (
                TextRange::empty(last.text_range().end()),
                format!(", {items}"),
            ),
            None => (
                TextRange::empty(close.text_range().start()),
                items.to_owned(),
            ),
        }
    };
    let written: Vec<String> = fields.iter().map(|f| format!("{f}:")).collect();
    let quoted: Vec<String> = written.iter().map(|f| format!("`{f}`")).collect();
    vec![
        (
            "Ignore the remaining fields with `..`".to_owned(),
            vec![after("..")],
        ),
        (
            format!("Add missing fields {}", quoted.join(", ")),
            vec![after(&written.join(", "))],
        ),
    ]
}

/// `range`, widened to its whole lines with their line break when nothing but spaces shares them.
fn whole_lines(range: TextRange, text: &str) -> TextRange {
    let start = usize::from(range.start());
    let end = usize::from(range.end());
    let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[end..].find('\n').map_or(text.len(), |i| end + i + 1);
    let blank = |s: &str| s.chars().all(|c| matches!(c, ' ' | '\t' | '\r' | '\n'));
    if blank(&text[line_start..start]) && blank(&text[end..line_end]) {
        TextRange::new(
            TextSize::try_from(line_start).unwrap_or(range.start()),
            TextSize::try_from(line_end).unwrap_or(range.end()),
        )
    } else {
        range
    }
}
