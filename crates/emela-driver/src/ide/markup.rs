//! The opening tags of markup (experimental `markup`, `[lsp.hover]`, `[lsp.completion]`). An
//! attribute is a named argument of the fn of its tag, so hover and completion on the name of one
//! look at the parameters of that fn.

use emela_resolve::hir::{DefId, RefTarget};
use emela_syntax::SyntaxKind::*;
use emela_syntax::{SyntaxElement, SyntaxNode};
use emela_types::Ty;
use line_index::{TextRange, TextSize};

use crate::check::analysis::Analysis;
use crate::check::program::TypedProgram;
use crate::source::FileId;

/// An opening tag holding the cursor, outside the values of its attributes.
pub(crate) struct StartTag {
    /// The fn the tag names.
    pub callee: DefId,
    /// The attributes written in the tag.
    pub written: Vec<String>,
    /// The attribute name under the cursor.
    pub name: Option<(String, TextRange)>,
}

/// `None` outside a `.emelx`, outside an opening tag, on the tag name and in an attribute value.
pub(crate) fn start_tag(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    offset: TextSize,
) -> Option<StartTag> {
    let source = &analysis.sources[file];
    let features = emela_syntax::SyntaxFeatures::default().in_file(source.path());
    if !features.markup {
        return None;
    }
    let root = emela_syntax::parse_with(source.text(), features).syntax();
    let token = root.token_at_offset(offset).left_biased()?;
    let element = token
        .parent_ancestors()
        .find(|n| n.kind() == MARKUP_ELEMENT)?;
    if token
        .parent_ancestors()
        .take_while(|n| *n != element)
        .any(|n| matches!(n.kind(), STRING | MARKUP_HOLE))
    {
        return None;
    }
    let tokens = || {
        element
            .children_with_tokens()
            .filter_map(SyntaxElement::into_token)
    };
    let tag = tokens().find(|t| t.kind() == MARKUP_NAME)?;
    let end = tokens()
        .find(|t| matches!(t.kind(), MARKUP_R_ANGLE | MARKUP_SLASH_R_ANGLE))
        .map_or(element.text_range().end(), |t| t.text_range().start());
    if !(tag.text_range().end() < offset && offset <= end) {
        return None;
    }
    let module = analysis.files.iter().find(|(_, f)| **f == file)?.0;
    let callee = program.hir.refs.iter().find_map(|r| match r.target {
        RefTarget::Def(def) if r.span.module == module && r.span.range == tag.text_range() => {
            Some(def)
        }
        _ => None,
    })?;
    let written = element
        .children()
        .filter(|n| n.kind() == MARKUP_ATTR)
        .filter_map(|attr| attr_name(&attr))
        .map(|t| t.text().to_owned())
        .collect();
    let name = (token.kind() == MARKUP_NAME
        && token.parent().is_some_and(|p| p.kind() == MARKUP_ATTR))
    .then(|| (token.text().to_owned(), token.text_range()));
    Some(StartTag {
        callee,
        written,
        name,
    })
}

fn attr_name(attr: &SyntaxNode) -> Option<emela_syntax::SyntaxToken> {
    attr.children_with_tokens()
        .filter_map(SyntaxElement::into_token)
        .find(|t| t.kind() == MARKUP_NAME)
}

/// The labelled parameters of `callee` with their types as shown: `[("on_click", "fn() -> ()")]`.
pub(crate) fn params(program: &TypedProgram, callee: DefId) -> Vec<(String, String)> {
    let Some(sig) = program.types.sigs.get(callee) else {
        return Vec::new();
    };
    let Ty::Fn(f) = &sig.scheme.ty else {
        return Vec::new();
    };
    let cons = &program.types.ty_table.cons;
    sig.labels
        .iter()
        .zip(&f.params)
        .filter_map(|(label, ty)| {
            Some((
                label.as_ref()?.to_string(),
                ty.display_with(cons, &sig.scheme.params).to_string(),
            ))
        })
        .collect()
}
