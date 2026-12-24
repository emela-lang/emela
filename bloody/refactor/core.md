# Refactoring candidates: emela/core

Places where a Blood feature Rust lacks would make the port easier to follow, noted during the port,
and what the M1 refactoring pass did with each: **applied** (with the commit), **rejected** (with the
reason) or a **cross-package** proposal.

Findings that decided many items at once:

- Services (`needs` / `provide`) do not pay off for the contexts threaded here. Blood requires
  `needs { S }` on every function on the path to a call (`service_wiring`, also for `priv fn`), so a
  service replaces a threaded parameter one for one with a `needs` clause; and a layer's mutable state
  has to sit in `std.sync.Atomic` or `Shared<Mutex<T>>` and be read back out through an op before the
  `provide` ends. Every service candidate below (diagnostics sinks, counters, read-only tables) is
  rejected for this reason.
- A `requires` / `ensures` clause may call only total functions: a recursive helper (`subst.size`,
  `node_count`, `fits`) or `Map.contains` is refused (`totality_violation`, reported on the function
  that carries the contract). So contracts here are comparisons, arithmetic and small total helpers.
- A `requires` does not narrow a `match`: a function that traps in a "cannot happen" arm keeps the arm
  whether or not the caller's rule is also a contract. Such candidates are rejected when the contract
  would only repeat the match.

## Hub: `ir`, `ir/{typing,verify}`

- Applied (bd96a7ea): `requires f.index() < m.functions.len()` on `Module.define` and
  `Module.define_external` (the `FnId` comes from `Module.declare` on this module). Rejected for
  `Module.variant`: the index already traps at the same place, so the contract would only repeat it.
- Applied (c7894faa): every push onto `Verifier.path` is followed by `defer v.pop_path()`, so a step
  leaves the path on every exit; the lambda's saved `loops` are restored by `defer` too. Rejected: the
  diagnostics service for `Verifier.errors` (services).
- Rejected: `fails { VerifyErrors }` for `verify`. Callers read the error list as data (`opt.check`
  prints it, the `emela/lir` tests match `is .Err(errors)`), so `Result` says what they do; changing it
  would also change the API `emela/lir` uses.
