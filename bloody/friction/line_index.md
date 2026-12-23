# Blood friction: line_index

## A contract clause cannot call a function that loops

```blood
pub fn LineIndex.line_col(index: LineIndex, offset: u32) -> LineCol
    requires index.try_line_col(offset).is_some()
```

is refused with `totality_violation` (a definition held to totality returns on some path), since
`try_line_col` has `while` loops. A rule that needs a search cannot be a `requires`. Workaround:
keep the trap in the body.
