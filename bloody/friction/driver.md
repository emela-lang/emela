# Blood friction: driver

What got in the way while porting `crates/emela-driver` to `emela/driver` on Blood v0.0.19. Each
entry has a minimal example and the workaround used. The first section is the coordinator's; the
others come from the parts of the port, one per area.

## Pipeline and foundation

### Trait methods cannot declare `needs`

```blood
pub trait Backend<P> {
    fn emit(mut s: Self, program: P) -> Result<str, Vec<str>> needs { std.sys.Fs };
}
```

is refused (`old_syntax: trait method emit cannot declare needs; traits are strictly pure`). The
Rust `Backend<P>` trait writes and reads files and runs tools. Workaround: `Backend` is a service
over `emela.core.Module` (the only program the Rust code instantiates it with), and each backend is
a layer. `Frontend<P>` stays a trait: parsing and checking are pure.

### A trait's type parameter is not inferred from the impl at the call

```blood
pub fn check<F: Frontend<P>, P>(input: Input, mut frontend: F) -> Analyzed<P> needs { FileSystem }
let out = check(input, mut frontend)          // type_mismatch: `Analyzed<?0>` is still open
```

Workaround: annotate the binding (`let out: Analyzed<TypedProgram> = check(..)`).

### A `fails` row cannot name a `Vec`

`fn emit(..) -> BuildOutput fails { Vec<Diagnostic> }` is a syntax error. Workaround: return
`Result<BuildOutput, Vec<Diagnostic>>` as the Rust code does.

### No mutable globals

The Rust `ParseOnly` keeps the trees of the bundled core in a process-wide `Mutex<BTreeMap>`, so the
language server does not parse the core again after each edit. Blood has no mutable globals.
Workaround: none yet; every check parses the core again.

## Diagnostics

### `assert` takes no message

The Rust tests write `assert!(rendered.contains(x), "missing E3006:\n{rendered}")`. Blood's
`assert` takes only the condition. Workaround: a helper that calls
`std.r#test.fail_msg(why)` before the `assert`; the helper needs `needs { std.test.Asserts }`
(automatic only in a `test` block):

```blood
priv fn check_contains(rendered: str, needle: str, why: str) needs { std.test.Asserts } {
    if !rendered.contains(needle) {
        std.r#test.fail_msg(why)
    }
    assert rendered.contains(needle)
}
```

### Private helpers are visible across the files of a namespace

`and_list` and `or_list` are `pub(super)` in Rust (shared by `diagnostic/types.rs` and
`diagnostic/resolve.rs`). In Blood a `priv fn` is visible to every file of the namespace, so
they are `priv` in `diagnostic/types.blood` and called from `diagnostic/resolve.blood`; the
other helpers of `types.blood` take the prefix `types_` so that they cannot collide with the
rest of `emela.driver`.

## Project

What got in the way while porting `crates/emela-driver/src/project/` and its integration tests.

### A skipped test is still checked

```blood
@skip("pending: needs run")
test "t" {
    assert emela.driver.run(1) == 2   // load refused: unbound_name
}
```

A test that calls a function nobody has ported yet cannot keep its full body. Workaround: the
calls of `run` in `tests/project/library_project_tests.blood` are comments marked
`// pending: run`, with the rest of the body live.

### A parameter named like a root namespace hides it

```blood
priv fn check_compiler_version(pome: DependencyPome, emela: str) -> Option<Diagnostic> {
    .Some(Diagnostic.error("..").with_code(emela.driver.code.NEWER_COMPILER_NEEDED))
    // unknown_field: no `driver` field on this type
}
```

`emela.driver.code.X` resolves `emela` to the parameter. Workaround: the parameter is `wanted`.

### `[T]` has no `contains`

`fn f(own: [str], name: str) -> bool { own.contains(name) }` is `dot_call: no method .contains
on [str]`; `Vec<str>` has it. Workaround: the parameter is a `Vec<str>`.

### `catch` cannot bind a typed name

`f() catch { d: Diagnostic => .. }` is a syntax error. Workaround: destructure
(`Diagnostic { code, message, .. } => ..`) or bind everything (`e => ..`).

