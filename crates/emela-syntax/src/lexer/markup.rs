//! Markup in `.emelx` files (experimental `markup`, `[grammar.markup]`).
//!
//! Markup is lexed in modes pushed on the lexer's mode stack:
//!
//! - In code, a `<` opens markup when a name or `>` follows it directly and it stands where an
//!   operand starts: the token before it cannot end an operand, or is a newline that ends a
//!   statement. Elsewhere `<` stays the comparison operator.
//! - The opening tag (`MarkupTag`) holds names, `=`, string literals and `{}` holes, and ends
//!   with `>` (entering the content) or `/>`.
//! - The content (`MarkupContent`) holds text, `#{}` interpolations, `{}` holes and child
//!   elements, and ends with a closing tag (`MarkupClose`).
//! - A hole (`MarkupHole`) is ordinary code up to the matching `}`.
//!
//! Newlines inside tags are continuation newlines (trivia), and newlines in the content are part
//! of the text, so markup never ends a statement midway.

use super::{Lexer, Mode};
use crate::SyntaxKind;
use crate::diagnostic::DiagnosticCode;

impl Lexer<'_> {
    /// Whether the `<` at `pos` opens markup (`[grammar.markup]`).
    pub(super) fn markup_starts(&self, pos: usize) -> bool {
        if !self.features.markup {
            return false;
        }
        let next = self.src[pos + 1..].chars().next();
        next.is_some_and(|c| is_name_start(c) || c == '>') && !self.after_operand()
    }

    /// Whether the last token ends an operand, in the statement that goes on here.
    fn after_operand(&self) -> bool {
        let tokens = &self.lexed.tokens;
        let mut meaningful = (0..tokens.len())
            .rev()
            .filter(|&i| !tokens[i].kind.is_trivia());
        let mut previous = meaningful.next();
        while let Some(i) = previous {
            match tokens[i].kind {
                SyntaxKind::NEWLINE if self.newline_ends_statement(i) => return false,
                SyntaxKind::NEWLINE => {}
                // Postfix after an operand, and the operator `not` elsewhere.
                SyntaxKind::BANG => {}
                kind => return ends_operand(kind),
            }
            previous = meaningful.next();
        }
        false
    }

    /// Whether the line break `newline` is one in a block or outside of all brackets, and not one
    /// in brackets that continue lines (`[lex.continuation]`).
    fn newline_ends_statement(&self, newline: usize) -> bool {
        use SyntaxKind::*;
        let mut closed = 0;
        for token in self.lexed.tokens[..newline].iter().rev() {
            match token.kind {
                R_PAREN | R_BRACK | R_BRACE | INTERP_END | MARKUP_HOLE_END => closed += 1,
                L_PAREN | L_BRACK | L_BRACE | INTERP_START | MARKUP_HOLE_START if closed > 0 => {
                    closed -= 1;
                }
                L_BRACE => return true,
                L_PAREN | L_BRACK | INTERP_START | MARKUP_HOLE_START => return false,
                _ => {}
            }
        }
        true
    }

    pub(super) fn markup_tag_step(&mut self, pos: usize, open: usize) -> usize {
        let rest = &self.src[pos..];
        let c = rest.chars().next().unwrap_or(' ');
        if let Some(end) = self.markup_trivia(pos) {
            return end;
        }
        if rest.starts_with("/>") {
            self.token(SyntaxKind::MARKUP_SLASH_R_ANGLE, pos, pos + 2);
            self.modes.pop();
            return pos + 2;
        }
        match c {
            '>' => {
                self.token(SyntaxKind::MARKUP_R_ANGLE, pos, pos + 1);
                self.modes.pop();
                self.modes.push(Mode::MarkupContent { open });
                pos + 1
            }
            '=' => {
                self.token(SyntaxKind::EQ, pos, pos + 1);
                pos + 1
            }
            '"' => {
                self.token(SyntaxKind::STRING_QUOTE, pos, pos + 1);
                self.modes.push(Mode::Str { open: pos });
                pos + 1
            }
            '{' => {
                self.token(SyntaxKind::MARKUP_HOLE_START, pos, pos + 1);
                self.modes.push(Mode::MarkupHole {
                    open: pos,
                    depth: 0,
                });
                pos + 1
            }
            _ if is_name_start(c) => self.markup_name(pos),
            _ => self.markup_bad_char(pos, "unexpected character in a markup tag"),
        }
    }

    pub(super) fn markup_close_step(&mut self, pos: usize) -> usize {
        let rest = &self.src[pos..];
        let c = rest.chars().next().unwrap_or(' ');
        if let Some(end) = self.markup_trivia(pos) {
            return end;
        }
        match c {
            '>' => {
                self.token(SyntaxKind::MARKUP_R_ANGLE, pos, pos + 1);
                // The closing tag, then the content it closes.
                self.modes.pop();
                if matches!(self.modes.last(), Some(Mode::MarkupContent { .. })) {
                    self.modes.pop();
                }
                pos + 1
            }
            _ if is_name_start(c) => self.markup_name(pos),
            _ => self.markup_bad_char(pos, "unexpected character in a closing tag"),
        }
    }

    pub(super) fn markup_content_step(&mut self, pos: usize) -> usize {
        let rest = &self.src[pos..];
        if rest.starts_with("</") {
            self.token(SyntaxKind::MARKUP_L_ANGLE_SLASH, pos, pos + 2);
            self.modes.push(Mode::MarkupClose);
            return pos + 2;
        }
        if rest.starts_with("#{") {
            self.token(SyntaxKind::INTERP_START, pos, pos + 2);
            self.modes.push(Mode::Interp {
                open: pos,
                depth: 0,
            });
            return pos + 2;
        }
        let c = rest.chars().next().unwrap_or(' ');
        match c {
            '<' if rest[1..]
                .chars()
                .next()
                .is_some_and(|n| is_name_start(n) || n == '>') =>
            {
                self.token(SyntaxKind::MARKUP_L_ANGLE, pos, pos + 1);
                self.modes.push(Mode::MarkupTag { open: pos });
                pos + 1
            }
            '{' => {
                self.token(SyntaxKind::MARKUP_HOLE_START, pos, pos + 1);
                self.modes.push(Mode::MarkupHole {
                    open: pos,
                    depth: 0,
                });
                pos + 1
            }
            '<' | '>' | '}' => self.markup_bad_char(
                pos,
                "`<`, `>` and `}` cannot be written in markup text; write them in a string hole such as `{text(\">\")}`",
            ),
            _ => {
                // Text runs up to the next character with a meaning in the content.
                let mut end = pos;
                for (i, ch) in rest.char_indices() {
                    if matches!(ch, '<' | '>' | '{' | '}') || rest[i..].starts_with("#{") {
                        break;
                    }
                    end = pos + i + ch.len_utf8();
                }
                self.token(SyntaxKind::MARKUP_TEXT, pos, end);
                end
            }
        }
    }

    /// Whitespace, and newlines as continuation newlines (they never end a statement inside a
    /// tag). `None` if `pos` is not at either.
    fn markup_trivia(&mut self, pos: usize) -> Option<usize> {
        let rest = &self.src[pos..];
        let ws = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        if ws > 0 {
            self.token(SyntaxKind::WHITESPACE, pos, pos + ws);
            return Some(pos + ws);
        }
        let newline = if rest.starts_with("\r\n") {
            2
        } else if rest.starts_with('\n') {
            1
        } else {
            0
        };
        if newline > 0 {
            self.token(SyntaxKind::NEWLINE_CONT, pos, pos + newline);
            return Some(pos + newline);
        }
        None
    }

    /// A tag or attribute name: `[A-Za-z_][A-Za-z0-9_-]*`. Validation reports `-` and names
    /// that are not lower names.
    fn markup_name(&mut self, pos: usize) -> usize {
        let rest = &self.src[pos..];
        let len = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(rest.len());
        self.token(SyntaxKind::MARKUP_NAME, pos, pos + len);
        pos + len
    }

    fn markup_bad_char(&mut self, pos: usize, message: &str) -> usize {
        let len = self.src[pos..].chars().next().map_or(1, char::len_utf8);
        self.token(SyntaxKind::ERROR_TOKEN, pos, pos + len);
        self.error(pos, pos + len, DiagnosticCode::MarkupText, message);
        pos + len
    }
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

/// Tokens after which a `<` is the comparison operator, not markup.
fn ends_operand(kind: SyntaxKind) -> bool {
    use SyntaxKind::*;
    matches!(
        kind,
        LOWER_NAME
            | TYPE_NAME
            | UPPER_NAME
            | UNDERSCORE
            | INT
            | FLOAT
            | STRING_QUOTE
            | TRIPLE_QUOTE
            | QUESTION
            | BREAK_KW
            | R_PAREN
            | R_BRACK
            | R_BRACE
            | SELF_KW
            | SELF_TYPE_KW
            | MARKUP_R_ANGLE
            | MARKUP_SLASH_R_ANGLE
    )
}
