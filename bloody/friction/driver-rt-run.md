# Blood friction: driver (runtime/run integration tests)

What got in the way while porting `tests/runtime/run.rs`, `run/effects.rs`, `run/stdlib.rs` and
`suspend/mod.rs` to `emela/driver/tests/runtime/` on Blood v0.0.19.

## `assert` in a helper skips `defer`, so a linear `TempDir` is "not consumed"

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

## `assert` in a helper shows no operands

An `assert a == b` inside a non-test helper (a shared `assert_output`) traps with
`assertion_failed` and a backtrace, without the values the test-level `assert` prints.
Workaround: compare by hand and pass both sides to `std.r#test.fail_msg`.

## `[u8]` has no `.contains(u8)`

`out.view_of().contains('\n')` on a `std.bytes.Bytes` is `dot_call: no method .contains on [u8]`.
Workaround: `(out.to_str() ?? "").contains("\n")`.

## Raw strings and multi-line literals carry Emela sources well

Not friction, but worth knowing: `r##"..."##` works for Emela sources that contain `"#{`, and an
ordinary `"..."` may span lines (with `$$` for a literal `$`), so the Rust `format!` templates
port as interpolated multi-line strings.
