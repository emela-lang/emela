# Refactoring notes: emela/types (body: lambdas, methods, operators, args, refs, patterns, calls)

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output.

Done while porting (structure differs from the Rust code, output does not):

- `body/methods.blood`, `BodyInfer.module_methods`: the items of the module are filtered by
  kind, name and visibility first and by the head of their first parameter afterwards, so the
  program is not borrowed across `first_param_head`. The calls happen in the same order.
- `body/methods.blood`, `BodyInfer.infer_method_call`: the labels of a fn without a declared
  type skip the first parameter without trapping on no parameters (the Rust `&p.params[1..]`
  panics there; the callee type has at least one parameter, so it never happens).
- `body/refs.blood`, `refs_mentions_bound`: `Ty.visit` with a flag instead of the recursion
  through `for_each_child` (a closure cannot call its enclosing function); it reaches the same
  types.
- `body/lambdas.blood`, `BodyInfer.local_fn_head`: `Omitted.Local` owns the context and the two
  positive sets, which are moved in before each parameter type and taken back after it.

Left for the refactoring pass:

- `BodyInfer.callee_uses` and `BodyInfer.provided_to_lambda` are side channels: the caller sets
  them right before `check_args` / `check_expr`, and the callee `take`s them. As explicit
  parameters of `check_args` (or a `linear` token that `check_args` must consume) the rule "set
  just before, read once" becomes a type error instead of a comment.
- `Assigned<T>` (`assign_args`, `label_slot`): `slots.len() == n_params` and "every label
  position indexes `slots`" are kept by the callers. `ensures { r => r.slots.len() == n_params }`
  on `assign_args` and `requires { labels.len() <= slots.len() }` on `label_slot` state them; the
  zip of the slots with the parameter types in `check_args` and `bind_ctor_pat` then needs no
  `min`.
- `Dot.Method` is "only for a callee" (`infer_field` asserts it never comes back):
  `ensures { r => call || r is .Value(_) }` on `infer_dot` turns the `assert false` of
  `infer_field` into a checked contract.
- The save/restore pairs around a body (`s.binder`, `s.name_providers.push/truncate`,
  `s.ctx.enter_scope/exit_scope` in `local_fn_body` and `infer_lambda`) could be one helper with
  `defer`, so an early `return` added later cannot leave the state of an inner binder behind.
- `infer_lambda`: `expected_fn` is kept only when its arity equals the lambda's, and the
  parameters are then indexed with `f.params[i]`. A refined `FnTy` of a known arity (or a
  `requires` on a helper that takes both) would make the index provably in range.
- `option_con` / `result_con` look the Prelude's types up by name at every `!`, `?` and call
  (`check_result_errors`). They are fixed for a program: fields of `BodyInfer` filled in `new`,
  or a refined `TyConId` for "the Prelude's `Option`", remove the repeated lookups and the
  `Option` at each use.
