//! Expressions (spec 17.5), types (spec 17.4) and patterns (spec 17.6).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use emela_syntax::SyntaxKind::{self, *};
use emela_syntax::{SyntaxElement, SyntaxNode, SyntaxToken, rewrite};
use pretty::RcDoc;

use super::{
    Doc, HUGE, INDENT, Pieces, Printer, child_token, first_significant_token, has_newline_child,
    render, significant_children, text,
};
use crate::comments::{has_comments, has_comments_outside_blocks};

/// The parts of a block `{ ... }`. The caller decides whether to wrap it in a group.
pub(crate) struct BlockDoc {
    open: Doc,
    first_break: Doc,
    body: Doc,
    last_break: Doc,
    close: Doc,
    /// No statements and no comments: printed as `{}`.
    empty: bool,
    /// Nothing inside, but `{` has a trailing comment: printed as `{ # c⏎}`.
    comment_only: bool,
}

impl BlockDoc {
    /// With `force`, the block breaks even if the source had it on one line.
    pub(crate) fn assemble(&self, force: bool) -> Doc {
        if self.empty {
            return self.open.clone().append(self.close.clone());
        }
        if self.comment_only {
            // Two newlines in a row would make a blank line, so print only one.
            return self
                .open
                .clone()
                .append(RcDoc::hardline())
                .append(self.close.clone());
        }
        let (first, last) = if force {
            (RcDoc::hardline(), RcDoc::hardline())
        } else {
            (self.first_break.clone(), self.last_break.clone())
        };
        self.open
            .clone()
            .append(first.append(self.body.clone()).nest(INDENT))
            .append(last)
            .append(self.close.clone())
    }
}

/// The body of an anonymous function: a block, which an argument list may hug, or an
/// expression.
pub(crate) enum LambdaBody {
    Block(BlockDoc),
    Expr(Doc),
}

/// The parts of a match arm. Head and body are kept apart so that `->` can be aligned.
#[derive(Clone)]
struct ArmDoc {
    /// The separator from the previous arm, and leading comments.
    pre: Doc,
    head: Doc,
    /// Between the head and `->` when the arm is not aligned.
    gap: Doc,
    arrow: Doc,
    after_arrow: Doc,
    body: Doc,
    /// Widths of the head and body, if the arm may be aligned.
    widths: Option<(usize, usize)>,
}

/// Binding strength of a binary operator. A run of operators of equal strength is formatted as
/// one chain.
fn op_class(kind: SyntaxKind) -> u8 {
    match kind {
        PIPE_GT => 1,
        PIPE2 => 2,
        AMP2 => 3,
        EQ2 | NEQ | LT | LTEQ | GT | GTEQ => 4,
        PLUS | MINUS => 5,
        STAR | SLASH | PERCENT => 6,
        _ => 0,
    }
}

impl Printer {
    /// `expr match { ... }` and `expr escape { ... }`. When the left side is a pipe that breaks
    /// across lines, the keyword starts the next line so the arms do not hang off the last link.
    pub(super) fn arms_expr(&mut self, node: &SyntaxNode) -> Doc {
        let mut children = significant_children(node);
        let Some(first) = children.next() else {
            return RcDoc::nil();
        };
        let pipe = first.as_node().is_some_and(is_pipe);
        let lhs = self.element(&first);
        let mut rest = RcDoc::nil();
        let mut gap = None;
        for child in children {
            let space = self.space();
            if gap.is_none() {
                gap = Some(space);
            } else {
                rest = rest.append(space);
            }
            rest = rest.append(self.element(&child));
        }
        let gap = gap.unwrap_or_else(RcDoc::nil);
        if !pipe {
            return lhs.append(gap).append(rest);
        }
        let keyword = significant_children(node)
            .nth(1)
            .and_then(|e| e.into_token())
            .map_or(String::new(), |t| t.text().to_owned());
        let inline = lhs.clone().append(gap).append(rest.clone());
        let broken = lhs
            .clone()
            .append(RcDoc::hardline().append(rest).nest(INDENT));
        let width = self.width();
        // Whether the pipe breaks, by the column and the indentation of the left side. The left side
        // may hold arms of a pipe as well: each level would render the levels inside it twice, once
        // to ask this and once to print them.
        let answers = Rc::new(RefCell::new(HashMap::new()));
        RcDoc::column(move |col| {
            let (lhs, inline, broken, keyword, answers) = (
                lhs.clone(),
                inline.clone(),
                broken.clone(),
                keyword.clone(),
                answers.clone(),
            );
            RcDoc::nesting(move |indent| {
                let known = answers.borrow().get(&(col, indent)).copied();
                let broke = known.unwrap_or_else(|| {
                    // Render the left side where it stands, followed by the keyword, and see
                    // whether the pipe breaks.
                    let probe = text(&" ".repeat(col))
                        .append(lhs.clone())
                        .append(text(&format!(" {keyword} {{")))
                        .nest(indent as isize);
                    let link = " ".repeat(indent + INDENT as usize) + "|>";
                    let broke = render(&probe, width)
                        .lines()
                        .skip(1)
                        .any(|l| l.starts_with(&link));
                    answers.borrow_mut().insert((col, indent), broke);
                    broke
                });
                if broke {
                    broken.clone()
                } else {
                    inline.clone()
                }
            })
        })
    }

    /// A variant. Each attribute goes on its own line above the name (`@tag("open")⏎Open`).
    pub(super) fn variant(&mut self, node: &SyntaxNode) -> Doc {
        let mut out = Pieces::default();
        for child in significant_children(node) {
            let doc = match &child {
                rowan::NodeOrToken::Token(t) => self.tok(t),
                rowan::NodeOrToken::Node(n) => self.node(n),
            };
            out.push(doc);
            if child.kind() == ANNOTATION {
                out.push(self.hard());
            }
        }
        out.join()
    }

