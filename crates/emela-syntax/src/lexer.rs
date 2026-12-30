//! The lexer. Splits the input into `SyntaxKind`s with ranges, keeping whitespace, newlines and
//! comments.

use logos::Logos;
use rowan::{TextRange, TextSize};

use crate::diagnostic::{Diagnostic, DiagnosticCode};
use crate::{SyntaxFeatures, SyntaxKind};

mod continuation;
mod markup;
mod name;
mod string;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: SyntaxKind,
    pub range: TextRange,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Lexes without any experimental feature.
pub fn lex(src: &str) -> Lexed {
    lex_with(src, SyntaxFeatures::default())
}

pub fn lex_with(src: &str, features: SyntaxFeatures) -> Lexed {
    let mut lexer = Lexer {
        src,
        features,
        lexed: Lexed::default(),
        modes: vec![Mode::Code],
        multi_lines: Vec::new(),
        brackets: Vec::new(),
        tag_errors: Vec::new(),
    };
    let mut pos = 0;
    while pos < src.len() {
        pos = match lexer.modes.last().copied().unwrap_or(Mode::Code) {
            Mode::Str { open } => lexer.string_step(pos, open),
            Mode::MultiStr { .. } => lexer.multi_string_step(pos),
            Mode::Code | Mode::Interp { .. } | Mode::MarkupHole { .. } => lexer.code_step(pos),
            Mode::MarkupTag { open } => lexer.markup_tag_step(pos, open),
            Mode::MarkupClose => lexer.markup_close_step(pos),
            Mode::MarkupContent { .. } => lexer.markup_content_step(pos),
        };
    }
    // Report what is still open at the end of the input, innermost first.
    while let Some(mode) = lexer.modes.pop() {
        match mode {
            Mode::Str { open } | Mode::MultiStr { open } => lexer.error(
                open,
                src.len(),
                DiagnosticCode::UnterminatedString,
                "unterminated string literal",
            ),
            Mode::Interp { open, .. } => lexer.error(
                open,
                src.len(),
                DiagnosticCode::UnterminatedInterpolation,
                "unterminated interpolation",
            ),
            // Validation reports the element that is not closed (E1502). The code after it was
            // read as its text, so what was wrong with that text says nothing more. The first
            // character that is wrong in a tag stays: it may be why the element is not closed
            // (`<br/ >`).
            Mode::MarkupTag { open } | Mode::MarkupContent { open } => {
                let tag_errors = &lexer.tag_errors;
                (lexer.lexed.diagnostics).retain(|d| {
                    let start = usize::from(d.range.start());
                    d.code != DiagnosticCode::MarkupText
                        || start < open
                        || tag_errors.binary_search(&start).is_ok()
                });
            }
            Mode::MarkupClose => {}
            Mode::MarkupHole { open, .. } => lexer.error(
                open,
                src.len(),
                DiagnosticCode::MarkupUnclosed,
                "unclosed `{` in markup",
            ),
            Mode::Code => {}
        }
    }
    continuation::mark_continuations(src, &mut lexer.lexed.tokens);
    // Sort by position, not by emission order. Equal positions keep emission order.
    lexer
        .lexed
        .diagnostics
        .sort_by_key(|d| (d.range.start(), d.range.end()));
    lexer.lexed
}

/// The bottom is always `Code`; a mode is pushed on entering each string and interpolation.
#[derive(Debug, Clone, Copy)]
enum Mode {
    Code,
    /// `open` is the position of the opening `"`.
    Str {
        open: usize,
    },
    /// A multiline string `"""`. `open` is the position of the opening `"""`.
    MultiStr {
        open: usize,
    },
    /// `open` is the position of `#{`. `depth` counts the `{` open inside the interpolation.
    Interp {
        open: usize,
        depth: u32,
    },
    /// Inside the opening tag of an element, after `<`, which is at `open`.
    MarkupTag {
        open: usize,
    },
    /// Inside a closing tag, after `</`.
    MarkupClose,
    /// Between the opening tag of an element, which is at `open`, and the closing tag.
    MarkupContent {
        open: usize,
    },
    /// Code inside a `{}` hole of markup. `depth` counts the `{` open inside it.
    MarkupHole {
        open: usize,
        depth: u32,
    },
}

