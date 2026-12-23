# Refactoring notes: pkg/bcst

## Refactoring pass (end of M1)

Applied:

- `564cccee`: `Builder.finish_node`, `Builder.start_node_at` and `Builder.finish` state their
  rules (a node is open; the checkpoint lies inside the innermost open node; everything is closed
  and one node is left) as `requires` contracts instead of `assert`s in the body.

Rejected:

- `TextRange` refined with `start <= end`: Blood refines only scalars and `str`;
  `TextRange.new` already has the `requires`.
- `Builder` as a `linear struct` (a builder must be finished): `emela/syntax/parser/sink.blood`
  keeps a `Builder` in a field, which would make that struct linear too, and linearity would only
  force `finish` to be called, not the open nodes to be closed, which stays a run-time rule.
- A service carrying the tree instead of the `t: Tree` parameter of every query (see
  `friction/cst.md`): it changes every public signature.
