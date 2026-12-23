# Blood friction: emela/core, reduce1 (ζ, β, η, constant folding, algebra)

What got in the way while porting `opt/reduce/{zeta,beta,eta,fold,algebra}.rs` to Blood v0.0.19.
Newest last.

## No `wrapping_div`, `wrapping_rem` or `wrapping_neg` on the signed integers

`std.i32` and `std.i64` have `wrapping_add`, `wrapping_sub` and `wrapping_mul`, but not the other
three that constant folding needs. `MIN / -1` and `MIN % -1` trap even under `@overflow(wrap)`.

```blood
let q = std.i32.MIN / -1   // traps: integer_overflow
```

Workaround (`opt/reduce/fold.blood`): `wrapping_div_i32(a, b)` returns `a` when `a == MIN && b ==
-1`, `wrapping_rem_i32(a, b)` returns `0` when `b == -1`, and negation is
`std.i32.wrapping_sub(0, a)`. Checked against Rust's results for the edge cases (signs of `/` and
`%`, `MIN` by `-1`, overflowing products).

## Every recursive walk needs a one-line helper

Each pass recurses through `Expr.for_each_child` / `for_each_child_mut` with a closure that calls
the walking function, which Blood refuses at link time (`bad_callback`). Every walk here (11 of
them across the five files) has a `*_child` twin that only forwards to it. The workaround is the
one in `tail.blood`.

## `Vec.pop` fails instead of answering an `Option`, and `Option` has no `take`

β pairs the parameters and arguments from the end. `while (try args.pop()).ok() is .Some(arg)`
works; taking the one expansion out of an `Option<Expr>` is
`std.mem.replace(mut expansion, .None)` matched by `move`.
