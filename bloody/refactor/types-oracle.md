# Refactoring notes: emela/types/oracle

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output. This module is a temporary copy of driver code; the notes are for the port of
`crates/emela-driver`, which will own it.

Left for the refactoring pass:

- `render.blood`, `from_type`: the help, note and label are three mutable locals that the arms of
  one long `match` set, reset and override (E4301 sets `help` in up to five places). A small
  builder whose last writer wins would state that order instead of leaving it to the reader.
- `render.blood`, `Rendered.help`: the driver keeps a help as the last note; a refined type
  `Help = str where !self.contains("\n")` (the oracle prints both on one line) would make the
  one-line assumption of `compare.py` a checked rule.
- `options.blood`, `collect_tests`: the E2203 diagnostics are collected in a vector returned next
  to the tests; a diagnostics service (`needs { Diagnostics }`), shared with name resolution
  (see `refactor/resolve.md`), would drop `CollectedTests`.
