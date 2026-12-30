//! Formats a syntax tree.
//!
//! The input is the lossless tree from `emela_syntax`. Comments and blank lines stay in the
//! tree, so the printer walks it instead of rebuilding a token stream. Line breaking is left to
//! `pretty` (Wadler-style).
//!
//! Files with syntax errors are not formatted: the contents of an ERROR node do not follow the
//! grammar, so reprinting them could break the file. The old effect clause (E1404), the old form
//! of an anonymous function (E1405) and a guard written after `if` (E1406) are not syntax errors
//! here: the parser reads the old clause into the tree of a uses clause, which the printer writes
//! in its canonical form, the old anonymous function is printed in the new form, and the guard is
//! printed with `where` (`[fmt.io]`, `[fmt.signature]`, `[fmt.closure]`, `[fmt.block]`). An
//! external function written with `uses {}` (W5001) is printed as a `pure fn` (`[fmt.signature]`).

mod comments;
mod printer;

use std::fmt;

use emela_syntax::ast::Expr;
use emela_syntax::{
    Diagnostic, DiagnosticCode, Parse, SyntaxFeatures, SyntaxKind, SyntaxNode, SyntaxToken,
};

pub const DEFAULT_WIDTH: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// The input has syntax errors. The diagnostics are those of `emela_syntax::parse`.
    Syntax(Vec<Diagnostic>),
    /// The output did not reproduce the input's tokens, or a comment was dropped. This is a
    /// formatter bug, so we stop rather than rewrite the input.
    Internal(String),
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FormatError::Syntax(diagnostics) => {
                let n = diagnostics.len();
                let plural = if n == 1 { "" } else { "s" };
                write!(
                    f,
                    "cannot format a file with syntax errors ({n} error{plural})"
                )
            }
            FormatError::Internal(message) => write!(f, "internal formatter error: {message}"),
        }
    }
}

impl std::error::Error for FormatError {}

pub fn format(src: &str) -> Result<String, FormatError> {
    format_with_width(src, DEFAULT_WIDTH)
}

/// `width` is a target for the display width of a line. Tokens that cannot fit (such as long
/// strings) exceed it.
pub fn format_with_width(src: &str, width: usize) -> Result<String, FormatError> {
    format_source(src, width, false)
}

/// Formats a `.emelx` file, which can have markup (experimental `markup`, `[fmt.markup]`).
pub fn format_markup(src: &str) -> Result<String, FormatError> {
    format_markup_with_width(src, DEFAULT_WIDTH)
}

/// [`format_markup`] with a target width ([`format_with_width`]).
pub fn format_markup_with_width(src: &str, width: usize) -> Result<String, FormatError> {
    format_source(src, width, true)
}

fn format_source(src: &str, width: usize, markup: bool) -> Result<String, FormatError> {
    let (parse, errors) = read(src, markup);
    if !errors.is_empty() {
        return Err(FormatError::Syntax(errors));
    }
    let root = parse.syntax();
    let mut printer = printer::Printer::new(&root, width);
    let doc = printer.root(&root);
    if printer.remaining_comments() != 0 {
        return Err(FormatError::Internal(format!(
            "{} comment(s) were not printed",
            printer.remaining_comments()
        )));
    }
    let out = finish(&printer::render(&doc, width), markup);
    // An output equal to an input without anything to rewrite was read above already.
    if out != src || !parse.diagnostics().is_empty() {
        verify(&root, &out, markup)?;
    }
    Ok(out)
}

/// Parses `src`, with the syntax errors that the formatter does not rewrite.
///
/// The output depends only on the input (`[fmt]`), so the formatter is not told whether the
/// features `ensure`, `dyn-handler` and `scoped-with` are enabled (`[intro.experimental]`). It reads
/// every file with `ensure`: `ensure` and `instead` are reserved words without it as well (`[kw.future]`), so a file
/// that has no syntax error without the feature has neither word, and has the same tree either way.
/// It reads every file with `scoped-with` for the same reason: a `scoped with` is a syntax error
/// without it.
/// `provide` is a reserved word with `dyn-handler` and a name without it (`[kw.reserved]`): the
/// reading without errors is taken, and when both have errors, the one with the fewest, whose errors
/// are those of what was meant. A source with a `dyn handler`, which is E1109 without the feature, is
/// meant to be read with it.
fn read(src: &str, markup: bool) -> (Parse, Vec<Diagnostic>) {
    let read_with = |dyn_handler| {
        let features = SyntaxFeatures {
            ensure: true,
            dyn_handler,
            scoped_with: true,
            default_arguments: true,
            markup,
        };
        let parse = emela_syntax::parse_with(src, features);
        let errors: Vec<Diagnostic> = (parse.diagnostics().iter())
            .filter(|d| !is_rewritten(d))
            .cloned()
            .collect();
        (parse, errors)
    };
    let with = read_with(true);
    if with.1.is_empty() {
        return with;
    }
    let without = read_with(false);
    let writes_disabled = (without.1.iter()).any(|d| d.code == DiagnosticCode::DisabledDynHandler);
    if !writes_disabled && without.1.len() < with.1.len() {
        without
    } else {
        with
    }
}

