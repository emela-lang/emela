#!/usr/bin/env python3
"""Compares `emela build --target js`, `emela run` and `emela test` of the Blood port with the
oracle, byte for byte.

Inputs: every project of the repository (a directory with `Pome.toml`) and every `.emel` file,
outside hidden directories, `target` and `node_modules`, passed as absolute paths. A file
enables the experimental features its lines `# experimental: <name>` name
(`--experimental-<name>`), as the repository's test harnesses do.

For each input:

- build: `build <path> --target js --out-dir <dir>/build-out`; the exit status, stdout, stderr and
  the whole output tree are compared.
- run: when the oracle's build succeeds, `run <path> --target js --out-dir <dir>/run-out` in
  `<dir>/run-cwd` with stdin closed and a timeout; the exit status, stdout and stderr are
  compared. The oracle runs twice: a program that does not end within the timeout, or whose two
  runs differ (time, randomness), is not comparable, and so are those of `NOT_RUN` (servers).
- test: when the input has `@test` functions (in the file, or in the `.emel` files of the
  project), `test <path> --target js --out-dir <dir>/test-out` in `<dir>/test-cwd`, compared the
  same way. The reporter is the one picked for a stdout that is not a terminal: `plain`, or
  `agent` with `--agent` (`AI_AGENT=1`); the other variables of coding agents are removed from
  the environment of both sides, and `NO_COLOR=1`.

Both sides use the same directories (the oracle's are moved aside before the Blood side runs), so
the paths they print agree. `EMELA_POMEPROXY=off` keeps both from fetching: a dependency missing
from the Pome cache makes the input not comparable. The Blood side is `run_tests.blood` (the test
`oracle_run_comparison`), run with `EMELA_DRIVER_ORACLE_RUN_INPUTS` and
`EMELA_DRIVER_ORACLE_RUN_OUT` in `--jobs` processes over slices of the inputs.

Run from `bloody/`:

    python3 emela/driver/oracle/run_compare.py [ORACLE] [--only SUBSTRING] [--work DIR]
        [--lines N] [--jobs N] [--timeout SECONDS] [--agent] [--no-opt] [--update-fixed]

ORACLE defaults to `~/.cache/bloody-emela/emela-oracle-cc709495`. `--only` keeps the inputs whose
path contains SUBSTRING. `--work` is where both sides write (a new temporary directory by
default; it is kept). `--lines` limits the diff shown per step (default 20; 0 for all).
`--jobs` is the number of Blood processes (default 4), `--timeout` the time a program may run,
in seconds (default 60). `--no-opt` runs every step of both sides with the hidden flag
`--no-opt` (no IR optimisation passes).
`--update-fixed` rewrites `js_parity/expected/<name>.mjs` of the fixed set of
`js_parity_tests.blood` from the oracle and compares nothing. Prints the differing steps with a
diff, the steps that are not comparable, then the numbers per step, and exits with 1 if any
differs.
"""

import concurrent.futures
import difflib
import os
import re
import shutil
import subprocess
import sys
import tempfile

BLOODY = os.getcwd()
REPO = os.path.dirname(BLOODY)
HERE = os.path.join(BLOODY, "emela", "driver", "oracle")

ARGS = sys.argv[1:]


def take_option(name):
    if name in ARGS:
        i = ARGS.index(name)
        value = ARGS[i + 1]
        del ARGS[i:i + 2]
        return value
    return None


def take_flag(name):
    if name in ARGS:
        ARGS.remove(name)
        return True
    return False


ONLY = take_option("--only")
WORK = take_option("--work")
LINES = int(take_option("--lines") or "20")
JOBS = int(take_option("--jobs") or "4")
TIMEOUT = int(take_option("--timeout") or "60")
AGENT = take_flag("--agent")
NO_OPT = take_flag("--no-opt")
UPDATE_FIXED = take_flag("--update-fixed")
ORACLE = ARGS[0] if ARGS else os.path.expanduser("~/.cache/bloody-emela/emela-oracle-cc709495")

