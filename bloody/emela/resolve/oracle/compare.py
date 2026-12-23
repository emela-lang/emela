#!/usr/bin/env python3
"""Compares the name-resolution diagnostics of the Blood port with the oracle `emela check`.

Inputs: every `.emel` file of the repository outside `target*` directories and outside a project
(a directory with `Pome.toml`), checked as a single file, and every project (`examples/*`,
`tests/laws`, `tools/spec`, ...), checked as a whole. For each input it keeps the diagnostics of
the stages up to name resolution (module names, imports, the import graph, resolution) from both
sides and compares them as multisets of `code  path:line:col  suggestion`, where the suggestion
is the name of a "did you mean" help.

Run from `bloody/`:

    python3 emela/resolve/oracle/compare.py [ORACLE]

ORACLE defaults to `~/.cache/bloody-emela/emela-oracle-cc709495`. Prints the inputs whose
diagnostics differ and exits with 1 if any does.
"""

import collections
import os
import re
import subprocess
import sys
import tempfile

BLOODY = os.getcwd()
REPO = os.path.dirname(BLOODY)
ORACLE = sys.argv[1] if len(sys.argv) > 1 else os.path.expanduser(
    "~/.cache/bloody-emela/emela-oracle-cc709495")

# The codes the driver gives the diagnostics of `emela-resolve` (`diagnostic/resolve.rs`).
# E1109 also comes from the parser; only its experimental-operator form is resolve's.
CODES = {
    "E2001", "E2002", "E2003", "E2004", "E2005", "E2010",
    "E2101", "E2102", "E2103", "E2104", "E2105", "E2106", "E2107", "E2108", "E2109",
    "E2110", "E2111", "E2112", "E2114", "E2201", "E2202", "W2101", "W2102",
    "W4401", "E4404", "W4001", "W4002", "E4014", "E4015",
    "E3303", "E3111", "E3112", "E3109",
}


def projects():
    out = []
    for root, dirs, files in os.walk(REPO):
        dirs[:] = [d for d in dirs if not d.startswith("target") and d != ".git" and d != "node_modules"]
        if "Pome.toml" in files:
            out.append(root)
    return sorted(out)


def in_project(path, project_dirs):
    return any(path.startswith(p + os.sep) for p in project_dirs)


def single_files(project_dirs):
    out = []
    for root, dirs, files in os.walk(REPO):
        dirs[:] = [d for d in dirs if not d.startswith("target") and d != ".git" and d != "node_modules"]
        for f in files:
            if f.endswith(".emel"):
                path = os.path.join(root, f)
                if not in_project(path, project_dirs):
                    out.append(path)
    return sorted(out)


HEADER = re.compile(r"^(error|warning)\[(\w+)\]: (.*)$")
LOCATION = re.compile(r"[╭─]\[ (.*?) \]")
HELP = re.compile(r"= help: did you mean `([^`]*)`\?")


def oracle(input_path):
    proc = subprocess.run([ORACLE, "check", input_path], capture_output=True, text=True,
                          cwd=os.path.dirname(input_path) if os.path.isfile(input_path) else input_path)
    text = proc.stdout + proc.stderr
    found = []
    current = None
    for line in text.splitlines():
        m = HEADER.match(line)
        if m:
            if current:
                found.append(current)
            code, message = m.group(2), m.group(3)
            current = {"code": code, "message": message, "at": "", "suggestion": ""}
            continue
        if current is None:
            continue
        if not current["at"]:
            loc = LOCATION.search(line)
            if loc:
                current["at"] = loc.group(1)
                continue
        h = HELP.search(line)
        if h and not current["suggestion"]:
            current["suggestion"] = h.group(1)
    if current:
        found.append(current)
    keys = []
    for d in found:
        if d["code"] not in CODES and not (d["code"] == "E1109" and "experimental" in d["message"]):
            continue
        keys.append("%s\t%s\t%s" % (d["code"], d["at"], d["suggestion"]))
    return keys


def main():
    project_dirs = projects()
    files = single_files(project_dirs)
    inputs = [("project", p) for p in project_dirs] + [("file", f) for f in files]
    with tempfile.TemporaryDirectory() as tmp:
        list_path = os.path.join(tmp, "inputs.txt")
        out_path = os.path.join(tmp, "out.txt")
        with open(list_path, "w") as f:
            for kind, p in inputs:
                f.write("%s %s\n" % (kind, p))
        env = dict(os.environ, EMELA_RESOLVE_ORACLE_INPUTS=list_path, EMELA_RESOLVE_ORACLE_OUT=out_path)
        subprocess.run(["blood", "test", "--release", "--timeout", "3600", "emela/resolve/oracle/oracle_tests.blood"], env=env,
                       check=True, cwd=BLOODY, capture_output=True)
        blood = collections.defaultdict(list)
        with open(out_path) as f:
            for line in f:
                target, rest = line.rstrip("\n").split("\t", 1)
                blood[target].append(rest)
    differ = 0
    total = 0
    for kind, p in inputs:
        want = collections.Counter(oracle(p))
        got = collections.Counter(blood.get(p, []))
        total += sum(want.values())
        if want != got:
            differ += 1
            print("== %s %s" % (kind, os.path.relpath(p, REPO)))
            for k in sorted((want - got).elements()):
                print("  oracle only: %s" % k)
            for k in sorted((got - want).elements()):
                print("  blood only:  %s" % k)
    print("%d inputs (%d projects, %d files), %d oracle diagnostics in scope, %d inputs differ"
          % (len(inputs), len(project_dirs), len(files), total, differ))
    sys.exit(1 if differ else 0)


if __name__ == "__main__":
    main()
