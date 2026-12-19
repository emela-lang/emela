#!/bin/sh
# Builds a Calyx version and puts it in the checkout of js-framework-benchmark
# (`jfb/frameworks/keyed/<name>`), where the server and the runner find it.
#
#   ./build-calyx.sh [name] [source]
#
# source: `calyx` (default; the library of `examples/calyx`) or `calyx-loop` (that of
# `examples/calyx-loop`). name: `<source>` by default; a second name keeps an older build beside
# the new one, to measure both in one run (`./build-calyx.sh calyx-base`).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
emela=${EMELA:-$here/../../../target/debug/emela}
source=${2:-calyx}
name=${1:-$source}
# The library is copied, not linked: the build copies only the host modules that are in the project.
cp "$here/../examples/$source/"*.emel "$here/../examples/$source/dom.mjs" "$here/$source/"
(cd "$here/$source" && "$emela" build main.emelx)
out=$here/jfb/frameworks/keyed/$name
mkdir -p "$out/target/emela/js"
cp "$here/$source/index.html" "$here/$source/package-lock.json" "$out/"
sed "s/js-framework-benchmark-calyx/js-framework-benchmark-$name/" "$here/calyx/package.json" >"$out/package.json"
cp -R "$here/$source/target/emela/js/" "$out/target/emela/js/"
