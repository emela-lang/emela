# Blood friction: driver (doctor)

What got in the way while porting `crates/emela-driver/src/command/doctor.rs`. Newest last.

## `std.sys.Fs.stat` does not follow symbolic links

`std.sys.Fs.stat(path)` is `lstat`: a link answers `kind = FileKind.Symlink`. Rust's
`Path::metadata` follows links, so `doctor` first missed every executable on PATH that is a link
(mise shims, Nix profiles).

```blood
let st = std.sys.Fs.stat("/etc/profiles/per-user/me/bin/git")?   // kind: Symlink
```

Workaround: `std.sys.Fs.stat_follow_os(std.path.OsPath.from_str(path))`. The name `stat` reads as
POSIX `stat(2)`; the docs say otherwise, but only there.

## No type aliases

`pub type DoctorProbed = Result<Option<DoctorFound>, std.sys.IoError>` is refused
(`unsupported_type: needs a rule after where`). Workaround: spell the type out at each use.

## No `chmod`

`std.sys.Fs` has no way to set permission bits (Rust's `fs::set_permissions`). The tests that fake
executables write the script and run `/bin/chmod <mode> <path>` through `std.sys.Process`.

## `try` result discarded on purpose

`let _ = try std.sys.Fs.remove_tree(dir)` (Rust's `let _ = fs::remove_dir_all(..)`) is
`silent_try_discard`, and `catch { std.sys.IoError { .. } => {} }` is `empty_catch_swallow`.
Workaround: `let _removed: bool = (try std.sys.Fs.remove_tree(dir)).is_ok()`.

## `pkg/snapshot` dedented inline snapshots differently from insta (fixed)

insta computes the shared indentation of an inline literal from its lines after `trim_end`, so the
closing line `    ")` does not count. `snapshot.dedent` counted it, which only shows when the
closing quote is indented less than the text. Fixed in `pkg/snapshot` with a test.
