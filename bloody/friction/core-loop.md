# Blood friction: emela/core, group `loop` (`opt/loop`, `opt/loop/invariant`, `opt/ceval`)

What got in the way on Blood v0.0.19. Newest last.

## `test` and `recur` are keywords; `loop` is fine as a namespace segment

```blood
let .Some(test) = find_test(body, bound) else { .. }       // syntax_error: `test` is a keyword
priv fn recur(move args: Vec<Expr>) -> Expr { .Recur(args) } // syntax_error: `recur` is a keyword
```

The Rust local `test` (unswitch) and test helper `recur` (invariant tests) were renamed `fused`
and `recur_`. `namespace emela.core.opt.loop` is accepted although `loop` is a keyword, so the
Rust module name is kept.

## `Set.insert` returns `bool`, which a `()` arm block refuses

```blood
.Bind(local) => {
    bound.insert(local)   // type_mismatch: expected `()`, found `bool`
}
```

Workaround: `let _ = bound.insert(local)`. Only the arm in a function whose last expression is the
`match` is refused; the same call in a `for` body passes, so the rule is easy to miss.

## No `wrapping_div`, `wrapping_rem`, `wrapping_neg` or `wrapping_shl` on `i32`/`i64`

`std.i32` has `wrapping_add`/`sub`/`mul` only. The interpreter writes `MIN / -1 = MIN` as
`if b == -1 { std.i32.wrapping_sub(0, a) } else { a / b }`, `MIN % -1 = 0` likewise, negation as
`wrapping_sub(0, a)`, and relies on a plain `x << n` (checked only for `n < 32`) for
`wrapping_shl`.

## No thread with a chosen stack size; deep recursion crashes at a few thousand frames

The Rust pass runs on a thread with a 1 GiB stack so that its recursive interpreter can nest
100,000 evaluations. A Blood test thread overflows (`signal 4`) between 50,000 and 200,000
frames of a trivial recursive function, and the recursive interpreter (about five frames per
nested evaluation, at `--dev` and `--release` alike) overflowed between 2,500 and 3,000 nested
evaluations, even after splitting `eval_inner` into one small function per construct.
Workaround: the interpreter is a machine with explicit stacks (`K` continuations and a value
stack in vectors), which keeps Rust's `MAX_DEPTH` of 100,000 and its evaluation order.

## No addresses of tree nodes, no `Rc`

The Rust interpreter's closures point at their lambda with `*const Expr`, a cache of free
variables is keyed by `*const Expr`, and the memo keys data by `Rc::ptr_eq`. Workaround: function
bodies and evaluated expressions are compiled into a node arena with lambdas in a table (an index
is the address), and compound values live in a heap `Vec<Obj>` (an index is the identity). The
heap needs explicit truncation and compaction where Rust frees by reference count.

## `Vec.insert` fails `NotFound`

`table.insert(0, x)` (Rust's `Vec::insert`) must be handled. The `Provide` evaluation builds the
table in its final order instead.

## A `view` returned from a match on a tuple escapes

```blood
match (v, t) {                      // t: an owned `Type`
    (.Ctor(c, fs), .Enum(id, args)) => .Some(.Ctor { ctor: c, ty_args: args, args: es })
}
```

`args` borrows the temporary tuple, and the checker reports `view_escapes` on an unrelated local
(`es`) with four "borrowed here" sites. Workaround: `ty_args: args.clone()`.
