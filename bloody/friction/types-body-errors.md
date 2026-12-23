# Blood friction: emela/types (body/errors)

What got in the way while porting `body/errors.rs` (error sets, solving the set variables,
leaks) on Blood v0.0.19.

## A closure capturing `s` refused where a loop is accepted

```blood
// In BodyInfer.check_with_values, `entries` from `with_entries(s.program, ..)`, `handlers` a
// clone of a payload of `s.program.expr(with).kind`.
for e in entries {
    if e.named {
        provides.push(e.effect.map_args { a => s.ctx.resolve(a) })   // LenderKilled
    }
}
```

Copying the tags into a local `Vec<Tag>` first and mapping those is refused the same way. The
same closure shape (`tag.map_args { a => s.infer_written_caps(a) }`) is accepted in
`BodyInfer.infer_use`; not narrowed down further. Workaround: an explicit loop over `e.effect.args`
that pushes `s.ctx.resolve(a)`, then `Tag.with_args(e.effect.def, args)`.

## `fxmap.FxMap` changes values only through a closure

The Rust `solve_round` grows `solution: FxHashMap<RowVar, Row>` with
`solution.entry(v).or_default().insert(a)` inside a loop that also reads `solution.get(w)` and
writes `self.cap_provenance`. `FxMap` has `upsert(k, default) { mut v => .. }` but no view or
`get_mut`, so each test-and-insert would be a closure call plus a cloned lookup. Workaround
(`ErrorsSolution`): solve in a `Map<RowVar, u64>` index plus `Vec<Row>`, remembering the order
in which the set variables entered, and build the `FxMap` at the end by inserting them in that
order. hashbrown places an entry by its hash and the sequence of insertions of absent keys (both
`insert` and `entry` reserve one slot for an absent key), so the buckets and the iteration order
that `InferCtx.solution_entries` gives `check_leaks` are the Rust map's.

## `Tag` cannot key a `Map`

`Tag` (and `Ty`) derive `Eq` but not `Hash`, so the Rust `FxHashMap<(RowVar, Tag), Span>`
(`tag_spans`, only looked up) became a `Vec<(RowVar, Tag, Span)>` searched linearly
(`errors_tag_span`, `errors_set_tag_span`). It holds only tags that record capabilities and
entered with a position, so it stays short.

## Smaller ones

- A leading-dot `.Some(x)` as the first arm's value of an unannotated `let x = match ..` (also
  `let span = .Some(..)`) is `dot_call`; annotate the `let`. Already in `friction/types-layer.md`.
- `.Cap(..)` / `.Set(..)`: no positional rest in variant patterns; write `.Cap(_, _)`.
