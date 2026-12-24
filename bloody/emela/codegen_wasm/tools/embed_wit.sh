#!/bin/sh
# Writes `wit.blood`, which embeds the WIT files of crates/emela-codegen-wasm/wit that the Rust
# crate's `component.rs` pulls in with `include_str!`. Each becomes a raw string constant, verbatim
# (`r##"..."##`, so `$` and `"#` need no escaping). `component_tests.blood` checks that the
# constants still equal the files.
#
# Usage (from anywhere): bloody/emela/codegen_wasm/tools/embed_wit.sh
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
src=$(cd "$here/../../../crates/emela-codegen-wasm/wit" && pwd)
out="$here/wit.blood"

{
    echo "/// The WIT files of \`crates/emela-codegen-wasm/wit\`, verbatim, written by \`tools/embed_wit.sh\` (the"
    echo "/// Rust crate's \`include_str!\` in \`component.rs\`)."
    echo "namespace emela.codegen_wasm.component"
} > "$out"

embed() {
    file=$1
    name=$2
    if grep -q '"##' "$src/$file"; then
        echo "$file contains \"##; use more #s" >&2
        exit 1
    fi
    {
        echo ""
        echo "/// \`wit/$file\`."
        printf 'pub const %s: str = r##"' "$name"
        cat "$src/$file"
        echo '"##'
    } >> "$out"
}

embed deps/random.wit RANDOM
embed deps/clocks.wit CLOCKS
embed deps/sockets.wit SOCKETS
embed deps/filesystem.wit FILESYSTEM
embed deps/cli.wit CLI
embed deps/http.wit HTTP
embed emela.wit WORLD
embed service.wit SERVICE_WORLD
