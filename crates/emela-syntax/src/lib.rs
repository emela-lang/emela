//! Lexer, parser and lossless syntax tree, including error recovery.
//!
//! The tree is a rowan green/red tree. Whitespace, newlines and comments stay in it as tokens.

pub mod ast;
mod diagnostic;
mod lexer;
mod markup;
mod parser;
pub mod rewrite;
mod syntax_kind;
mod validation;

use std::fmt::Write;
use std::path::Path;

use rowan::{GreenNode, NodeOrToken};

pub use diagnostic::{Diagnostic, DiagnosticCode};
pub use lexer::{Lexed, Token, lex, lex_with};
pub use markup::{MarkupText, markup_text};
pub use syntax_kind::SyntaxKind;
pub use validation::{has_pattern_shape, loop_init_type_help};

/// The experimental feature of the ensure statement (`[intro.experimental]`, `[fn.ensure]`).
pub const ENSURE: &str = "ensure";

/// The experimental feature of dynamic handlers (`[intro.experimental]`, `[effect.dyn-handler]`).
pub const DYN_HANDLER: &str = "dyn-handler";

/// The experimental feature of the statement `scoped with` (`[intro.experimental]`, `[fn.block]`).
pub const SCOPED_WITH: &str = "scoped-with";

/// The experimental feature of default values of parameters (`[intro.experimental]`,
/// `[fn.args]`).
pub const DEFAULT_ARGUMENTS: &str = "default-arguments";

/// The experimental feature of `.emelx` files (`[intro.experimental]`, `[fn.markup]`).
pub const MARKUP: &str = "markup";

/// The extension of the source files that have markup (`[lex.source]`, [`MARKUP`]).
pub const MARKUP_EXTENSION: &str = "emelx";

/// The experimental features that change how a source is read (`[intro.experimental]`). The
/// default enables none of them.
///
/// A source that has no syntax error with [`SyntaxFeatures::ensure`] has the same nodes without
/// it. Only the diagnostics, the kinds of the reserved words, and the nodes of a source with a
/// syntax error depend on it. Whether a source has markup is told by the name of its file. So what
/// reads a file without its project and reports no syntax error (the outline of a document, for
/// example) uses [`parse_file`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyntaxFeatures {
    /// [`ENSURE`]: `ensure` and `instead` are the words of an ensure statement (`[kw.reserved]`).
    /// Without it, they are reserved words without syntax (`[kw.future]`), and an ensure statement
    /// is E1109.
    pub ensure: bool,
    /// [`DYN_HANDLER`]: `provide` is a reserved word (`[kw.reserved]`). Without it, `provide` is a
    /// name, and a `dyn handler`, a `provide { ... }` and a static `handler` member are E1109.
    pub dyn_handler: bool,
    /// [`SCOPED_WITH`]: a statement can be a `scoped with`. Without it, one is E1109. The nodes are
    /// the same either way.
    pub scoped_with: bool,
    /// [`DEFAULT_ARGUMENTS`]: a parameter of a top-level fn can have a default value. Without it,
    /// the `=` is E1101. The nodes are the same either way.
    pub default_arguments: bool,
    /// [`MARKUP`]: the source is that of a `.emelx` file. A project that does not enable the
    /// feature has no such file (`[module.name]`), so this does not say whether it does.
    pub markup: bool,
}

impl SyntaxFeatures {
    /// The features for whose name `is_enabled` holds, of a `.emel` file.
    pub fn new(is_enabled: impl Fn(&str) -> bool) -> SyntaxFeatures {
        SyntaxFeatures {
            ensure: is_enabled(ENSURE),
            dyn_handler: is_enabled(DYN_HANDLER),
            scoped_with: is_enabled(SCOPED_WITH),
            default_arguments: is_enabled(DEFAULT_ARGUMENTS),
            markup: false,
        }
    }

    /// These features for the file at `path`: with markup in a `.emelx` file.
    pub fn in_file(self, path: &Path) -> SyntaxFeatures {
        SyntaxFeatures {
            markup: path.extension().is_some_and(|e| e == MARKUP_EXTENSION),
            ..self
        }
    }
}

/// A tree can be built for any input, and its text always equals the input.
#[derive(Debug, Clone)]
pub struct Parse {
    green: GreenNode,
    diagnostics: Vec<Diagnostic>,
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

    /// Dumps the tree one element per line, followed by the diagnostics as
    /// `error[E1001]@start..end: message`.
    pub fn debug_dump(&self) -> String {
        let mut out = debug_tree(&self.syntax());
        for diagnostic in &self.diagnostics {
            writeln!(
                out,
                "error[{}]@{:?}: {}",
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

/// Parses without any experimental feature.
pub fn parse(src: &str) -> Parse {
    parse_with(src, SyntaxFeatures::default())
}

/// [`parse`] for the file at `path`, which may be a `.emelx` file.
pub fn parse_file(path: &Path, src: &str) -> Parse {
    parse_with(src, SyntaxFeatures::default().in_file(path))
}

pub fn parse_with(src: &str, features: SyntaxFeatures) -> Parse {
    let lexed = lex_with(src, features);
    let mut p = parser::Parser::new(src, &lexed.tokens);
    parser::root(&mut p);
    let (green, mut parse_diagnostics) = parser::build(src, &lexed.tokens, p.finish());
    let root = SyntaxNode::new_root(green.clone());
    parse_diagnostics.extend(validation::validate(&root, src, &lexed.tokens, features));
    // Parser and validation diagnostics are sorted by position, keeping emission order for ties.
    parse_diagnostics.sort_by_key(|d| (d.range.start(), d.range.end()));
    let mut diagnostics = lexed.diagnostics;
    diagnostics.extend(parse_diagnostics);
    Parse { green, diagnostics }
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
