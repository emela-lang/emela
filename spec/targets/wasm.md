# 16.8 The WASM target `[target.wasm]`

This section defines what can be observed about the component emitted with `--target wasm` and about running it. The meaning of numbers and strings follows 16.1 and 16.2.

## 16.8.1 Form of the output `[target.wasm.output]`

- The name of the target is `wasm`. It is selected with `--target wasm` on the command, or with `[build].target = "wasm"` in `Pome.toml`.
- `emela build` and `emela run` write exactly one file, `main.wasm`, to the output directory. The runtime is included in the same component, and no other files are written. When the entry reaches `SystemTcp.upgrade_tls`, the TLS implementation bundled with emela is included in the same component as well. No external toolchain is used.
- The default output directory is `target/emela/wasm` for `emela build` and `emela run`, and `target/emela/test-wasm` for `emela test`.
- `main.wasm` is a WASI 0.3 component.
  - When the program is an HTTP service (`[lib.http-service]`), `main.wasm` is a component of the world `wasi:http/service@0.3.0`. It exports `wasi:http/handler@0.3.0` and does not export `wasi:cli/run@0.3.0`. A request without a scheme has the scheme `http`, and one without an authority has an empty authority (`[lib.http-service]`). The tasks started with Spawn run after `handle` has returned the response, in the same call. While they run, the instance is held, and the next call of `handle` waits for them.
  - Otherwise it exports the interface `wasi:cli/run@0.3.0`, whose `run` calls `pub fn main` of the entry module. If the entry module has no `main`, `run` does nothing and returns.
- The component always imports `wasi:cli/stdout@0.3.0`, `wasi:cli/stderr@0.3.0` and `wasi:cli/exit@0.3.0`. It also imports `wasi:cli/environment@0.3.0`, `wasi:random/random@0.3.0` and `wasi:clocks/system-clock@0.3.0`, each only when the entry reaches a host function of `Std.Env` or `Std.Process`, `Std.Random` or `Std.Clock` that uses it, and `wasi:sockets/types@0.3.0` and `wasi:sockets/ip-name-lookup@0.3.0` only when the entry reaches an operation of `SystemTcp` (`[target.wasm.external]`). When the entry reaches `SystemTcp.upgrade_tls`, it also imports `wasi:random/random@0.3.0` and `wasi:clocks/system-clock@0.3.0`. An HTTP service also imports `wasi:http/types@0.3.0`. It imports nothing else. Standard output and standard error are each written through one stream passed to `write-via-stream`, and an exit code other than 0, including one that `main` returns as an `ExitCode` (`[dyn.error]`), is passed with `exit-with-code`. The output of `dbg` is written to standard error.
- The bytes of a write are handed to the host before the write returns. If the host stops reading a stream, later writes to it are dropped without an error.

## 16.8.2 Running `[target.wasm.run]`

- `emela run` writes `main.wasm` and then runs it with `wasmtime run -S p3=y main.wasm <args...>`. The arguments written after `--` are passed as they are, after `main.wasm`. Standard input is inherited. wasmtime provides the WASI 0.3 features, which need wasmtime 49 or later.
- When the program is an HTTP service, `emela run` runs `wasmtime serve -S p3=y,cli=y main.wasm`. The arguments written after `--` are passed to wasmtime before `main.wasm`.
- When `main.wasm` imports `wasi:sockets/types@0.3.0`, `emela run` and `emela test` also pass `-S inherit-network=y,allow-ip-name-lookup=y` to wasmtime, before `main.wasm`. Otherwise they do not, and the program has no access to the network.
- The wasmtime used is the executable in the environment variable `EMELA_WASMTIME` if it is not empty, and otherwise `wasmtime` on PATH.
- If wasmtime cannot be started, it is E9101. When it is not found, the message is ``` `<executable>` not found ```, with the note `install Wasmtime 49 or later and add it to PATH, or set EMELA_WASMTIME to the wasmtime executable`. When it cannot be started for any other reason, the message is ``` cannot start `<executable>`: <reason> ```. `<executable>` is the value of `EMELA_WASMTIME` or `wasmtime`.
- Before running, the command reads the version from `<executable> --version`. If its major version is older than 49, it is E9101 and the program is not run: the message is ``` `<executable>` is <version>, but target `wasm` needs wasmtime 49 or later ```, with the note `install Wasmtime 49 or later, or set EMELA_WASMTIME to a newer wasmtime executable`. `<version>` is the output of `--version` without the surrounding whitespace. If the version cannot be read, the program is run. The same check is made by `emela test` (`[cmd.test]`).
- When no task can run, the runtime waits for a completion with `waitable-set.wait`; at switches it takes the delivered ones with `waitable-set.poll` (`[task.basic]`). WASI 0.3 does not report that no more completions will come, so global exhaustion (`[dyn.suspend]`) is not found on this target, and the program keeps waiting. An external function that a host never completes cannot be written on it yet (`[target.wasm.external]`).
- If a defect remains when main ends, one line `defect: <message>` is written to standard error, and the program exits with exit code 101. If an error remains, one line `error: <the error value shown>` is written, and the program exits with exit code 1 (14.3). If neither remains, it exits with exit code 0.
- In this target, a program that cannot obtain the memory it needs takes the implementation-defined result of `[dyn.memory]` rather than one of the defect, error or normal endings above.

