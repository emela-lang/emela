# Blood friction: emela/core, the fusion laws (opt/fusion)

What got in the way while porting `crates/emela-core/src/opt/fusion` to Blood v0.0.19.

## A closure in an `if` block, then a call through a function pointer: `UseUninit`

```blood
pub fn go(mut c: Ctx, b: Big, budget: u32) -> u32 {
    let n: u32 = 0
    if budget > 0 {
        let k: u32 = 0
        each(mut c) { c2 => k += count(mut c2, b) }    // captures the read parameter `b`
        n += k
    }
    for entry in table() {                              // Vec<Option<fn(mut Ctx, Big) -> u32>>
        let .Some(f) = entry else { continue }
        n += f(mut c, b)    // [lower] unsupported ownership: BIR ownership rule UseUninit
    }
    n
}
```

`run_with_budget` has this shape (the forwarding step's `each_body` closure, then the registry's
law bodies). In the real file the error pointed at `law.body()`, not at the call. Workaround: the
closure moved to its own function (`forward_all`), which takes the parameter and returns the count.

## The same `*_child` helper for every recursive rewrite

Every Rust `crate::tail::for_each_child_mut(e, &mut |c| rewrite(m, c, ..))` needs a one-line
`priv fn rewrite_child` (`bad_callback`), so each of the eleven recursive walks in the fusion
modules has a twin.

## No views in a struct or a `Vec`

`CoreCall` (list.rs) borrows the parts of a call (`&'a [Expr]`), and `forward::first_hole`
collects `Vec<&Expr>` to scan an argument sequence. Workaround: `CoreCall` owns clones of the
parts; the sequence is scanned element by element with a small `Scan` enum (`Done(bool)` / `Next`).

## Dump text in a block string needs every `$` doubled

The expected dumps of the tests contain builtins such as `@$Array.get_or`; in a `"""` block string
`$Array` interpolates. Workaround: the generator of the expected text doubles each `$`.
