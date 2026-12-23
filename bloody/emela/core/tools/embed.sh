#!/bin/sh
# Writes `sources_lib.blood`, which embeds the bundled sources under crates/emela-core/lib/: the
# `.emel` files of core and std and the host files (`.mjs`, `.c`) their `@external`s point to, the
# files `sources.rs` pulls in with `include_str!`. Each file becomes a raw string constant, verbatim
# (`r##"..."##`, so `$` and `"#` need no escaping), and `core_sources()` / `bundled_files()` list
# them in the order of the Rust `SOURCES` and `HOST_FILES`. `sources_tests.blood` checks that the
# constants still equal the files and that every host file under `lib/` is listed.
#
# Usage (from anywhere): bloody/emela/core/tools/embed.sh
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
lib=$(cd "$here/../../../crates/emela-core/lib" && pwd)
out="$here/sources_lib.blood"

# The Rust `SOURCES`, in order: module name and path under lib/.
sources='Prelude core/prelude.emel
List core/list.emel
Option core/option.emel
Result core/result.emel
String core/string.emel
Int core/int.emel
Int64 core/int64.emel
UInt8 core/uint8.emel
UInt core/uint.emel
UInt64 core/uint64.emel
Float core/float.emel
Bool core/bool.emel
Std.Array std/array.emel
Std.Bytes std/bytes.emel
Std.Duration std/duration.emel
Std.Instant std/instant.emel
Std.Map std/map.emel
Std.Set std/set.emel
Std.Dynamic.Number std/dynamic/number.emel
Std.Dynamic std/dynamic.emel
Std.Shape std/shape.emel
Std.Dynamic.Presence std/dynamic/presence.emel
Std.Json std/json.emel
Std.State std/state.emel
Std.Console std/console.emel
Std.Process std/process.emel
Std.Random std/random.emel
Std.Env std/env.emel
Std.Clock std/clock.emel
Std.Http.Request std/http/request.emel
Std.Http.Response std/http/response.emel
Std.Http std/http.emel
Std.Path std/path.emel
Std.FileSystem std/file_system.emel
Std.Tcp std/tcp.emel
Std.Platform std/platform.emel
Std.Cause std/cause.emel
Std.Deferred std/deferred.emel
Std.Semaphore std/semaphore.emel
Std.Queue std/queue.emel
Std.Exit std/exit.emel
Std.Task std/task.emel'

# The Rust `HOST_FILES`, in order: paths under lib/.
host_files='std/random.mjs
std/env.mjs
std/console.mjs
std/process.mjs
std/clock.mjs
std/http.mjs
std/file_system.mjs
std/tcp.mjs
std/console.c
std/random.c
std/env.c
std/process.c
std/clock.c
std/file_system.c
std/tcp.c'

# The constant's name: the path in upper case, `/` and `.` as `_` (`core/list.emel` is
# `CORE_LIST_EMEL`).
const_name() {
    echo "$1" | tr 'a-z/.' 'A-Z__'
}

embed() {
    path=$1
    if grep -q '"##' "$lib/$path"; then
        echo "$path contains \"##; use more #s" >&2
        exit 1
    fi
    echo ""
    echo "/// \`crates/emela-core/lib/$path\`."
    printf 'pub const %s: str = r##"' "$(const_name "$path")"
    cat "$lib/$path"
    echo '"##'
}

{
    echo "/// The bundled sources under \`crates/emela-core/lib/\`, verbatim, written by \`tools/embed.sh\` (the"
    echo "/// Rust crate's \`include_str!\` in \`sources.rs\`). Do not edit by hand."
    echo "namespace emela.core.sources"
    echo "$sources" | while read -r module path; do
        embed "$path"
    done
    echo "$host_files" | while read -r path; do
        embed "$path"
    done
    echo ""
    echo "namespace emela.core"
    echo ""
    echo "/// The bundled sources as (module name, source) pairs, Prelude first. core (\`lib/core/\`, short"
    echo "/// names usable without import) comes before std (\`lib/std/\`, under \`Std\`)."
    echo "pub fn core_sources() -> Vec<(str, str)> {"
    echo "    ["
    echo "$sources" | while read -r module path; do
        echo "        (\"$module\", emela.core.sources.$(const_name "$path")),"
    done
    echo "    ]"
    echo "}"
    echo ""
    echo "/// The bundled host files as (path relative to \`lib/\`, contents) pairs: the files that"
    echo "/// \`@external(js, \"./x.mjs\", …)\` and \`@external(c, \"./x.c\", …)\` in bundled sources point to."
    echo "pub fn bundled_files() -> Vec<(str, str)> {"
    echo "    ["
    echo "$host_files" | while read -r path; do
        echo "        (\"$path\", emela.core.sources.$(const_name "$path")),"
    done
    echo "    ]"
    echo "}"
} > "$out"
