# Blood friction: driver (runtime, stdlib and target integration tests)

What got in the way while porting `tests/runtime/task.rs`, `tests/stdlib/{file_system,tcp}.rs` and
`tests/targets/{backends,http_service,suspend_parity}.rs` of `emela-driver` to Blood v0.0.19.
Each entry has a minimal example and the workaround used.

## No detached threads for test servers

The Rust `tcp.rs` starts its plain TCP servers on threads that are never joined
(`thread::spawn(move || for stream in listener.incoming() { .. })`). In Blood a `scope` joins every
`fork`, and a connection handler blocked in `std.sys.Net.recv` cannot be stopped from outside, so
a server that outlives the test body would hang the test. Workaround: the servers are a node
script (`TCP_SERVERS` in `tests/stdlib/tcp_tests.blood`) started as a child with a piped stdin,
like the Rust test's own TLS server; the child is stopped by closing its stdin.

## `std.sys.Command` cannot remove one variable from the inherited environment

The Rust tests call `env_remove("HOST").env_remove("PORT")` and `env("PORT", "0")` on a
`Command`. `std.sys.Command.env` is `Option<Vec<str>>`: `.None` inherits everything and
`.Some(entries)` replaces all of it. Workaround: run the program through `env -u HOST -u PORT
PORT=0 node serve.mjs ..`.

## `try` wraps exactly one failure

```blood
let sent: Result<Vec<str>, std.sys.IoError> = try { [server.send(a)?, server.send(b)?] }
```

is refused when `send` fails `{ std.sys.IoError, std.Malformed }`. With a linear child process in
scope, the natural Rust shape (collect, then drop the server, then unwrap) needs a single error
type. Workaround: `defer Server.stop(move server)` right after starting it, then `?` freely; the
child is stopped on every exit path.

## A load error in one file refuses every test of the run

`blood test a_tests.blood b_tests.blood` with an unbound name in `b_tests.blood` refuses the whole
request (`refused request: [load] rejected unbound_name`), so nothing in `a_tests.blood` runs
either. Workaround: `blood check <files>` first (about 40 s here), then `blood test`.

## Smaller ones

- `std.text.ascii_lowercase(s)` does not exist; the string function is `std.text.ascii_lower_str`
  (`std.text.ascii_lower` takes a `u8`).
- `"$a" + r##"..."##` does not parse (no `+` on `str`); bind the raw string to a local and
  interpolate both.