    /// Puts a space between children when `space(prev, cur)` is true.
    pub(super) fn seq(
        &mut self,
        node: &SyntaxNode,
        space: impl Fn(SyntaxKind, SyntaxKind) -> bool,
    ) -> Doc {
        let mut out = Pieces::default();
        let mut prev = None;
        for child in significant_children(node) {
            if let Some(p) = prev
                && space(p, child.kind())
            {
                out.push(self.space());
            }
            prev = Some(child.kind());
            let doc = match child {
                rowan::NodeOrToken::Token(t) => self.tok(&t),
                rowan::NodeOrToken::Node(n) => self.node(&n),
            };
            out.push(doc);
        }
        out.join()
    }

    /// For nodes the printer does not expect. Prints the source text as is and marks the
    /// comments inside as printed.
    pub(crate) fn verbatim(&mut self, node: &SyntaxNode) -> Doc {
        self.verbatim_dedented(node, 0)
    }

    /// [`Self::verbatim`], with up to `dedent` spaces removed from the start of every line after
    /// the first: the printer indents those lines again, so removing the indentation the source
    /// had keeps the output the same when it is formatted again.
    pub(crate) fn verbatim_dedented(&mut self, node: &SyntaxNode, dedent: usize) -> Doc {
        // The caller has already printed the leading `##` and newline, so start from the
        // first significant token.
        let Some(first) = first_significant_token(node) else {
            return RcDoc::nil();
        };
        let last = node.last_token();
        for token in node
            .descendants_with_tokens()
            .filter_map(|e| e.into_token())
        {
            self.take_leading(&token);
            // The trailing comment of the last token lies outside the node; it is printed below.
            if Some(&token) != last.as_ref() {
                self.comments.take_trailing(&token);
            }
        }
        let start = first.text_range().start() - node.text_range().start();
        let source = node.text().to_string();
        // The lines of a multiline string: their indentation is part of its value.
        let strings: Vec<rowan::TextRange> = node
            .descendants_with_tokens()
            .filter(|e| e.kind() == STRING_TEXT)
            .map(|e| e.text_range() - first.text_range().start())
            .collect();
        let mut out = Pieces::default();
        let mut at = rowan::TextSize::new(0);
        for (i, line) in source[usize::from(start)..].split('\n').enumerate() {
            let in_string = i > 0
                && strings
                    .iter()
                    .any(|s| s.contains(at - rowan::TextSize::new(1)));
            at += rowan::TextSize::of(line) + rowan::TextSize::new(1);
            // Only the CR of a CR LF is not part of the value of a string.
            let mut line = line.strip_suffix('\r').unwrap_or(line);
            if in_string {
                out.push(super::from_column_0(text(line)));
                continue;
            }
            if i > 0 {
                out.push(RcDoc::hardline());
                let spaces = line.len() - line.trim_start_matches(' ').len();
                line = &line[spaces.min(dedent)..];
            }
            out.push(text(line));
        }
        self.at_break = false;
        if let Some(last) = last {
            out.push(self.trailing(&last));
        }
        out.join()
    }

    /// `{ stmt NL ... }`. A one-line source (at most one statement) stays on one line while it
    /// fits.
    pub(crate) fn block(&mut self, node: &SyntaxNode) -> BlockDoc {
        let multi = has_newline_child(node);
        let open = match child_token(node, L_BRACE) {
            Some(t) => self.tok(&t),
            None => RcDoc::nil(),
        };
        // A trailing comment after `{` forces a newline here.
        let forced = self.pending;
        let first_break = self.brk(multi);
        let mut body = Pieces::default();
        let stmts: Vec<_> = node.children().collect();
        for (i, stmt) in stmts.iter().enumerate() {
            if i > 0 {
                body.push(self.hard());
            }
            if let Some(first) = first_significant_token(stmt) {
                body.push(self.leading_lines(&first, i == 0));
            }
            body.push(self.node(stmt));
        }
        let close_token = child_token(node, R_BRACE);
        let mut has_closing = false;
        if let Some(t) = &close_token {
            let items = self.take_leading(t);
            has_closing = items
                .iter()
                .any(|l| matches!(l, crate::comments::Leading::Comment(_)));
            body.push(self.closing_comments(items, !stmts.is_empty()));
        }
        let last_break = self.brk(multi);
        let close = match &close_token {
            Some(t) => self.tok(t),
            None => RcDoc::nil(),
        };
        BlockDoc {
            open,
            first_break,
            body: body.join(),
            last_break,
            close,
            empty: stmts.is_empty() && !has_closing && !forced,
            comment_only: stmts.is_empty() && !has_closing && forced,
        }
    }

    /// Arms of `match` and `escape`. One-line arms get their `->` aligned.
    pub(super) fn arm_list(&mut self, node: &SyntaxNode) -> Doc {
        let multi = has_newline_child(node);
        let open = match child_token(node, L_BRACE) {
            Some(t) => self.tok(&t),
            None => RcDoc::nil(),
        };
        let forced = self.pending;
        let first_break = self.brk(multi);
        let arms: Vec<_> = node.children().collect();
        let mut docs = Vec::with_capacity(arms.len());
        for (i, arm) in arms.iter().enumerate() {
            let mut pre = RcDoc::nil();
            if i > 0 {
                pre = pre.append(self.hard());
            }
            if let Some(first) = first_significant_token(arm) {
                pre = pre.append(self.leading_lines(&first, i == 0));
            }
            docs.push(self.arm(arm, pre));
        }
        let close_token = child_token(node, R_BRACE);
        let mut closing = RcDoc::nil();
        let mut has_closing = false;
        if let Some(t) = &close_token {
            let items = self.take_leading(t);
            has_closing = items
                .iter()
                .any(|l| matches!(l, crate::comments::Leading::Comment(_)));
            closing = self.closing_comments(items, !arms.is_empty());
        }
        let last_break = self.brk(multi);
        let close = match &close_token {
            Some(t) => self.tok(t),
            None => RcDoc::nil(),
        };
        if arms.is_empty() && !has_closing {
            // Even when `{` has a trailing comment, print only one newline.
            let inner = if forced {
                RcDoc::hardline()
            } else {
                RcDoc::nil()
            };
            return open.append(inner).append(close);
        }
        let width = self.width();
        let arms_doc = RcDoc::nesting(move |indent| aligned_arms(&docs, indent, width));
        open.append(first_break.append(arms_doc).append(closing).nest(INDENT))
            .append(last_break)
            .append(close)
            .group()
    }

