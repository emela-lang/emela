#!/usr/bin/env python3
"""Builds every implementation, checks that the outputs agree, and measures them in random order.

    ./run.py                      all problems, 5 rounds
    ./run.py --rounds 3 n-body    a quick look at one problem
"""
import argparse, json, os, platform, random, shutil, statistics, subprocess, sys, tempfile, time
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parent
BUILD = ROOT / "build"
CC = os.environ.get("EMELA_CC", "").strip() or "cc"
WASMTIME = os.environ.get("EMELA_WASMTIME") or "wasmtime"
# The flags `emela build --target native` gives the C compiler (CC_FLAGS of emela-driver).
C_FLAGS = ["-std=c11", "-O2", "-ffp-contract=off", "-fno-strict-aliasing", "-pthread"]
CPU_FLAG = "-mcpu=native" if platform.machine() in ("arm64", "aarch64") else "-march=native"
C_FAST_FLAGS = ["-std=c11", "-O3", CPU_FLAG]

SIZES = {
    "n-body": [500_000, 1_000_000, 2_000_000],
    "fannkuch-redux": [8, 9, 10],
    "binary-trees": [12, 14, 16],
}
# Builds known to fail: `--bmf` leaves them out instead of stopping.
# n-body needs the external function `sqrt`, which the wasm target does not have.
KNOWN_FAILURES = {("n-body", "emela-wasm")}
LANGS = ["c", "c-fast", "js", "emela-native", "emela-js", "emela-wasm"]


def build(problem, lang):
    """Returns (command, seconds, bytes, error). The command lacks the size."""
    src, out = ROOT / "problems" / problem, BUILD / problem / lang
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir(parents=True)
    if lang == "js":
        return ["node", str(src / "js/main.mjs")], None, None, None
    if lang in ("c", "c-fast"):
        flags = C_FLAGS if lang == "c" else C_FAST_FLAGS
        artifact = out / "main"
        build_cmd, run = [CC, *flags, str(src / "c/main.c"), "-o", str(artifact), "-lm"], [str(artifact)]
    else:
        target = lang.removeprefix("emela-")
        build_cmd = ["emela", "build", "--target", target, "--out-dir", str(out), str(src / "emela")]
        artifact = out / {"native": "main", "js": "main.mjs", "wasm": "main.wasm"}[target]
        run = {"native": [], "js": ["node"], "wasm": [WASMTIME, "run", "-S", "p3=y"]}[target] + [str(artifact)]
    start = time.perf_counter()
    done = subprocess.run(build_cmd, capture_output=True, text=True)
    seconds = time.perf_counter() - start
    if done.returncode != 0:
        return None, seconds, None, (done.stderr or done.stdout).strip().splitlines()[0]
    return run, seconds, artifact.stat().st_size, None


def run_once(command):
    """Returns (stdout, wall seconds, CPU seconds, peak bytes)."""
    with tempfile.TemporaryFile() as out:
        start = time.perf_counter()
        child = subprocess.Popen(command, stdout=out)
        _, status, usage = os.wait4(child.pid, 0)
        wall = time.perf_counter() - start
        child.returncode = os.waitstatus_to_exitcode(status)
        if child.returncode != 0:
            sys.exit(f"exit code {child.returncode}: {' '.join(command)}")
        out.seek(0)
        text = out.read().decode()
    peak = usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)
    return text, wall, usage.ru_utime + usage.ru_stime, peak


def version(*command):
    done = subprocess.run(command, capture_output=True, text=True)
    return (done.stdout or done.stderr).strip().splitlines()[0]


def cpu():
    if sys.platform == "darwin":
        return version("sysctl", "-n", "machdep.cpu.brand_string")
    for line in Path("/proc/cpuinfo").read_text().splitlines():
        if line.startswith("model name"):
            return line.split(":", 1)[1].strip()
    return platform.machine()


def summarize(samples):
    walls = [s[0] for s in samples]
    q = statistics.quantiles(walls, n=4) if len(walls) > 1 else [walls[0]] * 3
    return {"median": statistics.median(walls), "min": min(walls), "q1": q[0], "q3": q[2],
            "cpu": statistics.median(s[1] for s in samples),
            "peak": statistics.median(s[2] for s in samples), "samples": walls}


def report(data):
    lines = ["# " + data["date"], ""]
    lines += [f"- {k}: {v}" for k, v in data["env"].items()]
    lines += [f"- rounds: {data['rounds']}", "", "## Startup (empty program)", "",
              "| | median ms | peak MB |", "|---|---|---|"]
    startup = data["startup"]
    for lang, s in startup.items():
        lines.append(f"| {lang} | {s['median'] * 1e3:.1f} | {s['peak'] / 1e6:.1f} |")
    for problem, p in data["problems"].items():
        lines += ["", f"## {problem}", "",
                  "`vs C` is the ratio of the medians after subtracting the startup of each.", "",
                  "| | size | median s | q1–q3 | vs C | peak MB |", "|---|---|---|---|---|---|"]
        for size, by_lang in p["runs"].items():
            base = by_lang["c"]["median"] - startup["c"]["median"]
            for lang, s in by_lang.items():
                ratio = (s["median"] - startup[lang]["median"]) / base
                lines.append(f"| {lang} | {size} | {s['median']:.3f} | {s['q1']:.3f}–{s['q3']:.3f} "
                             f"| {ratio:.2f} | {s['peak'] / 1e6:.1f} |")
        lines += ["", "| | build s | artifact KB |", "|---|---|---|"]
        for lang, b in p["builds"].items():
            if b["error"]:
                lines.append(f"| {lang} | not built: {b['error']} | |")
            elif b["seconds"] is not None:
                lines.append(f"| {lang} | {b['seconds']:.2f} | {b['bytes'] / 1e3:.0f} |")
    return "\n".join(lines) + "\n"


