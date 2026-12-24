# Blood friction: workspace

What got in the way while porting Emela to Blood v0.0.19: missing pieces, compiler bugs and rules that
forced a workaround. Each entry has a minimal example and the workaround used. Newest last.

## Workspace members must be inside the checkout

`workspace.blood` refuses `members: ["../other-repo"]` ("member is not inside the checkout"), so a
package in a sibling repository cannot be developed alongside the workspace with a path dependency.
Workaround: develop general-purpose packages under `pkg/` and split `pkg/` out into `Allianaab2m/kekkijyutsu` with `git subtree split`.

## Failure messages are cut at 200 bytes

`std.test.fail_msg` shows at most about 200 bytes of the label, which hides most of a multi-line
snapshot difference. Workaround: `binsta.check` writes the full actual output to
`target/snapshots/<name>.actual` and puts the first differing line at the front of the message.

Fixed in Blood 0.0.21: the message keeps about 16 KB and then says how much was cut. The `.actual`
file stays, since it is what a snapshot is updated from.

## `blood build` leaves out `*_spec.blood` files

Blood counts `*_spec.blood`, `*_test.blood`, `tests.blood` and files under `tests/` as test files
(`blood guide packages`), and `blood build` does not load them. `emela/lir/opt/drop_spec.blood`
(the Rust `opt/drop_spec.rs`) is an ordinary module, so `blood check` and `blood test` passed while
`blood build emela.cli.main` failed with `unbound_name: emela.lir.opt.drop_spec.run is not bound`,
which does not say that a whole file was skipped. Workaround: the file is
`drop_specialization.blood`; its namespace stays `emela.lir.opt.drop_spec`.

## `sleep_in_test` takes any `x.sleep(...)` in a test body (0.0.21)

`blood lint` in 0.0.21 reports every call named `sleep` in a `test` body that no fake `Clock` or
`Tasks` layer covers: `std.sys.Clock.sleep(..)`, and also a helper method that only builds IR
(`k.sleep(c, 20)` in `emela/codegen_js/tests/task_tests.blood`). Some tests must wait in real time
for another process (a server writing its log, a program filling a pipe) or for
`std.sync.WaitFlag.wait_timeout`, which no `Clock` layer reaches, and `blood-lint.json` can only
turn the rule off for the whole workspace. Workaround: the IR helper is `Kit.call_sleep`, and each
real wait is a small named helper outside the test body whose doc says why the wait is real time
(`HttpServed.settled_lines`, `let_the_pipe_fill`, `wait_three_ticks`).
