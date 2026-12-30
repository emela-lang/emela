#!/usr/bin/env python3
"""IR optimisation measurement. Builds benchmarks + corpus, records sizes,
build times, and interleaved runtime medians at max size. Deterministic outputs are JSON."""
import json, os, random, statistics, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

WT = Path(os.environ.get("IR_MEASURE_WT", "."))  # repository root
OUT = Path(os.environ.get("IR_MEASURE_OUT", "ir-measurement-results")); OUT.mkdir(parents=True, exist_ok=True)
EMELA = os.environ.get("IR_MEASURE_EMELA", "target/debug/emela")
CC = "cc"
CPU = "-march=native"
VARIANTS = {
    "c": ["-std=c11", "-O2", "-ffp-contract=off", "-fno-strict-aliasing", "-pthread"],
    "c-o3-strict": ["-std=c11", "-O3", CPU, "-ffp-contract=off", "-fno-strict-aliasing", "-pthread"],
    "c-fast": ["-std=c11", "-O3", CPU],
}
PROBLEMS = {
    "n-body": 2_000_000,
    "fannkuch-redux": 10,
    "binary-trees": 16,
    "empty": 0,
}
def run_timed(cmd):
    with tempfile.TemporaryFile() as f:
        t0 = time.perf_counter()
        p = subprocess.Popen(cmd, stdout=f, stderr=subprocess.PIPE)
        _, status, usage = os.wait4(p.pid, 0)
        wall = time.perf_counter() - t0
        rc = os.waitstatus_to_exitcode(status)
        err = p.stderr.read().decode(errors="replace") if p.stderr else ""
        f.seek(0); text = f.read().decode(errors="replace")
    return rc, text, wall, usage.ru_utime + usage.ru_stime, err

def build_timed(cmd):
    t0 = time.perf_counter()
    d = subprocess.run(cmd, capture_output=True, text=True)
    return time.perf_counter() - t0, d.returncode, (d.stderr or d.stdout)[-500:]

def artifact_bytes(p):
    p = Path(p)
    return p.stat().st_size if p.exists() else None

