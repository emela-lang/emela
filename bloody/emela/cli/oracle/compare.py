#!/usr/bin/env python3
"""Compares the Blood `emela` executable with the oracle at the level of the command line: the
same command lines, on copies of the same inputs, in the same directories, compared byte for
byte on stdout, stderr, the exit status and every file under the case directory and the Pome
cache afterwards, with the permission bits of every file and directory there.

The driver's comparisons (`emela/driver/oracle/`) check its API; this checks the CLI layer on
top of it: argument parsing, help, version and usage errors, what each command prints and
writes, and the exit codes.

Cases:

- every project of the repository (a directory with `Pome.toml`) and every `.emel` file, outside
  hidden directories, `bloody`, `target` and `node_modules`: `check`, `fmt --check`, `fmt` (the
  files written are compared), `fmt -` with the file on stdin (files only), `build --target js`,
  `run` (when the oracle's build succeeds; not for `NOT_RUN`), `test` (when there are `@test`
  functions); the same `build`, `run` and `test` with `--target native` (commands `build-native`,
  `run-native` and `test-native`: the C compiler of the machine builds both outputs, and the
  executable is compared too); the same with `--target wasm` (`build-wasm`, `run-wasm` and
  `test-wasm`: the component is compared, and runs with the machine's wasmtime); projects also get `doc`, `doc --format md --out-dir docs` and
  `doctor`. A file's
  lines `# experimental: <name>` add `--experimental-<name>` to check, build, run and test. A
  file's case directory is a copy of the directory that holds it, so its imports resolve;
- `--help`, `-h`, `help ...` and `--version` of every command, usage errors (`USAGE`);
- `new`, `doc --std`, `doctor`, and the `pome` subcommands that work offline;
- `fmt`, `build`, `doc` and `new` over files and output that are already there with other modes,
  read-only, or in a read-only directory (command `modes`).

Each case runs in `<work>/cases/<n>/`: the input is copied there, the oracle runs, the result is
recorded, the directory is made again from the input, and the Blood executable runs, so both
print the same paths. Both are started through a link named `emela` (clap prints the file name
of argv[0]). The environment of both: the variables of coding agents removed, `NO_COLOR=1`,
`EMELA_POMEPROXY=off`, and `EMELA_POME_CACHE` in the work directory (emptied before each run).
Both run under the umask `--umask` (022 unless given). Stdin is the null device
unless the case gives one. `run` and `test` have a timeout; the oracle runs them twice, and a
program whose two runs differ or that runs past the timeout is not comparable.

Run from `bloody/` after `blood build emela.cli.main -o target/emela`:

    python3 emela/cli/oracle/compare.py [--blood PATH] [--oracle PATH] [--work DIR]
        [--only SUBSTRING] [--command NAME] [--jobs N] [--timeout SECONDS] [--lines N]
        [--umask OCTAL]

Prints each differing case with a diff, the cases that are not comparable (with the differences
that are expected, `EXPECTED`), then the numbers per command, and exits with 1 if any differs.
The six random characters of a temporary name in a `tempfile` error (` at path ".../.tmpXXXXXX"`)
are not compared.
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
ARGS = sys.argv[1:]


def take_option(name, default=None):
    if name in ARGS:
        i = ARGS.index(name)
        value = ARGS[i + 1]
        del ARGS[i:i + 2]
        return value
    return default


BLOOD = os.path.abspath(take_option("--blood", os.path.join(BLOODY, "target", "emela")))
ORACLE = os.path.abspath(os.path.expanduser(
    take_option("--oracle", "~/.cache/bloody-emela/emela-oracle-cc709495")))
WORK = take_option("--work")
ONLY = take_option("--only")
COMMAND = take_option("--command")
JOBS = int(take_option("--jobs", str(os.cpu_count() or 4)))
TIMEOUT = int(take_option("--timeout", "30"))
LINES = int(take_option("--lines", "20"))
UMASK = int(take_option("--umask", "022"), 8)

# Programs whose run is not compared, with the reason (paths from the repository).
NOT_RUN = {
    "examples/http-service": "an HTTP server: it never ends",
    "crates/emela-cli/tests/process/closed_stdout.emel": "it writes until its stdout is closed",
    "crates/emela-cli/tests/process/closed_stdout_immediate.emel": "it writes until its stdout is closed",
    "crates/emela-cli/tests/process/closed_stdout_suspend.emel": "it writes until its stdout is closed",
}

# Cases that differ on purpose, by command and label, with the reason.
EXPECTED = {
    ("lsp", "lsp"): "`emela lsp` is milestone 2: the Blood binary says that it is not ported yet",
}

AGENT_ENV_VARS = ["AI_AGENT", "CLAUDECODE", "CLAUDE_CODE", "GEMINI_CLI", "CODEX_SANDBOX",
                  "CODEX_THREAD_ID", "OPENCODE", "AUGMENT_AGENT", "JUNIE_DATA", "COPILOT_AGENT",
                  "COPILOT_CLI", "CURSOR_AGENT"]

COMMANDS = ["new", "check", "build", "run", "test", "fmt", "doc", "pome", "lsp", "doctor"]
POME_COMMANDS = ["add", "remove", "install", "update", "list", "verify"]

# Usage errors and other lines that end in clap's own output (help, version, errors).
USAGE = [
    [], ["--help"], ["-h"], ["--version"], ["-V"], ["help"], ["-hV"], ["-Vh"], ["--hel"],
    ["chek"], ["bild"], ["tset"], ["frobnicate"], ["--verbose"], ["-x"], ["-"], ["--"],
    ["help", "nope"], ["help", "pome", "nope"], ["help", "help"], ["help", "pome", "help"],
    ["pome"], ["pome", "--help"], ["pome", "instal"], ["pome", "-V"], ["pome", "help"],
    ["new"], ["new", "a", "b"], ["new", "--lib"], ["new", "a", "--lib=yes"], ["new", "a", "--lib", "--lib"],
    ["new", "--name", "a"], ["new", "a", "--version"],
    ["check", "a", "b"], ["check", "--target", "js"], ["check", "--out-dir"], ["check", "--nope"],
    ["build", "--target"], ["build", "--target", "foo"], ["build", "--target", "J"], ["build", "--target="],
    ["build", "--target", "js", "--target", "wasm"], ["build", "--out-dir"], ["build", "a", "b"],
    ["build", "--no-opt=1"], ["build", "--targt", "js"], ["build", "--version"], ["build", "-t", "js"],
    ["run", "a", "b"], ["run", "--target", "nat"], ["run", "--", "--help", "--version"], ["run", "-x"],
    ["test", "a", "b", "c"], ["test", "--reporter", "json"], ["test", "--reporter"], ["test", "--reporter", "pla"],
    ["test", "--reporter", "plain", "--reporter", "agent"],
    ["fmt", "-", "a.emel"], ["fmt", "a.emel", "-"], ["fmt", "-", "-"], ["fmt", "--check", "--check"],
    ["fmt", "--chek"], ["fmt", "--experimental-unsigned-int"], ["fmt", "--target", "js"],
    ["doc", "--std", "."], [ "doc", ".", "--std"], ["doc", "--format", "pdf"], ["doc", "--format"],
    ["doc", "--format", "md", "--format", "html"], ["doc", "a", "b"],
    ["lsp", "x"], ["lsp", "--stdio"],
    ["doctor", "--target", "c"], ["doctor", "--format", "yaml"], ["doctor", "a", "b"], ["doctor", "--json"],
    ["pome", "add"], ["pome", "add", "a", "b"], ["pome", "remove"], ["pome", "install", "x"],
    ["pome", "update", "a", "b"], ["pome", "list", "--all"], ["pome", "verify", "x"],
    ["pome", "add", "x", "--allow-externa"], ["pome", "add", "x", "--dev=1"],
    ["--experimental-unsigned-int", "check"], ["check", "--experimental-unsigned-int=1", "--help"],
    ["build", "--experimental-unsigned-int", "--help"],
]
for c in COMMANDS:
    USAGE += [[c, "--help"], [c, "-h"], ["help", c]]
for c in POME_COMMANDS:
    USAGE += [["pome", c, "--help"], ["pome", c, "-h"], ["help", "pome", c], ["pome", "help", c]]


def environment(cache):
    env = {k: v for k, v in os.environ.items() if k not in AGENT_ENV_VARS and k != "EMELA_NODE"}
    env["NO_COLOR"] = "1"
    env["EMELA_POMEPROXY"] = "off"
    env["EMELA_POME_CACHE"] = cache
    return env


def walk():
    for root, dirs, files in os.walk(REPO):
        dirs[:] = sorted(d for d in dirs if not d.startswith(".")
                         and d not in ("target", "node_modules", "bloody"))
        yield root, files


def read(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        return f.read()


def experimental(path):
    if not path.endswith(".emel"):
        return []
    return ["--experimental-" + m.group(1).strip()
            for m in re.finditer(r"^# experimental: (.*)$", read(path), re.M)]


def has_tests(path):
    if path.endswith(".emel"):
        return re.search(r"^\s*@test\b", read(path), re.M) is not None
    for sub in ["src", "test"]:
        for root, _, files in os.walk(os.path.join(path, sub)):
            for name in files:
                if name.endswith(".emel") and has_tests(os.path.join(root, name)):
                    return True
    return False


def not_run(path):
    rel = os.path.relpath(path, REPO)
    for prefix, reason in NOT_RUN.items():
        if rel == prefix or rel.startswith(prefix + "/"):
            return reason
    return None


class Case:
    """A command line run in a directory made from `source` (a directory copied, or nothing)."""

    def __init__(self, command, label, argv, source=None, cwd=".", stdin=None, timeout=None,
                 setup=None, repeat=False):
        self.command = command
        self.label = label
        self.argv = argv
        self.source = source
        self.cwd = cwd
        self.stdin = stdin
        self.timeout = timeout
        self.setup = setup
        self.repeat = repeat


def ignore_generated(_dir, names):
    return [n for n in names if n in ("target", "node_modules") or n.startswith(".")]


def make(case, d, cache):
    remove_tree(d)
    remove_tree(cache)
    if case.source:
        shutil.copytree(case.source, d, ignore=ignore_generated, symlinks=True)
    else:
        os.makedirs(d)
    if case.setup:
        case.setup(d)


def remove_tree(d):
    """Removes `d` even where it is read-only (the cache of Pomes, the `modes` cases)."""
    if not os.path.lexists(d):
        return
    for root, dirs, _ in os.walk(d):
        for name in dirs:
            p = os.path.join(root, name)
            if not os.path.islink(p):
                os.chmod(p, 0o755)
    if not os.path.islink(d):
        os.chmod(d, 0o755)
    shutil.rmtree(d, ignore_errors=True)


def run(binary, case, d, env):
    """(status, stdout, stderr, tree), or None past the timeout. The tree holds the case
    directory and, under `<cache>/`, the cache of Pomes."""
    proc = subprocess.Popen([binary] + case.argv, cwd=os.path.join(d, case.cwd), env=env,
                            stdin=subprocess.PIPE if case.stdin is not None else subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
    try:
        out, err = proc.communicate(case.stdin, timeout=case.timeout or 120)
    except subprocess.TimeoutExpired:
        os.killpg(proc.pid, 9)
        proc.communicate()
        return None
    files = tree(d)
    files.update(tree(env["EMELA_POME_CACHE"], "<cache>/"))
    return proc.returncode, out, err, files


def tree(d, prefix=""):
    """Each path under `d` (with `prefix`): (permission bits, contents). A link has no bits and
    is compared by where it points (it may point at a directory); a directory has no contents.
    A file the walk cannot read (a read-only directory of the cache) is read as nothing."""
    out = {}
    for root, dirs, files in os.walk(d):
        for name in dirs + files:
            p = os.path.join(root, name)
            rel = prefix + os.path.relpath(p, d)
            if os.path.islink(p):
                out[rel + " ->"] = (None, os.readlink(p).encode())
            elif os.path.isfile(p):
                mode = os.stat(p).st_mode & 0o7777
                try:
                    with open(p, "rb") as f:
                        out[rel] = (mode, f.read())
                except OSError as e:
                    out[rel] = (mode, ("unreadable: %s" % e.strerror).encode())
            elif name in dirs:
                out[rel + "/"] = (os.stat(p).st_mode & 0o7777, b"")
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


# A temporary file or directory named in a `tempfile` error ends in six random characters.
TEMP_NAME = re.compile(rb'( at path "[^"]*/\.tmp-?)[A-Za-z0-9]{6}"')


def compare(want, got):
    out = []
    if want[0] != got[0]:
        out.append("  status: oracle %d, blood %d" % (want[0], got[0]))
    for i, label in [(1, "stdout"), (2, "stderr")]:
        a = TEMP_NAME.sub(rb'\1XXXXXX"', want[i])
        b = TEMP_NAME.sub(rb'\1XXXXXX"', got[i])
        if a != b:
            out += diff(label, a, b)
    a, b = want[3], got[3]
    for name in sorted(set(a) | set(b)):
        if name not in a:
            out.append("  only blood writes %s" % name)
        elif name not in b:
            out.append("  only the oracle writes %s" % name)
        else:
            if a[name][0] != b[name][0]:
                out.append("  mode of %s: oracle %04o, blood %04o" % (name, a[name][0], b[name][0]))
            if a[name][1] != b[name][1]:
                out += diff(name, a[name][1], b[name][1])
    return out


def run_case(work, n, case):
    """("agree" | "differ" | "nc", details)."""
    d = os.path.join(work, "cases", str(n))
    cache = os.path.join(work, "cache", str(n))
    env = environment(cache)
    oracle = os.path.join(work, "bin", "oracle", "emela")
    blood = os.path.join(work, "bin", "blood", "emela")
    make(case, d, cache)
    want = run(oracle, case, d, env)
    if want is None:
        return "nc", "the oracle runs past %ds" % case.timeout
    if case.repeat:
        make(case, d, cache)
        again = run(oracle, case, d, env)
        if again is None or again != want:
            return "nc", "two runs of the oracle differ"
    make(case, d, cache)
    got = run(blood, case, d, env)
    remove_tree(d)
    remove_tree(cache)
    if got is None:
        return "differ", ["  blood runs past %ds" % case.timeout]
    out = compare(want, got)
    return ("differ", out) if out else ("agree", None)


def input_cases():
    projects = sorted(root for root, files in walk() if "Pome.toml" in files)
    files = sorted(os.path.join(root, name) for root, names in walk() for name in names
                   if name.endswith(".emel"))
    cases = []
    for p in projects:
        rel = os.path.relpath(p, REPO)
        flags = []
        cases += [
            Case("check", rel, ["check"], p),
            Case("fmt", rel, ["fmt", "--check"], p),
            Case("fmt", rel, ["fmt"], p),
            Case("build", rel, ["build", "--target", "js"], p),
            Case("doc", rel, ["doc"], p),
            Case("doc", rel, ["doc", "--format", "md", "--out-dir", "docs"], p),
            Case("doctor", rel, ["doctor"], p),
            Case("doctor", rel, ["doctor", "--format", "json"], p),
        ]
        cases.append(Case("build-native", rel, ["build", "--target", "native"], p))
        cases.append(Case("build-wasm", rel, ["build", "--target", "wasm"], p))
        if not not_run(p):
            cases.append(Case("run", rel, ["run"], p, timeout=TIMEOUT, repeat=True))
            cases.append(Case("run-native", rel, ["run", "--target", "native"], p, timeout=TIMEOUT, repeat=True))
            cases.append(Case("run-wasm", rel, ["run", "--target", "wasm"], p, timeout=TIMEOUT, repeat=True))
        if has_tests(p):
            cases.append(Case("test", rel, ["test"], p, timeout=TIMEOUT, repeat=True))
            cases.append(Case("test-native", rel, ["test", "--target", "native"], p, timeout=TIMEOUT, repeat=True))
            cases.append(Case("test-wasm", rel, ["test", "--target", "wasm"], p, timeout=TIMEOUT, repeat=True))
    for f in files:
        rel = os.path.relpath(f, REPO)
        src = os.path.dirname(f)
        name = os.path.basename(f)
        flags = experimental(f)
        with open(f, "rb") as h:
            text = h.read()
        cases += [
            Case("check", rel, ["check", name] + flags, src),
            Case("fmt", rel, ["fmt", "--check", name], src),
            Case("fmt", rel, ["fmt", name], src),
            Case("fmt", rel, ["fmt", "-"], None, stdin=text),
            Case("fmt", rel, ["fmt", "--check", "-"], None, stdin=text),
            Case("build", rel, ["build", name, "--target", "js"] + flags, src),
            Case("build-native", rel, ["build", name, "--target", "native"] + flags, src),
            Case("build-wasm", rel, ["build", name, "--target", "wasm"] + flags, src),
        ]
        if not not_run(f):
            cases.append(Case("run", rel, ["run", name] + flags, src, timeout=TIMEOUT, repeat=True))
            cases.append(Case("run-native", rel, ["run", name, "--target", "native"] + flags, src,
                              timeout=TIMEOUT, repeat=True))
            cases.append(Case("run-wasm", rel, ["run", name, "--target", "wasm"] + flags, src,
                              timeout=TIMEOUT, repeat=True))
        if has_tests(f):
            cases.append(Case("test", rel, ["test", name] + flags, src, timeout=TIMEOUT, repeat=True))
            cases.append(Case("test-native", rel, ["test", name, "--target", "native"] + flags, src,
                              timeout=TIMEOUT, repeat=True))
            cases.append(Case("test-wasm", rel, ["test", name, "--target", "wasm"] + flags, src,
                              timeout=TIMEOUT, repeat=True))
    return cases


def write(d, files):
    for path, text in files.items():
        p = os.path.join(d, path)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w") as f:
            f.write(text)


def chmod(d, modes):
    for path, mode in modes.items():
        os.chmod(os.path.join(d, path), mode)


def mode_cases():
    messy = "fn  main()  {\n  ()\n}\n"
    main = {"main.emel": messy}
    js = "target/emela/js"
    stale = dict(main)
    stale[js + "/main.mjs"] = "stale\n"
    cases = []
    for label, files, modes, argv in [
        ("fmt keeps 0640", main, {"main.emel": 0o640}, ["fmt", "main.emel"]),
        ("fmt keeps 0600", main, {"main.emel": 0o600}, ["fmt", "main.emel"]),
        ("fmt of a read-only file", main, {"main.emel": 0o444}, ["fmt", "main.emel"]),
        ("fmt in a read-only directory", {"src/main.emel": messy, "Pome.toml": ""}, {"src": 0o555}, ["fmt"]),
        ("build keeps 0600", stale, {js + "/main.mjs": 0o600}, ["build", "main.emel", "--target", "js"]),
        ("build keeps 0755", stale, {js + "/main.mjs": 0o755}, ["build", "main.emel", "--target", "js"]),
        ("build over a read-only file", stale, {js + "/main.mjs": 0o444}, ["build", "main.emel", "--target", "js"]),
        ("build into a read-only directory", stale, {js: 0o555}, ["build", "main.emel", "--target", "js"]),
        ("build under a read-only directory", main, {".": 0o555}, ["build", "main.emel", "--target", "js"]),
        ("build-wasm over a read-only file", dict(main, **{"target/emela/wasm/main.wasm": ""}),
         {"target/emela/wasm/main.wasm": 0o444}, ["build", "main.emel", "--target", "wasm"]),
        ("build-native keeps 0600", dict(main, **{"target/emela/native/main.c": ""}),
         {"target/emela/native/main.c": 0o600}, ["build", "main.emel", "--target", "native"]),
        ("new in a read-only directory", {"keep.txt": ""}, {".": 0o555}, ["new", "hello"]),
        ("doc over a read-only page", {"Pome.toml": "", "src/lib.emel": "/// One.\npub fn one() -> Int { 1 }\n",
                                       "docs/index.md": ""},
         {"docs/index.md": 0o444}, ["doc", "--format", "md", "--out-dir", "docs"]),
        ("doc keeps 0600", {"Pome.toml": "", "src/lib.emel": "/// One.\npub fn one() -> Int { 1 }\n",
                            "docs/index.md": ""},
         {"docs/index.md": 0o600}, ["doc", "--format", "md", "--out-dir", "docs"]),
    ]:
        cases.append(Case("modes", label, argv,
                          setup=lambda d, f=files, m=modes: (write(d, f), chmod(d, m))))
    # `Pome.toml` and `Pome.lock` rewritten by `pome`: through a link, read-only, and kept modes.
    app = "[pome]\nname = \"github.com/me/app\"\nversion = \"0.1.0\"\nemela = \"0.21.0\"\n\n[dependencies]\n\n[replace]\n\"github.com/acme/value\" = { path = \"../value\" }\n"
    value = {"value/Pome.toml": "[pome]\nname = \"github.com/acme/value\"\nversion = \"0.1.0\"\nemela = \"0.21.0\"\n",
             "value/src/lib.emel": "pub fn answer() -> Int { 7 }\n"}

    def linked(d, mode):
        write(d, dict(value, **{"app/real.toml": app, "app/src/main.emel": "fn main() {}\n"}))
        os.symlink("real.toml", os.path.join(d, "app/Pome.toml"))
        chmod(d, {"app/real.toml": mode})

    def plain(d, modes):
        write(d, dict(value, **{"app/Pome.toml": app, "app/src/main.emel": "fn main() {}\n"}))
        chmod(d, modes)

    add = ["pome", "add", "github.com/acme/value@v0.1.0"]
    for label, setup, argv in [
        ("pome add through a linked manifest", lambda d: linked(d, 0o640), add),
        ("pome install through a linked manifest", lambda d: linked(d, 0o640), ["pome", "install"]),
        ("pome add keeps 0600", lambda d: plain(d, {"app/Pome.toml": 0o600}), add),
        ("pome add over a read-only manifest", lambda d: plain(d, {"app/Pome.toml": 0o444}), add),
        ("pome add in a read-only project", lambda d: plain(d, {"app": 0o555}), add),
    ]:
        cases.append(Case("modes", label, argv, cwd="app", setup=setup))
    return cases


def fixed_cases():
    cases = [Case("usage", " ".join(a) or "(none)", a) for a in USAGE]
    cases.append(Case("lsp", "lsp", ["lsp"], stdin=b""))
    for argv in [["new", "hello"], ["new", "github:alice/json-codec", "--lib"],
                 ["new", "github.com/alice/hello"], ["new", "emela-json"], ["new", "Hello"],
                 ["new", "a/b"], ["new", ""], ["new", "x", "--lib"]]:
        cases.append(Case("new", " ".join(argv), argv))
    cases.append(Case("new", "new hello (exists)", ["new", "hello"],
                      setup=lambda d: write(d, {"hello/keep.txt": "kept\n"})))
    cases.append(Case("new", "new hello (empty dir exists)", ["new", "hello"],
                      setup=lambda d: os.makedirs(os.path.join(d, "hello"))))
    for argv in [["doc", "--std"], ["doc", "--std", "--format", "md"],
                 ["doc", "--std", "--out-dir", "out"]]:
        cases.append(Case("doc", " ".join(argv), argv))
    cases.append(Case("doc", "doc (no project)", ["doc"]))
    for argv in [["doctor"], ["doctor", "--format", "json"], ["doctor", "--target", "js"],
                 ["doctor", "--target", "native"], ["doctor", "--target", "wasm", "--format", "json"]]:
        cases.append(Case("doctor", " ".join(argv), argv))
    for target in ["wasm", "cobol"]:
        cases.append(Case("doctor", "doctor in a project with target %s" % target, ["doctor"],
                          setup=lambda d, t=target: write(d, {"Pome.toml": "[build]\ntarget = \"%s\"\n" % t,
                                                              "src/main.emel": "fn main() {}\n"})))
    app = {"Pome.toml": "[pome]\nname = \"github.com/me/app\"\nversion = \"0.1.0\"\nemela = \"0.21.0\"\n\n[dependencies]\n",
           "src/main.emel": "fn main() {}\n"}
    dep = dict(app)
    dep["Pome.toml"] += "\"github.com/acme/x\" = \"v1.0.0\"\n"
    replaced = {
        "app/Pome.toml": "[pome]\nname = \"github.com/me/app\"\nversion = \"0.1.0\"\nemela = \"0.21.0\"\n\n[dependencies]\n\"github.com/acme/value\" = \"v0.1.0\"\n\n[replace]\n\"github.com/acme/value\" = { path = \"../value\" }\n",
        "app/src/main.emel": "import Value\nfn main() { dbg(Value.answer()) }\n",
        "value/Pome.toml": "[pome]\nname = \"github.com/acme/value\"\nversion = \"0.1.0\"\nemela = \"0.21.0\"\n",
        "value/src/lib.emel": "pub fn answer() -> Int { 7 }\n",
    }
    for label, files, argv, cwd in [
        ("no project", {}, ["pome", "install"], "."),
        ("empty", app, ["pome", "install"], "."),
        ("empty from src", app, ["pome", "install"], "src"),
        ("empty", app, ["pome", "list"], "."),
        ("empty", app, ["pome", "verify"], "."),
        ("empty", app, ["pome", "update"], "."),
        ("empty", app, ["pome", "add", "not a path"], "."),
        ("empty", app, ["pome", "add", "github.com/acme/y@v1.0.0"], "."),
        ("empty", app, ["pome", "add", "github.com/acme/y@v2.0.0"], "."),
        ("empty", app, ["pome", "remove", "github.com/acme/none"], "."),
        ("dependency", dep, ["pome", "install"], "."),
        ("dependency", dep, ["pome", "list"], "."),
        ("dependency", dep, ["pome", "verify"], "."),
        ("dependency", dep, ["pome", "remove", "github.com/acme/x"], "."),
        ("dependency", dep, ["check"], "."),
        ("replaced", replaced, ["pome", "install"], "app"),
        ("replaced", replaced, ["pome", "list"], "app"),
        ("replaced", replaced, ["run"], "app"),
        ("replaced", replaced, ["pome", "update"], "app"),
        ("replaced", replaced, ["pome", "add", "github.com/acme/value@v0.1.0"], "app"),
        ("replaced", replaced, ["pome", "add", "github.com/acme/value@v0.1.0", "--dev"], "app"),
        ("replaced", replaced, ["pome", "remove", "github.com/acme/value"], "app"),
    ]:
        cases.append(Case("pome", "%s: %s" % (label, " ".join(argv)), argv, cwd=cwd,
                          setup=lambda d, f=files: write(d, f)))
    return cases


def main():
    os.umask(UMASK)
    work = os.path.abspath(WORK or tempfile.mkdtemp(prefix="emela-cli-compare-"))
    os.makedirs(work, exist_ok=True)
    for side, binary in [("oracle", ORACLE), ("blood", BLOOD)]:
        d = os.path.join(work, "bin", side)
        os.makedirs(d, exist_ok=True)
        link = os.path.join(d, "emela")
        if os.path.lexists(link):
            os.remove(link)
        os.symlink(binary, link)
    cases = fixed_cases() + mode_cases() + input_cases()
    if ONLY:
        cases = [c for c in cases if ONLY in c.label or ONLY in " ".join(c.argv)]
    if COMMAND:
        cases = [c for c in cases if c.command == COMMAND]
    with concurrent.futures.ThreadPoolExecutor(max_workers=JOBS) as pool:
        results = list(pool.map(lambda a: run_case(work, *a), enumerate(cases)))
    counts = {}
    not_comparable = []
    for case, (kind, details) in zip(cases, results):
        c = counts.setdefault(case.command, {"agree": 0, "differ": 0, "nc": 0})
        line = "%s [%s] %s" % (case.command, case.label, " ".join(case.argv))
        reason = EXPECTED.get((case.command, case.label))
        if kind == "differ" and reason:
            kind = "nc"
            details = "expected difference: " + reason
        c[kind] += 1
        if kind == "differ":
            print("== " + line)
            for l in details:
                print(l)
        elif kind == "nc":
            not_comparable.append("-- not comparable: %s (%s)" % (line, details))
    for line in not_comparable:
        print(line)
    print("%d cases in %s" % (len(cases), work))
    for command in sorted(counts):
        c = counts[command]
        print("%s: %d agree, %d differ, %d not comparable" % (command, c["agree"], c["differ"], c["nc"]))
    sys.exit(1 if any(c["differ"] for c in counts.values()) else 0)


if __name__ == "__main__":
    main()
