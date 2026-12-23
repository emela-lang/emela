# Refactoring notes: emela/types (decl: lower, signature, builtin)

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output.

Done while porting (structure differs from the Rust code, output does not):

- `decl/lower.blood`, `Omitted` / `Scope`: the scope owns its parameters and the state of
  `omitted` (see `friction/types-decl.md`); callers move `FieldCaps`, `Hidden` or `InferCtx` in
  and take it back with `Scope.finish().into_fields()` (`into_hidden`, `into_ctx`,
  `into_local`).
- `decl/lower.blood`, `has_omitted`: one walk with a flag instead of the two copies
  `has_omitted_fails` / `has_omitted_uses`.
- `decl/lower.blood`, `TyTable.result_def`: Prelude's `Result` is looked up once instead of at
  each named type.
- `decl/lower.blood`, `push_set_arg_mismatch`: the Rust closure `ReportMismatch` becomes a function
  that takes the declaration and the parameter index.
- `decl/signature.blood`, `add_external`, `member_signature`, `with_own_tag`: function types are
  rebuilt with `Ty.func_of` instead of being changed in place through `&mut`.

Left for the refactoring pass:

- `decl/lower.blood`, `Scope.finish().into_fields() ?? FieldCaps.finding(.None, 0)`: the fallback
  never runs. A `linear struct` scope (or one scope type per `Omitted` variant) would make
  "the state comes back" a rule of the type, and the `??` fallbacks go away.
- `decl/lower.blood`, `Omitted.Fresh` / `Omitted.Local`: moving the whole `InferCtx` in and out to
  make set variables. A service (`needs { RowVars }` with one op `new_row_var`) provided by the
  body checker would say what lowering needs from the context; declarations would provide a
  handler that is never called.
- `decl/lower.blood` and `decl/signature.blood`, `mut diags: Vec<Diagnostic>`: threaded through
  every function as in Rust. A diagnostics sink service (`needs { Diags }`) would remove the
  parameter from about 40 signatures.
- `decl/lower.blood`, `index_u32`, `Marks.set`, `Scope.kind`: type parameter indices are `u64`
  positions converted to `u32` `Bound(i)`. A refined `type ParamIndex = u32 where ...` (or
  `requires i < m.in_set.len()` on `Marks.set`) states what the Rust code assumes.
- `decl/lower.blood`, `FieldCaps`: `found: Option<Vec<..>>` plus `end` encode two modes (finding
  the sets, or numbering known ones). An enum `FieldCapsMode { Finding(Vec<..>), Known { end } }`
  says so directly.
- `decl/lower.blood`, `TyTable.def`: answers `DefId(0)` for an id the table did not make (the Rust
  code panics). A refined `TyConId` of this table, or `requires`, would rule that out.
- `decl/signature.blood`, `op_signature`: `kinds` and `defs` must have the same length (the Rust
  code zips them). `ensures` on `TyTable.effect_param_kinds` (its length is the effect's
  parameter count) would let the zip become an indexed loop without `min`.
