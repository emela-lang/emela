//! An event-based parser.
//!
//! The parser does not build the tree directly; it only pushes `Event`s. Trivia is invisible to
//! the parser and is inserted by `sink` when the tree is built.

mod grammar;
mod sink;

use std::cell::Cell;
use std::collections::HashSet;

use crate::SyntaxKind::{self, *};
use crate::Token;
use crate::diagnostic::DiagnosticCode;

pub(crate) use grammar::root;
pub(crate) use sink::build;

#[derive(Debug)]
pub(crate) enum Event {
    /// `forward_parent` is the offset to a parent attached later by `precede`.
    Start {
        kind: SyntaxKind,
        forward_parent: Option<u32>,
    },
    Token,
    Finish,
    Error {
        code: DiagnosticCode,
        message: String,
    },
    /// The help of the last `Error`.
    Help(&'static str),
    /// The start of a node whose kind is not decided yet, or that was abandoned.
    Tombstone,
}

/// How many times the parser may look at the same position without advancing. Exceeding it is a
/// parser bug, so it panics.
const FUEL: u32 = 256;

pub(crate) struct Parser<'t> {
    /// Tokens without trivia. The text is used to recognize contextual words.
    tokens: Vec<ParserToken<'t>>,
    pos: usize,
    events: Vec<Event>,
    fuel: Cell<u32>,
    /// Reading the parameter list of an anonymous function outside any bracket opened inside it.
    /// There a `|` closes the list instead of joining an error set (`[grammar.expr]`).
    in_closure_params: bool,
    /// Every `{` of the input has a matching `}` and every `}` a matching `{`. Then the grammar
    /// alone decides where a block ends ([`Parser::at_deeper_line`]).
    pub(crate) braces_balance: bool,
    /// The positions of words `ensure` at the start of a statement that were found not to start
    /// an ensure statement ([`grammar::expressions::stmt`]). Finding it out reads the statement,
    /// so without this a statement inside others would be read again for each of them.
    lone_ensures: HashSet<usize>,
}

/// Where [`Parser::rewind`] goes back to.
pub(crate) struct Checkpoint {
    pos: usize,
    events: usize,
}

/// The width of the leading spaces and tabs of `line`.
fn indent_width(line: &str) -> usize {
    line.bytes()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count()
}

struct ParserToken<'t> {
    kind: SyntaxKind,
    text: &'t str,
    /// There is a newline since the previous token, continuation newlines (trivia) included.
    line_start: bool,
    /// There is a doc comment `##` since the previous token.
    doc_before: bool,
    /// The indentation of the token's line, in bytes of leading spaces and tabs.
    line_indent: usize,
}

/// Tokens that start a declaration. Error recovery stops at one at the start of a line instead of
/// skipping it.
const DECL_START: &[SyntaxKind] = &[
    FN_KW, PUB_KW, SUSPEND_KW, OPAQUE_KW, TYPE_KW, ENUM_KW, ERROR_KW, CONST_KW, EFFECT_KW,
    HANDLER_KW, LAYER_KW, TRAIT_KW, IMPL_KW, IMPORT_KW, AT,
];

impl<'t> Parser<'t> {
    pub(crate) fn new(src: &'t str, tokens: &[Token]) -> Self {
        let mut line_start = true;
        let mut doc_before = false;
        // The indentation of the line that the next token starts in.
        let mut indent = indent_width(src);
        let mut parser_tokens = Vec::with_capacity(tokens.len());
        for t in tokens {
            let text = &src[t.range];
            let line_indent = indent;
            // Besides a newline, only the text of a multiline string has one.
            if matches!(t.kind, NEWLINE | NEWLINE_CONT | STRING_TEXT)
                && let Some(newline) = text.rfind('\n')
            {
                indent = indent_width(&src[usize::from(t.range.start()) + newline + 1..]);
            }
            match t.kind {
                NEWLINE_CONT => line_start = true,
                DOC_COMMENT => doc_before = true,
                _ => {}
            }
            if t.kind.is_trivia() {
                continue;
            }
            parser_tokens.push(ParserToken {
                kind: t.kind,
                text,
                line_start,
                doc_before,
                line_indent,
            });
            line_start = t.kind == NEWLINE;
            doc_before = false;
        }
        let mut depth = 0isize;
        let mut braces_balance = true;
        for t in &parser_tokens {
            match t.kind {
                L_BRACE => depth += 1,
                R_BRACE => depth -= 1,
                _ => {}
            }
            braces_balance &= depth >= 0;
        }
        braces_balance &= depth == 0;
        Parser {
            tokens: parser_tokens,
            pos: 0,
            events: Vec::new(),
            fuel: Cell::new(FUEL),
            in_closure_params: false,
            braces_balance,
            lone_ensures: HashSet::new(),
        }
    }

