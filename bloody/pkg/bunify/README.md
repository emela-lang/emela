# bunify

Union-find over typed keys with a value per equivalence class: union by rank, path compression,
and nested snapshots that commit or roll back. Built for type inference, where a class of type
variables carries what is known about it so far and a failed attempt must leave no trace.

```blood
@derive(Copy, Eq, std.arena.Ordinal)
struct TyVar { raw: u32 }

impl bunify.Value for Known {
    fn merge(move a: Self, move b: Self) -> Self { if a.is_bound() { a } else { b } }
}

let t: bunify.Table<TyVar, Known> = bunify.Table.new()
let a = t.new_key(Known.unbound())
let b = t.new_key(Known.unbound())
let s = t.snapshot()
t.union(a, b)
if !ok { t.rollback_to(s) } else { t.commit(s) }
```

- Keys are any `std.arena.Ordinal`, numbered from 0 in creation order.
- `Table.new()`, `t.len()`, `t.new_key(move value) -> K`.
- `t.find(k) -> K` (the root), `t.unioned(a, b)`, `t.probe_value(k) -> V`,
  `t.try_probe_value(k) -> Option<V>` (only for a root, without path compression).
- `t.union(a, b)` and `t.union_value(k, move v)` merge values with the `bunify.Value` trait.
- `t.unify_var_var(a, b) { move x, move y => ... }` and
  `t.unify_var_value(k, move v) { move x, move y => ... }` merge with a closure that may `fail`;
  on failure nothing changes and the failure propagates.
- `t.snapshot() -> Snapshot`, `t.rollback_to(s)`, `t.commit(s)`, `t.keys_since_snapshot(s)`.
  Snapshots nest and close innermost first (`rollback_to` and `commit` state this as a
  `requires` contract); committing the outermost one drops the undo log.

## Which root wins

The root a union picks is observable through `find`, so it is fixed: of two roots of different
rank the higher rank wins; of equal rank the second argument wins and its rank grows by one. The
values are merged as `merge(value of a, value of b)`. This is the rule of the Rust crate `ena`
0.14; the tests replay a random sequence of 400 operations recorded from `ena` and compare every
root and value. A property test checks random operations against a naive model of the classes,
and that a rollback restores every root and value.

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License 2.0
(`LICENSE-APACHE`), at your option.

This package is a port of `ena`; their notices are in `NOTICE.md`.
