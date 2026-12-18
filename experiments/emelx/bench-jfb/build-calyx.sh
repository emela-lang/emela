#!/bin/sh
# Builds the Calyx version (`calyx/`) and puts it in the checkout of js-framework-benchmark
# (`jfb/frameworks/keyed/<name>`, `calyx` by default), where the server and the runner find it.
# A second name keeps an older build beside the new one, to measure both in one run:
# `./build-calyx.sh calyx-base`.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
emela=${EMELA:-$here/../../../target/debug/emela}
# The library is copied, not linked: the build copies only the host modules that are in the project.
cp "$here/../examples/calyx/calyx.emel" "$here/../examples/calyx/dom.mjs" "$here/calyx/"
(cd "$here/calyx" && "$emela" build main.emelx)
name=${1:-calyx}
out=$here/jfb/frameworks/keyed/$name
mkdir -p "$out/target/emela/js"
cp "$here/calyx/index.html" "$here/calyx/package-lock.json" "$out/"
sed "s/js-framework-benchmark-calyx/js-framework-benchmark-$name/" "$here/calyx/package.json" >"$out/package.json"
cp -R "$here/calyx/target/emela/js/" "$out/target/emela/js/"
