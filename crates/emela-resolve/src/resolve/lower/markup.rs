//! Markup in `.emelx` files (experimental `markup`, `[fn.markup]`), rewritten into calls.
//!
//! The rewriting only builds ordinary expressions; names resolve as written, and type
//! inference checks the result as it checks any call. Nothing here knows a library.
//!
//! - `<tag a="s" b={e} c>…</tag>` is `tag(a: || "s", b: || e, c: || c, children: [...])`. An
//!   attribute without a value, `c`, is short for `c={c}`, as `c:` is for `c: c` in a call.
//! - `<tag … />` passes no `children`. `<tag …></tag>` passes `children: []`.
//! - Each child is an anonymous function: an element `<x/>` is `|| x()`, a hole `{e}` is `|| e`, and
//!   a run of text is `|| text("…")`, with its `#{}` (`|| text("Count: #{n}")`). The value of a run
//!   is that of [`emela_syntax::markup_text`].
//! - `<>…</>` is `fragment(children: [...])`.

use emela_syntax::SyntaxKind::*;
use emela_syntax::{MarkupText, SyntaxElement, SyntaxNode, SyntaxToken, markup_text};
use rowan::TextRange;
use smol_str::SmolStr;

use super::Lower;
use crate::hir::*;

/// The fn that a run of text is passed to.
const TEXT_FN: &str = "text";
/// The fn that a fragment is desugared to.
const FRAGMENT_FN: &str = "fragment";
/// The parameter that receives the children.
const CHILDREN: &str = "children";

/// The name of a tag, of a closing tag or of an attribute.
fn markup_name(node: &SyntaxNode) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(SyntaxElement::into_token)
        .find(|t| t.kind() == MARKUP_NAME)
}

impl Lower<'_, '_> {
    /// A MARKUP_ELEMENT or MARKUP_FRAGMENT.
    pub(super) fn markup(&mut self, node: &SyntaxNode) -> ExprId {
        let range = node.text_range();
        let callee = match markup_name(node) {
            Some(tag) => {
                let (res, callee) = self.name_expr(&SmolStr::new(tag.text()), tag.text_range());
                // The closing tag names the same fn, so navigation and rename reach it too.
                let close = (node.children())
                    .find(|c| c.kind() == MARKUP_CLOSE)
                    .and_then(|c| markup_name(&c))
                    .filter(|t| t.text() == tag.text());
                let target = match res {
                    Res::Def(def) => Some(RefTarget::Def(def)),
                    Res::Local(local) => Some(RefTarget::Local(local)),
                    Res::Err => None,
                };
                if let (Some(close), Some(target)) = (close, target) {
                    self.refer(close.text_range(), target);
                }
                callee
            }
            None => {
                // `<>`: the fragment fn, looked up at the opening `<>`.
                let start = range.start();
                let open =
                    TextRange::new(start, (start + rowan::TextSize::of("<>")).min(range.end()));
                self.implicit_value(FRAGMENT_FN, open)
            }
        };

        let mut args = Vec::new();
        for attr in node.children().filter(|c| c.kind() == MARKUP_ATTR) {
            let Some(name) = markup_name(&attr) else {
                continue;
            };
            let label = Label {
                name: SmolStr::new(name.text()),
                span: self.span(name.text_range()),
            };
            let callee = match self.r.expr(callee).kind {
                ExprKind::Path(Res::Def(def)) => Some(RefTarget::Def(def)),
                ExprKind::Path(Res::Local(local)) => Some(RefTarget::Local(local)),
                _ => None,
            };
            if let Some(callee) = callee {
                self.r.program.markup_attributes.push(MarkupAttribute {
                    callee,
                    name: label.name.clone(),
                    span: label.span,
                    punned: attr.children().next().is_none(),
                });
            }
            let attr_range = attr.text_range();
            let value = self.thunk(attr_range, |this| {
                if let Some(string) = attr.children().find(|c| c.kind() == STRING) {
                    this.expr(&string)
                } else if let Some(hole) = attr.children().find(|c| c.kind() == MARKUP_HOLE) {
                    this.hole_expr(&hole)
                } else {
                    this.punned_value(&label.name, name.text_range())
                }
            });
            args.push(Arg {
                label: Some(label),
                value,
                punned: false,
            });
        }

        let self_closing = node
            .children_with_tokens()
            .any(|e| e.kind() == MARKUP_SLASH_R_ANGLE);
        if !self_closing {
            let children = self.markup_children(node);
            let list_range = node
                .children()
                .find(|c| c.kind() == MARKUP_CLOSE)
                .map_or(range, |c| c.text_range());
            let list = self.alloc_expr(
                ExprKind::List {
                    elems: children,
                    rest: None,
                },
                list_range,
            );
            args.push(Arg {
                label: Some(Label {
                    name: SmolStr::new(CHILDREN),
                    span: self.span(list_range),
                }),
                value: list,
                punned: false,
            });
        }
        self.alloc_expr(ExprKind::Call { callee, args }, range)
    }

