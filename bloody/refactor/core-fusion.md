# Refactoring candidates: emela/core, the fusion laws (opt/fusion)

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