def main():
    mode = sys.argv[1] if len(sys.argv) > 1 else "all"
    data = {"env": {}, "builds": {}, "runtime": {}}
    # environment
    for name, cmd in [("emela", [EMELA, "--version"]), ("cc", [CC, "--version"]),
                      ("node", ["node", "--version"]), ("wasmtime", ["wasmtime", "--version"])]:
        d = subprocess.run(cmd, capture_output=True, text=True)
        data["env"][name] = (d.stdout or d.stderr).strip().splitlines()[0] if (d.stdout or d.stderr) else "missing"
    data["env"]["loadavg"] = Path("/proc/loadavg").read_text().strip()
    data["env"]["cpu"] = [l.split(":",1)[1].strip() for l in Path("/proc/cpuinfo").read_text().splitlines() if l.startswith("model name")][0]
    data["env"]["base"] = subprocess.run(["git","-C",str(WT),"rev-parse","HEAD"],capture_output=True,text=True).stdout.strip()
    data["env"]["branch"] = subprocess.run(["git","-C",str(WT),"branch","--show-current"],capture_output=True,text=True).stdout.strip()

    bdir = OUT / "bench-build"; bdir.mkdir(exist_ok=True)
    cmds = {}  # (problem, lang) -> run command list (without size)
    if mode in ("all", "builds"):
        for problem in PROBLEMS:
            data["builds"][problem] = {}
            src = WT / "benchmark/problems" / problem
            for lang, flags in VARIANTS.items():
                art = bdir / f"{problem}-{lang}" / "main"; art.parent.mkdir(parents=True, exist_ok=True)
                secs, rc, err = build_timed([CC, *flags, str(src/"c/main.c"), "-o", str(art), "-lm"])
                data["builds"][problem][lang] = {"build_s": secs, "bytes": artifact_bytes(art), "rc": rc, "err": err if rc else ""}
                if rc == 0: cmds[(problem, lang)] = [str(art)]
            # handwritten JS
            data["builds"][problem]["js"] = {"build_s": None, "bytes": artifact_bytes(src/"js/main.mjs"), "rc": 0}
            cmds[(problem, "js")] = ["node", str(src/"js/main.mjs")]
            for target, artname in [("native","main"), ("js","main.mjs"), ("wasm","main.wasm")]:
                lang = f"emela-{target}"; out = bdir / f"{problem}-{lang}"; out.mkdir(parents=True, exist_ok=True)
                secs, rc, err = build_timed([EMELA, "build", "--target", target, "--out-dir", str(out), str(src/"emela")])
                art = out / artname
                rec = {"build_s": secs, "bytes": artifact_bytes(art), "rc": rc, "err": err if rc else ""}
                if target == "native" and art.exists(): rec["main_c_bytes"] = artifact_bytes(out/"main.c")
                if target == "js" and art.exists(): rec["main_mjs_bytes"] = artifact_bytes(art)
                data["builds"][problem][lang] = rec
                if rc == 0:
                    cmds[(problem, lang)] = {"native": [str(art)], "js": ["node", str(art)],
                                            "wasm": ["wasmtime", "run", "-S", "p3=y", str(art)]}[target]
            print(f"built {problem}", flush=True)

    if mode in ("all", "runtime"):
        if not cmds:  # rebuild command table from existing artifacts
            for problem in PROBLEMS:
                src = WT / "benchmark/problems" / problem
                for lang in VARIANTS:
                    art = bdir / f"{problem}-{lang}" / "main"
                    if art.exists(): cmds[(problem, lang)] = [str(art)]
                cmds[(problem, "js")] = ["node", str(src/"js/main.mjs")]
                for target, artname in [("native","main"), ("js","main.mjs"), ("wasm","main.wasm")]:
                    art = bdir / f"{problem}-emela-{target}" / artname
                    if art.exists():
                        cmds[(problem, f"emela-{target}")] = {"native": [str(art)], "js": ["node", str(art)],
                            "wasm": ["wasmtime", "run", "-S", "p3=y", str(art)]}[target]
        rounds = 5
        jobs = [(p, lang) for (p, lang) in cmds if p in PROBLEMS]
        samples = {}
        expected = {}
        mismatches = {}
        valid_jobs = []
        # warmup + output check at max size
        for problem, lang in jobs:
            size = PROBLEMS[problem]
            rc, text, wall, cpu_s, err = run_timed([*cmds[(problem, lang)], str(size)] if problem != "empty" else cmds[(problem, lang)])
            if rc != 0:
                print(f"CHECKFAIL {problem} {lang} rc={rc} {err[:200]}", flush=True)
                mismatches.setdefault(problem, {})[lang] = f"rc={rc}"
                continue
            expected.setdefault(problem, text)
            if text != expected[problem]:
                print(f"OUTPUT-DIFF {problem} {lang}", flush=True)
                mismatches.setdefault(problem, {})[lang] = "output_diff"
                continue
            valid_jobs.append((problem, lang))
        rng = random.Random(20261229)
        for r in range(rounds):
            order = list(valid_jobs); rng.shuffle(order)
            for problem, lang in order:
                if lang in mismatches.get(problem, {}):
                    continue
                size = PROBLEMS[problem]
                cmd = [*cmds[(problem, lang)], str(size)] if problem != "empty" else cmds[(problem, lang)]
                rc, text, wall, cpu_s, err = run_timed(cmd)
                if rc != 0:
                    print(f"RUNFAIL {problem} {lang} {err[:200]}", flush=True)
                    mismatches.setdefault(problem, {})[lang] = f"rc={rc}"
                    samples.pop((problem, lang), None)
                    continue
                if text != expected[problem]:
                    print(f"OUTPUT-DIFF {problem} {lang}", flush=True)
                    mismatches.setdefault(problem, {})[lang] = "output_diff"
                    samples.pop((problem, lang), None)
                    continue
                samples.setdefault((problem, lang), []).append({"wall": wall, "cpu": cpu_s})
            print(f"round {r+1}/{rounds} load={Path('/proc/loadavg').read_text().strip()}", flush=True)
        if mismatches:
            data["mismatches"] = mismatches
        for (problem, lang), ss in sorted(samples.items()):
            data["runtime"].setdefault(problem, {})[lang] = {
                "wall_median": statistics.median(s["wall"] for s in ss),
                "wall_min": min(s["wall"] for s in ss),
                "cpu_median": statistics.median(s["cpu"] for s in ss),
                "n": len(ss), "samples_wall": [round(s["wall"],4) for s in ss]}

    if mode in ("all", "corpus"):
        def build_one(args):
            name, path, target = args
            out = OUT / f"corpus-{target}" / name; out.mkdir(parents=True, exist_ok=True)
            env = dict(os.environ)
            d = subprocess.run([EMELA, "build", "--target", target, "--out-dir", str(out), str(path)],
                               capture_output=True, text=True, env=env)
            art = out / ("main.wasm" if target == "wasm" else "main.mjs")
            return name, {"rc": d.returncode, "bytes": artifact_bytes(art),
                          "err": (d.stderr or d.stdout).strip().splitlines()[-1][:200] if d.returncode else ""}
        corpus = {}
        for label, d in [("codegen-c", WT/"crates/emela-codegen-c/tests/programs"),
                         ("opt", WT/"crates/emela-driver/tests/programs/opt")]:
            files = sorted(d.glob("*.emel"))
            for target in ["wasm", "js"]:
                jobs = [(f.stem, f, target) for f in files]
                with ThreadPoolExecutor(max_workers=4) as ex:
                    res = dict(ex.map(build_one, jobs))
                corpus[f"{label}-{target}"] = res
                ok = sum(1 for v in res.values() if v["rc"] == 0)
                print(f"corpus {label} {target}: {ok}/{len(res)} built", flush=True)
        data["corpus"] = corpus

    outname = f"ir-measurement-{mode}.json"
    (OUT/outname).write_text(json.dumps(data, indent=1)+"\n")
    print("wrote", OUT/outname)

if __name__ == "__main__":
    main()