    /// The children of an element, each a thunk.
    fn markup_children(&mut self, node: &SyntaxNode) -> Vec<ExprId> {
        let mut children = Vec::new();
        for child in node.children() {
            let range = child.text_range();
            match child.kind() {
                MARKUP_ELEMENT | MARKUP_FRAGMENT => {
                    children.push(self.thunk(range, |this| this.markup(&child)));
                }
                MARKUP_HOLE => {
                    children.push(self.thunk(range, |this| this.hole_expr(&child)));
                }
                MARKUP_TEXT_RUN => {
                    let parts = markup_text(&child);
                    if !parts.is_empty() {
                        children.push(self.thunk(range, |this| this.text_call(parts, range)));
                    }
                }
                _ => {}
            }
        }
        children
    }

    /// `text("…")` for a run of text.
    fn text_call(&mut self, parts: Vec<MarkupText>, range: TextRange) -> ExprId {
        let lowered: Vec<StrPart> = parts
            .into_iter()
            .map(|part| match part {
                MarkupText::Text(text) => StrPart::Text(text),
                MarkupText::Interpolation(node) => StrPart::Interp(self.child_expr(&node, 0)),
            })
            .collect();
        let string = match lowered.as_slice() {
            [StrPart::Text(text)] => ExprKind::Lit(Literal::String(text.clone())),
            _ => ExprKind::Interpolated(lowered),
        };
        let string = self.alloc_expr(string, range);
        let callee = self.implicit_value(TEXT_FN, range);
        self.alloc_expr(
            ExprKind::Call {
                callee,
                args: vec![Arg {
                    label: None,
                    value: string,
                    punned: false,
                }],
            },
            range,
        )
    }

    /// Looks up a name the markup implies but does not write (`text`, `fragment`). It is not
    /// recorded as a reference: its range is not the name, so renaming would overwrite the text.
    fn implicit_value(&mut self, name: &str, range: TextRange) -> ExprId {
        let refs = self.r.program.refs.len();
        let (_, value) = self.name_expr(&SmolStr::new(name), range);
        self.r.program.refs.truncate(refs);
        value
    }

    /// The expression in a `{}` hole.
    fn hole_expr(&mut self, hole: &SyntaxNode) -> ExprId {
        self.child_expr(hole, 0)
    }

    /// `|| body`, an anonymous function without parameters spanning `range`.
    fn thunk(&mut self, range: TextRange, body: impl FnOnce(&mut Self) -> ExprId) -> ExprId {
        self.push_scope();
        let region = self.enter_region();
        let body = self.in_function(body);
        self.region = region;
        self.pop_scope();
        self.alloc_expr(
            ExprKind::Lambda {
                params: Vec::new(),
                body,
            },
            range,
        )
    }
}
