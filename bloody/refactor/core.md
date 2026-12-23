# Refactoring candidates: emela/core

Places where a Blood feature Rust lacks would make the port easier to follow. The `opt/` groups'
candidates are the sections at the end.

- The IDs (`FnId`, `Local`, `EnumId`, `EffectId`, `TypeId`) are bare `u32` wrappers indexed into
  the module's `Vec`s. A refined index type per arena (`where self < len`) is not expressible
  against a runtime length, but `requires f.index() < m.functions.len()` on `Module.define`,
  `define_external` and `variant` would state what Rust leaves to a panic in `Index`.
- `Verifier` collects errors in a `Vec` field and threads `path` by push/pop around every
  recursive call (`sub`, `sub_expect`, `pop_path`). A diagnostics service (`needs { Errors }`) and
  a path that is restored by `defer` would remove the bookkeeping from each case.
- `verify` returns `Result<(), Vec<VerifyError>>`; callers only test it or print the list. A
  `fails { VerifyErrors }` row would let `opt.check` and tests use `?`/`catch`.
- `Typer` holds `owned: Option<TypeTable>` as Rust's `Cow`, so every lookup branches on it. The
  copy-on-first-add rule is an invariant (`owned` is a superset of the module's table) that a
  `linear` or refined wrapper could own instead of each method.
- `fn_with_sets` and `set_summary_of` require that the E and R types are `Type.Set`; a `requires`
  contract (or a refined `SetTypeId`) would replace the trap in `set_summary_of`.
- `TypeId` constants (`TypeId.INT` .. `TypeId.UINT64`) must match the order `TypeTable.new` interns
  the fixed types in; Rust checks two of them with `debug_assert_eq!`. An `ensures` on
  `TypeTable.new` (every constant names its type) would check all of them.

## Group analysis: `opt/analysis` and `opt/reduce/bounds`

- `ranges.Interval.Range { lo, hi }` keeps `lo <= hi` only by construction through
  `Interval.range`. A refined payload (or a `requires lo <= hi` on a constructor that the enum
  forces) would state it; `Interval.range` already returns Bottom for an empty pair.
- The `i64` bounds of `ranges` rest on an invariant: every stored bound lies within the width of
  `Int` or `Int64` (see the namespace documentation). An `ensures` on `arithmetic`, `unary` and
  `Ctx.record` (`result is .Range { lo, hi }` implies `min <= lo && hi <= max` for the width)
  would turn the comment into a checked contract.
- `ranges.Step` keeps "zero is never negative" by construction (`Step.of`, `Step.negated`). A
  refined type (`where !self.negative || self.magnitude > 0`) would state it, and the derived
  `Eq` would then be value equality by type, not by convention.
- `ranges.iteration_count` returns `Option<u64>` through a dozen `?`/`return .None` exits for one
  reason (no provable count). A `fails { NoCount }` row would read straighter.
- `bounds` and `ranges` each carry a copy of the comparison narrowing (`narrow`, `refine`, the
  `Edge` enum), as Rust does. One shared `ranges.narrow(m, cond, truth, mut env)` would serve
  both; the only difference is that `ranges` also records the narrowed ranges.
- `effect.walk` threads `m` and `callees` through every helper (the Rust `Walker` fields). A
  read-only service (`needs { EffectTable }`) provided by `of_module` and `of_expr_in` would drop
  two parameters from nine functions.
- `analysis.Cache` stores copies (Rust lends a reference). If a pass ever uses the cache,
  `Cache.get` should return a view of the payload, which needs a `Cached` projection that does not
  copy (`from_cached(c) -> Option<view Self>`).
- `callgraph.CallGraph.sccs` and `effect.recursive_functions` are two iterative Tarjan walks (as
  in Rust); `pkg/graph` or a shared `emela.core.opt.analysis.tarjan` could hold one.

## Group reduce1: `opt/reduce/{zeta,beta,eta,fold,algebra}`

- Every pass threads `mut stats: RuleStats` through its whole walk, beside `mut m: Module` (and a
  `*_child` helper per walk forwards both). A counter service (`needs { RuleCounter }` with
  `applied()` / `deopt()`, provided once in each pass's entry) would drop the parameter from every
  recursive function and make clear that one pass fills one counter.
- `fold.fold_unsigned` takes the width as a bare `u32` that must be 8, 32 or 64
  (`unsigned_lit` falls back to `UInt64` for any other value). A refined
  `type Width = u32 where self == 8 || self == 32 || self == 64`, or a `@derive(Copy)` enum, would
  state the rule the Rust code keeps by passing a constructor.
- β's `expand` and ζ's `reduce_let` assume the shape their callers checked (`fits`, the `Let`
  match) and `assert false` otherwise. A `requires` on `expand` (the `let` binds a lambda and
  `fits` holds) would put the precondition on the function instead of in its arms.
- The size checks of the contracts (`size(after) < size(before)` in η and algebra, `<=` for ζ's
  copy, `<` for its dead binding) are `assert`s after the rewrite; they are what an `ensures` on
  `reduction` / `law` / `reduce_let` says.
- The constant folder's arithmetic is a law: for every pair of literals, the folded literal is the
  wrapped result (and `Div`/`Rem` by zero is a deopt). The Rust tests state it by example; a
  property test over random `i32`/`i64`/`u8`/`u32`/`u64` pairs (against `wrapping_*` and the
  minimum-by-minus-one rule) would state it for all of them.
- β's `beta_call` returns a copy of the call it finds (Rust returns a reference), and `fits` and
  `expand` each search for it. Returning the path to the call, or the argument count, flags and
  sizes `fits` needs, would avoid the copy.

## Group reduce2: `opt/reduce` (mod), `iota`, `delta`, `cse`

- `delta.copy_expr` and its helpers return `Option<_>` and pass `?` up through about forty
  call sites for one reason (the budget ran out). A `fails { Exhausted }` row would drop the
  `Option` plumbing, and `Expansion` would lose its `Exhausted` variant (`expand` would fail
  instead).
- `delta.rewrite` takes seven parameters, three of them the read-only facts of one run
  (`candidates`, `rejected`, `literal_consts`). A read-only service (`needs { DeltaFacts }`,
  provided once in `delta`) or a `priv struct` would say that one sweep reads one set of facts.
- δ's budget (`budget: u64` counted down from `MAX_EXPANDED_NODES`) and the callee bound
  (`MAX_CALLEE_NODES`, `MAX_PARAMS`) are invariants Rust keeps by comments. A refined
  `type Budget = u64 where value <= MAX_EXPANDED_NODES` and an `ensures` on `expand` (the result
  has at most `MAX_EXPANDED_NODES` nodes) would state them.
- ι's `depth` (`classify`, `plan`) is bounded by `MAX_PATTERN_DEPTH`; a refined depth type with
  `requires` would replace the two runtime checks at the top of each function.
- `iota.value_type` and `cse.expr_type` are the same helper (type an expression and keep the
  types the typer interned). One `emela.core.opt` helper would serve both, and `Typer` could
  offer it (`Typer.type_into(mut m, e)`).
- `iota.has_finalizer` repeats `zeta.has_finalizer` (as in Rust). Once both are merged, ι can
  call ζ's.
- `cse.Key` is searched linearly in `Plan.entries`, `env` and `seen_blocked`, as in Rust. With
  `@derive(Hash)` on `Key`, a `Map<Key, Entry>` (insertion order is enough: nothing iterates it)
  would make the plan a lookup and say what it is.
- The postconditions of the rules ("a second run changes nothing", "the module stays well typed")
  are laws a property test could check over generated modules with `verify`.

## Group fusion: `opt/fusion`

- Every law body has the same `mut m: Module, core_fns: CoreFns` pair, and every pipeline helper
  also threads `summaries: EffectSummaries` (list.blood, about twenty functions). A read-only
  service for the bundled identities and the effect table of the sweep (`needs { Fusion }`,
  provided once in `compose_all`) would drop the parameters and state that one law reads one table.
- `Tally` and `LawRun.applied` are counts that only grow, and `compose` compares `applied` with
  `MAX_COMPOSED_PER_BODY` after the fact. A refined `type Budgeted = u32 where self <= 16` for the
  per-body count would make the cap part of the type.
- The rewrites `option_or`, `array_get_match`, `fold`, `map`, `map_array` and `string.concat` are
  the same top-down walk with a different `fuse` (`rewrite_*` / `rewrite_*_child`, six pairs). One
  walk over an enum of site rewrites, as `Fuse` already does for the pipeline laws, would leave one
  recursion and one counter.
- The pipeline laws' contracts (`law.blood`) say "at most one of f and g may stop the program" and
  "the step type is pure"; those checks are booleans spread through `compose_*`. `requires` on the
  builders (`fold_loop`, `map_loop`: `takes_ev` agrees with the type of `f`) would state the
  shape a builder relies on.
- `Law.run` is `Option<fn(..)>` and `Law.implemented` is its `is_some()`. A `Law` enum with an
  `Implemented { body }` / `Reserved` split would make "a reserved law never runs" a type fact.

## Group loop: `opt/loop` and `opt/ceval`

- `ceval.try_eval` must, on each of its three exits, either truncate the heap and the code arena
  back to the marks it took or keep them (compacting the heap). A `linear` mark returned by
  `Cx.begin` and consumed by `discard` or `keep` would make a forgotten exit a compile error.
- The interpreter's `u64`s are four different indices: heap objects (`V`, `Obj`), nodes
  (`Code.nodes`), lambdas (`Code.lams`) and value-stack heights (`K.LoopBack`). Separate
  `@derive(Copy)` id types, or refined types tied to their arenas, would keep them apart.
- `FusedTest.index` (unswitch) is "a variable or a literal", checked by `in_range` and again by
  `outside`. An enum `Index { Var(Local), Lit(Lit) }` would carry the check in the type.
- The unswitch `budget` never exceeds `MAX_UNSWITCHED_NODES`; a refined
  `type Budget = u64 where self <= 1024` would state the invariant the comments describe.
- `invariant.remove_invariant` keeps a `Vec<bool>` parallel to the loop's `vars` and `inits`. A
  `Vec<LoopVar { var, init, invariant }>` would remove the index bookkeeping in three loops.
- The interpreter keeps Rust's `MAX_DEPTH`, `FUEL` and `MAX_MEMO` as constants checked at their
  use. `requires`/`ensures` on `Interp.start` (`it.depth < MAX_DEPTH` after the check) would make
  the bound a stated contract.
- `K.Remember` and the memo: the rule that nothing is remembered once a cell exists
  (`Interp.stateful`) could be a service the cell builtins switch, instead of a flag read in two
  places.

## Group lower-expr: `lower/{expr,operators,call,local_fn,suspend}`

- A specialization is a plain `u64` with the invariant "a bit per effect-set type parameter
  below 64" that `spec_has`, `effect_params` and `collect_effect_params_row` each check
  (`i < SPEC_BITS`). A refined index type (`type ParamIndex = u32 where self < 64`) built once
  where a `RowElem.Bound` is read would leave one check, and a `Specialization` struct with
  `has(i)` / `with(i)` would stop the shifts from being spelled out in four places.
- `Lowerer.op_value`, `Lowerer.wrap_in_lambda` and `Lowerer.local_fn` save `cx.ev`,
  `cx.bound` and `cx.fn_name`, set them, lower, and restore them by hand; a missed restore on an
  early `return` would leak the inner table into the rest of the function. A `defer` (or a
  service whose `provide` block scopes the evidence table and the `with` stack, `needs { Scope }`)
  would make the restore structural.
- `Lowerer.call` computes `positions` with an `assert found.is_some()`: the type checker puts
  every written argument in `ProgramTypes.calls`. `requires` on `call` (each element of
  `written` occurs in `calls[id]`) would state the contract instead of a fallback index 0.
- `lit_value` relies on the type checker's range check (E3004) to truncate `I128.lo` to the
  literal's width; a refined literal value per width would make the truncation a no-op by type.
- `Lowerer.callee` returns `Result<Target, Expr>` where `.Err` is the substitute expression after
  a reported error; a `fails { Unsupported(Expr) }` row would replace the `match .. { .Err(e) =>
  return e }` at each caller (`call`, `wrap_in_lambda`).

## Group lower-handler: `lower/{handler,with,member,builtin_handler}`

- `Lowerer.with` saves `cx.ev`, `cx.bound.len()` and pushes onto `cx.with_cells` before lowering
  the body, and restores all three after it by hand; `handler` and `handler_parts` set and reset
  `cx.self_cap` and `cx.opened_cell` the same way. A scoped helper with `defer` (or a `linear`
  token returned by the push and consumed by the pop) would make a missed restore on an early
  `return` impossible. Today an early `return cx.unsupported(..)` in `handler` leaves `self_cap`
  set, as the Rust code does.
- `member_index`, `member_part`, `tuple_index` and `op_index` return positions into
  `EffectDef.ops` or a handler's tuple, checked only by `assert false` fallbacks (the Rust
  `.expect`). `ensures { r => r < tags.len() }` on `member_part` / `tuple_index` would state what
  the callers index with.
- `builtin_handler.blood` switches on the same three display strings three times
  (`capability_display`, `builtin_of`, `cell_op`: `"<deferred>"` → `HandlerBuiltin.Deferred` →
  `"Std.Deferred.Deferred"` → `FiberOp.Deferred`). One `const` table of
  `(module, name, display, runtime name, FiberOp)` rows would state the fact once.
- `handler` builds `Vec<Vec<Option<Expr>>>` tables and then checks that none is `.None` before
  unwrapping each with a fallback. A table type whose `finish` returns `Option<Vec<Expr>>` (or a
  refined "complete table") would carry the E4001 invariant in the type.
- `Lowerer.opened_cell: Option<(Local, bool)>` and the `with_cells` entries pair a cell with
  "may suspend"; an `OpenedCell { cell, suspends }` struct would name the `bool`.

## Group lower-host: `lower/{fiber,host,derive_std,builtin_impls}`

- `Lowerer.exit_code_main` declares the wrapper `main` and returns a tuple that
  `Lowerer.define_exit_code_main` must receive once the source's `main` is lowered. A `linear`
  struct (`ExitCodeMain { wrapper, main, exit_with }`) consumed by `define_exit_code_main` would
  make a declared but undefined wrapper a compile error. It changes the signature the hub calls, so
  it waits for the merge.
- `StartCall.apply` and `AttemptCall.apply` take exactly one argument; `requires args.len() == 1`
  would put on the caller the rule that the body now checks with `assert`.
- `TaskItem.at` is an index into the binds of the with, and `Lowerer.wrap_task_items` relies on the
  items being in increasing `at` (it subtracts the first one's `at` from the rest). A `requires` on
  the order, or a refined `at < binds.len()`, would state what the comments only imply.
- `builtin_impls` builds the tuple impls only for lengths of two or more (`tuple_compare_body`
  asserts it). A refined `type TupleLen = u64 where self >= 2` for the `lengths` would carry it.
- `derive_std`'s `int(n)` asserts that a field count fits in `Int`; a refined count type
  (`where self <= 2147483647`) would make the check part of `Ctor.fields`.
- `Lookups.defs` is an `Option` filled on first use; the Rust `get_or_insert_with` has no simpler
  counterpart here. A service (`needs { DeriveDefs }`) provided once per lowering would remove the
  `Option` and the check at every `std_def`.
- `Lowerer.check_target`, `bundled_file` and `collect_host_exports` push to `cx.errors`; a
  diagnostics sink service would separate reporting from the context, as for the other passes.

## Group lower-hub: `lower.rs`, `lower/types.rs`, `lower/traits.rs`

- `Lowerer.errors` is a `Vec` field every construct pushes to, and `lower_with` returns
  `Result<Lowered, Vec<LowerError>>`. A diagnostics service (`needs { LowerErrors }`) for the
  pushes and a `fails { LowerErrors }` row for the result would take the field and the
  `std.mem.replace(mut cx.errors, [])` returns out of the context.
- `effect_id` and `op_def` save `current_def` (and `spec`), set them, lower some types and restore
  them by hand. A scoped helper taking a closure, or a `defer` that restores the saved values,
  would make the restore impossible to forget on an early return.
- `StateRun.ops` holds the indices of get, set and update in `EffectDef.ops`, a permutation of
  `0..3`; `StateRun.apply` fills three slots and asserts that none is left empty. A refined
  `type OpIndex = u64 where self < 3` and a `requires` that the three differ would state what the
  assertion checks.
- `define_fn` decides what a definition is with a guarded `match` over a copy of the HIR item
  (bodiless fn, fn, const, handler, trait fn with or without a body, impl fn) and an
  `assert false` for the rest. An enum computed once (`DefBody`) would give the cases names and
  make the impossible one unrepresentable; the same classification is spread over `fn_id`,
  `fn_suspends` and `takes_ev`.
- `Specialization` is a bare `u64` (Blood has no type alias), with `SPEC_MAX` meaning "an
  operation's declared type". A `@derive(Copy)` wrapper with `is_original()`, `suspends_at(i)`
  (the `i < 64 && (spec >> i) & 1 != 0` of `ty_args`) and `for_impl(params)` (the
  `(spec >> 1) << params` of `dispatch`) would keep the bit tricks in one place.
- `resize_type_ids(mut out, n)` could state `ensures` `out.len() == n`, and `match_bound` could
  require `out` to have one slot per scheme parameter.

## Group mono: `mono/`

- `Mono.subst` / `Mono.key_subst` / `Finder.subst` save `subst_args` (and `subst_key`), set them,
  substitute and restore them by hand, because substitutions nest. A `defer` restoring them, or a
  substitution service provided per call (`provide { Subst.With(args) } { .. }` with
  `needs { Subst }` on the store methods), would make the protocol impossible to get wrong.
- `structural`, `satisfies` and `written_show_in` push onto `seen` before recursing and truncate
  after each exit by hand (three copies of the pattern); a `defer seen.truncate(..)` after the
  push would keep the pop next to the push.
- `set_summary` (a function's E and R are `Type.Set`), `comparison_text` (an assert's operator is
  a comparison), `Mono.variants` (derived impls are for enums) and `define_derived`'s Ordering trap
  with `assert false` where Rust has `unreachable!`. `requires` on their callers' inputs, or
  refined ids (`type SetTypeId = TypeId where ..` is not expressible against the table, but
  `requires m.ty(ty) is .Set(_)` is), would state each precondition where it is assumed.
- `Mono.root_type_args` returns `None` for "a generic root that takes arguments", which
  `monomorphize_from` passes on as a `None` root for its caller to report. A `fails
  { GenericRootWithArguments }` row inside the pass would name the reason.
- `missing_impls` is a `Vec<(str, str)>` filled with a linear `contains` check, beside
  `Monomorphized` fields the caller reads once. A diagnostics service (`needs { MissingImpls }`)
  provided by lowering would let the pass report where it finds them.
- `ORD_LESS` / `ORD_EQUAL` / `ORD_GREATER` are `u64` indices into Prelude's `Ordering`; a refined
  `type OrderingVariant = u64 where self < 3` (or an enum mapped to the index) would keep other
  numbers out of `Cmp.ordering`.
- `Mono.has_handler_` is a `Vec<Option<bool>>` memo indexed by `TypeId`, grown on demand. A small
  memo type with `get`/`set` (`requires` the index is in the output table) would hold the
  resizing rule in one place; the same holds for `origins` (`set_origin`).
- `Monomorphized.origins` is a `Vec<Option<FnId>>` indexed by output `FnId` (Rust's
  `ArenaMap<FnId, FnId>`); an `IdMap<FnId, FnId>` in `emela.core` shared with lowering would
  name the pattern once.
