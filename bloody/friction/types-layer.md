# Blood friction: emela/types (decl/layer)

What got in the way while porting `decl/layer.rs` on Blood v0.0.19.

## `.clone()` of a view is the same view

```blood
priv fn Insts.member(i: Insts, origin: u64) -> Option<OpenedMember> {
    let .Some(m) = i.members.get_view(origin) else {
        return .None
    }
    m.clone()   // type_mismatch: expected `Option<OpenedMember>`, found `view Option<OpenedMember>`
}
```

The checker says so ("a view's `.clone()` is the same borrow"). Workaround: `m.to_owned()`. Every
lookup that the Rust code answers with `&T` and that has to return an owned value here needs it.

## A match guard refused inside `check_layers`

```blood
for elem in deps[k].elems() {
    match elem {
        .Tag(t) if met_inside(e.own, provided, t) => {}
        _ => uses.insert(elem.clone())
    }
}
```

`[check] unsupported construct: guard`. The same shape in a small function (a guard calling a
helper on a `Tag` payload of `Row.elems()`, an empty arm, a fallback arm inserting the element)
checks, so the trigger is something else in the large function (`e` is `entries[k]`, `provided`
is a local `Vec<Tag>`); not narrowed down. Workaround: compute the condition with a `match` into a
`bool` and use `if`.

## A leading-dot variant in the first arm of an unannotated `match`

```blood
let owner = match item.supplier_label() {
    .Some(l) => .Some(l)   // dot_call: `.Some` has no expected type here
    .None => program.defs.at_view(member).parent
}
```

The later arm's type is not used for the first. Workaround: `Option<emela.resolve.hir.DefId>.Some(l)`
(or annotate the `let`).

## No nested functions; callbacks through recursion

The Rust `flatten_items` has a nested recursive `go` that passes its two `impl Fn` callbacks down.
Blood has no nested `fn`, and a callback parameter forwarded to a recursive call is the kind of
thing the closure rules make awkward. Since the recursion follows layer nesting (unbounded, and
no guaranteed tail calls), the walk became an explicit stack anyway (`FlatVisit`), and the
callbacks are only called in one place.
