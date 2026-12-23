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

