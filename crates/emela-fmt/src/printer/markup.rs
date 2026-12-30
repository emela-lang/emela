//! Markup (experimental `markup`, `[fmt.markup]`).
//!
//! The value of the text of markup depends on its whitespace only where the whitespace has no line
//! break (`emela_syntax::markup_text`): whitespace with a line break is removed at the ends of a
//! run and is one space inside it. So the printer moves only the line breaks the source already
//! has, and re-indents the lines between them; it never adds a line break next to text.
//!
//! - An opening tag is `<name a="x" b={e}>` on one line, or, when it does not fit, one attribute
//!   per line with `>` (or `/>`) on a line of its own.
//! - Children without a line break in their text stay on the line of the tags.
//! - Otherwise each line of the children is a line of its own, indented one level. A line break
//!   right after the opening tag, or right before the closing tag, is kept only if the source
//!   had one there.
//! - A hole with only comments has the first one right after its `{`, each further one on a line of
//!   its own, and its `}` on a line of its own, since a comment ends with its line.
//! - An element with a comment next to an expression is printed as it was written, re-indented.

use emela_syntax::SyntaxKind::*;
use emela_syntax::SyntaxNode;
use pretty::RcDoc;

use super::{Doc, INDENT, Printer, text};

impl Printer {
    pub(super) fn markup(&mut self, node: &SyntaxNode) -> Doc {
        // The comments before the element.
        let before = match node.first_token() {
            Some(first) => self.tok_as(&first, RcDoc::nil()),
            None => RcDoc::nil(),
        };
        if has_comment_in_code(node) {
            let dedent = line_indent(node);
            return before.append(self.verbatim_dedented(node, dedent));
        }
        let name = node
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == MARKUP_NAME)
            .map(|t| t.text().to_owned())
            .unwrap_or_default();
        let mut attrs = RcDoc::nil();
        let mut has_attrs = false;
        for attr in node.children().filter(|n| n.kind() == MARKUP_ATTR) {
            let doc = self.markup_attr(&attr);
            attrs = attrs.append(RcDoc::line()).append(doc);
            has_attrs = true;
        }
        let open = before
            .append(text("<"))
            .append(text(&name))
            .append(attrs.nest(INDENT));
        let self_closing = node
            .children_with_tokens()
            .any(|e| e.kind() == MARKUP_SLASH_R_ANGLE);
        // A tag without attributes has nothing to break.
        let (space, none) = if has_attrs {
            (RcDoc::line(), RcDoc::line_())
        } else {
            (text(" "), RcDoc::nil())
        };
        let doc = if self_closing {
            open.append(space).append(text("/>")).group()
        } else {
            let open = open.append(none).append(text(">")).group();
            let children = self.markup_children(node);
            open.append(children)
                .append(text("</"))
                .append(text(&name))
                .append(text(">"))
        };
        self.at_break = false;
        match node.last_token() {
            Some(last) => {
                let comments = self.hold_trailing(&last);
                doc.append(self.print_trailing(comments))
            }
            None => doc,
        }
    }

    fn markup_attr(&mut self, attr: &SyntaxNode) -> Doc {
        let name = attr
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == MARKUP_NAME)
            .map(|t| t.text().to_owned())
            .unwrap_or_default();
        match attr.children().next() {
            Some(value) => {
                let value = self.node(&value);
                text(&name).append(text("=")).append(value)
            }
            None => text(&name),
        }
    }

    /// `{e}`: the expression as anywhere else. Or a hole with only comments.
    pub(super) fn markup_hole(&mut self, hole: &SyntaxNode) -> Doc {
        if let Some(expr) = hole.children().next() {
            return text("{").append(self.node(&expr)).append(text("}"));
        }
        let mut comments = Vec::new();
        for token in hole.children_with_tokens().filter_map(|e| e.into_token()) {
            match token.kind() {
                COMMENT | DOC_COMMENT => comments.push(token.text().trim_end().to_owned()),
                // They are printed here, not with the braces.
                _ => {
                    self.take_leading(&token);
                    self.hold_trailing(&token);
                }
            }
        }
        let comments = RcDoc::intersperse(comments.iter().map(|c| text(c)), RcDoc::hardline());
        text("{")
            .append(comments.nest(INDENT))
            .append(RcDoc::hardline())
            .append(text("}"))
    }

    fn markup_children(&mut self, node: &SyntaxNode) -> Doc {
        let kids: Vec<SyntaxNode> = node
            .children()
            .filter(|n| {
                matches!(
                    n.kind(),
                    MARKUP_TEXT_RUN | MARKUP_HOLE | MARKUP_ELEMENT | MARKUP_FRAGMENT
                )
            })
            .collect();
        let texts = |n: &SyntaxNode| -> Vec<String> {
            n.children_with_tokens()
                .filter_map(|e| e.into_token())
                .filter(|t| t.kind() == MARKUP_TEXT)
                .map(|t| t.text().to_owned())
                .collect()
        };
        let broken = kids
            .iter()
            .filter(|k| k.kind() == MARKUP_TEXT_RUN)
            .any(|k| texts(k).iter().any(|t| t.contains('\n')));
        if !broken {
            let mut out = RcDoc::nil();
            for kid in &kids {
                let doc = self.markup_child_inline(kid);
                out = out.append(doc);
            }
            return out;
        }
        // Whether the source breaks the line before the first child, and after the last one.
        let source: String = kids.iter().map(|k| k.text().to_string()).collect();
        let space = [' ', '\t', '\r', '\n'];
        let lead = &source[..source.len() - source.trim_start_matches(space).len()];
        let trail = &source[source.trim_end_matches(space).len()..];
        let (lead_break, trail_break) = (lead.contains('\n'), trail.contains('\n'));

        let mut lines: Vec<Doc> = Vec::new();
        let mut line = RcDoc::nil();
        let mut empty = true;
        for kid in &kids {
            if kid.kind() != MARKUP_TEXT_RUN {
                let doc = self.node(kid);
                line = line.append(doc);
                empty = false;
                continue;
            }
            for element in kid.children_with_tokens() {
                match element {
                    rowan::NodeOrToken::Token(t) if t.kind() == MARKUP_TEXT => {
                        let parts: Vec<&str> = t.text().split('\n').collect();
                        for (i, part) in parts.iter().enumerate() {
                            if i > 0 {
                                if !empty {
                                    lines.push(std::mem::replace(&mut line, RcDoc::nil()));
                                }
                                line = RcDoc::nil();
                                empty = true;
                            }
                            // A `\r` with no line break in its white space is text.
                            let mut part = *part;
                            if i > 0 {
                                part = part.trim_start_matches([' ', '\t', '\r']);
                            }
                            if i + 1 < parts.len() {
                                part = part.trim_end_matches([' ', '\t', '\r']);
                            }
                            if !part.is_empty() {
                                line = line.append(text(part));
                                empty = false;
                            }
                        }
                    }
                    rowan::NodeOrToken::Token(_) => {}
                    rowan::NodeOrToken::Node(n) => {
                        let doc = self.node(&n);
                        line = line.append(doc);
                        empty = false;
                    }
                }
            }
        }
        if !empty {
            lines.push(line);
        }
        let mut body = RcDoc::nil();
        for (i, line) in lines.into_iter().enumerate() {
            if i > 0 || lead_break {
                body = body.append(RcDoc::hardline());
            }
            body = body.append(line);
        }
        let mut out = body.nest(INDENT);
        if trail_break {
            out = out.append(RcDoc::hardline());
        }
        out
    }

    /// A child on the line of its tags: text as written.
    fn markup_child_inline(&mut self, kid: &SyntaxNode) -> Doc {
        if kid.kind() != MARKUP_TEXT_RUN {
            return self.node(kid);
        }
        let mut out = RcDoc::nil();
        for element in kid.children_with_tokens() {
            let doc = match element {
                rowan::NodeOrToken::Token(t) if t.kind() == MARKUP_TEXT => text(t.text()),
                rowan::NodeOrToken::Token(_) => RcDoc::nil(),
                rowan::NodeOrToken::Node(n) => self.node(&n),
            };
            out = out.append(doc);
        }
        out
    }
}

/// Whether an element has a comment inside that is not in a hole with only comments.
fn has_comment_in_code(element: &SyntaxNode) -> bool {
    (element.descendants_with_tokens())
        .filter(|e| matches!(e.kind(), COMMENT | DOC_COMMENT))
        .any(|comment| {
            comment
                .parent()
                .is_none_or(|p| p.kind() != MARKUP_HOLE || p.children().next().is_some())
        })
}

/// The number of spaces that start the source line on which `node` starts.
fn line_indent(node: &SyntaxNode) -> usize {
    let mut spaces = 0;
    let mut token = node.first_token();
    while let Some(before) = token.and_then(|t| t.prev_token()) {
        let text = before.text();
        let line = text.rfind('\n').map_or(text, |i| &text[i + 1..]);
        let start = line.len() - line.trim_start_matches(' ').len();
        spaces = if start == line.len() {
            start + spaces
        } else {
            start
        };
        if line.len() < text.len() {
            break;
        }
        token = Some(before);
    }
    spaces
}
