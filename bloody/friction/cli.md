# Blood friction: cli

What got in the way while porting `crates/emela-cli` to `emela/cli` on Blood v0.0.19. Each entry
has a minimal example and the workaround used, one section per part of the port.

## Integration tests: process.rs and suspend.rs

### `IoChild` cannot close one of its captured streams alone

The Rust tests take `child.stdout` (or `child.stderr`), read one line and drop it, so that the
child's next write fails with `EPIPE` while the other pipes stay open:

```rust
let mut stdout = BufReader::new(child.stdout.take().unwrap());
stdout.read_line(&mut first).unwrap();
drop(stdout);
let out = wait(child, ..);
```

`std.sys.IoChild` has `close_stdin`, but nothing that closes only the read end of a captured
`stdout` or `stderr`; `close`, `close_exit` and `wait` either keep draining the pipe (so the child
never sees `EPIPE`) or close everything at once.

Workaround for standard output: `std.sys.spawn_stdout_raw`, whose `ReadPipeChild` owns only the
pipe of standard output and whose `close` closes it before it waits. It takes a
`std.sys.RawCommand`, so the environment is a `std.sys.EnvMap` built from name and value pairs
rather than the `KEY=VALUE` strings of `std.sys.Command.env`, and standard error goes to a file.

Workaround for standard error: the same, with the two streams swapped by a shell that `exec`s the
command, so that no shell process keeps the pipe open:

```blood
priv const SWAP_STREAMS: str = r#"out=$1; shift; exec "$@" 2>&1 1>"$out""#
let argv = raw_words(["/bin/sh", "-c", SWAP_STREAMS, "sh", out_path, emela_exe(), "run", "--target", target])
```


## Commands

### `std.sys.write_text` replaces a file instead of writing into it

`std.sys.write_text(path, text)` (through `std.sys.Fs.write`) puts a new file in place of the old
one. On a read-only file it succeeds, where Rust's `std::fs::write` fails with `Permission denied
(os error 13)`, so `emela fmt` wrote a read-only source that the Rust binary reports as E9003
(`unchanged_files_are_not_written`).

```blood
std.sys.write_text("ro.emel", "x")?   // succeeds although `ro.emel` is mode 444
```

Workaround: `emela.cli.write_file` opens the file with `std.sys.Fs.open(path, .Truncate)`, writes
with `std.sys.Fs.write_all` and closes it, which fails like `open(2)` does.

### No mutable globals for "build once" in tests

The tests run the `emela` executable, which Cargo builds before the tests (`CARGO_BIN_EXE_emela`).
Blood has no such step and no process-wide state shared between tests, so the first test that finds
`target/emela` missing builds it under a lock directory (`target/emela.lock`, made with
`std.sys.Fs.create_dir`) while the others wait for the lock to go.

### `!f() ?? false` parses as `(!f()) ?? false`

`if !std.sys.Fs.exists(path) ?? false` is refused with `unhandled_failure` on `exists`: `!` binds
tighter than `??`, so the failure is not under `??`. Workaround: a helper `exists(path) -> bool`.

### Services in a closure called inside `scope`

The Rust ticker thread runs beside the work of a command. A helper `with_ticker(work: () -> R)`
that forks the ticker and calls `work()` in the same `scope` is refused: `work` captures
`std.sys.Env` and `emela.driver.FileSystem`, which are not `shareable`, and the checker treats a
closure called in a `scope` as one a worker may run. Workaround: the two callers write the `scope`
themselves around their work, with `fork { emela.cli.tick_until(wake) }` and
`emela.cli.stop_ticker(wake, move ticker)`.

### A layer's `let` step must be one call with plain arguments

`let state = Shared.new_mutex<LineState>(LineState.new(width, false))` in a layer is refused as
`unsupported construct: layer_step`. Workaround: a helper `line_state(width)` that builds it.

### `std.tasks.PoolTasks` only at `main`

A function that provides `std.tasks.PoolTasks` itself is refused (`service_wiring`); it must be
wired at `main` or a test, and every function between declares `needs { std.tasks.Tasks }`.

### Host layers cannot be provided inside a closure

`provide { emela.driver.FileSystem.Os } { .. }` inside a closure body is refused; the provide moves
out to the enclosing function.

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
