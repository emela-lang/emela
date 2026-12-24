#!/usr/bin/env python3
"""Checks that the tests embed exactly the JSON that lsp-types and lsp-server write, and the
messages serde_json reports for params.

Runs this crate for every group of cases and checks that each line it prints (`name<TAB>text`)
appears verbatim in one of the package's `*_tests.blood` files; checks every
`check_params_error("method", r#"params"#, r#"expected"#)` in `params_tests.blood` and every
`check_body_error(r#"body"#, r#"expected"#)` in `message_tests.blood` against what this crate
reads from the same params or body; and checks that `params_table.blood` and
`testdata/params.tsv` and `testdata/streams.tsv` are up to date (`params_table.py`,
`params_cases.py`, `streams_cases.py`). Run from anywhere:

    python3 pkg/blsp/oracle/check.py
"""
import glob, json, os, re, subprocess, sys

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

calls = re.findall(r'check_params_error\("((?:[^"\\]|\\.)*)", r#"(.*?)"#, r#"(.*?)"#\)',
                   open(os.path.join(here, "..", "params_tests.blood"), encoding="utf-8").read())
stdin = "".join(f"{m.replace('$$', '$')}\t{p}\n" for m, p, _ in calls)
got = subprocess.run(["cargo", "run", "--offline", "-q", "--", "params-stdin"], cwd=here, input=stdin,
                     check=True, capture_output=True, text=True).stdout.splitlines()
wrong = 0
for (m, p, e), r in zip(calls, got):
    actual = r[4:] if r.startswith("err\t") else r
    if actual != e:
        wrong += 1
        print(f"check_params_error({m}, {p}): the oracle says {actual}")
print(f"{len(calls) - wrong}/{len(calls)} params errors agree")

bodies = re.findall(r'check_body_error\(r#"(.*?)"#, r#"(.*?)"#\)',
                    open(os.path.join(here, "..", "message_tests.blood"), encoding="utf-8").read(), re.S)
got = subprocess.run(["cargo", "run", "--offline", "-q", "--", "bodies-stdin"], cwd=here,
                     input="".join(json.dumps(b) + "\n" for b, _ in bodies),
                     check=True, capture_output=True, text=True).stdout.splitlines()
for (b, e), r in zip(bodies, got):
    actual = r if r == "ok" else json.loads(r)
    if actual != e:
        wrong += 1
        print(f"check_body_error({b!r}): the oracle says {actual}")
print(f"{len(bodies)} bodies checked")

stale = 0
for script in ["params_table.py", "params_cases.py", "streams_cases.py"]:
    stale += subprocess.run([sys.executable, os.path.join(here, script), "--check"]).returncode != 0
sys.exit(1 if missing or wrong or stale else 0)
