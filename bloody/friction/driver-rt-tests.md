# Blood friction: driver (tests of `emela test` and trait calls)

What got in the way while porting `crates/emela-driver/tests/runtime/test_runner.rs`,
`runtime/trait_calls.rs` and `runtime/suspend/mod.rs` on Blood v0.0.19. Each entry has a minimal
example and the workaround used.

## `x?` on an `Option` in a test body is refused

```blood
test "t" {
    let report = tested.report?   // type_mismatch: `x?` returns the empty or error variant early,
                                  // so the function must return the same enum
}
```

A test returns `()`, so `?` cannot unwrap an `Option` there (the Rust `report.unwrap()`).
Workaround: a helper that fails the test and returns an empty value
(`expect_report(move report)`), or `let .Some(p) = checked.program else { fail_msg(..); return }`.

## A `str` parameter cannot go into a tuple of a `Vec` literal without `clone`

```blood
priv fn run_on(name: str, main: str) -> .. {
    let fs = emela.driver.MemoryFiles.new([("app/Pome.toml", ""), ("app/src/main.emel", main)])
    // moved_read_param: cannot move out of read parameter `main`
}
```

String literals in the same literal are fine; a borrowed parameter is not. Workaround:
`main.clone()`.

## A Rust backend argument becomes a layer, so a test's own backend is a `provide`

The Rust tests pass `&mut HandWrittenTests { names, js }` beside the frontend. With
[[emela.driver.TestBackend]] a service, the hand-written backend is a `priv layer
HandWrittenTests(move names: Vec<str>, move js: str)` provided around the call
(`provide { std.sys.Host, HandWrittenTests([..], "..") } { .. }`). It reads well; the cost is
that the frontend for `()` (`ParseOnly`) needs an adapter returning an empty `TestModule`, since
the service is typed by the program.
