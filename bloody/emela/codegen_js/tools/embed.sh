#!/bin/sh
# Writes the Blood files that embed the JS sources of crates/emela-codegen-js/src, the files the
# Rust crate pulls in with `include_str!`: runtime.mjs, serve.mjs and test_runner.mjs. Each
# becomes a raw string constant, verbatim (`r##"..."##`, so `$` and `"#` need no escaping).
# `embed_tests.blood` checks that the constants still equal the files.
#
# Usage (from anywhere): bloody/emela/codegen_js/tools/embed.sh
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
src=$(cd "$here/../../../crates/emela-codegen-js/src" && pwd)

embed() {
    file=$1
    out=$2
    name=$3
    doc=$4
    if grep -q '"##' "$src/$file"; then
        echo "$file contains \"##; use more #s" >&2
        exit 1
    fi
    {
        echo "/// \`crates/emela-codegen-js/src/$file\`, verbatim, written by \`tools/embed.sh\` (the Rust crate's"
        echo "/// \`include_str!\`)."
        echo "namespace emela.codegen_js"
        echo ""
        echo "/// $doc"
        printf 'pub const %s: str = r##"' "$name"
        cat "$src/$file"
        echo '"##'
    } > "$here/$out"
}

embed runtime.mjs runtime_mjs.blood RUNTIME "The JS runtime source (an ES module)."
embed serve.mjs serve_mjs.blood SERVE "The server of an HTTP service (\`[target.js.module]\`): listens with node:http and passes each request to the \`fetch\` of the default export of \`main.mjs\`."
embed test_runner.mjs test_runner_mjs.blood TEST_RUNNER "The test runner source (an ES module), embedded in the entry module."
