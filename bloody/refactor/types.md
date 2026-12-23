# Refactoring notes: emela/types

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output (the foundation; other parts have `types-*.md`).

Left for the refactoring pass:

- `infer.blood`, `InferCtx.unify_inner` already uses a `fails { TypeErrorKind }` row instead of
  `Result<(), TypeErrorKind>` (with `?` at each recursive call and `try` once in `unify_at`). The
  public `unify`/`coerce`/`join` keep `Result` because the callers branch on it; a `fails`
  row there and `catch` at the few callers that report would read as the Rust `?` does.
- `infer.blood`, `InferCtx.errors`: a diagnostics service (`needs { TypeErrors }`) instead of a
  vector the context carries and the body inference drains.
- `scopes.blood`, `Scopes`: scope ids are `u32` indices into `parents`; a refined type
  (`type ScopeId = u32 where ...`) cannot name the vector's length, but `requires` on
  `common`/`encloses` (`a < parents.len()`) would state what the Rust code assumes.
- `ty.blood`, `Row.insert` keeps the elements sorted by `row_order`; an `ensures` that the
  elements are sorted and without repeats would state the invariant `Row` relies on.
- `ty.blood`, `Ty.tuple` returns `Ty.Error` for an empty list; a refined `Vec` length (at least
  one element) for `Ty.Tuple` would make the invariant in the doc comment checked.
- `sparse.blood`, `SparseMap.update` takes a closure for the Rust `get_mut`; that works, but a
  property test (inserting in any order iterates in index order, `insert` returns the replaced
  value) would state the laws the Rust test gives by example.
