# Refactoring notes: pkg/bcst and emela/syntax

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output. The refactoring pass at the end of M1 triaged them as below.

## Applied

- `emela/syntax/parser.blood`, `Marker` is a `linear struct` (60c237dc). Every marker is
  completed or abandoned exactly once, and the compiler checks every path. The implicit abandons
  became explicit: `newlines_with_doc` returns as soon as it opens the doc marker, and the doc
  marker of a loop that ends without a declaration goes to `abandon_doc`. Grammar functions that
  take an open marker take it by `move`, as do the item callbacks of `separated_items` and
  `item_list_in`. `CompletedMarker` stays `Copy`: dropping one is normal.
- `emela/syntax/lexer.blood`, `Mode` stack (3ec20b38): the steps state with `requires` what the
  `modes.len() - 1` indexing relies on (`code_step` needs the bottom `Code`, the string steps a
  string above it). The dead `?? .Code` fallback in `lex` is gone. A contract is one comparison
  per token; `blood test emela/syntax` took the same time before and after.
- `emela/syntax/rewrite.blood`, `validation.blood`, `ast.blood`, `ast/items.blood` and
  `parser/grammar/expressions.blood` (397cb15d): the chains of `let .Some(x) = ... else { return
  .None }` are `?` on the `Option`, which returns `.None` from a function returning `Option`.
  This reads better than the `fails { NotFound }` helper proposed here, and keeps the public
  signatures (`old_impl_head` and the others return `Option`, and the driver and the formatter
  call them).

## Rejected

- `emela/syntax/parser.blood`, fuel as a service (`needs { Fuel }`): every grammar function
  would have to name the service in its signature (about a hundred of them), and every lookahead
  would become a service call on the hottest path of the parser. All grammar functions take
  `mut p` anyway, so a read-only `at` would not change a caller.
- `emela/syntax/tests/parser_tests.blood` and `parser/grammar_tests.blood`, `verify.property`:
  the tape tests (`test ... (seed: u64, mut random: std.Tape)`) already shrink on failure and
  replay with `--replay TOKEN`; `pkg/verify` would add a dependency and nothing the tests lack.

## Cross-package proposals

- `pkg/bcst/text_range.blood`: a refined `TextRange` (`start <= end` checked at every
  construction, struct literals included). It changes how other packages build ranges:
  `bcst.TextRange { .. }` literals in `pkg/bline_index/line_index.blood`,
  `emela/driver/frontend.blood`, `emela/driver/diagnostic/render.blood` and
  `emela/driver/diagnostic/types_wording_tests.blood` would go through `TextRange.new` (or the
  refined constructor). Left to the owner of `pkg/bcst`.
