# bfxhash

Rust's `std::collections::HashMap<K, V, rustc_hash::FxBuildHasher>` (`FxHashMap`) and `HashSet`
(`FxHashSet`) for Blood, including the order in which they iterate. A Blood port of a Rust
program whose output depends on iterating such a map (a list of suggestions, a dump, the order
of diagnostics) gets the same output by using `FxMap` where the Rust code used `FxHashMap`.

```blood
let m: bfxhash.FxMap<str, u64> = bfxhash.FxMap.new()
let _ = m.insert("f", 1)
let _ = m.insert("g", 2)
m.keys()   // the order Rust's FxHashMap gives: ["g", "f"]
```

## What it reproduces

- The hash of rustc-hash 2.1.3 without its `nightly` feature (`FxHasher`, on a 64-bit host),
  bit for bit: `hash_of(k)` equals Rust's `FxBuildHasher.hash_one(&k)`.
- The table of hashbrown 0.17.1 as std's `HashMap` drives it (Rust 1.99): the control bytes and
  their mirrored tail, the probe sequence, the capacities and growth points, the reinsertion order
  on growth, `DELETED` and `EMPTY` tombstones on removal, and the rehash in place that clears
  tombstones. So the bucket of every entry, and therefore the iteration order, is the Rust map's.
- Rust's quirks that change the layout: `insert` makes room for one more entry *before* it looks
  the key up (a full map grows even when the key is already there), while `entry` makes room only
  for an absent key (`entry_or_insert`, `upsert`); `extend` reserves the whole length on an empty
  map and half of it otherwise; `clear` on a map without entries keeps its tombstones.

Platform caveat: hashbrown's group width depends on the host. This package reproduces 8-byte
groups, which aarch64 (NEON) and hosts without SIMD use. On x86-64 with SSE2 the groups are 16
bytes wide and Rust's order differs from this package's.

## Keys

A key type implements `FxHash` by making the `write_*` calls that its Rust `Hash` impl makes:

- `str` (and `String`, `SmolStr` in Rust): `write_str` (the bytes, then `0xff`).
- `u8`, `u16`, `u32`, `u64`: `write_u8` and so on; `i64`: `write_i64`; `bool`: `write_u8(0|1)`.
- Tuples: each field in order (implemented for 2- and 3-tuples).
- A struct wrapping a `u32`, such as `la_arena::Idx`:

  ```blood
  impl bfxhash.FxHash for DefId {
      fn fx_hash(v: Self, mut h: bfxhash.FxHasher) {
          h.write_u32(v.raw)
      }
  }
  ```

- A Rust `#[derive(Hash)]` struct hashes its fields in order; a `#[derive(Hash)]` enum hashes its
  variant index with `write_usize`, then the fields of the variant.

The size of a Rust entry matters only when `(K, V)` takes at most one byte (`HashMap<u8, ()>`,
`HashSet<bool>`): hashbrown then starts at 8 buckets instead of 4. Build those with `new_tiny`.

## API

`FxHasher`: `new`, `write`, `write_str`, `write_u8`, `write_u16`, `write_u32`, `write_u64`,
`write_usize`, `write_i64`, `finish`. `hash_of(k)`.

`FxMap<K, V>`: `new`, `new_tiny`, `insert -> Option<V>`, `entry_or_insert(k, default) -> bool`
(whether it inserted), `upsert(k, default) { mut v => ... }`, `update(k) { mut v => ... } -> bool`,
`get -> Option<V>` (a copy), `contains`, `remove -> Option<V>`, `retain { k, v => bool }`,
`extend(Vec<(K, V)>)`, `reserve`, `clear`, `len`, `is_empty`, `capacity`, and in iteration order
`keys`, `values`, `entries`, `for_each { k, v => ... }`.

`FxSet<T>`: `new`, `new_tiny`, `insert -> bool`, `contains`, `remove -> bool`, `len`,
`is_empty`, `capacity`, `clear`, and in iteration order `items`, `for_each`.

## Tests

```sh
blood test pkg/bfxhash
```

`testdata/scenarios.txt` holds hashes and scripted map, set and tombstone scenarios recorded from
Rust, with the capacity, length and iteration order after the steps. `tools/gen.rs` generates it:

```sh
cargo run --release --manifest-path tools/Cargo.toml > testdata/scenarios.txt
```

Run it on aarch64 with the toolchain whose std uses hashbrown 0.17.1.

A property test runs random inserts, removals, reserves, retains and clears against a `std.Map`
and checks the table's invariants after every step: the mirrored control bytes, a key and a value
exactly in the full buckets, and the item count within the capacity.

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License 2.0
(`LICENSE-APACHE`), at your option.

This package is a port of `rustc-hash`, `hashbrown` and Rust standard library (`std::collections::HashMap`); their notices are in `NOTICE.md`.
