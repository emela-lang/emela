# Refactoring notes: emela/types (decl/layer)

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output.

Done while porting (structure differs from the Rust code, output does not):

- `flatten_defs`, `flatten_items`, `layer_cycle` and `find_cycle` walk explicit stacks instead
  of recursing, so a long chain of layers or of dependencies cannot overflow the stack
  (`layer_tests.blood`, `find_cycle does not overflow the stack on a long chain`). In
  `flatten_items` the stack frames are the Rust `path` and `visiting` at once, and the outermost
  frame gives `origin`.
- `item_args` returns a `Vec<ExprId>` instead of an iterator; `Insts.of` and the lookup callbacks
  of `flatten_items` return copies instead of borrowed slices.

Left for the refactoring pass:

- Diagnostics are threaded as `mut diags: Vec<Diagnostic>` (`check_with_items`, `check_layers`,
  `by_tag`). `by_tag` is called three times with a throwaway `scratch` vector, and once with
  `arg_diags` that the caller re-spans to the right of `by`. A diagnostics service
  (`needs { Diags }`) would make the throwaway calls `provide { Diags.Discard }` and the re-span a
  layer that rewrites `span`, and would remove the parameter from every signature.
- `flatten_items` takes two callbacks only because its two callers keep the same facts in
  different maps (`Insts`' `Map`s, `check_layers`' `ArenaMap`s). A service (`LayerFacts` with
  `member(layer, i)` and `cap_args(layer, i)`) provided by each caller would replace the
  callbacks and the three `check_layers_*` / `Insts.layer_*` lookups.
- `init_order`: `requires deps.len() == entries.len()`, and `ensures` that an `.Ok` order is a
  permutation of `0..entries.len()` in which no entry comes before one it depends on. The
  `assert next < n` in the loop is that invariant. `cycle_diagnostic` and `same_inner_layer`:
  `requires cycle.len() > 0` (the Rust code indexes `cycle[0]`). `item_evaluated`:
  `requires origin < items.len()`.
- `find_cycle`: property tests (`blood test --seeds`) for its laws instead of examples: a returned
  cycle is non-empty, its vertices are distinct and each has an edge to the next (and the last to
  the first); `.None` exactly when `init_order`'s loop can place every vertex.
- `compose_cap_subst` always returns `.Some`; the `?? []` at its callers is dead. A plain
  `Vec<Row>` result (and `Flat.cap_subst` as a refined "identity or substitution" type) would say
  so.
- `Entry`: `ty_args` and `cap_rows` only mean something for `Supplier.Handler`, and `member_uses` /
  `member_fails` only for a `Supplier.Member` expanded from a layer. Moving them into the
  variants would remove the empty/`.None` fields from every literal (and `direct_entry`).
- Indices into a `with`'s items (`Entry.origin`, `ArgsSource.Item`, `Supplier.Member.item`) and
  into a layer's members (`ArgsSource.Layer.member`, `Flat.origin`) are bare `u64`. Distinct
  refined or `Ordinal` types would keep them from being mixed up.
