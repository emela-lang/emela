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

## Result of the refactoring pass (end of M1)

### Applied

- `9594f859` `requires` for the shape of the IR that `Emitter.escape` and `Emitter.show_enum_fn`
  read (`escape_arms_valid`, `variants_typed`), instead of `assert`s in the middle of the body.
  Also needed by the next one: an `assert` while a `linear` block is open is an exit path.
- `7dca534a` `linear struct Block` for indentation: `Emitter.open` / `close` (and `indented` /
  `dedent`, `middle` for `} else {`, `close_if_open`) replace every `indent += 1` / `indent -= 1`
  pair. A forgotten close is a compile error, and `dedent` asserts that blocks close innermost
  first. `with_` no longer keeps a `Vec` of open `try`s closed by a reverse loop: `with_from`
  recurses once per binding, which is the nesting of the JS it writes. `match_` and `escape` name
  their optional blocks (`matched`, `guarded`, `labeled`) instead of counting them in `opened`.
- `fd4dea0c` `linear struct Enclosing` for what a JS function body must not see of the
  function around it (`loops`, `fail_targets`, `generator`): `enter_function` /
  `leave_function`, used by `lambda` and by the top-level functions of `emit_module`, instead of
  three `std.mem.replace` calls and three assignments.
- `481e27cc` `requires` for the arity of `Emitter.builtin` (`builtin_arity`), `Emitter.fiber`
  and `Emitter.handler`, instead of `assert`s at the top of the body.
- `a7121968` `requires name.starts_with("$")` on `Emitter.rt`: the output side of the rule that
  `runtime_top_level_names_start_with_dollar` checks on the runtime side.
- `b158c377` Property tests (`std.Tape`) in `emit_tests.blood`: `function_names` answers
  distinct identifiers that are neither a unit variant's value nor a local's name; `unparen`
  answers its argument or the argument without one enclosing pair; `js_string` and
  `template_escape` stand for the original text and leave nothing unescaped. Each catches a
  mutant (see the commit).

### Rejected

- A service holding the module (`needs { Ir }`, `provide { Ir.Of(m) }`): a layer may hold a
  `view` of the module, but a layer op cannot return a borrow of its state (`view_escapes`), so
  every `m.enums[..]`, `m.functions[..]` would clone through an op on the hottest path. The free
  helpers (`local`, `pattern`, `is_simple`, ...) take the module too and would keep the parameter.
- Guards for `e.loops.push` / `truncate` in `stmt` and `e.fail_targets.push` / `truncate` in
  `escape`: each pair wraps one call on adjacent lines; a type for it would add more than it
  says.
- `show_param(i, n)` with `requires`: the check stays an `assert`, because
  `showing_type_param_outside_enum_show_panics` expects the trap kind `AssertionFailed`.
- `type RtName = str where ..`: every `e.rt("$$x")` would need `RtName(..)`; the `requires` on
  `rt` says the same once.
- `Linear.No | Reads | Sets` for `tail_linear`: not about a Blood feature, and the `mut sets`
  flag is documented where it is set.
- One `Site.message(kind)`: the return and argument forms of the three messages differ in more
  than the noun, so a shared helper would take two strings per call.
- `@derive(Default)` for `Options`: the default is `RuntimeMode.Import(.None)`, not a variant
  without fields, and `Options.new()` is public API (the driver uses `Options { .. }`).
- `tests/common.blood` holding one `run_checked` and one `ClockKit`, and a builder service for
  `Kit`: each test file's `run` mirrors its Rust file's helper (loopify or not, harness, group),
  which keeps them easy to compare; a layer cannot capture the `mut Module` the kits build
  (`layer_captures_borrow`), so the module would have to move in and out of every test.
- The property tests use the default seeds (0..7) like the other packages; the `unparen` mutant
  needs about 50 seeds to be caught (`blood test --seeds 300`).

### Cross-package proposals

None. The public API (`Options`, `RuntimeMode`, `emit_module`, `emit_program`,
`emit_module_exporting`, `emit_test_main`, `TestEntry`, the constants) is unchanged; the new
`Emitter` functions and `Block` / `Enclosing` are additions inside `emela.codegen_js.emit`.