struct Lexer<'a> {
    src: &'a str,
    features: SyntaxFeatures,
    lexed: Lexed,
    modes: Vec<Mode>,
    /// For each open multiline string, the start of each body line, used to check indentation on
    /// close.
    multi_lines: Vec<Vec<usize>>,
    /// The brackets open here, of any kind, the innermost last.
    brackets: Vec<SyntaxKind>,
    /// The position of the first character in each tag of markup that cannot be written there.
    tag_errors: Vec<usize>,
}

impl Lexer<'_> {
    /// Reads one token in code (outside strings or inside an interpolation) and returns the next
    /// position.
    fn code_step(&mut self, pos: usize) -> usize {
        let mut raw_lexer = RawToken::lexer(&self.src[pos..]);
        let Some(raw) = raw_lexer.next() else {
            return self.src.len();
        };
        let end = pos + raw_lexer.span().end;
        if raw == Ok(RawToken::Lt) && self.markup_starts(pos) {
            self.token(SyntaxKind::MARKUP_L_ANGLE, pos, end);
            self.modes.push(Mode::MarkupTag { open: pos });
            return end;
        }
        let (mut kind, error) = classify(raw, &self.src[pos..end], self.features);
        match (raw, self.modes.last_mut()) {
            (Ok(RawToken::LBrace), Some(Mode::MarkupHole { depth, .. })) => *depth += 1,
            (Ok(RawToken::RBrace), Some(Mode::MarkupHole { depth: 0, .. })) => {
                kind = SyntaxKind::MARKUP_HOLE_END;
                self.modes.pop();
            }
            (Ok(RawToken::RBrace), Some(Mode::MarkupHole { depth, .. })) => *depth -= 1,
            (Ok(RawToken::Quote), _) => self.modes.push(Mode::Str { open: pos }),
            (Ok(RawToken::TripleQuote), _) => {
                self.open_multi_string(pos, end);
                return end;
            }
            (Ok(RawToken::LBrace), Some(Mode::Interp { depth, .. })) => *depth += 1,
            (Ok(RawToken::RBrace), Some(Mode::Interp { depth: 0, .. })) => {
                kind = SyntaxKind::INTERP_END;
                self.modes.pop();
            }
            (Ok(RawToken::RBrace), Some(Mode::Interp { depth, .. })) => *depth -= 1,
            _ => {}
        }
        self.token(kind, pos, end);
        if let Some((code, message)) = error {
            self.error(pos, end, code, message);
        }
        end
    }

    /// The `"""` at `pos..end` that opens a multiline string.
    fn open_multi_string(&mut self, pos: usize, end: usize) {
        self.modes.push(Mode::MultiStr { open: pos });
        self.multi_lines.push(Vec::new());
        self.token(SyntaxKind::TRIPLE_QUOTE, pos, end);
        if !self.src[end..].starts_with(['\n', '\r']) {
            self.error(
                pos,
                end,
                DiagnosticCode::MalformedMultilineString,
                "expected a newline after the opening `\"\"\"`",
            );
        }
    }

    fn multi_string_step(&mut self, pos: usize) -> usize {
        let src = self.src;
        let rest = &src[pos..];
        // A `"""` at the start of a line closes the string. The leading whitespace is part of
        // the token, and its width is the indentation.
        if src[..pos].ends_with('\n')
            && let Some(indent) = string::closing_indent(src, pos)
        {
            let end = pos + indent + 3;
            self.token(SyntaxKind::TRIPLE_QUOTE, pos, end);
            self.close_multi_string(pos, Some(&src[pos..pos + indent]));
            return end;
        }
        if rest.starts_with("\"\"\"") {
            self.error(
                pos,
                pos + 3,
                DiagnosticCode::MalformedMultilineString,
                "the closing `\"\"\"` must be on its own line",
            );
            self.token(SyntaxKind::TRIPLE_QUOTE, pos, pos + 3);
            self.close_multi_string(pos, None);
            return pos + 3;
        }
        if rest.starts_with("#{") {
            self.token(SyntaxKind::INTERP_START, pos, pos + 2);
            self.modes.push(Mode::Interp {
                open: pos,
                depth: 0,
            });
            return pos + 2;
        }
        let (end, diagnostics, lines) = string::scan_multiline_text(src, pos);
        self.token(SyntaxKind::STRING_TEXT, pos, end);
        self.lexed.diagnostics.extend(diagnostics);
        if let Some(open_lines) = self.multi_lines.last_mut() {
            open_lines.extend(lines);
        }
        end
    }

    /// Reports lines indented less than `indent`, the closing line's indentation, if known.
    /// Whitespace-only lines are not counted.
    fn close_multi_string(&mut self, close: usize, indent: Option<&str>) {
        self.modes.pop();
        let lines = self.multi_lines.pop().unwrap_or_default();
        let Some(indent) = indent else { return };
        for start in lines.into_iter().filter(|&s| s != close) {
            let line = self.src[start..].split('\n').next().unwrap_or("");
            if line.trim().is_empty() || line.starts_with(indent) {
                continue;
            }
            let ws = line.len() - line.trim_start_matches([' ', '\t']).len();
            let first = line[ws..].chars().next().map_or(0, char::len_utf8);
            self.error(
                start,
                start + ws + first,
                DiagnosticCode::MalformedMultilineString,
                "this line is indented less than the closing `\"\"\"`",
            );
        }
    }

    fn string_step(&mut self, pos: usize, open: usize) -> usize {
        let rest = &self.src[pos..];
        if rest.starts_with('"') {
            self.token(SyntaxKind::STRING_QUOTE, pos, pos + 1);
            self.modes.pop();
            pos + 1
        } else if rest.starts_with("#{") {
            self.token(SyntaxKind::INTERP_START, pos, pos + 2);
            self.modes.push(Mode::Interp {
                open: pos,
                depth: 0,
            });
            pos + 2
        } else if rest.starts_with(['\n', '\r']) {
            // Re-read the newline as code.
            self.error(
                open,
                pos,
                DiagnosticCode::UnterminatedString,
                "unterminated string literal",
            );
            self.modes.pop();
            pos
        } else {
            let (end, diagnostics) = string::scan_string_text(self.src, pos);
            self.token(SyntaxKind::STRING_TEXT, pos, end);
            self.lexed.diagnostics.extend(diagnostics);
            end
        }
    }

    fn token(&mut self, kind: SyntaxKind, start: usize, end: usize) {
        use SyntaxKind::*;
        match kind {
            L_PAREN | L_BRACK | L_BRACE | INTERP_START | MARKUP_HOLE_START => {
                self.brackets.push(kind);
            }
            R_PAREN | R_BRACK | R_BRACE | INTERP_END | MARKUP_HOLE_END => {
                self.brackets.pop();
            }
            _ => {}
        }
        self.lexed.tokens.push(Token {
            kind,
            range: range(start, end),
        });
    }

    fn error(
        &mut self,
        start: usize,
        end: usize,
        code: DiagnosticCode,
        message: impl Into<String>,
    ) {
        self.lexed.diagnostics.push(Diagnostic {
            range: range(start, end),
            code,
            message: message.into(),
            note: None,
            help: None,
        });
    }
}

