#!/usr/bin/env python3
"""Count residual patterns in final Core dumps (after after_monomorphization)."""
import re, sys
from collections import Counter
from pathlib import Path

FN_RE = re.compile(r'(?m)^((export )?(suspend )?(const )?fn )')
PATTERNS = {
    "indirect_call": re.compile(r'\(\w+%\d+\)\('),
    "array_size": re.compile(r'@Std\.Array\.size'),
    "array_get": re.compile(r'(?:@Std\.Array\.get|@\$Array\.get)(?=[\[(])'),
    "array_get_or": re.compile(r'(?:@Std\.Array\.get_or|@\$Array\.get_or)(?=[\[(])'),
    "load_unchecked": re.compile(r'load_unchecked'),
    "bounds_if": re.compile(r'\(\w+%\d+ >=\[Int\] 0\) &&\[Bool\]'),
    "loop": re.compile(r'\bloop\('),
}
def chunks(text):
    starts=[m.start() for m in FN_RE.finditer(text)]+[len(text)]
    return [text[a:b] for a,b in zip(starts,starts[1:])]

tot=Counter(); hot=Counter(); per_file_hot=[]
for path in sys.argv[1:]:
    text=Path(path).read_text()
    fh=Counter()
    for ch in chunks(text):
        is_hot = bool(PATTERNS["loop"].search(ch))
        for k,rx in PATTERNS.items():
            n=len(rx.findall(ch)); tot[k]+=n
            if is_hot: hot[k]+=n; fh[k]+=n
    per_file_hot.append((Path(path).name, fh))
print("totals all fns:", dict(tot))
print("totals hot (loop-containing) fns:", dict(hot))
print("\ntop files by indirect_call in hot fns:")
for name,fh in sorted(per_file_hot, key=lambda x:-x[1]["indirect_call"])[:10]:
    print(f"  {name}: indirect={fh['indirect_call']} array_size={fh['array_size']} array_get={fh['array_get']} bounds_if={fh['bounds_if']}")
print("\ntop files by array_get in hot fns:")
for name,fh in sorted(per_file_hot, key=lambda x:-x[1]["array_get"])[:10]:
    if fh["array_get"]: print(f"  {name}: array_get={fh['array_get']} indirect={fh['indirect_call']}")
print("\ntop files by array_size in hot fns:")
for name,fh in sorted(per_file_hot, key=lambda x:-x[1]["array_size"])[:10]:
    print(f"  {name}: array_size={fh['array_size']}")
