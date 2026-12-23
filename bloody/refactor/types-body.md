# Refactoring notes: emela/types (body, coverage)

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output.

Done while porting (structure differs from the Rust code, output does not):

- `body.blood`: `FnParts` holds copies of the parameters and the signature instead of borrowing
  them from the program, and every HIR payload that inference recurses into is cloned out of the
  program first (see `friction/types-body.md`). `BodyInfer.infer_use` is the `use X` arm of the
  Rust `infer_expr_kind`, split out.
- `body.blood`, `BodyInfer.check_coverage`: resolves the types of all coverage sites before it
  checks them, and appends the diagnostics at the end, in the same order.
- `body/bound.blood`: the predicates `found` and `excluded` take the program as a parameter
  instead of capturing it.

Left for the refactoring pass:

- `BodyInfer.diags`: a diagnostics sink as a service (`needs { TypeDiagnostics }`) instead of a
  `Vec` field. Every `s.diags.push(..)` stays as it is, `check_coverage` no longer has to collect
  aside, and `lower_in` / `effect_tag` / `lower_params` lose their `mut diags` parameter.
- `BodyInfer.ctx` and `Omitted.Fresh`: fresh type and set variables as a service
  (`needs { Fresh }`) would remove the move-in / move-out of the context around every
  `lower_in` (`BodyInfer.lower_type`, `restore_ctx`, `declare`).
- `BodyInfer` as a `linear struct`: a group is useless until `finish` turns it into
  `BodyTypes`, and `finish` runs the checks that report most diagnostics. Linear, forgetting
  `finish` (or calling `infer_def` after it) is a compile error rather than lost diagnostics.
- `BodyInfer.finish`: the fixed sequence of checks (`check_numbers`, ..., `check_coverage`)
  depends on the order the Rust comment states (numbers before traits, traits before
  generalization). Each check could `requires` the state it needs (`s.numbers.is_empty()` before
  `check_traits`), turning the comment into a contract.
- `int_literal_fits` and `NumKind`: the ranges per integer type are a table that `Prim` could
  carry; a refined `type IntRange = (I128, I128) where self.0 <= self.1` and one `const` table
  replace the `match`.
- `HandlerBody.index`, `Entry.origin`, `ItemInst` positions: indices into `HandlerItem.ops` and
  the items of a `with` are plain `u64`; refined types (`OpIndex`, `ItemIndex`) would keep them
  from being mixed up across the `with_*` tables, which are all `Vec<Vec<..>>` per item.
- `CoverageSite.Escape`, `infer_escape`: the groups are found with a linear search keyed by the
  error's definition; a `Map<DefId, u64>` from definition to group (insertion order kept) states
  "one group per error" directly.
- `body_port_stub`: delete once every `TODO(port)` in `body/` is gone.
