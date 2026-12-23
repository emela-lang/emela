# Refactoring candidates: emela/fmt

- Every printer function takes the tree as `t: cst.Tree` beside `mut p: Printer` (about 80 of
  them). A read-only service for the tree being printed (`needs { Source }`, provided once in
  `format_with_width`) would drop the parameter and make clear that one printing job reads one
  tree.
- `Comments` (comments.blood) must have every comment taken by the end of printing, which
  `format_with_width` checks with `remaining()` after the fact. A `linear` `Comments` consumed by a
  `finish` that fails with the comments left over would make forgetting the check impossible.
- `Printer.pending` and `Printer.at_break` (printer.blood) are two flags with three reachable
  states (at a line break, inside a line, right after a trailing comment). A two-flag pair whose
  combination is an invariant fits a refined type or a `@derive(Copy)` enum.
- `Comments` keys are raw `u32` text offsets. A refined offset type shared with `cst` would keep
  them apart from widths and counts.
- `ListParts.grouped` now states with `requires` that every element has its break; `aligned_arms`
  (printer/exprs.blood) keeps the same rule for `aligned` and `arms` by construction and could say
  so too.
- `Lay.AlignedArms` carries a `Vec<ArmDoc>`, which `pretty` clones each time it forces the thunk
  (during every fit test). Thunks passed by view (`force(t: view Self, ..)`) in `pkg/pretty` would
  make that free.
- The properties of `tests/format_tests.blood` (idempotence, tokens and comments kept) are laws of
  `format_with_width` that `verify` (shrinking over generated programs rather than the fixed
  inputs) could state for programs beyond `test_data`.