## 16.8.3 External functions `[target.wasm.external]`

- A fn with `@external(wasm, ...)` that is reachable from the entry point is a compile error with no code: `` external function `f` has a `wasm` import, which the WASI 0.3 component target does not support yet ``. A component can only import the interfaces of its WIT world, and declaring the WIT of a host written by a user is not supported yet (`[open.list]` #56). Only this error is reported for such a fn, not also an error for its parameter types, for being a `suspend fn` or for taking a callback. E5201 and E0428 are not used on this target.
- The rule above also applies to a fn written by a user that names the same WASI 0.3 function as a std handler below. Only the bundled external functions of `Std` are host calls.
- These handlers of the std platform work on WASM. They reach the host through the runtime in `main.wasm`, so the rule above does not apply to them.

  | Handler | Host function |
  |---|---|
  | `SystemConsole` (`print_line`, `print_error_line`) | `write-via-stream` of `wasi:cli/stdout@0.3.0` and `wasi:cli/stderr@0.3.0`. The text, then a newline |
  | `SystemStdout` (`print`, `print_line`), `SystemStderr` (`print`, `print_line`) | `write-via-stream` of `wasi:cli/stdout@0.3.0` and `wasi:cli/stderr@0.3.0`, on the same streams as `SystemConsole`. The text, then a newline for `print_line` |
  | `SystemArgs` (`get`, `list`) | `get-arguments` of `wasi:cli/environment@0.3.0`, called once per run. The list without its first element |
  | `SystemEnv` (`get`) | `get-environment` of `wasi:cli/environment@0.3.0`, called once per run. The value of the first entry with the name, or `None` |
  | `SystemRandom` (`int`, `float`) | `get-random-u64` of `wasi:random/random@0.3.0`. `int` is the low 32 bits as a signed integer; `float` is the top 53 bits times 2^-53, in `[0, 1)` |
  | `SystemClock` (`now`) | `now` of `wasi:clocks/system-clock@0.3.0`. Unix epoch milliseconds, `seconds * 1000 + nanoseconds / 1_000_000` with the division truncated |
  | `SystemTcp` (`connect`) | `resolve-addresses` of `wasi:sockets/ip-name-lookup@0.3.0`, then `create` and `connect` of `tcp-socket` in `wasi:sockets/types@0.3.0`, for each address in the order resolved, until one connects. No address is HostNotFound; every address refusing is ConnectionRefused |
  | `SystemTcp` (`read`, `write`, `close`) | The stream returned by `receive` and the stream passed to `send` of `tcp-socket`. `close` drops both streams and the socket |
  | `SystemTcp` (`upgrade_tls`) | None for TLS itself. The TLS handshake and records are computed inside the component, by the TLS implementation bundled with emela, and the bytes go through the streams of `tcp-socket` above. It uses `get-random-bytes` of `wasi:random/random@0.3.0` and `now` of `wasi:clocks/system-clock@0.3.0`, the latter for the validity period of certificates |

- On WASM, `SystemRoots` of `Std.Tcp` is the set of root certificates bundled with emela, which is the list of certificate authorities trusted by Mozilla at the release of that version of emela. The roots that the operating system trusts are not read.
- An `@export(wasm, ...)` written by a user is a compile error with no code: `` exported function `f` has a `wasm` export, which the WASI 0.3 component target does not support yet ``. The entry adapters of the bundled `Std` are exposed by the runtime.
- `SystemClock.sleep`, `SystemStdin`, `Std.FileSystem` and the client of `Std.Http` (`SystemHttp`) are not available on WASM yet. The entry adapter `Http.serve` is (`[lib.http-service]`).
- `SystemCommand` is not available on WASM: WASI 0.3 cannot start a program.

## 16.8.4 Constructs not supported yet `[target.wasm.unsupported]`

None. Every construct of the language, including suspension, fibers, the Float conversions, the grapheme cluster operations of String, and the notes for release defects (14.4), can be emitted to WASM. The limits on external functions are in `[target.wasm.external]`.
