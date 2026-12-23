#!/usr/bin/env python3
"""Compares `emela check` of the Blood port with the oracle, byte for byte.

Inputs: every project of the repository (a directory with `Pome.toml`: `examples/*`,
`tests/laws`, `tools/spec`, ...), checked as a whole, and every `.emel` file: a file outside a
project is checked as a single file, one inside a project as the project's entry. Hidden directories (`.git`, `.blood`), `target` and `node_modules` are
not walked. Every input is passed as an absolute path, and both sides run from `bloody/`, so the
paths they show agree.

For each input it compares what the CLI prints (everything goes to stderr; stdout must be empty)
and its exit status. The Blood side is `check_tests.blood` (the test `oracle_check_comparison`),
run once for all inputs with `EMELA_DRIVER_ORACLE_INPUTS` and `EMELA_DRIVER_ORACLE_OUT`; it does
what the CLI's `check` does through the driver's public API. Both sides run with
`EMELA_POMEPROXY=off`, so neither fetches: a project whose dependency is missing from the Pome
cache is counted as not comparable, and the oracle is not run for it.

Run from `bloody/`:

    python3 emela/driver/oracle/compare.py [ORACLE] [--only SUBSTRING] [--keep DIR] [--lines N]

ORACLE defaults to `~/.cache/bloody-emela/emela-oracle-cc709495`. `--only` keeps the inputs whose
path contains SUBSTRING. `--keep` writes both outputs of every differing input to DIR
(`<n>.oracle.txt`, `<n>.blood.txt`). `--lines` limits the diff shown per input (default 20; 0 for
all). Prints the differing inputs with a diff, then the numbers of inputs that agree, differ and
are not comparable, and exits with 1 if any differs.
"""

import concurrent.futures
import difflib
import os
import subprocess
import sys
import tempfile

BLOODY = os.getcwd()
REPO = os.path.dirname(BLOODY)

ARGS = sys.argv[1:]
ENV = dict(os.environ, EMELA_POMEPROXY="off")


def take_option(name):
    if name in ARGS:
        i = ARGS.index(name)
        value = ARGS[i + 1]
        del ARGS[i:i + 2]
        return value
    return None


ONLY = take_option("--only")
KEEP = take_option("--keep")
LINES = int(take_option("--lines") or "20")
ORACLE = ARGS[0] if ARGS else os.path.expanduser("~/.cache/bloody-emela/emela-oracle-cc709495")


def walk():
    for root, dirs, files in os.walk(REPO):
        dirs[:] = sorted(d for d in dirs
                         if not d.startswith(".") and d != "target" and d != "node_modules")
        yield root, files


def inputs():
    projects = sorted(root for root, files in walk() if "Pome.toml" in files)
    files = []
    for root, names in walk():
        for name in names:
            path = os.path.join(root, name)
            if name.endswith(".emel"):
                files.append(path)
    out = projects + sorted(files)
    if ONLY:
        out = [p for p in out if ONLY in p]
    return out


def blood_side(paths):
    """The Blood harness's result for each input: ("exit", status, text) or ("not-comparable", reason)."""
    with tempfile.TemporaryDirectory() as tmp:
        list_path = os.path.join(tmp, "inputs.txt")
        out_dir = os.path.join(tmp, "out")
        os.mkdir(out_dir)
        with open(list_path, "w") as f:
            for p in paths:
                f.write(p + "\n")
        env = dict(ENV, EMELA_DRIVER_ORACLE_INPUTS=list_path, EMELA_DRIVER_ORACLE_OUT=out_dir)
        proc = subprocess.run(
            ["blood", "test", "--release", "--timeout", "7200", "emela/driver/oracle/check_tests.blood"],
            env=env, cwd=BLOODY, capture_output=True, text=True)
        results = []
        for i in range(len(paths)):
            path = os.path.join(out_dir, "%d.txt" % i)
            if not os.path.exists(path):
                sys.stderr.write(proc.stdout + proc.stderr)
                sys.exit("the Blood harness wrote no result for %s" % paths[i])
            with open(path, encoding="utf-8") as f:
                head, _, text = f.read().partition("\n")
            kind, _, value = head.partition(" ")
            results.append((kind, value, text))
        return results


def oracle_side(path):
    proc = subprocess.run([ORACLE, "check", path], cwd=BLOODY, env=ENV, capture_output=True, text=True)
    text = proc.stderr
    if proc.stdout:
        text = "<stdout>\n" + proc.stdout + "<stderr>\n" + text
    return str(proc.returncode), text


def main():
    paths = inputs()
    blood = blood_side(paths)
    comparable = [i for i, r in enumerate(blood) if r[0] == "exit"]
    with concurrent.futures.ThreadPoolExecutor(max_workers=os.cpu_count() or 4) as pool:
        oracle = dict(zip(comparable, pool.map(oracle_side, [paths[i] for i in comparable])))
    agree = 0
    differ = []
    not_comparable = []
    for i, path in enumerate(paths):
        shown = os.path.relpath(path, REPO)
        kind, value, text = blood[i]
        if kind != "exit":
            not_comparable.append((shown, value))
            continue
        status, want = oracle[i]
        if status == value and want == text:
            agree += 1
            continue
        differ.append(shown)
        print("== %s" % shown)
        if status != value:
            print("  exit status: oracle %s, blood %s" % (status, value))
        diff = list(difflib.unified_diff(want.splitlines(), text.splitlines(), "oracle", "blood",
                                         lineterm="", n=1))
        for line in diff[:LINES] if LINES else diff:
            print("  " + line)
        if LINES and len(diff) > LINES:
            print("  ... (%d more lines)" % (len(diff) - LINES))
        if KEEP:
            os.makedirs(KEEP, exist_ok=True)
            n = len(differ)
            with open(os.path.join(KEEP, "%d.oracle.txt" % n), "w") as f:
                f.write("%s\nexit %s\n%s" % (path, status, want))
            with open(os.path.join(KEEP, "%d.blood.txt" % n), "w") as f:
                f.write("%s\nexit %s\n%s" % (path, value, text))
    for shown, reason in not_comparable:
        print("-- not comparable: %s (%s)" % (shown, reason))
    print("%d inputs: %d agree, %d differ, %d not comparable"
          % (len(paths), agree, len(differ), len(not_comparable)))
    sys.exit(1 if differ else 0)


if __name__ == "__main__":
    main()
