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

## `test` cannot name a field

The driver's `TestDef` has a field `test`. In Blood `test` is a keyword:

```blood
pub struct TestDef { pub test: TestFn }   // syntax_error: `test` is a keyword; use `r#test` to name it
```

Workaround: `r#test`, also at every use (`d.r#test.name`).

## A field of a call's result cannot be moved into a `move` parameter

```blood
resolve_tests(p.hir, collect_tests(...).tests)   // convention_mismatch: takes argument 2 by `move`, but this argument is `view`
```

The temporary holding the struct is not consumed by taking one field. Workaround: the callee
borrows the vector and clones each element it keeps.
