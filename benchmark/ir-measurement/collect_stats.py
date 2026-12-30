#!/usr/bin/env python3
"""Collect IRMEASURE_STATS / dump lines per program build.
Usage: collect_stats.py <label> <target> [workers]
Programs: benchmark projects (3 + empty), codegen-c corpus (209), opt corpus (70), probes (4)."""
import json, os, re, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

WT = Path(os.environ.get("IR_MEASURE_WT", "."))  # repository root
EMELA = os.environ.get("IR_MEASURE_EMELA", "target/debug/emela")
OUT = Path(os.environ.get("IR_MEASURE_OUT", "ir-measurement-results")); OUT.mkdir(parents=True, exist_ok=True)
DUMPS = OUT / "dumps"; DUMPS.mkdir(exist_ok=True)

def programs():
    out = []
    for p in ["n-body", "fannkuch-redux", "binary-trees", "empty"]:
        out.append((f"bench-{p}", WT/"benchmark/problems"/p/"emela"))
    for f in sorted((WT/"crates/emela-codegen-c/tests/programs").glob("*.emel")):
        out.append((f"codegen-{f.stem}", f))
    for f in sorted((WT/"crates/emela-driver/tests/programs/opt").glob("*.emel")):
        out.append((f"opt-{f.stem}", f))
    for f in sorted(Path(os.environ.get("IR_MEASURE_PROBES", WT / "benchmark" / "ir-measurement" / "probes")).glob("probe_*.emel")):
        out.append((f"probe-{f.stem}", f))
    return out

def build_one(job):
    name, path, target = job
    outdir = OUT/f"stats-{target}"/name; outdir.mkdir(parents=True, exist_ok=True)
    dump = DUMPS/f"{name}-{target}.core.txt"
    env = dict(os.environ, IRMEASURE_STATS="1", IRMEASURE_DUMP_CORE=str(dump))
    d = subprocess.run([EMELA, "build", "--target", target, "--out-dir", str(outdir), str(path)],
                       capture_output=True, text=True, env=env)
    lines = [l for l in d.stderr.splitlines() if l.startswith("IRMEASURE")]
    art = outdir/("main.wasm" if target=="wasm" else "main.mjs")
    return name, {"rc": d.returncode, "bytes": art.stat().st_size if art.exists() else None,
                  "stats_lines": lines,
                  "err_tail": (d.stderr.strip().splitlines() or [""])[-1][:200] if d.returncode else ""}

def main():
    label = sys.argv[1]; target = sys.argv[2]; workers = int(sys.argv[3]) if len(sys.argv)>3 else 4
    jobs = [(n, p, target) for n, p in programs()]
    with ThreadPoolExecutor(max_workers=workers) as ex:
        res = dict(ex.map(build_one, jobs))
    path = OUT/f"stats-{label}-{target}.json"
    path.write_text(json.dumps(res, indent=1)+"\n")
    ok = sum(1 for v in res.values() if v["rc"]==0)
    print(f"{label} {target}: {ok}/{len(res)} built -> {path}", flush=True)

if __name__ == "__main__":
    main()
