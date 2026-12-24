# After milestone 2

Milestone 1 (the JS path, checked against the oracle, and the refactoring pass with Blood-only
features) and milestone 2 (the C and Wasm backends, the component-model packages `bwit_parser` and
`bwit_component`, the driver's IDE layer, the language server and `emela lsp`, the playground, and
the move to Blood 0.0.21) are done. At the end of milestone 2, on Blood 0.0.21 and macOS arm64:

- `blood test --all-reaching --timeout 7200`: 3,188 tests pass, 2 are skipped (`law_tests_are_the_same_with_and_without_optimisation`,
  `#[ignore]` in Rust too; `windows_uri_round_trip`, Windows only), none refused.
- `emela/cli/oracle/compare.py`: every command (`check`, `fmt`, `build`/`run`/`test` for js, native
  and wasm, `doc`, `doctor`, `new`, `pome`, `lsp`, usage, file modes) agrees with the oracle; the only
  cases that are not comparable are programs whose two oracle runs differ.
- `emela/cli/oracle/lsp_compare.py` (316 sessions) and `emela/playground_oracle/compare.py`
  (10,912 results): no difference. The driver's comparisons (`emela/driver/oracle/`): no difference.

What is left is below; nothing in it is needed for parity.

## The playground in a browser

`emela/playground_wasm` builds with Blood 0.0.21 only with clang 21 and a wasm-ld from rustup, as a
`--dev` build (about 11 MB), linked with `--allow-undefined` for `std.os.fchmod`. Details and the
reasons in `friction/playground.md`.

## Performance

- `emela.core.opt.ceval`: about 22 times slower per interpreter step than the Rust release build
  (100M fuel: 2.0 s in the oracle, about 44 s in the Blood test build). The interpreter was rewritten
  from recursion to an explicit stack because Blood's stack runs out at about 2,500 frames. Only compile
  time changes: what is folded depends on the fuel steps, not on time, and the fuel must stay at
  100,000,000 to match the oracle. Profile with `blood profile` before changing anything.
- `match move` that takes a child out of an enum cell copies the child (`friction/core.md`); the
  let chains of `emela.core` were rewritten around it (`Expr.take_lets`), other walks may still pay it.
- The tests that go through the C compiler are slow: the slowest take about 10 minutes, so the whole
  suite needs `--timeout 7200`.

## Notes

- `pkg/bfxhash` reproduces Rust's iteration order on aarch64 (8-byte hashbrown groups). On x86-64 Rust
  uses 16-byte groups and the order of "did you mean" candidates can differ; parity was checked on
  aarch64 only.
- A Blood checker issue was reported privately; restore its details in `friction/types.md` once it
  is fixed and public. Blood 0.0.21 refuses the program now, but `HostExports` still has to copy.
- Blood 0.0.21: `blood check` never finishes on a loop that reassigns a local borrowing a read
  parameter with a payload of itself (anomalyco/blood#3790). Nothing in the port has that shape.

## Cross-package refactorings proposed

The refactoring pass of milestone 1 kept every cross-package API unchanged; these were proposed and
not done. Details and callers are in `refactor/<area>.md`, which milestone 2 extended for the new
packages (`codegen_c`, `codegen_wasm`, `lsp`, `bwit_parser`, ...).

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
