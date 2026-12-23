#!/usr/bin/env python3
"""Writes `pending_core_sources.blood`: the bundled core and std sources that
`crates/emela-core/src/sources.rs` pulls in with `include_str!`, in its order (Prelude first).

A stand-in until `emela.core` ports `sources.rs`; the driver then reads `emela.core.core_sources()`
and this file goes.

Usage (from anywhere): python3 bloody/emela/driver/tools/embed_core.py
"""
import os
import re

here = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
crate = os.path.normpath(os.path.join(here, "../../../crates/emela-core"))
rs = open(os.path.join(crate, "src/sources.rs")).read()
block = rs[rs.index("const SOURCES"):rs.index("const HOST_FILES")]
pairs = re.findall(r'\(\s*(PRELUDE|"[^"]+"),\s*include_str!\("\.\./lib/([^"]+)"\),?\s*\)', block)
out = [
    "/// The bundled core and std sources of `crates/emela-core/src/sources.rs`, verbatim, written by",
    "/// `tools/embed_core.py`: a stand-in until `emela.core` ports `sources.rs`.",
    "namespace emela.driver",
    "",
    "/// (module name, source) pairs, Prelude first (`emela_core::core_sources()`).",
    "pub fn pending_core_sources() -> Vec<(str, str)> {",
    "    let out: Vec<(str, str)> = []",
]
for name, path in pairs:
    module = "Prelude" if name == "PRELUDE" else name.strip('"')
    text = open(os.path.join(crate, "lib", path)).read()
    hashes = "#"
    while ('"' + hashes) in text:
        hashes += "#"
    out.append(f'    out.push(("{module}", r{hashes}"{text}"{hashes}))')
out.append("    out")
out.append("}")
open(os.path.join(here, "pending_core_sources.blood"), "w").write("\n".join(out) + "\n")
print(f"{len(pairs)} sources")
