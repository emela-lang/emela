# Refactoring candidates: emela/codegen_js

Where Blood features that Rust lacks would make `emela/codegen_js` easier to follow (for the
refactoring pass at the end of M1). Same output, same tests.

## emit

- The module is a parameter of every `Emitter` method (`e.value(m, x)`), since a struct holds no
  view. A service holding the module (`needs { Ir }`, `provide { Ir.Of(m) } { .. }`) would take it
  out of some forty signatures; the emitter state stays a `mut` parameter.
- Paired state changes that must be undone on every path:
  - `e.indent += 1` / `e.indent -= 1` around every block (dozens of pairs);
  - `e.fail_targets.push(..)` / `truncate` in `escape`, `e.loops.push(..)` / `truncate` in `stmt`;
  - `std.mem.replace` of `loops`, `fail_targets`, `generator` and `out` in `lambda` and
    `function_body`, put back at the end.
  A `linear struct Indented` (or `Scope`) returned by the opening call and consumed by the closing
  one would make a forgotten close a compile error; for `lambda`, one `linear struct Saved` with
  the four fields.
- `assert false` plus a dummy value stands for each Rust `panic!("invalid IR: ..")` (wrong
  argument counts, operators on the wrong type, `Recur` outside a loop, showing a capability).
  `requires` on the entry points cannot state "well typed" cheaply, but the arity checks can move
  to contracts on the helpers that index (`Emitter.fiber` `requires args.len() == op.arity()`,
  `Emitter.handler` `requires ops.len() == m.effects[effect.index()].ops.len()`), where the caller
  is blamed.
- `show_params: Option<u64>` holds the type-parameter count of the enum show function being
  emitted; `Type.Param(i)` is valid only with `i < n`. A refined `type ParamIndex = u64 where ..`
  cannot see the emitter, but a `requires` on a split-out `show_param(i, n)` would say it.
- `used: Set<str>` holds runtime names, all starting with `$` (`runtime_top_level_names_start_with_dollar`
  checks the runtime side). `type RtName = str where self.starts_with("$")` would state it at each
  `e.rt(..)`.
- `linear_arrays` / `tail_linear` thread `mut sets: bool` through the walk; returning a small
  enum (`Linear.No | Reads | Sets`) would read better, independent of Blood.

## emit/effects

- `convert` matches on `(type, dir)` and `Site`; `Dir` and `Site` are fine as enums. The messages
  are built twice per kind (return / argument); one `Site.message(kind)` would hold them.

## lib, test_runner

- `Options` has one field; `@derive(Default)` could replace `Options.new()` once `RuntimeMode`
  derives a default.
- `embed_tests.blood` and `tools/embed.sh` exist only because nothing embeds a file; nothing to
  refactor in Blood until it does.

## tests

- Each test file repeats `run` (emit, write, run node, check stderr, snapshot) with only the
  harness and the directory changed, and the wrappers (`int`, `var`, `call`, `bin`) and the
  Clock kit (`clock`, `sleep_ty`, `never_clock`, `external`) appear in several files.
  `tests/common.blood` could hold one `run_checked(group, module, harness, m)` and one `ClockKit`
  (with the return type of `sleep` as a parameter: `-> Int` in suspend, `-> ()` in release).
- Every `Kit` method takes `mut m: Module`; a builder service (`needs { Builder }`) would remove
  the parameter from the test helpers as well.
- Laws the tests state by example could be property tests: `function_names` answers distinct
  names for any list of function names; `unparen(s)` is either `s` or `s` without one pair of
  balanced outer parentheses; `js_string` and `template_escape` leave no unescaped `"`, `` ` ``,
  `\`, `$` or control char.
