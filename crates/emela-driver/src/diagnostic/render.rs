//! Renders diagnostics as terminal text (ariadne).

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use ariadne::{Cache, Color, Config, FnCache, IndexType, Label, Report, ReportKind};

use crate::diagnostic::{Diagnostic, HELP_PREFIX, Location, Severity, Span};
use crate::source::SourceDb;

/// Lists all diagnostics separated by blank lines, followed by a count summary.
pub fn render(diagnostics: &[Diagnostic], sources: &SourceDb, color: bool) -> String {
    let mut out = String::new();
    let mut cache = source_cache(sources);
    for (i, diagnostic) in diagnostics.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&render_with(diagnostic, sources, &mut cache, color));
    }
    if let Some(summary) = summary(diagnostics) {
        if !diagnostics.is_empty() {
            out.push('\n');
        }
        out.push_str(&summary);
        out.push('\n');
    }
    out
}

/// `2 errors, 1 warning`, singular for one. `None` if there are neither.
pub fn summary(diagnostics: &[Diagnostic]) -> Option<String> {
    let errors = diagnostics.iter().filter(|d| d.is_error()).count();
    let warnings = diagnostics.len() - errors;
    let count = |n: usize, word: &str| {
        if n == 1 {
            format!("1 {word}")
        } else {
            format!("{n} {word}s")
        }
    };
    match (errors, warnings) {
        (0, 0) => None,
        (e, 0) => Some(count(e, "error")),
        (0, w) => Some(count(w, "warning")),
        (e, w) => Some(format!("{}, {}", count(e, "error"), count(w, "warning"))),
    }
}

pub fn render_one(diagnostic: &Diagnostic, sources: &SourceDb, color: bool) -> String {
    render_with(diagnostic, sources, &mut source_cache(sources), color)
}

/// The texts of `sources` for [`render_with`], by display path.
///
/// ariadne splits a file into lines when a diagnostic first shows it. `sources` holds the whole
/// bundled core besides the project, so one cache is shared by all the diagnostics of a report:
/// the cost of a diagnostic then does not depend on the size of the sources.
pub(crate) fn source_cache(sources: &SourceDb) -> impl Cache<String> {
    let texts: HashMap<String, &str> = sources
        .iter()
        .map(|(_, file)| (sources.display_path(file.path()), file.text()))
        .collect();
    FnCache::new(move |path: &String| {
        texts
            .get(path)
            .map(|text| with_line_breaks_of_emela(text))
            .ok_or_else(|| format!("no source `{path}`"))
    })
}

/// `text` as ariadne has to see it for the lines to be those of Emela.
///
/// ariadne also ends a line at a CR without an LF and at U+000B, U+000C, U+0085, U+2028 and U+2029,
/// none of which ends a line of a source (`[lex.source]`). Each is replaced by a space of the same
/// length in bytes, because positions are counted in bytes.
fn with_line_breaks_of_emela(text: &str) -> Cow<'_, str> {
    const SEPARATORS: [char; 6] = ['\r', '\x0B', '\x0C', '\u{85}', '\u{2028}', '\u{2029}'];
    let mut out = String::new();
    let mut kept = 0;
    for (at, separator) in text.match_indices(SEPARATORS) {
        let end = at + separator.len();
        if separator == "\r" && text[end..].starts_with('\n') {
            continue;
        }
        out.push_str(&text[kept..at]);
        out.push(match separator.len() {
            1 => ' ',
            2 => '\u{A0}',
            _ => '\u{2003}',
        });
        kept = end;
    }
    if kept == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[kept..]);
    Cow::Owned(out)
}

/// [`render_one`] with the [`source_cache`] of `sources`.
pub(crate) fn render_with(
    diagnostic: &Diagnostic,
    sources: &SourceDb,
    cache: &mut impl Cache<String>,
    color: bool,
) -> String {
    // The heading follows rustc: `error[E2003]`, or just `error` without a code.
    let (word, kind_color) = match diagnostic.severity {
        Severity::Error => ("error", Color::Red),
        Severity::Warning => ("warning", Color::Yellow),
    };
    let heading = match diagnostic.code {
        Some(code) => format!("{word}[{code}]"),
        None => word.to_owned(),
    };
    let kind = ReportKind::Custom(&heading, kind_color);
    let config = Config::default()
        .with_color(color)
        .with_index_type(IndexType::Byte);

    let span = |span: Span| -> (String, Range<usize>) {
        let path = sources.display_path(sources[span.file].path());

        (path, span.range.start().into()..span.range.end().into())
    };
    // ariadne lays labels out in the given order and splits frames when the position goes back,
    // so pass them sorted by file and position.
    let mut labels: Vec<(Span, Option<&str>)> = Vec::new();
    // A label with a message at the primary location stands for it.
    if let Some(Location::Span(primary)) = diagnostic.location
        && !diagnostic.labels.iter().any(|l| l.span == primary)
    {
        labels.push((primary, None));
    }
    labels.extend(
        diagnostic
            .labels
            .iter()
            .map(|label| (label.span, Some(label.message.as_str()))),
    );
    labels.sort_by_key(|(span, _)| (span.file, span.range.start(), span.range.end()));

    // A diagnostic without a source range gets just its path after ariadne's heading.
    let (report_span, path_only) = match &diagnostic.location {
        Some(Location::Span(s)) => (span(*s), None),
        Some(Location::File(file)) => (
            span(Span::new(*file, Default::default())),
            Some(sources.display_path(sources[*file].path())),
        ),
        Some(Location::Path(path)) => ((String::new(), 0..0), Some(sources.display_path(path))),
        // Without a primary span, ariadne takes the heading position from the first
        // label's *character* offset and reads it as a byte offset, which lands in the
        // wrong column (or inside a character) after multibyte text (#1673). Give it
        // the first label's byte span as the report span instead.
        None => match labels.first() {
            Some((first, _)) => (span(*first), None),
            None => ((String::new(), 0..0), None),
        },
    };

    let mut builder = Report::build(kind, report_span.clone())
        .with_config(config)
        .with_message(&diagnostic.message);
    for (label_span, message) in labels {
        let label = Label::new(span(label_span));
        builder.add_label(match message {
            Some(message) => label.with_message(message).with_color(Color::Blue),
            // A label without a message is invisible without color, so give it an empty message to
            // get the underline.
            None => label
                .with_message("")
                .with_color(match diagnostic.severity {
                    Severity::Error => Color::Red,
                    Severity::Warning => Color::Yellow,
                }),
        });
    }

    let mut buf = Vec::new();
    builder
        .finish()
        .write(cache, &mut buf)
        .expect("writing to a Vec does not fail");
    let mut out = String::from_utf8(buf).expect("ariadne emits UTF-8");
    if !color {
        // ariadne 0.6 colors `ReportKind::Custom` even with `with_color(false)`, so strip it.
        out = strip_ansi(&out);
    }
    if let Some(path) = path_only {
        out = insert_after_first_line(&out, &format!("   ─[ {path} ]\n"));
    }
    // ariadne only prints notes inside the source frame, so list them after the frame ourselves.
    for note in &diagnostic.notes {
        match note.strip_prefix(HELP_PREFIX) {
            Some(help) => out.push_str(&format!("   = help: {help}\n")),
            None => out.push_str(&format!("   = note: {note}\n")),
        }
    }
    out
}

