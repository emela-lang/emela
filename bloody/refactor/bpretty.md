# Refactoring candidates: pkg/bpretty

- `Doc` handles (pretty.blood) are plain indices that only make sense with the arena that made
  them. An arena-branded handle (a type parameter tying `Doc` to its `Arena`) would rule out
  mixing documents of two arenas.
- `Cmd.flat: bool` (render.blood) mirrors Rust's `Mode`; a two-variant `@derive(Copy)` enum
  would name it at no cost, and `ind` could be a refined type for saturating indentation.
- The layout laws the Rust tests state by example (append with `nil` is the identity, `group` is
  idempotent, rendering at an infinite width never breaks a `line`) fit property tests with
  random documents.

## Refactoring pass (end of M1)

Applied:

- `b3f52c8b`: a property test (`std.Tape`) over random documents (text, `line`, `line_`,
  `softline`, `group`, `nest`, `concat`) checks that a group at an unbounded width renders flat,
  that layout at any width changes only spaces and line breaks, and that `group` of a group and
  `append` with `nil` change nothing. A mutation that swaps the flat and broken sides of
  `flat_alt` makes it fail. Fit decisions stay covered by the 400 documents recorded from Rust.

Rejected:

- Arena-branded `Doc` handles: `Doc` would need a type parameter, which changes every signature
  of the package and of `emela/fmt`.
- `Cmd.flat` as an enum: `if cmd.flat { f } else { b }` reads as well as the enum would, and it
  is not a Blood feature.
- `ind` as a refined type: a refinement states a range, not saturating arithmetic.
