# Refactoring candidates: pkg/line_index

- `TextRange` (line_index.blood): a refined type with `start <= end` instead of the `assert` in
  `TextRange.new`, so a range built from a literal is checked statically.
- `LineIndex.line_col` traps through `assert false` when the offset is past the end or inside a
  character. A `requires` contract would put the blame on the caller and document the rule in
  the signature; `try_line_col` stays the total variant.
- `WideChar` holds `start < end <= start + 4`; a refinement would make `wide_len` total by
  construction.
