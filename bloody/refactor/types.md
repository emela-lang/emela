# Refactoring notes: emela/types

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output (the foundation first, then each part under `## Part: ...`).

## Refactoring pass (end of M1)

Every candidate left for the pass is followed by its outcome: applied (with the commit),
rejected (with the reason), cross-package (the change outside `emela/types` it needs) or not
done. Commits are on the branch `refactor/bloody-types`. What Blood 0.0.19 allows decided most
rejections:

- A diagnostics sink or a source of fresh variables as a service: a layer's `let` state cannot
  be mutated by its ops (`cannot_mutate_immutable_borrow`), `std.cell.Cell` holds only `Copy`
  values, and a layer cannot capture a `mut` borrow. A collecting layer would need
  `Shared<Mutex<..>>` state, a control service to drain it, a lock per report, and a `needs`
  row on public entries that `emela/core` and `emela/driver` call (`TyTable.lower`,
  `Signatures.collect`, `check_program_with`). The order of reports, which tests and the oracle
  see, would be unchanged, but the plumbing would be larger than the `mut diags` it replaces.
- Refined index types: `where` refines only `self` and cannot name the length of another
  vector, so "an index into `item.ops`" is not a type. A `requires` clause must be total:
  comparisons of lengths and fields of the parameters work, while calls such as `Vec.contains`,
  `Map.contains` or `program.item(..)` are refused (`totality_violation`). The contracts applied
  are of the first kind.
- `linear` scope tokens: a `linear` value must be consumed on every path and cannot sit in a
  field of an ordinary struct. Where an enter/exit or push/truncate pair ends its scope, `defer`
  keeps the pair together instead.
- The seeded property tests share `emela.types.TestRng` (`ty_tests.blood`).

## Foundation (ty, infer, scopes, sparse)

Left for the refactoring pass:

- `infer.blood`, `InferCtx.unify_inner` already uses a `fails { TypeErrorKind }` row instead of
  `Result<(), TypeErrorKind>` (with `?` at each recursive call and `try` once in `unify_at`). The
  public `unify`/`coerce`/`join` keep `Result` because the callers branch on it; a `fails`
  row there and `catch` at the few callers that report would read as the Rust `?` does.
  Rejected: the callers test the outcome (`is .Err(e)`, `.is_ok()`), so each would need a `try`; the
  recursive `?` already reads as the Rust one.
- `infer.blood`, `InferCtx.errors`: a diagnostics service (`needs { TypeErrors }`) instead of a
  vector the context carries and the body inference drains.
  Rejected: a diagnostics sink as a service (see the pass summary above).
- `scopes.blood`, `Scopes`: scope ids are `u32` indices into `parents`; a refined type
  (`type ScopeId = u32 where ...`) cannot name the vector's length, but `requires` on
  `common`/`encloses` (`a < parents.len()`) would state what the Rust code assumes.
  Applied in `1bce8690`.
- `ty.blood`, `Row.insert` keeps the elements sorted by `row_order`; an `ensures` that the
  elements are sorted and without repeats would state the invariant `Row` relies on.
  Applied as a seeded property test in `4a43920e` instead: the check is a loop over the row (not a
  total clause), and inference inserts into rows all the time.
- `ty.blood`, `Ty.tuple` returns `Ty.Error` for an empty list; a refined `Vec` length (at least
  one element) for `Ty.Tuple` would make the invariant in the doc comment checked.
  Rejected: the payload type of `Ty.Tuple` is matched in `emela/core`; a refined `Vec` there is a
  cross-package change for an invariant `Ty.tuple` already keeps.
- `sparse.blood`, `SparseMap.update` takes a closure for the Rust `get_mut`; that works, but a
  property test (inserting in any order iterates in index order, `insert` returns the replaced
  value) would state the laws the Rust test gives by example.
  Applied in `4a43920e`.

## Part: emela/types (exhaustiveness, scc)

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
  Rejected: "the index of a `PatNode.Lit`" is a property of `pats.nodes`, which a refinement cannot
  name; an `Ordinal` newtype for indices that live inside one check adds conversions without
  removing a check.
- `exhaustiveness.blood`, `specialize`: `requires covers(pats, row[0], ctor)` states the rule the
  Rust code keeps in a `debug_assert!` and a doc comment. `useful`: `requires q.len() ==
  tys.len()` and `requires limit > 0`; `check_match`: `ensures { r => r.missing.len() <=
  WITNESS_LIMIT }`.
  Applied in `6a2364d4` (`covers(..)` is not total, so `specialize` states `row.len() > 0` and the
  length of its result; `useful` also ensures at most `limit` witnesses).
