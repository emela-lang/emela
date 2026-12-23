# Refactoring notes: emela/resolve

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output. Already used while porting:

- The file system is the service `SourceFs` with the layers `Os` and `Memory` (the Rust
  `&dyn SourceFs` argument); a caller's own listing is a layer over another
  (`source_tests.blood`, `a_layer_over_another_listing`). The test of the real-file-system layer
  runs over `std.sys.MemFs` instead of a temporary directory.
- Property tests state the laws the Rust tests give by example: the edit distance is a distance
  and `best_match` picks the nearest candidate within the limit (`suggest_tests.blood`), paths
  compare as their components and `strip_prefix` undoes `join` (`path_tests.blood`), `I128` keeps
  the values and order of `i64` (`hir_tests.blood`).

## Applied in the refactoring pass

- `resolve/lower.blood`, `Lower.reset` (fa15547a): `Lower` is made for one item
  (`Lower.new(move r, module)`, `Lower.finish`), and the fresh state of every other field is its
  default value in the struct. Nothing carries over from one item to the next by construction,
  and the fresh state is written once instead of in `new` and again in `reset`.
- `resolve/lower.blood` and `lower/*.blood`, the scope stacks (ebb3d8f5): `push_scope`,
  `push_type_params` and `enter_region` return the linear values `LocalScope`,
  `TypeParamScope` and `Region`, consumed by `pop_scope`, `pop_type_params` and `leave_region`.
  The compiler checks that every path that opens one closes it, and the pops check
  (`requires depth == open`) that the scope closed is the innermost one. Opening the type
  parameter scope is now written at the call (`push_type_params`, then `type_params`), so the
  pair is visible in one function. The item's own scope is the first entry of `locals`, so
  `bind_all` no longer opens one on the side.
- `resolve.blood`, `ModuleScope.names` and `Resolver.prelude` (aa5266c2): fixed arrays
  `[bfxhash.FxMap<..>; 3]`, as in Rust, instead of a `Vec` of three maps.
- `resolve.blood`, `hir.blood`, `path.blood`, `lower/*.blood`, chains of `let .Some(x) = ... else
  { return .None }` (653ac37b): `?` on the `Option` (23 places), nested patterns
  (`let .Some(.Impl(i)) = ...`, `let .Some(LabelOf { base: .Def(base), .. }) = ...`) in
  `Program.impl_fn` and `Program.label_base`, and `check_fn_field_names` split into a loop and
  `fn_named_like_field`, which returns early with `?`. Two places keep the long form because of
  a checker bug (`friction/resolve.md`, "A view taken with `?` cannot be read again inside a
  loop"), and `lw.init_of` keeps it so as not to move out of a field.
- `hir.blood` and `source.blood`, `from_index` of the ids (a11aef8a): the narrowing to `u32` is
  `std.arena.narrow_u32(i)` (`requires value <= std.u32.MAX_U64`) instead of a silent
  `to_u32()`. Not on a hot path: the arenas make ids through `std.arena.Ordinal`.
- `naming_tests.blood` (8b4351bd): a property test for `to_type_name`: a snake-case name
  converts to its words with their first letters raised and the `_` dropped, which is the type
  name or else what `NotTypeName` reports (not a type name); any other name is `NotSnakeCase`.
- `resolve.blood`, rewording reported diagnostics (8220a926): `Resolver.reword_since(count) {
  d => .. }` (the Rust `diagnostics_since`) replaces the two index loops over
  `diagnostics[count..]` in `rejoin_error` and `type_as_init`. The doc of `diagnostic_count`
  pointed at a `diagnostics_since` that did not exist.
- `resolve.blood` and `lower/exprs.blood`, `set_def_flags` and `set_local_kind` (ecf89ffe):
  `Arena.update_at` with a closure changes the element in place instead of copying it out and
  writing it back.

## Rejected

- `Resolver.diagnostics` as a service (`needs { Diagnostics }`) with a wrapping layer for the
  rewording. Every function of `Resolver` and `Lower` that reports, and every one that calls
  them, would need `needs { Diagnostics }` (about 160 functions), and collecting the reports
  needs a layer with `std.sync.Mutex` state and a second control service to read them back,
  since a layer cannot capture a `mut` borrow. The Rust code keeps a `Vec` on the resolver too;
  the only gain would be at the two rewording places, which `reword_since` now covers.
- `Lower.prepend_to_block` with `update_at`: it hands the statements back when the expression is
  not a block, which means assigning a captured local from the closure; that is refused
  (`friction/resolve.md`).
- A refined index (`type NsIndex = u64 where self < 3`) or `ensures` on `Ns.index`: with the
  tables as `[T; 3]` and `Ns.index` a three-arm `match`, the length is already in the type and
  the rule is visible at the definition.
- Linear values for the other save-and-restore pairs of `Lower` (`handler`, `init_of`,
  `inner_names`, `ignored_type_params`): each is one `std.mem.replace` or `truncate` around one
  call in the same function, and the saved value is the payload, so a linear wrapper would add
  a type per field without catching anything the shape of the code does not show.
- `hir.blood`, `BinaryOp.name` and `UnaryOp.name` from a derive: Blood 0.0.19 has no derive
  option for the bare variant name (`@derive(Show)` writes `BinaryOp.Add`).

## Cross-package proposals

None. Every change above is inside the package; the internal API that changed (`Lower.new`,
`push_scope`, `pop_scope`, `type_params`, `pop_type_params`, `enter_region`) has no caller outside
`emela/resolve`.
