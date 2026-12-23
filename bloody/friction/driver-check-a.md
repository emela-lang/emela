# Blood friction: driver (checks and check tests)

What got in the way while porting `check/attributes.rs`, `check/internal.rs`, the E3301 part of
`ide/actions/impls.rs` and their tests. Newest last.

## A `.None` arm next to a method call has no expected type

```blood
let name = match top_level {
    .Some(decl) => decl.name(t)
    .None => .None          // unsupported_type: .None has no expected type here
}
```

The first arm's type does not flow into the second. Workaround: annotate the binding
(`let name: Option<emela.syntax.SyntaxToken> = match ...`).

## Slicing a `str` into an owned `str`: `.to_owned()` is refused, `.clone()` is needed

```blood
let text: str = src[a..b].to_owned()    // dot_call: no method `.to_owned` on `str`
let text: str = src[a..b]               // view escapes: `out` holds a view of `src`
let text: str = src[a..b].clone()       // accepted
```

With `str` expected, the slice is typed `str`, so the hint's `.to_owned()` (for views) does not
apply, while the value is still a view of `src`. Workaround: `.clone()`.

## `dbg(x)` moves `x`

`dbg(found)` followed by `assert found == expected` is `use_after_move`. Workaround:
`dbg("${found}")`.
