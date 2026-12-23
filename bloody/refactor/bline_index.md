# Refactoring candidates: pkg/bline_index

- `TextRange` (line_index.blood): a refined type with `start <= end` instead of the `assert` in
  `TextRange.new`, so a range built from a literal is checked statically.
- `LineIndex.line_col` traps through `assert false` when the offset is past the end or inside a
  character. A `requires` contract would put the blame on the caller and document the rule in
  the signature; `try_line_col` stays the total variant.
- `WideChar` holds `start < end <= start + 4`; a refinement would make `wide_len` total by
  construction.

## Refactoring pass (end of M1)

Applied:

- `7bd235dc`: `TextRange.new` states `start <= end` as a `requires` contract instead of an
  `assert`.

Rejected:

- `TextRange` as a refined type: Blood refines only scalars and `str`, not structs.
- A `requires` on `LineIndex.line_col`: contract clauses must be total, and
  `requires index.try_line_col(offset).is_some()` is refused (`totality_violation`; the lookup
  loops). `offset <= index.len` alone would put half the rule in the contract and leave the other
  half (not inside a character) as a trap in the body, which reads worse than one rule in one
  place.
- `WideChar` refinement: it is a struct; storing a refined length (2..=4) instead of `end` would
  change every column computation for little gain.
- Property tests: `test_every_chars` already checks every round trip over every character, and
  the edge-case report compares every query against `line-index`.