# Programs whose run is not compared, with the reason (paths from the repository).
NOT_RUN = {
    "examples/http-service": "an HTTP server: it never ends",
    # They write until the reader closes their standard output.
    "crates/emela-cli/tests/process/closed_stdout.emel": "it writes until its stdout is closed",
    "crates/emela-cli/tests/process/closed_stdout_immediate.emel": "it writes until its stdout is closed",
    "crates/emela-cli/tests/process/closed_stdout_suspend.emel": "it writes until its stdout is closed",
}

# `[cmd.test.reporter]`: the variables that mean a coding agent runs the command.
AGENT_ENV_VARS = ["AI_AGENT", "CLAUDECODE", "CLAUDE_CODE", "GEMINI_CLI", "CODEX_SANDBOX",
                  "CODEX_THREAD_ID", "OPENCODE", "AUGMENT_AGENT", "JUNIE_DATA", "COPILOT_AGENT",
                  "COPILOT_CLI", "CURSOR_AGENT"]


def environment():
    env = {k: v for k, v in os.environ.items() if k not in AGENT_ENV_VARS and k != "EMELA_NODE"}
    env["NO_COLOR"] = "1"
    env["EMELA_POMEPROXY"] = "off"
    if AGENT:
        env["AI_AGENT"] = "1"
    return env


ENV = environment()


def walk():
    for root, dirs, files in os.walk(REPO):
        dirs[:] = sorted(d for d in dirs
                         if not d.startswith(".") and d != "target" and d != "node_modules")
        yield root, files


def read(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        return f.read()


def experimental(path):
    if not path.endswith(".emel"):
        return []
    return [m.group(1).strip() for m in re.finditer(r"^# experimental: (.*)$", read(path), re.M)]


def has_tests(path):
    if path.endswith(".emel"):
        return re.search(r"^\s*@test\b", read(path), re.M) is not None
    for sub in ["src", "test"]:
        for root, _, files in os.walk(os.path.join(path, sub)):
            for name in files:
                if name.endswith(".emel") and has_tests(os.path.join(root, name)):
                    return True
    return False


def inputs():
    projects = sorted(root for root, files in walk() if "Pome.toml" in files)
    files = sorted(os.path.join(root, name) for root, names in walk() for name in names
                   if name.endswith(".emel"))
    out = projects + files
    if ONLY:
        out = [p for p in out if ONLY in p]
    return out


def not_run(path):
    rel = os.path.relpath(path, REPO)
    for prefix, reason in NOT_RUN.items():
        if rel == prefix or rel.startswith(prefix + "/"):
            return reason
    return None


def fresh(d):
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)


