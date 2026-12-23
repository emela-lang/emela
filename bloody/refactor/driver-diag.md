# Refactoring ideas: driver diagnostics

Places in `emela/driver/diagnostic/` where a Blood feature that Rust lacks would make the code
easier to follow. Same output, same tests.

## Help as a variant, not a prefixed note

`Diagnostic.notes` keeps help as a note that starts with `HELP_PREFIX` (as in Rust), and
`render.blood`, `drop_bound_item_helps` and the tests strip the prefix again. An enum
`Note { Note(str), Help(str) }` would say what each entry is; the order of notes and helps is
kept by the vector. The temporary copy in `emela/types/oracle` kept help in a field of its own
for the same reason.

## Codes as a refined type

Codes are `str` constants (`emela.driver.code.X`). A refined `type Code = str where` (one of
`E`/`W` and four digits) would put the shape that `code.rs` states in a comment into the type,
and `Diagnostic.with_code` would take a `Code`. `Severity` could be derived from the letter,
and a test could check that every warning code starts with `W`.

## Building with labels, notes and help

`from_type` and `resolve_name_resolution` set `label`, `note` and `help` in `let` slots and
attach them at the end, in the order the Rust code gives (label, note, help). Each arm could
return the finished `Diagnostic` through the builder instead; the order would then be
checked by a `requires` on `with_help` (no note after a help), which Rust keeps only by
convention.
