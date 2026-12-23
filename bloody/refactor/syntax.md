# Refactoring notes: pkg/cst and emela/syntax

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output. Left for the refactoring pass at the end of the port.

- `emela/syntax/parser.blood`, `Marker`: make it a `linear struct`, so that every marker is
  either completed or abandoned exactly once, checked by the compiler (rust-analyzer uses a
  runtime drop bomb for this). Needs the implicit abandons (doc markers dropped on a break,
  `newlines_with_doc`) to become explicit `abandon` calls.
- `emela/syntax/parser.blood`, fuel: the lookahead budget is a mutable counter that forces every
  lookahead (`at`, `current`, `at_decl_start`) to take `mut p`. A service (`needs { Fuel }`,
  provided by `parse`) would keep the parser's read-only queries read-only and move the guard out
  of the parser state.
- `emela/syntax/lexer.blood`, `Mode` stack: the bottom of the stack is always `Code`. A refined
  type over the stack (`where self.len() > 0`) or a `requires` on the steps would state the
  invariant the `modes.len() - 1` indexing relies on.
- `emela/syntax/rewrite.blood` and `validation.blood`: chains of `let .Some(x) = ... else { return
  .None }` (old_impl_head, old_handler_head, old_lambda) read better as a helper with
  `fails { NotFound }` and `?`, caught once at the public function.
- `pkg/cst/text_range.blood`: `TextRange.new` already `requires start <= end`; a refined
  `type TextRange = ... where start <= end` on the struct would make every construction checked,
  including struct literals inside the package.
- `emela/syntax/tests/parser_tests.blood` and `parser/grammar_tests.blood`: the proptest regex
  strategies are approximated by drawing pieces from a `std.Tape`. `verify.property` with a
  generator per strategy would add shrinking and replay tokens.