- `exhaustiveness.blood`, `arity` / `exhaustiveness_field_tys` / `ctor_witness`: each matches a
  `Ctor` against a `TyShape` and answers `0` / `[]` / `_` when they do not belong together.
  `split_ctors` could return constructors that carry what they need from the shape (variant name
  and field types, element type), so the pair cannot be mismatched and the fallbacks go away.
  Rejected: the constructors would copy the field types of the shape on every recursion of `useful`;
  the fallbacks are the Rust `unreachable` cases.
- `check/scc.blood`, `Tarjan`: `index`, `low` and `on_stack` are maps with `?? 0` / `?? false`
  defaults for keys that are always present. `DefId` is `std.arena.Ordinal`, so one dense
  `Vec<Option<NodeState>>` indexed by definition (as `emela/resolve/graph.blood` does) would state
  "visited" once and drop the defaults.
  Applied in `89675c4c`, as one `Map<DefId, Node>` (the nodes are a sparse subset of the
  definitions, as `SparseMap` explains).

## Part: emela/types (decl: lower, signature, builtin)

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output.

Done while porting (structure differs from the Rust code, output does not):

- `decl/lower.blood`, `Omitted` / `Scope`: the scope owns its parameters and the state of
  `omitted` (see `friction/types-decl.md`); callers move `FieldCaps`, `Hidden` or `InferCtx` in
  and take it back with `Scope.finish().into_fields()` (`into_hidden`, `into_ctx`,
  `into_local`).
- `decl/lower.blood`, `has_omitted`: one walk with a flag instead of the two copies
  `has_omitted_fails` / `has_omitted_uses`.
- `decl/lower.blood`, `TyTable.result_def`: Prelude's `Result` is looked up once instead of at
  each named type.
- `decl/lower.blood`, `push_set_arg_mismatch`: the Rust closure `ReportMismatch` becomes a function
  that takes the declaration and the parameter index.
- `decl/signature.blood`, `add_external`, `member_signature`, `with_own_tag`: function types are
  rebuilt with `Ty.func_of` instead of being changed in place through `&mut`.

Left for the refactoring pass:

- `decl/lower.blood`, `Scope.finish().into_fields() ?? FieldCaps.finding(.None, 0)`: the fallback
  never runs. A `linear struct` scope (or one scope type per `Omitted` variant) would make
  "the state comes back" a rule of the type, and the `??` fallbacks go away.
  Rejected: the variants of `Omitted` carry different states, and one scope type per variant would
  duplicate every lowering function that takes a scope.
- `decl/lower.blood`, `Omitted.Fresh` / `Omitted.Local`: moving the whole `InferCtx` in and out to
  make set variables. A service (`needs { RowVars }` with one op `new_row_var`) provided by the
  body checker would say what lowering needs from the context; declarations would provide a
  handler that is never called.
  Rejected: a source of fresh variables as a service (see the pass summary above).
- `decl/lower.blood` and `decl/signature.blood`, `mut diags: Vec<Diagnostic>`: threaded through
  every function as in Rust. A diagnostics sink service (`needs { Diags }`) would remove the
  parameter from about 40 signatures.
  Rejected: a diagnostics sink as a service (see the pass summary above).
- `decl/lower.blood`, `index_u32`, `Marks.set`, `Scope.kind`: type parameter indices are `u64`
  positions converted to `u32` `Bound(i)`. A refined `type ParamIndex = u32 where ...` (or
  `requires i < m.in_set.len()` on `Marks.set`) states what the Rust code assumes.
  Rejected: not expressible as a refinement or a total `requires` (see the pass summary above).
- `decl/lower.blood`, `FieldCaps`: `found: Option<Vec<..>>` plus `end` encode two modes (finding
  the sets, or numbering known ones). An enum `FieldCapsMode { Finding(Vec<..>), Known { end } }`
  says so directly.
  Rejected: `match` copies enum payloads, so pushing to the `Finding` vector still needs the
  take-and-put-back the `Option` has now.
- `decl/lower.blood`, `TyTable.def`: answers `DefId(0)` for an id the table did not make (the Rust
  code panics). A refined `TyConId` of this table, or `requires`, would rule that out.
  Rejected: not expressible as a refinement or a total `requires` (see the pass summary above).
