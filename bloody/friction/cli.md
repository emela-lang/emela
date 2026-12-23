# Blood friction: cli

What got in the way while porting `crates/emela-cli` to `emela/cli` on Blood v0.0.19. Each entry
has a minimal example and the workaround used. Sections come from the parts of the port.

## Integration tests: cli.rs

### A tuple of fields moves them out of the struct

```blood
let run = emela.cli.tests.emela(dir, ["run"])?
expect((run.code, run.stdout) == (.Some(0), "started\n"), describe(run))
// use_after_move: use of moved value `run`: its field `stdout` was moved
```

The Rust tests compare `(run.code, run.stdout.as_str())` and then print `{run:?}` in the message.
Building the tuple moves the `str` field, so the struct cannot be read afterwards (a plain
`assert (a.x, a.y) == (..)` is fine only when nothing reads the struct again). Workaround: compare
field by field with `&&` (`run.code == .Some(0) && run.stdout == "started\n"`).

### `assert` takes no message

Rust's `assert_eq!(run.code, Some(0), "{command}: {run:?}")` names the loop iteration that
failed; Blood's `assert` shows the two values but not which iteration. `std.test.assert_eq(label,
got, want)` prints the label only. Workaround: a file-local `expect(ok: bool, context: str)` that
calls `std.r#test.fail_msg(context)` when `ok` is false, with a `describe(run)` that renders the
Rust `{run:?}`.

### `test` cannot name a local

```blood
let test = emela.cli.tests.emela(dir, ["test"])?
// syntax_error: `test` is a keyword; use `r#test` to name it
```

The Rust tests name the result of `emela test` `test`. Workaround: `tested`.

### The default test timeout is 30 seconds

`library_only_project_uses_lib_as_entry_for_check_and_test` runs `emela` about sixty times, and
timed out at 30 s even against the Rust executable. Workaround: `@timeout(ms: 600000)` on that test.
