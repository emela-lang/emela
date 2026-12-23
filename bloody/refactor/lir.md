# Refactoring candidates: emela/lir

Where Blood features that Rust lacks would make `emela/lir` easier to follow, by module group,
and what the refactoring pass at the end of M1 did with each. Commits are on the branch of the
pass (`refactor(bloody/lir): ...`).

## Applied

- Stage preconditions as `requires` (aed594c6): `convert_closures` (`.Flow`), `explicit_defects`
  (`.ClosuresConverted`), `state_machines` (`.DefectsExplicit`), `insert_rc` and
  `insert_borrow_signature` (`.StateMachines`), `devirt.run_with`, `closure_sra.run` and `sra.run`
  (`.ClosuresConverted`), `opt.rc.run`, `opt.run_heap` and `opt.run_heap_with` (`.RefCounted`).
  The precondition is in the signature and a violation blames the caller. `run_mid_observed` and
  `run_mid_with_observed` keep their `assert`: the test `mid_rejects_a_flow_module` expects the
  trap kind `AssertionFailed` from that entry. `dce.run`, `switch.run`, `reuse.run` and the scans
  get no contract: they accept any stage by design (tests use that for the deopt).
- `verify.blood` scopes and enclosing constructs (1eb93377): `State.mark` returns a
  `linear struct ScopeMark` that `State.unscope` consumes, `State.enter` an `Entered` that
  `State.leave` consumes, and `State.enter_body` a `Body` (frame, `Encl.Frame` and the parameters'
  scope) that `State.leave_body` consumes. A forgotten or doubled close is a compile error
  (`linear_not_consumed`), on early returns too.
- `opt.rc.region` / `opt.rc.statement` (62cb8bc5): `-> Ends fails { NotPaired }` instead of
  `Option<Ends>`; `.None` meant "a path rules the pair out", an early exit of the proof.
- `opt.sra.plan_record` (eb2bf03a): `fails { Deopt }` with one variant per reason of the record
  contract's "Deopt" list (`Landing`, `UnknownEscape`, `Escapes`, `Unused`, `OtherUse`,
  `ReferenceField`, `NoArm`, `ReadNotPlain`, `UnreadVariableField`) instead of `bool` and comments;
  `plan` counts every failure in `Plan.deopts` as before.
- `defects.Explicit.term` (a9cb52ad): `requires !protect_top || !x.stack.is_empty()` for the
  `x.stack.len() - 1` of a `protect` body's `yield`.
- `from_core` (5be804cb): `match (try ..) { .Ok(v) => .., .Err(_) => {} }` became
  `if (try ..) is .Ok(v)`, `try { .. } catch { Div {} => .None }` for "the type, `.None` if
  control does not reach the end", and `l.expr(g) catch { Div {} => return }` for a guard.
- `from_core.Lower.close` / `Lower.finish` (3868dae4): `requires !l.open.is_empty()` and
  `requires l.open.len() == 1` instead of `assert`s.
- Laws stated by example (719daa4c): `opt/switch_laws_tests.blood` checks on seeded inputs that
  `contiguous_runs` gives exactly the distinct keys as maximal runs, and that `total_key` keeps the
  order of non-NaN floats and is injective on bit patterns.

## Rejected

- `switch.normalize_cases` canonical form as a refined type or `ensures`: a contract clause must be
  total, and the key order calls `std.text.cmp` and a closure (`Vec.any`), which the checker refuses
  (`totality_violation`, `friction/lir.md`). A refined `Case` list would change the IR type the
  backends read. Not done; `is_dense`, `variant_keys` and `variant_span` keep no `requires` either,
  since a backend may meet an unnormalised switch when the pass is off.
- `sra.Plan.apply` chains resolved at `Plan.add` with an `ensures`: the clause would walk a `Map`
  (not total, as above), and resolving at each `add` must also rewrite earlier values that point at
  the new key, which is more code than the one resolution in `apply`.
- `from_core` linear `open`/`close` handle or scoped `l.seq { .. }`: the body's sequence is opened
  in `Lower.new`/`start` and closed in `finish` (a linear token cannot live in `Lower` without
  making `Lower` linear), `escape` closes its outer sequence on one of several paths inside a
  loop, and a closure taking `mut Lower` cannot propagate `Div` with `?`. The `requires` on
  `close`/`finish` states the rule instead.
- Diagnostics services (`verify.State.errors`, `rc_check.Check.errors`, `from_core.Shared.errors`):
  the rest of the state is threaded as `mut c` / `mut l` through every step anyway, so a service
  would add a `needs` and a `provide` without shortening any signature.
- Refined index types (`verify` `frame_of` and the per-variable tables, `ownership` `Node.Stmt`
  index, `Open.cache_mark`, `Row.arm`, SRA field indices, `BorrowFacts` vectors parallel to
  `params`): the bound is a run-time length, which a `where` cannot name.
- `rc_check` `type Refs = i32 where self >= 0`: the check decrements first and reports a negative
  count before clamping it; a refined element would trap at the decrement instead of reporting.
- `HeapModule` refined by `stage >= .DefectsExplicit`: the stage is a field the passes change; a
  refinement checked at construction would not follow it.
- `opt.analysis.Cache` linear handle per generation: the cache is keyed by analysis and read back
  through a closed enum; a linear handle would have to be threaded through every pass that reads
  facts, for a misuse no pass makes.
- `assert false` + dummy return after `let .. else` (`Counter.run`, `lift`, `depth_of`, ...): Blood
  has no trapping lookup (`Map` has no index operator) and a `requires` does not refine the
  pattern, so the `else` would stay. Unchanged.
- `heap.copy.Copier` source identity: not expressible (a struct holding a view taints what goes
  into it, `friction/lir.md`).
- `pat.PatRef` arena: a data-layout change for fewer copies, not a Blood feature; out of scope for
  a pass that keeps the output and the speed.
- `borrow_signature` `requires sig.len() == f.params.len()`: there is no `write_signatures`; the one
  place that builds a signature resizes it to `params` right there.
- Closure save/restore helper for `Lower.fail`/`Lower.fails`: three sites, each restoring at a
  different point; a closure helper cannot pass `Div` on with `?`.
- `devirt`/`closure_sra` `uses` and `dce.collect`/`reuse.uses_of` merged walks: not Blood-specific,
  and the passes would no longer map one to one onto the Rust modules.
- Fixpoint laws of `borrow`/`escape` as property tests: there is no generator of well-formed LIR
  call graphs; writing one is larger than the analyses. The `assert`s in the loops stay.

## Cross-package proposals

None. No public signature of `emela.lir` changed and no `pub` item was added. The new `requires`
clauses only narrow inputs the passes already rejected with an `assert`, except on `sra.run` and
`opt.rc.run` (the Rust code states their stage only in comments), whose callers are the pipeline
and the tests, all at that stage. The C and Wasm backends of milestone 2 reach these passes
through `emela.lir.pipeline`, which runs them in stage order.
