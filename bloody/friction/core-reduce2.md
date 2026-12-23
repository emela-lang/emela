# Blood friction: emela/core opt (group reduce2: reduce, iota, delta, cse)

What got in the way while porting `opt/reduce/mod.rs`, `iota.rs`, `delta.rs` and `cse.rs`.
Newest last.

## A `match` binding on a read parameter is a view, so an owned result needs `.clone()`

```blood
priv fn copy_pat(mut m: Module, p: Pat, ..) -> Pat {
    match p {
        .Lit(lit) => .Lit(lit)   // moved_read_param / view_escapes
        ..
    }
}
```

The error is reported at a later call (`copy_pat(mut m, r, ..)`: "`m` holds a view of local `r`
past its scope"), not at the arm that keeps the view, which made the first one hard to find. The
same holds for a `Lit` put into a `Map` while the module it came from is changed afterwards
(`literal_consts.insert(id, lit)` before `each_body(mut m)`: `live_view`). Workaround:
`.clone()` every `str`-carrying payload (`Lit`, `str`, `Option<str>`) that goes into the result.

## `blood check FILE` on a file with only a namespace

`opt/reduce.blood` holds only the kernel's documentation (Blood has no re-exports, so Rust's
`pub use` lines have no counterpart). `blood check emela/core/opt/reduce.blood` answers
"no matching definitions"; `blood check emela/core` checks the package as usual. Workaround: check
the package.

## Evaluation order inside one constructor

δ's copy allocates fresh locals and interns types while it walks the callee, so the order of the
allocations is the numbering of the copy's locals. Rust evaluates struct fields in the order
written; the Blood port does not rely on the order Blood evaluates the fields of
`.Let { var: copy_local(..), value: copy_expr(..)?, .. }` and puts every allocating step in a
`let` of its own. Not a defect found, only a rule nobody wrote down for us to rely on.
