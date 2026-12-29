//! The opening tags of markup (experimental `markup`, `[lsp.hover]`, `[lsp.completion]`). An
//! attribute is a named argument of the fn of its tag, so hover and completion on the name of one
//! look at the parameters of that fn.

use emela_resolve::hir::{ExprKind, FnSig, Item, LocalId, RefTarget, Stmt};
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
    pub callee: RefTarget,
    /// The attributes written in the tag, also those after the cursor.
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
    // At the start of a name, that name, and not the space before it.
    let at = root.token_at_offset(offset);
    let token = (at.clone())
        .find(|t| t.kind() == MARKUP_NAME)
        .or_else(|| at.left_biased())?;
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
    let at_tag = |r: &&emela_resolve::hir::NameRef| {
        r.span.module == module && r.span.range == tag.text_range()
    };
    let callee = program.hir.refs.iter().find(at_tag)?.target;
    // While the tag is being written and has no end yet, the code after it is read as a part of it.
    // What comes after the first thing that cannot be in a tag is that code, not attributes.
    let tag_end = element
        .children_with_tokens()
        .filter(|e| matches!(e.kind(), ERROR_TOKEN | ERROR))
        .map(|e| e.text_range().start())
        .find(|&start| start >= offset)
        .unwrap_or(element.text_range().end());
    let written = element
        .children()
        .filter(|n| n.kind() == MARKUP_ATTR && n.text_range().start() < tag_end)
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

/// The signature as written of the fn that a tag names.
pub(crate) fn signature(program: &TypedProgram, callee: RefTarget) -> Option<&FnSig> {
    let hir = &program.hir;
    match callee {
        RefTarget::Def(def) => match hir.item(def)? {
            Item::Fn(item) => Some(&item.sig),
            _ => None,
        },
        RefTarget::Local(local) => local_fn(program, local),
        RefTarget::Module(_) => None,
    }
}

fn local_fn(program: &TypedProgram, local: LocalId) -> Option<&FnSig> {
    let hir = &program.hir;
    if hir.locals[local].kind != emela_resolve::hir::LocalKind::LocalFn {
        return None;
    }
    let blocks = hir.exprs.iter().filter_map(|(_, e)| match &e.kind {
        ExprKind::Block(block) => Some(block),
        _ => None,
    });
    blocks.flat_map(|b| &b.stmts).find_map(|stmt| match stmt {
        Stmt::LocalFn(f) if f.local == local => Some(&f.sig),
        _ => None,
    })
}

/// The labelled parameters of `callee` with their types as shown: `[("on_click", "fn() -> ()")]`.
pub(crate) fn params(program: &TypedProgram, callee: RefTarget) -> Vec<(String, String)> {
    let (labels, ty, type_params): (Vec<Option<String>>, _, _) = match callee {
        RefTarget::Def(def) => {
            let Some(sig) = program.types.sigs.get(def) else {
                return Vec::new();
            };
            let labels = sig.labels.iter().map(|l| l.as_ref().map(|l| l.to_string()));
            (labels.collect(), &sig.scheme.ty, sig.scheme.params.clone())
        }
        RefTarget::Local(local) => {
            let locals = &program.hir.locals;
            let (Some(sig), Some(ty)) = (local_fn(program, local), program.types.locals.get(local))
            else {
                return Vec::new();
            };
            let labels = sig
                .params
                .iter()
                .map(|p| Some(locals[p.local].name.to_string()));
            // The type parameters in its type are those of the fn around it.
            let span = locals[local].span;
            let around = crate::ide::hover::enclosing_def(program, span.module, span.range.start())
                .and_then(|def| program.types.sigs.get(def));
            let type_params = around.map(|sig| sig.scheme.params.clone());
            (labels.collect(), ty, type_params.unwrap_or_default())
        }
        RefTarget::Module(_) => return Vec::new(),
    };
    let Ty::Fn(f) = ty else {
        return Vec::new();
    };
    let cons = &program.types.ty_table.cons;
    labels
        .into_iter()
        .zip(&f.params)
        .filter_map(|(label, ty)| Some((label?, ty.display_with(cons, &type_params).to_string())))
        .collect()
}
