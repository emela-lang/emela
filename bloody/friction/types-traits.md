# Blood friction: emela/types (decl/traits, decl/methods)

What got in the way while porting `decl/traits.rs` and `decl/methods.rs` on Blood v0.0.19.

## No `RefCell` for a non-`Copy` value

`Traits::satisfies(&self, ..)` records the derived impls it went through in a
`RefCell<FxHashSet<(DefId, DefId)>>`, and `check_derives` sets `exempt: Cell<Option<DefId>>`
through `&Traits`. Blood has `std.cell.Cell<T>` only for `T: Copy + Storable`, and
`@interior_mut` is closed to application code. Taking `mut t: Traits` instead would not reach
the callers either: type inference holds `Traits` in a struct, which can keep a `view` but not a
`mut` borrow.

Workaround: the set of derived impls is fixed once `collect` returns, so each one gets its own
`std.cell.Cell<bool>` when it is registered (`used: Map<ImplKey, std.cell.Cell<bool>>`), and
`satisfies` sets it through `get_view`. `exempt` is a `std.cell.Cell<Option<DefId>>`.

## A fixed array has no `.contains`, nor does `[str]`

```blood
priv const AUTO_TRAITS: [str; 2] = ["Immediate", "Capability"]
AUTO_TRAITS.contains(name)        // dot_call: no method `.contains` on `[str; 2]`
AUTO_TRAITS[..].contains(name)    // dot_call: no method `.contains` on `[str]`
```

Workaround: a `names_contain(names: [str], name: str)` loop.

## An empty slice cannot be lent as `view [T] from { t }`

```blood
pub fn Traits.supertraits(t: Traits, d: DefId) -> [DefId] from { t } {
    let .Some(supers) = t.supers.get_view(d) else {
        return []            // view_escapes; so is `return NO_DEFS[..]` with a `const`
    }
    supers.view_of()
}
```

Workaround: `Traits` keeps an always-empty `no_supers: Vec<DefId>` to lend.

## `[T]` has no `get_view`

`env.get(i)` on `&[TyParam]` becomes `if i < env.len() { env[i] .. }`.

## `.view().clone()` of a `Box<Ty>` is still a view

`.List(elem) => [elem.view().clone()]` is `type_mismatch: expected Ty, found view Ty`. `elem.get()`
(a copy) works.

## Small ones

- `.Cap(..)` is refused (`a positional pattern names every field`): write `.Cap(_, _)`.
- Tuples have no `cmp`, so a sort by `(ty_def, span start)` needs a comparison function.
- `.Some(x) == other` has no expected type for the leading dot: write `Option<DefId>.Some(x)`.
- A `const` such as `INT` passed to a `move` parameter (`Ty.list(INT)`) needs `.clone()`.
