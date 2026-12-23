# Blood friction: fxmap

What got in the way while writing `pkg/bfxhash` on Blood v0.0.19. Newest last.

## Moving an element out of a generic `Vec` needs `std.Storable`

`std.mem.replace(mut v[i], .None)` and `Vec.take(mut v, i)` require `T: std.Storable`, so in a
function generic over `K` and `V` they are refused for `Vec<Option<K>>`:

```blood
priv fn take<T>(mut v: Vec<Option<T>>, i: u64) -> Option<T> {
    std.mem.replace(mut v[i], .None)   // type_argument: a type parameter without a `std.Storable` bound
}
```

Adding the bound would leak into every public signature of the map. Workaround: push `.None`,
then `v.swap_remove(i)`, which has no such bound.

## A closure parameter cannot be called inside `try { }`

```blood
pub fn FxMap.update<K, V>(mut m: FxMap<K, V>, k: K, f: (mut V) -> () fails E) -> bool fails E {
    ...
    let r = try { f(mut value)? }   // unsupported closure: a closure is second-class
    m.vals[index] = .Some(value)    // put the value back before propagating
    ...
}
```

The value is taken out of the table to lend it as `mut`, so a failure in `f` must put it back
first. Workaround: `update` and `upsert` take an infallible closure.

## `unmarked_copy` flags a generic struct whose fields are type parameters

As in `friction/unify.md`: `priv struct Slot<K, V> { key: K, value: V }` is flagged as holding
only values that copy. Workaround: two vectors, `keys: Vec<Option<K>>` and `vals: Vec<Option<V>>`.

## The checker does not prove a bit-pattern refinement for a literal

```blood
priv type BucketMask = u64 where self & (self >> 1) == self >> 1
FxMap { bucket_mask: 0, .. }   // type_mismatch: the checker cannot prove this value meets the rule
```

Only comparisons are proved for literals. Workaround: `BucketMask(0)`, checked at run time.
