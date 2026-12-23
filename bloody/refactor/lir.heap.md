# Refactoring candidates: emela/lir, heap group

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
