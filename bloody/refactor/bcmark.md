# Refactoring notes: pkg/bcmark

## Refactoring pass (end of M1)

Applied:

- `0fad45dc`: a property test (`std.Tape`) parses random Markdown built from block and inline
  openers (quotes, lists, headings, fences, HTML, emphasis, links, code spans) and checks that
  every `Start` event is closed by the `End` of the same tag, innermost first. A mutation that
  drops `End(Item)` makes it fail.
