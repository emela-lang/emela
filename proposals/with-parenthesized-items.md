---
title: Parenthesized item lists for with
authors: [somnicattus]
status: implemented
issue:
touches: [grammar.expr, effect.with, fmt.wrap]
requires: []
related: [handler-init-arguments, unbound-member-item]
pr: 1000
decided: 2026-12-04
---

# Parenthesized item lists for with

## Summary

- A `with` expression MAY enclose its item list in parentheses (`with (item1, item2, ...) { body }`), both on a single line and across multiple lines.
- Because rule 2 of `[lex.continuation]` treats line breaks inside `(` and `)` as continuations, parenthesized `with` item lists can span multiple lines and end with a trailing comma without changing lexical analysis.
- A trailing comma is allowed in both forms (`with A, { ... }` and `with (A,) { ... }`), matching `[grammar.notation]`.
- The formatter (`[fmt.wrap]`) collapses a `with` item list that fits on one line without parentheses or a trailing comma, and wraps a multi-item list that does not fit by enclosing it in parentheses, one item per line with a trailing comma.

## Motivation

In `[grammar.expr]`, a `with` expression is written as:

```ebnf
with_expr = "with" with_item { "," with_item } block
```

Unlike `layer` (`layer_decl` in `[grammar.decl]`, which encloses its items in `{ ... }` and separates them with `sep = "," | NL`), the item list of `with` has no enclosing delimiter. Under `[lex.continuation]`, a line break outside `(` and `[` is not a line continuation after `with` or `,`. As a result, a `with` expression with several items cannot be broken across lines between items:

```emel
# compile error: the line break after `,` is not a continuation
with PostgresUsers(url: db_url),
  WorkerKv(binding: kv) {
  run_server()
}
```

This becomes a practical obstacle whenever a `with` lists:

- named items (`with primary = PrimaryDb(url: a), replica = ReplicaDb(url: b) { ... }`),
- label items (`with AuditLog by Console, Metrics by InMemory { ... }`),
- handler member items (`with src = Files.Open(path: in_path), dst = Files.Create(path: out_path) { ... }`),
- a layer followed by overrides (`with AppLive, WorkerKv(binding: kv), FixedClock(now: t0) { ... }`), or parameterized layers as proposed in #999 (`layer-parameters`).