- Applied (b1525b0e), instead of a `linear` or refined wrapper for `Typer.owned`: a private
  `Typer.table()` returns a view of the table to read (the copy once a type was added, else the
  module's), so the branch is in one place. The superset invariant itself is not cheaply checkable.
- Rejected: `requires` for `fn_with_sets` / `set_summary_of`: the trapping arm stays (the match is not
  narrowed), and the clause would copy the type out of the store (`TypeStore.type_at` returns it by
  value) on every call.
- Applied (1b036600): `TypeTable.new` `ensures` that every fixed `TypeId` constant names its type
  (`TypeTable.has_fixed_types`), where Rust checks two with `debug_assert_eq!`.
- Applied (0818bfc2), a property test not in the candidates: `ir_tests.blood` checks the laws of the
  hash-consed table over random types (interning again returns the same IDs and adds none, `has_param`
  agrees with the structure, substitution leaves a parameter-free type alone and removes every
  parameter it has an argument for).

## Group analysis: `opt/analysis` and `opt/reduce/bounds`

- Rejected: a refined `Interval.Range { lo, hi }`. Only `Interval.range` (checked) and `point` build
  one, and a refined payload of a `pub @derive(Copy, Eq, Hash)` enum would be checked on every
  construction inside the fixpoint.
- Rejected: `ensures` for the width of `ranges`' bounds. `arithmetic` and `unary` check the width on
  their last line before returning, so the contract would restate that line; `Ctx.record` does not
  know the width.
- Rejected: a refined `ranges.Step`. `ranges_tests.blood` builds `Step { .. }` literals, and `Step.of`
  / `Step.negated` keep the rule.
- Rejected: `fails { NoCount }` for `ranges.iteration_count`. `?` on `Option` already reads straight;
  each `opt?` would become `opt ?? fail NoCount {}`, and `Induction.iterations` would turn the failure
  back into an `Option`.
- Applied (ac3c15c7), found on the way: the documented preconditions of `ranges.distance`
  (`lo <= hi`), `ranges.ceil_div` (`b > 0`) and `fold.wrapping_div` / `wrapping_rem` (`b != 0`) are
  `requires`.
- Rejected: one shared narrowing for `bounds` and `ranges`. Not a Blood feature; absorbing the one
  difference (ranges records into its `Ctx`) needs a flag or a closure through four functions.
- Rejected: `needs { EffectTable }` for `effect.walk` (services).
- Rejected: a non-copying `Cache.get`. No pass uses the cache yet.
- Rejected: one Tarjan walk. Not a Blood feature (δ's Kosaraju would make three).

## Group reduce1: `opt/reduce/{zeta,beta,eta,fold,algebra}`

- Rejected: `needs { RuleCounter }` for `RuleStats` (services).
- Applied (6f68b197): `fold_unsigned` takes a `@derive(Copy)` enum `Width { U8, U32, U64 }` with
  `mask` and `lit`, so the fallback "any other width is `UInt64`" is gone.
- Rejected: `requires` on β's `expand` / ζ's `reduce_let`, and `ensures` for the size contracts of η,
  algebra and ζ: the clauses would call recursive helpers (`fits`, `beta_call`, `subst.size`), which
  contracts refuse. The `assert`s stay.
- Applied (20c2d772): seeded property tests for the constant folder's arithmetic (every pair of 14
  edge values and 100 random pairs per seed, per type, against exact arithmetic; division by zero is a
  deopt; the minimum divided by minus one wraps).
- Rejected: returning a path instead of a copy from `beta_call`. It needs a view returned through a
  closure, which Blood refuses; not a feature question.

## Group reduce2: `opt/reduce` (mod), `iota`, `delta`, `cse`

- Applied (a011033d): `delta.copy_expr`, `copy_exprs`, `copy_arms`, `copy_assert` and `expand`
  `fails { Exhausted }`; the `Option` plumbing and `Expansion.Exhausted` are gone (measured: no
  difference in test time).
- Applied (91c807c7), as a plain struct rather than a service: `delta.rewrite`'s read-only facts of one
  sweep are a `priv struct Facts`, and its counts go to `RuleStats` as in the other rules.
- Rejected: a refined δ `Budget` and an `ensures` on `expand`. The budget only decreases through about
  forty recursive calls, so the bound holds by construction and a refined type would be re-wrapped at
  each; `node_count` is recursive.
- Rejected: a refined ι depth. Exceeding `MAX_PATTERN_DEPTH` is a deopt, a normal result, not a broken
  precondition; a contract would turn it into a trap.
- Applied (fb1318b6): `iota.value_type` and `cse.expr_type` are one `emela.core.opt.reduce.type_into`.
- Applied (4b4838dd): ι and `cse.framed_has_finalizer` call `zeta.has_finalizer`.
- Rejected: `@derive(Hash)` on `cse.Key` and a `Map` for the plan. It is a lookup-speed change, not a
  Blood feature, and needs `Hash` on `BinOp`, `UnOp`, `OpTy` and `Builtin` in `ir.blood`; the plan is
  bounded by `MAX_CSE_NODES`.
- Rejected: property tests of the rules' postconditions over generated modules. There is no module
  generator yet; the per-type law of the folder is covered above.

## Group fusion: `opt/fusion`

- Rejected: `needs { Fusion }` (services).
- Rejected: a refined per-body count. `compose` compares `applied >= MAX_COMPOSED_PER_BODY` before it
  increments, so the cap holds by construction and the comparison stays for the decision.
- Rejected: one walk for the six `rewrite_*` pairs. Not a Blood feature, and their `fuse` functions do
  not share a shape (`array_get_match` rewrites in place and returns `bool`, `concat` takes no module).
- Applied (6d823e4a): `fold_loop` and `map_loop` `requires p.ev_agrees(m)` (`takes_ev` agrees with the
  type of `f`).
- Applied (c36ee254): `Law.status` is `LawStatus { Implemented { body }, Reserved }`; the runner gets a
  body only from `Implemented`, so a reserved law cannot run. `Law.implemented()` stays.

## Group loop: `opt/loop` and `opt/ceval`

- Applied (78fc8bff): `ceval.try_eval`'s heap and code marks are a `linear struct Marks` taken by
  `Cx.begin` and consumed by `Cx.discard` or `Cx.keep` on each of the three exits; forgetting one is
  `linear_not_consumed`. Measured: no slowdown.
- Rejected: separate id types for the interpreter's indices (`ceval` work is deferred, see
  `after-m2.md`; it touches every index of 2,200 lines).
- Applied (5db59253): `FusedTest.index` is `Index { Var(Local), Lit(Lit) }`; `in_range` classifies
  once and `outside` matches both cases.
- Rejected: a refined unswitch budget. `budget <= 1024` holds by construction (a saturating subtraction
  from the cap); the invariant that matters (body size plus spent budget within the cap) is not
  expressible as a refinement.
- Rejected: `Vec<LoopVar>` in `remove_invariant`. `Recur` arguments are positional, so the positions
  stay in `is_invariant` and `remove_recur_args`. Applied instead (0fff32f9): `requires vars.len() ==
  inits.len()`, which drops the `min` and the guard.
- Rejected: contracts for `MAX_DEPTH` / `FUEL` / `MAX_MEMO` and the `K.Remember` service (`ceval` work
  is deferred; the contracts would repeat the checks at their use on the hot path; services).

## Group lower-expr: `lower/{expr,operators,call,local_fn,suspend}`

- Applied (0f577cd1), merged with the hub's `Specialization` candidate: `Specialization` is a
  `@derive(Copy, Eq, Hash)` struct with `ORIGINAL`, `DECLARED` (formerly `SPEC_MAX`), `suspends_at`,
  `with` (`requires i < 64`), `without`, `is_original` and `for_impl`; the shifts are in one place.
  Rejected: a separate refined `ParamIndex` (the indices arrive as `u32` and `u64`, and the one check in
  `suspends_at` / `with` would not get fewer).
