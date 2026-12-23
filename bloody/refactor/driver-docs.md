# Refactoring ideas: driver (fmt, new, doc)

Places in `command/fmt.blood`, `command/new.blood`, `command/doc*.blood` and the IDE helpers they
use where a Blood feature Rust lacks would make the code easier to follow, with the same output.

## fmt: writing as a service

`fmt_write(paths, write)` takes the write as a closure returning `Result`, and `fmt_check` passes
one that always succeeds. A service `FmtWriter { fn write(path: str, text: str) fails { IoError } }`
with the layers `FmtWriter.Os` (`std.sys.Fs`), `FmtWriter.Check` (writes nothing) and, in tests,
`std.sys.MemFs` under `FmtWriter.Os` would give one function `fmt(paths) needs { FileSystem,
FmtWriter }` and a real `fails` row instead of the `Result`. The test that records the order of
the writes would read the order from a recording layer.

## fmt: failures as a sink

`fmt_targets` and `fmt_write` thread a `Vec<FmtFailure>` and push to it at five places. A
diagnostics sink service (`needs { FmtFailures }`) would let each step report and go on, and the
report would be built once at the end.

## fmt: display paths as a refined type

`FmtTarget.display` is "relative to the project, `/` between components". A refined
`type ShownPath = str where !self.starts_with("/") && !self.contains("\\")` (for project files)
would state it where the paths are made (`fmt_display_path`).

## new: the Pome name as a refined type

`new_check_name` checks the last segment and then the caller trusts it. A
`type PomeName = str where emela.driver.is_pome_name(self)` returned by
`PomeName.check(last)` would carry the result of the check into `new_pome_toml` and `NewPome.dir`.
The reasons for a rejection (not snake case, a core root, the `emela` prefix) would still need the
`fails { Diagnostic }` path for the messages.

## doc: the definition index

`doc_defs` builds a `Map<Span, DefId>` once instead of the Rust `def_at` scan per name. An
`ensures` on `doc_def_at` (`r is .Some(d) => program.hir.def(d).span == .Some(span)`) would state
what the index guarantees.

## doc: `DocKind` facts in one table

`kind_label` (HTML), the test's `kind_name` and `is_type` are three switches over `DocKind`.
`@derive(Show)` on `DocKind` already gives the Rust `{:?}` names; a `const` table of
`(DocKind, label, is_type)` would state the rest once.
