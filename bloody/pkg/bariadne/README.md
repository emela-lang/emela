# bariadne

Renders source diagnostics (a heading, labelled spans in framed source excerpts, help and notes)
as text that is byte for byte what the Rust crate [`ariadne`](https://crates.io/crates/ariadne)
0.6.0 writes, with colour (ANSI escape sequences, as `ariadne` writes them through `yansi` 1.0)
or without. A compiler ported from Rust keeps its diagnostic snapshots and its coloured terminal
output.

```blood
let sources = bariadne.Sources.new()
sources.add("main.emel", "let x: Int = \"text\"\n")
let report = bariadne.Report.build(bariadne.Kind.Error, bariadne.Span.new("main.emel", 13, 19))
    .with_config(bariadne.Config { color: false, index_type: bariadne.IndexType.Byte })
    .with_code("E3001")
    .with_message("mismatched types")
    .with_label(bariadne.Label.new(bariadne.Span.new("main.emel", 13, 19)).with_message("expected `Int`, found `String`"))
report.write(sources)
```

```text
[E3001] Error: mismatched types
   ╭─[ main.emel:1:14 ]
   │
 1 │ let x: Int = "text"
   │              ───┬──
   │                 ╰──── expected `Int`, found `String`
───╯
```

With `color: true` (the default) the same report has the heading in red, the frame in grey
(colours 246 and 240 of the 8-bit palette), source text outside labels in colour 249, and each
label's span, underline and arrows in the label's colour (`Label.with_color`); a label without
a colour is drawn plain.

## API

- `Sources.new()`, `sources.add(id, text)` (the id is also the name shown), `Sources.single(text)`
  (one unnamed source, id `""`, shown as `<unknown>`), `sources.add_source(id, Source)`.
- `Source.new(text)` splits lines at `\n`, `\r\n`, `\r`, VT, FF, U+0085, U+2028 and U+2029;
  `offset_line`, `byte_line`, `line_range`, `line`, `lines` and `line_text` answer what
  `ariadne::Source` answers.
- `Span.new(source, start, end)`; offsets are bytes or characters according to the config.
- `Label.new(span)`, `.with_message(m)`, `.with_order(n)`, `.with_priority(n)`, `.with_color(c)`.
- `Report.build(kind, span)` with `Kind.Error`, `.Warning`, `.Advice` or `.Custom(heading, color)`;
  `.with_code(c)`, `.with_message(m)`, `.with_label(l)`, `.with_help(h)`, `.with_note(n)`,
  `.with_config(c)` and the in-place `add_label`, `add_help`, `add_note`.
- `Config { cross_gap, label_attach, compact, underlines, multiline_arrows, color, tab_width,
  char_set, index_type }` with `ariadne`'s defaults (colour on, `IndexType.Char`,
  `CharSet.Unicode`, tab width 4).
- `Color`: `yansi`'s colours (`Red`, `BrightRed`, ..., `Primary`, `Fixed(n)`, `Rgb(r, g, b)`).
- `report.write(sources) -> str`.

## Fidelity

`report.write` follows `ariadne`'s `write.rs` step for step, including its quirks (a location in
bytes taken from a label is read as a byte offset after it became a character offset; tab stops
count characters; widths come from `unicode-width` 0.2). Labels whose source is missing or whose
span lies past the end are left out, as `ariadne` leaves them out (it also prints a line to
stderr; this package does not).

Colour follows `ariadne` too: every coloured piece is `ESC[<code>m`, the piece, `ESC[0m`, one
source character or margin character at a time, so the sequences are many but the same.
`ariadne`'s two colour quirks are kept: a `Custom` heading is coloured even with colour off (strip
`ESC[...m` if that is unwanted), and a label's colour is dropped when it is added to a report
whose configuration has colour off at that moment, so set the configuration before adding labels.

Not covered: the `Cache` trait (sources are given up front), background colours and text
attributes (`ariadne` uses neither).

The tests replay reports recorded from `ariadne` 0.6.0 (with `yansi` 1.0.1):

- `testdata/reports.txt`, 832 reports with colour off: `ariadne`'s own test cases (including
  every byte span of `byte_spans_never_crash`) and 700 random reports over several sources with
  tabs, CRLF, wide and combining characters, overlapping, empty and multi-line labels, notes and
  help, mostly in the configuration of a compiler driver (custom heading, byte offsets) and the
  rest with random settings;
- `testdata/reports_color.txt`, 458 reports with colour on: the same `ariadne` cases with
  coloured labels, every kind in both character sets, and 300 random reports with random label
  and heading colours (`Fixed`, `Rgb`, named and bright colours, and none), a sixth of them with
  colour off to check that label colours are dropped.

`ariadne` panics on some generated cases (29 and 11); those are left out. In the files a case is
a run of lines (`config`, `source`, `kind`, `code`, `message`, `span`, `label`, `help`, `note`)
with texts in hex, ending in `expect` followed by the output with `\\`, `\n` and `\e` for a
backslash, a newline and ESC.

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License 2.0
(`LICENSE-APACHE`), at your option.

This package is a port of `ariadne`; their notices are in `NOTICE.md`.