    /// `"where" expr`. A guard written after `if` (E1406) is printed with `where`
    /// (`[fmt.block]`); the arm measures the printed head, so the `->` are aligned after the
    /// rewrite.
    pub(super) fn guard(&mut self, node: &SyntaxNode) -> Doc {
        let mut out = RcDoc::nil();
        for (i, child) in significant_children(node).enumerate() {
            if i > 0 {
                out = out.append(self.space());
            }
            let doc = match child {
                rowan::NodeOrToken::Token(t) if t.kind() == IF_KW => self.tok_as(&t, text("where")),
                rowan::NodeOrToken::Token(t) => self.tok(&t),
                rowan::NodeOrToken::Node(n) => self.node(&n),
            };
            out = out.append(doc);
        }
        out
    }

    /// `pattern [ "where" expr ] "->" expr`
    fn arm(&mut self, node: &SyntaxNode, pre: Doc) -> ArmDoc {
        let mut head = RcDoc::nil();
        let mut gap = RcDoc::nil();
        let mut arrow = RcDoc::nil();
        let mut after_arrow = RcDoc::nil();
        let mut body = RcDoc::nil();
        let mut seen_arrow = false;
        for child in significant_children(node) {
            match child {
                rowan::NodeOrToken::Token(t) if t.kind() == THIN_ARROW => {
                    gap = self.space();
                    arrow = self.tok(&t);
                    seen_arrow = true;
                }
                rowan::NodeOrToken::Token(t) => {
                    let doc = self.tok(&t);
                    head = head.append(doc);
                }
                rowan::NodeOrToken::Node(n) if seen_arrow => {
                    after_arrow = self.space();
                    body = self.node(&n);
                }
                rowan::NodeOrToken::Node(n) => {
                    if n.kind() == MATCH_GUARD {
                        head = head.append(self.space());
                    }
                    let doc = self.node(&n);
                    head = head.append(doc);
                }
            }
        }
        let widths = if has_comments(node) {
            None
        } else {
            Self::flat_width(&head).zip(Self::flat_width(&body))
        };
        ArmDoc {
            pre,
            head,
            gap,
            arrow,
            after_arrow,
            body,
            widths,
        }
    }

    /// `if c { a } else if d { b } else { c }`. All blocks share one group for their newlines,
    /// so if one breaks, all break.
    pub(super) fn if_chain(&mut self, node: &SyntaxNode) -> Doc {
        let mut out = RcDoc::nil();
        let mut nodes = 0;
        for child in significant_children(node) {
            match child {
                rowan::NodeOrToken::Token(t) if t.kind() == ELSE_KW => {
                    out = out.append(self.space());
                    out = out.append(self.tok(&t));
                    out = out.append(self.space());
                }
                rowan::NodeOrToken::Token(t) => {
                    out = out.append(self.tok(&t));
                    out = out.append(self.space());
                }
                rowan::NodeOrToken::Node(n) => {
                    nodes += 1;
                    let doc = match n.kind() {
                        _ if nodes == 1 => {
                            let cond = self.node(&n);
                            cond.append(self.space())
                        }
                        BLOCK_EXPR => self.block(&n).assemble(false),
                        IF_EXPR => self.if_chain(&n),
                        _ => self.node(&n),
                    };
                    out = out.append(doc);
                }
            }
        }
        out
    }

    /// `with A, B { ... }`, or, when the header does not fit, `with (` with one item per line and
    /// a trailing comma, closed by `) {` (`[fmt.wrap]`).
    ///
    /// Two or more items are laid out in one group whose parentheses and trailing comma are
    /// printed only when it breaks, so the header is on one line exactly when it fits up to `{`.
    /// A single item is printed without parentheses, and its own argument list breaks as a call,
    /// unless a comment in the source parentheses sits outside the item's own brackets: the
    /// parentheses are then kept, because the comment ends its line and a line break between
    /// the parts of a with outside parentheses ends the statement (`[lex.continuation]`).
    ///
    /// A `scoped with` (Experimental `scoped-with`, `[fmt.block]`) is laid out in the same way, with
    /// the end of the statement in place of the `{`. A comment at the end of its line is about the
    /// statement: it goes after the item list and does not break it.
    pub(super) fn with_expr(&mut self, node: &SyntaxNode) -> Doc {
        let mut scoped = None;
        let mut keyword = None;
        let mut open = None;
        let mut close = None;
        let mut items: Vec<(SyntaxNode, Option<SyntaxToken>)> = Vec::new();
        let mut body = None;
        // The formatter refuses a file with syntax errors, so the children are `scoped` in a
        // `scoped with`, `with`, an optional `(`, the items with their commas, an optional `)`, and
        // the body of a with.
        for child in significant_children(node) {
            match child {
                rowan::NodeOrToken::Token(t) => match t.kind() {
                    L_PAREN => open = Some(t),
                    R_PAREN => close = Some(t),
                    COMMA => {
                        if let Some(last) = items.last_mut() {
                            last.1 = Some(t);
                        }
                    }
                    LOWER_NAME => scoped = Some(t),
                    _ => keyword = Some(t),
                },
                rowan::NodeOrToken::Node(n) if n.kind() == BLOCK_EXPR => body = Some(n),
                rowan::NodeOrToken::Node(n) => items.push((n, None)),
            }
        }
        let parenthesized = items.len() > 1 || open.as_ref().is_some_and(comment_between_items);
        let at_end = match node.last_token() {
            Some(last) if body.is_none() => self.hold_trailing(&last),
            _ => Vec::new(),
        };

        let mut out = RcDoc::nil();
        for word in [scoped, keyword].into_iter().flatten() {
            out = out.append(self.tok(&word));
            out = out.append(self.space());
        }
        let header = if parenthesized {
            self.with_items_in_parens(open, items, close)
        } else {
            let mut doc = RcDoc::nil();
            if let Some(t) = &open {
                doc = doc.append(self.tok_as(t, RcDoc::nil()));
            }
            for (item, comma) in &items {
                doc = doc.append(self.node(item));
                if let Some(c) = comma {
                    doc = doc.append(self.tok_as(c, RcDoc::nil()));
                }
            }
            if let Some(t) = &close {
                doc = doc.append(self.tok_as(t, RcDoc::nil()));
            }
            doc
        };
        out = out.append(header);
        if let Some(body) = body {
            out = out.append(self.space());
            out = out.append(self.block(&body).assemble(false).group());
        }
        out.append(self.print_trailing(at_end))
    }

