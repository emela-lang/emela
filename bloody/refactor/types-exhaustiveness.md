# Refactoring notes: emela/types (exhaustiveness, scc)

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output.

Done while porting (structure differs from the Rust code, output does not):

- `exhaustiveness.blood`: the rows of the matrix name patterns by `u32` index into `Pats` (the Rust
  rows borrow `&'p Pat`, and `Ctor::Lit` borrows `&'p Lit`). `Ctor.Lit` holds the index of the
  pattern whose literal it is.
- `check/scc.blood`: Tarjan walks an explicit stack instead of recursing, so a long chain of
  definitions cannot overflow the stack (`scc_tests.blood`, `a long chain does not overflow the
  stack`).

Left for the refactoring pass:

- `exhaustiveness.blood`, `Pats`: the raw `u32` pattern index could be its own
  `@derive(std.arena.Ordinal)` type, and the index inside `Ctor.Lit` a refined type ("the index of
  a `PatNode.Lit`"). `ctor_witness` and `has_lit` then lose their `is .Lit(..)` re-checks.
- `exhaustiveness.blood`, `specialize`: `requires covers(pats, row[0], ctor)` states the rule the
  Rust code keeps in a `debug_assert!` and a doc comment. `useful`: `requires q.len() ==
  tys.len()` and `requires limit > 0`; `check_match`: `ensures { r => r.missing.len() <=
  WITNESS_LIMIT }`.
- `exhaustiveness.blood`, `arity` / `exhaustiveness_field_tys` / `ctor_witness`: each matches a
  `Ctor` against a `TyShape` and answers `0` / `[]` / `_` when they do not belong together.
  `split_ctors` could return constructors that carry what they need from the shape (variant name
  and field types, element type), so the pair cannot be mismatched and the fallbacks go away.
- `check/scc.blood`, `Tarjan`: `index`, `low` and `on_stack` are maps with `?? 0` / `?? false`
  defaults for keys that are always present. `DefId` is `std.arena.Ordinal`, so one dense
  `Vec<Option<NodeState>>` indexed by definition (as `emela/resolve/graph.blood` does) would state
  "visited" once and drop the defaults.