def latency(s):
    """Bencher's `latency` is in nanoseconds."""
    return {"median": s["median"] * 1e9, "min": s["min"] * 1e9, "p25": s["q1"] * 1e9, "p75": s["q3"] * 1e9}


def bmf(data):
    """The results of Emela in the Bencher Metric Format v1 (https://bencher.dev/bmf.json)."""
    out, startup = {}, data["startup"]
    for lang, s in startup.items():
        if lang.startswith("emela-"):
            out[f"empty/{lang}"] = [{"measures": {"latency": latency(s), "peak-memory": {"value": s["peak"]}}}]
    for problem, p in data["problems"].items():
        largest = list(p["runs"])[-1]
        for size, by_lang in p["runs"].items():
            for lang, s in by_lang.items():
                if not lang.startswith("emela-"):
                    continue
                measures = {"latency": latency(s), "peak-memory": {"value": s["peak"]}}
                # At the smaller sizes C ends within milliseconds, and the ratio is mostly noise.
                if size == largest:
                    base = by_lang["c"]["median"] - startup["c"]["median"]
                    measures["vs-c"] = {"value": (s["median"] - startup[lang]["median"]) / base}
                    measures["artifact-size"] = {"value": p["builds"][lang]["bytes"]}
                out.setdefault(f"{problem}/{lang}", []).append(
                    {"parameters": {"size": int(size)}, "measures": measures})
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("problems", nargs="*", metavar="problem", help=", ".join(SIZES))
    ap.add_argument("--rounds", type=int, default=5)
    ap.add_argument("--sizes", type=int, default=3, help="how many of the sizes, from the smallest")
    ap.add_argument("--bmf", type=Path, metavar="FILE",
                    help="also write the results of Emela for Bencher; an unexpected build error is then fatal")
    args = ap.parse_args()
    problems = args.problems or list(SIZES)
    if unknown := [p for p in problems if p not in SIZES]:
        ap.error(f"unknown problem: {', '.join(unknown)}")
    if args.rounds < 1 or not 1 <= args.sizes <= 3:
        ap.error("--rounds is at least 1 and --sizes is 1 to 3")

    env = {"cpu": cpu(), "os": f"{platform.system()} {platform.release()}", "emela": version("emela", "--version"),
           "cc": version(CC, "--version"), "node": version("node", "--version"),
           "wasmtime": version(WASMTIME, "--version"), "c flags": " ".join(C_FLAGS),
           "c-fast flags": " ".join(C_FAST_FLAGS), "EMELA_CC_ARGS": os.environ.get("EMELA_CC_ARGS", "")}
    data = {"date": datetime.now().strftime("%Y-%m-%d %H:%M"), "env": env, "rounds": args.rounds, "problems": {}}

    jobs, expected = [], {}
    for problem in ["empty", *problems]:
        builds = {}
        for lang in LANGS:
            command, seconds, size, error = build(problem, lang)
            builds[lang] = {"seconds": seconds, "bytes": size, "error": error}
            if error:
                print(f"{problem} {lang}: {error}", file=sys.stderr)
                if args.bmf and (problem, lang) not in KNOWN_FAILURES:
                    sys.exit(1)
                continue
            for n in [0] if problem == "empty" else SIZES[problem][: args.sizes]:
                jobs.append((problem, n, lang, [*command, str(n)]))
        if problem != "empty":
            data["problems"][problem] = {"builds": builds}

    # One unmeasured run of each: checks the output against C, and warms the file cache.
    for problem, n, lang, command in jobs:
        text = run_once(command)[0]
        if text != expected.setdefault((problem, n), text):
            sys.exit(f"{problem} {n}: the output of {lang} differs from that of C")
    print("outputs agree", file=sys.stderr)

    samples = {}
    for i in range(args.rounds):
        random.shuffle(jobs)
        for problem, n, lang, command in jobs:
            samples.setdefault((problem, n, lang), []).append(run_once(command)[1:])
        print(f"round {i + 1}/{args.rounds}", file=sys.stderr)

    data["startup"] = {l: summarize(samples["empty", 0, l]) for l in LANGS if ("empty", 0, l) in samples}
    for problem in problems:
        data["problems"][problem]["runs"] = {
            str(n): {l: summarize(samples[problem, n, l]) for l in LANGS if (problem, n, l) in samples}
            for n in SIZES[problem][: args.sizes]}

    results = ROOT / "results"
    results.mkdir(exist_ok=True)
    name = datetime.now().strftime("%Y%m%d-%H%M%S")
    (results / f"{name}.json").write_text(json.dumps(data, indent=1) + "\n")
    (results / f"{name}.md").write_text(report(data))
    print(results / f"{name}.md")
    if args.bmf:
        args.bmf.write_text(json.dumps(bmf(data), indent=1) + "\n")


if __name__ == "__main__":
    main()