    /// The item list of a with as one group: `A, B` when it fits, otherwise `(`, one item per
    /// line with a trailing comma, and `)`. The parentheses are added when the source has none,
    /// and printed only when the group breaks.
    fn with_items_in_parens(
        &mut self,
        open: Option<SyntaxToken>,
        items: Vec<(SyntaxNode, Option<SyntaxToken>)>,
        close: Option<SyntaxToken>,
    ) -> Doc {
        let paren = |s: &str| text(s).flat_alt(RcDoc::nil());
        let open_doc = match &open {
            Some(t) => self.tok_as(t, paren("(")),
            None => paren("("),
        };
        let n = items.len();
        let mut inner = Pieces::default();
        for (i, (item, comma)) in items.iter().enumerate() {
            let brk = if i == 0 { self.line_() } else { self.line() };
            let lead = match first_significant_token(item) {
                Some(t) => self.leading_in_list(&t),
                None => RcDoc::nil(),
            };
            inner.push(brk);
            inner.push(lead);
            inner.push(self.node(item));
            let last = i + 1 == n;
            match (comma, last) {
                (Some(c), false) => inner.push(self.tok(c)),
                (Some(c), true) => inner.push(self.tok_as(c, paren(","))),
                // A comma cannot follow a trailing comment, which breaks the list anyway.
                (None, true) if self.pending => {}
                (None, true) => inner.push(paren(",")),
                (None, false) => {}
            }
        }
        if let Some(t) = &close {
            let items = self.take_leading(t);
            inner.push(self.closing_comments(items, n > 0));
            // A comment trailing the closing parenthesis ends the header's line, so it
            // belongs inside the parentheses: printed after `)`, the group could stay flat
            // without them and break only on the next format (#1671).
            let held = self.hold_trailing(t);
            inner.push(self.print_trailing(held));
        }
        let end = self.line_();
        let close_doc = match &close {
            Some(t) => self.tok_as(t, paren(")")),
            None => paren(")"),
        };
        open_doc
            .append(inner.join().nest(INDENT))
            .append(end)
            .append(close_doc)
            .group()
    }

    /// An anonymous function (`[fmt.closure]`), in parentheses where it is an operand.
    pub(super) fn lambda(&mut self, node: &SyntaxNode) -> Doc {
        let parens = rewrite::needs_parens(node);
        // A trailing comment at the end of the function goes after the closing parenthesis.
        let held = match node.last_token().filter(|_| parens) {
            Some(last) => self.hold_trailing(&last),
            None => Vec::new(),
        };
        let (head, body) = self.lambda_parts(node);
        let doc = match body {
            LambdaBody::Block(block) => head.append(block.assemble(false).group()),
            LambdaBody::Expr(expr) => head.append(expr),
        };
        if parens {
            let close = self.print_trailing(held);
            text("(").append(doc).append(")").append(close)
        } else {
            doc
        }
    }

    /// `(a || b)`, laid out as the parentheses the formatter adds around a chain of `||`.
    pub(super) fn paren_or_chain(&mut self, node: &SyntaxNode) -> Doc {
        let chain = paren_or_chain(node).expect("checked by the caller");
        let open = child_token(node, L_PAREN).map_or_else(RcDoc::nil, |t| self.tok(&t));
        let chain = self.node(&chain);
        // After a trailing comment, `)` already starts a line of its own.
        let close_breaks = self.pending;
        let close = child_token(node, R_PAREN).map_or_else(RcDoc::nil, |t| self.tok(&t));
        or_chain_in_parens(open, chain, close, close_breaks, false)
    }

