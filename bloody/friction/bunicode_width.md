# Blood friction: unicode_width

What got in the way while writing `pkg/bunicode_width` on Blood v0.0.19. Newest last.

## `std.text.str_width` is not the width Rust tools use

`std.text.char_width(0x07)` is 0 and `std.text.str_width` sums grapheme clusters from Blood's own
Unicode tables, while the Rust crate `unicode-width` 0.2.2 (used by `pretty`, `ariadne` and most
Rust CLIs) answers `None` for controls, counts them 1 inside a string and has its own sequence
rules and Unicode 17 tables. Output that must match a Rust tool column for column cannot use std.
Workaround: `pkg/bunicode_width`, tables generated from the Rust crate.
