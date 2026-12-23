# diag

Renders source diagnostics (a heading, labelled spans in framed source excerpts, help and notes)
as text that is byte for byte what the Rust crate [`ariadne`](https://crates.io/crates/ariadne)
0.6.0 writes with colour turned off. A compiler ported from Rust keeps its diagnostic snapshots.

```blood
let sources = diag.Sources.new()
sources.add("main.emel", "let x: Int = \"text\"\n")
let report = diag.Report.build(diag.Kind.Custom("error[E3001]"), diag.Span.new("main.emel", 13, 19))
    .with_config(diag.Config { index_type: diag.IndexType.Byte })
    .with_message("mismatched types")
    .with_label(diag.Label.new(diag.Span.new("main.emel", 13, 19)).with_message("expected `Int`, found `String`"))
report.write(sources)
```

```text
error[E3001]: mismatched types
   ╭─[ main.emel:1:14 ]
   │
 1 │ let x: Int = "text"
   │              ───┬──
   │                 ╰──── expected `Int`, found `String`
───╯
```

## API

- `Sources.new()`, `sources.add(id, text)` (the id is also the name shown), `Sources.single(text)`
  (one unnamed source, id `""`, shown as `<unknown>`), `sources.add_source(id, Source)`.
- `Source.new(text)` splits lines at `\n`, `\r\n`, `\r`, VT, FF, U+0085, U+2028 and U+2029;
  `offset_line`, `byte_line`, `line_range`, `line`, `lines` and `line_text` answer what
  `ariadne::Source` answers.
- `Span.new(source, start, end)`; offsets are bytes or characters according to the config.
- `Label.new(span)`, `.with_message(m)`, `.with_order(n)`, `.with_priority(n)`.
- `Report.build(kind, span)` with `Kind.Error`, `.Warning`, `.Advice` or `.Custom(heading)`;
  `.with_code(c)`, `.with_message(m)`, `.with_label(l)`, `.with_help(h)`, `.with_note(n)`,
  `.with_config(c)` and the in-place `add_label`, `add_help`, `add_note`.
- `Config { cross_gap, label_attach, compact, underlines, multiline_arrows, tab_width, char_set,
  index_type }` with `ariadne`'s defaults (`IndexType.Char`, `CharSet.Unicode`, tab width 4).
- `report.write(sources) -> str`.

## Fidelity

`report.write` follows `ariadne`'s `write.rs` step for step, including its quirks (a location in
bytes taken from a label is read as a byte offset after it became a character offset; tab stops
count characters; widths come from `unicode-width` 0.2). Labels whose source is missing or whose
span lies past the end are left out, as `ariadne` leaves them out (it also prints a line to
stderr; this package does not).

Not covered: colour (the output equals `ariadne`'s with colour off and ANSI sequences removed,
which also drops the colour `ariadne` keeps on `Custom` headings), and the `Cache` trait (sources
are given up front).

The tests replay 832 reports recorded from `ariadne` 0.6.0: its own test cases (including every
byte span of `byte_spans_never_crash`) and 700 random reports over several sources with tabs,
CRLF, wide and combining characters, overlapping, empty and multi-line labels, notes and help,
mostly in the configuration of a compiler driver (custom heading, byte offsets) and the rest with
random settings. `ariadne` panics on 29 of the generated cases; those are left out.