    /// The parameter list and the space after it, and the body. The old form `fn(x) { ... }`
    /// (E1405) is printed in the new form. A body block written on one line with one expression
    /// loses its braces; any other block keeps them.
    fn lambda_parts(&mut self, node: &SyntaxNode) -> (Doc, LambdaBody) {
        let mut head = RcDoc::nil();
        let mut body = None;
        for child in significant_children(node) {
            match child {
                // The `fn` of the old form.
                rowan::NodeOrToken::Token(t) => head = head.append(self.tok_as(&t, RcDoc::nil())),
                rowan::NodeOrToken::Node(n) if n.kind() == PARAM_LIST => {
                    head = head.append(self.closure_params(&n));
                }
                rowan::NodeOrToken::Node(n) => {
                    head = head.append(self.space());
                    let stripped = strip_one_line_blocks(n.clone());
                    // The braces removed: a comment before `{` is printed before the body, and
                    // one after `}` after it.
                    let removed: Vec<SyntaxNode> = stripped
                        .ancestors()
                        .skip(1)
                        .take_while(|a| a != node)
                        .collect();
                    let mut before = RcDoc::nil();
                    for block in removed.iter().rev() {
                        if let Some(open) = child_token(block, L_BRACE) {
                            // In the old form, comments around the removed `{` would break
                            // the line after the new `|...|`; hold them with the parameter
                            // comments.
                            if node.first_token().is_some_and(|t| t.kind() == FN_KW) {
                                let leading = self.hold_leading(&open);
                                self.param_comments.extend(leading);
                                let held = self.hold_trailing(&open);
                                self.param_comments.extend(held);
                            }
                            before = before.append(self.tok_as(&open, RcDoc::nil()));
                        }
                    }
                    let mut printed = if stripped.kind() == BLOCK_EXPR {
                        LambdaBody::Block(self.block(&stripped))
                    } else {
                        LambdaBody::Expr(self.node(&stripped))
                    };
                    // Whether the body ended with a trailing comment of its own.
                    let after_body = self.pending;
                    let mut tail: Vec<String> = Vec::new();
                    let mut after = RcDoc::nil();
                    for block in &removed {
                        if let Some(close) = child_token(block, R_BRACE) {
                            // Trailings of the removed braces share the tail printing
                            // below when the body or the parameter list already ends
                            // with held comments: on one line they would merge into the
                            // preceding line comment.
                            if after_body || !self.param_comments.is_empty() {
                                let held = self.hold_trailing(&close);
                                tail.extend(held);
                            }
                            after = after.append(self.tok_as(&close, RcDoc::nil()));
                        }
                    }
                    // Comments held from the parameter list, and trailing ones of the
                    // removed braces, go after the body, in source order. One line
                    // comment per line; the first stays on the body's line when the body
                    // has no trailing comment of its own.
                    let mut held = std::mem::take(&mut self.param_comments);
                    held.extend(tail);
                    let mut tail_doc = Pieces::default();
                    for (i, comment) in held.iter().enumerate() {
                        if i == 0 && !after_body {
                            tail_doc.push(text(" "));
                        } else {
                            tail_doc.push(RcDoc::hardline());
                        }
                        tail_doc.push(text(comment));
                    }
                    let tail_doc = tail_doc.join();
                    if !held.is_empty() {
                        self.pending = true;
                    }
                    match &mut printed {
                        LambdaBody::Block(block) => {
                            block.open = before.append(block.open.clone());
                            block.close = block.close.clone().append(tail_doc).append(after);
                        }
                        LambdaBody::Expr(expr) => {
                            *expr = before.append(expr.clone()).append(tail_doc).append(after)
                        }
                    }
                    body = Some(printed);
                }
            }
        }
        let body = body.unwrap_or(LambdaBody::Expr(RcDoc::nil()));
        (head, body)
    }

    /// `|a, b|` or `||`, on one line: outside brackets a newline would end the statement. The
    /// brackets of the old form become `|`. A type with `|` outside brackets (only possible in
    /// the old form) is parenthesized, since there `|` closes the list.
    fn closure_params(&mut self, node: &SyntaxNode) -> Doc {
        let children: Vec<SyntaxElement> = significant_children(node).collect();
        let empty = !children.iter().any(|c| c.kind() == PARAM);
        let last_param = children.iter().rposition(|c| c.kind() == PARAM);
        let last = children.len().saturating_sub(1);
        // The old form `fn(...)` becomes `|...|`: a comment trailing its `(` or a comma
        // would force a newline inside the new list, which ends the statement outside
        // brackets (`[lex.continuation]`). Hold such comments for after the body (#1653).
        let old_form = children
            .iter()
            .find_map(|c| c.as_token())
            .is_some_and(|t| t.kind() == L_PAREN);
        let mut out = Pieces::default();
        for (i, child) in children.iter().enumerate() {
            match child {
                rowan::NodeOrToken::Token(t) => {
                    let closing = i == last && i > 0 && matches!(t.kind(), R_PAREN | PIPE);
                    let doc = match t.kind() {
                        COMMA if last_param.is_some_and(|p| i > p) => RcDoc::nil(),
                        COMMA => text(", "),
                        _ if closing && empty => RcDoc::nil(),
                        _ if closing => text("|"),
                        _ if empty => text("||"),
                        _ => text("|"),
                    };
                    if old_form {
                        // Leading and trailing comments of the list's own tokens would
                        // force line breaks inside the new list (see above).
                        let leading = self.hold_leading(t);
                        self.param_comments.extend(leading);
                        let held = self.hold_trailing(t);
                        self.param_comments.extend(held);
                        out.push(self.tok_as(t, doc));
                    } else if closing && empty {
                        // The second `|` of `| |`: printing it would consume the pending
                        // newline after a comment on the first `|`, and the space before
                        // the body would then indent it by one extra space (#1653). Print
                        // the comments around it here and leave the pending newline for
                        // that space, as with a single `||`.
                        let was_pending = self.pending;
                        let leading = self.hold_leading(t);
                        let trailing = self.hold_trailing(t);
                        let mut doc = Pieces::default();
                        for c in &leading {
                            doc.push(RcDoc::hardline());
                            doc.push(text(c));
                        }
                        for (i, c) in trailing.iter().enumerate() {
                            if i == 0 && leading.is_empty() && !was_pending {
                                doc.push(text(" "));
                            } else {
                                doc.push(RcDoc::hardline());
                            }
                            doc.push(text(c));
                        }
                        if was_pending || !leading.is_empty() || !trailing.is_empty() {
                            self.pending = true;
                        }
                        out.push(doc.join());
                    } else {
                        out.push(self.tok_as(t, doc));
                    }
                }
                rowan::NodeOrToken::Node(n) => out.push(self.closure_param(n, old_form)),
            }
        }
        out.join()
    }

    fn closure_param(&mut self, node: &SyntaxNode, hold_comments: bool) -> Doc {
        let mut out = RcDoc::nil();
        for child in significant_children(node) {
            match child {
                rowan::NodeOrToken::Token(t) => {
                    if hold_comments {
                        let leading = self.hold_leading(&t);
                        self.param_comments.extend(leading);
                        let held = self.hold_trailing(&t);
                        self.param_comments.extend(held);
                    }
                    if t.kind() == COLON {
                        out = out.append(self.tok(&t)).append(" ");
                    } else {
                        out = out.append(self.tok(&t));
                    }
                }
                rowan::NodeOrToken::Node(n) if pipe_outside_brackets(&n) => {
                    out = out.append("(").append(self.node(&n)).append(")");
                }
                rowan::NodeOrToken::Node(n) => out = out.append(self.node(&n)),
            }
        }
        out
    }

