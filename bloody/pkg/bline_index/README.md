# bline_index

Converts byte offsets in a UTF-8 text to lines and columns and back, with columns in UTF-8 bytes,
UTF-16 code units (what the Language Server Protocol uses by default) or Unicode scalar values.

```blood
let index = bline_index.LineIndex.new("let x = 1\nlet ü = 2\n")
let lc = index.line_col(16)                                  // LineCol { line: 1, col: 6 }
let wide = index.to_wide(bline_index.WideEncoding.Utf16, lc)  // .Some(WideLineCol { line: 1, col: 5 })
let back = index.offset(lc)                                  // .Some(16)
```

Lines and columns start at 0, offsets and columns are `u32`, and a line ends after its `\n`
(`\r` is an ordinary character).

- `LineIndex.new(text)`, `index.len()`.
- `index.try_line_col(offset) -> Option<LineCol>`: `.None` past the end or inside a character;
  `index.line_col(offset)` traps in those cases.
- `index.offset(LineCol) -> Option<u32>`: `.None` past the last line; the column is not checked.
- `index.to_wide(enc, LineCol) -> Option<WideLineCol>` and
  `index.to_utf8(enc, WideLineCol) -> Option<LineCol>` with `WideEncoding.Utf16` or `.Utf32`.
- `index.line(n) -> Option<TextRange>` (including the `\n`) and
  `index.lines(range) -> Vec<TextRange>` (the non-empty pieces of `range` within one line each).
- `WideEncoding.measure(enc, text)`: the length of `text` in that unit.
- `TextRange { start, end }` with `new`, `up_to`, `len`, `is_empty`, `contains`,
  `contains_inclusive` and `contains_range`.

The answers, including where they are `.None`, are those of the Rust crate `line-index` 0.1.2;
the tests compare every query over a set of edge-case texts against a report recorded from it.

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License 2.0
(`LICENSE-APACHE`), at your option.

This package is a port of `line-index`; their notices are in `NOTICE.md`.
