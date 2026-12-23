# Refactoring candidates: pkg/diag

- `Span` (report.blood): a refined type with `start <= end` instead of the `assert` in
  `Label.new`.
- `Config.tab_width`: `0` divides by zero in `char_width` (write.blood), as in `ariadne`. A
  refined `u64 where self > 0` moves the rule into the type.
- `write_margin` takes ten parameters, as the Rust closure captured them. The per-line state
  (`line_labels`, `margin_label`, `is_ellipsis`) could be one struct, and the identity of labels
  (indices standing in for `std::ptr::eq`) a newtype, so an index into the report's labels and an
  index into a group's labels cannot be confused.
- `LabelInfo.multiline` and `LineLabel.multi`/`draw_msg` encode three cases (inline, start of a
  multi-line label, end of one) in booleans; an enum would make the arrow-drawing branches read
  as the cases they are.
