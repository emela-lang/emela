#!/usr/bin/env python3
"""Compares the type checker diagnostics of the Blood port with the oracle `emela check`.

Inputs: every `.emel` file of the repository outside `target*` directories and outside a project
(a directory with `Pome.toml`), checked as a single file, and every project (`examples/*`,
`tests/laws`, `tools/spec`, ...), checked as a whole. For each input it keeps the diagnostics that
the driver words from the type checker (`diagnostic/types.rs`) on both sides and compares them as
multisets of `code  path:line:col  message  help`, where the message is the header line after
`]: ` and the help the first `= help:` line (empty without one).

The Blood side is `oracle_tests.blood` (the test `types_oracle_comparison`), run with
`EMELA_TYPES_ORACLE_INPUTS` and `EMELA_TYPES_ORACLE_OUT`.

Run from `bloody/`:

    python3 emela/types/oracle/compare.py [ORACLE] [--only SUBSTRING]

ORACLE defaults to `~/.cache/bloody-emela/emela-oracle-cc709495`. `--only` keeps the inputs whose
path contains SUBSTRING. Prints the inputs whose diagnostics differ and exits with 1 if any does.
"""

import collections
import os
import re
import subprocess
import sys
import tempfile

BLOODY = os.getcwd()
REPO = os.path.dirname(BLOODY)

ARGS = sys.argv[1:]
ONLY = None
if "--only" in ARGS:
    i = ARGS.index("--only")
    ONLY = ARGS[i + 1]
    del ARGS[i:i + 2]
ORACLE = ARGS[0] if ARGS else os.path.expanduser("~/.cache/bloody-emela/emela-oracle-cc709495")

# The codes `Diagnostic::from_type`, `from_capability_leak` and `type_error` give
# (`diagnostic/types.rs`, `diagnostic/code.rs`). Left out: the codes only name resolution gives
# (E21xx but E2105 and E2110, E3303, E3109, E3111, E3112, E4014, E4015, W4001, W4002, W4401,
# E4404), those the driver's own checks give (E2203, E2204, E2205, E2206, E2303, E3301, E3309,
# E3310), and those of lowering (E5001, E5201, E5202, E5203, E5204), which `check` does not run.
CODES = {
    "E2113",
    "E3001", "E3002", "E3003", "E3004", "E3005", "E3006", "E3007", "E3008", "W3001", "W3002",
    "E3101", "E3102", "E3103", "E3104", "E3105", "E3106", "E3107", "E3108", "E3110", "W3101",
    "E3201", "E3202", "E3203", "E3204", "E3205", "W3201", "W3203",
    "E3302", "E3304", "E3305", "E3306", "E3307", "E3308", "E3311", "E3312", "W3301",
    "E4001", "E4002", "E4003", "E4004", "E4005", "E4006", "E4007", "E4008", "E4009", "E4010",
    "E4011", "E4012", "E4013",
    "E4101", "E4102", "E4103", "E4104", "E4105", "E4106", "E4107",
    "E4201", "E4202", "E4203", "E4204", "W4201",
    "E4301", "E4302", "E4303", "E4304", "E4305",
    "E4401", "E4402", "E4403", "E4405", "E4406", "E4407", "E4408",
    "E5002", "E5003", "E5004",
    "E5101", "E5102", "E5103", "E5104", "E5105",
    # Name resolution words E2110 the same way; the Blood side writes its E2110 too.
    "E2110",
}


def in_scope(code, message):
    """Whether a diagnostic is the type checker's."""
    if code in CODES:
        return True
    # E2105 is also name resolution's (construction and patterns of an opaque type).
    if code == "E2105":
        return message.startswith("cannot access field ")
    # E1213 is also the parser's (type parameters on a local fn).
    if code == "E1213":
        return message != "a local function cannot have type parameters"
    # `Unsupported` has no code; `check` does not lower, so nothing else says this.
    if code == "-":
        return message.startswith("not supported yet: ")
    return False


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


HEADER = re.compile(r"^(error|warning)(?:\[(\w+)\])?: (.*)$")
LOCATION = re.compile(r"[╭─]\[ (.*?) \]")
HELP = re.compile(r"^   = help: (.*)$")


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
            current = {"code": m.group(2) or "-", "message": m.group(3), "at": "", "help": None}
            continue
        if current is None:
            continue
        if not current["at"] and current["help"] is None:
            loc = LOCATION.search(line)
            if loc:
                current["at"] = loc.group(1)
                continue
        h = HELP.match(line)
        if h and current["help"] is None:
            current["help"] = h.group(1)
    if current:
        found.append(current)
    return [key(d["code"], d["at"], d["message"], d["help"] or "") for d in found]


def key(code, at, message, help_text):
    return "%s\t%s\t%s\t%s" % (code, at, message, help_text)


def keep(k):
    code, _, message, _ = k.split("\t", 3)
    return in_scope(code, message)


def main():
    project_dirs = projects()
    files = single_files(project_dirs)
    inputs = [("project", p) for p in project_dirs] + [("file", f) for f in files]
    if ONLY:
        inputs = [(kind, p) for kind, p in inputs if ONLY in p]
    with tempfile.TemporaryDirectory() as tmp:
        list_path = os.path.join(tmp, "inputs.txt")
        out_path = os.path.join(tmp, "out.txt")
        with open(list_path, "w") as f:
            for kind, p in inputs:
                f.write("%s %s\n" % (kind, p))
        env = dict(os.environ, EMELA_TYPES_ORACLE_INPUTS=list_path, EMELA_TYPES_ORACLE_OUT=out_path)
        subprocess.run(["blood", "test", "--release", "--timeout", "3600", "emela/types/oracle/oracle_tests.blood"],
                       env=env, check=True, cwd=BLOODY, capture_output=True)
        blood = collections.defaultdict(list)
        with open(out_path) as f:
            for line in f:
                target, rest = line.rstrip("\n").split("\t", 1)
                blood[target].append(rest)
    differ = 0
    total = 0
    total_blood = 0
    codes = collections.Counter()
    for kind, p in inputs:
        want = collections.Counter(k for k in oracle(p) if keep(k))
        got = collections.Counter(k for k in blood.get(p, []) if keep(k))
        total += sum(want.values())
        total_blood += sum(got.values())
        for k, n in want.items():
            codes[k.split("\t", 1)[0]] += n
        if want != got:
            differ += 1
            print("== %s %s" % (kind, os.path.relpath(p, REPO)))
            for k in sorted((want - got).elements()):
                print("  oracle only: %s" % k)
            for k in sorted((got - want).elements()):
                print("  blood only:  %s" % k)
    print("%d inputs (%d projects, %d files), %d oracle and %d Blood diagnostics in scope, %d inputs differ"
          % (len(inputs), len(project_dirs) if not ONLY else sum(1 for k, _ in inputs if k == "project"),
             len(files) if not ONLY else sum(1 for k, _ in inputs if k == "file"), total, total_blood, differ))
    print("codes: " + ", ".join("%s %d" % (c, n) for c, n in sorted(codes.items())))
    sys.exit(1 if differ else 0)


if __name__ == "__main__":
    main()
