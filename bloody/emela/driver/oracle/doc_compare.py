#!/usr/bin/env python3
"""Compares `emela doc` of the Blood port with the oracle.

Inputs: the bundled core and std (`emela doc --std`) and every project of the repository (a
directory with `Pome.toml` outside `target*`, `node_modules` and `.git`), each in both formats
(`--format html` and `--format md`). The oracle writes into a temporary directory (`--out-dir`),
never into the repository. The Blood side is the harness test
`emela/driver/oracle/doc_tests.blood`, which goes through the driver's public API (`check`,
`collect_docs`, `render_html`, `render_markdown`).

For each input it compares the files written (their names and contents), or the diagnostics when
the program has errors, and prints a summary and the files that differ with a short diff.

Run from `bloody/`:

    python3 emela/driver/oracle/doc_compare.py [ORACLE] [--keep DIR]

ORACLE defaults to `~/.cache/bloody-emela/emela-oracle-cc709495`. Exits with 1 if any input
differs.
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


def projects():
    out = []
    for root, dirs, names in os.walk(REPO):
        dirs[:] = sorted(d for d in dirs if not d.startswith("target") and d not in SKIP_DIRS)
        if "Pome.toml" in names:
            out.append(root)
    return sorted(out)


def read_tree(base):
    files = {}
    for root, _, names in os.walk(base):
        for n in names:
            path = os.path.join(root, n)
            with open(path, "rb") as f:
                files[os.path.relpath(path, base)] = f.read()
    return files


def short_diff(name, want, got, limit=16):
    lines = list(difflib.unified_diff(
        want.decode(errors="replace").splitlines(keepends=True),
        got.decode(errors="replace").splitlines(keepends=True),
        fromfile=f"oracle {name}", tofile=f"blood {name}", n=1))
    if len(lines) > limit:
        lines = lines[:limit] + [f"... ({len(lines) - limit} more diff lines)\n"]
    return "".join("      " + (l if l.endswith("\n") else l + "\n") for l in lines)


def main():
    oracle, keep = args()
    work = keep or tempfile.mkdtemp(prefix="doc-oracle-")
    os.makedirs(work, exist_ok=True)
    inputs = []
    for fmt in ("html", "md"):
        inputs.append((f"std-{fmt}", fmt, "std"))
        for p in projects():
            inputs.append((f"{os.path.relpath(p, REPO).replace('/', '_')}-{fmt}", fmt, p))

    oracle_dir = os.path.join(work, "oracle")
    blood_dir = os.path.join(work, "blood")
    os.makedirs(oracle_dir, exist_ok=True)
    os.makedirs(blood_dir, exist_ok=True)
    expected = {}
    for case, fmt, target in inputs:
        out = os.path.join(oracle_dir, case)
        cmd = [oracle, "doc", "--format", fmt, "--out-dir", out]
        cmd += ["--std"] if target == "std" else [target]
        proc = subprocess.run(cmd, capture_output=True, cwd=REPO)
        if proc.returncode != 0 and not os.path.isdir(out):
            expected[case] = ("errors", proc.stderr)
        else:
            expected[case] = ("files", read_tree(out))

    list_path = os.path.join(work, "inputs.txt")
    with open(list_path, "w") as f:
        for case, fmt, target in inputs:
            f.write(f"{case} {fmt} {target}\n")
    env = dict(os.environ)
    env["EMELA_DOC_ORACLE_INPUTS"] = list_path
    env["EMELA_DOC_ORACLE_OUT"] = blood_dir
    proc = subprocess.run(
        ["blood", "test", "emela/driver/oracle/doc_tests.blood", "--timeout", "36000"],
        cwd=BLOODY, env=env, capture_output=True, text=True)
    if proc.returncode != 0:
        sys.stderr.write(proc.stdout + proc.stderr)
        sys.exit(2)

    differing = []
    files_compared = 0
    for case, _, _ in inputs:
        kind, want = expected[case]
        errors_path = os.path.join(blood_dir, f"{case}.errors")
        report = ""
        if kind == "errors":
            got = open(errors_path, "rb").read() if os.path.exists(errors_path) else None
            if got is None:
                report = "    oracle reports errors, blood writes files\n"
            elif got != want:
                report = "    diagnostics differ\n" + short_diff("stderr", want, got)
        elif os.path.exists(errors_path):
            report = "    blood reports errors:\n" + short_diff("stderr", b"", open(errors_path, "rb").read())
        else:
            got = read_tree(os.path.join(blood_dir, case))
            for name in sorted(set(want) | set(got)):
                files_compared += 1
                if name not in got:
                    report += f"    {name}: missing from blood\n"
                elif name not in want:
                    report += f"    {name}: not written by the oracle\n"
                elif want[name] != got[name]:
                    report += f"    {name} differs\n" + short_diff(name, want[name], got[name])
        if report:
            differing.append((case, report))
    print(f"inputs: {len(inputs)} ({files_compared} files compared)")
    print(f"same: {len(inputs) - len(differing)}, different: {len(differing)}")
    for case, report in differing:
        print(f"\n{case}")
        sys.stdout.write(report)
    sys.exit(1 if differing else 0)


if __name__ == "__main__":
    main()
