# Blood friction: emela/types

What got in the way while porting `crates/emela-types` to Blood v0.0.19 (the foundation: `ty`,
`infer`, `scopes`, `sparse`, `diagnostic`). The parts ported by other agents have their own files
(`types-exhaustiveness.md`, `types-decl.md`, ...). Newest last.

## A closure that calls its enclosing free function is refused at link time

```blood
pub fn substitute(ty: Ty, tys: [Ty], rows: [Row]) -> Ty {
    match ty {
        ...
        _ => ty.map_children { child => substitute(child, tys, rows) }
    }
}
// refused: [solve] unsupported link: bad_callback (emela.types.substitute)
```

The same shape in a companion of a `mut` context (`t.map_children { child => c.resolve(child) }`
in `InferCtx.resolve`) links and runs. Passing a callback parameter on inside another closure
(`t.for_each_child { c => visit(c, f) }`) is refused the same way, while passing it on directly
(`visit(c, f)` in a `for` loop) works. Workaround: `Ty.children()` (a copy of the immediate
children, in the order `map_children` visits them) and `Ty.with_children(kids)`, and plain loops
in the recursive free functions (`substitute`, `replace_vars`, `collect_row_vars`).

## `for` refuses a `view Vec` returned by a function

`pub fn Row.elems(r: Row) -> view Vec<RowElem> from { r }` cannot be walked with `for`.
Workaround: return a slice, `-> [RowElem] from { r }` with `r.elems.view_of()`; the same for
`InferCtx.subsets()` and `InferCtx.errors()`.

## `ArenaMap.get` through a read parameter is a move

```blood
pub fn TyCons.tag_name(c: TyCons, def: DefId) -> Option<str> {
    c.tags.get(def)   // moved_read_param: cannot move out of read parameter `c`
}
```

`emela.resolve.ArenaMap.get` returns an owned copy, but the checker sees the result as moved out
of `c`. Workaround: `match c.tags.get_view(def) { .Some(n) => .Some(n.to_owned()) .None => .None }`.

## `match try f() { .. }` does not parse

The scrutinee needs parentheses: `match (try c.unify_inner(e, a, v)) { .Ok(_) => .. }`.

## No derived `Debug`

The tests print diagnostics with Rust's `{:?}` (`CapabilityLeak { cap: "x", from: With,
made_at: Some(Span { module: Idx::<ModuleData>(0), range: 709..715 }) }`). `@derive(Show)`
qualifies variants and has no field names in Rust's form, so every type has a hand-written
`debug` (`debug.blood`); the 120 variants of `DiagnosticKind` were generated from the Rust enum
with a throwaway script.

## A field of a borrowed struct passed to `move`

`c.add_subset_of(b.kind, b.sub, b.sup, origin)` with `b` bound by `for b in std.mem.take(mut
c.row_buffer)`: the loop binder is a view, so `b.sub` needs `.clone()` (or `for b in move ..`).
The same for a `const str` pushed into a `Vec<str>` (`IMMEDIATE.clone()`).