/// Strips trailing whitespace and ends the output with exactly one newline.
///
/// Whitespace before a newline inside a multiline string `"""` is part of the value, so it is
/// kept. After a CR of the value the newline is a CR LF: an LF alone would make a CR LF of the two,
/// and the CR would no longer be part of the value. In the text of markup, only that is stripped
/// which is not part of the value (`[fn.markup]`).
fn finish(rendered: &str, markup: bool) -> String {
    let mut in_string = std::collections::HashSet::new();
    let mut in_text = std::collections::HashSet::new();
    let features = SyntaxFeatures {
        markup,
        ..Default::default()
    };
    for token in emela_syntax::lex_with(rendered, features).tokens {
        let newlines = match token.kind {
            SyntaxKind::STRING_TEXT | SyntaxKind::TRIPLE_QUOTE => &mut in_string,
            SyntaxKind::MARKUP_TEXT => &mut in_text,
            _ => continue,
        };
        let start = usize::from(token.range.start());
        for (i, _) in rendered[token.range].match_indices('\n') {
            newlines.insert(start + i);
        }
    }
    let mut out = String::with_capacity(rendered.len());
    let mut offset = 0;
    for line in rendered.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        let newline_at = offset + body.len();
        offset += line.len();
        if in_string.contains(&newline_at) {
            out.push_str(body);
            if body.ends_with('\r') {
                out.push('\r');
            }
        } else if in_text.contains(&newline_at) {
            out.push_str(body.trim_end_matches([' ', '\t', '\r']));
        } else {
            out.push_str(body.trim_end());
        }
        out.push('\n');
    }
    let trimmed = out.trim_end_matches('\n').len();
    out.truncate(trimmed);
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Diagnostics of old forms that the formatter rewrites instead of refusing the file.
fn is_rewritten(diagnostic: &Diagnostic) -> bool {
    matches!(
        diagnostic.code,
        DiagnosticCode::OldUseClause | DiagnosticCode::OldLambda | DiagnosticCode::GuardAfterIf
    )
}

/// Checks that formatting did not change the meaning: the output must parse without errors, and
/// its tokens (`normalized_tokens`) and comments must match the input's.
fn verify(before: &SyntaxNode, out: &str, markup: bool) -> Result<(), FormatError> {
    let (parse, _) = read(out, markup);
    if let Some(d) = parse.diagnostics().first() {
        return Err(FormatError::Internal(format!(
            "the output has a syntax error: {} at {:?}",
            d.message, d.range
        )));
    }
    let after = parse.syntax();
    if normalized_tokens(before) != normalized_tokens(&after) {
        return Err(FormatError::Internal(
            "the output changed the tokens".into(),
        ));
    }
    if comment_texts(before) != comment_texts(&after) {
        return Err(FormatError::Internal(
            "the output changed the comments".into(),
        ));
    }
    Ok(())
}

/// The tokens that carry meaning, minus what formatting is allowed to change:
///
/// - trivia (whitespace, continuation newlines, comments)
/// - trailing commas in lists (a comma right before a closing bracket)
/// - statement-separating newlines right after a block's `{`, right before `}`, around commas,
///   and at the start and end of the input; consecutive newlines are collapsed into one
/// - newlines that do not separate anything (after an annotation, before `derive`, ...)
/// - the remaining newlines become `,` (enum variants and the like accept either)
/// - the form of an anonymous function (`[fmt.closure]`): its parameter list is `|`, the
///   parameters and `|` whichever form it was written in, a body block with one expression is
///   that expression, and the function is enclosed in markers instead of any parentheses around
///   it. The parentheses around a parameter type, and around a chain of `||` (`[fmt.wrap]`), are
///   dropped too: the formatter only adds them, and adding parentheses around a node does not
///   change what it means.
/// - the rewrites of `[fmt.signature]`: the keyword of a uses clause is `uses` (the old `use`
///   included), and its set is in braces; an external function written with `uses {}` is a `pure
///   fn` without the clause (W5001)
/// - the rewrite of `[fmt.block]`: the keyword of a guard is `where` (the old `if` included)
/// - the parentheses around the item list of a with, and a comma after its last item
///   (`[fmt.wrap]`): the formatter removes them where the header fits on one line and adds them
///   where it wraps, and they do not change what the with means (`[effect.with]`)
#[doc(hidden)]
pub fn normalized_tokens(root: &SyntaxNode) -> Vec<(SyntaxKind, String)> {
    use SyntaxKind::*;
    let mut tokens = Vec::new();
    meaningful_tokens(root, &mut tokens);
    let mut out: Vec<(SyntaxKind, String)> = Vec::new();
    for (i, (kind, text)) in tokens.iter().enumerate() {
        let next = tokens[i + 1..]
            .iter()
            .map(|(k, _)| *k)
            .find(|k| *k != NEWLINE);
        match kind {
            NEWLINE => {
                let prev = out.last().map(|(k, _)| *k);
                let drop = matches!(prev, None | Some(NEWLINE | L_BRACE | COMMA))
                    || matches!(next, None | Some(R_BRACE | COMMA));
                // A remaining newline counts as a `,` separator: enum variants and the like
                // accept either, and the formatter swaps one for the other.
                if !drop {
                    out.push((COMMA, ",".to_owned()));
                }
            }
            COMMA if matches!(next, Some(R_PAREN | R_BRACK | R_BRACE)) => {}
            _ => out.push((*kind, text.clone())),
        }
    }
    out
}

