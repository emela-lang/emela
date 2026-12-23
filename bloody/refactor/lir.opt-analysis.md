# Refactoring notes: emela/lir (opt-analysis group)

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output. Left for the refactoring pass at the end of the port.

- `opt/devirt.blood` `run_with`, `opt/closure_sra.blood` `run`: the stage precondition is an
  `assert m.stage == .ClosuresConverted` (Rust `assert_eq!`). A `requires { m.stage ==
  .ClosuresConverted }` contract would blame the caller and put the precondition in the
  signature, next to the pass contract in the docs.
- `opt/analysis/liveness.blood`, `ownership.blood`: both answer `Unknown` below
  `Stage.DefectsExplicit`. A refined module type (`type HeapModule = emela.lir.Module where
  self.stage >= .DefectsExplicit`) for the inner walks would state where the facts are defined,
  leaving the `Fact.Unknown` answer only at the public entry.
- `opt/analysis/borrow.blood` and `escape.blood`: the fixpoints check monotonicity and convergence
  with `assert`s in the loop (Rust `debug_assert!`). The laws ("a round never turns `true` into
  `false`", "the result is a fixed point") are property-test material: `verify` over generated
  call graphs would state them as laws instead of checking them on each example.
- `BorrowFacts.borrowed_params` and the parameter summary: each `Vec<bool>` is parallel to the
  function's `params`. A refined type (`where self.len() == f.params.len()`) or a contract on the
  constructor of the facts would state the invariant `borrowed(f, i)` relies on.
- `opt/analysis/ownership.blood` `Node.Stmt { seq, index }`: `index < seq.stmts.len()` is kept
  only by construction (`next_node`, `entry_of`); a refined index would make the `stmts[index]`
  read in the worklist checked.
- `opt/analysis.blood` `Cache`: the generation check could move into a `linear` handle per
  generation, so that a pass holding facts of an old generation cannot read them after
  `invalidate_all` (Rust can only drop the entries).
- `opt/devirt.blood` and `opt/closure_sra.blood` `uses`: the two use tables are the same walk with
  a different "special" use (callee of an indirect call / first argument of a direct call). One
  walk taking the special-use rule as an enum would remove the duplicated classification.
