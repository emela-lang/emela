# emela.playground_wasm

`emela.playground` as a `wasm32-unknown-unknown` module for the browser, with the JS API that
`wasm-bindgen` generates for `crates/emela-playground` (`initSync`, the default `init`, `check`,
`format`, `compile`, `LspSession`). `crates/emela-playground/smoke.mjs` runs against it unchanged.

```sh
export BLOOD_CC=/path/to/clang          # a Clang with the wasm32 backend (not Apple's)
export BLOOD_WASM_LD=/path/to/wasm-ld
sh emela/playground_wasm/build.sh       # into target/playground-web
node ../crates/emela-playground/smoke.mjs target/playground-web
```

## Files

| File | What |
|---|---|
| `abi.blood` | The exports: `emela_playground_check`, `_format`, `_compile`, `_lsp_new`, `_lsp_send`, `_lsp_free` |
| `emela_playground.js` | The JS side, with the API of the wasm-bindgen glue |
| `build.sh` | Builds the module as `emela_playground_bg.wasm` next to `emela_playground.js` |

## The ABI

Text crosses as UTF-8 `(ptr, len)`; the caller allocates with the module's `blood_alloc` and
frees with `blood_free`. A function that answers text writes `min(len, cap)` bytes into the
caller's `(out, cap)` and returns the whole length; `emela_playground.js` calls again with a
buffer of that length when it was too short. An `LspSession` is a `u64` handle from `std.hot`'s
registry; a call with a handle that is not live answers `-1`.

## Limits

- The module imports `env.fchmod`, which Blood 0.0.21 links along with `std.hot` and which is
  never called; the package links with `--allow-undefined`, and `emela_playground.js` provides a
  stub that throws. Because `Link` has no field for Wasm alone, the flag reaches native links
  too, so this package has no native build and no Blood tests (see `../../friction/playground.md`).
- A release build needs a `wasm-ld` that reads the LLVM 23 bitcode of Blood's ThinLTO; with an
  older one, build `--dev` (the default of `build.sh`; `BUILD=--release` to change it). The dev
  module is about 11 MB.

