# Refactoring ideas: emela/codegen_c

Places where a Blood feature would make the port clearer, noted instead of done (see
`bloody/AGENTS.md`).

- `emit.Emitter` and `emit.Cx`: the Rust structs borrow the LIR module and the function; here
  every method takes `m` and `f` next to them. A service for the module being emitted (`needs {
  Emitting }`) would drop two parameters from about forty functions.
- `layout.Layout.size` is a multiple of 8 and `slots() == size / 8`: a refined type
  (`type Size = u64 where self % 8 == 0`) would state it where Rust has `debug_assert_eq!`.
- `writer.Writer`: the `*_begin` / `end` pairs could be a `linear` token returned by each
  `*_begin` and consumed by `end`, so an unclosed block does not compile.
- `CError` collection: `fails { CError }` rows for the single-error paths of `lib.compile_*`
  instead of `Result<_, Vec<CError>>`, keeping the vector only where several are collected.
