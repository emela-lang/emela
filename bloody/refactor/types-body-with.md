# Refactoring notes: emela/types (body/with, body/items, body/bound)

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output.

Done while porting (structure differs from the Rust code, output does not):

- `body/with.blood`: the `items.iter().map(..).collect()` of `infer_with_args`, whose closure
  also pushes to `cap_rows` and `opened`, is a loop; `cap_rows` gets each item's sets when they
  are known instead of an empty entry overwritten later.
- `body/with.blood`: `BodyInfer.with_cap_member` is the capability arm of `infer_member_item`
  (`fs.Open`), split out. `with_member_labels`, `with_flatten_labels` and
  `with_infer_supply_values` are the repeated one-liners of the Rust code.
- `body/items.blood`: the closure `layer` that `ItemsInsts::of` passes to `Insts::new` and the
  two `.or_else` lookups are `items_layer_args`, `items_layer_members` and `items_layer_caps`;
  the closure `add` of `check_several_fits` is `items_add_candidates`.
- `body/bound.blood`: `bound_fn_body` reads only the body of a function definition, where the
  Rust code builds the whole `fn_parts` (here a copy of the parameters and the signature).

Left for the refactoring pass:

- `BodyInfer.with_cap_member` and the capability arm of `BodyInfer.infer_layer_member` are the
  same lookup with three outcomes: a broken type, E3105 (`NoFieldOrFunction`) and E4002
  (`UnknownOperation`). A layer returns `.None` on the first and infers the arguments on the
  other two, which is why it keeps its own copy. With a `fails { CapMember.Broken,
  CapMember.Reported }` row both callers share one function and say what they do per outcome
  in a `catch`.
- `ItemInst.determined`, `.reported`, `.in_layer`: three flags whose combinations are not all
  meaningful (an item of a layer is never `determined` by the R of a body). An enum
  `ItemState { Written, Open, Reported }` plus `in_layer` would make `check_item_overrides`,
  `check_several_fits` and `check_items_determined` skip on one `match`.
- `BodyInfer.infer_supply_args`: its result keeps `rows.len() == params.caps` whenever the
  target has parameters, which `instantiate_facts` and `item_cap_rows` rely on; an `ensures`
  states it. `BodyInfer.instantiate_item` likewise `ensures` that `args` is empty or as long as
  the handler's type parameters.
- `BodyInfer.withs_around`, `BodyInfer.collect_use_sites`: the `push` before and `truncate`
  after the recursive call is a scope; `defer { withs.truncate(n) }` right after the push keeps
  the pair together.
- `BodyInfer.report_item` / `push_unknown`: E4107 goes through `s.diags`; with the diagnostics
  sink as a service (`refactor/types-body.md`) both become plain functions of the item.
