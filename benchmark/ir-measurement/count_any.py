#!/usr/bin/env python3
"""Count Type::Any occurrences in Core dumps, overall and in hot (loop-containing) functions.
Type-token `any` only: excludes the identifier `List.any`."""
import re, sys
from pathlib import Path

ANY_RE = re.compile(r'(?<!\w)(?:-> any\b|: any(?=[,)])|\[any(?=[,\]])|, any(?=[,\]])|\(any\))')
FN_RE = re.compile(r'(?m)^((export )?(suspend )?(const )?fn )')

def analyze(path):
    text = Path(path).read_text()
    starts = [m.start() for m in FN_RE.finditer(text)]
    starts.append(len(text))
    fns = []
    for a, b in zip(starts, starts[1:]):
        chunk = text[a:b]
        name = chunk.splitlines()[0][:90]
        hot = ('loop(' in chunk) or ('recur(' in chunk)
        n = len(ANY_RE.findall(chunk))
        fns.append((name, hot, n))
    return fns

for path in sys.argv[1:]:
    fns = analyze(path)
    total = sum(n for _,_,n in fns)
    hot = [(nm,n) for nm,h,n in fns if h and n]
    print(f"{Path(path).name}: fns={len(fns)} any_total={total} hot_fns={sum(1 for _,h,_ in fns if h)} hot_fns_with_any={len(hot)}")
    for nm, n in hot[:15]:
        print(f"   HOT-ANY x{n}: {nm}")
    top = sorted(((n,nm) for nm,h,n in fns if n), reverse=True)[:8]
    for n, nm in top:
        print(f"   any x{n}: {nm}")