- `decl/signature.blood`, `op_signature`: `kinds` and `defs` must have the same length (the Rust
  code zips them). `ensures` on `TyTable.effect_param_kinds` (its length is the effect's
  parameter count) would let the zip become an indexed loop without `min`.
  Rejected: not expressible as a refinement or a total `requires` (see the pass summary above).

## Part: emela/types (decl/traits, decl/methods)

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output.

Done while porting (structure differs from the Rust code, output does not):

- `decl/traits.blood`: the key `(DefId, DefId)` is the struct `ImplKey { trait_def, ty_def }`,
  so `impls` and `derived` say which half is which.
- `decl/traits.blood`, `Traits.used`: one `std.cell.Cell<bool>` per derived impl instead of a
  `RefCell<FxHashSet>` (see `friction/types-traits.md`). Every derived impl has its flag from
  the moment it is registered.
- `decl/traits.blood`, `register`: the part that builds an impl function's scheme from its trait
  function is `impl_fn_scheme`, so the borrow of `sigs` ends before `sigs.insert`.

Left for the refactoring pass:

- `Traits.satisfies` returns `Result<(), Unsatisfied>` and every recursive call is `?`. A
  `fails { Unsatisfied }` row would drop the plumbing; the callers that collect the failure
  (`collect`, `check_derives`, `body/refs`, `check/program_types`) `catch` it.
  Rejected: the callers branch on the outcome (`is .Err(e)`, `.is_ok()`), so a `fails` row means a
  `try` at each of them; `satisfies` is documented API (README).
- `Traits.used` / `exempt`: what `satisfies` records is a side channel for W3301. A service
  (`needs { DeriveUses }` with a recording layer that `check_program` provides around body
  inference) would make the recording visible in the signatures and let `Traits` be a plain
  immutable table after `collect`.
  Rejected: the same limits as the diagnostics sink; `Traits` already takes the recording by read
  borrow through one `Cell<bool>` per derived impl.
- `check_derives`: `exempt.set(.Some(..))` ... `exempt.set(.None)` brackets the field checks by
  hand; a block with `defer traits.exempt.set(.None)` keeps the reset with the set.
  Applied in `73131813` (the field checks are `check_derive_fields`, whose `defer` resets `exempt`).
- `DERIVABLE`, `derive_form_error`: the derivable traits are strings compared by name in three
  places. An enum `Derivable { Eq, Ord, Show, Encode, Decode, ObjectKey, Shaped }` returned by
  `derivable` turns `derive_form_error` into an exhaustive `match` (and the `Show` of the enum is
  the name the diagnostics print).
  Applied in `31df08dd` (`derivable(..) -> Option<str>` stays for `emela/core`; `derivable_trait`
  gives the enum).
- `Traits.satisfies`, `candidate_traits`: `Ty.Bound(i)` indexes `env` with a bounds check and a
  silent fallback. A refined index (`type BoundIndex = u32 where ...`) or `requires` on the
  callers ("every `Bound(i)` in `ty` is below `env.len()`") states the invariant the Rust code
  keeps implicit.
  Rejected: not expressible as a refinement or a total `requires` (see the pass summary above).
- `defining_module`, `candidate_traits`: the Rust code indexes `program.modules[m]`; the port
  does `get_view` + `assert false`. A `Program.module(m) -> view ModuleItems` that traps would
  say it once.
  Cross-package: `emela.resolve.hir.Program.module(m: ModuleId) -> view ModuleItems` (trapping) in
  `emela/resolve`; callers here are `defining_module`, `candidate_traits` and `derivable_trait` in
  `decl/traits.blood`.
- `impl_fn_scheme`: `n` is `params.len()`; `requires n.to_u64() == params.len()` or computing it
  inside removes the redundant parameter.
  Applied in `231fedb4` (computed inside).

## Part: emela/types (decl/layer)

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
  Rejected: a diagnostics sink as a service (see the pass summary above).
- `flatten_items` takes two callbacks only because its two callers keep the same facts in
  different maps (`Insts`' `Map`s, `check_layers`' `ArenaMap`s). A service (`LayerFacts` with
  `member(layer, i)` and `cap_args(layer, i)`) provided by each caller would replace the
  callbacks and the three `check_layers_*` / `Insts.layer_*` lookups.
  Rejected: the two closure literals at each call already say which facts the caller supplies; a
  service would add two layers and a `provide` around each call.
