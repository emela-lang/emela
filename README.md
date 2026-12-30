![Emela](assets/icons/emela-logo-wide.png)

Emela is a functional language with typed errors and typed effects, compiling to
JavaScript, WebAssembly and C.

## Status

The current release is **0.29.3**. Each release is listed in
[`CHANGELOG.md`](CHANGELOG.md). The 0.11 compiler lives on the
[`legacy`](https://github.com/emela-lang/emela/tree/legacy) branch.

| Release | Adds                                                                                                                                                                                                                                                                                                                                                                                                   |
| ------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 0.20    | The language: data, pattern matching, modules, typed errors and effects, `suspend fn`, handlers with state, fibers, files, an `Http` client, `@test`                                                                                                                                                                                                                                                   |
| 0.21    | The WebAssembly and C targets, `emela doc`, effect labels                                                                                                                                                                                                                                                                                                                                              |
| 0.22    | Dependencies (`emela pome`), `@external` files copied to the output                                                                                                                                                                                                                                                                                                                                    |
| 0.23    | The test root `test/` and `[dev-dependencies]`, more of the language server                                                                                                                                                                                                                                                                                                                            |
| 0.24    | `trait`, `impl`, `derive` (`Eq`, `Ord`, `Show`), `Std.Map`, `Std.Set`; test helpers move to the Pome [`brix`](https://github.com/emela-lang/brix)                                                                                                                                                                                                                                                      |
| 0.25    | HTTP services (`@entry(Http.serve)`), `@export`, handler `init` arguments, every construct on WASM, `emela test --reporter`, `emela new`                                                                                                                                                                                                                                                               |
| 0.26    | Method calls `x.f(a)`, `Std.Bytes`                                                                                                                                                                                                                                                                                                                                                                     |
| 0.27    | Closures `\|x\| e`, `uses { R }`, `_` in `escape`, `Std.Array`, `Std.Exit`                                                                                                                                                                                                                                                                                                                             |
| 0.28    | `--target native`, `Std.Process` (arguments, standard input and output, the exit code of `main`), local `fn`, `each`, `Std.Json` and `derive Encode, Decode`, capability types `use E`, handler members, one handler for several effects, `Semaphore` and `Queue`, Bun, `emela doctor`, Windows, the compiler in the browser                                                                           |
| 0.29    | `Std.Task` (task groups and background tasks in place of fibers), effect aliases `x <- Effect`, capabilities told apart in types and in R, handlers with type parameters, `[C: Capability]`, the `External` of a module for external functions, `Std.Tcp` on JS, `Instant.parse` and `Duration.parse`, an optimising pipeline for the IR, diagnostic codes in bands of 1000; the target `c` is removed |

The language specification is in [`spec/`](spec/README.md). Changes to it are
proposed in [emela-lang/spec](https://github.com/emela-lang/spec). The
[`emela-lang/specification`](https://github.com/emela-lang/specification)
repository describes the 0.1x language, not the 0.20 series.

## Install

Prebuilt binaries are published for macOS (Apple Silicon) and Linux (x86_64),
and from 0.28 for Windows (x86_64). Running the generated JavaScript
(`emela run`, `emela test`) needs Node.js 22 or later, or Bun 1.4.3 or later
(`EMELA_JS_HOST=bun`). The native target (`--target native`) needs a C11 compiler as `cc` and the
C headers and library of the system (or set `EMELA_CC`, and pass flags in
`EMELA_CC_ARGS`; `emela doctor` checks them). The WASM target (`--target wasm`) needs Wasmtime 49 or later, run as a
WASI 0.3 component with `-S p3=y` (or set `EMELA_WASMTIME`).

```sh
curl -fsSL https://emela.dev/install.sh | sh
emela --version
```

This installs the latest release into `$HOME/.emela/bin`; set
`EMELA_INSTALL_DIR` to change the directory, or `EMELA_VERSION` (for example
`v0.27.1`) to pick a version. On Windows, download
`emela-<tag>-x86_64-pc-windows-msvc.zip` from the
[releases](https://github.com/emela-lang/emela/releases) and put `emela.exe` on
the `PATH`; `install.sh` does not cover Windows, and the native target does not
run there.

With Nix, the flake in this repository provides the prebuilt binary of the latest release
(`emela`), a build from source (`emela-source`), and `overlays.default`, which adds `pkgs.emela`,
`pkgs.emela-source` and `pkgs.emelaVersions."<version>"`:

```sh
nix run github:emela-lang/emela -- --version
nix profile install github:emela-lang/emela
```

Syntax highlighting and language server setups for VS Code, Neovim, Zed and
`bat` are under [`editors/`](editors); see
[`docs/syntax-highlight.md`](docs/syntax-highlight.md).

### The next version

`main` is where the next version is developed, including its breaking changes. To try it, build
it with [Rust](https://rustup.rs):

```sh
git clone https://github.com/emela-lang/emela
cd emela
cargo install --path crates/emela-cli --locked
emela --version # emela <next version>-dev+<commit>
```

This puts `emela` in `~/.cargo/bin`. To update, `git pull` and install again.

### Coding agents

The skill [`emela-write`](skills/emela-write) teaches a coding agent to write, check and test
Emela programs. It is in the [Agent Skills](https://agentskills.io/specification) format. Install
it with [APM](https://github.com/microsoft/apm), pinned to the tag of the release that
`emela --version` shows:

```sh
apm install emela-lang/emela/skills/emela-write#v<version>
```

Without APM, copy [`skills/emela-write`](skills/emela-write) into the skills directory of your
agent (`.claude/skills/` for Claude Code, `.agents/skills/` for agents that read it). The skill on
`main` follows the unreleased language, so take it from the tag of your release.

## A tour

A project is a directory with a `Pome.toml` (empty is fine) and its sources under
`src/`, with the entry point in `src/main.emel`. Each module is one file:
`src/email.emel` is imported as `Email`. This is
[`examples/tour`](examples/tour):

```
tour/
├── Pome.toml
└── src/
    ├── main.emel
    └── email.emel
```

`src/main.emel`:

```emela
# A tour of the pure part of the language. `dbg` prints to stderr.
import Email

# Variants carry labelled fields.
enum Shape {
  Circle(radius: Float)
  Rect(width: Float, height: Float)
}

# A record type.
type Todo(id: Int, title: String, done: Bool)

fn area(shape: Shape) -> Float {
  shape match {
    Circle(radius:)       -> 3.14 * radius * radius
    Rect(width:, height:) -> width * height
  }
}

# Self tail calls compile to loops, so deep recursion is fine.
fn sum(xs: List[Int], acc: Int) -> Int {
  xs match {
    []          -> acc
    [x, ..rest] -> sum(rest, acc + x)
  }
}

fn fizzbuzz(n: Int) -> String {
  (n % 3, n % 5) match {
    (0, 0) -> "FizzBuzz"
    (0, _) -> "Fizz"
    (_, 0) -> "Buzz"
    _      -> Int.to_string(n)
  }
}

fn main() {
  todo = Todo(id: 1, title: "Write docs", done: False)
  finished = Todo(done: True, ..todo)
  dbg(finished) # Todo(id: 1, title: "Write docs", done: True)

  dbg(area(Rect(width: 2.0, height: 3.0))) # 6.0

  dbg(sum(List.range(1, 10001), 0)) # 50005000

  # "1 2 Fizz 4 Buzz Fizz 7 8 Fizz Buzz 11 Fizz 13 14 FizzBuzz"
  List.range(1, 16)
    |> List.map(fizzbuzz)
    |> List.join(" ")
    |> dbg

  dbg(Email.parse("alice@example.com") |> Option.map(Email.to_string)) # Some("alice@example.com")
  dbg(Email.parse("not an email")) # None
  ()
}

# Run with `emela test`.
@test
fn fizzbuzz_of_15() {
  assert fizzbuzz(15) == "FizzBuzz"
}
```

`src/email.emel`:

```emela
# `opaque` hides the constructor and fields outside this module,
# so every Email goes through `parse`.
pub opaque type Email(value: String)

pub fn parse(input: String) -> Option[Email] {
  if String.contains(input, "@") { Some(Email(value: input)) } else { None }
}

pub fn to_string(email: Email) -> String {
  email.value
}
```

```console
$ emela run
Todo(id: 1, title: "Write docs", done: True)
6.0
50005000
"1 2 Fizz 4 Buzz Fizz 7 8 Fizz Buzz 11 Fizz 13 14 FizzBuzz"
Some("alice@example.com")
None
$ emela test
   ✓ fizzbuzz_of_15  0ms

 Tests  1 passed (1)
 Duration  48ms
```

## Commands

Each command takes a project directory or an entry file, and defaults to `.`.
`run`, `build` and `test` take `--target js` (the default), `--target native`, which
builds an executable for this machine with its C compiler, or `--target wasm`, which
writes a WASI 0.3 component `main.wasm` (`target/emela/wasm`) and runs it with `wasmtime`;
`[build] target = "..."` in `Pome.toml` changes the default. JS and WASM run
every construct of the language. The native target does not have `String.length`,
`String.chars`, callbacks across `@external` or HTTP services yet
([`[target.native.unsupported]`](spec/targets/native.md)). The client of `Std.Http`
(`SystemHttp`) runs only on JS: a program that sends a request does not
compile for native or WASM (E5001, [`[target.wasm.external]`](spec/targets/wasm.md)).
`SystemStdin` does not run on WASM yet either.

| Command        | Does                                                                                          |
| -------------- | --------------------------------------------------------------------------------------------- |
| `emela new`    | Creates a new Pome in a new directory; `--lib` creates a library                              |
| `emela check`  | Reports diagnostics without compiling                                                         |
| `emela lint`   | Reports what `check` does and lints; `--fix` applies the automatic quick fixes                |
| `emela run`    | Compiles and runs: JavaScript on Node.js or Bun, a native executable, or WASM with `wasmtime` |
| `emela build`  | Compiles under `target/emela/js` (JS), a native executable (C), or `main.wasm` (WASM)         |
| `emela test`   | Runs the functions marked `@test`; `--reporter pretty\|plain\|agent` picks the output         |
| `emela fmt`    | Formats the sources in place; `--check` only lists them                                       |
| `emela doc`    | Writes the docs of the `pub` declarations as HTML (or `--format md`); `--std` for std         |
| `emela pome`   | Manages dependencies: `add`, `remove`, `install`, `update`, `list`, `verify`                  |
| `emela lsp`    | Starts the language server over stdio                                                         |
| `emela doctor` | Reports whether the programs each target uses are installed; `--format json`                  |
| `emela compiler` | For build tools: `check`, or `emit` without starting another program; writes JSON           |

`emela build`, `run` and `test` take `--profile` on the native target: the
program runs under the sampling profiler of the system (`sample` on macOS,
`perf` on Linux), and a summary shows which Emela functions the time goes to
([`[cmd.profile]`](spec/tooling/commands.md)).

`emela compiler` is for build tools: it writes the diagnostics, the files it read
and what it wrote as one JSON object, and leaves the C compiler, the JS host and
`wasmtime` to the tool ([`[cmd.compiler]`](spec/tooling/commands.md)).

The language server reports diagnostics with quick fixes and offers hover
(types, `fails`, `uses` and `##` doc comments), inlay hints, completion,
signature help, go to definition, type definition and implementation,
references, rename, symbols, folding and selection ranges, semantic tokens,
formatting, and code actions that write inferred annotations or impl stubs.

## Errors and effects

Programs print with `dbg`, which writes to stderr. The value `main` returns is
not printed.

Side effects go through effects. The bundled `Console` effect writes lines, and
`SystemConsole` provides it on the host. Both live in `Std.Console` and are
imported. This is [`examples/hello`](examples/hello):

```emela
import Std.Console.{Console, SystemConsole}

# `greet` uses Console, so its caller has to provide one with `with`.
fn greet(name: String) {
  console <- Console
  console.print_line("Hello, #{name}!")
}

fn main() {
  with SystemConsole {
    console <- Console
    console.print_line("hi")
    List.each(["Emela", "world"], greet)
    console.print_error_line("done")
  }
}
```

```console
$ emela run
hi
Hello, Emela!
Hello, world!
done
```

Errors are values declared with `error`. A function's errors (`fails`) and
effects (`uses`) are part of its type and inferred unless written. `escape`
handles some errors and lets the rest propagate; an error that reaches `main`
exits with status 1. This is [`examples/errors`](examples/errors):

```emela
# Typed errors and effects. `fails` and `uses` are inferred unless written.

import Std.Console.{Console, SystemConsole}

error NotFound(id: Int) derive Show
error Invalid(reason: String) derive Show

type User(id: Int, name: String)

# An effect declares operations; handlers implement them.
effect Users {
  fn find(id: Int) -> User fails NotFound
}

handler SampleUsers: Users {
  fn find(id) {
    id match {
      1 -> User(id: 1, name: "alice")
      2 -> User(id: 2, name: "bob")
      _ -> fail NotFound(id:)
    }
  }
}

# Inferred: fails NotFound | Invalid, uses { Users }.
fn greeting(id: Int) {
  if id < 0 { fail Invalid(reason: "negative id") }
  users <- Users
  user = users.find(id)
  "Hello, #{user.name}!"
}

# `escape` handles NotFound; Invalid still propagates.
fn greeting_or_guest(id: Int) {
  greeting(id) escape {
    NotFound(_) -> "Hello, guest!"
  }
}

fn main() {
  with SystemConsole, SampleUsers {
    console <- Console
    console.print_line(greeting_or_guest(1))
    console.print_line(greeting_or_guest(3))
    console.print_line(greeting_or_guest(-1))
  }
}

# Tests swap the handler instead of mocking.
handler NoUsers: Users {
  fn find(id) { fail NotFound(id:) }
}

@test
fn unknown_users_get_the_guest_greeting() {
  with NoUsers {
    assert greeting_or_guest(1) == "Hello, guest!"
  }
}
```

```console
$ emela run
Hello, alice!
Hello, guest!
error: Invalid(reason: "negative id")
$ emela test
running 1 test
test unknown_users_get_the_guest_greeting ... ok

test result: ok. 1 passed; 0 failed; 0 filtered out
```

A `suspend fn` operation may pause its caller; the handler decides whether
it does. Callers write ordinary calls, so the same `countdown` runs on a real
clock in `main` and on an instant one in the test. This is
[`examples/clock`](examples/clock):

```emela
# Suspending effects. `sleep` is a `suspend fn`: calls to it look like any other
# call, and the handler decides whether the caller waits.

import Std.Console.{Console, SystemConsole}
import Std.Clock.{Clock, SystemClock}
import Std.Instant.{Instant}

fn countdown(n: Int) {
  console <- Console
  clock <- Clock
  List.each(List.range(0, n), |i| {
    clock.sleep(100)
    console.print_line("#{n - i}")
  })
  console.print_line("liftoff")
}

fn main() {
  with SystemConsole, SystemClock {
    countdown(3)
  }
}

# Returns at once, so tests do not wait and need no `Async`.
handler InstantClock: Clock {
  fn sleep(ms) { () }
  fn now() { Instant.from_unix_milliseconds(0) }
}

@test
fn countdown_does_not_wait() {
  with SystemConsole, InstantClock {
    countdown(3)
  }
}
```

```console
$ emela run
3
2
1
liftoff
```

## The standard library

The bundled std lives under `Std` and is imported: the platform effects
`Std.Console`, `Std.Clock`, `Std.Random`, `Std.Env`, `Std.FileSystem`,
`Std.Http`, `Std.Tcp`, `Std.Command` and `Std.Process` (`Args`, `Stdin`, `Stdout`, `Stderr`),
each with its host handler (`SystemConsole`, `SystemClock`, `SystemRandom`,
`SystemEnv`, `SystemFileSystem`, `SystemHttp`, `SystemTcp`, `SystemCommand`, `SystemArgs`,
`SystemStdin`, `SystemStdout`, `SystemStderr`), the layer `Std.Platform.Platform` that bundles the ones every
host has (`SystemConsole`, `SystemClock`, `SystemRandom`, `SystemHttp`), the
layer `Std.Process.Process` that adds the ones that need a process,
`Std.State`, `Std.Task`, `Std.Exit`, `Std.Cause`, `Std.Queue`, `Std.Semaphore`,
`Std.Generator`, `Std.Seq`, `Std.Stream`, `Std.Stream.Overflow`, the values
`Std.Map`, `Std.Set`, `Std.Array`, `Std.Bytes`, `Std.Dynamic`, `Std.Shape`,
`Std.Json`, `Std.Path`, `Std.Instant` and `Std.Duration`, and
`Std.Http.Request` and `Std.Http.Response`. The test handlers `TestConsole`,
`TestClock`, `TestFileSystem`, `TestHttp`, `TestHttpStream`, `TestCommand`,
`TestStdin`, `TestStdout` and `TestStderr` keep their state in `State`. The core modules (`List`, `Option`,
`String`, `Int`, `Int64`, `UInt8`, `UInt`, `UInt64`, `Float`, `Bool`) need no
import.
Every function is listed in [`spec/library/api.md`](spec/library/api.md);
`emela doc --std` writes the same as HTML.

Handlers can hold state: `init` runs when a `with` is entered and builds the
handler's value, and `release` runs when the `with` is left, however its body
ends. A `layer` names a bundle of handlers, initialized in the order their
dependencies need, and a handler listed later replaces the layer's handler for
the same effect. This is [`examples/resources`](examples/resources):

```console
$ emela run
open store v1
v1/alice
v1/bob
close store v1
```

Mutable state is the `State` effect. An item `State(initial)` of a with opens
a new state: named (`with count = State(0)`), `count` is its capability;
without a name, it provides `State[S]` to the code and handlers inside, so a
test can read what `TestConsole` recorded.

```emela
with State([]), TestConsole {
  greet("a")
  greet("b")
  lines <- State[List[String]]
  assert lines.get() == ["hello, a", "hello, b"]
}
```

Tasks run concurrently on one thread and switch only where a call may
suspend. A task starts only through the capability of a with item that bounds
its lifetime: `Tasks` for tasks whose results are awaited, and
`Task.Background` for tasks whose results are not. A failing task of a group
interrupts its siblings, and the error reaches the with; a background waits
for its tasks and passes their failures to `on_failure`. `Task.both`,
`Task.map`, `Task.all`, `Task.race` and `Task.timeout` are built on
`Tasks`, so a group is needed only for the shapes they do not cover. This
is [`examples/tasks`](examples/tasks), where `fetch(id, ms)` sleeps for `ms`
and prints `fetched <id>`:

```emela
fn main() {
  with SystemConsole, SystemClock {
    console <- Console
    # The waits overlap: the second fetch ends first.
    (a, b) = Task.both(|| fetch(1, 200), || fetch(2, 100))
    console.print_line("both: #{a}, #{b}")
    names = Task.map([3, 4, 5], |id| fetch(id, 100 * (6 - id)))
    console.print_line("map: #{names}")
    first = Task.race([|| fetch(6, 300), || fetch(7, 100)])
    console.print_line("race: #{first}")
    late = Task.timeout(100, || fetch(8, 1000))
    console.print_line("timeout: #{late}")
    # A failing task interrupts its siblings, and the error reaches the with.
    failed = with tasks = Tasks() {
      ok = tasks.start(|| fetch(9, 1000))
      bad = tasks.start(|| fetch(-1, 100))
      "#{ok.join()} #{bad.join()}"
    } escape {
      NotFound(id:) -> "not found: #{id}"
    }
    console.print_line(failed)
    # Tasks of a background are waited for, not interrupted, and their failures go to
    # `on_failure`.
    with bg = Task.Background(on_failure: |cause| console.print_line(Cause.to_string(cause))) {
      bg.start(|| {
        _ = fetch(-2, 100)
        ()
      })
      console.print_line("background started")
    }
  }
}
```

```console
$ emela run
fetched 2
fetched 1
both: user 1, user 2
fetched 5
fetched 4
fetched 3
map: ["user 3", "user 4", "user 5"]
fetched 7
race: user 7
timeout: None
fetched -1
not found: -1
background started
fetched -2
error: NotFound
```

`FileSystem` reads and writes text, and each operation fails only with the
errors it lists, so `escape` handles exactly those. `Std.Path` builds path
strings. From [`examples/notes`](examples/notes):

```emela
## Appends `text` as a line to `notes/<day>.txt` and returns the number of lines in it.
fn note(day: String, text: String) {
  fs <- FileSystem
  fs.create_directory(DIR)
  path = Path.join(DIR, "#{day}.txt")
  fs.append_text(path, "#{text}\n")
  String.split(fs.read_text(path), "\n") |> List.filter(|l| l != "") |> List.length
}

## The text of `notes/<day>.txt`, or a message if there is none.
fn show(day: String) {
  fs <- FileSystem
  fs.read_text(Path.join(DIR, "#{day}.txt")) escape {
    FileNotFound(path:) -> "no notes in #{path}"
  }
}
```

The text client effect `Http` has one operation, `send`. Requests and responses
are values. A 4xx or 5xx status is returned in the response. `TestHttp`
answers with a function, so tests need no network. From
[`examples/http`](examples/http):

```emela
fn search_request(query: String, page: Int) -> Request {
  query_string = Request.encode_query([("q", query), ("page", Int.to_string(page))])
  Request.new(Get, "#{BASE}/search?#{query_string}") |> Request.add_header("accept", "text/plain")
}

fn first_result(query: String) {
  first_line(query) escape {
    UnexpectedStatus(status:, body: _) -> "status #{status}"
    ConnectionFailed(url: _, message:) -> "unreachable: #{message}"
  }
}

@test
fn a_404_is_not_a_failure() {
  server = TestServer(respond: |_, _| Some(Response.new(404, "")), sent: [])
  with State(server), TestHttp {
    assert first_result("x") == "status 404"
    after <- State[TestServer]
    assert List.length(after.get().sent) == 1
  }
}
```

With `with Platform() { ... }`, the same code sends real requests through
`fetch`. For a deadline, wrap the call in `Task.timeout`; interrupting a task
that waits on `send` aborts the request.

## Streams and binary HTTP bodies

`Std.Stream` works with the sequences of `Std.Seq`. `buffer` bounds how many
elements a producer may request ahead of the consumer. Zero keeps the source
on demand. `paginate` fetches pages until the continuation token is absent,
even if an intermediate page is empty. `chunks` groups elements into lists.
`rechunk` groups bytes across input boundaries.

Use `buffer_with` when the incoming value determines what to do with a full
queue. Pass a function of your own or combine functions from
`Std.Stream.Overflow`. For example, skip an optional notification when the
queue is full and report a typed error if a required one cannot fit.

```emela
import Std.Seq
import Std.Stream
import Std.Stream.Overflow.{BufferOverflow, Full}

type Event(required: Bool, value: Int)

fn required(full: Full[Event]) -> Bool {
  full.incoming.required
}

fn consume(events: List[Event]) -> List[Int] fails BufferOverflow {
  policy = Overflow.choose(required, Overflow.reject, Overflow.drop_newest)
  events
    |> Seq.from_list
    |> Stream.buffer_with(capacity: 2, overflow: policy)
    |> Seq.map(|event| event.value)
    |> Seq.to_list
}
```

`Overflow.wait` holds the incoming value until a place opens. `drop_oldest`
makes room for it and `drop_newest` discards it. `reject` stops the source.
The consumer receives the retained values in order before the failure.
A strategy can fail with an error of its own or use a capability, for example
to count dropped notifications with `State`. The traversal carries its errors
and requirements. A zero capacity bypasses the strategy. With a positive
capacity, `buffer_with` can have one extra value in hand while the queue is
full. Use `buffer` to wait before reading, especially for listings and binary
transfers where losing an element would lose data. A failure stops an upload
but cannot undo bytes already sent.

The binary client effect `HttpStream` lets an upload consume a download.
This example keeps at most two additional 64 KiB parts in the buffer.
The transport and the current input and output parts take additional space.

```emela
import Std.Http.{ConnectionFailed, HttpStream, InvalidUrl}
import Std.Http.Request.{Request, Put}
import Std.Stream

fn copy(source: String, destination: String) -> Int
  fails InvalidUrl | ConnectionFailed
  uses { HttpStream } {
  Http.get_stream(source, |head| {
    if head.status != 200 {
      head.status
    } else {
      parts = Stream.rechunk(Http.chunks, size: 65536) |> Stream.buffer(capacity: 2)
      Http.send_stream(Request.new(Put, destination), parts, |reply| reply.status)
    }
  })
}
```

Leave the text body of the request empty. Read `Http.chunks` inside the
callback. A second traversal continues at the current position. Leaving the
callback cancels any unfinished transfer. Streaming requests return redirects
to the caller and do not replay the upload.

`Platform()` supplies both clients through `SystemHttp` on JS. In tests use
`State(Http.test_stream_server(respond)), TestHttpStream` for binary transfers
and `TestHttp` for text. For a portable test, provide the test handler directly.
Including `Platform()` also brings in `SystemHttp`, whose host functions have
no native or WASM bindings. [`examples/stream`](examples/stream) pages through
a listing and copies binary data with the test handler on all three targets.

## HTTP services

An HTTP service is an fn with `@entry(Http.serve)`: the host calls it once for
each request, and it is still an ordinary fn that tests call directly. From
[`examples/http-service`](examples/http-service):

```emela
@entry(Http.serve)
pub fn app(request: Request) -> Response fails NotANumber {
  with Platform() {
    console <- Console
    console.print_line("#{request.method} #{Request.path(request)}")
    route(request)
  }
}
```

`emela run` serves it on `127.0.0.1:8080` (`--addr <host>:<port>`, or `HOST`
and `PORT`). The same `main.mjs` is the `fetch` of its default export, so
Bun and Cloudflare Workers run it as it is. With
`--target wasm`, `main.wasm` is a `wasi:http/service` component and
`emela run` serves it with `wasmtime serve`. An error or a defect becomes a 500
whose cause goes only to standard error.

## Arguments, input and exit codes

`Std.Process` reads the arguments and standard input of the program, and
writes standard output and standard error without going through `Console`.
When `main` returns an `ExitCode`, the program exits with it:

```emela
# Counts the lines of standard input that contain the first argument.
import Std.Process.{Args, Process, Stderr, Stdin, Stdout}

fn count(word: String, n: Int) {
  stdin <- Stdin
  stdin.read_line() match {
    None       -> n
    Some(line) -> count(word, if String.contains(line, word) { n + 1 } else { n })
  }
}

fn main() {
  with Process() {
    args <- Args
    stderr <- Stderr
    stdout <- Stdout
    args.get(0) match {
      None -> {
        stderr.print_line("usage: count <word>")
        Process.exit_code(2)
      }
      Some(word) -> {
        stdout.print_line("#{count(word, 0)}")
        Process.exit_code(0)
      }
    }
  }
}
```

```console
$ printf 'a fox\nb\nfox c\n' | emela run -- fox
2
$ emela run; echo $?
usage: count <word>
2
```

## Traits and collections

A trait lists functions that a type provides; an `impl` provides them, and a
bound such as `[A: Describe]` asks for them. `derive` writes the impls of
`Eq`, `Ord` and `Show` from the shape of a type. `==` uses `Eq`, `<` and `>`
use `Ord`, and `#{...}` uses `Show`, so a type without them cannot be compared
or interpolated. `Std.Map` and `Std.Set` keep their keys in `Ord` order. This
is [`examples/traits`](examples/traits):

```emela
# Traits, derive and the collections in std. `==`, `<` and `#{}` go through the
# Eq, Ord and Show impls of the type.
import Std.Map.{Map}
import Std.Set.{Set}

# The derived Ord orders variants by their order of declaration.
enum Priority {
  Low
  High
} derive Eq, Ord, Show

type Task(title: String, priority: Priority)
  derive Eq

trait Describe {
  fn describe(self) -> String
}

impl Task: Describe {
  fn describe(self) { "#{self.title} (#{self.priority})" }
}

fn describe_all[A: Describe](xs: List[A]) -> List[String] {
  List.map(xs, Describe.describe)
}

fn main() {
  tasks = [
    Task(title: "write docs", priority: Low),
    Task(title: "fix build", priority: High),
    Task(title: "review", priority: High),
  ]
  dbg(describe_all(tasks)) # ["write docs (Low)", "fix build (High)", "review (High)"]

  urgent = List.filter(tasks, |t| t.priority > Low)
  dbg(List.length(urgent)) # 2

  # A Map keeps its keys in Ord order.
  by_priority = List.fold(tasks, from: Map.empty(), f: |m, t| {
    Map.update(m, t.priority, |n| Some(Option.or(n, 0) + 1))
  })
  dbg(by_priority) # Map.from_list([(Low, 1), (High, 2)])

  dbg(Set.from_list(["b", "a", "b"])) # Set.from_list(["a", "b"])
  ()
}

@test
fn tasks_compare_by_contents() {
  assert Task(title: "x", priority: Low) == Task(title: "x", priority: Low)
  assert High > Low
}
```

```console
$ emela run
["write docs (Low)", "fix build (High)", "review (High)"]
2
Map.from_list([(Low, 1), (High, 2)])
Set.from_list(["a", "b"])
```

## Known limitations

- `Std.Tcp` runs on JS only so far: on native and WASM, calling its
  operations is E5001 ([`tcp`](https://github.com/emela-lang/spec/blob/main/proposals/tcp.md) is implemented in steps).
- `Std.Command` starts programs on POSIX systems, on JS and native: on WASM,
  calling its operation is E5001, and on Windows it fails.
- `FileSystem` and HTTP services handle UTF-8 text only. The HTTP client can
  transfer binary data through `HttpStream` on JS.
- Only `Eq`, `Ord`, `Show`, `Encode`, `Decode`, `ObjectKey` and `Shaped` can be
  derived.
- The JavaScript target assumes a server host: Node.js 22 or later, or Bun
  1.4.3 or later. `EMELA_JS_HOST` chooses the one that `emela run` and `emela test`
  start (`node` by default). Browsers are not a target; `emela-playground`
  compiles in the browser, but the platform handlers are not specified there.
- The native target runs on macOS (arm64) and Linux (x86_64 with glibc) only, not
  on Windows, and lacks the constructs listed under [Commands](#commands).
- The questions still open are in [`spec/open-questions.md`](spec/open-questions.md).

## Embedded development

Microcontroller support is maintained in the separate
[emelino repository](https://github.com/aoi-netai/emelino). Use its CLI,
`Embedded.*` modules and board setup instructions for embedded projects.

Emela no longer provides the `c-embedded` target, `flash`, `--board`,
`--embedded-config`, or the bundled `Std.Embedded.*` modules. Projects using
these features need to migrate their commands, imports and configuration to
emelino. Its supported boards and configuration are documented in that
repository; the old command lines are not interchangeable.

## Crates

The version of Emela describes the `emela` binary: the language, the standard
library, the tools and the diagnostics. The Rust API of these crates is not covered
by it and can change in any release. A project that uses them depends on a release
tag (`git = "https://github.com/emela-lang/emela.git", tag = "v0.27.1"`).

| Crate                | Role                                                                                        |
| -------------------- | ------------------------------------------------------------------------------------------- |
| `emela-syntax`       | Lexer, parser, lossless syntax tree, error recovery                                         |
| `emela-fmt`          | Formatter                                                                                   |
| `emela-resolve`      | Module loading, imports, name resolution, `pub` / `opaque`, naming rules                    |
| `emela-types`        | Type inference, `fails` / `uses` inference, traits, exhaustiveness                          |
| `emela-core`         | Core IR and lowering: `derive`, tail-call loops, `layer` wiring; the bundled core and std   |
| `emela-lir`          | The IRs below Core: the Flow IR (structured ANF) and the Heap IR (closures, RC, suspension) |
| `emela-codegen-js`   | JavaScript output and the embedded JS runtime                                               |
| `emela-codegen-wasm` | WebAssembly (WASI 0.3 component) output and the embedded WASM runtime                       |
| `emela-codegen-c`    | C11 output and the embedded C runtime                                                       |
| `emela-pome`         | Pomes: source paths, versions, `Pome.toml` / `Pome.lock`, checksum database                 |
| `emela-driver`       | Pipeline, diagnostics, build configuration                                                  |
| `emela-lsp`          | Language server                                                                             |
| `emela-cli`          | The `emela` binary                                                                          |
| `emela-playground`   | The compiler for the browser (wasm-bindgen): checks, formats and compiles one file to JS    |

```
syntax → resolve → types → core ─────────────→ codegen-js ───┐
   ↓                         └─→ lir ─┬─→ codegen-wasm ─────┤
  fmt                                 └─→ codegen-c ────────┤
                                                           ↓
                                     pome → driver → lsp → cli
                                              └──→ playground
```

## Contributing

```sh
cargo build
cargo test
```

The tests of the C and WASM targets need `cc` and Wasmtime 49 or later; without
them, those tests are skipped.

The git hooks run through [hk](https://hk.jdx.dev), configured in
[`hk.pkl`](hk.pkl). With [mise](https://mise.jdx.dev), set them up once:

```sh
mise install   # hk, pkl and the released emela, from mise.toml
hk install     # registers the pre-commit and pre-push hooks
```

Before a commit, the hook checks and fixes the formatting of the staged Rust
and Emela files (`cargo fmt`, `emela fmt`) and checks `spec/` and the Unicode
tables; before a push, it runs `cargo clippy` as CI does. The tests are left to
CI. `hk check --all` runs every check by hand, and `HK=0 git commit` skips the
hooks once. `emela fmt` is the released version pinned in `mise.toml`, so it
can lag behind a change to the formatter until the next release.

The language, the standard library, the targets
and the tools are specified in [`spec/`](spec/README.md), and a change of
meaning goes through a proposal ([emela-lang/spec](https://github.com/emela-lang/spec)).
[`AGENTS.md`](AGENTS.md) is the entry point for coding agents. The release
steps are in [`docs/release.md`](docs/release.md).
