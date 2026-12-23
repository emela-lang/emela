# After milestone 1

Work deliberately left for after milestone 1 (the JS path ported, checked against the oracle, and the
refactoring pass with Blood-only features done).

## Before stopping at milestone 1

- Rename the `pkg/` packages so that they read as Blood libraries, after the `pkg/` refactoring is
  merged, as one commit that also updates every caller, the READMEs and kekkijyutsu's README. Rule: keep
  the Rust crate's name where matching that crate is the point, otherwise name what it does.
  `snapshot` → `binsta`, `diag` → `bariadne`, `fxmap` → `bfxhash`, `cmark` → `bcmark`,
  `unicode_width` → `bunicode_width`, `line_index` → `bline_index`, `unify` → `bunify`, `cst` → `bcst`,
  `pretty` → `bpretty`, `lsp` → `blsp`, `wasm` → `bwasm`, `rsfmt` → `bdebug_fmt`.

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
