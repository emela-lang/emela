# Blood friction: emela/codegen_c

What got in the way while porting `crates/emela-codegen-c` to Blood v0.0.19. Each entry has a
minimal example and the workaround used. Newest last.

## No global state for the test helpers' caches

`tests/common/mod.rs` keeps the C compiler, its version, the sanitizer flags and the compiled
runtime objects in `OnceLock`s, so that each helper call can ask for them. Blood has no global
mutable state. Workaround: a `Toolchain` value made once per test (`common.require()`) and passed
`mut` to the helpers; the files shared between test processes stay in the same on-disk cache.

## `conditional_assert` and a missing C compiler

```blood
test "t" {
    let .Some(tc) = toolchain() else { return }   // the Rust tests skip without cc
    assert run(mut tc, ..).code == 0
}
```

The lint refuses a test whose every check sits behind the early return. Workaround: `require()`
fails the test when cc cannot start, as a missing node fails the JS tests. The Linux-only
`an_allocation_failure_ends_the_program` (`#[cfg(target_os = "linux")]`) runs everywhere and
checks on other systems only that the program ends by itself.

## A function value cannot be bound to a local

`let c = emela.codegen_c.writer.call` (the Rust closure `named`) is refused. Workaround: the full
name at every call.
