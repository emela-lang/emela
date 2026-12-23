# Refactoring candidates: emela/lir (verify group)

- `verify.blood`: the scope marks (`let mark = c.scope.len()` ... `c.unscope(mark)`) and the
  `c.enclosing.push(..)` ... `c.leave()` pairs must be closed exactly once, innermost first, on
  every path out of a step. A `linear struct ScopeMark` / `EnclosingGuard` returned by the opening
  call and consumed by the closing one would make a forgotten close a compile error (the Rust
  closure-based `scoped` cannot be ported as is: closures cannot capture the state mutably and
  re-enter the walk comfortably).
- `verify.blood`: `State.errors` is a diagnostics sink threaded through every step as `mut c`. A
  service (`needs { VerifySink }`) would take it out of the signatures; the rest of `State` (scope
  bookkeeping) stays.
- `verify.blood`: `Expect` is `Option<Repr>` with a name; `YieldTo` and `Encl` are fine as enums.
  `Frame.captures` uses an empty set for the function's frame (Rust: `None`); a refined
  `frame_of: u64 where < frames.len()` would state the invariant the `c.frame_of[i] < current`
  comparison relies on.
- `verify.blood`: the per-variable tables (`defined`, `in_scope`, `frame_of`) are indexed by
  `VarId.index()` and sized to `f.vars.len()`; a refined index type tied to the function would
  remove the trap on a dangling ID (today a dangling ID traps, as the Rust code panics).
