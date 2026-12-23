# Refactoring candidates: driver (check tests, second half)

- `tests/check/diagnostics/mod.blood`'s `check_files<F, P>` needs the program type `P` named at
  every call (`check_files<emela.driver.Typecheck, emela.driver.TypedProgram>(..)`) because
  `Frontend<P>` is a trait with a type parameter rather than an associated type. A frontend-specific
  wrapper per frontend (`check_typed`, `check_parsed`) or a service for the frontend would drop the
  annotations from every test.
- The tests compare lists of diagnostic codes and lines with `assert a == b` and a hand-written
  message (`traits_expect`). A derived `std.Show` on `Diagnostic` and an `assert_eq`-style helper in
  `snapshot` that prints both sides would replace the per-file helpers.
- `SourceDb.file(id)` traps on an ID from another table. A refined `FileId` tied to its table is not
  expressible, but `requires id.index().to_u64() < db.len()` on `SourceDb.file` would name the rule
  where Rust leaves it to the panic of `Index`.