/// The kind of `word` alone, as [`lex_with`] gives it. `None` if no class matches, as for a name
/// with a `-`.
pub(crate) fn classify_word(word: &str, features: SyntaxFeatures) -> Option<SyntaxKind> {
    let word_like = word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    (word_like.then(|| name::classify_name(word, features))).flatten()
}

fn range(start: usize, end: usize) -> TextRange {
    TextRange::new(TextSize::new(start as u32), TextSize::new(end as u32))
}

/// Also returns the code and message for an error.
fn classify(
    raw: Result<RawToken, ()>,
    text: &str,
    features: SyntaxFeatures,
) -> (SyntaxKind, Option<(DiagnosticCode, String)>) {
    let shown = || text.escape_debug();
    match raw {
        Ok(RawToken::Word) => match name::classify_name(text, features) {
            Some(kind) => (kind, None),
            None => (
                SyntaxKind::ERROR_TOKEN,
                Some((
                    DiagnosticCode::InvalidName,
                    format!(
                        "invalid name `{}`: not a lower, type, or upper name",
                        shown()
                    ),
                )),
            ),
        },
        Ok(RawToken::BadNumber) => (
            SyntaxKind::ERROR_TOKEN,
            Some((
                DiagnosticCode::InvalidNumber,
                format!("invalid number literal `{}`", shown()),
            )),
        ),
        Ok(raw) => (raw.into(), None),
        Err(()) => (
            SyntaxKind::ERROR_TOKEN,
            Some((
                DiagnosticCode::UnrecognizedCharacter,
                format!("unrecognized character `{}`", shown()),
            )),
        ),
    }
}