- Applied (bffa4f35): `defer` restores `cx.ev`, `cx.bound`, `cx.fn_name`, `cx.with_cells` and the
  locals in `lambda`, `op_value`, `wrap_in_lambda`, `local_fn`, `body_with_ev` and `with`.
- Rejected: `requires` for `Lowerer.call`'s `positions`: the clause would run the same search again on
  every call, and the fallback stays for typing.
- Rejected: a refined literal per width for `lit_value`: the value comes from the HIR's `I128` at run
  time, so the constructor's check would be the truncation itself, and the type is in `emela.resolve`.
- Applied (13d62107): `Lowerer.callee`, `state_run` and `fiber_target` `fails { Unlowered }` instead of
  `Result<_, Expr>`; callers use one `try { ..? } catch`.

## Group lower-handler: `lower/{handler,with,member,builtin_handler}`

- Applied (bffa4f35, b56aac17): `defer` restores `with`'s saved state and `handler`'s `self_cap` and
  `opened_cell`. `self_cap` no longer stays set after the early `return` of E4001 (the type checker
  reports E4001 first, so no program reaches it).
- Rejected: `ensures` on `member_part` / `tuple_index`: the length is in a local (`tags`), which an
  `ensures` cannot see without rebuilding it.
- Applied (7cd1adfa): one `const` table `BUILTIN_EFFECTS` (module, name, display, `HandlerBuiltin`).
- Rejected: a "complete table" type for `handler`'s tables: a refinement over nested `Vec`s is the same
  run-time scan as `handler_tables_missing`; an `Option`-returning `finish` is not a Blood feature.
- Applied (87002a82): `OpenedCell { cell, suspends }`; the three copies of the match that makes the
  init's cell are `Lowerer.init_cell`.

## Group lower-host: `lower/{fiber,host,derive_std,builtin_impls}`

- Applied (57140b35): `linear struct ExitCodeMain`, consumed by `define_exit_code_main` (both in this
  package, so the hub's call changed with it).
- Applied (0e7d4a22): `requires args.len() == 1` on `StartCall.apply` and `AttemptCall.apply`;
  `requires task_items_in_order(..)` on `wrap_task_items`; `requires n <= 2147483647` on
  `derive_std`'s `int` (instead of a refined count, which would need `.check` at each index).
- Rejected: a refined `TupleLen`: "two or more" is an invariant of `Type.Tuple`; a refinement here
  would repeat it at each push.
- Rejected: `needs { DeriveDefs }` for `Lookups.defs`, and the diagnostics sink for `check_target`,
  `bundled_file` and `collect_host_exports` (services).

## Group lower-hub: `lower.rs`, `lower/types.rs`, `lower/traits.rs`

- Rejected: `needs { LowerErrors }` (services). Cross-package and not recommended: `lower_with` /
  `lower` as `-> Lowered fails { LowerErrors }` would change the callers `emela/driver/frontend.blood`
  and `emela/core/tests/support.blood` for little gain without the service.
- Applied (3e87008c): `defer` restores `current_def` and `spec` in `effect_id`, `op_def` and
  `member_op`.
- Applied (0348b9eb): `StateRun.apply` `requires args.len() == 2 && state_ops_permute(run.ops)`.
- Rejected: a `DefBody` enum for `define_fn`: not a Blood feature, and `fn_id`, `fn_suspends` and
  `takes_ev` ask different questions that one enum would not replace.
- Applied (0f577cd1): the `Specialization` wrapper (see lower-expr).
- Rejected: `ensures` on `resize_type_ids` (its few lines say it) and `requires` on `match_bound` (a
  scan of the whole pattern at every level of the recursion).

## Group mono: `mono/`

- Applied (83f38f69): `defer` restores `subst_args` / `subst_key` in `Mono.subst_as` and `Finder.subst`.
  Rejected: a substitution service (services).
- Applied (fa523e76): `seen.truncate` is a `defer` after each push in `structural`, `satisfies` and
  `written_show_in`, so the loops `return` directly instead of carrying an `ok` flag.
- Rejected: `requires` for `set_summary`, `comparison_text`, `Mono.variants` and `define_derived`'s
  Ordering trap: the trapping arm stays, so the contract would repeat the match.
- Applied (61ff858c): `Mono.root_type_args` `fails { GenericRootWithArguments }`; `run_from` turns it
  into the `None` root.
- Rejected: `needs { MissingImpls }` (services).
- Rejected: a refined `OrderingVariant`: the three private constants are the only values passed, and a
  refinement adds a conversion where `CtorRef.variant` (a `u64`) is built.
- Rejected: a memo type for `has_handler_` and a shared `IdMap<FnId, FnId>`: not Blood features; one
  site each, and a generic map would need an index trait per id type shared with lowering.
