#!/usr/bin/env python3
"""Compares `emela lsp` of the Blood executable with the oracle's over stdio: the same scripted
sessions, in the same directories, compared byte for byte on every message the server writes
(the `Content-Length` header included), its exit status and its standard error.

A session is a project (files written to `<work>/cases/<n>/`) and a list of steps: messages to
send, and changes to the files on disk between them. Each step's output is compared separately:

- A request's step ends with its response (requests never publish diagnostics).
- A notification's step (and the handshake) has no end the client can see: the oracle's ends
  when it has written nothing for `--quiet` seconds, and the Blood executable's when it has
  written as many messages as the oracle did, then nothing more for a short while. A message the
  Blood executable writes later, or never, is a difference.

The steps are sent one at a time: the oracle reads with a thread over a rendezvous channel, and
messages that arrive together are handled in an order that depends on timing.

Sessions:

- `manual_cases`: the scenarios of `crates/emela-lsp/tests/server/*.rs` (opening, changing,
  closing and watching files, diagnostics, formatting, the requests and their edge cases, the
  copies of the bundled core and std, the lifecycle), written against files on disk; and params
  that `lsp-types` refuses or accepts in an unusual shape, in requests (`InvalidParams` and its
  message), notifications (ignored) and `initialize` (the server stops with the message); and
  bodies with numbers out of range in every phase, bodies that are not JSON or not a message,
  messages in unusual shapes, and broken framing (`lsp-server`'s reader stops at them).
- `generated_cases`: the repository's projects and `.emel` files (examples, test programs, the
  laws suite, a sample of the C backend's programs). The file is opened, every request the server
  supports is sent at sampled identifiers, after dots and parentheses, and on whole ranges, the
  file is broken and repaired with `didChange`, saved and closed.

Both executables run with `HOME` in the work directory (the copies of the bundled sources go
there; it is emptied before each run), `EMELA_POMEPROXY=off` and the variables of coding agents
removed.

Run from `bloody/` after `blood build emela.cli.main -o target/emela`:

    python3 emela/cli/oracle/lsp_compare.py [--blood PATH] [--oracle PATH] [--work DIR]
        [--only SUBSTRING] [--jobs N] [--quiet SECONDS] [--samples N] [--lines N]

Prints each differing step with a diff, then the numbers, and exits with 1 if any step differs.
"""