    pub(super) fn call(&mut self, node: &SyntaxNode) -> Doc {
        let mut out = RcDoc::nil();
        for child in significant_children(node) {
            let doc = match child {
                rowan::NodeOrToken::Token(t) => self.tok(&t),
                rowan::NodeOrToken::Node(n) if n.kind() == ARG_LIST => self.arg_list(&n),
                rowan::NodeOrToken::Node(n) => self.node(&n),
            };
            out = out.append(doc);
        }
        out
    }

    /// If the last argument is a lambda with a block, tries the hugging form that keeps the
    /// parenthesis open around its body (`f(xs, |x| {` ... `})`).
    fn arg_list(&mut self, node: &SyntaxNode) -> Doc {
        let args: Vec<_> = node.children().collect();
        let huggable = !has_comments_outside_blocks(node) && args.last().is_some_and(is_lambda_arg);
        if !huggable {
            return self.list(node, |p, n| p.node(n));
        }
        let mut hugged = None;
        let parts = self.list_parts(node, |p, n, last| {
            if !last {
                return p.node(n);
            }
            let (normal, hug) = p.lambda_arg(n);
            hugged = Some(hug);
            normal
        });
        let normal = parts.grouped();
        let Some(hugged) = hugged else { return normal };
        let (init, _) = parts.elements.split_at(parts.elements.len() - 1);
        if init.iter().any(|e| Self::flat_width(e).is_none()) {
            return normal;
        }
        let mut hug = Pieces::default();
        hug.push(parts.open.clone());
        for e in init {
            hug.push(e.clone());
            hug.push(text(" "));
        }
        hug.push(hugged);
        hug.push(parts.close.clone());
        let hug = hug.join();
        let flat = Self::flat_width(&normal);
        let head = Self::first_line_width(&hug);
        let width = self.width();
        RcDoc::column(move |col| {
            if flat.is_some_and(|w| col + w <= width) || col + head > width {
                normal.clone()
            } else {
                hug.clone()
            }
        })
    }

    /// Returns (the plain form, the hugging form) of the trailing lambda argument.
    fn lambda_arg(&mut self, node: &SyntaxNode) -> (Doc, Doc) {
        let mut prefix = RcDoc::nil();
        let mut lambda = node.clone();
        if node.kind() == NAMED_ARG {
            for child in significant_children(node) {
                match child {
                    rowan::NodeOrToken::Token(t) => prefix = prefix.append(self.tok(&t)),
                    rowan::NodeOrToken::Node(n) => {
                        prefix = prefix.append(self.space());
                        lambda = n;
                    }
                }
            }
        }
        let (head, body) = self.lambda_parts(&lambda);
        let head = prefix.append(head);
        match body {
            LambdaBody::Block(block) => (
                head.clone().append(block.assemble(false).group()),
                head.append(block.assemble(true)),
            ),
            // `is_lambda_arg` admits only a body printed as a block.
            LambdaBody::Expr(expr) => {
                let doc = head.append(expr);
                (doc.clone(), doc)
            }
        }
    }

    /// String interpolation. The contents never break by width; only forced newlines from
    /// comments and multiline blocks remain.
    pub(super) fn interp(&mut self, node: &SyntaxNode) -> Doc {
        // Hugging and arm alignment record the width at build time, so build the contents
        // with no width limit.
        let width = std::mem::replace(&mut self.width, HUGE);
        let doc = self.seq(node, |_, _| false);
        self.width = width;
        // A multiline string inside must not be re-indented, so do not freeze the shape.
        if node
            .descendants_with_tokens()
            .any(|e| e.kind() == TRIPLE_QUOTE)
        {
            return doc;
        }
        unbreakable(&doc)
    }

    /// The pieces of a multiline string `"""` are printed verbatim.
    pub(super) fn string(&mut self, node: &SyntaxNode) -> Doc {
        let multiline = child_token(node, TRIPLE_QUOTE).is_some();
        let mut out = Pieces::default();
        for child in significant_children(node) {
            let doc = match child {
                rowan::NodeOrToken::Token(t) if multiline => self.raw_tok(&t),
                rowan::NodeOrToken::Token(t) => self.tok(&t),
                rowan::NodeOrToken::Node(n) => self.node(&n),
            };
            out.push(doc);
        }
        out.join()
    }

