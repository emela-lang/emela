# Blood friction: emela/lir (opt-sra group)

What got in the way while porting `crates/emela-lir/src/opt/sra.rs`. Newest last.

## `retain` on a field of a `for x in mut xs` binder is refused

```blood
for seq in mut f.seqs {
    seq.stmts.retain { s => !gone.contains(s) }
    // [access] rejected block_expand: a mut argument that is not a place cannot be expanded yet
}
```

Workaround: collect the kept elements into a new `Vec` and assign it (`seq.stmts = kept`).

## A struct with a `view [T]` field cannot take a `match` binding

```blood
@derive(Copy)
priv struct Construction { id: StmtId, ctor: CtorRef, args: view [Operand] }

match f.stmt(id) {
    .Let { value: .Make { ctor, args }, .. } => {
        let c = Construction { id, ctor, args }    // [check] rejected type_mismatch
    }
    _ => {}
}
```

A `match` binding is a copy, not a view of the matched place, so it does not fit a `view` field
(the Rust struct borrows `&'a [Operand]`). Workaround: the four fields are parameters of
`plan_record`.

## No `&mut` entry of a `Map` to return

Rust's `uses.entry(v).or_default()` hands back `&mut Uses`; a Blood function cannot return a `mut`
view (see `lir.md`). Workaround: `get` returns the entry index from `Map.ensure`, and the caller
changes the entry with `Map.with_value_mut(i) { u => .. }`.
