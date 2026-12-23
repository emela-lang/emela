# emela.core

The port of `crates/emela-core`: the Core IR, its dump, typing and verifier, lowering from the
typed tree (HIR and `emela.types.ProgramTypes`), monomorphization, self tail call loopification,
the Core IR optimiser and the bundled Prelude, core and std sources.

The Rust crate re-exports its IR, `dump`, `Typer`, the builtin table, lowering, monomorphization
and the sources at its root; here they all live in the namespace `emela.core`. The Rust module
tree is kept as files (`lower/expr.rs` is `lower/expr.blood`, `opt/reduce/beta.rs` is
`opt/reduce/beta.blood`). Lowering's internals are one namespace, `emela.core.lower`, over its
files; monomorphization's are `emela.core.mono`; the passes keep their Rust paths
(`emela.core.opt.reduce.beta`).

## The public API that `emela-driver`, the backends and the LSP use

- Lowering (what `crates/emela-driver/src/frontend.rs`'s `lower_typed` calls; a copy of the
  driver's build path is `tests/js_parity/pipeline.blood`):
  `emela.core.lower(input, roots) -> Result<Lowered, Vec<LowerError>>` and
  `lower_with(input, roots, optimize: bool)`, with
  - `LowerInput { hir, types, modules, sources, entry, tests, paths, shown_paths, bundled_files,
    language }`. The Rust struct borrows; here the fields are `view`s of the caller's values:
    `hir: view emela.resolve.hir.Program`, `types: view emela.types.ProgramTypes`,
    `modules: view emela.resolve.ModuleMap`, `sources`, `paths` and `shown_paths:
    view emela.resolve.ArenaMap<ModuleId, str>` (the Rust `&Path` is a `str`),
    `tests: view Vec<DefId>`, `bundled_files: view Vec<(str, str)>` (pass
    `emela.core.bundled_files()`), `entry: Option<ModuleId>`, `language: Option<str>` (`"js"`,
    `"wasm"`, `"c"`).
  - `Roots` (`Exported`, `Public`, `Tests`, `All`), `Lowered { module, tests, stats }`,
    `LowerError` (`Unsupported { what, span }`, `MissingExternal { name, language, span }`,
    `MissingCoreFile { path, span }`, `SuspendingExport { name, span }`, `WasmExport { name, span }`,
    `HttpServiceOnC { span }`).
- Monomorphization: `monomorphize(m) -> Module`, `monomorphize_from(m, roots: [FnId]) ->
  (Module, Vec<Option<FnId>>)`, `monomorphize_traced(m, roots: [FnId]) -> Monomorphized { module,
  roots: Vec<FnId>, origins: Vec<Option<FnId>>, missing_impls: Vec<(str, str)> }`. The Rust
  `ArenaMap<FnId, FnId>` `origins` is a `Vec` indexed by the output function;
  `Monomorphized.origin(f) -> Option<FnId>` reads it. `emela.core.mono.exported(m)` gives the
  exported functions (the roots of a normal build).
- Sources: `PRELUDE`, `STD`, `core_sources() -> Vec<(str, str)>` (module name, text; Prelude
  first), `bundled_files() -> Vec<(str, str)>` (path under `lib/`, contents), `core_source(module)
  -> Option<str>`, `lib_dir(module) -> str`. The texts are constants in `sources_lib.blood`, written
  by `tools/embed.sh` from `crates/emela-core/lib/` (Blood has no `include_str!`);
  `sources_tests.blood` checks that they still equal the files. Run `tools/embed.sh` after the
  files change.
- The IR (`Module`, `Expr`, `Type`, `TypeId`, `FnId`, ...), `dump(m)`, `Typer`, `verify(m)`,
  `verify_monomorphic(m)`, `emela.core.tail.loopify(mut m)`, `emela.core.named`,
  `emela.core.build`, the builtin table (`Builtin`, `BuiltinInfo` with `scheme(cons)`, `Sig` with
  `to_ty(cons)`, `SigCons`), and the optimiser `emela.core.opt` (`run`, `run_with`, `Options`,
  `Rules`, `Stats`, `CoreFns`, `delta_after_monomorphization`).

## Differences from the Rust code

The observable output (the IR, its dump, the generated code of every backend) is the Rust crate's.
The shape follows Blood:

- Every Rust `&mut self` method of `Lowerer` is a companion `Lowerer.<name>(mut cx: Lowerer, ..)`
  over the files of `lower/`; the types more than one file uses are in `lower.blood`.
- Maps whose iteration order reaches the output are `fxmap.FxMap` (the Rust `FxHashMap` order on
  aarch64); maps only looked up are `std.Map`.
- Recursive walks call a one-line `priv` helper from the closure (a closure cannot call the
  function that passed it), and trees are edited by taking nodes out (`Expr.take`).

## Tests

```sh
blood test emela/core
```

The Rust unit tests are ported beside their modules (`lib_tests.blood` is `src/tests.rs`,
`sources_tests.blood`, `opt/**/*_tests.blood`, ...) and the integration tests of
`crates/emela-core/tests/` under `tests/` (`tests/support.blood` is `tests/support/mod.rs`:
parse, resolve, type check and lower from source). Snapshots are read from the Rust crate's
`.snap` files in place.

`tests/js_parity/` compares the JavaScript of the whole pipeline with the oracle `emela build
--target js`: `js_parity_tests.blood` over a fixed set of 18 programs (the oracle's `main.mjs` in
`expected/`), and `compare.py` over every program the oracle compiles to JS (the 187 programs of
`crates/emela-codegen-c/tests/programs/`, `crates/emela-driver/tests/programs/` and `examples/`,
every output file byte for byte; all identical):

```sh
python3 emela/core/tests/js_parity/compare.py            # the whole corpus
python3 emela/core/tests/js_parity/compare.py --update   # rewrite expected/ from the oracle
```
