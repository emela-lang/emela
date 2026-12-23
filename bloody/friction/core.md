# Blood friction: emela/core

What got in the way while porting `crates/emela-core` to Blood v0.0.19. Newest last. The groups
that ported `opt/` in parallel kept their notes in `core-opt-*.md`, merged below at the end.

## No lookup in enclosing namespaces

Code in `namespace emela.core.opt.reduce.beta` cannot name `emela.core.Expr` as `Expr`
(`unbound_name: Expr is not bound; did you mean emela.core.Expr`). Every IR type in every pass is
written in full (`emela.core.Expr`, `emela.core.TypeId.INT`, `emela.core.build.int(1)`).
Workaround: none; leading-dot variants (`.Let { .. }`, `.Some(x)`) shorten patterns and
constructors where the type is known.

## A closure cannot call the function that passed it

```blood
pub fn size(e: Expr) -> u32 {
    let n: u32 = 1
    e.for_each_child { c => n += size(c) }   // unsupported link: bad_callback
    n
}
```

Every recursive walk of the Rust IR (`e.for_each_child(&mut |c| walk(c, ..))`) has this shape.
Workaround: the closure calls a one-line `priv` helper (`size_child`) that calls `size`.

## A tree of enums is edited by taking nodes out

`match` copies payloads (also in `pome.md`), and `if mut .. is` is unsupported, so the Rust passes'
`&mut Expr` walks have no direct counterpart. Workaround: `let old = e.take()` (a `()` placeholder
via `std.mem.replace`), `match move old { .. }`, and assign the rebuilt node back
(`Expr.for_each_child_mut`). Each visit reallocates the node's cell.

## A view local cannot step down a tree

```blood
let cur = e
while cur is .Let { body, .. } { cur = body }   // LenderKilled
```

Workaround: a stateful loop carries the view:
`loop (cur: view Expr = e) { match cur { .Let { body, .. } => continue(body), _ => break .. } }`.

## A view two indexings deep cannot be returned

`fn Module.variant(m: Module, c: CtorRef) -> view VariantDef from { m } { m.enums[i].variants[j] }`
is `view_escapes`; one indexing (`m.functions[i]`) is accepted. Workaround: return a copy.

## Pushing a field of `p` into another field of `mut p`

`p.out.push(p.m.functions[i].name)` (with `p.m: view Module`) is `LenderKilled`, and
`v.expect(t, v.t.m.locals[i].ty, "value")` is `aliased_call_arguments`, although the read and the
written places are disjoint fields. Workaround: compute the read side into a local first, with
`.clone()` for a `str`.

## No addresses of values

The Rust `Typer` caches the type at the end of a `let` chain by node address (`*const Expr`).
Blood has no address of a value. Workaround: no cache; asking at every node of a chain walks it
again (O(n²) for that pattern; the results are the same).

## No `unreachable!`

There is no panic function. Workaround: `assert false` (it traps outside tests too), then a
fallback value of the expected type.

## `[T]` has no `get_cloned`

`args.get_cloned(i)` works on `Vec` but not on a slice parameter. Workaround: an explicit bounds
check.

## `recur` is a keyword

A local named `recur` (from Rust's `let recur = Expr::Recur(..)`) is a syntax error. Workaround:
rename.

## `blood test` does not check what no test reaches

`ir/dump.blood` had view and aliasing errors that `blood test emela/core` did not report, since no
test called `dump` yet; `blood check emela/core` did. Workaround: run `blood check` before each
commit, as `AGENTS.md` says.

## `bool_param_flag` asks for a different signature than the Rust helper

`build::call_op(handler, effect, op, args, fails: bool, suspends: bool)` is reported by the lint,
which has no per-item allowance. Workaround: `emela.core.build.CallMarks { fails, suspends }`.
