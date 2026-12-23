# Refactoring candidates: emela/core, group `loop`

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
