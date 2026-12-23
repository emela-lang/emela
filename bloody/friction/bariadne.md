# Blood friction: diag

What got in the way while writing `pkg/bariadne` on Blood v0.0.19. Newest last.

## A slice of a parameter is a view even under a `str` annotation

```blood
priv fn rust_lines(s: str) -> Vec<str> {
    let out: Vec<str> = []
    let piece: str = s[0..3]
    out.push(piece)   // view_escapes: `piece` borrows `s`
    out
}
```

`let piece: str = s[a..b]` still borrows `s`, and `.to_owned()` does not exist on `str`.
Workaround: `s[a..b].clone()`.

## `std.test.fail_msg` ends the test

A data-driven test that calls `fail_msg` for each failing case reports only the first, so a run
over hundreds of recorded cases says nothing about how many differ. Workaround: collect the
failures into one text, write it to `target/diag_failures.txt` and assert the count at the end.

## A refined field cannot have a default

```blood
pub type TabWidth = u64 where self > 0
pub struct Config { pub tab_width: TabWidth = 4 }
let c = Config {}   // unsupported construct: refinement
```

A struct whose fields have defaults (a configuration) cannot use a refined type for any of them.
Workaround: keep the field a plain `u64` and state the rule in its doc.
