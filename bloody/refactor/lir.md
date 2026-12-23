# Refactoring candidates: emela/lir

Where Blood features that Rust lacks would make `emela/lir` easier to follow, by module group
(for the refactoring pass at the end of M1).

## heap

- Stage preconditions: every pass starts with `assert m.stage == .X` (`convert_closures`,
  `explicit_defects`, `state_machines`, `insert_rc`). A `requires m.stage == .X` contract states the
  input shape in the signature, where callers (the pipeline) see it.
- `heap.copy.Copier`: every method takes `src`, and all calls on one copier must pass the same
  function (the Rust struct borrows it). Nothing checks that. If a struct could hold a view without
  tainting what goes into it (`friction/lir.md`), `Copier { src: view Function, .. }` would make it
  impossible to mix sources; until then, a contract on `Copier.new` recording the source's identity
  is not expressible either.
- `defects.Explicit.term`: `x.stack.len() - 1` for the body of a `protect` relies on the protect
  having pushed its entry; `requires !x.stack.is_empty()` on the `protect_top` path would say so.
- `rc_check.Check`: the errors are pushed onto a `Vec<str>` threaded through the state; a
  diagnostics service (`needs { Sink }`) would let the verifier collect them without the field.
  The per-variable references (`Vec<i32>`) are clamped at 0 after an error; a refined
  `type Refs = i32 where self >= 0` would state the invariant the clamp restores.
- The `assert false` + dummy `return` after a `let .. else` for states the Rust code calls
  unreachable (`Counter.seq`'s break target, `Counter.live_before`'s loop head, `lift`'s closure
  shape) could become contracts on the inputs (`requires` that every block's label has a target)
  or a total lookup that traps with the reason.

## verify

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

## from_core

- `Lower.open` / `Lower.close` must pair up, which Rust and this port check only with
  `assert l.open.len() == 1` in `finish` and `assert` in `push` / `term` (a statement after a
  terminator). A `linear` handle returned by `open` and consumed by `close` (or a scoped
  `l.seq() { l => .. }` that opens and closes around a closure) would make an unbalanced sequence
  a compile error; `branch`, `empty` and `tag_switch` are already that shape.
- Closure bodies save and restore `Lower.fail` and `Lower.fails` by hand around the body
  (`lambda`, `box_result`, and `fail` alone in `with_`). A scoped helper taking the body as a
  closure would keep the restore from being forgotten on a new path.
- `Shared.errors` is a `Vec` threaded through `Lower`; a diagnostics service (`needs { .. }`)
  provided by `from_core` would take it out of the conversion's state.
- `Open.cache_mark <= Lower.cache.len()`, `Row.arm < arms.len()` and "a `Case` has at least one
  key" are invariants kept in comments; refined types (`type CacheMark = u64 where ..`) or
  `requires` on `Lower.close` would state them.
- `pat.PatRef` holds copies of the arms' patterns where Rust borrows them, and `switch_on` copies
  each row it specializes. Patterns could live in an arena (`Vec<Pat>` built once per `match`)
  with `PatRef` holding indices (`Copy`), which would remove the copies and the clone of a row's
  tests.
- `Lower.expr` is the only reason `Div` exists: `fails { Div }` already replaced Rust's
  `Result<Val, Div>`; `branch`, `arm_body` and `lambda` could use `catch { Div {} => .. }` instead
  of `match (try ..)` where that reads better.

## opt-analysis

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

## opt-heap

- `opt.rc.region` / `opt.rc.statement` return `Option<Ends>` where `.None` means "not a pair" and
  is propagated with `?` through the recursive walk. A `fails { NotPaired }` row would say that it
  is an early exit of the proof, not an absent value, and leave `Ends` as the plain answer.
- `opt.borrow_signature.insert_borrow_signature` asserts `m.stage == .StateMachines`; a
  `requires` contract would blame the caller and document the precondition in the signature. The
  same for the `Stage.RefCounted` precondition of `opt.rc.run` and `opt.dce.run` (which the Rust
  code only states in comments).
- The tentative signatures (`Map<FnId, Vec<bool>>` in `opt.borrow_signature`) must stay parallel
  to each function's `params`; Rust resizes them by hand. A refined type over the pair (or a
  `requires sig.len() == f.params.len()` on `write_signatures`) would state it.
- `opt.switch.normalize_cases` produces the canonical case list (keys sorted and distinct, cases
  ordered by their least key, no key in two cases) that the backends and `variant_keys` /
  `variant_span` / `is_dense` rely on. A refined `CanonicalCases` type (`where` that invariant)
  would let those helpers and the backends require it instead of trusting the pass order.
- `opt.dce.collect` and `opt.reuse.uses_of` count variable reads with the same match over
  statements and terminators (one over the sequences, one over the arena); a shared helper with a
  closure parameter would remove the duplication (not Blood-specific).

## opt-sra

- `opt/sra.blood`, `plan_record`: it answers `bool`, and each `return false` is one deopt reason
  that only a comment names (escapes, unknown escape answer, reference field, no arm, unread
  variable field, ...). A `fails { Deopt }` row with one variant per reason (`fail .Escapes`)
  would name them in the code, and `plan` would count them in one `catch`; the Rust contract's
  "Deopt" list would then be the enum.
- `opt/sra.blood`, `run`: the contract's precondition "the module is at `Stage.ClosuresConverted`"
  is only a comment in Rust; `requires m.stage == emela.lir.Stage.ClosuresConverted` states it
  (every caller, `run_mid` and the tests, already meets it).
- `opt/sra.blood`, `Plan.apply`: the substitution chains are resolved with a step counter and an
  `assert` against cycles. Resolving once when the plan is built (`Plan.add`) and keeping the
  invariant "no value of `substitution` is a key" as an `ensures` on that step would make the
  rewrite a single lookup.
- `opt/sra.blood`, `plan_tuple` / `plan_record`: the field index of a read is checked against
  `args.len()` before `args[index]`; a refined index type built once by that check
  (`type Field = u64 where self < n` is not expressible with a run-time bound today) would carry
  the proof to the indexing.
