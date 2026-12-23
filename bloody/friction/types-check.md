# Blood friction: emela/types (check, check/*)

What got in the way while porting `check.rs` and `check/{program_types,export,entry_main,
public_absence,unused_type_params,const_cycle}.rs` on Blood v0.0.19.

## A slice has no `.contains`

```blood
priv fn shortest_cycle(start: DefId, group: [DefId], ..) {
    if group.contains(next) { .. }   // dot_call: no method `.contains` on `[DefId]`
}
```

`Vec.contains` exists, `[T]` does not have it. Workaround: take `Vec<DefId>` (the caller has one).

## `Map.get_view` of a `Vec` value cannot be walked directly

```blood
let .Some(nexts) = edges.get_view(def) else { continue }
for next in nexts {}   // type_mismatch: found `view std.Vec<DefId>`; a `for` walks an array, ...
```

Workaround: `for next in nexts.view_of() {}`.

## `test` cannot name a binding

`for test in options.tests` is a syntax error (`test` is a keyword; `r#test` would do). Renamed
the binding.

## Moving one field out of an owned struct, then the struct

```blood
let body = infer.finish()
for (def, sig) in move body.inferred { .. }
absorb(mut types, move body)   // use_after_move: field `inferred` of `body` was moved
```

Workaround: `let inferred = std.mem.replace(mut body.inferred, [])`, then move `body` whole.
(A function that takes `move body` may move every field out, as `absorb` does.)

## `??` cannot fall back to another `Option`

Rust's `annotation.or(program.defs[main].span)` has no direct spelling: `a ?? b` wants `b: T`.
Workaround: start from the fallback and overwrite it under `if .. is .Some(x)`.

## `emela.resolve.ArenaMap` has no `extend` or iteration of pairs

`types.exprs.extend(body.exprs.iter().map(..))` becomes a loop over `SparseMap.ids()` with
`get` + `insert` (`extend_sparse`, `extend_pairs` in `check.blood`). A companion function
cannot be added to `ArenaMap` from this package, so the helpers are free functions here.
