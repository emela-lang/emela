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

It also makes a new file `rw-------` whatever the umask (the temporary file is `0600`), where
Rust's gives `0o666` less the umask. `std.sys.Fs.open(path, .Truncate)` writes in place but
creates with the fixed mode `0o644` before the umask, so under umask 002 a new file is
`rw-r--r--` where Rust's is `rw-rw-r--`.

Workaround: `emela.pome.fs.write` opens the file with
`std.sys.Fs.open_mode_os(OsPath.from_str(path), .Truncate, 0o666)`, writes with
`std.sys.Fs.write_all` and closes it, which is `open(2)` with Rust's flags and mode. Every writer
that Rust gives `std::fs::write` uses it.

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

## Argument parsing

### The derived CLI cannot reproduce clap's output, so clap is ported by hand

`@derive(cli.Command)` parses a command line, but its help, usage lines, errors, suggestions and
exit statuses are its own. The Rust binary's are clap 4.6's, byte for byte (and the help text of
`--help` is part of the observable output). Workaround: `emela/cli/clap/` is a small port of
clap_builder (builder, parser, matcher, validator, usage, help template, error formatter, Jaro
suggestions, anstream's colour choice), and `emela/cli/args.blood` builds what the derive builds.

### Two private functions of the same name in two files of one namespace collide

```blood
// usage.blood
priv fn write_args(cmd: Command, incls: Vec<str>, force_optional: bool, required: Vec<str>) -> str { .. }
// help_template.blood
priv fn write_args(args: Vec<Arg>, positional: bool, use_long: bool) -> str { .. }
```

is `duplicate_definition`, although each is used only in its own file. clap has
`Usage::write_args` and `HelpTemplate::write_args`. Workaround: `write_usage_args` and
`write_help_args`.

### A test title that is a name in the namespace collides with it

```blood
pub fn jaro(a: str, b: str) -> f64 { .. }
test "jaro" { .. }           // duplicate_definition: `emela.cli.clap.jaro`
```

Workaround: titles that are sentences (`test "jaro matches strsim"`). The ported Rust tests keep
their function names as titles; none of them is also a name in `emela.cli`.

### `Vec.insert` at a valid index still has to handle `NotFound`

Sorted insertion (clap's `BTreeMap` of arguments by display order, and `did_you_mean`'s
`binary_search_by` + `insert`) needs `v.insert(at, x) catch { NotFound { .. } => {} }`, which
`blood lint` reports as `empty_catch_swallow`. Workaround: push everything and use the stable
`Vec.sort_by`, which states the order more directly anyway.

### Popping from a call result needs a local

```blood
let best = (try did_you_mean(arg, longs).pop()).ok()   // invalid_inout_argument
```

`pop` takes `mut v`, and a call result is not a place. Workaround: `let found = did_you_mean(..)`
then `(try found.pop()).ok()`.

### Dropping a failure on purpose

clap's `let _ = self.resolve_pending(matcher);` before building an error: `let _ = try f()` is
`silent_try_discard` (also noted in `friction/driver.md`). Workaround: one helper,
`resolve_pending_for_error`, with `let _resolved: bool = (try resolve_pending(..)).is_ok()`.

### A catch arm cannot name the type of its binder

```blood
let matches = command.try_get_matches_from(rest) catch {
    e: emela.cli.clap.Error => return .Exit(e.exit(colors))   // syntax_error: expected `=>`
}
```

Workaround: `e => ..`; the one failure type is inferred.

### A `.None` arm needs the type from outside

```blood
let reporter = match m.get_one("reporter") {
    .Some(r) => ReporterArg.from_name(r)
    .None => .None          // unsupported_type: .None has no expected type here
}
```

The first arm's type does not flow to the second. Workaround: annotate the binding
(`let reporter: Option<ReporterArg> = ..`).

### A `get_view` binding passed to a function returning `str` is a view that escapes

```blood
if args.get_view(0) is .Some(argv0) && cmd.bin_name.is_none() {
    let name = file_name(argv0)      // view_escapes: `argv0` borrows `args`
    cmd.bin_name = .Some(name)
}
```

`file_name` returns an owned `str` (built from `split` and `.clone()`). Workaround:
`let argv0: str = args[0].clone()` after checking `args` is not empty.

### A borrowed loop element in an array literal

```blood
for command in EXPERIMENTAL_COMMANDS {
    assert take(["emela", command, "--experimental-a"]).1 == ["a"]   // view_escapes
}
```

Workaround: `command.clone()` in the literal.

### Wrapping one op of `std.sys.Stdio` in a helper needs `needs { std.sys.Stdio }`

A test layer that makes only stdout a terminal (`layer StdoutTerminal: std.sys.Stdio needs {
std.sys.Stdio } { fn is_tty(fd: i32) -> bool { fd == 1 } .. }`) cannot be provided in a helper
that does not itself need `std.sys.Stdio` (`service_wiring`). Workaround: the helper declares
`needs { std.sys.Stdio }` and each test provides `std.sys.Stdio.Null` around it. The forwarding
layer with `..` itself worked well.

## A process cannot be started inside the `scope` of a ticker

```blood
let built = scope {
    let ticker = fork { tick_until(wake) }
    let built = emela.driver.Backend.finish(out_dir, entry)   // starts cc through std.sys.Process
    stop_ticker(wake, move ticker)
    built
}
```

`blood build` refuses the callers of the backend with `worker_violation` ("the worker reaches an
`extern service` not declared `shareable`"): the body of a `scope` counts as a worker, and
starting a process reaches a non-shareable extern service. The Rust `Native` wrapper runs cc on
the main thread while a ticker thread turns the spinner. Workaround: the native progress line
(`Backend.Native`, `TestBackend.Native`) is set before cc and kept after it, without a ticker;
the spinner shows its first frame until cc ends. Only a terminal sees the difference.
