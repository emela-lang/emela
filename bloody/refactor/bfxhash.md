# Refactoring notes: pkg/bfxhash

Places where a Blood feature that Rust lacks would make `pkg/bfxhash` clearer without changing its
output. Left for the refactoring pass at the end of the port.

- `map.blood`, `bucket_mask`: a refined type (`type BucketMask = u64 where (self + 1) & self == 0`)
  would state that the table size is a power of two, which the masking in the probe sequence and
  in `set_ctrl` relies on.
- `map.blood`, the table invariants (`ctrl.len() == buckets + WIDTH`, the mirrored tail equals the
  head, `keys[i].is_some()` exactly where `ctrl[i]` is full, `items + growth_left <=
  bucket_mask_to_capacity`): an `ensures` on `insert_at`, `erase`, `resize` and `rehash_in_place`,
  checked in tests, would catch a step that breaks the emulation before the order drifts.
- `map_tests.blood`, the random model test against `std.Map`: `verify.property` from `pkg/verify`
  would add shrinking and replay tokens.
- `map_tests.blood`, the scenario interpreter: the four `run_*` functions differ only in the key
  type and how a key is read and shown; a trait for test keys would make it one function.

## Refactoring pass (end of M1)

Applied:

- `4fe69137`: `priv type BucketMask = u64 where self & (self >> 1) == self >> 1` (a mask of low
  bits, so the bucket count is a power of two) for the private `bucket_mask` field. The rule is
  checked once per allocation in `fresh`; the checker does not prove it even for the literal 0,
  so the empty tables write `BucketMask(0)`.
- `3883e8f2`: a property test (`std.Tape`) of random inserts, removals, reserves, retains and
  clears against `std.Map`, checking after every step the table invariants listed above (mirrored
  control bytes, keys and values exactly in full buckets, item count within capacity). A mutation
  that miscounts `growth_left` in `erase` makes it fail. 150 steps per case keep it near 1 s on the
  VM.

Rejected:

- `ensures` on `insert_at`, `erase`, `resize`, `rehash_in_place`: contracts run in every build,
  and the invariant walks every bucket, so each insert would become O(buckets); a contract clause
  must also be total, which a loop over the table is not. The property test checks the same
  invariants from outside.
- `verify.property` from `pkg/verify`: the built-in `std.Tape` test is enough and adds no
  dependency to a package that will be published on its own.
- A trait for the scenario interpreter's key types: test-only and not a Blood feature.
