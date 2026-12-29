//! The value of the text of markup (experimental `markup`, `[fn.markup]`).

use rowan::NodeOrToken;

use crate::{SyntaxKind, SyntaxNode};

/// A part of the value of a run of text ([`markup_text`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkupText {
    /// Never empty, and never next to another `Text`.
    Text(String),
    /// `#{expr}`, an INTERP node.
    Interpolation(SyntaxNode),
}

/// The value of `run`, a MARKUP_TEXT_RUN. It is empty if the run is not a child.
///
/// White space that contains a line break is removed at the start and at the end of the run, and
/// becomes one space inside it. Other white space is kept. A hole with only comments is as if it
/// were not written.
pub fn markup_text(run: &SyntaxNode) -> Vec<MarkupText> {
    let mut parts = Vec::new();
    for child in run.children_with_tokens() {
        match (child, parts.last_mut()) {
            (NodeOrToken::Token(t), Some(MarkupText::Text(text)))
                if t.kind() == SyntaxKind::MARKUP_TEXT =>
            {
                text.push_str(t.text());
            }
            (NodeOrToken::Token(t), _) if t.kind() == SyntaxKind::MARKUP_TEXT => {
                parts.push(MarkupText::Text(t.text().to_owned()));
            }
            (NodeOrToken::Node(n), _) if n.kind() == SyntaxKind::INTERP => {
                parts.push(MarkupText::Interpolation(n));
            }
            _ => {}
        }
    }
    let last = parts.len().saturating_sub(1);
    for (i, part) in parts.iter_mut().enumerate() {
        if let MarkupText::Text(text) = part {
            *text = without_line_breaks(text, i == 0, i == last);
        }
    }
    parts.retain(|part| !matches!(part, MarkupText::Text(text) if text.is_empty()));
    parts
}

/// `text` with one space for each stretch of white space that contains a line break, and nothing
/// for one at the start if it is the `first` part of its run, and at the end if it is the `last`.
fn without_line_breaks(text: &str, first: bool, last: bool) -> String {
    let is_space = |c: char| matches!(c, ' ' | '\t' | '\r' | '\n');
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let space = rest.len() - rest.trim_start_matches(is_space).len();
        let (white, after) = rest.split_at(space);
        let removed = first && out.is_empty() || last && after.is_empty();
        match white.contains('\n') {
            true if removed => {}
            true => out.push(' '),
            false => out.push_str(white),
        }
        let word = after.find(is_space).unwrap_or(after.len());
        out.push_str(&after[..word]);
        rest = &after[word..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SyntaxFeatures, parse_with};

    /// The values of the runs in `<p>src</p>`, with `#{}` for an interpolation.
    fn runs(src: &str) -> Vec<String> {
        let src = format!("fn f() {{ <p>{src}</p> }}\n");
        let features = SyntaxFeatures {
            markup: true,
            ..Default::default()
        };
        let parse = parse_with(&src, features);
        assert!(parse.diagnostics().is_empty(), "{}", parse.debug_dump());
        (parse.syntax().descendants())
            .filter(|n| n.kind() == SyntaxKind::MARKUP_TEXT_RUN)
            .map(|run| {
                let parts = markup_text(&run).into_iter();
                parts
                    .map(|part| match part {
                        MarkupText::Text(text) => text,
                        MarkupText::Interpolation(_) => "#{}".into(),
                    })
                    .collect()
            })
            .collect()
    }

    /// `[fn.markup]`: only white space with a line break is changed.
    #[test]
    fn white_space() {
        for (src, expected) in [
            ("a", "a"),
            (" a  b ", " a  b "),
            ("  ", "  "),
            ("\n  a\n", "a"),
            ("\r\n  a\r\n", "a"),
            ("a \t\n\n  b", "a b"),
            ("\n", ""),
            (" \n ", ""),
            ("\n  #{x}\n  ", "#{}"),
            ("\n  #{x}\n  #{y}", "#{} #{}"),
            ("a\n#{x}\nb", "a #{} b"),
            ("a #{x}, #{y}", "a #{}, #{}"),
            ("a # \"b\" \\", "a # \"b\" \\"),
        ] {
            assert_eq!(runs(src), [expected], "{src:?}");
        }
    }

    /// `[fn.markup]`: a hole with only comments changes nothing, and does not divide the text.
    #[test]
    fn holes_with_only_comments() {
        for (src, expected) in [
            (
                "\n  Hello,\n  {# to the user\n  }\n  world\n",
                "Hello, world",
            ),
            ("a{# b\n}c", "ac"),
            ("a {# b\n}c", "a c"),
            ("a {# b\n} c", "a  c"),
            ("a {# b\n}\nc", "a c"),
            ("\n  {# b\n  # c\n  }\n  ", ""),
            ("#{x}\n{# b\n}\n#{y}", "#{} #{}"),
        ] {
            assert_eq!(runs(src), [expected], "{src:?}");
        }
    }
}
