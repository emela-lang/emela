# Blood friction: workspace

What got in the way while porting Emela to Blood v0.0.19: missing pieces, compiler bugs and rules that
forced a workaround. Each entry has a minimal example and the workaround used. Newest last.

## Workspace members must be inside the checkout

`workspace.blood` refuses `members: ["../other-repo"]` ("member is not inside the checkout"), so a
package in a sibling repository cannot be developed alongside the workspace with a path dependency.
Workaround: develop general-purpose packages under `pkg/` and split `pkg/` out into `Allianaab2m/kekkijyutsu` with `git subtree split`.

## Failure messages are cut at 200 bytes

`std.test.fail_msg` shows at most about 200 bytes of the label, which hides most of a multi-line
snapshot difference. Workaround: `snapshot.check` writes the full actual output to
`target/snapshots/<name>.actual` and puts the first differing line at the front of the message.

## `blood build` leaves out `*_spec.blood` files

Blood counts `*_spec.blood`, `*_test.blood`, `tests.blood` and files under `tests/` as test files
(`blood guide packages`), and `blood build` does not load them. `emela/lir/opt/drop_spec.blood`
(the Rust `opt/drop_spec.rs`) is an ordinary module, so `blood check` and `blood test` passed while
`blood build emela.cli.main` failed with `unbound_name: emela.lir.opt.drop_spec.run is not bound`,
which does not say that a whole file was skipped. Workaround: the file is
`drop_specialization.blood`; its namespace stays `emela.lir.opt.drop_spec`.
