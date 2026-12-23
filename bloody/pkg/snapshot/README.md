# snapshot

Snapshot assertions for Blood tests that read [insta](https://insta.rs)'s `.snap` files and compare
with insta's normalization, so a Blood port of a Rust project can check itself against the Rust
project's snapshots.

```blood
test "renders the report" {
    provide { std.sys.Host } {
        snapshot.check("tests/snapshots/report__basic.snap", render())
        snapshot.check_inline(render_short(), "
            total: 3
            failed: 0
        ")
    }
}
```

- `check(path, actual)` compares `actual` with the value stored in the file at `path`. On a
  mismatch it writes the actual output to `target/snapshots/<file>.actual` and fails with the first
  differing line. It never writes the `.snap` file.
- `check_inline(actual, literal)` compares with an inline literal, normalized as insta normalizes `@"..."`.
- `parse_file`, `normalize`, `normalize_inline_literal`, `dedent` and `first_mismatch` are the pieces
  these are made of.
