# Blood friction: emela/types (body/with, body/items, body/bound)

What got in the way while porting `body/with.rs`, `body/items.rs` and `body/bound.rs` on Blood
v0.0.19.

## A closure capturing `mut s` over tags read from a resolved type

```blood
pub fn BodyInfer.record_member(mut s: BodyInfer, .., f: FnTy) {
    let ret = s.ctx.resolve(f.ret)
    let .Cap(effects, _) = ret else {
        return
    }
    ..
    for t in effects {
        resolved.push(t.map_args { a => s.ctx.resolve(a) })   // LenderKilled
    }
}
```

`effects` is a view into the local `ret`, not into `s`, and the same closure over an owned tag
(`tag.map_args { a => s.infer_written_caps(a) }` in `BodyInfer.infer_use`) is accepted.
Binding `ret` to a local first does not help. Workaround: a free function that takes only the
context, `with_resolve_tags(mut s.ctx, effects)`, whose closure captures `ctx` (the same shape
as `resolve_member_opened` in `body.blood`).

## Smaller ones

- `let handler = if s.in_handler() { s.current } else { .None }` is refused (`.None has no
  expected type here`); annotate the binding (`let handler: Option<DefId> = ..`). The same for a
  `match` whose first arm is a call and another arm `.None`.
- A closure passed to `SparseMap.update` may assign a captured local (`marked = .Some(..)` in
  `BodyInfer.report_item`), which is how the Rust `get_mut(..).and_then(..)` followed by a use
  of the element after the borrow is written; `body/items_tests.blood` checks that it works.
