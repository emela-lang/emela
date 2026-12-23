# Refactoring notes: emela/types (body/handlers, body/members, body/capabilities)

Places where a Blood feature would make the port easier to follow, left for the refactoring pass
at the end of M1.

- `TyParam.name` carries the capability parameters as strings: `"C(self)"` for the receiver and
  `"C(db)"` for a capability parameter (`handlers_op_ty`, `handlers_cap_param_name`,
  `BodyInfer.infer_op`). An enum field on `TyParam` (`cap: .Receiver | .Param(str)`) or a refined
  `str` type checked once where the name is made would replace the string comparisons and the
  trimming.
- `members_starts_upper` tells a handler member (`fs.Open`) from an operation (`fs.open`) by the
  first letter of a `Label`. A refined `str` type for member names (`where starts with A-Z`)
  would make the split visible in the signatures of `infer_op` and `infer_cap_member`.
- `BodyInfer.infer_op`, `BodyInfer.cap_member_ty` and `BodyInfer.inner_member_ty` repeat the
  same instantiation: the effect's type arguments for the first `n` parameters of the scheme,
  then fresh (or `Bound`) arguments for the rest. One helper returning `(tys, rows)` would show
  that only the treatment of the rest differs.
- `BodyInfer.field_sets` and the `Bound(i)` rows of `handlers_op_ty` are indices into a scheme's
  parameters; a refined index type (`where i < params.len()`) would document what `Bound(i)`
  refers to.