    /// The current position, to read ahead from and go back to. Take it before starting a node,
    /// and complete or abandon every node started after it before [`Parser::rewind`].
    pub(crate) fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            pos: self.pos,
            events: self.events.len(),
        }
    }

    /// Forgets what was read since `checkpoint`, diagnostics included.
    pub(crate) fn rewind(&mut self, checkpoint: Checkpoint) {
        self.pos = checkpoint.pos;
        self.events.truncate(checkpoint.events);
        self.fuel.set(FUEL);
    }

    /// Whether the word `ensure` here was found not to start an ensure statement.
    pub(crate) fn is_lone_ensure(&self) -> bool {
        self.lone_ensures.contains(&self.pos)
    }

    /// Records that the word `ensure` here does not start an ensure statement.
    pub(crate) fn set_lone_ensure(&mut self) {
        self.lone_ensures.insert(self.pos);
    }

    /// Runs `f` on the parameter list of an anonymous function, where a `|` outside brackets
    /// closes the list.
    pub(crate) fn in_closure_param_list<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.with_closure_params(true, f)
    }

    /// Runs `f` inside a bracket, where a `|` joins an error set again even in the parameter
    /// list of an anonymous function.
    pub(crate) fn in_brackets<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.with_closure_params(false, f)
    }

    fn with_closure_params<T>(&mut self, value: bool, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = std::mem::replace(&mut self.in_closure_params, value);
        let out = f(self);
        self.in_closure_params = saved;
        out
    }

    /// Whether a `|` here closes the parameter list of an anonymous function rather than joins
    /// an error set ([`Parser::in_closure_params`]).
    pub(crate) fn pipe_closes_closure_params(&self) -> bool {
        self.in_closure_params
    }

    /// The number of tokens read, used to check that a grammar function advanced.
    pub(crate) fn position(&self) -> usize {
        self.pos
    }

    pub(crate) fn finish(self) -> Vec<Event> {
        self.events
    }

    pub(crate) fn nth(&self, n: usize) -> SyntaxKind {
        let fuel = self.fuel.get();
        assert!(fuel > 0, "the parser is stuck at position {}", self.pos);
        self.fuel.set(fuel - 1);
        self.tokens.get(self.pos + n).map_or(EOF, |t| t.kind)
    }

    /// The kind `n` tokens ahead, without using fuel: for a lookahead that walks forward over the
    /// tokens by itself and so ends, however many it reads.
    pub(crate) fn peek(&self, n: usize) -> SyntaxKind {
        self.tokens.get(self.pos + n).map_or(EOF, |t| t.kind)
    }

    pub(crate) fn current(&self) -> SyntaxKind {
        self.nth(0)
    }

    pub(crate) fn at(&self, kind: SyntaxKind) -> bool {
        self.current() == kind
    }

    /// Contextual words (`fails` and so on) lex as LOWER_NAME, so they are told apart by text.
    pub(crate) fn at_contextual_kw(&self, kw: &str) -> bool {
        self.at(LOWER_NAME) && self.tokens[self.pos].text == kw
    }

    /// At a word that is reserved without syntax (RESERVED_KW), told apart by text.
    pub(crate) fn at_reserved_word(&self, word: &str) -> bool {
        self.at(RESERVED_KW) && self.tokens[self.pos].text == word
    }

    /// At the start of a declaration at the start of a line. `fn(` is excluded as a lambda.
    ///
    /// Inside an unclosed `(` newlines are continuations and no NEWLINE arrives, so this is how
    /// recovery from a broken declaration finds the next one.
    pub(crate) fn at_decl_start(&self) -> bool {
        let kind = self.current();
        if self.at_line_start() && (self.at_pure_fn() || self.at_dyn_handler()) {
            return true;
        }
        let line_start = self.tokens.get(self.pos).is_some_and(|t| t.line_start);
        line_start && DECL_START.contains(&kind) && !(kind == FN_KW && self.nth(1) == L_PAREN)
    }

    /// At `pure fn` or `pure suspend fn`: elsewhere `pure` is a name (`[kw.contextual]`).
    pub(crate) fn at_pure_fn(&self) -> bool {
        self.at_contextual_kw("pure")
            && (self.nth(1) == FN_KW || (self.nth(1) == SUSPEND_KW && self.nth(2) == FN_KW))
    }

    /// At `dyn handler`: elsewhere `dyn` is a name (`[kw.contextual]`).
    pub(crate) fn at_dyn_handler(&self) -> bool {
        self.at_contextual_kw("dyn") && self.nth(1) == HANDLER_KW
    }

    /// At `suspend dyn handler`.
    pub(crate) fn at_suspend_dyn_handler(&self) -> bool {
        self.at(SUSPEND_KW) && self.nth_at_contextual_kw(1, "dyn") && self.nth(2) == HANDLER_KW
    }

    /// At a `handler` that is a `dyn handler` without its `dyn`: `->` is before its effects, and it
    /// has a fails clause or a `provide { ... }` in its body, which no top-level `handler` has
    /// (`[grammar.decl]`). `->` alone stands in place of `:`.
    ///
    /// The body of a `dyn handler` has a `handler` only inside `provide`. One before any `provide`
    /// is a member in the body of a `handler`, or the next declaration.
    pub(crate) fn at_handler_without_dyn(&self) -> bool {
        let is_word = |n: usize, word: &str| {
            let token = self.tokens.get(self.pos + n);
            token.is_some_and(|t| matches!(t.kind, LOWER_NAME | PROVIDE_KW) && t.text == word)
        };
        // Where a head without its `)` or a body without its `}` ends
        // ([`Parser::at_top_decl_start`]). Reading on would also read the rest of the file again
        // for each such declaration.
        let starts_decl = |n: usize| {
            let token = self.tokens.get(self.pos + n);
            token.is_some_and(|t| {
                t.line_start
                    && DECL_START.contains(&t.kind)
                    && !matches!(t.kind, FN_KW | SUSPEND_KW)
            })
        };
        if self.peek(0) != HANDLER_KW {
            return false;
        }
        let mut n = 1;
        let mut arrow = false;
        let mut depth = 0usize;
        loop {
            match self.peek(n) {
                L_PAREN | L_BRACK => depth += 1,
                R_PAREN | R_BRACK => depth = depth.saturating_sub(1),
                NEWLINE | EOF => return false,
                THIN_ARROW if depth == 0 => arrow = true,
                LOWER_NAME if arrow && depth == 0 && is_word(n, "fails") => return true,
                L_BRACE if depth == 0 => break,
                _ if starts_decl(n) => return false,
                _ => {}
            }
            n += 1;
        }
        if !arrow {
            return false;
        }
        loop {
            match self.peek(n) {
                L_BRACE => depth += 1,
                R_BRACE if depth <= 1 => return false,
                R_BRACE => depth -= 1,
                EOF => return false,
                HANDLER_KW => return false,
                _ if starts_decl(n) => return false,
                _ if is_word(n, "provide") && self.peek(n + 1) == L_BRACE => return true,
                _ => {}
            }
            n += 1;
        }
    }

    /// The indentation of the current token's line.
    pub(crate) fn line_indent(&self) -> usize {
        self.tokens.get(self.pos).map_or(0, |t| t.line_indent)
    }

    pub(crate) fn at_doc_comment(&self) -> bool {
        self.tokens.get(self.pos).is_some_and(|t| t.doc_before)
    }

    pub(crate) fn nth_at_contextual_kw(&self, n: usize, kw: &str) -> bool {
        self.nth(n) == LOWER_NAME && self.tokens[self.pos + n].text == kw
    }

    /// At the start of a declaration other than `fn` and `suspend`, at the start of a line. Items
    /// in a declaration body start with `fn` at the start of a line, so inside a body this is the
    /// recovery sync point.
    pub(crate) fn at_top_decl_start(&self) -> bool {
        self.at_decl_start() && !matches!(self.current(), FN_KW | SUSPEND_KW) && !self.at_pure_fn()
    }

    pub(crate) fn at_line_start(&self) -> bool {
        self.tokens.get(self.pos).is_some_and(|t| t.line_start)
    }

    pub(crate) fn at_eof(&self) -> bool {
        self.at(EOF)
    }

    pub(crate) fn bump(&mut self) {
        assert!(!self.at_eof(), "cannot advance past EOF");
        self.pos += 1;
        self.fuel.set(FUEL);
        self.events.push(Event::Token);
    }

    /// Being elsewhere is a grammar bug, so it panics.
    pub(crate) fn bump_kind(&mut self, kind: SyntaxKind) {
        assert!(
            self.at(kind),
            "expected to be at {kind:?}, found {:?}",
            self.current()
        );
        self.bump();
    }

    pub(crate) fn eat(&mut self, kind: SyntaxKind) -> bool {
        if !self.at(kind) {
            return false;
        }
        self.bump();
        true
    }

    pub(crate) fn expect(&mut self, kind: SyntaxKind) -> bool {
        if self.eat(kind) {
            return true;
        }
        self.error(
            DiagnosticCode::ExpectedToken,
            format!("expected {}", kind.describe()),
        );
        false
    }

    pub(crate) fn error(&mut self, code: DiagnosticCode, message: impl Into<String>) {
        self.events.push(Event::Error {
            code,
            message: message.into(),
        });
    }

    /// Reports a missing token (E1101) with `help`.
    pub(crate) fn error_with_help(&mut self, message: impl Into<String>, help: &'static str) {
        self.error(DiagnosticCode::ExpectedToken, message);
        self.events.push(Event::Help(help));
    }

    /// Reports the token here, which stands in place of `kind`, with `help`, and wraps it in ERROR,
    /// so that what follows `kind` can still be read.
    pub(crate) fn replace(&mut self, kind: SyntaxKind, help: &'static str) {
        self.error_with_help(format!("expected {}", kind.describe()), help);
        let m = self.start();
        self.bump();
        m.complete(self, SyntaxKind::ERROR);
    }

    /// Reports a diagnostic, and unless the next token is in `recovery`, wraps one token in ERROR
    /// and skips it.
    pub(crate) fn err_recover(
        &mut self,
        code: DiagnosticCode,
        message: impl Into<String>,
        recovery: &[SyntaxKind],
    ) {
        self.error(code, message);
        if self.at_eof() || recovery.contains(&self.current()) || self.at_decl_start() {
            return;
        }
        let m = self.start();
        self.bump();
        m.complete(self, SyntaxKind::ERROR);
    }

    pub(crate) fn start(&mut self) -> Marker {
        let pos = self.events.len() as u32;
        self.events.push(Event::Tombstone);
        Marker { pos }
    }
}

