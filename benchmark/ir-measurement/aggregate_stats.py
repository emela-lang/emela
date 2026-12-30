#!/usr/bin/env python3
"""Aggregate IRMEASURE stats lines from a stats-*.json (collect_stats.py output)."""
import json, re, sys
from collections import Counter, defaultdict

def load(p):
    return json.load(open(p))

def aggregate(path):
    d = load(path)
    core_app, core_deopt = Counter(), Counter()
    fusion_app = [0]*19
    lir_app, lir_deopt = Counter(), Counter()
    mono = Counter()
    per_prog = {}
    for name, rec in d.items():
        pa, pd = Counter(), Counter()
        for line in rec.get("stats_lines", []):
            m = re.match(r"IRMEASURE core (\S+) applied=(\d+) deopt=(\d+)$", line)
            if m:
                rule, a, de = m.group(1), int(m.group(2)), int(m.group(3))
                core_app[rule]+=a; core_deopt[rule]+=de; pa[rule]+=a; pd[rule]+=de; continue
            m = re.match(r"IRMEASURE core fusion-stats \[([0-9, ]+)\]$", line)
            if m:
                # cumulative within sweep; use max per program later - approximate by taking last
                vals=[int(x) for x in m.group(1).split(",")]
                per_prog.setdefault(name,{})["fusion_last"]=vals; continue
            m = re.match(r"IRMEASURE core elementwise applied=(\d+) deopt=(\d+) flatten=(\d+) project=(\d+) copy=(\d+) dead=(\d+) in_range=(\d+) array_compose=(\d+)$", line)
            if m:
                for k,v in zip(["flatten","project","copy","dead","in_range","array_compose"], m.groups()[2:]):
                    mono[k]+=int(v)
                mono["elementwise_deopt"]+=int(m.group(2)); continue
            m = re.match(r"IRMEASURE lir-(flow|mid|heap) Stats \{ (.+) \}$", line)
            if m:
                for fm in re.finditer(r"(\w+): (\d+)", m.group(2)):
                    f, v = fm.group(1), int(fm.group(2))
                    if f.endswith("deopt") or f.endswith("deopts"):
                        lir_deopt[f]+=v
                    else:
                        lir_app[f]+=v
        per_prog.setdefault(name,{})["core_applied"]=dict(pa)
        per_prog.setdefault(name,{})["core_deopt"]=dict(pd)
    # fusion per-law: sum of last-sweep cumulative is wrong; instead sum increments is unavailable.
    # Report per-program max sweep values summed as upper bound via "last" is cumulative within
    # final sweep only. We therefore also recompute from fusion-stats lines: take per-program
    # sum over sweeps of (last - previous)... simpler: store all lines again.
    return core_app, core_deopt, lir_app, lir_deopt, mono, per_prog

if __name__ == "__main__":
    for path in sys.argv[1:]:
        d = load(path)
        core_app, core_deopt, lir_app, lir_deopt, mono, per_prog = aggregate(path)
        print(f"== {path} programs={len(d)} built={sum(1 for r in d.values() if r['rc']==0)}")
        print("-- Core applied by rule (sum over programs x sweeps):")
        for k,v in core_app.most_common(): print(f"   {k:18s} {v}")
        print("-- Core deopt by rule (ranked):")
        for k,v in core_deopt.most_common(): print(f"   {k:18s} {v}")
        print("-- elementwise counters:", dict(mono))
        print("-- LIR applied:")
        for k,v in lir_app.most_common(): print(f"   {k:24s} {v}")
        print("-- LIR deopt:")
        for k,v in lir_deopt.most_common(): print(f"   {k:24s} {v}")
        # programs where a deopt-heavy rule deopts
        hot = Counter()
        for name, pp in per_prog.items():
            for rule, dv in pp.get("core_deopt",{}).items():
                if dv: hot[rule]+=1
        print("-- programs with deopt>0 by rule:", dict(hot.most_common()))
