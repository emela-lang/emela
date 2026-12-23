# Refactoring notes: emela/types (decl/traits, decl/methods)

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output.

Done while porting (structure differs from the Rust code, output does not):

- `decl/traits.blood`: the key `(DefId, DefId)` is the struct `ImplKey { trait_def, ty_def }`,
  so `impls` and `derived` say which half is which.
- `decl/traits.blood`, `Traits.used`: one `std.cell.Cell<bool>` per derived impl instead of a
  `RefCell<FxHashSet>` (see `friction/types-traits.md`). Every derived impl has its flag from
  the moment it is registered.
- `decl/traits.blood`, `register`: the part that builds an impl function's scheme from its trait
  function is `impl_fn_scheme`, so the borrow of `sigs` ends before `sigs.insert`.

Left for the refactoring pass:

- `Traits.satisfies` returns `Result<(), Unsatisfied>` and every recursive call is `?`. A
  `fails { Unsatisfied }` row would drop the plumbing; the callers that collect the failure
  (`collect`, `check_derives`, `body/refs`, `check/program_types`) `catch` it.
- `Traits.used` / `exempt`: what `satisfies` records is a side channel for W3301. A service
  (`needs { DeriveUses }` with a recording layer that `check_program` provides around body
  inference) would make the recording visible in the signatures and let `Traits` be a plain
  immutable table after `collect`.
- `check_derives`: `exempt.set(.Some(..))` ... `exempt.set(.None)` brackets the field checks by
  hand; a block with `defer traits.exempt.set(.None)` keeps the reset with the set.
- `DERIVABLE`, `derive_form_error`: the derivable traits are strings compared by name in three
  places. An enum `Derivable { Eq, Ord, Show, Encode, Decode, ObjectKey, Shaped }` returned by
  `derivable` turns `derive_form_error` into an exhaustive `match` (and the `Show` of the enum is
  the name the diagnostics print).
- `Traits.satisfies`, `candidate_traits`: `Ty.Bound(i)` indexes `env` with a bounds check and a
  silent fallback. A refined index (`type BoundIndex = u32 where ...`) or `requires` on the
  callers ("every `Bound(i)` in `ty` is below `env.len()`") states the invariant the Rust code
  keeps implicit.
- `defining_module`, `candidate_traits`: the Rust code indexes `program.modules[m]`; the port
  does `get_view` + `assert false`. A `Program.module(m) -> view ModuleItems` that traps would
  say it once.
- `impl_fn_scheme`: `n` is `params.len()`; `requires n.to_u64() == params.len()` or computing it
  inside removes the redundant parameter.