/// The tokens of `node` that carry meaning, in order, with the forms of anonymous functions made
/// one (see [`normalized_tokens`]).
fn meaningful_tokens(node: &SyntaxNode, out: &mut Vec<(SyntaxKind, String)>) {
    use SyntaxKind::*;
    for child in node.children_with_tokens() {
        match child {
            rowan::NodeOrToken::Token(t) => {
                if t.kind().is_trivia() || (t.kind() == NEWLINE && !separates(&t)) {
                    continue;
                }
                push_token(&t, out);
            }
            rowan::NodeOrToken::Node(n) => single_node_tokens(&n, out),
        }
    }
}

fn drops_parens(node: &SyntaxNode) -> bool {
    use SyntaxKind::*;
    let mut inner = node.children();
    let (Some(only), None) = (inner.next(), inner.next()) else {
        return false;
    };
    match node.kind() {
        PAREN_EXPR => {
            only.kind() == LAMBDA_EXPR
                || (only.kind() == BIN_EXPR
                    && only.children_with_tokens().any(|e| e.kind() == PIPE2))
        }
        // The type of a parameter of an anonymous function.
        _ => node.parent().is_some_and(|p| {
            p.kind() == PARAM
                && p.parent()
                    .and_then(|l| l.parent())
                    .is_some_and(|l| l.kind() == LAMBDA_EXPR)
        }),
    }
}

fn lambda_tokens(node: &SyntaxNode, out: &mut Vec<(SyntaxKind, String)>) {
    use SyntaxKind::*;
    out.push((LAMBDA_EXPR, "<".to_owned()));
    for child in node.children() {
        if child.kind() == PARAM_LIST {
            out.push((PIPE, "|".to_owned()));
            let params: Vec<SyntaxNode> = child.children().filter(|n| n.kind() == PARAM).collect();
            for (i, param) in params.iter().enumerate() {
                if i > 0 {
                    out.push((COMMA, ",".to_owned()));
                }
                meaningful_tokens(param, out);
            }
            out.push((PIPE, "|".to_owned()));
        } else {
            let mut body = child;
            while body.kind() == BLOCK_EXPR {
                let mut stmts = body.children().filter(|n| n.kind() != ERROR);
                match (stmts.next(), stmts.next()) {
                    (Some(only), None) if Expr::cast(only.clone()).is_some() => body = only,
                    _ => break,
                }
            }
            single_node_tokens(&body, out);
        }
    }
    out.push((LAMBDA_EXPR, ">".to_owned()));
}

/// The tokens of `node` itself, as [`meaningful_tokens`] gives those of its children.
fn single_node_tokens(node: &SyntaxNode, out: &mut Vec<(SyntaxKind, String)>) {
    match node.kind() {
        SyntaxKind::PAREN_EXPR | SyntaxKind::PAREN_TYPE if drops_parens(node) => {
            if let Some(inner) = node.children().next() {
                single_node_tokens(&inner, out);
            }
        }
        SyntaxKind::LAMBDA_EXPR => lambda_tokens(node, out),
        SyntaxKind::WITH_EXPR | SyntaxKind::SCOPED_WITH => with_tokens(node, out),
        SyntaxKind::FN_DECL => fn_tokens(node, out),
        SyntaxKind::MARKUP_TEXT_RUN => markup_text_tokens(node, out),
        _ => meaningful_tokens(node, out),
    }
}

