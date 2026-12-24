# bpretty

A Wadler-style pretty printer. Build a document from text, line breaks that may turn into
spaces, nesting and groups, then render it at a page width. Its layout decisions are those of the
Rust crate [`pretty`](https://crates.io/crates/pretty) 0.12.5 (`RcDoc` with `render_fmt`), so a
formatter ported from Rust prints byte for byte what the original printed.

```blood
let a: bpretty.Arena<bpretty.Static> = bpretty.Arena.new()
let open = a.text("call(")
let first = a.text("first")
let second = a.text("second")
let comma = a.text(",")
let sep = a.append(comma, a.line())
let args = a.intersperse([first, second], sep)
let body = a.nest(a.append(a.line_(), args), 4)
let close = a.text(")")
let doc = a.group(a.concat([open, body, a.line_(), close]))
bpretty.render(mut a, doc, 80)   // "call(first, second)"
bpretty.render(mut a, doc, 10)   // "call(\n    first,\n    second\n)"
```

## Documents

Documents live in an `Arena<T>` and are named by `Doc` handles, which are `Copy`: one
sub-document can appear in several places (two alternative layouts, say) without being copied.

- `Arena.new()`, `a.nil()`, `a.text(s)` (no line breaks; `""` is `nil`), `a.space()`,
  `a.hardline()`.
- `a.line()` (a break, or a space when flat), `a.line_()` (a break, or nothing when flat),
  `a.softline()` and `a.softline_()` (the same, each in its own group).
- `a.append(x, y)`, `a.concat(docs)`, `a.intersperse(docs, sep)`.
- `a.group(x)`: flat if it fits, otherwise its breaks are broken.
- `a.nest(x, offset)`: more (or, when negative, less) indentation after each break in `x`.
- `a.flat_alt(broken, flat)`: one document when its group is broken, another when flat.
- `a.column(t)` and `a.nesting(t)`: a document that depends on the current column or
  indentation. `t` is a value of the caller's type `T`, which implements
  `bpretty.Thunk { fn force(t: Self, mut arena: Arena<Self>, value: u64) -> Doc }`; rendering
  calls `force` with the column or indentation and lays out what it returns. `force` may build
  new documents and render others itself. `bpretty.Static` is the `T` for documents without such
  parts.
- `render(mut a, doc, width) -> str`, and `text_width(s)`: the columns a text counts for.

## Layout rules

These are `pretty` 0.12.5's, including the less obvious ones:

- A text counts its byte length when it is ASCII and its `unicode-width` display width
  otherwise.
- A group is flat when it fits together with everything after it up to the next break that is
  already decided to break (the rest of the document, read in broken mode).
- The indentation after a hard line is that of the piece that follows it, not of the line's own
  nesting.
- `append` with `nil` returns the other side, `group` of a group, of `nil` or of an ASCII text
  returns it unchanged, and `nest` by 0 or of `nil` returns it unchanged.

Not covered: annotations, `union`, `fail`, `align`/`hang`/`indent` (build them from `column`
and `nesting`).

The tests port the `pretty` crate's own tests and render 400 random documents (with
`column`/`nesting` parts) at 8 widths each, comparing with output recorded from the Rust crate.
A property test checks laws over random documents: a group at an unbounded width is laid out
flat, layout at any width changes only spaces and line breaks, `group` of a group and `append`
with `nil` change nothing.

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License 2.0
(`LICENSE-APACHE`), at your option.

This package is a port of `pretty`; their notices are in `NOTICE.md`.
