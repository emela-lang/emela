//! Markup in `.emelx` files (experimental, Project Calyx), desugared into calls.
//!
//! The desugaring only builds ordinary expressions; names resolve as written, and type
//! inference checks the result as it checks any call. Nothing here knows a library.
//!
//! - `<tag a="s" b={e} c>…</tag>` is `tag(a: || "s", b: || e, c: || c, children: [...])`. The
//!   tag and the attribute names are a lower name in scope and its parameter names.
//! - Every attribute value is a thunk (`|| value`), a string literal too, so that a parameter has
//!   one type however the attribute is written. A bare attribute `c` is short for `c={c}`, as
//!   `c:` is for `c: c` in a call.
//! - `<tag … />` passes no `children`. `<tag …></tag>` passes `children: []`.
//! - Each child is a thunk: an element `<x/>` is `|| x()`, a hole `{e}` is `|| e`, and text is
//!   `|| text("…")`, its `#{}` interpolations kept (`|| text("Count: #{n}")`). `text` is looked
//!   up in scope like a tag.
//! - Whitespace in text follows these rules: a line break and the whitespace around it are
//!   removed at the start and the end of a run of text and become one space inside it;
//!   whitespace without a line break is kept. A run that becomes empty is not a child.
//! - `<>…</>` is `fragment(children: [...])`.

use emela_syntax::SyntaxKind::*;
use emela_syntax::{SyntaxElement, SyntaxNode};
use rowan::{NodeOrToken, TextRange};
use smol_str::SmolStr;

use super::Lower;
use crate::hir::*;

/// The fn that a run of text is passed to.
const TEXT_FN: &str = "text";
/// The fn that a fragment is desugared to.
const FRAGMENT_FN: &str = "fragment";
/// The parameter that receives the children.
const CHILDREN: &str = "children";

impl Lower<'_, '_> {
    /// A MARKUP_ELEMENT or MARKUP_FRAGMENT.
    pub(super) fn markup(&mut self, node: &SyntaxNode) -> ExprId {
        let range = node.text_range();
        let tag = node
            .children_with_tokens()
            .filter_map(SyntaxElement::into_token)
            .find(|t| t.kind() == MARKUP_NAME);
        let callee = match &tag {
            Some(tag) => {
                let res = self.value(&SmolStr::new(tag.text()), tag.text_range(), LOWER_NAME);
                self.alloc_expr(ExprKind::Path(res), tag.text_range())
            }
            None => {
                // `<>`: the fragment fn, looked up at the opening `<>`.
                let start = range.start();
                let open =
                    TextRange::new(start, (start + rowan::TextSize::of("<>")).min(range.end()));
                let res = self.value(&SmolStr::new(FRAGMENT_FN), open, LOWER_NAME);
                self.alloc_expr(ExprKind::Path(res), open)
            }
        };

        let mut args = Vec::new();
        for attr in node.children().filter(|c| c.kind() == MARKUP_ATTR) {
            let Some(name) = attr
                .children_with_tokens()
                .filter_map(SyntaxElement::into_token)
                .find(|t| t.kind() == MARKUP_NAME)
            else {
                continue;
            };
            let label = Label {
                name: SmolStr::new(name.text()),
                span: self.span(name.text_range()),
            };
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
                    let parts = text_parts(&child);
                    if parts.is_empty() {
                        continue;
                    }
                    children.push(self.thunk(range, |this| this.text_call(parts, range)));
                }
                _ => {}
            }
        }
        children
    }

    /// `text("…")` for a run of text.
    fn text_call(&mut self, parts: Vec<RunPart>, range: TextRange) -> ExprId {
        let mut lowered: Vec<StrPart> = Vec::new();
        for part in parts {
            match part {
                RunPart::Text(text) => match lowered.last_mut() {
                    Some(StrPart::Text(prev)) => prev.push_str(&text),
                    _ => lowered.push(StrPart::Text(text)),
                },
                RunPart::Interp(node) => {
                    let e = self.child_expr(&node, 0);
                    lowered.push(StrPart::Interp(e));
                }
            }
        }
        let string = match lowered.as_slice() {
            [StrPart::Text(text)] => ExprKind::Lit(Literal::String(text.clone())),
            _ => ExprKind::Interpolated(lowered),
        };
        let string = self.alloc_expr(string, range);
        let res = self.value(&SmolStr::new(TEXT_FN), range, LOWER_NAME);
        let callee = self.alloc_expr(ExprKind::Path(res), range);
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

    /// The expression in a `{}` hole.
    fn hole_expr(&mut self, hole: &SyntaxNode) -> ExprId {
        self.child_expr(hole, 0)
    }

    /// `|| body`, an anonymous function without parameters spanning `range`.
    fn thunk(&mut self, range: TextRange, body: impl FnOnce(&mut Self) -> ExprId) -> ExprId {
        self.push_scope();
        let region = self.enter_region();
        let body = body(self);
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

enum RunPart {
    Text(String),
    Interp(SyntaxNode),
}

/// The text of a MARKUP_TEXT_RUN with its whitespace normalized (see the module doc), and its
/// interpolations. Empty if nothing but whitespace with a line break is left.
fn text_parts(run: &SyntaxNode) -> Vec<RunPart> {
    let elements: Vec<_> = run.children_with_tokens().collect();
    let count = elements.len();
    let mut parts = Vec::new();
    for (i, element) in elements.into_iter().enumerate() {
        match element {
            NodeOrToken::Token(t) if t.kind() == MARKUP_TEXT => {
                let text = normalize(t.text(), i == 0, i + 1 == count);
                if !text.is_empty() {
                    parts.push(RunPart::Text(text));
                }
            }
            NodeOrToken::Node(n) if n.kind() == INTERP => parts.push(RunPart::Interp(n)),
            _ => {}
        }
    }
    parts
}

/// Normalizes one piece of text. Lines are split at line breaks; whitespace next to a line
/// break is removed, lines left empty are dropped, and the rest are joined with one space. A
/// line break at the start of the first piece or at the end of the last piece leaves nothing;
/// one between a piece and an interpolation becomes a space.
fn normalize(text: &str, first: bool, last: bool) -> String {
    if !text.contains('\n') {
        return text.to_owned();
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let n = lines.len();
    let mut kept: Vec<&str> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let mut line = line.trim_end_matches('\r');
        if i > 0 {
            line = line.trim_start_matches([' ', '\t']);
        }
        if i + 1 < n {
            line = line.trim_end_matches([' ', '\t']);
        }
        if !line.is_empty() {
            kept.push(line);
        }
    }
    let mut out = kept.join(" ");
    // A line break next to an interpolation separates words.
    let starts_with_break = lines[0].trim_matches([' ', '\t', '\r']).is_empty();
    let ends_with_break = lines[n - 1].trim_matches([' ', '\t']).is_empty();
    if !first && starts_with_break {
        out.insert(0, ' ');
    }
    if !last && ends_with_break && !out.ends_with(' ') {
        out.push(' ');
    }
    if out.trim().is_empty() && (first || last) {
        return String::new();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn whitespace() {
        assert_eq!(normalize("hello world", true, true), "hello world");
        assert_eq!(normalize("\n    hello\n  ", true, true), "hello");
        assert_eq!(normalize("\n  a\n  b\n", true, true), "a b");
        assert_eq!(normalize("\n    Count: ", true, false), "Count: ");
        assert_eq!(normalize("\n  ", false, true), "");
        assert_eq!(normalize("\n  ", true, true), "");
        assert_eq!(normalize("\n  and\n  ", false, false), " and ");
    }
}