## Fmt, new, doc

What got in the way while porting `command/fmt.rs`, `command/new.rs` and `command/doc*.rs` of
`crates/emela-driver`. Each entry has a minimal example and the workaround used.

### A closure type cannot name a failure

```blood
pub fn fmt_write(paths: [str], write: (str, str) -> () fails { IoError }) -> FmtReport
// syntax_error: a closure type forwards `fails E`
```

The Rust `WriteFile` is `&mut dyn FnMut(&Path, &str) -> io::Result<()>`. A closure type can only
forward a type parameter (`fails E`), and then the caller cannot catch `IoError` in particular.
Workaround: the closure returns `Result<(), IoError>`, as the Rust closure does. The Rust
`Option<WriteFile>` became two functions (`fmt_write`, `fmt_check`), since a closure cannot sit
in an `Option` either.

### A field of a read parameter cannot be bound to a local

```blood
pub fn layer_text(program: TypedProgram, def: DefId) -> Option<str> {
    let types = program.types     // not_copyable: `.clone()` on a type parameter needs std.Clone
```

Workaround: write `program.types.…` and `program.hir.…` in full at every use.

### `??` on an element of `Vec<Option<str>>` fails in lowering

```blood
"${sig.labels[i] ?? "_"}"   // [lower] unsupported ownership: BorrowedDef
```

Workaround: a helper `hover_label(labels, i)` with `if i < labels.len() && labels[i] is .Some(l)`.
`[T]` has no `get_view` (only `Vec` does), so the helper indexes after a length check.

### The checker and the linter disagree on a clone of a loop element

```blood
if program.types.sigs.layer_params(def) is .Some(p) {
    for name in p.cap_names {
        cap_names.push(emela.types.TyParam.set(name))           // view_escapes
        cap_names.push(emela.types.TyParam.set(name.clone()))   // checks; lint needless_clone
    }
}
```

Workaround: an index loop, `TyParam.set(p.cap_names[i])`, which both accept.

### A `Box` payload needs `.view()` for its fields

`let .Fn(f) = sig.scheme.ty` binds a `Box<FnTy>`; `f.params` is `unknown_field: no params field on
std.Box`. Workaround: `f.view().params`.

### `blood pkg lock` keeps a pipe open

`blood pkg lock 2>&1 | tail -3` printed its result and then never returned (a process it starts
keeps the pipe). Workaround: redirect to a file, `blood pkg lock > lock.log 2>&1 < /dev/null`.

### `md`'s events lose two things `pulldown-cmark` keeps

- `Block.Code` is the same for an indented block and a fence without an info string. The Rust
  `emela doc` highlights indented code but not a bare fence. Workaround (`pkg/bcmark`): look at the
  block's source (`Batch.sources[i]`): a fence starts with at most three spaces and three
  backticks or tildes.
- `md` ends the last line of the input with a newline. `pulldown-cmark` does not, so a code block
  at the end of a doc comment (`##     find(1)` as the last line) has no final newline in its
  text. Workaround (`pkg/bcmark`): when the block's text maps (`Batch.source_span`) to the end of
  an input that has no final newline, drop the last newline.
- The HTML `md` writes in `.CommonMark` mode escapes `"` in text as `&quot;`, which
  `pulldown-cmark` does not, so `md.to_html_with` could not be used as it is. `pkg/bcmark` writes
  the HTML itself from the events.

## Checks

What got in the way while porting `check/attributes.rs`, `check/internal.rs`, the E3301 part of
`ide/actions/impls.rs` and their tests. Newest last.

### A `.None` arm next to a method call has no expected type

```blood
let name = match top_level {
    .Some(decl) => decl.name(t)
    .None => .None          // unsupported_type: .None has no expected type here
}
```

The first arm's type does not flow into the second. Workaround: annotate the binding
(`let name: Option<emela.syntax.SyntaxToken> = match ...`).

### Slicing a `str` into an owned `str`: `.to_owned()` is refused, `.clone()` is needed

