# Blood friction: emela/types/oracle

What got in the way while porting the driver's wording of type diagnostics
(`crates/emela-driver/src/diagnostic/types.rs`) and its test collection to Blood v0.0.19. Newest
last.

## A `const` of type `str` or `Ty` is a view where an owned value is taken

```blood
pub const NOTE: str = "experimental feature `option-error-operators`"
out.notes.push(NOTE)                 // convention_mismatch: takes argument 2 by `move`, but this argument is `view`
emela.types.Ty.list(emela.types.INT) // same, for `Ty.list(move elem: Ty)`
let note: Option<str> = .Some(NOTE)  // ok
```

Workaround: `.clone()` the constant (`out.notes.push(NOTE.clone())`).

## An array literal bound by `let` is a fixed array, not a `Vec`

```blood
let diagnostics = [a, b]
drop_bound_item_helps(mut diagnostics, ...)   // type_mismatch: expected `std.Vec<Rendered>`, found `[Rendered; 2]`
```

Passing the literal straight to a `Vec` parameter works; a `let` without a type does not.
Workaround: `let diagnostics: Vec<Rendered> = [a, b]`.