import concurrent.futures
import difflib
import json
import os
import queue
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time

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
JOBS = int(take_option("--jobs", str(max(1, (os.cpu_count() or 4) // 2))))
QUIET = float(take_option("--quiet", "1.0"))
SAMPLES = int(take_option("--samples", "24"))
LINES = int(take_option("--lines", "40"))
# How long a step may take before the server counts as silent.
STEP_TIMEOUT = 120.0

AGENT_VARS = ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CODEX_SANDBOX", "CODEX_THREAD_ID",
              "CURSOR_AGENT", "GEMINI_CLI", "AGENT", "AI_AGENT", "OPENCODE", "AMP_CURRENT_THREAD_ID"]


def path_to_uri(path):
    """The URI of a path as the server spells it (`emela.lsp.path_to_uri`)."""
    out = "file://"
    for b in path.encode("utf-8"):
        c = chr(b)
        if c.isascii() and (c.isalnum() or c in "/-._~"):
            out += c
        else:
            out += "%%%02X" % b
    return out


def utf16_col(line, index):
    return len(line[:index].encode("utf-16-le")) // 2


# ---------------------------------------------------------------------------------------------
# Sessions

class Case:
    """A project and the steps of a session. Steps: ("send", message dict), ("raw", body bytes),
    ("bytes", bytes sent as they are, without a header),
    ("write", rel, text), ("delete", rel). `{root}` in a message is the URI of the case
    directory."""

    def __init__(self, name, files, steps, root=True, capabilities=None, initialize=True):
        self.name = name
        self.files = files
        self.steps = []
        self.next_id = 1
        if initialize:
            self.request("initialize", {"capabilities": capabilities or {}, "rootUri": "{root}" if root else None})
            self.notify("initialized", {})
        for step in steps:
            step(self)
        if initialize:
            self.request("shutdown", None)
            self.notify("exit", None)

    def request(self, method, params):
        message = {"jsonrpc": "2.0", "id": self.next_id, "method": method}
        if params is not None:
            message["params"] = params
        self.next_id += 1
        self.steps.append(("send", message))

    def notify(self, method, params):
        message = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            message["params"] = params
        self.steps.append(("send", message))


def uri(rel):
    return "{root}/" + rel


def doc(rel):
    return {"uri": uri(rel)}


def pos(line, character):
    return {"line": line, "character": character}


def rng(a, b):
    return {"start": pos(*a), "end": pos(*b)}


def open_(rel, version, text):
    return lambda c: c.notify("textDocument/didOpen", {"textDocument": {"uri": uri(rel), "languageId": "emela", "version": version, "text": text}})


def change(rel, version, text):
    return lambda c: c.notify("textDocument/didChange", {"textDocument": {"uri": uri(rel), "version": version}, "contentChanges": [{"text": text}]})


def save(rel, text=None):
    params = {"textDocument": doc(rel)}
    if text is not None:
        params["text"] = text
    return lambda c: c.notify("textDocument/didSave", params)


def close(rel):
    return lambda c: c.notify("textDocument/didClose", {"textDocument": doc(rel)})


def watched(*changes):
    return lambda c: c.notify("workspace/didChangeWatchedFiles", {"changes": [{"uri": uri(rel), "type": t} for rel, t in changes]})


def write(rel, text):
    return lambda c: c.steps.append(("write", rel, text))


def delete(rel):
    return lambda c: c.steps.append(("delete", rel))


def req(method, params):
    return lambda c: c.request(method, params)


def note(method, params):
    return lambda c: c.notify(method, params)


def raw(data):
    return lambda c: c.steps.append(("raw", data))


def unframed(data):
    return lambda c: c.steps.append(("bytes", data))


def at(method, rel, line, character, **extra):
    params = {"textDocument": doc(rel), "position": pos(line, character)}
    params.update(extra)
    return req(method, params)


def requests_at(rel, line, character):
    """Every position request at one place."""
    return [
        at("textDocument/hover", rel, line, character),
        at("textDocument/definition", rel, line, character),
        at("textDocument/typeDefinition", rel, line, character),
        at("textDocument/implementation", rel, line, character),
        at("textDocument/references", rel, line, character, context={"includeDeclaration": True}),
        at("textDocument/references", rel, line, character, context={"includeDeclaration": False}),
        at("textDocument/documentHighlight", rel, line, character),
        at("textDocument/prepareRename", rel, line, character),
        at("textDocument/completion", rel, line, character),
        at("textDocument/signatureHelp", rel, line, character),
        req("textDocument/selectionRange", {"textDocument": doc(rel), "positions": [pos(line, character)]}),
    ]


def whole_file_requests(rel, text):
    lines = text.split("\n")
    end = (len(lines) - 1, utf16_col(lines[-1], len(lines[-1])))
    out = [
        req("textDocument/documentSymbol", {"textDocument": doc(rel)}),
        req("textDocument/foldingRange", {"textDocument": doc(rel)}),
        req("textDocument/semanticTokens/full", {"textDocument": doc(rel)}),
        req("textDocument/semanticTokens/range", {"textDocument": doc(rel), "range": rng((0, 0), (max(0, len(lines) // 2), 0))}),
        req("textDocument/inlayHint", {"textDocument": doc(rel), "range": rng((0, 0), (10000, 0))}),
        req("textDocument/inlayHint", {"textDocument": doc(rel), "range": rng((0, 0), end)}),
        req("textDocument/documentLink", {"textDocument": doc(rel)}),
        req("textDocument/formatting", {"textDocument": doc(rel), "options": {"tabSize": 4, "insertSpaces": True}}),
        req("textDocument/codeAction", {"textDocument": doc(rel), "range": rng((0, 0), end), "context": {"diagnostics": []}}),
        req("textDocument/codeAction", {"textDocument": doc(rel), "range": rng((0, 0), end), "context": {"diagnostics": [], "only": ["quickfix"]}}),
        req("textDocument/codeAction", {"textDocument": doc(rel), "range": rng((0, 0), end), "context": {"diagnostics": [], "only": ["refactor"]}}),
        req("workspace/symbol", {"query": ""}),
        req("workspace/symbol", {"query": "ma"}),
    ]
    for i, line in enumerate(lines):
        if line.strip():
            out.append(req("textDocument/codeAction", {"textDocument": doc(rel), "range": rng((i, 0), (i, utf16_col(line, len(line)))), "context": {"diagnostics": []}}))
    return out


def invalid_params_requests(rel):
    """Requests whose params `lsp-types` refuses, in every way `serde_json` reports, and params it
    accepts in an unusual shape (structs written as arrays, duplicate keys)."""
    d = doc(rel)
    p = pos(1, 6)
    steps = []
    for method in ["textDocument/hover", "textDocument/definition", "textDocument/typeDefinition",
                   "textDocument/implementation", "textDocument/completion", "textDocument/signatureHelp",
                   "textDocument/documentHighlight", "textDocument/references", "textDocument/prepareRename",
                   "textDocument/rename", "textDocument/selectionRange", "textDocument/documentSymbol",
                   "textDocument/semanticTokens/full", "textDocument/semanticTokens/range", "textDocument/foldingRange",
                   "textDocument/formatting", "textDocument/inlayHint", "textDocument/codeAction",
                   "textDocument/documentLink", "workspace/symbol"]:
        steps.append(req(method, {}))
        steps.append(req(method, None))
        steps.append(req(method, []))
        steps.append(req(method, 5))
    bad_positions = ["5", -1, 1.5, -0.0, 1e16, 4294967296, 18446744073709551616, None, True, [], {}, "caf\u00e9\t\u0301\"\\"]
    for line in bad_positions:
        steps.append(req("textDocument/hover", {"textDocument": d, "position": {"line": line, "character": 0}}))
    steps += [
        req("textDocument/hover", {"textDocument": {"uri": 5}, "position": p}),
        req("textDocument/hover", {"textDocument": {}, "position": p}),
        req("textDocument/hover", {"textDocument": d, "position": {"line": 1}}),
        req("textDocument/hover", {"textDocument": d, "position": p, "workDoneToken": True}),
        req("textDocument/hover", {"textDocument": d, "position": p, "workDoneToken": 4294967296}),
        req("textDocument/hover", {"position": {"line": "a"}, "textDocument": {"uri": 1}}),
        req("textDocument/hover", {"textDocument": {"uri": "{root}/a b.emel"}, "position": p}),
        req("textDocument/hover", {"textDocument": {"uri": "{root}/%zz.emel"}, "position": p}),
        req("textDocument/hover", {"textDocument": {"uri": "//[::1/x"}, "position": p}),
        req("textDocument/hover", {"textDocument": {"uri": "1x:y"}, "position": p}),
        req("textDocument/hover", {"textDocument": [uri(rel)], "position": [1, 6, 0]}),
        req("textDocument/hover", {"textDocument": [uri(rel)], "position": [1]}),
        req("textDocument/references", {"textDocument": d, "position": p}),
        req("textDocument/references", {"textDocument": d, "position": p, "context": {"includeDeclaration": "yes"}}),
        req("textDocument/rename", {"textDocument": d, "position": p, "newName": 5}),
        req("textDocument/rename", {"newName": 5, "position": {"line": "x"}, "textDocument": d}),
        req("textDocument/signatureHelp", {"textDocument": d, "position": p, "context": {"triggerKind": "x", "isRetrigger": False}}),
        req("textDocument/signatureHelp", {"textDocument": d, "position": p, "context": {"triggerKind": 1}}),
        req("textDocument/completion", {"textDocument": d, "position": p, "context": {"triggerKind": 5000000000}}),
        req("textDocument/selectionRange", {"textDocument": d, "positions": {}}),
        req("textDocument/selectionRange", {"textDocument": d, "positions": [p, "x"]}),
        req("textDocument/formatting", {"textDocument": d, "options": {"tabSize": -1, "insertSpaces": True}}),
        req("textDocument/formatting", {"textDocument": d, "options": {"tabSize": 2, "insertSpaces": True, "x": None}}),
        req("textDocument/formatting", {"textDocument": d, "options": {"insertSpaces": True}}),
        req("textDocument/formatting", {"textDocument": d, "options": [2, True]}),
        req("textDocument/codeAction", {"textDocument": d, "range": rng((0, 0), (1, 0)), "context": {"diagnostics": [{}]}}),
        req("textDocument/codeAction", {"textDocument": d, "range": 5, "context": {"diagnostics": []}}),
        req("textDocument/codeAction", {"textDocument": d, "range": rng((0, 0), (1, 0)), "context": {"diagnostics": [{"range": rng((0, 0), (0, 1)), "message": "m", "severity": "high"}]}}),
        req("workspace/symbol", {"query": 5}),
        # Accepted: structs written as arrays, duplicate keys, an unknown key.
        req("textDocument/prepareRename", [d, [1, 6]]),
        req("textDocument/prepareRename", [d, [1, 6], 0]),
        req("textDocument/hover", {"textDocument": [uri(rel)], "position": [1, 6]}),
        req("textDocument/codeAction", {"textDocument": d, "range": [[0, 0], [1, 0]], "context": {"diagnostics": []}}),
        req("textDocument/hover", {"textDocument": d, "position": p, "unknown": [1]}),
        raw(b'{"jsonrpc":"2.0","id":"dup1","method":"textDocument/hover","params":{"textDocument":{"uri":1},"position":{"line":1,"character":6},"textDocument":{"uri":"{root}/' + rel.encode() + b'"}}}'),
        raw(b'{"jsonrpc":"2.0","id":"dup2","method":"textDocument/hover","params":{"textDocument":{"uri":"{root}/' + rel.encode() + b'"},"position":{"line":"a"},"textDocument":{"uri":1}}}'),
        raw(b'{"jsonrpc":"2.0","id":"null","method":"textDocument/hover","params":null}'),
    ]
    return steps


def invalid_params_notifications():
    """Notifications whose params `lsp-types` refuses are ignored; ones it accepts in an unusual
    shape are handled."""
    text = "fn main() {\n  x\n}\n"
    return [
        note("textDocument/didOpen", {"textDocument": {"uri": uri("a b.emel"), "languageId": "emela", "version": 1, "text": text}}),
        note("textDocument/didOpen", {"textDocument": {"uri": uri("v.emel"), "languageId": "emela", "version": 1.5, "text": text}}),
        note("textDocument/didOpen", {"textDocument": {"uri": uri("n.emel"), "languageId": "emela", "version": 1}}),
        note("textDocument/didOpen", [[uri("arr.emel"), "emela", 1, text]]),
        raw(b'{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"{root}/dup.emel","languageId":"emela","version":1,"text":"x"},"textDocument":{"uri":"{root}/dup.emel","languageId":"emela","version":1,"text":"fn main() {}\\n"}}}'),
        note("textDocument/didChange", {"textDocument": {"uri": uri("arr.emel"), "version": -0.0}, "contentChanges": [{"text": "fn main() {}\n"}]}),
        note("textDocument/didChange", {"textDocument": {"uri": uri("arr.emel"), "version": 2}, "contentChanges": [[None, None, "fn main() { y }\n"]]}),
        note("textDocument/didClose", {"textDocument": {"uri": uri("arr.emel")}, "extra": 1}),
        note("textDocument/didSave", {"textDocument": {"uri": uri("dup.emel")}, "text": 5}),
    ]


def initialize_with(params, raw_text=None):
    """A session whose `initialize` has these params; one that `lsp-types` refuses ends the server
    after `initialized`, with the message on standard error."""
    first = raw(raw_text) if raw_text is not None else req("initialize", params)
    return [first, note("initialized", {}), req("textDocument/documentSymbol", {"textDocument": doc("main.emel")}),
            req("shutdown", None), note("exit", None)]


def malformed_session(*broken):
    """A running session that sends `broken` (body bytes, or `unframed(...)` steps) after a request,
    then one more request; `lsp-server`'s reader stops at the first malformed input."""
    steps = [open_("main.emel", 1, "fn main() {\n  x\n}\n"), req("textDocument/documentSymbol", {"textDocument": doc("main.emel")})]
    for b in broken:
        steps.append(b if callable(b) else raw(b))
    steps.append(req("textDocument/documentSymbol", {"textDocument": doc("main.emel")}))
    return steps


def at_eof(*data):
    """A session that is initialized, then ends with `data` sent as they are."""
    return [req("initialize", {"capabilities": {}, "rootUri": "{root}"}), note("initialized", {})] + [unframed(d) for d in data]


IDENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


def sampled_positions(text, count):
    """Positions inside identifiers, after dots and after `(` and `,`, spread over the file."""
    found = []
    for i, line in enumerate(text.split("\n")):
        if line.lstrip().startswith("#"):
            continue
        for m in IDENT.finditer(line):
            found.append((i, utf16_col(line, m.start() + min(1, len(m.group()) - 1))))
        for j, ch in enumerate(line):
            if ch in ".(,":
                found.append((i, utf16_col(line, j + 1)))
    if len(found) <= count:
        return found
    step = len(found) / count
    return [found[int(k * step)] for k in range(count)]


def file_session(rel, text, samples):
    steps = [open_(rel, 1, text)]
    steps += whole_file_requests(rel, text)
    for line, character in sampled_positions(text, samples):
        steps += requests_at(rel, line, character)
    for line, character in sampled_positions(text, 3):
        steps.append(at("textDocument/rename", rel, line, character, newName="renamed"))
        steps.append(at("textDocument/rename", rel, line, character, newName="Renamed"))
    # Break it, ask again, repair it.
    steps.append(change(rel, 2, text + "\nconst Broken = $\nfn half( {\n"))
    steps.append(req("textDocument/documentSymbol", {"textDocument": doc(rel)}))
    steps.append(req("textDocument/formatting", {"textDocument": doc(rel), "options": {"tabSize": 2, "insertSpaces": True}}))
    for line, character in sampled_positions(text, 4):
        steps.append(at("textDocument/hover", rel, line, character))
        steps.append(at("textDocument/completion", rel, line, character))
    steps.append(change(rel, 3, text))
    steps.append(save(rel))
    steps.append(close(rel))
    return steps


SKIP_DIRS = {".git", "bloody", "target", "node_modules"}


def read_tree(base):
    files = {}
    for dirpath, dirnames, filenames in os.walk(base):
        dirnames[:] = sorted(d for d in dirnames if d not in SKIP_DIRS and not d.startswith("."))
        for f in filenames:
            if f.endswith((".emel", ".mjs", ".c", ".h")) or f in ("Pome.toml", "Pome.lock"):
                full = os.path.join(dirpath, f)
                try:
                    files[os.path.relpath(full, base)] = open(full, encoding="utf-8").read()
                except (UnicodeDecodeError, OSError):
                    pass
    return files


def generated_cases():
    cases = []
    projects = []
    singles = []
    for dirpath, dirnames, filenames in os.walk(REPO):
        dirnames[:] = sorted(d for d in dirnames if d not in SKIP_DIRS and not d.startswith("."))
        rel_dir = os.path.relpath(dirpath, REPO)
        if "Pome.toml" in filenames:
            projects.append(rel_dir)
        for f in sorted(filenames):
            if f.endswith(".emel"):
                singles.append(os.path.join(rel_dir, f))
    in_project = lambda path: any(path.startswith(p + "/") for p in projects)
    for p in projects:
        files = read_tree(os.path.join(REPO, p))
        sources = sorted(r for r in files if r.endswith(".emel"))
        entries = [r for r in sources if r in ("src/main.emel", "src/lib.emel")]
        chosen = entries + [r for r in sources if r not in entries][:2]
        steps = []
        for rel in chosen:
            steps += file_session(rel, files[rel], SAMPLES)
        cases.append(Case("project " + p, files, steps))
    # Single files outside projects, each in a directory of its own. The C backend's programs
    # are many and alike; a sample of them is enough.
    codegen = [s for s in singles if "emela-codegen-c/tests/programs" in s]
    others = [s for s in singles if s not in codegen and not in_project(s) and "emela-core/lib" not in s]
    for s in others + codegen[::8]:
        try:
            text = open(os.path.join(REPO, s), encoding="utf-8").read()
        except UnicodeDecodeError:
            continue
        name = os.path.basename(s)
        cases.append(Case("file " + s, {name: text}, file_session(name, text, max(6, SAMPLES // 3)), root=False))
    return cases


# The navigation project of the Rust tests (`tests/server/main.rs`).
NAV_MAIN = "import Util.Log\nimport Shapes.{Shape, area}\n\neffect Logger {\n  fn info(msg: String) -> ()\n}\n\nhandler Quiet: Logger {\n  fn info(msg) { () }\n}\n\nfn greet(name: String) {\n  log = use Logger\n  log.info(Log.prefix(name))\n}\n\nfn main() {\n  s = Shape(w: 1, h: 2)\n  with Quiet { greet(\"a\") }\n  area(s)\n}\n"
NAV_SHAPES = "pub type Shape(w: Int, h: Int)\n\npub fn area(s: Shape) -> Int {\n  s.w * s.h\n}\n"
NAV_LOG = "pub fn prefix(s: String) -> String {\n  s\n}\n"
NAV_FILES = {"Pome.toml": "", "src/main.emel": NAV_MAIN, "src/shapes.emel": NAV_SHAPES, "src/util/log.emel": NAV_LOG}

DEPS = "[pome]\nname = \"github.com/me/app\"\nversion = \"0.1.0\"\nemela = \"0.21.0\"\n\n[dependencies]\n\"github.com/acme/x\" = \"v1.0.0\"\n"

BUNDLED_SRC = "import Std.Console.{Console, SystemConsole}\n\nfn main() {\n  with SystemConsole {\n    console <- Console\n    console.print_line(\"hi\")\n    List.map([1], |x| x)\n  }\n  found = Some(1)\n  found\n}\n"

FORMAT_OPTIONS = {"tabSize": 4, "insertSpaces": True}


def manual_cases():
    m = "src/main.emel"
    return [
        Case("lex_error_appears_and_clears", {"Pome.toml": "", m: "const X = 1\n"}, [
            open_(m, 1, "const X = 1\nconst Y = \"\\q\"\n"),
            change(m, 2, "const X = 1\nconst Y = 2\n"),
        ]),
        Case("columns_are_utf16", {"main.emel": ""}, [
            open_("main.emel", 1, "# 日本\nconst S = \"あ😀\\q日本\\q\"\n"),
        ], root=False),
        Case("import_errors_go_to_the_importing_file", {"Pome.toml": "", m: "import Http.Client\nimport Http.Clinet\n", "src/http/client.emel": "const GET = 1\n", "src/util.emel": "const U = 1\n"}, [
            open_("src/util.emel", 1, "import Main\nimport Nope\nconst U = 1\n"),
            open_("src/http/clinet.emel", 1, "const GET = 2\n"),
        ]),
        Case("reports_dependencies_that_cannot_be_used", {"Pome.toml": DEPS, m: "const X = 1\n"}, []),
        Case("reports_a_license_that_is_not_an_spdx_expression", {"Pome.toml": "[pome]\nname = \"github.com/me/app\"\nversion = \"0.1.0\"\nemela = \"0.27.0\"\nlicense = \"MIT/Apache\"\n", m: "const X = 1\n"}, []),
        Case("reports_an_unknown_experimental_feature", {"Pome.toml": "[pome]\nname = \"github.com/me/app\"\nversion = \"0.1.0\"\nemela = \"0.29.0\"\n\n[experimental]\nfrom-the-future = true\n", m: "const X = 1\n"}, []),
        Case("checks_with_the_experimental_features_of_the_project", {"Pome.toml": "[experimental]\noption-error-operators = true\n", m: "const X = \"\\q\"\n"}, [
            open_(m, 1, "fn first(xs: List[Int]) -> Option[Int] {\n  { xs.get(0)! + 1 }?\n}\n"),
        ]),
        Case("experimental_disabled", {"Pome.toml": "", m: "fn first(xs: List[Int]) -> Option[Int] {\n  { xs.get(0)! + 1 }?\n}\n"}, []),
        Case("close_reverts_to_disk", {"Pome.toml": "", m: "const X = \"\\q\"\n"}, [
            open_(m, 1, "const X = 1\n"), save(m), close(m),
        ]),
        Case("save_with_text", {"Pome.toml": "", m: "const X = \"\\q\"\n"}, [
            open_(m, 1, "const X = 1\n"), save(m, "const Y = $\n"), save("src/other.emel", "x"), close(m),
        ]),
        Case("uri_spelling_changes_clear_first", {"proj (1)/Pome.toml": "", "proj (1)/src/main.emel": "const X = \"\\q\"\n"}, [
            open_("proj%20(1)/src/main.emel", 1, "const X = \"\\q\"\n"),
            close("proj%20(1)/src/main.emel"),
        ], root=False),
        Case("closing_a_single_file_clears_it", {"main.emel": ""}, [
            open_("main.emel", 1, "const X = \"\\q\"\n"), close("main.emel"),
        ], root=False),
        Case("watched_file_changes_recheck_the_project", {"Pome.toml": "", m: "const X = 1\n", "src/util.emel": "const U = \"\\q\"\n"}, [
            open_(m, 1, "const X = 1\n"),
            write(m, "const X = \"\\q\"\n"), watched((m, 2)),
            write("Pome.toml", DEPS), watched(("Pome.toml", 2)),
            write("Pome.toml", ""), delete("src/util.emel"), watched(("Pome.toml", 2), ("src/util.emel", 3)),
            write("src/new.emel", "const N = \"\\q\"\n"), watched(("src/new.emel", 1)),
            watched(("README.md", 2)),
            watched(("src", 3)),
        ]),
        Case("watched_file_changes_recheck_single_file_imports", {"main.emel": "import Util\n", "util.emel": "const U = \"\\q\"\n"}, [
            open_("main.emel", 1, "import Util\n"),
            write("util.emel", "const U = 1\n"), watched(("util.emel", 2)),
        ], root=False),
        Case("requests_see_changes_on_disk_without_notifications", {"Pome.toml": "", m: "import Util\n\nfn main() {\n  Util.u()\n}\n", "src/util.emel": "pub fn u() -> Int {\n  1\n}\n"}, [
            at("textDocument/hover", m, 2, 4), at("textDocument/hover", m, 2, 4),
            write("src/util.emel", "pub fn u() -> String {\n  \"\"\n}\n"),
            at("textDocument/hover", m, 2, 4),
        ]),
        Case("registers_file_watchers_when_the_client_can", {"Pome.toml": "", m: "const X = \"\\q\"\n"}, [
            raw(b'{"jsonrpc":"2.0","id":"emela/watchFiles","result":null}'),
        ], capabilities={"workspace": {"didChangeWatchedFiles": {"dynamicRegistration": True}}}),
        Case("watcher_registration_refused", {"Pome.toml": "", m: "const X = 1\n"}, [
            raw(b'{"jsonrpc":"2.0","id":"emela/watchFiles","error":{"code":-32601,"message":"no"}}'),
            open_(m, 1, "const X = $\n"),
        ], capabilities={"workspace": {"didChangeWatchedFiles": {"dynamicRegistration": True}}}),
        Case("consecutive_changes", {"Pome.toml": "", m: ""}, [
            open_(m, 1, "const X = $\n"),
            change(m, 2, "const A = 3px\n"),
            change(m, 3, "const B = 1\nconst C = \"\n"),
        ]),
        Case("file_outside_the_source_root", {"Pome.toml": "", m: "const X = 1\n", "scripts/x.emel": ""}, [
            open_("scripts/x.emel", 1, "const Y = 1\n"),
        ]),
        Case("unsupported_requests_get_an_error", {"main.emel": ""}, [
            req("textDocument/codeLens", {}),
            req("workspace/executeCommand", {"command": "x"}),
            note("$/setTrace", {"value": "off"}),
            note("workspace/didChangeConfiguration", {"settings": {}}),
        ], root=False),
        Case("formatting_replaces_the_whole_document", {"Pome.toml": "", m: "fn main() { 1 }\n", "src/util.emel": "fn f( ) {1}\n"}, [
            open_(m, 1, "fn main( ) {\n  \"あ\"}"),
            req("textDocument/formatting", {"textDocument": doc(m), "options": FORMAT_OPTIONS}),
            change(m, 2, "fn main() { 1 }\n"),
            req("textDocument/formatting", {"textDocument": doc(m), "options": FORMAT_OPTIONS}),
            req("textDocument/formatting", {"textDocument": doc("src/util.emel"), "options": FORMAT_OPTIONS}),
            change(m, 3, "fn main( {\n"),
            req("textDocument/formatting", {"textDocument": doc(m), "options": FORMAT_OPTIONS}),
            req("textDocument/formatting", {"textDocument": doc("src/nowhere.emel"), "options": FORMAT_OPTIONS}),
        ]),
        Case("navigation_project", NAV_FILES, [open_(m, 1, NAV_MAIN)] + whole_file_requests(m, NAV_MAIN)
             + [s for line, col in sampled_positions(NAV_MAIN, 1000) for s in requests_at(m, line, col)]
             + [at("textDocument/rename", m, 11, 4, newName="welcome"), at("textDocument/rename", "src/shapes.emel", 0, 10, newName="Figure"),
                at("textDocument/rename", m, 11, 4, newName="Bad"), at("textDocument/rename", m, 0, 8, newName="x")]),
        Case("navigation_unopened", NAV_FILES, [s for line, col in sampled_positions(NAV_SHAPES, 1000) for s in requests_at("src/shapes.emel", line, col)]),
        Case("navigation_parse_only_crlf", {"main.emel": ""}, [
            open_("main.emel", 1, "# 😀 one\r\n## two\r\nimport First\r\nimport Second\r\nfn broken() {\r\n  \"😀\"\r\n  unknown match {\r\n    _ -> 1\r\n  }\r\n}\r\nfn unfinished(\r\n"),
            req("textDocument/foldingRange", {"textDocument": doc("main.emel")}),
            req("textDocument/documentSymbol", {"textDocument": doc("main.emel")}),
            req("textDocument/selectionRange", {"textDocument": doc("main.emel"), "positions": [pos(5, 3), pos(6, 4), pos(0, 0), pos(99, 0)]}),
            req("textDocument/selectionRange", {"textDocument": doc("main.emel"), "positions": [pos(5, 3)]}),
            change("main.emel", 2, "fn empty() {}\n"),
            req("textDocument/foldingRange", {"textDocument": doc("main.emel")}),
        ], root=False),
        Case("bundled_definitions", {"main.emel": BUNDLED_SRC}, [
            at("textDocument/definition", "main.emel", 3, 9),
            at("textDocument/definition", "main.emel", 4, 17),
            at("textDocument/definition", "main.emel", 5, 14),
            at("textDocument/definition", "main.emel", 6, 10),
            at("textDocument/definition", "main.emel", 0, 12),
            at("textDocument/typeDefinition", "main.emel", 5, 6),
            at("textDocument/typeDefinition", "main.emel", 9, 3),
            at("textDocument/references", "main.emel", 6, 10, context={"includeDeclaration": True}),
            at("textDocument/hover", "main.emel", 5, 14),
        ], root=False),
        Case("lifecycle_request_before_initialize", {"main.emel": ""}, [
            req("textDocument/hover", {"textDocument": doc("main.emel"), "position": pos(0, 0)}),
            note("textDocument/didOpen", {"textDocument": {"uri": uri("main.emel"), "languageId": "emela", "version": 1, "text": "x"}}),
            req("initialize", {"capabilities": {}, "rootUri": None}),
            note("initialized", {}),
            req("initialize", {"capabilities": {}}),
            req("shutdown", None),
            note("exit", None),
        ], root=False, initialize=False),
        Case("lifecycle_exit_without_shutdown", {"main.emel": ""}, [
            req("initialize", {"capabilities": {}, "rootUri": None}),
            note("initialized", {}),
            note("exit", None),
        ], root=False, initialize=False),
        Case("lifecycle_null_params_and_string_ids", {"main.emel": "const X = $\n"}, [
            raw(b'{"jsonrpc":"2.0","id":"a","method":"initialize","params":{"capabilities":{},"rootUri":null,"workspaceFolders":[{"uri":"{root}","name":"w"}]}}'),
            raw(b'{"jsonrpc":"2.0","method":"initialized","params":null}'),
            raw(b'{"jsonrpc":"2.0","id":"b","method":"textDocument/documentSymbol","params":{"textDocument":{"uri":"{root}/main.emel"}}}'),
            raw(b'{"jsonrpc":"2.0","id":7,"method":"shutdown","params":null}'),
            raw(b'{"jsonrpc":"2.0","method":"exit"}'),
        ], root=False, initialize=False),
        Case("invalid_params_in_requests", {"main.emel": "fn main() {\n  let x = 1\n  dbg(x)\n}\n"},
             [open_("main.emel", 1, "fn main() {\n  let x = 1\n  dbg(x)\n}\n")] + invalid_params_requests("main.emel")),
        Case("invalid_params_in_notifications", {"main.emel": ""}, invalid_params_notifications()),
        Case("invalid_initialize_params_missing_capabilities", {"main.emel": "const X = 1\n"}, initialize_with({}), initialize=False),
        Case("invalid_initialize_params_absent", {"main.emel": "const X = 1\n"}, initialize_with(None), initialize=False),
        Case("invalid_initialize_params_null", {"main.emel": "const X = 1\n"}, initialize_with(None, b'{"jsonrpc":"2.0","id":1,"method":"initialize","params":null}'), initialize=False),
        Case("invalid_initialize_params_capabilities_type", {"main.emel": "const X = 1\n"}, initialize_with({"capabilities": 5}), initialize=False),
        Case("invalid_initialize_params_trace", {"main.emel": "const X = 1\n"}, initialize_with({"capabilities": {}, "trace": "loud"}), initialize=False),
        Case("invalid_initialize_params_root_uri", {"main.emel": "const X = 1\n"}, initialize_with({"capabilities": {}, "rootUri": "{root}/a b"}), initialize=False),
        Case("invalid_initialize_params_process_id", {"main.emel": "const X = 1\n"}, initialize_with({"capabilities": {}, "processId": -1}), initialize=False),
        Case("invalid_initialize_params_deep_capability", {"main.emel": "const X = 1\n"}, initialize_with({"capabilities": {"textDocument": {"hover": {"contentFormat": ["html"]}}}}), initialize=False),
        Case("initialize_params_tag_support_booleans", {"main.emel": "const X = $\n"}, initialize_with({"capabilities": {"textDocument": {"publishDiagnostics": {"tagSupport": True}}, "workspace": {"symbol": {"tagSupport": False}}}, "rootUri": "{root}"}), initialize=False),
        Case("number_out_of_range_while_running", {"main.emel": "fn main() {}\n"}, [
            open_("main.emel", 1, "fn main() {\n  x\n}\n"),
            req("textDocument/documentSymbol", {"textDocument": doc("main.emel")}),
            raw(b'{"jsonrpc":"2.0","id":9,"method":"textDocument/hover","params":{"textDocument":{"uri":"{root}/main.emel"},"position":{"line":1e400,"character":0}}}'),
            req("textDocument/documentSymbol", {"textDocument": doc("main.emel")}),
        ]),
        Case("number_out_of_range_in_a_notification", {"main.emel": "fn main() {}\n"}, [
            raw(b'{\n "jsonrpc": "2.0",\n "method": "textDocument/didOpen",\n "params": {"textDocument": {"uri": "{root}/main.emel", "languageId": "emela", "version": -1e400, "text": "caf\xc3\xa9\t"}}\n}'),
            req("textDocument/documentSymbol", {"textDocument": doc("main.emel")}),
        ]),
        Case("number_out_of_range_exponent", {"main.emel": "fn main() {}\n"}, [
            raw(b'{"jsonrpc":"2.0","id":9,"method":"workspace/symbol","params":{"query":"m","x":[1,{"y":1e2147483648}]}}'),
        ]),
        Case("number_out_of_range_before_initialize", {"main.emel": ""}, [
            raw(b'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{},"processId":1e400}}'),
            note("initialized", {}),
        ], root=False, initialize=False),
        Case("number_out_of_range_before_initialized", {"main.emel": ""}, [
            req("initialize", {"capabilities": {}}),
            raw(b'{"jsonrpc":"2.0","method":"initialized","params":{"x":' + b"9" * 400 + b'}}'),
        ], root=False, initialize=False),
        Case("number_out_of_range_after_shutdown", {"main.emel": ""}, [
            req("initialize", {"capabilities": {}}),
            note("initialized", {}),
            req("shutdown", None),
            raw(b'{"jsonrpc":"2.0","method":"exit","params":1e400}'),
        ], root=False, initialize=False),
        Case("numbers_in_range", {"main.emel": "fn main() {}\n"}, [
            raw(b'{"jsonrpc":"2.0","id":9,"method":"workspace/symbol","params":{"query":"m","x":[1.7976931348623157e308,1e-400,0e2147483648,-0,18446744073709551616]}}'),
        ]),
        Case("malformed_body_not_json", {"main.emel": ""}, malformed_session(b'{"jsonrpc":"2.0","method":')),
        Case("malformed_body_expected_value", {"main.emel": ""}, malformed_session(b'x')),
        Case("malformed_body_empty", {"main.emel": ""}, malformed_session(b'')),
        Case("malformed_body_not_a_message", {"main.emel": ""}, malformed_session(b'{"id":1,"error":{"code":1}}')),
        Case("malformed_body_trailing_characters", {"main.emel": ""}, malformed_session(b'{"jsonrpc":"2.0","method":"m"} {}')),
        Case("malformed_body_control_character", {"main.emel": ""}, malformed_session(b'{"jsonrpc":"2.0","method":"m\t"}')),
        Case("malformed_body_escape", {"main.emel": ""}, malformed_session(b'{"jsonrpc":"2.0","method":"\\ud800\\u0041"}')),
        Case("malformed_body_lines", {"main.emel": ""}, malformed_session(b'{\n  "jsonrpc": "2.0",\n  "method": "caf\xc3\xa9",\n  "params": [1,]\n}')),
        Case("malformed_body_recursion", {"main.emel": ""}, malformed_session(b'{"jsonrpc":"2.0","method":"m","params":' + b"[" * 130 + b"]" * 130 + b"}")),
        Case("unusual_messages_accepted", {"main.emel": ""}, malformed_session(
            b'[77,"textDocument/documentSymbol",{"textDocument":{"uri":"{root}/main.emel"}}]',
            b'{"jsonrpc":"2.0","id":78,"id":79,"method":"textDocument/documentSymbol","params":{"textDocument":{"uri":"{root}/main.emel"}}}',
            b'["textDocument/didClose",{"textDocument":{"uri":"{root}/main.emel"}}]',
            b'{"jsonrpc":"2.0","id":"x","result":1,"error":{}}')),
        Case("framing_no_content_length", {"main.emel": ""}, malformed_session(unframed(b"Content-Type: x\r\n\r\n{}"))),
        Case("framing_invalid_content_length", {"main.emel": ""}, malformed_session(unframed(b"Content-Length: 2x\r\n\r\n{}"))),
        Case("framing_empty_content_length", {"main.emel": ""}, malformed_session(unframed(b"Content-Length: \r\n\r\n{}"))),
        Case("framing_huge_content_length", {"main.emel": ""}, malformed_session(unframed(b"Content-Length: 99999999999999999999\r\n\r\n{}"))),
        Case("framing_bare_newline", {"main.emel": ""}, malformed_session(unframed(b"Content-Length: 2\n\r\n{}"))),
        Case("framing_header_without_colon", {"main.emel": ""}, malformed_session(unframed(b"Content-Length 2\r\n\r\n{}"))),
        Case("framing_header_not_utf8", {"main.emel": ""}, malformed_session(unframed(b"X-\xff: 1\r\nContent-Length: 2\r\n\r\n{}"))),
        Case("framing_body_not_utf8", {"main.emel": ""}, malformed_session(unframed(b"Content-Length: 4\r\n\r\n\"\xe2\x82\""))),
        Case("framing_short_body_at_eof", {"main.emel": ""}, at_eof(b"Content-Length: 50\r\n\r\n{\"jsonrpc\""), initialize=False),
        Case("framing_partial_header_at_eof", {"main.emel": ""}, at_eof(b"Content-Len"), initialize=False),
        Case("framing_headers_then_eof", {"main.emel": ""}, at_eof(b"Content-Length: 5\r\n"), initialize=False),
        Case("framing_error_before_initialize", {"main.emel": ""}, [unframed(b"Content-Length: x\r\n\r\n{}")], initialize=False),
        Case("malformed_body_before_initialized", {"main.emel": ""}, [req("initialize", {"capabilities": {}}), raw(b"[1,")], root=False, initialize=False),
        Case("initialize_params_as_array_members", {"main.emel": "const X = $\n"}, initialize_with({"capabilities": {"workspace": {"didChangeWatchedFiles": [True, True]}}, "rootUri": "{root}", "trace": {"off": None}}), initialize=False),
    ]


# ---------------------------------------------------------------------------------------------
# Running a session

class Server:
    def __init__(self, exe, cwd, env):
        self.proc = subprocess.Popen([exe, "lsp"], cwd=cwd, env=env, stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.frames = queue.Queue()
        self.stderr = b""
        self.err_thread = threading.Thread(target=self._read_err, daemon=True)
        threading.Thread(target=self._read, daemon=True).start()
        self.err_thread.start()

    def _read(self):
        buf = b""
        while True:
            chunk = self.proc.stdout.read1(65536)
            if not chunk:
                if buf:
                    self.frames.put(("frame", buf))
                self.frames.put(None)
                return
            buf += chunk
            while True:
                end = buf.find(b"\r\n\r\n")
                if end < 0:
                    break
                length = None
                for line in buf[:end].decode("ascii", "replace").split("\r\n"):
                    if line.lower().startswith("content-length:"):
                        length = int(line.split(":", 1)[1].strip())
                if length is None or len(buf) < end + 4 + length:
                    break
                self.frames.put(("frame", buf[:end + 4 + length]))
                buf = buf[end + 4 + length:]

    def _read_err(self):
        self.stderr = self.proc.stderr.read()

    def send(self, data):
        try:
            self.proc.stdin.write(b"Content-Length: %d\r\n\r\n" % len(data) + data)
            self.proc.stdin.flush()
        except (BrokenPipeError, OSError):
            pass

    def send_bytes(self, data):
        try:
            self.proc.stdin.write(data)
            self.proc.stdin.flush()
        except (BrokenPipeError, OSError):
            pass

    def next(self, timeout):
        try:
            return self.frames.get(timeout=timeout)
        except queue.Empty:
            return "timeout"


def frame_body(frame):
    return frame[frame.find(b"\r\n\r\n") + 4:]


def response_id(frame):
    try:
        body = json.loads(frame_body(frame))
    except ValueError:
        return None
    if "method" in body:
        return None
    return body.get("id")


def make_writable_and_remove(path):
    if os.path.exists(path):
        subprocess.run(["chmod", "-R", "u+w", path])
        shutil.rmtree(path, ignore_errors=True)


def materialize(case, directory, home):
    make_writable_and_remove(directory)
    make_writable_and_remove(home)
    os.makedirs(directory)
    os.makedirs(home)
    for rel, text in case.files.items():
        path = os.path.join(directory, rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write(text)


def run_session(exe, case, directory, home, expected_counts=None):
    """Runs the session; returns (frames per step, exit status, stderr). With `expected_counts`
    (the oracle's frames per step), a step waits for that many frames."""
    env = {k: v for k, v in os.environ.items() if k not in AGENT_VARS}
    env.update({"HOME": home, "EMELA_POMEPROXY": "off", "NO_COLOR": "1"})
    root_uri = path_to_uri(directory)
    server = Server(exe, directory, env)
    outputs = []
    ended = False

    def take(timeout):
        nonlocal ended
        if ended:
            return "timeout"
        got = server.next(timeout)
        if got is None:
            ended = True
            return "timeout"
        return got

    for index, step in enumerate(case.steps):
        kind = step[0]
        if kind in ("write", "delete"):
            path = os.path.join(directory, step[1])
            if kind == "write":
                os.makedirs(os.path.dirname(path), exist_ok=True)
                with open(path, "w", encoding="utf-8") as f:
                    f.write(step[2])
            elif os.path.isdir(path):
                shutil.rmtree(path)
            elif os.path.exists(path):
                os.remove(path)
            outputs.append([])
            continue
        message = step[1] if kind == "send" else None
        data = json.dumps(message, ensure_ascii=False, separators=(",", ":")).encode("utf-8") if message else step[1]
        if kind == "bytes":
            server.send_bytes(data.replace(b"{root}", root_uri.encode()))
        else:
            server.send(data.replace(b"{root}", root_uri.encode()))
        wanted = message.get("id") if message and "id" in message else None
        frames = []
        if expected_counts is None:
            while True:
                got = take(QUIET if wanted is None else STEP_TIMEOUT)
                if got == "timeout":
                    break
                frames.append(got[1])
                if wanted is not None and response_id(got[1]) == wanted:
                    break
        else:
            deadline = time.time() + STEP_TIMEOUT
            while len(frames) < expected_counts[index]:
                got = take(max(0.01, deadline - time.time()))
                if got == "timeout":
                    break
                frames.append(got[1])
            while True:
                got = take(0.3 if wanted is None else 0.02)
                if got == "timeout":
                    break
                frames.append(got[1])
        outputs.append(frames)
    try:
        server.proc.stdin.close()
    except OSError:
        pass
    try:
        code = server.proc.wait(timeout=60)
    except subprocess.TimeoutExpired:
        server.proc.kill()
        code = "killed"
    trailing = []
    while True:
        got = take(1.0)
        if got == "timeout":
            break
        trailing.append(got[1])
    outputs.append(trailing)
    server.err_thread.join(5)
    return outputs, code, server.stderr


def describe(step):
    if step[0] in ("write", "delete"):
        return f"{step[0]} {step[1]}"
    if step[0] in ("raw", "bytes"):
        return step[0] + " " + step[1][:120].decode("utf-8", "replace")
    m = step[1]
    text = m.get("method", "?")
    params = m.get("params") or {}
    try:
        if isinstance(params, dict) and "position" in params:
            text += " %s:%d:%d" % (params["textDocument"]["uri"].replace("{root}/", ""), params["position"]["line"], params["position"]["character"])
        elif isinstance(params, dict) and "textDocument" in params:
            text += " " + params["textDocument"]["uri"].replace("{root}/", "")
        else:
            raise TypeError
    except (KeyError, TypeError, AttributeError):
        text += " " + json.dumps(params, ensure_ascii=False)[:100]
    return text


def pretty(frames):
    out = []
    for f in frames:
        body = frame_body(f)
        try:
            out.append(json.dumps(json.loads(body), indent=1, ensure_ascii=False))
        except ValueError:
            out.append(body.decode("utf-8", "replace"))
    return "\n".join(out).splitlines()


def same_but_rename_order(e, a, step):
    """Whether two rename responses differ only in the order of the files in `changes`: the Rust
    server keeps them in a `HashMap`, whose order varies from run to run."""
    if step[0] != "send" or step[1].get("method") != "textDocument/rename" or len(e) != len(a):
        return False
    for x, y in zip(e, a):
        try:
            jx, jy = json.loads(frame_body(x)), json.loads(frame_body(y))
        except ValueError:
            return False
        if json.dumps(jx, sort_keys=True) != json.dumps(jy, sort_keys=True) or len(x) != len(y):
            return False
    return True


def compare_case(n, case):
    base = os.path.join(WORK, "cases", str(n))
    home = os.path.join(WORK, "homes", str(n))
    materialize(case, base, home)
    expected, oracle_code, oracle_err = run_session(ORACLE, case, base, home)
    materialize(case, base, home)
    actual, blood_code, blood_err = run_session(BLOOD, case, base, home, [len(f) for f in expected])
    report = []
    unordered = []
    differing = 0
    for i in range(max(len(expected), len(actual))):
        e = expected[i] if i < len(expected) else []
        a = actual[i] if i < len(actual) else []
        if e != a and i < len(case.steps) and same_but_rename_order(e, a, case.steps[i]):
            unordered.append(i)
        elif e != a:
            differing += 1
            label = describe(case.steps[i]) if i < len(case.steps) else "(after the input ended)"
            diff = list(difflib.unified_diff(pretty(e), pretty(a), "oracle", "blood", lineterm="", n=2))
            if not diff:
                diff = ["(the same JSON, different bytes)"] + [repr(x[:300]) for x in e[:2] + a[:2]]
            report.append(f"  step {i}: {label}\n" + "\n".join("    " + d for d in diff[:LINES]))
    if oracle_code != blood_code:
        differing += 1
        report.append(f"  exit status: oracle {oracle_code}, blood {blood_code}")
    if oracle_err != blood_err:
        differing += 1
        report.append(f"  stderr:\n    oracle: {oracle_err[:500]!r}\n    blood:  {blood_err[:500]!r}")
    make_writable_and_remove(base)
    make_writable_and_remove(home)
    if unordered:
        report.append(f"  (expected) the files of a rename in another order (Rust's HashMap): steps {unordered}")
    return case.name, len(case.steps), sum(len(f) for f in expected), differing, report


def main():
    global WORK
    if not os.path.exists(BLOOD):
        sys.exit(f"no Blood executable at {BLOOD}: run `blood build emela.cli.main -o target/emela`")
    cleanup = WORK is None
    WORK = os.path.realpath(WORK or tempfile.mkdtemp(prefix="emela-lsp-compare-"))
    cases = manual_cases() + generated_cases()
    if ONLY:
        cases = [c for c in cases if ONLY in c.name]
    results = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=JOBS) as pool:
        futures = [pool.submit(compare_case, n, c) for n, c in enumerate(cases)]
        for future in concurrent.futures.as_completed(futures):
            name, steps, messages, differing, report = future.result()
            results.append((name, steps, messages, differing))
            if differing:
                print(f"DIFFERS {name} ({differing} steps)")
            if report:
                print("\n".join(report) if differing else f"{name}:\n" + "\n".join(report))
            sys.stdout.flush()
    bad = [r for r in results if r[3]]
    print(f"\n{len(results)} sessions, {sum(r[1] for r in results)} steps, "
          f"{sum(r[2] for r in results)} messages from the oracle; "
          f"{len(bad)} sessions and {sum(r[3] for r in bad)} steps differ")
    if cleanup:
        make_writable_and_remove(WORK)
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