/// The tokens logos cuts directly. Kept apart from `SyntaxKind`, which also holds node kinds.
#[derive(Logos, Debug, Clone, Copy, PartialEq, Eq)]
enum RawToken {
    #[regex(r"[ \t]+")]
    Whitespace,
    #[regex(r"\r?\n")]
    Newline,
    #[regex(r"#[^\r\n]*", allow_greedy = true)]
    Comment,
    #[regex(r"##[^\r\n]*", allow_greedy = true)]
    DocComment,
    /// Names and reserved words, classified by `name::classify_name`.
    #[regex(r"[A-Za-z_][A-Za-z0-9_]*")]
    Word,

    #[token("\"")]
    Quote,
    #[token("\"\"\"")]
    TripleQuote,

    #[regex(r"[0-9][0-9_]*")]
    Int,
    /// Hex and binary integers (`0xFF` `0b1010`); the prefix is lowercase only. `0xFF` matches
    /// BadNumber with the same length, so this has a higher priority.
    #[regex(r"0x[0-9a-fA-F][0-9a-fA-F_]*|0b[01][01_]*", priority = 10)]
    RadixInt,
    #[regex(r"[0-9][0-9_]*\.[0-9][0-9_]*([eE][+-]?[0-9][0-9_]*)?", priority = 10)]
    Float,
    /// A number followed directly by letters (`1e9` `1.0e` `3px` `0o17` `0XFF`), and hex or
    /// binary fractions (`0x1.5`). The whole chunk becomes an error.
    /// `1.0e9` matches Float with the same length, so Float has a higher priority.
    #[regex(r"[0-9][0-9_]*(\.[0-9][0-9_]*)?[A-Za-z][A-Za-z0-9_]*|0[xb][0-9A-Za-z_]*\.[0-9][0-9A-Za-z_]*")]
    BadNumber,

    #[token("(")]
    LParen,
    #[token(")")]
    RParen,
    #[token("[")]
    LBrack,
    #[token("]")]
    RBrack,
    #[token("{")]
    LBrace,
    #[token("}")]
    RBrace,
    #[token(",")]
    Comma,
    #[token(".")]
    Dot,
    #[token("..")]
    Dot2,
    #[token(":")]
    Colon,
    #[token("=")]
    Eq,
    #[token("->")]
    ThinArrow,
    #[token("|")]
    Pipe,
    #[token("|>")]
    PipeGt,
    #[token("+")]
    Plus,
    #[token("-")]
    Minus,
    #[token("*")]
    Star,
    #[token("/")]
    Slash,
    #[token("%")]
    Percent,
    #[token("!")]
    Bang,
    #[token("?")]
    Question,
    #[token("==")]
    Eq2,
    #[token("!=")]
    Neq,
    #[token("<")]
    Lt,
    #[token("<=")]
    LtEq,
    /// `<-` is one token (`[grammar.lex]`): `a<-1` is not `a < -1`.
    #[token("<-")]
    LeftArrow,
    #[token(">")]
    Gt,
    #[token(">=")]
    GtEq,
    #[token("&&")]
    Amp2,
    #[token("||")]
    Pipe2,
    #[token("@")]
    At,
}

