#!/bin/sh
# Builds the Calyx version (`calyx/`) and puts it in the checkout of js-framework-benchmark
# (`jfb/frameworks/keyed/calyx`), where the server and the runner find it.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
emela=${EMELA:-$here/../../../target/debug/emela}
# The library is copied, not linked: the build copies only the host modules that are in the project.
cp "$here/../examples/calyx/calyx.emel" "$here/../examples/calyx/dom.mjs" "$here/calyx/"
(cd "$here/calyx" && "$emela" build main.emelx)
out=$here/jfb/frameworks/keyed/calyx
mkdir -p "$out/target/emela/js"
cp "$here/calyx/index.html" "$here/calyx/package.json" "$here/calyx/package-lock.json" "$out/"
cp -R "$here/calyx/target/emela/js/" "$out/target/emela/js/"
