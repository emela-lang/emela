# Refactoring notes: emela/types (check, check/*)

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output.

Done while porting (structure differs from the Rust code, output does not):

- `check/program_types.blood`: every table of `ProgramTypes` has a field default (an empty
  `ArenaMap`, `[]`, `Set.new()`), so `check_program_with` writes `ProgramTypes { ty_table, sigs,
  traits, diags }` instead of 30 lines of `ArenaMap::default()`.
- `check/export.blood`, `HostExports.exports`: a slice field (`[ExternalAttr]`) and
  `host_exports(..) -> Vec<HostExports> from { program }`, the same borrow as Rust's `&'p
  [ExternalAttr]`.
- `check/unused_type_params.blood`: the visit of a type walks a stack of types; the `broken` flag
  became an early `None` (`used_type_params -> Option<Vec<bool>>`).
- `check/export.blood`, `mentions`: takes the list of definitions instead of a `&dyn Fn` predicate
  (its one caller asks for the adapter's type parameters).

Left for the refactoring pass:

- Every check takes `mut diags: Vec<Diagnostic>` (`export_check`, `entry_main_check`,
  `unused_type_params_check`, `public_absence_check`, `const_cycle_check`, `check_layers`,
  `unused_derives`, `Signatures.collect_with_builtins`, `traits_collect`). A `Diagnostics` service
  (`needs { Diagnostics }`, `fn report(d: Diagnostic)`) provided once in `check_program_with` would
  drop the parameter everywhere; the order of the reports is the order of the calls, as now.
  `export_check`'s `retain` over earlier diagnostics (E5105 replaces the errors inside a fn made by
  `@entry`) needs a scoped layer that buffers the reports of one `@entry` body: the service makes
  that rule visible instead of an index-and-retain on a shared vector.
- `check/export.blood`, `entry_fn`: `requires is_entry_adapter(program, adapter)`, the rule its
  caller keeps. `export_check` and `add_entry_exports` read `f.exports[0]` after testing
  `!f.exports.is_empty()`; a refined `type Exports = Vec<ExternalAttr> where self.len() > 0` on the
  HIR (or `Option<NonEmpty>`) would make the index total.
- `check/const_cycle.blood`, `shortest_cycle`: `requires group.contains(start)` and
  `ensures { r => r is .None || (r is .Some(p) && p[0] == start && p[p.len() - 1] == start) }`;
  the `prev.get(at) ?? start` fallback inside the walk back then never fires.
- `check/export.blood`, `span_order` / `duplicates` / `reserved_js_names`: "source order of
  diagnostics" is `(module, start)` written three times in Rust; deriving `Ord` on a small
  `SourcePos { module, start }` and keying by it states it once.
- `check.blood`, `collect_expr_refs` and `check/const_cycle.blood`, `eager_refs`: two walks over
  `ExprKind` that differ in which children they enter (all of them vs. the ones certainly
  evaluated) and in what they collect. A trait `ExprVisitor` with a `children(kind) ->
  Vec<ExprId>` choice (or `Program.child_exprs` plus a filter) would keep one exhaustive `match`
  per rule instead of two copies of the traversal.
