# Refactoring candidates: emela/core

Places where a Blood feature Rust lacks would make the port easier to follow. The `opt/` groups'
candidates are merged below at the end.

- The IDs (`FnId`, `Local`, `EnumId`, `EffectId`, `TypeId`) are bare `u32` wrappers indexed into
  the module's `Vec`s. A refined index type per arena (`where self < len`) is not expressible
  against a runtime length, but `requires f.index() < m.functions.len()` on `Module.define`,
  `define_external` and `variant` would state what Rust leaves to a panic in `Index`.
- `Verifier` collects errors in a `Vec` field and threads `path` by push/pop around every
  recursive call (`sub`, `sub_expect`, `pop_path`). A diagnostics service (`needs { Errors }`) and
  a path that is restored by `defer` would remove the bookkeeping from each case.
- `verify` returns `Result<(), Vec<VerifyError>>`; callers only test it or print the list. A
  `fails { VerifyErrors }` row would let `opt.check` and tests use `?`/`catch`.
- `Typer` holds `owned: Option<TypeTable>` as Rust's `Cow`, so every lookup branches on it. The
  copy-on-first-add rule is an invariant (`owned` is a superset of the module's table) that a
  `linear` or refined wrapper could own instead of each method.
- `fn_with_sets` and `set_summary_of` require that the E and R types are `Type.Set`; a `requires`
  contract (or a refined `SetTypeId`) would replace the trap in `set_summary_of`.
- `TypeId` constants (`TypeId.INT` .. `TypeId.UINT64`) must match the order `TypeTable.new` interns
  the fixed types in; Rust checks two of them with `debug_assert_eq!`. An `ensures` on
  `TypeTable.new` (every constant names its type) would check all of them.