impl From<RawToken> for SyntaxKind {
    fn from(raw: RawToken) -> Self {
        use RawToken as R;
        use SyntaxKind as K;
        match raw {
            R::Whitespace => K::WHITESPACE,
            R::Newline => K::NEWLINE,
            R::Comment => K::COMMENT,
            R::DocComment => K::DOC_COMMENT,
            // `lex` handles these first with a diagnostic, so they never get here.
            R::Word | R::BadNumber => K::ERROR_TOKEN,
            R::Quote => K::STRING_QUOTE,
            R::TripleQuote => K::TRIPLE_QUOTE,
            R::Int | R::RadixInt => K::INT,
            R::Float => K::FLOAT,
            R::LParen => K::L_PAREN,
            R::RParen => K::R_PAREN,
            R::LBrack => K::L_BRACK,
            R::RBrack => K::R_BRACK,
            R::LBrace => K::L_BRACE,
            R::RBrace => K::R_BRACE,
            R::Comma => K::COMMA,
            R::Dot => K::DOT,
            R::Dot2 => K::DOT2,
            R::Colon => K::COLON,
            R::Eq => K::EQ,
            R::ThinArrow => K::THIN_ARROW,
            R::Pipe => K::PIPE,
            R::PipeGt => K::PIPE_GT,
            R::Plus => K::PLUS,
            R::Minus => K::MINUS,
            R::Star => K::STAR,
            R::Slash => K::SLASH,
            R::Percent => K::PERCENT,
            R::Bang => K::BANG,
            R::Question => K::QUESTION,
            R::Eq2 => K::EQ2,
            R::Neq => K::NEQ,
            R::Lt => K::LT,
            R::LtEq => K::LTEQ,
            R::LeftArrow => K::LEFT_ARROW,
            R::Gt => K::GT,
            R::GtEq => K::GTEQ,
            R::Amp2 => K::AMP2,
            R::Pipe2 => K::PIPE2,
            R::At => K::AT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DiagnosticCode::*;
    use SyntaxKind::*;

    /// Check each step separately so a cursor stuck at a mode boundary
    /// fails at that byte, even when the rest of the input cannot be lexed.
    #[test]
    fn cursor_crosses_utf8_errors_and_nested_markup_modes() {
        let pieces = [
            "<", "panel", "🌊", " ", "tip", "=", "\"", "é", "\"", ">", "{", "\"\"\"", "\n雪\n",
            "\"\"\"", "}", "朝", "</", "panel", ">",
        ];
        let src = pieces.concat();
        let mut lexer = Lexer {
            src: &src,
            features: SyntaxFeatures {
                markup: true,
                ..Default::default()
            },
            lexed: Lexed::default(),
            modes: vec![Mode::Code],
            multi_lines: Vec::new(),
            brackets: Vec::new(),
            tag_errors: Vec::new(),
        };
        let mut pos = 0;
        for piece in pieces {
            let mode = *lexer.modes.last().unwrap();
            let end = match mode {
                Mode::Code | Mode::Interp { .. } | Mode::MarkupHole { .. } => lexer.code_step(pos),
                Mode::Str { open } => lexer.string_step(pos, open),
                Mode::MultiStr { .. } => lexer.multi_string_step(pos),
                Mode::MarkupTag { open } => lexer.markup_tag_step(pos, open),
                Mode::MarkupContent { .. } => lexer.markup_content_step(pos),
                Mode::MarkupClose => lexer.markup_close_step(pos),
            };
            assert_eq!(end, pos + piece.len(), "{mode:?} at {piece:?}");
            let token = lexer.lexed.tokens.last().unwrap();
            assert_eq!(&src[token.range], piece);
            pos = end;
        }
        assert!(matches!(&lexer.modes[..], [Mode::Code]));
        assert_eq!(diagnostics(&lexer.lexed), [(MarkupText, 6, 10)]);
    }

    fn kinds(src: &str) -> Vec<SyntaxKind> {
        lex(src).tokens.iter().map(|t| t.kind).collect()
    }

    /// The code and the range of each diagnostic, in order.
    fn diagnostics(lexed: &Lexed) -> Vec<(DiagnosticCode, u32, u32)> {
        lexed
            .diagnostics
            .iter()
            .map(|d| (d.code, d.range.start().into(), d.range.end().into()))
            .collect()
    }

    #[test]
    fn 記号は最長一致で切る() {
        assert_eq!(
            kinds("|> || | -> - .. . == = <= >= != && @"),
            [
                PIPE_GT, WHITESPACE, PIPE2, WHITESPACE, PIPE, WHITESPACE, THIN_ARROW, WHITESPACE,
                MINUS, WHITESPACE, DOT2, WHITESPACE, DOT, WHITESPACE, EQ2, WHITESPACE, EQ,
                WHITESPACE, LTEQ, WHITESPACE, GTEQ, WHITESPACE, NEQ, WHITESPACE, AMP2, WHITESPACE,
                AT,
            ]
        );
    }

    #[test]
    fn コメントは行末までで改行を含まない() {
        assert_eq!(
            kinds("# a\n## b\r\n"),
            [COMMENT, NEWLINE, DOC_COMMENT, NEWLINE]
        );
    }

    #[test]
    fn 認識できない文字は診断を出して続ける() {
        let lexed = lex("( & ü )");
        assert_eq!(lexed.tokens.last().unwrap().kind, R_PAREN);
        assert_eq!(
            diagnostics(&lexed),
            [(UnrecognizedCharacter, 2, 3), (UnrecognizedCharacter, 4, 6)]
        );
    }

    #[test]
    fn 数値() {
        assert_eq!(
            kinds("42 1_000_000 3.14 1.0e9 2.5E-3"),
            [
                INT, WHITESPACE, INT, WHITESPACE, FLOAT, WHITESPACE, FLOAT, WHITESPACE, FLOAT
            ]
        );
    }

    #[test]
    fn 範囲の点2つは浮動小数点にしない() {
        assert_eq!(kinds("1..2"), [INT, DOT2, INT]);
        assert_eq!(kinds("1.x"), [INT, DOT, LOWER_NAME]);
    }

    #[test]
    fn 数値の直後の英字はかたまりごとエラー() {
        for src in ["1e9", "1.0e", "3px", "1.0e9x"] {
            let lexed = lex(src);
            assert_eq!(kinds(src), [ERROR_TOKEN], "{src}");
            let end = src.len() as u32;
            assert_eq!(diagnostics(&lexed), [(InvalidNumber, 0, end)], "{src}");
        }
        // A missing exponent digit makes everything up to the sign an error.
        assert_eq!(kinds("1.0e+"), [ERROR_TOKEN, PLUS]);
    }

    #[test]
    fn 十六進と二進の整数() {
        assert_eq!(
            kinds("0xFF 0xdead_BEEF 0b1010 0b1111_0000 0x0"),
            [
                INT, WHITESPACE, INT, WHITESPACE, INT, WHITESPACE, INT, WHITESPACE, INT
            ]
        );
        // A range or field after a binary integer still works.
        assert_eq!(kinds("0b1..0x2"), [INT, DOT2, INT]);
    }

    #[test]
    fn 接頭辞の誤りと十六進の小数はかたまりごとエラー() {
        for src in [
            "0XFF", "0B1", "0o17", "0x", "0b", "0xFG", "0b102", "0x_1", "0x1.5", "0b1.0",
        ] {
            let lexed = lex(src);
            assert_eq!(kinds(src), [ERROR_TOKEN], "{src}");
            assert_eq!(lexed.diagnostics.len(), 1, "{src}");
            assert_eq!(
                lexed.diagnostics[0].code,
                DiagnosticCode::InvalidNumber,
                "{src}"
            );
        }
    }

    #[test]
    fn 補間() {
        assert_eq!(kinds(r##""""##), [STRING_QUOTE, STRING_QUOTE]);
        assert_eq!(
            kinds(r##""#{x}""##),
            [
                STRING_QUOTE,
                INTERP_START,
                LOWER_NAME,
                INTERP_END,
                STRING_QUOTE
            ]
        );
        assert_eq!(
            kinds(r##""hello #{user.name}!""##),
            [
                STRING_QUOTE,
                STRING_TEXT,
                INTERP_START,
                LOWER_NAME,
                DOT,
                LOWER_NAME,
                INTERP_END,
                STRING_TEXT,
                STRING_QUOTE,
            ]
        );
    }

    #[test]
    fn 補間の中の括弧と文字列() {
        assert_eq!(
            kinds(r##""#{f({})}""##),
            [
                STRING_QUOTE,
                INTERP_START,
                LOWER_NAME,
                L_PAREN,
                L_BRACE,
                R_BRACE,
                R_PAREN,
                INTERP_END,
                STRING_QUOTE,
            ]
        );
        assert_eq!(
            kinds(r##""#{"#{x}"}""##),
            [
                STRING_QUOTE,
                INTERP_START,
                STRING_QUOTE,
                INTERP_START,
                LOWER_NAME,
                INTERP_END,
                STRING_QUOTE,
                INTERP_END,
                STRING_QUOTE,
            ]
        );
        assert_eq!(kinds("}"), [R_BRACE]);
    }

    #[test]
    fn 閉じていない文字列() {
        let lexed = lex("\"\nx");
        assert_eq!(kinds("\"\nx"), [STRING_QUOTE, NEWLINE, LOWER_NAME]);
        assert_eq!(diagnostics(&lexed), [(UnterminatedString, 0, 1)]);
        // Both the string and the interpolation are unclosed, each reported from where it opens
        // to the end of the input.
        let lexed = lex(r##""#{x"##);
        assert_eq!(kinds(r##""#{x"##), [STRING_QUOTE, INTERP_START, LOWER_NAME]);
        assert_eq!(
            diagnostics(&lexed),
            [
                (UnterminatedString, 0, 4),
                (UnterminatedInterpolation, 1, 4)
            ]
        );
    }

    #[test]
    fn 複数行文字列の本体は補間とエスケープした引用符を除いて一続き() {
        let src = "\"\"\"\n  a # b \\\"\"\" c\n  \"\"\"";
        let lexed = lex(src);
        assert_eq!(kinds(src), [TRIPLE_QUOTE, STRING_TEXT, TRIPLE_QUOTE]);
        assert_eq!(&src[lexed.tokens[1].range], "\n  a # b \\\"\"\" c\n");
        assert!(lexed.diagnostics.is_empty());
    }

    proptest::proptest! {
        #[test]
        fn 連結すると入力に戻る(src in "\\PC*") {
            let lexed = lex(&src);
            let text: String = lexed.tokens.iter().map(|t| &src[t.range]).collect();
            proptest::prop_assert_eq!(text, src);
        }

        /// Even with input biased toward multiline strings, interpolations and escapes, the tokens
        /// concatenate back to the input with no gaps.
        #[test]
        fn 文字列の部品でも連結すると入力に戻る(
            src in r##"("""|"|#\{|\}|\\|u\{|0x|0b|\n|  |[a-zA-Z0-9_]){0,40}"##
        ) {
            let lexed = lex(&src);
            let mut pos = 0;
            for token in &lexed.tokens {
                proptest::prop_assert_eq!(usize::from(token.range.start()), pos);
                pos = token.range.end().into();
            }
            proptest::prop_assert_eq!(pos, src.len());
        }
    }
}
