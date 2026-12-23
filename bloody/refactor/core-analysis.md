# Refactoring candidates: emela/core opt (group analysis: analysis, callgraph, effect, ranges, bounds)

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
