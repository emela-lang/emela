# Refactoring candidates: emela/core opt (group reduce2: reduce, iota, delta, cse)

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