```blood
let text: str = src[a..b].to_owned()    // dot_call: no method `.to_owned` on `str`
let text: str = src[a..b]               // view escapes: `out` holds a view of `src`
let text: str = src[a..b].clone()       // accepted
```

With `str` expected, the slice is typed `str`, so the hint's `.to_owned()` (for views) does not
apply, while the value is still a view of `src`. Workaround: `.clone()`.

### `dbg(x)` moves `x`

`dbg(found)` followed by `assert found == expected` is `use_after_move`. Workaround:
`dbg("${found}")`.

## Check tests

Found while porting the tests of `src/source.rs`, `tests/check/traits.rs` and
`tests/check/diagnostics/{exports,operators,project,unsigned,variants}.rs`. Newest last.

### `match try f() { .. }` does not parse

```blood
let end = match try text.find_from("\n", offset) {   // syntax_error: expected a newline or ';'
    .Ok(at) => at + 1
    .Err(_) => text.len()
}
```

Workaround: parenthesize the scrutinee, `match (try text.find_from("\n", offset)) { .. }`.

### `Option.is_some` refused on an `Option` of a type without `Clone`

```blood
let out: emela.driver.Analyzed<emela.driver.TypedProgram> = emela.driver.check(input, mut f)
dbg(out.program.is_some())
// not_copyable: `.clone()` on a type parameter needs `std.Clone` in its bounds (std.Option.is_some)
```

The error points into `std/option.blood` rather than the call. Workaround: `out.program is .Some(_)`.

### `break .Some(x)` out of a `for ... else` has no expected type

```blood
let helper = for h in helpers {
    if h.0 == rel { break .Some(h.1.clone()) }   // dot_call: .Some has no expected type
} else {
    Option<str>.None
}
```

Workaround: a plain loop that assigns an annotated `let helper: Option<str> = .None`.

### Triple-quoted strings are not raw

`"""` strings drop the common indentation, the first newline and the last line (the one with the
closing quotes), but still process `\` escapes and `$` interpolation. A Rust `r#"..."#` fixture is
ported by escaping `\` as `\\` and `$` as `$$`; a fixture that ends with `\n` needs one blank line
before the closing quotes, and one that ends with `\n\n` two.

### A layer that owns its state cannot be shared across a loop

`FileSystem.Memory(move files: MemoryFiles)` owns the files, so a Rust test that checks two inputs
against one `MemoryFiles` (`experimental_flags`) builds the files once per iteration (`clone_in_loop`
warns on `fs.clone()` inside the loop). A `view` constructor parameter would let both iterations
borrow one table.

## Running programs and tests

What got in the way while porting `js_host.rs`, `run.rs`, `backend/js.rs`, `backend/testing.rs`,
`backend/testing/report.rs`, `output/host_files.rs` and `pipeline::run` to `emela/driver` on Blood
v0.0.19. Each entry has a minimal example and the workaround used.

### A `const` cannot hold a struct with a `fn` field, and `blood check` does not say so

```blood
pub struct Host { pub name: str, pub version: fn(str) -> Option<Version> }
pub const WASMTIME: Host = Host { name: "wasmtime", version: wasmtime_version }
```

`blood check` accepts it; the first test that reads `WASMTIME` is refused at expansion
(`invalid_const_expression: unsupported const field type`). Workaround: the field is an enum
(`VersionFormat.Wasmtime`) with a `read` method that dispatches to `wasmtime_version`.

### No closure in a field: the Rust `ProgramCommand`'s boxed `spawn_error`

The Rust `ProgramCommand` keeps `Box<dyn Fn(&io::Error) -> Diagnostic>`. Workaround: an enum
`ProgramKind { JsHost, Wasmtime, Native }` names which diagnostic `ProgramCommand.spawn_error`
gives.

### No thread-locals: `with_program_cwd` / `with_program_timeout`

The Rust harnesses set the child's working directory and timeout in thread-locals around a whole
`run` or `test`. Workaround: the service `ProgramSettings` with the base layer
`ProgramSettings.Unset` and the wrapping layers `ProgramSettings.Cwd(dir)` and
`ProgramSettings.Timeout(ns)` (`provide { ProgramSettings.Unset, ProgramSettings.Timeout(ns) } { .. }`).

### `test` is a keyword

`pub fn test(..)` does not parse. Workaround: `pub fn r#test(..)`, called `emela.driver.r#test(..)`,
as `std.r#test` does.

