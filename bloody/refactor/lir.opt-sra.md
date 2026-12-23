# Refactoring candidates: emela/lir (opt-sra group)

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
