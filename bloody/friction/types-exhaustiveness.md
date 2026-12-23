# Blood friction: emela/types (exhaustiveness, scc)

What got in the way while porting `exhaustiveness.rs` and `check/scc.rs` on Blood v0.0.19.

## An array literal in a `let` is a fixed array, not a `Vec`

```blood
priv fn missing(ty: T, arms: Vec<Arm>) -> Vec<str> { .. }

let arms = [arm(circle(w())), arm(empty())]
assert missing(T.Shape, arms) == ["Rect(_, _)"]   // type_mismatch: expected `std.Vec<Arm>`, found `[Arm; 2]`
```

The same literal passed directly as the argument is a `Vec`. Workaround: the test helpers take
`[Arm]`, which both a fixed array and a `Vec` lend.

## No `i128`

`Lit::Int(i128)` holds every integer literal of a pattern. Workaround: reuse
`emela.resolve.hir.I128` (see `friction/resolve.md`), which already has the `Show` that Rust's
`{n}` prints.

## No `Vec.split_off`

`wrap` splits a witness row into the constructor's fields and the rest with
`ws.split_off(arity)`. Workaround: move the items into two vectors in a loop.