def run_oracle(args, cwd, timeout=None):
    """(status, stdout bytes, stderr bytes), or None when it ran past `timeout`."""
    proc = subprocess.Popen([ORACLE] + args, cwd=cwd, env=ENV, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
    try:
        out, err = proc.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        os.killpg(proc.pid, 9)
        proc.communicate()
        return None
    return proc.returncode, out, err


def flags(path):
    return ["--experimental-" + name for name in experimental(path)] + (["--no-opt"] if NO_OPT else [])


def oracle_input(work, i, path):
    """Runs the oracle's steps of input `i` under `<work>/<i>/`. Returns the steps the Blood side
    runs and the reasons of those that are not comparable."""
    d = os.path.join(work, str(i))
    os.makedirs(d, exist_ok=True)
    steps = "b"
    reasons = {}
    built = run_oracle(["build", path, "--target", "js", "--out-dir", os.path.join(d, "build-out")]
                       + flags(path), BLOODY)
    write_step(d, "build", built)
    if built[0] == 0:
        reason = not_run(path)
        if reason is None:
            reason = repeated(d, "run", path)
        if reason is None:
            steps += "r"
        else:
            reasons["run"] = reason
    if has_tests(path):
        reason = repeated(d, "test", path)
        if reason is None:
            steps += "t"
        else:
            reasons["test"] = reason
    return steps, reasons


def repeated(d, step, path):
    """Runs `run` or `test` twice; the reason it is not comparable, or None."""
    results = []
    for _ in range(2):
        out = os.path.join(d, step + "-out")
        cwd = os.path.join(d, step + "-cwd")
        shutil.rmtree(out, ignore_errors=True)
        fresh(cwd)
        r = run_oracle([step, path, "--target", "js", "--out-dir", out] + flags(path), cwd, TIMEOUT)
        if r is None:
            return "the oracle's program does not end within %ds" % TIMEOUT
        results.append(r)
    if results[0] != results[1]:
        return "two runs of the oracle differ"
    write_step(d, step, results[0])
    return None


def write_step(d, step, result):
    status, out, err = result
    with open(os.path.join(d, step + ".status"), "w") as f:
        f.write("exit %d" % status)
    with open(os.path.join(d, step + ".stdout"), "wb") as f:
        f.write(out)
    with open(os.path.join(d, step + ".stderr"), "wb") as f:
        f.write(err)


def blood_side(work, lines):
    """Runs the Blood harness over `lines` in `JOBS` processes."""
    slices = [lines[k::JOBS] for k in range(JOBS)]
    procs = []
    for k, part in enumerate(slices):
        if not part:
            continue
        list_path = os.path.join(work, "inputs-%d.txt" % k)
        with open(list_path, "w") as f:
            f.write("".join(part))
        env = dict(ENV, EMELA_DRIVER_ORACLE_RUN_INPUTS=list_path, EMELA_DRIVER_ORACLE_RUN_OUT=work,
                   EMELA_DRIVER_ORACLE_RUN_TIMEOUT=str(TIMEOUT),
                   EMELA_DRIVER_ORACLE_RUN_NO_OPT="1" if NO_OPT else "")
        log = open(os.path.join(work, "blood-%d.log" % k), "w")
        procs.append((subprocess.Popen(
            ["blood", "test", "--release", "--timeout", "14400", "emela/driver/oracle/run_tests.blood"],
            env=env, cwd=BLOODY, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT), log))
    for proc, log in procs:
        proc.wait()
        log.close()


def read_step(d, step):
    """(status line, stdout, stderr) of a step, or None if it was not written."""
    path = os.path.join(d, step + ".status")
    if not os.path.exists(path):
        return None
    with open(path) as f:
        status = f.read()
    with open(os.path.join(d, step + ".stdout"), "rb") as f:
        out = f.read()
    with open(os.path.join(d, step + ".stderr"), "rb") as f:
        err = f.read()
    return status, out, err


def tree(d):
    out = {}
    for root, _, files in os.walk(d):
        for name in files:
            p = os.path.join(root, name)
            with open(p, "rb") as f:
                out[os.path.relpath(p, d)] = f.read()
    return out


def diff(label, want, got):
    want = want.decode("utf-8", "replace").splitlines()
    got = got.decode("utf-8", "replace").splitlines()
    lines = list(difflib.unified_diff(want, got, "oracle " + label, "blood " + label, lineterm="", n=1))
    shown = lines[:LINES] if LINES else lines
    out = ["  " + line for line in shown]
    if LINES and len(lines) > LINES:
        out.append("  ... (%d more lines)" % (len(lines) - LINES))
    return out


def compare_step(oracle_dir, blood_dir, step):
    """The lines describing the differences of a step (empty when it agrees), or a str: the reason
    it is not comparable."""
    want = read_step(oracle_dir, step)
    got = read_step(blood_dir, step)
    if got is None:
        return "the Blood harness wrote no result (see blood-*.log)"
    if got[0].startswith("not-comparable "):
        return got[0][len("not-comparable "):]
    out = []
    if want[0] != got[0]:
        out.append("  status: oracle %s, blood %s" % (want[0], got[0]))
    if want[1] != got[1]:
        out += diff("stdout", want[1], got[1])
    if want[2] != got[2]:
        out += diff("stderr", want[2], got[2])
    if step == "build":
        a = tree(os.path.join(oracle_dir, "build-out"))
        b = tree(os.path.join(blood_dir, "build-out"))
        for name in sorted(set(a) | set(b)):
            if name not in a:
                out.append("  only blood writes %s" % name)
            elif name not in b:
                out.append("  only the oracle writes %s" % name)
            elif a[name] != b[name]:
                out += diff(name, a[name], b[name])
    return out


def update_fixed():
    text = read(os.path.join(HERE, "js_parity_tests.blood"))
    c = os.path.join(REPO, "crates/emela-codegen-c/tests/programs")
    o = os.path.join(REPO, "crates/emela-driver/tests/programs/opt")
    work = tempfile.mkdtemp(prefix="js-parity-")
    fixed = re.findall(r'\("(\w+)", "([^"]+)"\)', text)
    for name, path in fixed:
        path = path.replace("$c", c).replace("$o", o)
        if path.startswith("../"):
            path = os.path.join(REPO, path[3:])
        out = os.path.join(work, name)
        r = run_oracle(["build", path, "--target", "js", "--out-dir", out] + flags(path), BLOODY)
        if r[0] != 0:
            sys.exit("the oracle does not build %s" % path)
        shutil.copyfile(os.path.join(out, "main.mjs"),
                        os.path.join(HERE, "js_parity", "expected", name + ".mjs"))
    print("updated %d files" % len(fixed))


def main():
    if UPDATE_FIXED:
        update_fixed()
        return
    paths = inputs()
    work = os.path.abspath(WORK or tempfile.mkdtemp(prefix="emela-run-compare-"))
    oracle_work = work + ".oracle"
    shutil.rmtree(work, ignore_errors=True)
    shutil.rmtree(oracle_work, ignore_errors=True)
    os.makedirs(work)
    with concurrent.futures.ThreadPoolExecutor(max_workers=os.cpu_count() or 4) as pool:
        planned = list(pool.map(lambda a: oracle_input(work, *a), enumerate(paths)))
    os.rename(work, oracle_work)
    os.makedirs(work)
    lines = []
    for i, path in enumerate(paths):
        steps, _ = planned[i]
        lines.append("%d\t%s\t%s\t%s\n" % (i, steps, ",".join(experimental(path)), path))
    blood_side(work, lines)
    counts = {step: [0, 0, 0] for step in ["build", "run", "test"]}
    not_comparable = []
    for i, path in enumerate(paths):
        shown = os.path.relpath(path, REPO)
        steps, reasons = planned[i]
        for step, letter in [("build", "b"), ("run", "r"), ("test", "t")]:
            if step in reasons:
                counts[step][2] += 1
                not_comparable.append((step, shown, reasons[step]))
                continue
            if letter not in steps:
                continue
            result = compare_step(os.path.join(oracle_work, str(i)), os.path.join(work, str(i)), step)
            if isinstance(result, str):
                counts[step][2] += 1
                not_comparable.append((step, shown, result))
            elif result:
                counts[step][1] += 1
                print("== %s %s (%d)" % (step, shown, i))
                for line in result:
                    print(line)
            else:
                counts[step][0] += 1
    for step, shown, reason in not_comparable:
        print("-- not comparable: %s %s (%s)" % (step, shown, reason))
    print("%d inputs; outputs in %s and %s" % (len(paths), oracle_work, work))
    for step, (agree, differ, nc) in counts.items():
        print("%s: %d agree, %d differ, %d not comparable" % (step, agree, differ, nc))
    sys.exit(1 if any(c[1] for c in counts.values()) else 0)


if __name__ == "__main__":
    main()
