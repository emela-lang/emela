# Blood friction: driver diagnostics

## `assert` takes no message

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

## Private helpers are visible across the files of a namespace

`and_list` and `or_list` are `pub(super)` in Rust (shared by `diagnostic/types.rs` and
`diagnostic/resolve.rs`). In Blood a `priv fn` is visible to every file of the namespace, so
they are `priv` in `diagnostic/types.blood` and called from `diagnostic/resolve.blood`; the
other helpers of `types.blood` take the prefix `types_` so that they cannot collide with the
rest of `emela.driver`.
