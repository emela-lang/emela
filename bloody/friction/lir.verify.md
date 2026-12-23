# Blood friction: emela/lir (verify group)

What got in the way while porting `crates/emela-lir/src/verify.rs` and the hand-built tests
`tests/verify.rs` and `tests/dump.rs`. Newest last.

## A payload bound from a `for` element is a borrow of it

```blood
let seen: Vec<Const> = []
for key in case.keys {
    match key {
        .Lit(k) => seen.push(k)        // view_escapes: `k` keeps `key`, a `for` element the loop borrows
        .Variant(_) => {}
    }
}
```

The binding is not a copy of the payload here, so moving it into a longer-lived vector is refused.
Workaround: `seen.push(k.clone())`.

## A snapshot check in a test needs the file service wired at the test

`snapshot.check(path, actual)` needs `std.sys.Fs`; the package's `test_caps: [.Fs]` alone is not
enough, the call is refused with `service_wiring`. Workaround: compute the output first, then
`provide { std.sys.Host } { snapshot.check(path, out) }` inside the test (as `emela/fmt` does).

## No imports: every IR name in a test is fully qualified

A test in `namespace emela.lir.tests.verify` does not see `emela.lir.FnBuilder` or
`emela.core.TypeId` by a shorter name (`Module` is `unbound_name`), so each hand-built function
spells out `emela.lir.FnBuilder.new(...)`, `emela.core.TypeId.INT`,
`emela.lir.tests.common.int(1)`. Leading-dot variants (`.Var(x)`, `.Return(.None)`) keep the rest
short. No workaround beyond small local helpers (`call`, `add`, `kinds`).

## A function and a namespace may share a name

Not friction, a confirmation: the root forwarder `emela.lir.verify(m)` and the namespace
`emela.lir.verify` (with `emela.lir.verify.verify`) coexist, as `emela.lir.dump` does.
