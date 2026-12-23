# Blood friction: emela/lir (opt-heap group)

What got in the way while porting `opt/{rc,dce,switch,drop_spec,reuse,frame_prune,borrow_signature}.rs`
to Blood v0.0.19. Each entry has a minimal example and the workaround used. Newest last.

## `retain` on a `mut` field path is refused

```blood
for seq in mut f.seqs {
    seq.stmts.retain { s => !removed.contains(s) }   // block_expand: a mut argument that is not
}                                                     // a place cannot be expanded yet
f.seqs[i].stmts.retain { s => !removed.contains(s) } // the same
```

An inline closure call whose `mut` receiver is a field path (not a local) is refused. Workaround:
take the vector out, call it on a local, put it back:

```blood
let stmts = std.mem.replace(mut seq.stmts, [])
stmts.retain { s => !removed.contains(s) }
seq.stmts = stmts
```

## `.clone()` of a `view` collection is still a view

```blood
let .Some(after) = live.get_view(s) else { .. }
let keep: Set<VarId> = after.clone()      // type_mismatch: expected Set<VarId>, found view Set<VarId>
let keep: Set<VarId> = after.to_owned()   // ok
```

For an element of a temporary `Vec<str>` the other way round: `t.split("%")[0].to_owned()` is "no
method `.to_owned` on `str`", and passing `t.split("%")[0]` to `push` wants `.clone()`. Workaround:
`.to_owned()` on views of collections; bind the temporary (`let parts = t.split("%")`) and
`.clone()` the element.

## `region` is a keyword

`fn region(..)` in `opt/rc.rs` is an `old_syntax` refusal (`region { .. }` was removed). Workaround:
`r#region`, which keeps the Rust name.

## A `priv` companion is invisible to the sibling test file, with a misleading message

```blood
// rc.blood
priv struct Ctx { .. }
priv fn Ctx.default() -> Ctx { .. }
// rc_tests.blood, same namespace
plan(fx.m, f, Ctx.default())   // trait_impl: no impl of the required trait for `Ctx`
```

The name falls through to `std.Default`, so the message is about a trait, not about visibility.
Workaround: a free `priv fn default_ctx() -> Ctx`, which sibling files of the namespace see.

## `[T]` has no `get_view`

`cases.get_view(0)` on a `[Case]` parameter is "no method `.get_view`" (only `Vec` has it).
Workaround: `if cases.is_empty() { .. }` then `cases[0]`.

## No `f64.total_cmp`

The switch key order compares `Float` keys with Rust's `f64::total_cmp`. Workaround: compare
`total_key(x)` as `u64`: the bits, flipped (`~bits`) for a negative number and with the sign bit
set for a positive one.