fn insert_after_first_line(text: &str, insert: &str) -> String {
    match text.find('\n') {
        Some(i) => format!("{}{insert}{}", &text[..=i], &text[i + 1..]),
        None => format!("{text}\n{insert}"),
    }
}

/// Removes color codes of the form `ESC [ ... m`.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for c in chars.by_ref() {
                if c == 'm' {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only LF and CR LF end a line (`[lex.source]`). The other characters that some tools take as
    /// the end of a line leave the line numbers and the columns after them as they are.
    #[test]
    fn only_a_newline_ends_a_line() {
        for separator in ["\r", "\u{b}", "\u{c}", "\u{85}", "\u{2028}", "\u{2029}"] {
            let text =
                format!("# {separator} {separator}\r\nfn a() {{\n  f(\"a{separator}b\", y)\n}}\n");
            let mut sources = SourceDb::new();
            let file = sources.add("/p/a.emel", &text);
            let at = u32::try_from(text.find('y').unwrap()).unwrap();
            let span = Span::new(file, line_index::TextRange::new(at.into(), (at + 1).into()));
            let out = render_one(&Diagnostic::error("here").with_span(span), &sources, false);
            assert!(out.contains("a.emel:3:12 ]"), "{separator:?}: {out}");
            assert!(
                out.contains("3 │   f(\"a b\", y)\n"),
                "{separator:?}: {out}"
            );
        }
    }

    /// A diagnostic with labels but no primary span (E4405 when the leak place is none)
    /// takes its heading position from the first label. The column counts Unicode scalar
    /// values (`[diag]`), also after multibyte text on earlier lines (#1673).
    #[test]
    fn a_label_only_diagnostic_heads_at_its_label_after_multibyte_text() {
        for comment in [
            "# 例",
            "# 値を一つずつ渡す。受け取った値が順に増えているかを後から調べる。",
        ] {
            let text = format!(
                "{comment}\nfn main() {{\n  push = |sink| sink.yield(8)\n  for n <- push {{\n    assert n == 8\n  }}\n}}\n"
            );
            let mut sources = SourceDb::new();
            let file = sources.add("/p/main.emel", &text);
            let at = text.find("push {").unwrap();
            let span = Span::new(
                file,
                line_index::TextRange::new(at.try_into().unwrap(), (at + 4).try_into().unwrap()),
            );
            let out = render_one(
                &Diagnostic::error("here").with_label(span, "received by this function"),
                &sources,
                false,
            );
            assert!(out.contains("main.emel:4:12 ]"), "{comment}: {out}");
        }
    }

    /// The cache that the diagnostics of a report share must not carry anything from one to the
    /// next: files alternate, a label is in another file, and one diagnostic has no position.
    #[test]
    fn a_report_renders_each_diagnostic_as_it_is_alone() {
        let mut sources = SourceDb::new();
        let a = sources.add("/p/a.emel", "fn a() {\n  x\n}\n");
        let b = sources.add("/p/b.emel", "# é\nfn b() {\n  y\n}\n");
        let at = |file, start: u32, end: u32| {
            Span::new(file, line_index::TextRange::new(start.into(), end.into()))
        };
        let diagnostics = [
            Diagnostic::error("in a").with_span(at(a, 11, 12)),
            Diagnostic::error("in b, with a label in a")
                .with_span(at(b, 16, 17))
                .with_label(at(a, 3, 4), "here"),
            Diagnostic::error("nowhere"),
            Diagnostic::error("in a again").with_span(at(a, 3, 4)),
        ];
        for color in [false, true] {
            let alone: Vec<String> = diagnostics
                .iter()
                .map(|d| render_one(d, &sources, color))
                .collect();
            assert!(alone[1].contains("a.emel") && alone[1].contains("b.emel"));
            assert_eq!(
                render(&diagnostics, &sources, color),
                format!("{}\n4 errors\n", alone.join("\n"))
            );
        }
    }
}
