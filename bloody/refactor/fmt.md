# Refactoring candidates: emela/fmt

Triaged by the refactoring pass at the end of M1.

## Applied

- `Printer.pending` and `Printer.at_break` (printer.blood) are one `@derive(Copy, Eq)` enum
  `Edge` (`AtBreak`, `InLine`, `AfterTrailing`) (8ad7c31e). `at_break` was only read once
  `pending` was cleared, and every way out of `pending` set `at_break`, so the two flags had three
  states. The two places that set `at_break` while a trailing comment may still wait for its
  newline go through `Printer.reach`, which keeps `AfterTrailing`.
- `Comments` (comments.blood) and the `Printer` that holds it are `linear` (921b0000). A
  printing job ends with `Printer.finish`, which calls `Comments.finish` (failing with
  `FormatError.Internal` when a comment was not printed) and then renders. Forgetting the check
  no longer compiles; `remaining_comments` and `Printer.render` are gone (only `format_with_width`
  used them).

## Rejected

- A read-only service for the tree (`needs { Source }`) instead of the `t: bcst.Tree`
  parameter: every printer function would name the service in its signature instead of taking
  `t`, and the body still needs the tree as a value for every `node.kind(t)`, so it would fetch it
  from the service first. Nothing gets shorter, and the printer is on the hot path.
- A `requires` on `aligned_arms` (printer/exprs.blood) for `aligned` and `arms`: `aligned` is a
  local built from `arms` a few lines above, so there is no caller to hold to a rule.
- `verify` for the laws of `tests/format_tests.blood`: the tape properties already shrink and
  replay, and they are limited by the VM's byte cap (see `friction/fmt.md`), which
  `verify.property` runs into the same way.

## Cross-package proposals

- `Comments` keys are raw `u32` text offsets. A refined offset type belongs in `pkg/bcst`
  (`TextRange.start`/`end` and `SyntaxToken.text_range` would return it), and `pkg/bline_index`
  and the driver would follow. The change starts in `pkg/bcst`.
- `Lay.AlignedArms` carries a `Vec<ArmDoc>`, which `pretty` clones each time it forces the thunk
  (during every fit test). Thunks forced by view (`force(t: view Self, ..)` in `bpretty.Thunk`,
  `pkg/bpretty`) would make that free. Outside `pkg/bpretty` (its own `Static` and test `Probe`),
  `emela/fmt` is the only implementer of `bpretty.Thunk`, so the change touches `pkg/bpretty`, its
  README and `printer.blood`.
