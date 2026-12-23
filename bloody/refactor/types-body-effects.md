# Refactoring notes: emela/types (body/effects, body/suspend)

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output.

Done while porting (structure differs from the Rust code, output does not):

- `body/effects.blood`: the arms of `infer_effects` (fn, handler), of `expr_effects` (lambda,
  local fn) and the `deps` closure of `with_effects` are companions of their own
  (`effects_of_fn`, `effects_of_handler`, `effects_of_lambda`, `effects_of_local_fn`,
  `effects_item_deps`), so that no HIR view is alive across a `mut s` call. The `any` closures
  that call `InferCtx.same_tag` are loops that stop at the first match
  (`effects_minus_has_tag`, `effects_minus_has_cap`, `effects_any_same_tag`): `same_tag` may
  unify, so the short circuit is observable.
- `caps_in` recurses with loops over `Ty.children()` and `effects_row_tys` instead of
  `for_each_child` closures.
- `body/suspend.blood`: `Option::or` is `suspend_or`, called with both sides computed first, as
  the Rust code evaluates them. The `report` closure of `check_fn_op_bodies` is
  `BodyInfer.suspend_report`. `Walker.expr` and `after_resume` copy the HIR payloads (arguments,
  arms, blocks, items) before recursing.

Left for the refactoring pass:

- `Resumed = Option<(Span, bool)>` is spelled out at every signature. An enum
  `Resumed { NotYet, MayHave { at: Span, passed: bool } }` with a `join` companion would name
  the two states and the field the tuple index `.1` hides (`passed`), and replace
  `suspend_or`.
- `CapId.Item { item: u32 }` with the sentinel `OPENED_IN_INIT = u32::MAX`: a refined type for
  the item index (`type ItemIndex = u32 where v < OPENED_IN_INIT`) or a variant of its own would
  keep the sentinel out of the index space (`effects_item_cap`).
- `with_effects`: `assert false` when `s.current` is `.None` (the Rust `expect`). A
  `requires s.current.is_some()` on `with_effects` / `expr_effects` states the rule at the
  signature.
- `check_fn_op_bodies`: `index: Option<u64>` (an operation, or `.None` for the init or release of
  an inner handler) plus the `unreachable!` in `suspend_report`. An enum
  `FnOpBody { Op(u64), MemberPart(DefId) }` built where the bodies are collected carries the
  member and makes the unreachable case unrepresentable.
- The pairs `s.ctx.enter_scope(e)` / `exit_scope()`, `s.with_stack.push` / `truncate` and the
  saved `s.binder` around each lambda and local fn: a `linear` scope token returned by
  `enter_scope` and consumed by `exit_scope` would make a missing exit a compile error.
- `check_handler_cycles` rebuilds each `Entry` field by field to resolve `effect` and `own`
  (no struct update syntax); a companion `Entry.with_tags(effect, own)` would keep it to one
  line.
