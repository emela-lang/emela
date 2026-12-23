# Blood friction: emela/types (body/handlers, body/members, body/capabilities)

What got in the way while porting `body/handlers.rs`, `body/members.rs` and
`body/capabilities.rs` on Blood v0.0.19.

## A view from `s.sigs.get(..)` does not always survive a `mut` borrow of `s.ctx`

`friction/types-body.md` says a sub-view of a `view` field survives a `mut` borrow of another
field. With a signature it is refused in some functions and accepted in others of the same shape:

```blood
pub fn BodyInfer.cap_member_ty(mut s: BodyInfer, cap: ExprId, tag: Tag, member: DefId) -> Ty {
    let args = s.sigs.base_of(tag).args
    if s.sigs.get(member) is .Some(sig) {
        let rest = sig.scheme.params.slice(n, sig.scheme.params.len())
        let (fresh, fresh_rows) = s.ctx.fresh_args(rest)   // LenderKilled
        ty = substitute(sig.scheme.ty, tys, rows)
    }
    ..
}
```

Hoisting the argument into a local (the receiver-before-arguments rule) did not help; using
`sig` after the `mut` call is what is refused. Workaround (`BodyInfer.infer_op`,
`BodyInfer.cap_member_ty`, `BodyInfer.infer_update`): copy the parts of the signature that are
needed (`params.slice(n, len)`, `scheme.ty.clone()`, `labels.clone()`) in a `match` that ends
the borrow, then call `s.ctx`.

## Smaller ones

- A positional pattern names every field: `.Set(..)` is refused, write `.Set(_, _)`.
- In a `match` whose arms are `.Some(t) => .Some(t)` and `.None => s.exprs.get(b)`, the first
  arm has no expected type: write `Option.Some(t)`.
- `blood lint` asks for `for ... { break true } else { false }` in place of a flag set in a
  search loop (`manual_for_else`), which fits the Rust `iter().any(..)` well.
