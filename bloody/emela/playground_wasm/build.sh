#!/bin/sh
# Builds the playground for the browser into DIR (default: target/playground-web, from bloody/):
# the Wasm module as `emela_playground_bg.wasm` and the JS side as `emela_playground.js`, the
# names `crates/emela-playground/smoke.mjs` loads:
#
#   sh emela/playground_wasm/build.sh && node ../crates/emela-playground/smoke.mjs target/playground-web
#
# Needs a Clang with the wasm32 backend (`BLOOD_CC`) and `wasm-ld` (`BLOOD_WASM_LD`); Apple's
# Clang has no wasm32 backend. A release build links ThinLTO bitcode of Blood's LLVM, which needs
# a `wasm-ld` at least as new; a dev build (the default here, `BUILD=--release` to change it)
# links objects and takes any `wasm-ld`.
set -eu
dir=${1:-target/playground-web}
here=$(dirname "$0")
mkdir -p "$dir"
blood build emela/playground_wasm ${BUILD:---dev} --emit cdylib --target wasm32-unknown-unknown -o "$dir/emela_playground_bg.wasm"
cp "$here/emela_playground.js" "$dir/emela_playground.js"