None of named items, label items, or per-`with` overrides can be moved into a `layer` (`[effect.layer]`), and passing arguments to layers (#999) makes `with` headers longer even when items are bundled. At present, the only places where a line break is allowed in a `with` header are inside an individual item's `(...)` or `[...]`, and `[fmt.wrap]` defines no way for `emela fmt` to wrap a `with` header that exceeds the 100-column limit (`[fmt.io]`).

In addition, `[grammar.notation]` states that a trailing comma is allowed everywhere in a list, but the parser currently rejects a trailing comma in `with` (`with A, { ... }`).

## Proposal

### Syntax

Extend `with_expr` in `[grammar.expr]` so that the item list MAY be enclosed in parentheses:

```ebnf
with_expr  = "with" ( with_items | "(" with_items ")" ) block
with_items = with_item { "," with_item }
```

- At least one `with_item` is required in both forms. `with () { ... }` is a syntax error (E1101).
- A trailing comma is allowed in both forms (`with A, { ... }` and `with (A,) { ... }`), matching `[grammar.notation]`.
- Inside `(...)`, line breaks are removed during lexical analysis by rule 2 of `[lex.continuation]`.
- Both single-line and multi-line parenthesized forms are valid:

```emel
with (AppBase, FixedClock) {
  greet(1)
}

with (
  PostgresUsers(url: db_url),
  WorkerKv(binding: kv),
  log = ConsoleLogger,
) {
  run_server()
}
```

- Because `with_item` never starts with `(`, and `with` is a reserved word (`[kw.reserved]`), `with (` is syntactically unambiguous.
- `[lex.continuation]` does not change. Outside parentheses, a line break between `with` items remains a statement terminator (`NL`), and unparenthesized `with` remains single-line between items.

### Meaning

Enclosing the item list of `with` in parentheses has no effect on meaning (`[effect.with]`). Argument evaluation order, precedence among unnamed items, requirement satisfaction, scoping of named items, initialization order, and release order (`[dyn.with]`) are identical to the unparenthesized form.

### Typing rules

No change.

### Formatter (`[fmt.wrap]`)

- A `with` item list is formatted on one line without parentheses and without a trailing comma (`with A, B {`) if the header up to `{` fits within the line width (`[fmt.io]`) and contains no comments or constructs that force a line break inside the item list.
  - Parentheses written on a `with` whose header up to `{` fits on one line (`with (A, B) { ... }`), or a short multi-line `with (...)` whose header fits on one line, are collapsed to `with A, B {` (as argument lists collapse in `[fmt.wrap]` and redundant braces on a single-line closure body are removed in `[fmt.closure]`).
  - A trailing comma on a single-line `with` (`with A, { ... }`, `with (A,) { ... }`) is removed.
- When a `with` has two or more items and the header up to `{` does not fit, or when a comment inside `with (...)` forces a line break, it is formatted in parenthesized multi-line form: `with (`, one item per line indented one level with a trailing comma, and `) {` on the closing line (matching `[fmt.wrap]` for parameter and argument lists, and the parenthesized wrapping of `||` chains).
  - As for argument lists in `[fmt.wrap]`, if the last item has a trailing comment and the original source has no comma after it, no comma is added.
- When a `with` has a single item whose own arguments exceed the line width (`with PostgresUsers(url: ..., timeout: ...) { ... }`), the item's argument list is broken as a call (`[fmt.wrap]`) without adding `with (...)`. Parentheses around a single-item `with` are kept only when a comment inside `(...)` forces a line break.

## Diagnostics

- [x] No new diagnostic code is added. An empty parenthesized item list (`with () { ... }`) or a missing `)` is a syntax error (E1101).

## Compatibility

This proposal is purely additive:

- Every existing `with` expression continues to parse and format with the same meaning.
- Because the change is backwards-compatible, it can land in a patch release (`docs/release.md`).

## Implementation

- `emela-syntax`: update `with_expr` in `crates/emela-syntax/src/parser/grammar/expressions.rs` to accept an optional `(` ... `)` around the comma-separated `with_item` sequence (requiring at least one item) and to allow a trailing comma before `)` or `{`.
- `emela-fmt`:
  - Update `with_expr` in `crates/emela-fmt/src/printer/` to collapse single-line item lists without parentheses or trailing commas, break a single item's arguments without adding `with (...)`, and wrap multi-item lists (or lists with breaking comments) as `with (\n  ...,\n) {`.
  - Update `meaningful_tokens` / `normalized_tokens` in `crates/emela-fmt/src/lib.rs` to ignore the optional `(` `)` around a `WITH_EXPR`'s item list and a trailing comma before `{` in `WITH_EXPR`.
- `tree-sitter`: update `with_expr` in `editors/tree-sitter-emela/grammar.js`.

## Alternatives

- **Allow line breaks after `,` without parentheses (`with A,\n  B { ... }`)**: requires parser-side skipping of `NL` outside `[lex.continuation]`, and either places `{` at the end of an indented item line (aligning the item with the body's statements, making the boundary hard to read) or places `{` on a line of its own (a layout that appears nowhere else in Emela; `[fmt.signature]` attaches `{` to the last line of a signature).
- **Allow comma-less newline-separated items (`sep = "," | NL`, matching `layer`)**: has the same `{` placement problem, and weakens error recovery when `{` is omitted because subsequent statements starting with `x = ...` or a type name can be parsed as additional `with_item`s.
- **Require parentheses on all `with` expressions**: breaks all existing `with` expressions for no benefit in the common single-item case (`with ConsoleLogger { ... }`).
- **Keep `with` single-line and rely on `layer`**: `layer` cannot contain named items, label items, or per-`with` overrides, and parameterized layers (#999) make `with` headers longer even when bundled.

## Prior art

- **Parenthesized multi-line headers in newline-terminated languages**: languages where line breaks terminate statements outside brackets commonly use parentheses to opt into multi-line headers without adding context-sensitive lexical rules. Emela already uses this mechanism in `[lex.continuation]` (rule 2) and in `[fmt.wrap]` (wrapping a chain of `||` in parentheses when it exceeds the line width).

## Open questions

## Decision

A with that lists several items could not be broken across lines: under `[lex.continuation]` a line break between its items ends the statement, and `[fmt.wrap]` had no way to wrap a header past the line width. Named items, label items and per-with overrides cannot move into a layer, and layer parameters (#999) make headers longer, so the length cannot be avoided. The item list may now be enclosed in parentheses, where rule 2 of `[lex.continuation]` already continues lines, so the lexer does not change and the parentheses add no meaning. Allowing a break after a comma without parentheses, or separating items by line breaks as a layer does, was rejected: either needs the parser to skip line breaks outside `[lex.continuation]` and leaves `{` without a place that reads clearly, and the second also lets the statements after a missing `{` parse as items. Requiring parentheses on every with breaks existing code for no gain when there is one item. A trailing comma is accepted in both forms, as `[grammar.notation]` already states for every list. The formatter removes the parentheses when the header fits on one line and adds them only when a with of two or more items is wrapped, so each length has one canonical form.
