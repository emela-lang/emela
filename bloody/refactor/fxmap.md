# Refactoring notes: pkg/fxmap

Places where a Blood feature that Rust lacks would make `pkg/fxmap` clearer without changing its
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
