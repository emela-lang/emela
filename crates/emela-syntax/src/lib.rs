//! Lexer, parser and lossless syntax tree, including error recovery.
//!
//! The tree is a rowan green/red tree. Whitespace, newlines and comments stay in it as tokens.

pub mod ast;
mod diagnostic;
mod lexer;
mod parser;
pub mod rewrite;
mod syntax_kind;
mod validation;

use std::fmt::Write;

use rowan::{GreenNode, NodeOrToken};

pub use diagnostic::{Diagnostic, DiagnosticCode};
pub use lexer::{Lexed, Token, lex, lex_markup};
pub use syntax_kind::SyntaxKind;
pub use validation::loop_init_type_help;

/// A tree can be built for any input, and its text always equals the input.
#[derive(Debug, Clone)]
pub struct Parse {
    green: GreenNode,
    diagnostics: Vec<Diagnostic>,
    warnings: Vec<Diagnostic>,
}

impl Parse {
    pub fn syntax(&self) -> SyntaxNode {
        SyntaxNode::new_root(self.green.clone())
    }

    pub fn tree(&self) -> ast::SourceFile {
        ast::AstNode::cast(self.syntax()).expect("the root is always ROOT")
    }

    /// The syntax errors. Lexer diagnostics come first, then parser diagnostics.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// The warnings ([`DiagnosticCode::is_warning`]), sorted by position. They are kept apart
    /// from [`Parse::diagnostics`], so that a file with only warnings has no syntax error.
    pub fn warnings(&self) -> &[Diagnostic] {
        &self.warnings
    }

    /// Dumps the tree one element per line, followed by the diagnostics as
    /// `error[E1001]@start..end: message` and the warnings as `warning[W1401]@start..end: message`.
    pub fn debug_dump(&self) -> String {
        let mut out = debug_tree(&self.syntax());
        let errors = self.diagnostics.iter().map(|d| ("error", d));
        let warnings = self.warnings.iter().map(|d| ("warning", d));
        for (severity, diagnostic) in errors.chain(warnings) {
            writeln!(
                out,
                "{severity}[{}]@{:?}: {}",
                diagnostic.code, diagnostic.range, diagnostic.message
            )
            .unwrap();
            if let Some(help) = &diagnostic.help {
                writeln!(out, "  = help: {help}").unwrap();
            }
        }
        out
    }
}

pub fn parse(src: &str) -> Parse {
    parse_lexed(src, lex(src))
}

/// Parses the source of a `.emelx` file, in which markup can be written (experimental, Project
/// Calyx). Without markup the tree is the same as [`parse`]'s.
pub fn parse_markup(src: &str) -> Parse {
    parse_lexed(src, lex_markup(src))
}

/// [`parse_markup`] for a path ending in `.emelx`, [`parse`] otherwise.
pub fn parse_path(path: &std::path::Path, src: &str) -> Parse {
    if path.extension().is_some_and(|e| e == MARKUP_EXTENSION) {
        parse_markup(src)
    } else {
        parse(src)
    }
}

/// The extension of source files in which markup can be written (experimental).
pub const MARKUP_EXTENSION: &str = "emelx";

/// The value of one piece of markup text (a MARKUP_TEXT token), `first` and `last` telling
/// whether it starts or ends its MARKUP_TEXT_RUN (experimental, `.emelx` only).
///
/// Normalizes one piece of text. Lines are split at line breaks; whitespace next to a line
/// break is removed, lines left empty are dropped, and the rest are joined with one space. A
/// line break at the start of the first piece or at the end of the last piece leaves nothing;
/// one between a piece and an interpolation becomes a space.
pub fn normalize_markup_text(text: &str, first: bool, last: bool) -> String {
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

fn parse_lexed(src: &str, lexed: Lexed) -> Parse {
    let mut p = parser::Parser::new(src, &lexed.tokens);
    parser::root(&mut p);
    let (green, mut parse_diagnostics) = parser::build(src, &lexed.tokens, p.finish());
    parse_diagnostics.extend(validation::validate(&SyntaxNode::new_root(green.clone())));
    // Parser and validation diagnostics are sorted by position, keeping emission order for ties.
    parse_diagnostics.sort_by_key(|d| (d.range.start(), d.range.end()));
    let (warnings, parse_diagnostics): (Vec<_>, Vec<_>) = parse_diagnostics
        .into_iter()
        .partition(|d| d.code.is_warning());
    let mut diagnostics = lexed.diagnostics;
    diagnostics.extend(parse_diagnostics);
    Parse {
        green,
        diagnostics,
        warnings,
    }
}

/// Nodes as `KIND@start..end`, tokens as `KIND@start..end "text"`, indented two spaces per level.
pub(crate) fn debug_tree(node: &SyntaxNode) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for event in node.preorder_with_tokens() {
        match event {
            rowan::WalkEvent::Enter(element) => {
                let indent = "  ".repeat(depth);
                match element {
                    NodeOrToken::Node(n) => {
                        writeln!(out, "{indent}{:?}@{:?}", n.kind(), n.text_range()).unwrap();
                        depth += 1;
                    }
                    NodeOrToken::Token(t) => {
                        writeln!(
                            out,
                            "{indent}{:?}@{:?} {:?}",
                            t.kind(),
                            t.text_range(),
                            t.text()
                        )
                        .unwrap();
                    }
                }
            }
            rowan::WalkEvent::Leave(NodeOrToken::Node(_)) => depth -= 1,
            rowan::WalkEvent::Leave(NodeOrToken::Token(_)) => {}
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EmelaLanguage {}

impl rowan::Language for EmelaLanguage {
    type Kind = SyntaxKind;

    fn kind_from_raw(raw: rowan::SyntaxKind) -> SyntaxKind {
        SyntaxKind::from_raw(raw.0)
    }

    fn kind_to_raw(kind: SyntaxKind) -> rowan::SyntaxKind {
        rowan::SyntaxKind(kind as u16)
    }
}

pub type SyntaxNode = rowan::SyntaxNode<EmelaLanguage>;
pub type SyntaxToken = rowan::SyntaxToken<EmelaLanguage>;
pub type SyntaxElement = rowan::SyntaxElement<EmelaLanguage>;

#[cfg(test)]
mod markup_text_tests {
    use super::normalize_markup_text as normalize;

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