/// An open node. Dropping it without `complete` leaves a Tombstone, which never reaches the tree.
pub(crate) struct Marker {
    pos: u32,
}

impl Marker {
    /// The start stays a Tombstone and never reaches the tree.
    pub(crate) fn abandon(self, _p: &mut Parser<'_>) {}

    pub(crate) fn complete(self, p: &mut Parser<'_>, kind: SyntaxKind) -> CompletedMarker {
        p.events[self.pos as usize] = Event::Start {
            kind,
            forward_parent: None,
        };
        p.events.push(Event::Finish);
        CompletedMarker { pos: self.pos }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct CompletedMarker {
    pos: u32,
}

impl CompletedMarker {
    /// Wraps a completed node in a new parent. Used for bindings `pattern = expr` and binary
    /// operators.
    pub(crate) fn precede(self, p: &mut Parser<'_>) -> Marker {
        let parent = p.start();
        match &mut p.events[self.pos as usize] {
            Event::Start { forward_parent, .. } => *forward_parent = Some(parent.pos - self.pos),
            _ => unreachable!("a closed node must begin with Start"),
        }
        parent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pure` remains a name unless the complete declaration prefix
    /// follows it (`[kw.contextual]`), even when a lambda follows `=`.
    #[test]
    fn pure_requires_a_function_after_the_optional_suspend() {
        for (src, expected) in [
            ("pure fn f()", true),
            ("pure suspend fn f()", true),
            ("pure suspend", false),
            ("pure = fn(x) { x }", false),
            ("pure(x)", false),
        ] {
            let p = Parser::new(src, &crate::lex(src).tokens);
            assert_eq!(p.at_pure_fn(), expected, "{src}");
        }
    }

    /// Optional punctuation must make progress on a match, leaving the
    /// next token untouched on a miss, including at end of input.
    #[test]
    fn optional_comma_consumes_exactly_one_token() {
        let src = ", name";
        let mut p = Parser::new(src, &crate::lex(src).tokens);
        assert!(p.eat(COMMA));
        assert_eq!(p.position(), 1);
        assert!(!p.eat(COMMA));
        assert_eq!(p.current(), LOWER_NAME);
        assert!(p.eat(LOWER_NAME));
        assert!(!p.eat(COMMA));
        assert!(p.at_eof());
        assert_eq!(p.position(), 2);
    }
}
