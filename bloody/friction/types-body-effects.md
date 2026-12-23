# Blood friction: emela/types (body/effects, body/suspend)

What got in the way while porting `body/effects.rs` and `body/suspend.rs` on Blood v0.0.19.

## A closure capturing `mut s` inside a loop over a moved loop binder's field

```blood
for w in move withs {
    for e in w.entries {
        let effect = e.effect.map_args { a => s.ctx.resolve(a) }   // accepted
        for t in e.own {
            own.push(t.map_args { a => s.ctx.resolve(a) })          // LenderKilled
        }
    }
}
```

The same closure one loop level up is accepted. Workaround (`BodyInfer.check_handler_cycles`,
`BodyInfer.resolve_supplier`): `effects_resolve_tag(mut s.ctx, t)`, a plain loop over the type
arguments with no closure.

## A `view Vec<T>` from `get_view` is not a `[T]`

`s.quantified_lambdas.get_view(body)` gives `Option<view Vec<CapElem>>`; passing the payload to a
`[CapElem]` parameter is a type mismatch (`expected [CapElem], found view std.Vec<CapElem>`).
Workaround: `rigid.view_of()`.

## A leading-dot variant in a comparison has no expected type

`Option.Some(effect.def) != ob.allowed_external` must name the owner; `.Some(effect.def) != ..`
is refused ("the leading-dot call .Some has no expected type here").

## `s[a..b]` of a `str` parameter has no `.to_owned()`

The slice is typed `str`, and `.to_owned()` is only on views; `.clone()` gives the owned
string (`suspend_set_param`).