- `init_order`: `requires deps.len() == entries.len()`, and `ensures` that an `.Ok` order is a
  permutation of `0..entries.len()` in which no entry comes before one it depends on. The
  `assert next < n` in the loop is that invariant. `cycle_diagnostic` and `same_inner_layer`:
  `requires cycle.len() > 0` (the Rust code indexes `cycle[0]`). `item_evaluated`:
  `requires origin < items.len()`.
  Applied in `cfb087e3` (the lengths, `.Ok` covering every entry and a non-empty `.Err`; "a
  permutation in dependency order" is not a total clause and stays with the tests).
- `find_cycle`: property tests (`blood test --seeds`) for its laws instead of examples: a returned
  cycle is non-empty, its vertices are distinct and each has an edge to the next (and the last to
  the first); `.None` exactly when `init_order`'s loop can place every vertex.
  Applied in `2eef491d` (a seeded test over random graphs; `find_cycle` also ensures a non-empty
  cycle in `cfb087e3`).
- `compose_cap_subst` always returns `.Some`; the `?? []` at its callers is dead. A plain
  `Vec<Row>` result (and `Flat.cap_subst` as a refined "identity or substitution" type) would say
  so.
  Applied in `6bfbe561` (`Flat.cap_subst` stays an `Option`: `.None` is the identity).
- `Entry`: `ty_args` and `cap_rows` only mean something for `Supplier.Handler`, and `member_uses` /
  `member_fails` only for a `Supplier.Member` expanded from a layer. Moving them into the
  variants would remove the empty/`.None` fields from every literal (and `direct_entry`).
  Cross-package: `Entry` and `Supplier` are read in `emela/core/lower/with.blood` and
  `emela/driver/ide/hover.blood`; moving the fields into the variants changes those matches.
- Indices into a `with`'s items (`Entry.origin`, `ArgsSource.Item`, `Supplier.Member.item`) and
  into a layer's members (`ArgsSource.Layer.member`, `Flat.origin`) are bare `u64`. Distinct
  refined or `Ordinal` types would keep them from being mixed up.
  Cross-package for `ArgsSource` (read in `emela/core`); for the rest, not expressible as a
  refinement (see the pass summary above).

## Part: emela/types (check, check/*)

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output.

Done while porting (structure differs from the Rust code, output does not):

- `check/program_types.blood`: every table of `ProgramTypes` has a field default (an empty
  `ArenaMap`, `[]`, `Set.new()`), so `check_program_with` writes `ProgramTypes { ty_table, sigs,
  traits, diags }` instead of 30 lines of `ArenaMap::default()`.
- `check/export.blood`, `HostExports.exports`: a slice field (`[ExternalAttr]`) and
  `host_exports(..) -> Vec<HostExports> from { program }`, the same borrow as Rust's `&'p
  [ExternalAttr]`.
- `check/unused_type_params.blood`: the visit of a type walks a stack of types; the `broken` flag
  became an early `None` (`used_type_params -> Option<Vec<bool>>`).
- `check/export.blood`, `mentions`: takes the list of definitions instead of a `&dyn Fn` predicate
  (its one caller asks for the adapter's type parameters).

Left for the refactoring pass:

- Every check takes `mut diags: Vec<Diagnostic>` (`export_check`, `entry_main_check`,
  `unused_type_params_check`, `public_absence_check`, `const_cycle_check`, `check_layers`,
  `unused_derives`, `Signatures.collect_with_builtins`, `traits_collect`). A `Diagnostics` service
  (`needs { Diagnostics }`, `fn report(d: Diagnostic)`) provided once in `check_program_with` would
  drop the parameter everywhere; the order of the reports is the order of the calls, as now.
  `export_check`'s `retain` over earlier diagnostics (E5105 replaces the errors inside a fn made by
  `@entry`) needs a scoped layer that buffers the reports of one `@entry` body: the service makes
  that rule visible instead of an index-and-retain on a shared vector.
  Rejected: a diagnostics sink as a service (see the pass summary above).
- `check/export.blood`, `entry_fn`: `requires is_entry_adapter(program, adapter)`, the rule its
  caller keeps. `export_check` and `add_entry_exports` read `f.exports[0]` after testing
  `!f.exports.is_empty()`; a refined `type Exports = Vec<ExternalAttr> where self.len() > 0` on the
  HIR (or `Option<NonEmpty>`) would make the index total.
  Rejected for `entry_fn` (`is_entry_adapter` is not total); the non-empty `exports` is
  cross-package: a refined type on `emela.resolve.hir` `FnItem.exports`, read by `export_check` and
  `add_entry_exports`.
- `check/const_cycle.blood`, `shortest_cycle`: `requires group.contains(start)` and
  `ensures { r => r is .None || (r is .Some(p) && p[0] == start && p[p.len() - 1] == start) }`;
  the `prev.get(at) ?? start` fallback inside the walk back then never fires.
  Applied in `1b534ced` (the `ensures`; `group.contains(start)` is not total, so the fallback's
  reason is a doc comment).
- `check/export.blood`, `span_order` / `duplicates` / `reserved_js_names`: "source order of
  diagnostics" is `(module, start)` written three times in Rust; deriving `Ord` on a small
  `SourcePos { module, start }` and keying by it states it once.
  Rejected: `span_order` already states it once, as the tuple key the three places use.
- `check.blood`, `collect_expr_refs` and `check/const_cycle.blood`, `eager_refs`: two walks over
  `ExprKind` that differ in which children they enter (all of them vs. the ones certainly
  evaluated) and in what they collect. A trait `ExprVisitor` with a `children(kind) ->
  Vec<ExprId>` choice (or `Program.child_exprs` plus a filter) would keep one exhaustive `match`
  per rule instead of two copies of the traversal.
  Rejected: the walks differ in which children each variant enters, so a shared traversal needs a
  mode per arm; closures cannot be stored to make it a visitor.

## Part: emela/types (body, coverage)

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
  Rejected: a diagnostics sink as a service (see the pass summary above).
- `BodyInfer.ctx` and `Omitted.Fresh`: fresh type and set variables as a service
  (`needs { Fresh }`) would remove the move-in / move-out of the context around every
  `lower_in` (`BodyInfer.lower_type`, `restore_ctx`, `declare`).
  Rejected: a source of fresh variables as a service (see the pass summary above).
- `BodyInfer` as a `linear struct`: a group is useless until `finish` turns it into
  `BodyTypes`, and `finish` runs the checks that report most diagnostics. Linear, forgetting
  `finish` (or calling `infer_def` after it) is a compile error rather than lost diagnostics.
  Rejected: `finish` takes `mut s` because moving a struct with `view` fields was refused
  (`friction/types.md`), and a `linear` value cannot be finished through `mut`.
- `BodyInfer.finish`: the fixed sequence of checks (`check_numbers`, ..., `check_coverage`)
  depends on the order the Rust comment states (numbers before traits, traits before
  generalization). Each check could `requires` the state it needs (`s.numbers.is_empty()` before
  `check_traits`), turning the comment into a contract.
  Applied in `5e4be854` (`finish_diverts` and `check_traits` require that the literals took their
  types).
- `int_literal_fits` and `NumKind`: the ranges per integer type are a table that `Prim` could
  carry; a refined `type IntRange = (I128, I128) where self.0 <= self.1` and one `const` table
  replace the `match`.
  Rejected: the `match` is the table already, and `I128` is a struct, which a `where` clause does
  not refine.
- `HandlerBody.index`, `Entry.origin`, `ItemInst` positions: indices into `HandlerItem.ops` and
  the items of a `with` are plain `u64`; refined types (`OpIndex`, `ItemIndex`) would keep them
  from being mixed up across the `with_*` tables, which are all `Vec<Vec<..>>` per item.
  Rejected: not expressible as a refinement or a total `requires` (see the pass summary above).
- `CoverageSite.Escape`, `infer_escape`: the groups are found with a linear search keyed by the
  error's definition; a `Map<DefId, u64>` from definition to group (insertion order kept) states
  "one group per error" directly.
  Rejected: Blood's `Map` has no in-place update, so get, change and insert again read no better
  than the search with `for g in mut groups`.
- `body_port_stub`: delete once every `TODO(port)` in `body/` is gone.
  Applied in `c9734c84` (its last uses were in `suspend_report`).

## Part: emela/types (body/errors)

Places in `body/errors.blood` where a Blood feature that Rust lacks would make the port clearer
without changing its output.

Done while porting (structure differs from the Rust code, output does not):

- The large arms of the Rust `expr_row` and `check_subsets` are companions of their own
  (`errors_call_row`, `errors_pipe_row`, `errors_arms_row`, `errors_escape_row`,
  `errors_with_row`, `errors_report_missing`), and the handler and layer arms of `infer_errors`
  (`errors_handler`, `errors_layer`); `push_leak` takes what made the capability from
  `errors_leak_from`.
- `solve_round` solves into `ErrorsSolution` (insertion-ordered) and turns it into the
  `bfxhash.FxMap` once (`friction/types-body-errors.md`).
- `origin_of`, `under_platform` and `bound_provider` share `errors_next` (the first
  sub-expression whose row has the element); `tail_span` is a loop instead of recursion.
- Search loops that set a flag and `break` are `for .. else` expressions (`process` in
  `push_unhandled_effects`, `needs` in `started_from`, the tag case of `occurs_outside_caps`).

Left for the refactoring pass:

- `report_unhandled_op` indexes `item.ops[index]` with the `index` of `Origin.HandlerOp`, which
  comes from `HandlerBody.index`. A refined `OpIndex` (or `requires index < item.ops.len()`)
  states what the Rust code leaves to a panic; see the same point in `refactor/types-body.md`.
  Rejected: not expressible as a refinement or a total `requires` (see the pass summary above).
- `push_leak` scans every diagnostic for an earlier `CapabilityLeak` with the same name and
  place. With diagnostics as a service (`refactor/types-body.md`), the sink can keep the set of
  reported leaks, and `push_coerce_mismatch` the set of reported mismatches, instead of a scan.
  Rejected: a diagnostics sink as a service (see the pass summary above).
- `Escape.caught: Vec<(PatId, DefId)>` and the `named_rejoins` triple are tuples whose fields are
  read by position (`c.0`, `c.1`); small structs (`CaughtArm { pat, error }`) read better and
  cost nothing.
  Applied in `2c969bd3` (`CaughtArm`, `NamedRejoin`).
- `check_subsets` routes each unsatisfied constraint by `(origin, kind)`. Its first step, the
  constraints of capability sets (`report_caps`), and its last (`errors_report_missing`) could
  be one `match` on an `Unsatisfied` enum computed from the constraint, so that the order of
  the checks (capabilities, coercions, leaks, then by origin) is visible in one place.
  Not done: the order of the routing is observable in the order of diagnostics, and rewriting the
  largest function of the package was out of proportion for this pass.
- `solve_round` restarts from nothing each round (`InferCtx.start_round`), and the rounds stop
  when no constraint is added. `ensures` on `place_instance_sets` (the constraint count only
  grows) would state why the loop in `solve_errors` ends.
  Rejected: an `ensures` cannot refer to the value before the call, so "only grows" is not
  expressible.

## Part: emela/types (body/effects, body/suspend)

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output.

Done while porting (structure differs from the Rust code, output does not):

- `body/effects.blood`: the arms of `infer_effects` (fn, handler), of `expr_effects` (lambda,
  local fn) and the `deps` closure of `with_effects` are companions of their own
  (`effects_of_fn`, `effects_of_handler`, `effects_of_lambda`, `effects_of_local_fn`,
  `effects_item_deps`), so that no HIR view is alive across a `mut s` call. The `any` closures
  that call `InferCtx.same_tag` are loops that stop at the first match
  (`effects_minus_has_tag`, `effects_minus_has_cap`, `effects_any_same_tag`): `same_tag` may
  unify, so the short circuit is observable.
- `caps_in` recurses with loops over `Ty.children()` and `effects_row_tys` instead of
  `for_each_child` closures.
- `body/suspend.blood`: `Option::or` is `suspend_or`, called with both sides computed first, as
  the Rust code evaluates them. The `report` closure of `check_fn_op_bodies` is
  `BodyInfer.suspend_report`. `Walker.expr` and `after_resume` copy the HIR payloads (arguments,
  arms, blocks, items) before recursing.

Left for the refactoring pass:

- `Resumed = Option<(Span, bool)>` is spelled out at every signature. An enum
  `Resumed { NotYet, MayHave { at: Span, passed: bool } }` with a `join` companion would name
  the two states and the field the tuple index `.1` hides (`passed`), and replace
  `suspend_or`.
  Rejected: `suspend_tests.blood` (`suspend_or_keeps_the_first_mention`) pins the tuple form, and
  tests stay as they are.
- `CapId.Item { item: u32 }` with the sentinel `OPENED_IN_INIT = u32::MAX`: a refined type for
  the item index (`type ItemIndex = u32 where v < OPENED_IN_INIT`) or a variant of its own would
  keep the sentinel out of the index space (`effects_item_cap`).
  Rejected: the value of the sentinel is observable: it orders capabilities in `cap_order` and the
  derived `Ord`, and the `{:?}` form prints it.
- `with_effects`: `assert false` when `s.current` is `.None` (the Rust `expect`). A
  `requires s.current.is_some()` on `with_effects` / `expr_effects` states the rule at the
  signature.
  Applied in `1217bb31` (on `with_effects`; `expr_effects` does not read `current`).
- `check_fn_op_bodies`: `index: Option<u64>` (an operation, or `.None` for the init or release of
  an inner handler) plus the `unreachable!` in `suspend_report`. An enum
  `FnOpBody { Op(u64), MemberPart(DefId) }` built where the bodies are collected carries the
  member and makes the unreachable case unrepresentable.
  Applied in `c9734c84` (`FnOpBody { Op(str), MemberPart(DefId) }`).
- The pairs `s.ctx.enter_scope(e)` / `exit_scope()`, `s.with_stack.push` / `truncate` and the
  saved `s.binder` around each lambda and local fn: a `linear` scope token returned by
  `enter_scope` and consumed by `exit_scope` would make a missing exit a compile error.
  Rejected as `linear` tokens (see the pass summary above); `defer` keeps the pairs together in
  `e5522430` where the pair ends its scope. The pair in `with_effects` is followed by more work.
- `check_handler_cycles` rebuilds each `Entry` field by field to resolve `effect` and `own`
  (no struct update syntax); a companion `Entry.with_tags(effect, own)` would keep it to one
  line.
  Applied in `990682a8`: Blood has struct update syntax (`Entry { effect, own, ..e.clone() }`).

## Part: emela/types (body/with, body/items, body/bound)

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
  Not done in this pass.
- `ItemInst.determined`, `.reported`, `.in_layer`: three flags whose combinations are not all
  meaningful (an item of a layer is never `determined` by the R of a body). An enum
  `ItemState { Written, Open, Reported }` plus `in_layer` would make `check_item_overrides`,
  `check_several_fits` and `check_items_determined` skip on one `match`.
  Rejected: the flags are not exclusive states: `check_items_determined` still looks at determined
  items.
- `BodyInfer.infer_supply_args`: its result keeps `rows.len() == params.caps` whenever the
  target has parameters, which `instantiate_facts` and `item_cap_rows` rely on; an `ensures`
  states it. `BodyInfer.instantiate_item` likewise `ensures` that `args` is empty or as long as
  the handler's type parameters.
  Rejected: `params.caps` and the handler's parameters are looked up in the program, which a total
  clause cannot do (see the pass summary above).
- `BodyInfer.withs_around`, `BodyInfer.collect_use_sites`: the `push` before and `truncate`
  after the recursive call is a scope; `defer { withs.truncate(n) }` right after the push keeps
  the pair together.
  Applied in `e5522430`.
- `BodyInfer.report_item` / `push_unknown`: E4107 goes through `s.diags`; with the diagnostics
  sink as a service (`refactor/types-body.md`) both become plain functions of the item.
  Rejected: a diagnostics sink as a service (see the pass summary above).

## Part: emela/types (body/handlers, body/members, body/capabilities)

Places where a Blood feature would make the port easier to follow, left for the refactoring pass
at the end of M1.

- `TyParam.name` carries the capability parameters as strings: `"C(self)"` for the receiver and
  `"C(db)"` for a capability parameter (`handlers_op_ty`, `handlers_cap_param_name`,
  `BodyInfer.infer_op`). An enum field on `TyParam` (`cap: .Receiver | .Param(str)`) or a refined
  `str` type checked once where the name is made would replace the string comparisons and the
  trimming.
  Cross-package: `TyParam` is built in `emela/core` (`emela/core/intrinsics.blood`,
  `emela/core/lower/with.blood`) and the driver's hover; a new field changes every literal there.
- `members_starts_upper` tells a handler member (`fs.Open`) from an operation (`fs.open`) by the
  first letter of a `Label`. A refined `str` type for member names (`where starts with A-Z`)
  would make the split visible in the signatures of `infer_op` and `infer_cap_member`.
  Rejected: a `str` refinement would call non-total functions in its clause.
- `BodyInfer.infer_op`, `BodyInfer.cap_member_ty` and `BodyInfer.inner_member_ty` repeat the
  same instantiation: the effect's type arguments for the first `n` parameters of the scheme,
  then fresh (or `Bound`) arguments for the rest. One helper returning `(tys, rows)` would show
  that only the treatment of the rest differs.
  Not done in this pass (not a Blood feature).
- `BodyInfer.field_sets` and the `Bound(i)` rows of `handlers_op_ty` are indices into a scheme's
  parameters; a refined index type (`where i < params.len()`) would document what `Bound(i)`
  refers to.
  Rejected: not expressible as a refinement or a total `requires` (see the pass summary above).

## Part: emela/types (body: lambdas, methods, operators, args, refs, patterns, calls)

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output.

Done while porting (structure differs from the Rust code, output does not):

- `body/methods.blood`, `BodyInfer.module_methods`: the items of the module are filtered by
  kind, name and visibility first and by the head of their first parameter afterwards, so the
  program is not borrowed across `first_param_head`. The calls happen in the same order.
- `body/methods.blood`, `BodyInfer.infer_method_call`: the labels of a fn without a declared
  type skip the first parameter without trapping on no parameters (the Rust `&p.params[1..]`
  panics there; the callee type has at least one parameter, so it never happens).
- `body/refs.blood`, `refs_mentions_bound`: `Ty.visit` with a flag instead of the recursion
  through `for_each_child` (a closure cannot call its enclosing function); it reaches the same
  types.
- `body/lambdas.blood`, `BodyInfer.local_fn_head`: `Omitted.Local` owns the context and the two
  positive sets, which are moved in before each parameter type and taken back after it.

Left for the refactoring pass:

- `BodyInfer.callee_uses` and `BodyInfer.provided_to_lambda` are side channels: the caller sets
  them right before `check_args` / `check_expr`, and the callee `take`s them. As explicit
  parameters of `check_args` (or a `linear` token that `check_args` must consume) the rule "set
  just before, read once" becomes a type error instead of a comment.
  Applied for `callee_uses` in `4d7b90f8` (a parameter of `check_args`). `provided_to_lambda` stays:
  it reaches `infer_lambda` through `check_expr`, which every expression goes through.
- `Assigned<T>` (`assign_args`, `label_slot`): `slots.len() == n_params` and "every label
  position indexes `slots`" are kept by the callers. `ensures { r => r.slots.len() == n_params }`
  on `assign_args` and `requires { labels.len() <= slots.len() }` on `label_slot` state them; the
  zip of the slots with the parameter types in `check_args` and `bind_ctor_pat` then needs no
  `min`.
  Applied in `40c58fb7` (the `ensures` on `assign_args`; `label_slot` gets no `requires`, which
  would trap earlier than now when labels outnumber slots).
- `Dot.Method` is "only for a callee" (`infer_field` asserts it never comes back):
  `ensures { r => call || r is .Value(_) }` on `infer_dot` turns the `assert false` of
  `infer_field` into a checked contract.
  Applied in `4d057f87`.
- The save/restore pairs around a body (`s.binder`, `s.name_providers.push/truncate`,
  `s.ctx.enter_scope/exit_scope` in `local_fn_body` and `infer_lambda`) could be one helper with
  `defer`, so an early `return` added later cannot leave the state of an inner binder behind.
  Applied in `e5522430` for `local_fn_body`; in `infer_lambda` the pairs end before the rest of the
  function (set variables are made after `exit_scope`).
- `infer_lambda`: `expected_fn` is kept only when its arity equals the lambda's, and the
  parameters are then indexed with `f.params[i]`. A refined `FnTy` of a known arity (or a
  `requires` on a helper that takes both) would make the index provably in range.
  Rejected: not expressible as a refinement or a total `requires` (see the pass summary above).
- `option_con` / `result_con` look the Prelude's types up by name at every `!`, `?` and call
  (`check_result_errors`). They are fixed for a program: fields of `BodyInfer` filled in `new`,
  or a refined `TyConId` for "the Prelude's `Option`", remove the repeated lookups and the
  `Option` at each use.
  Rejected: the lookups are by name in a small table; two cached fields would have to stay in step
  with `ty_table`.

## Part: emela/types/oracle

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output. This module is a temporary copy of driver code; the notes are for the port of
`crates/emela-driver`, which will own it.

Moved: `emela/types/oracle` no longer exists; the driver port owns this code
(`emela/driver/diagnostic`, `emela/driver/check`), so these candidates belong to
`refactor/driver.md` and were left to that area.

Left for the refactoring pass:

- `render.blood`, `from_type`: the help, note and label are three mutable locals that the arms of
  one long `match` set, reset and override (E4301 sets `help` in up to five places). A small
  builder whose last writer wins would state that order instead of leaving it to the reader.
- `render.blood`, `Rendered.help`: the driver keeps a help as the last note; a refined type
  `Help = str where !self.contains("\n")` (the oracle prints both on one line) would make the
  one-line assumption of `compare.py` a checked rule.
- `options.blood`, `collect_tests`: the E2203 diagnostics are collected in a vector returned next
  to the tests; a diagnostics service (`needs { Diagnostics }`), shared with name resolution
  (see `refactor/resolve.md`), would drop `CollectedTests`.
