#!/usr/bin/env python3
"""Writes `emit/runtime/text/unicode_tables.blood` from the Rust crate's generated
`src/emit/runtime/text/unicode_tables.rs` (itself written by `scripts/gen-unicode-tables.py` from
`data/unicode/17.0.0/`), so the two hold the same classes and ranges.

Usage (from anywhere): python3 bloody/emela/codegen_wasm/tools/gen_unicode_tables.py
"""

import re
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
SRC = HERE.parent.parent.parent / "crates/emela-codegen-wasm/src/emit/runtime/text/unicode_tables.rs"
OUT = HERE / "emit/runtime/text/unicode_tables.blood"

text = SRC.read_text()
out = []
for line in text.splitlines():
    if line.startswith("//!"):
        out.append("///" + line[3:])
out.append("///")
out.append("/// Written by `tools/gen_unicode_tables.py` from the Rust `unicode_tables.rs`.")
out.append("namespace emela.codegen_wasm.emit.runtime.text.unicode_tables")

lines = text.splitlines()
i = 0
while i < len(lines):
    line = lines[i]
    m = re.match(r"^pub\(super\) const (\w+): u8 = (\d+);$", line)
    if m:
        out.append(f"pub const {m.group(1)}: u8 = {m.group(2)}")
        i += 1
        continue
    m = re.match(r"^pub\(super\) const (\w+): &\[\(u32, u32, u8\)\] = &\[$", line)
    if m:
        name = m.group(1)
        entries = []
        i += 1
        while lines[i] != "];":
            e = re.match(r"^    \((0x[0-9A-F]+), (0x[0-9A-F]+), (\w+)\),$", lines[i])
            assert e, lines[i]
            entries.append(f"    ({e.group(1)}, {e.group(2)}, {e.group(3)})")
            i += 1
        out.append(f"pub const {name}: [(u32, u32, u8); {len(entries)}] = [")
        out.append(",\n".join(entries))
        out.append("]")
        i += 1
        continue
    if line.startswith("//!"):
        pass
    elif line.startswith("//"):
        out.append(line)
    elif line == "":
        if out[-1] != "":
            out.append("")
    else:
        raise SystemExit(f"unexpected line: {line}")
    i += 1

OUT.write_text("\n".join(out).rstrip() + "\n")
print(f"wrote {OUT}")
