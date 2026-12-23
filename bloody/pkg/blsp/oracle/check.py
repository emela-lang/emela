#!/usr/bin/env python3
"""Checks that the tests embed exactly the JSON that lsp-types and lsp-server write.

Runs this crate for every group of cases and checks that each line it prints (`name<TAB>text`)
appears verbatim in one of the package's `*_tests.blood` files. Run from anywhere:

    python3 pkg/blsp/oracle/check.py
"""
import glob, os, subprocess, sys

here = os.path.dirname(os.path.abspath(__file__))
groups = ["basic", "diag", "edit", "sync", "window", "caps", "lifecycle", "nav", "editing", "semantic", "messages"]
tests = "".join(open(f, encoding="utf-8").read() for f in glob.glob(os.path.join(here, "..", "*_tests.blood")))
missing = 0
total = 0
for g in groups:
    out = subprocess.run(["cargo", "run", "--offline", "-q", "--", g], cwd=here, check=True, capture_output=True, text=True).stdout
    for line in out.splitlines():
        name, text = line.split("\t", 1)
        total += 1
        if text not in tests:
            missing += 1
            print(f"{g}/{name}: not in the tests: {text}")
print(f"{total - missing}/{total} cases found")
sys.exit(1 if missing else 0)