### `std.sys.Command` builders are free functions

`cmd.arg("-e")` is refused (`no method .arg on std.sys.Command`): `std.sys.arg(mut cmd, a)` is a
free function. Workaround: `std.sys.argv_command([program, a, b])`, and `std.sys.in_dir(mut cmd, d)`
/ `std.sys.timeout(mut cmd, ns)`.

### `std.sys.Output` keeps stdout as `str`

`Process.run_status` returns `stdout: str`, which cannot promise the child's bytes, and has no
way to set stdin. Workaround: `std.sys.spawn_io` with `SpawnOptions { stdin: .Null | .Inherit, .. }`
and `IoChild.read_stdout_some` / `read_stderr_some` into `std.bytes.Bytes`; `cmd.timeout_ns` with
`read_stdout_within` / `wait_within` for the program timeout, and `IoChild.abort` to kill the child.

### No `chmod`

A test writes a fake JS host script and makes it executable. `std.sys.Fs` has no
`set_permissions`. Workaround: `std.sys.Fs.open_mode_os(OsPath.from_str(p), .Truncate, 493)` then
`write_all` (`.WriteOnly` does not create the file).

### `std.text.lines` drops a final `\r`

`std.text.lines("a\r\nb\r")` is `["a", "b"]`; Rust's `str::lines` gives `["a", "b\r"]`.
Workaround: a local `report_lines` where the exact text matters (the pretty reporter's defect).

### Smaller ones

- `trimmed[0..i].to_owned()` on a slice of an owned `str` is refused (`no method .to_owned on
  str`); `.clone()` works.
- `v.append_copy(xs)` with `v: Vec<u8>` and `xs: [u8]` is a `type_mismatch`; a `for` loop of
  `push` works.
- `for c in s.chars()` does not yield `u32`: pushing `c` into a `Vec<u32>` is a `type_mismatch`.
  Workaround: compare scalars as their UTF-8 substrings, and `std.text.char_count` for widths.

## Doctor

What got in the way while porting `crates/emela-driver/src/command/doctor.rs`. Newest last.

### `std.sys.Fs.stat` does not follow symbolic links

`std.sys.Fs.stat(path)` is `lstat`: a link answers `kind = FileKind.Symlink`. Rust's
`Path::metadata` follows links, so `doctor` first missed every executable on PATH that is a link
(mise shims, Nix profiles).

```blood
let st = std.sys.Fs.stat("/etc/profiles/per-user/me/bin/git")?   // kind: Symlink
```

Workaround: `std.sys.Fs.stat_follow_os(std.path.OsPath.from_str(path))`. The name `stat` reads as
POSIX `stat(2)`; the docs say otherwise, but only there.

### No type aliases

`pub type DoctorProbed = Result<Option<DoctorFound>, std.sys.IoError>` is refused
(`unsupported_type: needs a rule after where`). Workaround: spell the type out at each use.

### No `chmod`

`std.sys.Fs` has no way to set permission bits (Rust's `fs::set_permissions`). The tests that fake
executables write the script and run `/bin/chmod <mode> <path>` through `std.sys.Process`.

### `try` result discarded on purpose

`let _ = try std.sys.Fs.remove_tree(dir)` (Rust's `let _ = fs::remove_dir_all(..)`) is
`silent_try_discard`, and `catch { std.sys.IoError { .. } => {} }` is `empty_catch_swallow`.
Workaround: `let _removed: bool = (try std.sys.Fs.remove_tree(dir)).is_ok()`.

### `pkg/binsta` dedented inline snapshots differently from insta (fixed)

insta computes the shared indentation of an inline literal from its lines after `trim_end`, so the
closing line `    ")` does not count. `binsta.dedent` counted it, which only shows when the
closing quote is indented less than the text. Fixed in `pkg/binsta` with a test.

## Runtime tests: run

What got in the way while porting `tests/runtime/run.rs`, `run/effects.rs`, `run/stdlib.rs` and
`suspend/mod.rs` to `emela/driver/tests/runtime/` on Blood v0.0.19.

### `assert` in a helper skips `defer`, so a linear `TempDir` is "not consumed"

```blood
priv fn run_with(..) -> Ran needs { std.sys.Fs, std.sys.Env } fails { std.sys.IoError } {
    let tmp = std.r#test.TempDir.with_prefix("x")?
    defer std.r#test.TempDir.close_quiet(move tmp)
    let result = ..
    assert reported.is_some()   // linear_not_consumed: `tmp` must be consumed before scope exit
    result
}
```

A failed `assert` traps, and a trap skips `defer`, so the checker counts it as an exit that leaks
`tmp`. Workaround: `if !ok { std.r#test.fail_msg("..") }` with `needs { std.r#test.Asserts }`,
which is a call rather than a trap.

### `assert` in a helper shows no operands

An `assert a == b` inside a non-test helper (a shared `assert_output`) traps with
`assertion_failed` and a backtrace, without the values the test-level `assert` prints.
Workaround: compare by hand and pass both sides to `std.r#test.fail_msg`.

### `[u8]` has no `.contains(u8)`

`out.view_of().contains('\n')` on a `std.bytes.Bytes` is `dot_call: no method .contains on [u8]`.
Workaround: `(out.to_str() ?? "").contains("\n")`.

### Raw strings and multi-line literals carry Emela sources well

Not friction, but worth knowing: `r##"..."##` works for Emela sources that contain `"#{`, and an
ordinary `"..."` may span lines (with `$$` for a literal `$`), so the Rust `format!` templates
port as interpolated multi-line strings.

## Runtime tests: test runner

What got in the way while porting `crates/emela-driver/tests/runtime/test_runner.rs`,
`runtime/trait_calls.rs` and `runtime/suspend/mod.rs` on Blood v0.0.19. Each entry has a minimal
example and the workaround used.

### `x?` on an `Option` in a test body is refused

```blood
test "t" {
    let report = tested.report?   // type_mismatch: `x?` returns the empty or error variant early,
                                  // so the function must return the same enum
}
```

A test returns `()`, so `?` cannot unwrap an `Option` there (the Rust `report.unwrap()`).
Workaround: a helper that fails the test and returns an empty value
(`expect_report(move report)`), or `let .Some(p) = checked.program else { fail_msg(..); return }`.

### A `str` parameter cannot go into a tuple of a `Vec` literal without `clone`

```blood
priv fn run_on(name: str, main: str) -> .. {
    let fs = emela.driver.MemoryFiles.new([("app/Pome.toml", ""), ("app/src/main.emel", main)])
    // moved_read_param: cannot move out of read parameter `main`
}
```

String literals in the same literal are fine; a borrowed parameter is not. Workaround:
`main.clone()`.

### A Rust backend argument becomes a layer, so a test's own backend is a `provide`

The Rust tests pass `&mut HandWrittenTests { names, js }` beside the frontend. With
[[emela.driver.TestBackend]] a service, the hand-written backend is a `priv layer
HandWrittenTests(move names: Vec<str>, move js: str)` provided around the call
(`provide { std.sys.Host, HandWrittenTests([..], "..") } { .. }`). It reads well; the cost is
that the frontend for `()` (`ParseOnly`) needs an adapter returning an empty `TestModule`, since
the service is typed by the program.

## Runtime tests: tasks, stdlib, targets

What got in the way while porting `tests/runtime/task.rs`, `tests/stdlib/{file_system,tcp}.rs` and
`tests/targets/{backends,http_service,suspend_parity}.rs` of `emela-driver` to Blood v0.0.19.
Each entry has a minimal example and the workaround used.

### No detached threads for test servers

The Rust `tcp.rs` starts its plain TCP servers on threads that are never joined
(`thread::spawn(move || for stream in listener.incoming() { .. })`). In Blood a `scope` joins every
`fork`, and a connection handler blocked in `std.sys.Net.recv` cannot be stopped from outside, so
a server that outlives the test body would hang the test. Workaround: the servers are a node
script (`TCP_SERVERS` in `tests/stdlib/tcp_tests.blood`) started as a child with a piped stdin,
like the Rust test's own TLS server; the child is stopped by closing its stdin.

### `std.sys.Command` cannot remove one variable from the inherited environment

The Rust tests call `env_remove("HOST").env_remove("PORT")` and `env("PORT", "0")` on a
`Command`. `std.sys.Command.env` is `Option<Vec<str>>`: `.None` inherits everything and
`.Some(entries)` replaces all of it. Workaround: run the program through `env -u HOST -u PORT
PORT=0 node serve.mjs ..`.

### `try` wraps exactly one failure

```blood
let sent: Result<Vec<str>, std.sys.IoError> = try { [server.send(a)?, server.send(b)?] }
```

is refused when `send` fails `{ std.sys.IoError, std.Malformed }`. With a linear child process in
scope, the natural Rust shape (collect, then drop the server, then unwrap) needs a single error
type. Workaround: `defer Server.stop(move server)` right after starting it, then `?` freely; the
child is stopped on every exit path.

### A load error in one file refuses every test of the run

`blood test a_tests.blood b_tests.blood` with an unbound name in `b_tests.blood` refuses the whole
request (`refused request: [load] rejected unbound_name`), so nothing in `a_tests.blood` runs
either. Workaround: `blood check <files>` first (about 40 s here), then `blood test`.

### Smaller ones

- `std.text.ascii_lowercase(s)` does not exist; the string function is `std.text.ascii_lower_str`
  (`std.text.ascii_lower` takes a `u8`).
- `"$a" + r##"..."##` does not parse (no `+` on `str`); bind the raw string to a local and
  interpolate both.

## Oracle comparisons

### A package that declares `ffi` needs `allow_ffi: true` on every `Dep` that names it

`emela.codegen_js` declares `ffi: Ffi { symbols: [...] }` for `std.test.TrapChild` in its own
tests. A package depending on it with a plain `Dep { name: "emela.codegen_js" }` (in `deps` or
`test_deps`) makes `blood load .` refuse the dependency's test, not the dependent:

```
[check] rejected service_wiring: cannot provide `std.test.TrapChild`: package does not declare
capability `.Ffi` (emela.codegen_js.tests.run....) at emela/codegen_js/tests/run_tests.blood:1178:5
```

The hint talks about the dependency's own manifest, which already has the declaration. Workaround:
`Dep { name: "emela.codegen_js", allow_ffi: true }` in `emela/driver/package.blood` (the form
`pkg/ui/app` uses).

## IDE: code actions

What got in the way while porting `ide/actions.rs`, `ide/actions/*.rs` and
`tests/ide/actions.rs`. Newest last.

### Methods of a `priv` struct are not reachable from another file of the namespace

```blood
// actions.blood
priv struct ActionsNames { module: emela.resolve.ModuleId }
priv fn ActionsNames.new(module: emela.resolve.ModuleId) -> ActionsNames { .. }
priv fn ActionsNames.writable(n: ActionsNames, def: DefId) -> bool { .. }

// actions/quickfix.blood, same namespace
let names = ActionsNames.new(module)   // trait_impl: no trait impl providing `new`
names.writable(def)                    // dot_call: no method `.writable`
```

A `priv fn` is visible to every file of the namespace, but a `priv` method is not. Making the
methods `pub` lets the static form `ActionsNames.writable(names, def)` through, while the dot
call `names.writable(def)` is still `dot_call: no method` from the other file (it works in the
file that defines them). Workaround: the Rust `Names` methods are `priv` free functions
`actions_names_new`, `actions_names_writable`, ... that take the struct as their first argument.

## IDE: completion

What got in the way while porting `ide/complete.rs`.

### Pushing the elements of a returned `Vec` is reported as a call that keeps an argument

```blood
for m in complete_modules(program, analysis, imports, false) {
    items.push(m)   // convention_mismatch: takes argument 2 by `move`, but this argument is `view`
}
```

The loop binds views of the temporary `Vec`, so `push` cannot take them; the message names an
argument of `complete_modules` rather than `push`. Workaround: `items.append_move(complete_modules(..))`.

### `ArenaMap.get` in a `match` arm that returns is a move out of the read parameter

```blood
match program.hir.expr(expr).kind {
    .Path(.Local(local)) => program.types.locals.get(local)   // moved_read_param: `program`
    ...
}
```

The same call as a statement elsewhere is accepted. Workaround: `if program.types.locals.get_view(local)
is .Some(t) { return .Some(t.to_owned()) }`.

### No closure in an `Option`

The Rust `modules(imports, keep: Option<&dyn Fn(ModuleId) -> bool>)` became a `types_only: bool`
(its only caller passes `has_types`), and the closures passed to `in_scope` became the enum
`CompleteWant` with an `accepts` method.

### `wrapping_sub` indices

The Rust `Tokens` looks up `self.kind(i.wrapping_sub(1))` so that an index below zero is out of
range. Workaround: the token indices are `i64`, and `kind(i)` answers `.None` below zero.

## IDE: queries

What got in the way while porting `ide/{documentation,hover,signature,nav,hints,tokens,structure,links}.rs`,
the IDE methods of `Frontend` and `tests/ide/{navigation,ide_docs}.rs`.

### A static method of a generic trait cannot be called through the type parameter

```blood
pub trait Front<P> {
    fn hover(program: P, at: u32) -> Option<str> { .None }
}
pub fn ask<F: Front<P>, P>(p: P) -> Option<str> {
    F.hover(p, 1)   // not_built_yet: type arguments written on a value path are not built yet
}
```

The Rust `Frontend` queries are static (`F::hover(&program, ..)`), and the language server calls
them through its type parameter. Workaround: the methods take the frontend (`fn hover(s: Self,
program: P, ..)`, called as `frontend.hover(program, ..)`). Default bodies in the trait work, so
only `Typecheck` overrides them.

### `region` is a keyword

`let region = ...` is a syntax error (`region` is a keyword; use `r#region`). Workaround: another
name (`folds`).

## A new dependency on a package with `ffi` needs `allow_ffi` on every path to it

Adding `Dep { name: "emela.lir" }` to `emela.driver` and `emela.codegen_c` (for the C backend)
made `blood check emela/lir` fail on its own tests: `cannot provide std.test.TrapChild: package
does not declare capability .Ffi`, although `emela/lir/package.blood` declares its `ffi`
symbols. Every package that depends on `emela.lir`, directly or through another (`emela.cli`
through `emela.driver`), has to say `allow_ffi: true`, as `emela.codegen_js` already needed.
Workaround: `Dep { name: "emela.lir", allow_ffi: true }` in `emela.codegen_c`, `emela.driver` and
`emela.cli`.

## Wasm backend

What got in the way while porting `backend/wasm.rs`, `tests/targets/wasm{,_examples}.rs`,
`tests/wasm_{corpus,parity}.rs` and the WASM halves of `tests/opt/*`.

### `blood test` accepts what `blood check` refuses: returning a borrowed `for` element

```blood
priv fn skip_of(name: str) -> Option<Skipped> {
    for skip in all_skips() {
        if skip.names.contains(name) {
            return .Some(skip)   // refused by check: `skip` is a `for` element the loop borrows
        }
    }
    .None
}
```

`blood test` on the file ran and passed the tests that call it; only `blood check` / `blood lint`
refused the definition. Workaround: `return .Some(skip.clone())`. Run `blood check` on a test
file before committing it, not only `blood test`.

### Output files are written with mode 0600

`write_files` writes with `std.sys.Fs.write`, which leaves `main.wasm` (and `main.mjs`, `main.c`,
...) as `rw-------`; the oracle's `fs::write` gives `rw-r--r--` under umask 022. The contents
match, the mode bits do not (the CLI comparison script compares contents only). No workaround
yet: `std.sys` has no way to create a file honouring the umask.
