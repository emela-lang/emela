# Blood friction: emela/types (body, coverage)

What got in the way while porting `body.rs`, the skeleton of `body/*.rs` and
`exhaustiveness/coverage.rs` on Blood v0.0.19.

## A view read through a `view` field borrows the whole struct

```blood
pub struct Infer { pub program: view Prog, pub out: Vec<u64> }

pub fn Infer.infer(mut s: Infer, i: u64) -> u64 {
    match s.program.expr(i).kind {
        .Block(xs) => {
            for x in xs {
                t += s.infer(x)   // LenderKilled: lender was overwritten or dropped while a loan was live
            }
        }
        ..
    }
}
```

`xs` points into the program, not into `s`, but the checker counts it as a loan of `s`, so it
cannot stay live across a call that takes `mut s`. Copying the view first
(`let program = s.program`, also with `: view Prog`) does not help. Workaround: copy or clone
the payload before the call (`let xs = xs.clone()`); matching on the view itself is fine as long
as nothing from it is used after the first `mut s` call. `BodyInfer` does this for every HIR
payload it recurses into (blocks, arms, arguments, `with` items).

## Copying `view` fields into another struct borrows the whole struct

```blood
let shapes = Shapes { program: s.program, ty_table: s.ty_table, sigs: s.sigs, unsigned_int }
let ty = s.ctx.resolve(ty)      // LenderKilled
s.diags.push(d)                 // LenderKilled
```

A sub-view read from one field (`let e = s.program.expr(0)`) survives a `mut` borrow of another
field (`s.ctx.bump(..)`), but a struct literal built from the `view` fields keeps all of `s`.
Workaround (`BodyInfer.check_coverage`): resolve every type first, build `Shapes`, collect the
diagnostics in a local `Vec`, then `s.diags.append_move(diags)` after its last use.

## A view into an owned field does not survive a `mut` borrow of another field

```blood
if s.item_insts.get_view(expr) is .Some(insts) {
    for inst in insts.view_of() {
        args.push(resolve_tys(mut s.ctx, inst.args))   // LenderKilled
    }
}
```

The same shape over a `view` field (`s.program.expr(e)` then `s.ctx.push_hint(..)`) is
accepted. Workaround (`BodyInfer.finish`, which owns `s`): take the field out first with
`std.mem.replace(mut s.item_insts, SparseMap.new())`.

## A `mut` receiver is borrowed before its arguments are read

```blood
s.ctx.push_hint(s.program.expr(expr).span)   // LenderKilled
```

Workaround: read the argument into a local first (`let span = s.program.expr(expr).span`).

## No `mut` borrow in a struct, so an owned context is moved in and out

`decl/lower.rs` has `Omitted::Fresh(&'a mut InferCtx)` inside `Scope`. Holding the context by
value means `std.mem.replace(mut s.ctx, InferCtx.new())` to lend it and, after lowering,
`std.mem.replace(mut scope.omitted, Omitted.Empty)` plus `match move` to get it back
(`BodyInfer.lower_type`, `BodyInfer.restore_ctx`): `match` copies the payload, so the context
cannot be taken out of `scope.omitted` in place, and a `mut` parameter cannot be left moved-out.

## No `unreachable!` of any type

The stubs of `body/` need a value of types without one at hand (`Insts`, `Dot`, `Assigned<T>`).
Workaround: `body_port_stub<T>() -> T`, which asserts false and then calls itself, so it
type-checks for every `T` and never returns.

## Smaller ones

- `.clone()` of a `view T` is still a view; an owned copy is `.to_owned()` (`expected.to_owned()`
  for an `Option<view Ty>` parameter). Already in `friction/resolve.md`.
- A `const` (`BOOL`) passed to a `move` parameter needs `.clone()`. Already in
  `friction/lsp.md` for `const str`.
- `for x in v` refuses a `view Vec`, but `for x in v.view_of()` is accepted on one.