/// The tokens of a fn declaration, with an external function written with `uses {}` as the `pure
/// fn` that the formatter writes (W5001, `[fmt.signature]`).
fn fn_tokens(node: &SyntaxNode, out: &mut Vec<(SyntaxKind, String)>) {
    let Some(clause) = emela_syntax::rewrite::uses_nothing_external(node) else {
        meaningful_tokens(node, out);
        return;
    };
    for child in node.children_with_tokens() {
        match child {
            rowan::NodeOrToken::Token(t) => {
                if t.kind().is_trivia() || (t.kind() == SyntaxKind::NEWLINE && !separates(&t)) {
                    continue;
                }
                if t.kind() == SyntaxKind::FN_KW {
                    out.push((SyntaxKind::LOWER_NAME, "pure".to_owned()));
                }
                push_token(&t, out);
            }
            rowan::NodeOrToken::Node(n) if n == clause => {}
            rowan::NodeOrToken::Node(n) => single_node_tokens(&n, out),
        }
    }
}

/// A run of the text of markup as its value (`emela_syntax::markup_text`): the formatter moves the
/// line breaks and the indentation of markup, which changes the white space of the text but not its
/// value. A run that leaves nothing (white space between two elements) gives no token.
fn markup_text_tokens(node: &SyntaxNode, out: &mut Vec<(SyntaxKind, String)>) {
    for part in emela_syntax::markup_text(node) {
        match part {
            emela_syntax::MarkupText::Text(value) => out.push((SyntaxKind::MARKUP_TEXT, value)),
            emela_syntax::MarkupText::Interpolation(n) => single_node_tokens(&n, out),
        }
    }
}

/// The tokens of a with or a `scoped with` without the parentheses around its item list and without
/// a comma after its last item (see [`normalized_tokens`]).
fn with_tokens(node: &SyntaxNode, out: &mut Vec<(SyntaxKind, String)>) {
    use SyntaxKind::*;
    let children: Vec<_> = node
        .children_with_tokens()
        .filter(|e| !e.kind().is_trivia())
        .collect();
    for (i, child) in children.iter().enumerate() {
        let next = children.get(i + 1).map(|e| e.kind());
        match child {
            rowan::NodeOrToken::Token(t) if matches!(t.kind(), L_PAREN | R_PAREN) => {}
            rowan::NodeOrToken::Token(t)
                if t.kind() == COMMA && matches!(next, None | Some(R_PAREN | BLOCK_EXPR)) => {}
            rowan::NodeOrToken::Token(t) => push_token(t, out),
            rowan::NodeOrToken::Node(n) => single_node_tokens(n, out),
        }
    }
}

/// Adds a token as `normalized_tokens` compares it: `(kind, text)`, with the uses clause in its
/// canonical form. The keyword becomes `uses`, and a set without braces gets them around its
/// first and last tokens. The keyword of a guard becomes `where`.
fn push_token(token: &SyntaxToken, out: &mut Vec<(SyntaxKind, String)>) {
    use SyntaxKind::*;
    let within = |kind| token.parent().is_some_and(|p| p.kind() == kind);
    if token.kind() == IF_KW && within(MATCH_GUARD) {
        out.push((WHERE_KW, "where".to_owned()));
        return;
    }
    if token.kind() == USE_KW && within(USES_CLAUSE) {
        out.push((LOWER_NAME, "uses".to_owned()));
        return;
    }
    // A `\r\n` inside a multiline string compares equal to `\n`.
    let text = match token.text() {
        text if text.contains('\r') => text.replace("\r\n", "\n"),
        text => text.to_owned(),
    };
    let set = token
        .parent_ancestors()
        .find(|n| n.kind() == EFFECT_SET)
        .filter(|set| set.parent().is_some_and(|p| p.kind() == USES_CLAUSE))
        .filter(|set| !set.children_with_tokens().any(|e| e.kind() == L_BRACE));
    let Some(set) = set else {
        out.push((token.kind(), text));
        return;
    };
    let significant = |t: &SyntaxToken| !t.kind().is_trivia() && t.kind() != NEWLINE;
    let tokens: Vec<SyntaxToken> = set
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(significant)
        .collect();
    if tokens.first() == Some(token) {
        out.push((L_BRACE, "{".to_owned()));
    }
    out.push((token.kind(), text));
    if tokens.last() == Some(token) {
        out.push((R_BRACE, "}".to_owned()));
    }
}

/// Only newlines in a file, block, arm list or declaration body separate anything. The parser
/// skips newlines after an annotation, before `derive` and inside an effect set.
fn separates(newline: &SyntaxToken) -> bool {
    use SyntaxKind::*;
    newline.parent().is_some_and(|p| {
        matches!(
            p.kind(),
            ROOT | BLOCK_EXPR | MATCH_ARM_LIST | ITEM_LIST | VARIANT_LIST
        )
    })
}

/// Comment texts, with trailing whitespace removed.
#[doc(hidden)]
pub fn comment_texts(root: &SyntaxNode) -> Vec<String> {
    root.descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| matches!(t.kind(), SyntaxKind::COMMENT | SyntaxKind::DOC_COMMENT))
        .map(|t| t.text().trim_end().to_owned())
        .collect()
}

#[cfg(test)]
mod verification;