    /// A chain of operators of equal strength. When it breaks, each operator starts a line,
    /// indented one level.
    ///
    /// Never break before `-`: a `-` at the start of a line is a unary minus that starts a new
    /// statement (spec 2.5). A pipe chain breaks entirely if the source had a newline before
    /// any of its `|>`.
    ///
    /// A `||` at the start of a line starts an anonymous function (`[lex.continuation]`), so a
    /// chain of `||` that breaks outside brackets is put in parentheses and broken inside them
    /// (`[fmt.wrap]`).
    pub(super) fn bin_chain(&mut self, node: &SyntaxNode) -> Doc {
        let class = bin_op(node).map_or(0, |t| op_class(t.kind()));
        // Left-associative, so collect the chain by following left children.
        let mut links = Vec::new();
        let mut cur = node.clone();
        let first = loop {
            let mut operands = cur.children();
            let (Some(lhs), Some(rhs), Some(op)) = (operands.next(), operands.next(), bin_op(&cur))
            else {
                return self.verbatim(node);
            };
            links.push((op, rhs));
            if lhs.kind() == BIN_EXPR && bin_op(&lhs).is_some_and(|t| op_class(t.kind()) == class) {
                cur = lhs;
            } else {
                break lhs;
            }
        };
        links.reverse();
        let pipe = class == op_class(PIPE_GT);
        let source_broken = pipe && links.iter().any(|(op, _)| newline_before(op));

        let first_doc = self.node(&first);
        let mut ops = Vec::with_capacity(links.len());
        let mut tail = RcDoc::nil();
        for (op, rhs) in &links {
            // Breaking before `-` is only safe inside parentheses. A line comment before it
            // keeps it at the start of a line.
            let brk = if op.kind() == MINUS && self.comments.has_leading_comment(op) {
                self.hard()
            } else if op.kind() == MINUS {
                self.space()
            } else {
                self.brk(source_broken)
            };
            let lead = self.leading_in_list(op);
            let op_doc = self.tok(op);
            let gap = self.space();
            let rhs_doc = self.node(rhs);
            let link = op_doc.append(gap).append(rhs_doc);
            tail = tail.append(brk).append(lead).append(link.clone());
            ops.push(link);
        }
        let normal = first_doc.clone().append(tail.nest(INDENT)).group();
        if class == op_class(PIPE2) && !inside_brackets(node) {
            // A trailing comment after the chain forces a newline after it. When the chain
            // cannot fit flat anyway, the added parentheses break around it and the newline
            // before the closing parenthesis already ends the comment's line, so the pending
            // newline is consumed here instead of breaking again after `)` (#1671).
            // `normal` starts after an indent, a pattern and `where ` on its line, which
            // the flat width does not count.
            if self.pending && Self::first_line_width(&normal) + 12 > self.width() {
                self.pending = false;
                return text("(")
                    .append(RcDoc::hardline().append(normal).nest(INDENT))
                    .append(RcDoc::hardline())
                    .append(text(")"));
            }
            return or_chain_in_parens(text("("), normal, text(")"), false, true);
        }
        // When a single pipe breaks only inside a hugged body (`xs |> List.map(|x| {`), do
        // not break the pipe if the first line fits.
        if pipe
            && !source_broken
            && ops.len() == 1
            && !has_comments_outside_blocks(node)
            && Self::flat_width(&normal).is_none()
        {
            let spaced = first_doc.clone().append(" ").append(ops[0].clone());
            let broken = first_doc.append(RcDoc::hardline().append(ops[0].clone()).nest(INDENT));
            let head = Self::first_line_width(&spaced);
            let width = self.width();
            return RcDoc::column(move |col| {
                if col + head <= width {
                    spaced.clone()
                } else {
                    broken.clone()
                }
            });
        }
        normal
    }
}

/// A chain of `||` that does not fit on its line, counting what follows it there (the
/// `-> body` of an arm, the `{` of an `if`), is written with `open` and `close` on lines of
/// their own around it (`[fmt.wrap]`); with `close_breaks`, `close` already starts a line
/// (after a trailing comment). Otherwise the chain is printed flat, alone when `added` (`open`
/// and `close` are the parentheses the formatter adds) or in its parentheses, so it never
/// breaks before a `||` outside them.
fn or_chain_in_parens(open: Doc, chain: Doc, close: Doc, close_breaks: bool, added: bool) -> Doc {
    let broken = open
        .clone()
        .append(RcDoc::hardline().append(chain.clone()).nest(INDENT));
    if close_breaks {
        // The newline in `close` would keep the group from ever fitting, so it stays outside.
        return broken.flat_alt(open.append(chain)).group().append(close);
    }
    let inline = if added {
        chain
    } else {
        open.append(chain).append(close.clone())
    };
    broken
        .append(RcDoc::hardline())
        .append(close)
        .flat_alt(inline)
        .group()
}

/// The chain of `||` that is the only thing in a PAREN_EXPR.
pub(super) fn paren_or_chain(node: &SyntaxNode) -> Option<SyntaxNode> {
    let mut inner = node.children();
    let (Some(only), None) = (inner.next(), inner.next()) else {
        return None;
    };
    (only.kind() == BIN_EXPR && bin_op(&only).is_some_and(|t| t.kind() == PIPE2)).then_some(only)
}

/// Arms with `->` aligned. `indent` is the arms' indentation.
///
/// Only arms that fit on one line are aligned. If alignment pushes any arm past the width, the
/// arm with the longest head is dropped from the alignment and it is retried.
fn aligned_arms(arms: &[ArmDoc], indent: usize, width: usize) -> Doc {
    // An arm that does not fit on one line even unaligned is never aligned: counting it
    // would make the retry below drop the widest heads instead (#1671).
    let mut aligned: Vec<bool> = arms
        .iter()
        .map(|a| a.widths.is_some_and(|(h, b)| indent + h + 4 + b <= width))
        .collect();
    let column = loop {
        let column = arms
            .iter()
            .zip(&aligned)
            .filter(|(_, on)| **on)
            .filter_map(|(a, _)| a.widths.map(|(h, _)| h))
            .max()
            .unwrap_or(0);
        let overflow = arms.iter().zip(&aligned).any(|(a, on)| {
            *on && a
                .widths
                .is_some_and(|(_, b)| indent + column + 4 + b > width)
        });
        if !overflow {
            break column;
        }
        // Drop the arm with the longest head (the later one on ties).
        let widest = arms
            .iter()
            .enumerate()
            .filter(|(i, _)| aligned[*i])
            .max_by_key(|(i, a)| (a.widths.map_or(0, |(h, _)| h), *i))
            .map(|(i, _)| i);
        match widest {
            Some(i) => aligned[i] = false,
            None => break 0,
        }
    };
    let mut out = Pieces::default();
    for (arm, on) in arms.iter().zip(aligned) {
        out.push(arm.pre.clone());
        out.push(arm.head.clone());
        out.push(match (on, arm.widths) {
            (true, Some((h, _))) => text(&" ".repeat(column - h + 1)),
            _ => arm.gap.clone(),
        });
        out.push(arm.arrow.clone());
        out.push(arm.after_arrow.clone());
        out.push(arm.body.clone());
    }
    out.join()
}

/// Freezes the shape rendered with no width limit. Forced newlines remain, and following lines
/// are indented relative to the current indentation.
pub(crate) fn unbreakable(doc: &Doc) -> Doc {
    let rendered = render(doc, HUGE);
    let mut out = Pieces::default();
    for (i, line) in rendered.split('\n').enumerate() {
        if i > 0 {
            out.push(RcDoc::hardline());
        }
        out.push(text(line));
    }
    out.join()
}

