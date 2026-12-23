# Blood friction: rsfmt

What got in the way while writing `pkg/bdebug_fmt` on Blood v0.0.19. Each entry has a minimal example
and the workaround used. Newest last.

## `trim` and `split_whitespace` are ASCII-only under Rust's names

`s.trim()`, `std.text.trim_start`/`trim_end` and `std.text.split_whitespace` treat only ASCII
whitespace as whitespace, while `std.text.is_whitespace` is Unicode `White_Space`. A port of Rust
code that calls `str::trim` or `split_whitespace` silently changes behavior on U+00A0, U+3000 and
the other non-ASCII spaces:

```blood
assert "\u{3000}a".trim() == "\u{3000}a"   // Rust's "\u{3000}a".trim() is "a"
```

Workaround: `bdebug_fmt.trim`, `bdebug_fmt.trim_start`, `bdebug_fmt.trim_end` and `bdebug_fmt.split_whitespace`.

## No general category predicates and no `{:?}` for text

std has no `Cc`/`Cf`/`Cn`/`Co`, `Default_Ignorable_Code_Point` or `Grapheme_Extend` predicates,
and nothing that escapes a string the way Rust's `Debug` does, so a port whose tests compare
`{:?}` output has nothing to call. Workaround: `pkg/bdebug_fmt` ports Rust's tables and lookups.

## A string slice is neither owned nor a view for `.to_owned()`

`s[a..b]` on a `str` refuses `.to_owned()` ("no method `.to_owned` on `str`", whose hint says
`.to_owned()` converts a view), yet pushing it into a `Vec<str>` fails `convention_mismatch`
("this argument is `view`"):

```blood
let out: Vec<str> = []
out.push(s[1..3].to_owned())   // dot_call: no method `.to_owned` on `str`
out.push(s[1..3])              // convention_mismatch: argument is `view`
```

Workaround: `out.push(s[1..3].clone())`. Returning `s[a..b]` from a `-> str` function works as is.

## A `std.text.Char` widens to `u32` in `let` but not in an assignment

```blood
let d = std.text.decode_char(t, 0)
let first: u32 = d.c   // accepted
first = d.c            // type_mismatch: expected `u32`, found `std.text.Char`
```

`c.to_u32()` does not exist either. Workaround: `let c: u32 = d.c` and then `first = c`.
