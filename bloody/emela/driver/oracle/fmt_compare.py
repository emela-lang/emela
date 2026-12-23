#!/usr/bin/env python3
"""Compares `emela fmt` of the Blood port with the oracle.

Inputs: every `.emel` file of the repository outside `target*`, `node_modules` and `.git`
directories, formatted as `emela fmt -` formats standard input, and checked as `emela fmt --check
<file>` does; and every project (a directory with `Pome.toml`), checked as `emela fmt --check
<dir>` does. Neither command writes a file. The Blood side is the harness test
`emela/driver/oracle/fmt_tests.blood`, which goes through the driver's public API
(`format_source`, `fmt_check`).

For each input it compares the exit status, stdout and stderr, and prints a summary and, for each
input that differs, which of the three differ with a short diff.

Run from `bloody/`:

    python3 emela/driver/oracle/fmt_compare.py [ORACLE]

ORACLE defaults to `~/.cache/bloody-emela/emela-oracle-cc709495`. Exits with 1 if any input
differs. `--keep DIR` keeps the input list and the Blood output in DIR.
"""

import difflib
import os
import subprocess
import sys
import tempfile

BLOODY = os.getcwd()
REPO = os.path.dirname(BLOODY)
SKIP_DIRS = {".git", "node_modules"}


def args():
    oracle = os.path.expanduser("~/.cache/bloody-emela/emela-oracle-cc709495")
    keep = None
    rest = sys.argv[1:]
    while rest:
        a = rest.pop(0)
        if a == "--keep":
            keep = rest.pop(0)
        else:
            oracle = a
    return oracle, keep


def walk():
    files, projects = [], []
    for root, dirs, names in os.walk(REPO):
        dirs[:] = sorted(d for d in dirs if not d.startswith("target") and d not in SKIP_DIRS)
        if "Pome.toml" in names:
            projects.append(root)
        for n in sorted(names):
            if n.endswith(".emel"):
                files.append(os.path.join(root, n))
    return sorted(files), sorted(projects)


def oracle_run(oracle, kind, path):
    if kind == "stdin":
        with open(path, "rb") as f:
            data = f.read()
        proc = subprocess.run([oracle, "fmt", "-"], input=data, capture_output=True, cwd=REPO)
    else:
        proc = subprocess.run([oracle, "fmt", "--check", path], capture_output=True, cwd=REPO)
    return proc.returncode, proc.stdout, proc.stderr


def blood_run(inputs, keep):
    out_dir = keep or tempfile.mkdtemp(prefix="fmt-oracle-")
    os.makedirs(out_dir, exist_ok=True)
    list_path = os.path.join(out_dir, "inputs.txt")
    out_path = os.path.join(out_dir, "blood.out")
    with open(list_path, "w") as f:
        for kind, path in inputs:
            f.write(f"{kind} {path}\n")
    env = dict(os.environ)
    env["EMELA_FMT_ORACLE_INPUTS"] = list_path
    env["EMELA_FMT_ORACLE_OUT"] = out_path
    proc = subprocess.run(
        ["blood", "test", "emela/driver/oracle/fmt_tests.blood", "--timeout", "36000"],
        cwd=BLOODY, env=env, capture_output=True, text=True)
    if proc.returncode != 0 or not os.path.exists(out_path):
        sys.stderr.write(proc.stdout + proc.stderr)
        sys.exit(2)
    with open(out_path, "rb") as f:
        data = f.read()
    results = {}
    at = 0
    while at < len(data):
        end = data.index(b"\n", at)
        header = data[at:end].decode().split("\t")
        key, status, n_out, n_err = header[0], int(header[1]), int(header[2]), int(header[3])
        at = end + 1
        stdout = data[at:at + n_out]
        at += n_out
        stderr = data[at:at + n_err]
        at += n_err + 1
        results[key] = (status, stdout, stderr)
    return results


def short_diff(name, want, got, limit=12):
    lines = list(difflib.unified_diff(
        want.decode(errors="replace").splitlines(keepends=True),
        got.decode(errors="replace").splitlines(keepends=True),
        fromfile=f"oracle {name}", tofile=f"blood {name}", n=1))
    if len(lines) > limit:
        lines = lines[:limit] + [f"... ({len(lines) - limit} more diff lines)\n"]
    return "".join("      " + l if l.endswith("\n") else "      " + l + "\n" for l in lines)


def main():
    oracle, keep = args()
    files, projects = walk()
    inputs = [("stdin", p) for p in files] + [("check", p) for p in files] + \
        [("check", p) for p in projects]
    blood = blood_run(inputs, keep)
    differing = []
    for kind, path in inputs:
        key = f"{kind} {path}"
        want = oracle_run(oracle, kind, path)
        got = blood.get(key)
        if got is None:
            differing.append((key, "missing from the Blood output\n"))
            continue
        report = ""
        if want[0] != got[0]:
            report += f"    status: oracle {want[0]}, blood {got[0]}\n"
        for i, name in ((1, "stdout"), (2, "stderr")):
            if want[i] != got[i]:
                report += f"    {name} differs\n" + short_diff(name, want[i], got[i])
        if report:
            differing.append((key, report))
    by_kind = {}
    for kind, _ in inputs:
        by_kind[kind] = by_kind.get(kind, 0) + 1
    print(f"inputs: {len(inputs)} ({by_kind.get('stdin', 0)} stdin, {by_kind.get('check', 0)} check;"
          f" {len(files)} files, {len(projects)} projects)")
    print(f"same: {len(inputs) - len(differing)}, different: {len(differing)}")
    for key, report in differing:
        print(f"\n{os.path.relpath(key.split(' ', 1)[1], REPO)} ({key.split(' ', 1)[0]})")
        sys.stdout.write(report)
    sys.exit(1 if differing else 0)


if __name__ == "__main__":
    main()
