# Blood friction: emela/core opt (group analysis: analysis, callgraph, effect, ranges, bounds)

What got in the way while porting `opt/analysis/mod.rs`, `callgraph.rs`, `effect.rs`, `ranges.rs`
and `opt/reduce/bounds.rs`. Newest last.

## No `Any`, no downcast

The Rust analysis cache stores `Box<dyn Any>` and a getter downcasts to the type it asks for
(`cache.get::<u32>(id)`). Blood has no type-erased value. Workaround: an enum of the types the
cache can hold (`Cached`) and a trait with a static constructor and a static projection
(`CacheValue.into_cached`, `CacheValue.from_cached`), so `cache.get<u32>(id)` still misses on a
value of another type. Every new cacheable type needs a variant and an impl.

## No associated types or consts in traits

`trait Analysis { type Output; const ID: AnalysisId; fn analyze(..) }` has no direct counterpart.
Workaround: the output is a trait type parameter (`Analysis<O>`), and each analysis has a
companion const (`pub const Effect.ID: AnalysisId = ..`).

## No `i128`

The range analysis keeps its bounds in `i128` so that bound arithmetic is exact before it is
narrowed to a width. Blood stops at 64 bits. Workaround: `i64` bounds with checked arithmetic (an
overflow is outside both widths, so it answers Top as the exact bound would), an explicit
`Edge.Empty` where `v - 1` / `v + 1` leaves `i64`, and a sign-and-magnitude `Step` for the one
value (`2^63`, from `i - Int64.MIN`) an induction step can take beyond `i64`. Each of these is a
proof obligation a reader has to check; a 128-bit integer (or `std.i64.widening_mul`/`i128`
in `std.num`) would remove them. (`std` has no `i128` anywhere in v0.0.19.)

## `for x in v` refuses a `view Vec<T>` from `Map.get_view`

```blood
let .Some(targets) = callees.get_view(caller) else { continue }
for callee in targets { .. }   // type_mismatch: found `view std.Vec<FnId>`
```

Workaround: an index loop (`for j in 0..targets.len() { let callee = targets[j] .. }`).

## `[T]` has no `contains`

`vars.contains(entry.var)` on a `[Local]` parameter is `dot_call` refused (a `Vec` has it).
Workaround: a three-line `contains_local` helper.

## `@skip` does not stop name resolution

A test that names a function another branch has not merged yet (`uses.analyze`) is refused at load
even with `@skip("pending: ..")`, and the refusal stops the whole test file. Workaround: keep the
test out of the file until the dependency is merged.

## `match move place.field` on a loop element

```blood
for arm in mut arms {
    let guard = match move arm.guard { .. }   // move_from_index
}
```

Workaround: `let taken = std.mem.replace(mut arm.guard, .None)` and `match move taken`.
