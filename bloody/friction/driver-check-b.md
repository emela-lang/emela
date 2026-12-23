# Blood friction: driver (check tests, second half)

Found while porting the tests of `src/source.rs`, `tests/check/traits.rs` and
`tests/check/diagnostics/{exports,operators,project,unsigned,variants}.rs`. Newest last.

## `match try f() { .. }` does not parse

```blood
let end = match try text.find_from("\n", offset) {   // syntax_error: expected a newline or ';'
    .Ok(at) => at + 1
    .Err(_) => text.len()
}
```

Workaround: parenthesize the scrutinee, `match (try text.find_from("\n", offset)) { .. }`.

## `Option.is_some` refused on an `Option` of a type without `Clone`

```blood
let out: emela.driver.Analyzed<emela.driver.TypedProgram> = emela.driver.check(input, mut f)
dbg(out.program.is_some())
// not_copyable: `.clone()` on a type parameter needs `std.Clone` in its bounds (std.Option.is_some)
```

The error points into `std/option.blood` rather than the call. Workaround: `out.program is .Some(_)`.

## `break .Some(x)` out of a `for ... else` has no expected type

```blood
let helper = for h in helpers {
    if h.0 == rel { break .Some(h.1.clone()) }   // dot_call: .Some has no expected type
} else {
    Option<str>.None
}
```

Workaround: a plain loop that assigns an annotated `let helper: Option<str> = .None`.

## Triple-quoted strings are not raw

`"""` strings drop the common indentation, the first newline and the last line (the one with the
closing quotes), but still process `\` escapes and `$` interpolation. A Rust `r#"..."#` fixture is
ported by escaping `\` as `\\` and `$` as `$$`; a fixture that ends with `\n` needs one blank line
before the closing quotes, and one that ends with `\n\n` two.

## A layer that owns its state cannot be shared across a loop

`FileSystem.Memory(move files: MemoryFiles)` owns the files, so a Rust test that checks two inputs
against one `MemoryFiles` (`experimental_flags`) builds the files once per iteration (`clone_in_loop`
warns on `fs.clone()` inside the loop). A `view` constructor parameter would let both iterations
borrow one table.
