# Refactoring candidates: pkg/unicode_width

- `char_width(c: u32)` accepts surrogates and values past U+10FFFF and answers for them. Taking
  `std.text.Char` (a refined `u32`) would make those impossible at the call.
- The scan state is a bare `u16` with bit tests (`info_is_emoji_presentation` and so on), as in
  the generated Rust. A refined type over the 40-odd valid states, or an enum plus flag fields,
  would show which combinations exist.
