# Refactoring notes: emela/types (body/errors)

Places in `body/errors.blood` where a Blood feature that Rust lacks would make the port clearer
without changing its output.

Done while porting (structure differs from the Rust code, output does not):

- The large arms of the Rust `expr_row` and `check_subsets` are companions of their own
  (`errors_call_row`, `errors_pipe_row`, `errors_arms_row`, `errors_escape_row`,
  `errors_with_row`, `errors_report_missing`), and the handler and layer arms of `infer_errors`
  (`errors_handler`, `errors_layer`); `push_leak` takes what made the capability from
  `errors_leak_from`.
- `solve_round` solves into `ErrorsSolution` (insertion-ordered) and turns it into the
  `fxmap.FxMap` once (`friction/types-body-errors.md`).
- `origin_of`, `under_platform` and `bound_provider` share `errors_next` (the first
  sub-expression whose row has the element); `tail_span` is a loop instead of recursion.
- Search loops that set a flag and `break` are `for .. else` expressions (`process` in
  `push_unhandled_effects`, `needs` in `started_from`, the tag case of `occurs_outside_caps`).

Left for the refactoring pass:

- `report_unhandled_op` indexes `item.ops[index]` with the `index` of `Origin.HandlerOp`, which
  comes from `HandlerBody.index`. A refined `OpIndex` (or `requires index < item.ops.len()`)
  states what the Rust code leaves to a panic; see the same point in `refactor/types-body.md`.
- `push_leak` scans every diagnostic for an earlier `CapabilityLeak` with the same name and
  place. With diagnostics as a service (`refactor/types-body.md`), the sink can keep the set of
  reported leaks, and `push_coerce_mismatch` the set of reported mismatches, instead of a scan.
- `Escape.caught: Vec<(PatId, DefId)>` and the `named_rejoins` triple are tuples whose fields are
  read by position (`c.0`, `c.1`); small structs (`CaughtArm { pat, error }`) read better and
  cost nothing.
- `check_subsets` routes each unsatisfied constraint by `(origin, kind)`. Its first step, the
  constraints of capability sets (`report_caps`), and its last (`errors_report_missing`) could
  be one `match` on an `Unsatisfied` enum computed from the constraint, so that the order of
  the checks (capabilities, coercions, leaks, then by origin) is visible in one place.
- `solve_round` restarts from nothing each round (`InferCtx.start_round`), and the rounds stop
  when no constraint is added. `ensures` on `place_instance_sets` (the constraint count only
  grows) would state why the loop in `solve_errors` ends.
