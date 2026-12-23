# After milestone 1

Work deliberately left for after milestone 1 (the JS path ported, checked against the oracle, and the
refactoring pass with Blood-only features done).

## Milestone 2

- `emela-codegen-c`, `emela-codegen-wasm` and the driver's `backend/c`, `backend/wasm`, with their tests
  (`targets/c.rs`, `targets/wasm*.rs`, `wasm_parity.rs`, `wasm_corpus.rs`).
- A component-model package for `pkg/` (`wit-parser` / `wit-component`): the oracle's Wasm output is a
  component wrapping core modules, so byte parity needs it.
- The driver's `ide/`, `emela-lsp` (on `pkg/lsp`), `emela-playground`, and the `lsp` subcommand of the CLI.

## Performance

- `emela.core.opt.ceval`: about 22 times slower per interpreter step than the Rust release build
  (100M fuel: 2.0 s in the oracle, about 44 s in the Blood test build). The interpreter was rewritten
  from recursion to an explicit stack because Blood's stack runs out at about 2,500 frames. Only compile
  time changes: what is folded depends on the fuel steps, not on time, and the fuel must stay at
  100,000,000 to match the oracle. Profile with `blood profile` before changing anything.

## Notes

- `pkg/fxmap` reproduces Rust's iteration order on aarch64 (8-byte hashbrown groups). On x86-64 Rust
  uses 16-byte groups and the order of "did you mean" candidates can differ; parity was checked on
  aarch64 only.
- A Blood checker issue was reported privately; restore its details in `friction/types.md` once it
  is fixed.

## Cross-package refactorings proposed during the milestone 1 pass

The refactoring pass kept every cross-package API unchanged; these were proposed and not done. Details
and callers are in `refactor/<area>.md`.

- `bunify.Snapshot` as a `linear struct` consumed by `commit`/`rollback_to` (callers in
  `emela/types/infer.blood`; the ena replay test keeps snapshots in a `Vec` and needs rewriting).
- `blsp`: a linear response token in `Event.Request`, so that an unanswered request does not compile.
- `bwasm`: distinct index types (`FuncIdx`, `TypeIdx`, ...) and `MemArg.align < 64` in the public API.
- `bpretty`: `Thunk.force` taking the thunk by view (removes a clone per fit check in `emela/fmt`), and
  documents branded by their arena.
- `bcst`: a linear `Builder` (makes `emela/syntax/parser/sink.blood` linear too); a shared offset type
  for `TextRange`, `bline_index` and the driver.
- `emela.types`: `Program.module(m) -> view ModuleItems` in `emela.resolve`; a non-empty
  `FnItem.exports`; `Entry`/`Supplier` fields moved into their variants; a capability kind on
  `TyParam` instead of matching `"C(self)"`; a dedicated index type for `ArgsSource`.
- `emela.pome`: move the TOML document model (`edit/document`, `toml_write`) to a general `pkg/`
  package; `Config.from_env(home) needs { std.sys.Env }` instead of a closure; use the `Fetching`
  bundle in the driver.
- The driver's `write_files` replaces files the way `std.sys.write_text` does; check whether it should
  fail on a read-only output file as Rust's `fs::write` does (the CLI's `fmt` was fixed for this).
