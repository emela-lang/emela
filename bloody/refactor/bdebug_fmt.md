# Refactoring notes: pkg/bdebug_fmt

## Refactoring pass (end of M1)

Applied:

- `f699197b`: a property test (`std.Tape`) of `split_whitespace` and `trim` on random text that
  mixes ASCII and Unicode whitespace (U+00A0, U+3000, U+2028, U+1680, U+0085) with U+200B, which
  looks blank but is not whitespace: the pieces are non-empty, hold no whitespace and keep every
  other character; `trim` equals `trim_start` after `trim_end`, is idempotent and leaves no
  whitespace at either end. A mutation that stops `trim_end` at U+3000 makes it fail.

Rejected:

- A `requires` that the predicates and escapes take a scalar value: `unicode_tests.blood` asks
  `is_private_use(0xdfff)`, and the exhaustive tests walk every scalar value, where a per-call
  contract costs time on the slowest tests of the package.
