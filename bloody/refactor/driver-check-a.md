# Refactoring notes: emela/driver (checks)

Places in `check/attributes.blood`, `check/internal.blood` and `ide/actions/impls.blood` where a
Blood feature that Rust lacks would make the code clearer, with the same output.

- All four checks (`check_key_tag`, `check_internal`, `check_external_in_dependencies`,
  `incomplete_impl_diagnostics`) return a `Vec<Diagnostic>` that `typecheck_check` appends in a
  fixed order and then sorts. A diagnostics service (`needs { Diagnostics }`, with a collecting
  layer in `typecheck_check`) would drop the vectors and the `append_move` chain; the sort by
  location stays where it is.
- Done (`Analysis.for_each_read_module(parses) { module, file, parse => .. }`, used by the
  three checks and `collect_tests`): the first three opened with the same loop: every read module with its file and its tree
  (`analysis.files.get(module)`, `parses.get_view(module)`). One function taking a closure
  (`for_each_read_module(analysis, parses) { module, file, parse => ... }`) would state that
  rule once; today it is written three times (four with `collect_tests`).
- `attributes_repeated` returns `(key, first, second, node)` tuples, read as `r.0`..`r.3`. A
  struct (`Repeat { key, first, second, node }`) names them.
- `impls_header_range` guards `start > end` before `cst.TextRange.new`, whose `requires
  start <= end` would trap. The guard can never fire (the `impl` keyword starts the node); with a
  refined `TextRange` built from a node's own children it would go away.
