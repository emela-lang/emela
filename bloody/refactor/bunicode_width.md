# Refactoring candidates: pkg/bunicode_width

- `char_width(c: u32)` accepts surrogates and values past U+10FFFF and answers for them. Taking
  `std.text.Char` (a refined `u32`) would make those impossible at the call.
- The scan state is a bare `u16` with bit tests (`info_is_emoji_presentation` and so on), as in
  the generated Rust. A refined type over the 40-odd valid states, or an enum plus flag fields,
  would show which combinations exist.

## Refactoring pass (end of M1)

Nothing applied.

Rejected:

- `char_width(c: std.text.Char)`: changes the public signature; `diag` passes `u32`.
- A `requires` that `c` is a scalar value (tried, reverted): the exhaustive test calls
  `char_width` for all 1.1 million code points, and under the load of this pass it took 21.6 to
  35.7 s with the contract against 21.0 to 27.7 s without, near the 30 s test timeout. The
  measurement could not show the cost is negligible, and the function is on the per-character
  path of `diag`.
- A refined type or enum for the scan state: the states are the bit patterns of
  `unicode-width`'s `WidthInfo`, and the code is ported operation by operation on those bits. A
  refinement listing the 40-odd valid states would be checked at every transition on the
  per-character path.
