# Refactoring candidates: pkg/pretty

- `Doc` handles (pretty.blood) are plain indices that only make sense with the arena that made
  them. An arena-branded handle (a type parameter tying `Doc` to its `Arena`) would rule out
  mixing documents of two arenas.
- `Cmd.flat: bool` (render.blood) mirrors Rust's `Mode`; a two-variant `@derive(Copy)` enum
  would name it at no cost, and `ind` could be a refined type for saturating indentation.
- The layout laws the Rust tests state by example (append with `nil` is the identity, `group` is
  idempotent, rendering at an infinite width never breaks a `line`) fit property tests with
  random documents.
