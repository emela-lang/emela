# bcmark

CommonMark as a stream of events in the shape of the Rust crate
[`pulldown-cmark`](https://crates.io/crates/pulldown-cmark) 0.13, and an HTML writer that writes them
byte for byte as `pulldown_cmark::html::push_html` does. The parsing is done by Blood's `md`
package (CommonMark 0.31.2); this package turns its block and inline events into a flat list of
`bcmark.Event`s and writes HTML from them.

```blood
let events = bcmark.parse("Some *text* with `code`.")
let html = bcmark.to_html(events)   // "<p>Some <em>text</em> with <code>code</code>.</p>\n"
```

Working on the events between the two steps is the point: a caller can replace code blocks with
highlighted HTML, or turn raw HTML into text, and still get `pulldown-cmark`'s output for the rest.

## What matches `pulldown-cmark`

- `parse` is `pulldown_cmark::Parser::new` (no extensions): no tables, task lists, strikethrough
  or footnotes. Text is decoded; paragraphs inside a tight list have no `Paragraph` tags.
- `push_html` writes the same bytes as `push_html`: `<br />`, `<hr />`, body text escaped as
  `&amp; &lt; &gt;` only, attributes with quotes escaped too, URLs with `escape_href`'s
  percent-encoding, and a newline before a block unless the output already ends with one.
- A code or HTML block that runs to the end of an input without a final newline keeps the input
  as it is (no newline added), as in `pulldown-cmark`.

`testdata/pulldown_cases.txt` holds Markdown inputs with the HTML that the `pulldown-cmark` 0.13.6
command (without options) writes for them; `cmark_tests.blood` checks every one. A property test also
parses random Markdown and checks that every `Start` event is closed by the `End` of the same
tag, innermost first.

## Limits

- The info string of a fence has its backslash escapes resolved but not its entities.
- Only the constructs of CommonMark without extensions are produced; `Tag.Strikethrough` exists
  for callers that build events themselves.

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License 2.0
(`LICENSE-APACHE`), at your option.

This package is a port of `pulldown-cmark`; their notices are in `NOTICE.md`.
