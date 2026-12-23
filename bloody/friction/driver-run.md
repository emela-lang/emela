# Blood friction: driver (running programs and tests)

What got in the way while porting `js_host.rs`, `run.rs`, `backend/js.rs`, `backend/testing.rs`,
`backend/testing/report.rs`, `output/host_files.rs` and `pipeline::run` to `emela/driver` on Blood
v0.0.19. Each entry has a minimal example and the workaround used.

## A `const` cannot hold a struct with a `fn` field, and `blood check` does not say so

```blood
pub struct Host { pub name: str, pub version: fn(str) -> Option<Version> }
pub const WASMTIME: Host = Host { name: "wasmtime", version: wasmtime_version }
```

`blood check` accepts it; the first test that reads `WASMTIME` is refused at expansion
(`invalid_const_expression: unsupported const field type`). Workaround: the field is an enum
(`VersionFormat.Wasmtime`) with a `read` method that dispatches to `wasmtime_version`.

## No closure in a field: the Rust `ProgramCommand`'s boxed `spawn_error`

The Rust `ProgramCommand` keeps `Box<dyn Fn(&io::Error) -> Diagnostic>`. Workaround: an enum
`ProgramKind { JsHost, Wasmtime, Native }` names which diagnostic `ProgramCommand.spawn_error`
gives.

## No thread-locals: `with_program_cwd` / `with_program_timeout`

The Rust harnesses set the child's working directory and timeout in thread-locals around a whole
`run` or `test`. Workaround: the service `ProgramSettings` with the base layer
`ProgramSettings.Unset` and the wrapping layers `ProgramSettings.Cwd(dir)` and
`ProgramSettings.Timeout(ns)` (`provide { ProgramSettings.Unset, ProgramSettings.Timeout(ns) } { .. }`).

## `test` is a keyword

`pub fn test(..)` does not parse. Workaround: `pub fn r#test(..)`, called `emela.driver.r#test(..)`,
as `std.r#test` does.

## `std.sys.Command` builders are free functions

`cmd.arg("-e")` is refused (`no method .arg on std.sys.Command`): `std.sys.arg(mut cmd, a)` is a
free function. Workaround: `std.sys.argv_command([program, a, b])`, and `std.sys.in_dir(mut cmd, d)`
/ `std.sys.timeout(mut cmd, ns)`.

## `std.sys.Output` keeps stdout as `str`

`Process.run_status` returns `stdout: str`, which cannot promise the child's bytes, and has no
way to set stdin. Workaround: `std.sys.spawn_io` with `SpawnOptions { stdin: .Null | .Inherit, .. }`
and `IoChild.read_stdout_some` / `read_stderr_some` into `std.bytes.Bytes`; `cmd.timeout_ns` with
`read_stdout_within` / `wait_within` for the program timeout, and `IoChild.abort` to kill the child.

## No `chmod`

A test writes a fake JS host script and makes it executable. `std.sys.Fs` has no
`set_permissions`. Workaround: `std.sys.Fs.open_mode_os(OsPath.from_str(p), .Truncate, 493)` then
`write_all` (`.WriteOnly` does not create the file).

## `std.text.lines` drops a final `\r`

`std.text.lines("a\r\nb\r")` is `["a", "b"]`; Rust's `str::lines` gives `["a", "b\r"]`.
Workaround: a local `report_lines` where the exact text matters (the pretty reporter's defect).

## Smaller ones

- `trimmed[0..i].to_owned()` on a slice of an owned `str` is refused (`no method .to_owned on
  str`); `.clone()` works.
- `v.append_copy(xs)` with `v: Vec<u8>` and `xs: [u8]` is a `type_mismatch`; a `for` loop of
  `push` works.
- `for c in s.chars()` does not yield `u32`: pushing `c` into a `Vec<u32>` is a `type_mismatch`.
  Workaround: compare scalars as their UTF-8 substrings, and `std.text.char_count` for widths.