fn bin_op(node: &SyntaxNode) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| op_class(t.kind()) != 0)
}

/// Whether there is a newline in the trivia right before the token.
impl Printer {
    /// A uses clause in its canonical form (`[fmt.signature]`): `uses` and the set in braces.
    /// The old keyword `use` (E1404) is printed as `uses`, and a bare element gets braces
    /// (`uses Db` becomes `uses { Db }`). The formatter does not resolve names, so an effect and
    /// a set type parameter are treated alike.
    pub(super) fn uses_clause(&mut self, node: &SyntaxNode) -> Doc {
        let mut out = RcDoc::nil();
        for child in significant_children(node) {
            match child {
                rowan::NodeOrToken::Token(t) if matches!(t.kind(), USE_KW | LOWER_NAME) => {
                    out = out.append(self.tok_as(&t, text("uses")));
                }
                rowan::NodeOrToken::Node(set) if set.kind() == EFFECT_SET => {
                    out = out.append(self.space());
                    // `uses E` of a capability-bound type names one effect, without braces.
                    let bound = node
                        .parent()
                        .is_some_and(|p| matches!(p.kind(), TYPE_DECL | ENUM_DECL));
                    if bound && child_token(&set, L_BRACE).is_none() {
                        out = out.append(self.seq(&set, |_, _| true));
                    } else if child_token(&set, L_BRACE).is_some() {
                        out = out.append(self.node(&set));
                    } else {
                        // The same document as the braced set `{ X }` gives, so that the
                        // output reads back to itself at every width.
                        let brk = self.line();
                        let item = self.seq(&set, |_, _| true);
                        // A trailing comment on the element ends its line: a comma after
                        // it would become part of the comment (#1652, `[fmt.wrap]`). Checked
                        // before `line()` below consumes the pending newline.
                        let last_comma = if self.pending {
                            RcDoc::nil()
                        } else {
                            text(",").flat_alt(RcDoc::nil())
                        };
                        let end_break = self.line();
                        let parts = super::ListParts {
                            open: text("{"),
                            breaks: vec![brk],
                            elements: vec![item],
                            last_comma,
                            closing: RcDoc::nil(),
                            end_break,
                            close: text("}"),
                        };
                        out = out.append(parts.grouped());
                    }
                }
                other => out = out.append(self.element(&other)),
            }
        }
        out
    }
}

pub(crate) fn newline_before(token: &SyntaxToken) -> bool {
    let mut cur = token.prev_token();
    while let Some(t) = cur {
        match t.kind() {
            NEWLINE | NEWLINE_CONT => return true,
            k if k.is_trivia() => cur = t.prev_token(),
            _ => return false,
        }
    }
    false
}

/// A `|>` chain.
fn is_pipe(node: &SyntaxNode) -> bool {
    node.kind() == BIN_EXPR && bin_op(node).is_some_and(|t| t.kind() == PIPE_GT)
}

/// A lambda whose body is printed as a block, or a named argument whose value is one.
fn is_lambda_arg(node: &SyntaxNode) -> bool {
    let lambda = match node.kind() {
        LAMBDA_EXPR => Some(node.clone()),
        NAMED_ARG => node.children().find(|n| n.kind() == LAMBDA_EXPR),
        _ => None,
    };
    lambda.is_some_and(|l| {
        l.children()
            .find(|n| n.kind() != PARAM_LIST)
            .is_some_and(|body| strip_one_line_blocks(body).kind() == BLOCK_EXPR)
    })
}

/// The body of an anonymous function as printed: a block written on one line with one
/// expression is replaced by that expression, repeatedly (`|x| { { x } }` is `|x| x`), so that
/// formatting twice gives the same result.
pub(crate) fn strip_one_line_blocks(mut body: SyntaxNode) -> SyntaxNode {
    while body.kind() == BLOCK_EXPR
        && let Some(expr) = rewrite::single_line_expression(&body)
    {
        body = expr;
    }
    body
}

/// Whether a `|` of the type is outside any bracket inside it.
fn pipe_outside_brackets(ty: &SyntaxNode) -> bool {
    let mut depth = 0i32;
    for token in ty.descendants_with_tokens().filter_map(|e| e.into_token()) {
        match token.kind() {
            L_PAREN | L_BRACK | L_BRACE => depth += 1,
            R_PAREN | R_BRACK | R_BRACE => depth -= 1,
            PIPE if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// Whether a comment lies inside the parentheses that `open` starts around a with's item list,
/// outside the brackets of its items: one that is printed between the items, or between the
/// parts of an item (`log = # c` then `Console`).
fn comment_between_items(open: &SyntaxToken) -> bool {
    let mut depth = 0i32;
    let mut token = open.next_token();
    while let Some(t) = token {
        match t.kind() {
            L_PAREN | L_BRACK | L_BRACE | INTERP_START => depth += 1,
            // The `)` that closes the item list.
            R_PAREN | R_BRACK | R_BRACE | INTERP_END if depth == 0 => break,
            R_PAREN | R_BRACK | R_BRACE | INTERP_END => depth -= 1,
            COMMENT | DOC_COMMENT if depth == 0 => return true,
            _ => {}
        }
        token = t.next_token();
    }
    false
}

/// Whether a line break here continues the line by rule 2 of `[lex.continuation]`: the
/// innermost bracket around the node is `(`, `[` or an interpolation, not a block or arm list.
fn inside_brackets(node: &SyntaxNode) -> bool {
    for ancestor in node.ancestors().skip(1) {
        match ancestor.kind() {
            ARG_LIST | LOOP_PARAM_LIST | PAREN_EXPR | TUPLE_EXPR | LIST_EXPR | INTERP => {
                return true;
            }
            BLOCK_EXPR | MATCH_ARM_LIST | ROOT => return false,
            _ => {}
        }
    }
    false
}
