#!/usr/bin/env python3
"""Compares the JavaScript of the Blood pipeline with the oracle `emela build --target js`.

Inputs: every `.emel` program under `crates/emela-codegen-c/tests/programs/` and
`crates/emela-driver/tests/programs/` (built as a single file, with the `--experimental-<name>`
flags its `# experimental: <name>` lines ask for), and every project under `examples/`. The
oracle builds copies of them in a temporary directory; an input it does not compile to JS is left
out. The Blood side is the test `js_parity_corpus` of `js_parity_tests.blood`, run with
`EMELA_JS_PARITY_INPUTS` and `EMELA_JS_PARITY_OUT`. Every output file (`main.mjs`, the runtime,
the bundled host files) is compared byte for byte.

Run from `bloody/`:

    python3 emela/core/tests/js_parity/compare.py [--oracle PATH] [--only SUBSTRING] [--update] [--keep DIR]

`--update` rewrites `expected/<name>.mjs` of the fixed set of `js_parity_tests.blood` from the
oracle and compares nothing. `--keep DIR` keeps both sides' outputs in DIR. Prints the inputs that
differ and exits with 1 if any does.
"""

import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile

BLOODY = os.getcwd()
REPO = os.path.dirname(BLOODY)
HERE = os.path.join(BLOODY, "emela", "core", "tests", "js_parity")

parser = argparse.ArgumentParser()
parser.add_argument("--oracle", default=os.path.expanduser("~/.cache/bloody-emela/emela-oracle-cc709495"))
parser.add_argument("--only")
parser.add_argument("--update", action="store_true")
parser.add_argument("--keep")
args = parser.parse_args()


def experimental(path):
    with open(path, encoding="utf-8") as f:
        return [m.group(1).strip() for m in re.finditer(r"^# experimental: (.*)$", f.read(), re.M)]


def corpus():
    """(kind, absolute path) of every input."""
    out = []
    for root in ["crates/emela-codegen-c/tests/programs", "crates/emela-driver/tests/programs"]:
        for dirpath, _, files in sorted(os.walk(os.path.join(REPO, root))):
            for name in sorted(files):
                if name.endswith(".emel"):
                    out.append(("file", os.path.join(dirpath, name)))
    examples = os.path.join(REPO, "examples")
    for name in sorted(os.listdir(examples)):
        if os.path.isfile(os.path.join(examples, name, "Pome.toml")):
            out.append(("project", os.path.join(examples, name)))
    return out


def fixed_set():
    """(name, kind, absolute path) of the fixed set, read from `js_parity_tests.blood`."""
    text = open(os.path.join(HERE, "js_parity_tests.blood"), encoding="utf-8").read()
    c = os.path.join(REPO, "crates/emela-codegen-c/tests/programs")
    o = os.path.join(REPO, "crates/emela-driver/tests/programs/opt")
    out = []
    for name, kind, path in re.findall(r'\("(\w+)", "(file|project)", "([^"]+)"\)', text):
        path = path.replace("$c", c).replace("$o", o)
        if path.startswith("../"):
            path = os.path.join(REPO, path[3:])
        out.append((name, kind, path))
    return out


def oracle_build(kind, path, work, out):
    """Builds a copy of the input with the oracle into `out`. Returns whether it compiled."""
    if kind == "file":
        src_dir = os.path.dirname(path)
        copy = os.path.join(work, "src", os.path.relpath(src_dir, REPO))
        if not os.path.isdir(copy):
            shutil.copytree(src_dir, copy, ignore=shutil.ignore_patterns("target*"))
        target = os.path.join(copy, os.path.basename(path))
        flags = ["--experimental-" + name for name in experimental(path)]
    else:
        copy = os.path.join(work, "src", os.path.relpath(path, REPO))
        if not os.path.isdir(copy):
            shutil.copytree(path, copy, ignore=shutil.ignore_patterns("target*"))
        target = copy
        flags = []
    r = subprocess.run([args.oracle, "build", target, "--target", "js", "--out-dir", out] + flags,
                       capture_output=True, text=True)
    return r.returncode == 0 and os.path.isfile(os.path.join(out, "main.mjs"))


def files_under(d):
    out = {}
    for dirpath, _, files in os.walk(d):
        for name in files:
            p = os.path.join(dirpath, name)
            out[os.path.relpath(p, d)] = open(p, "rb").read()
    return out


def main():
    work = args.keep or tempfile.mkdtemp(prefix="js-parity-")
    os.makedirs(work, exist_ok=True)
    if args.update:
        for name, kind, path in fixed_set():
            out = os.path.join(work, "update", name)
            if not oracle_build(kind, path, work, out):
                print(f"oracle does not compile {path}", file=sys.stderr)
                return 1
            shutil.copyfile(os.path.join(out, "main.mjs"), os.path.join(HERE, "expected", name + ".mjs"))
        print("updated", len(fixed_set()), "fixtures")
        return 0

    inputs = [(k, p) for k, p in corpus() if not args.only or args.only in p]
    compiled = []
    for kind, path in inputs:
        out = os.path.join(work, "oracle", str(len(compiled)))
        if oracle_build(kind, path, work, out):
            compiled.append((kind, path, out))
        else:
            shutil.rmtree(out, ignore_errors=True)
    list_file = os.path.join(work, "inputs.txt")
    with open(list_file, "w", encoding="utf-8") as f:
        for kind, path, _ in compiled:
            f.write(f"{kind} {path}\n")
    blood_out = os.path.join(work, "blood")
    shutil.rmtree(blood_out, ignore_errors=True)
    env = dict(os.environ, EMELA_JS_PARITY_INPUTS=list_file, EMELA_JS_PARITY_OUT=blood_out)
    r = subprocess.run(["blood", "test", "emela/core/tests/js_parity/js_parity_tests.blood", "-k",
                        "js_parity_corpus", "--timeout", "7200"], env=env, capture_output=True, text=True)
    if r.returncode != 0:
        print(r.stdout[-4000:], r.stderr[-4000:], file=sys.stderr)
    same, differ, errors = 0, [], []
    for i, (kind, path, out) in enumerate(compiled):
        mine = os.path.join(blood_out, str(i))
        rel = os.path.relpath(path, REPO)
        if os.path.isfile(os.path.join(mine, "ERROR")):
            errors.append((rel, open(os.path.join(mine, "ERROR"), encoding="utf-8").read().splitlines()[:3]))
            continue
        want, got = files_under(out), files_under(mine)
        bad = sorted(k for k in set(want) | set(got) if want.get(k) != got.get(k))
        if bad:
            differ.append((rel, bad))
        else:
            same += 1
    print(f"inputs {len(inputs)}, compiled to JS by the oracle {len(compiled)}, "
          f"identical {same}, different {len(differ)}, Blood errors {len(errors)}")
    for rel, bad in differ:
        print(f"DIFF  {rel}: {', '.join(bad)}")
    for rel, lines in errors:
        print(f"ERROR {rel}: {' | '.join(lines)}")
    print(f"outputs in {work}")
    return 1 if differ or errors else 0


sys.exit(main())
