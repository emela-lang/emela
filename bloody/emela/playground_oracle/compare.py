#!/usr/bin/env python3
"""Compares the Blood port of `crates/emela-playground` with the Rust crate, byte for byte: the
same commands go to both drivers (`main.blood` and `src/main.rs` here, one command per line, one
result per line), and every result line is compared.

The commands:

- `check`, `format` and `compile` on the sources of the Rust tests and `smoke.mjs`, text with
  control characters and non-ASCII characters, and the repository's `.emel` files (examples,
  the driver's test programs, the formatter's and the parser's test data);
- language server sessions: the scenarios of `tests/lsp.rs` and `smoke.mjs`, messages that are
  not JSON-RPC or come before `initialize`, params `lsp-types` refuses or reads in an unusual
  shape, and for each example and test program a session that
  opens it, sends every request the server supports at sampled positions (identifiers, after
  dots and parentheses), breaks and repairs it with `didChange`, closes it and shuts down.

Run from `bloody/`:

    blood build emela.playground_oracle.main -o target/playground-oracle
    (cd emela/playground_oracle && cargo build --release)   # Cargo.lock is the repository's
    python3 emela/playground_oracle/compare.py [--blood PATH] [--oracle PATH] [--only KIND]
        [--samples N]

Prints each differing command with the first difference, then the numbers, and exits with 1 if
any result differs.

Malformed params (`invalid_params_cases`) check that `InvalidParams` errors carry `serde_json`'s
message, that notifications `lsp-types` refuses are ignored, and that params it accepts in an
unusual shape (structs written as arrays, duplicate keys) are handled; bodies that are not JSON
or not a message are ignored, and messages written as arrays or with a duplicate `id` are read
as `lsp-server` reads them.
"""

import argparse
import glob
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.normpath(os.path.join(HERE, "..", "..", ".."))
URI = "file:///playground/main.emel"

HELLO = """import Std.Console.{Console, SystemConsole}

fn main() {
  with SystemConsole {
    console <- Console
    console.print_line("hi")
  }
}
"""

SMOKE = """import Std.Console.{Console}
import Std.FileSystem.{FileSystem}
import Std.Process.{Process}

error NotFound(id: Int)

fn find(id: Int) -> String fails NotFound {
  if id == 1 { "alice" } else { fail NotFound(id:) }
}

fn main() {
  with Process {
    console = use Console
    console.print_line("Hello, #{find(1)}!")
    console.print_line(find(2) escape { NotFound(_) -> "guest" })
    [1, 2, 3].each(|x| console.print_line("#{x * 2}"))
    console.print_line("#{(use FileSystem).exists("main.emel")}")
  }
}
"""

INLINE = [
    HELLO,
    SMOKE,
    "fn main() { x }\n",
    "fn main() { x }",
    "error Oops\n\nfn main() {\n  dbg(1 escape { Oops -> 0 })\n}\n",
    "fn main( ){dbg( 1 )}",
    "fn main( {",
    "",
    "\n",
    "fn main() {\n\tdbg(\"tab\\t and \u0001 \u007f é 漢字 😀\")\n}\n",
    "fn main() { dbg(\"\u001b[31m\") }\n",
    "fn main() { dbg(\"é\") }\r\n",
    "// only a comment\n",
    "fn helper() -> Int { 1 }\n",
    "fn main() { dbg(List.) }\n",
    "fn twice(n: Int) -> Int { n * 2 }\n\nfn main() { dbg(twice(2)) }\n",
    "import Std.Nope.{Nope}\n\nfn main() {}\n",
    "fn main() { \u0000 }\n",
]


def corpus():
    """`(name, text)` of the repository's `.emel` files, in a fixed order."""
    patterns = [
        "examples/*/src/*.emel",
        "crates/emela-driver/tests/programs/**/*.emel",
        "crates/emela-fmt/test_data/**/*.emel",
        "crates/emela-syntax/test_data/parser/**/*.emel",
    ]
    out = []
    for pattern in patterns:
        for path in sorted(glob.glob(os.path.join(REPO, pattern), recursive=True)):
            with open(path, encoding="utf-8") as f:
                out.append((os.path.relpath(path, REPO), f.read()))
    return out


def command(name, value):
    return f"{name} {json.dumps(value, ensure_ascii=False)}"


class Session:
    """Builds the commands of one language server session."""

    def __init__(self, label, lines, labels):
        self.label = label
        self.lines = lines
        self.labels = labels
        self.next_id = 1
        self.emit("new", None)

    def emit(self, kind, message):
        if kind == "new":
            self.lines.append("new")
            return
        text = message if isinstance(message, str) else json.dumps(message, ensure_ascii=False, separators=(",", ":"))
        self.lines.append(command("send", text))
        self.labels.append(f"{self.label}: {text[:120]}")

    def request(self, method, params=None):
        message = {"jsonrpc": "2.0", "id": self.next_id, "method": method}
        if params is not None:
            message["params"] = params
        self.next_id += 1
        self.emit("send", message)

    def notify(self, method, params):
        self.emit("send", {"jsonrpc": "2.0", "method": method, "params": params})

    def initialize(self, capabilities=None):
        self.request("initialize", {"capabilities": capabilities or {}})
        self.notify("initialized", {})

    def open(self, text, version=1):
        self.notify("textDocument/didOpen", {"textDocument": {"uri": URI, "languageId": "emela", "version": version, "text": text}})

    def change(self, text, version):
        self.notify("textDocument/didChange", {"textDocument": {"uri": URI, "version": version}, "contentChanges": [{"text": text}]})


def utf16_position(text, offset):
    before = text[:offset]
    line = before.count("\n")
    start = before.rfind("\n") + 1
    character = len(before[start:].encode("utf-16-le")) // 2
    return {"line": line, "character": character}


def sample_offsets(text, samples):
    """Identifier starts, places after dots and parentheses, and the end, at most `samples`."""
    offsets = [m.start() for m in re.finditer(r"\b[A-Za-z_]", text)]
    offsets += [m.end() for m in re.finditer(r"[.(]", text)]
    offsets = sorted(set(offsets))
    if len(offsets) > samples:
        step = len(offsets) / samples
        offsets = [offsets[int(i * step)] for i in range(samples)]
    return offsets + [len(text)]


def lsp_cases(lines, labels, files, samples):
    # The scenarios of tests/lsp.rs.
    s = Session("before initialize", lines, labels)
    s.request("textDocument/hover", {})
    s.notify("textDocument/didOpen", {"textDocument": {"uri": URI, "languageId": "emela", "version": 1, "text": "fn main() {}\n"}})
    s.emit("send", "not json")
    s.emit("send", "")
    s.emit("send", "[]")
    s.emit("send", "{}")
    s.emit("send", '{"id":1}')
    s.emit("send", '{"jsonrpc":"2.0","id":9,"result":null}')
    s.emit("send", '{"jsonrpc":"2.0","id":null,"method":"initialize","params":{"capabilities":{}}}')
    s.emit("send", '{"jsonrpc":"2.0","id":"a","method":"initialize","params":{}}')
    s.request("initialize", {"capabilities": {}})
    s.request("initialize", {"capabilities": {}})
    s.emit("send", '{"jsonrpc":"2.0","id":2.5,"method":"shutdown"}')
    s.emit("send", '{"jsonrpc":"2.0","id":"x","method":"shutdown"}')
    s.request("no/such/method", {})
    s.notify("no/such/notification", {})
    s.request("textDocument/hover", {"textDocument": {"uri": URI}})

    s = Session("diagnostics", lines, labels)
    s.initialize()
    s.open("fn main() { x }\n")
    s.change("fn main() { y }\n", 2)
    s.change("fn main() {}\n", 3)
    s.notify("textDocument/didSave", {"textDocument": {"uri": URI}})
    s.notify("textDocument/didClose", {"textDocument": {"uri": URI}})
    s.request("shutdown")
    s.notify("exit", None)
    s.request("textDocument/hover", {"textDocument": {"uri": URI}, "position": {"line": 0, "character": 0}})

    s = Session("smoke", lines, labels)
    s.initialize()
    s.open("fn main() { dbg(List.) }\n")
    s.request("textDocument/completion", {"textDocument": {"uri": URI}, "position": {"line": 0, "character": 21}})

    for name, text in [("inline", HELLO), ("smoke source", SMOKE)] + files:
        s = Session(name, lines, labels)
        s.initialize()
        s.open(text)
        doc = {"uri": URI}
        end = utf16_position(text, len(text))
        whole = {"start": {"line": 0, "character": 0}, "end": end}
        s.request("textDocument/documentSymbol", {"textDocument": doc})
        s.request("textDocument/semanticTokens/full", {"textDocument": doc})
        s.request("textDocument/semanticTokens/range", {"textDocument": doc, "range": whole})
        s.request("textDocument/foldingRange", {"textDocument": doc})
        s.request("textDocument/formatting", {"textDocument": doc, "options": {"tabSize": 2, "insertSpaces": True}})
        s.request("textDocument/inlayHint", {"textDocument": doc, "range": whole})
        s.request("textDocument/codeAction", {"textDocument": doc, "range": whole, "context": {"diagnostics": []}})
        s.request("textDocument/documentLink", {"textDocument": doc})
        s.request("workspace/symbol", {"query": "ma"})
        for offset in sample_offsets(text, samples):
            at = {"textDocument": doc, "position": utf16_position(text, offset)}
            s.request("textDocument/hover", at)
            s.request("textDocument/definition", at)
            s.request("textDocument/typeDefinition", at)
            s.request("textDocument/implementation", at)
            s.request("textDocument/completion", at)
            s.request("textDocument/signatureHelp", at)
            s.request("textDocument/documentHighlight", at)
            s.request("textDocument/references", {**at, "context": {"includeDeclaration": True}})
            s.request("textDocument/prepareRename", at)
            s.request("textDocument/rename", {**at, "newName": "renamed"})
            s.request("textDocument/selectionRange", {"textDocument": doc, "positions": [at["position"]]})
        s.change(text + "\nfn {\n", 2)
        s.request("textDocument/documentSymbol", {"textDocument": doc})
        s.change(text, 3)
        s.notify("textDocument/didClose", {"textDocument": doc})
        s.request("shutdown")


def invalid_params_cases(lines, labels):
    s = Session("invalid initialize params", lines, labels)
    for params in [{}, None, {"capabilities": 5}, {"capabilities": {}, "trace": "loud"},
                   {"capabilities": {}, "rootUri": "file:///a b"}, {"capabilities": {}, "processId": -1},
                   {"capabilities": {"textDocument": {"hover": {"contentFormat": ["html"]}}}},
                   {"capabilities": [None]}, [{}]]:
        s.request("initialize", params)
    s.emit("send", '{"jsonrpc":"2.0","id":"n","method":"initialize","params":null}')
    s.request("initialize", {"capabilities": {"textDocument": {"publishDiagnostics": {"tagSupport": True}}}, "trace": {"off": None}})
    s.notify("initialized", {})
    s.request("textDocument/documentSymbol", {"textDocument": {"uri": URI}})

    s = Session("invalid params", lines, labels)
    s.initialize()
    text = "fn main() {\n  let x = 1\n  dbg(x)\n}\n"
    s.open(text)
    d = {"uri": URI}
    p = {"line": 1, "character": 6}
    for method in ["textDocument/hover", "textDocument/definition", "textDocument/typeDefinition",
                   "textDocument/implementation", "textDocument/completion", "textDocument/signatureHelp",
                   "textDocument/documentHighlight", "textDocument/references", "textDocument/prepareRename",
                   "textDocument/rename", "textDocument/selectionRange", "textDocument/documentSymbol",
                   "textDocument/semanticTokens/full", "textDocument/semanticTokens/range", "textDocument/foldingRange",
                   "textDocument/formatting", "textDocument/inlayHint", "textDocument/codeAction",
                   "textDocument/documentLink", "workspace/symbol"]:
        s.request(method, {})
        s.request(method)
        s.request(method, [])
        s.request(method, 5)
    for line in ["5", -1, 1.5, -0.0, 1e16, 4294967296, 18446744073709551616, None, True, [], {}, "caf\u00e9\t\u0301\"\\"]:
        s.request("textDocument/hover", {"textDocument": d, "position": {"line": line, "character": 0}})
    for params in [
        {"textDocument": {"uri": 5}, "position": p},
        {"textDocument": {}, "position": p},
        {"textDocument": d, "position": {"line": 1}},
        {"textDocument": d, "position": p, "workDoneToken": True},
        {"textDocument": d, "position": p, "workDoneToken": 4294967296},
        {"position": {"line": "a"}, "textDocument": {"uri": 1}},
        {"textDocument": {"uri": "file:///playground/a b.emel"}, "position": p},
        {"textDocument": {"uri": "file:///%zz"}, "position": p},
        {"textDocument": {"uri": "//[::1/x"}, "position": p},
        {"textDocument": [URI], "position": [1, 6, 0]},
        {"textDocument": [URI], "position": [1]},
        {"textDocument": [URI], "position": [1, 6]},
        {"textDocument": d, "position": p, "unknown": [1]},
    ]:
        s.request("textDocument/hover", params)
    s.request("textDocument/references", {"textDocument": d, "position": p})
    s.request("textDocument/references", {"textDocument": d, "position": p, "context": {"includeDeclaration": "yes"}})
    s.request("textDocument/rename", {"textDocument": d, "position": p, "newName": 5})
    s.request("textDocument/rename", {"newName": 5, "position": {"line": "x"}, "textDocument": d})
    s.request("textDocument/signatureHelp", {"textDocument": d, "position": p, "context": {"triggerKind": "x", "isRetrigger": False}})
    s.request("textDocument/completion", {"textDocument": d, "position": p, "context": {"triggerKind": 5000000000}})
    s.request("textDocument/selectionRange", {"textDocument": d, "positions": [p, "x"]})
    s.request("textDocument/formatting", {"textDocument": d, "options": {"tabSize": -1, "insertSpaces": True}})
    s.request("textDocument/formatting", {"textDocument": d, "options": {"tabSize": 2, "insertSpaces": True, "x": None}})
    s.request("textDocument/formatting", {"textDocument": d, "options": [2, True]})
    s.request("textDocument/codeAction", {"textDocument": d, "range": 5, "context": {"diagnostics": []}})
    s.request("textDocument/codeAction", {"textDocument": d, "range": [[0, 0], [1, 0]], "context": {"diagnostics": [{}]}})
    s.request("textDocument/codeAction", {"textDocument": d, "range": [[0, 0], [1, 0]], "context": {"diagnostics": []}})
    s.request("textDocument/prepareRename", [d, [1, 6]])
    s.request("textDocument/prepareRename", [d, [1, 6], 0])
    s.request("workspace/symbol", {"query": 5})
    s.emit("send", '{"jsonrpc":"2.0","id":"dup1","method":"textDocument/hover","params":{"textDocument":{"uri":1},"position":{"line":1,"character":6},"textDocument":{"uri":"' + URI + '"}}}')
    s.emit("send", '{"jsonrpc":"2.0","id":"dup2","method":"textDocument/hover","params":{"textDocument":{"uri":"' + URI + '"},"position":{"line":"a"},"textDocument":{"uri":1}}}')
    s.emit("send", '{"jsonrpc":"2.0","id":"null","method":"textDocument/hover","params":null}')
    # Notifications: refused ones change nothing, unusual shapes are read.
    s.notify("textDocument/didChange", {"textDocument": {"uri": URI, "version": 1.5}, "contentChanges": [{"text": "fn main() { y }\n"}]})
    s.notify("textDocument/didChange", {"textDocument": {"uri": "file:///playground/a b.emel", "version": 2}, "contentChanges": [{"text": "x"}]})
    s.notify("textDocument/didChange", {"textDocument": [URI, 2], "contentChanges": [[None, None, "fn main() { z }\n"]]})
    s.notify("textDocument/didClose", {"textDocument": {"uri": URI}, "extra": 1})
    s.notify("textDocument/didOpen", [[URI, "emela", 3, "fn main() { w }\n"]])
    s.request("textDocument/documentSymbol", {"textDocument": d})
    # Numbers out of range make the message malformed; numbers in range do not.
    s.emit("send", '{"jsonrpc":"2.0","id":"r1","method":"textDocument/hover","params":{"textDocument":{"uri":"' + URI + '"},"position":{"line":1e400,"character":0}}}')
    s.emit("send", '{"jsonrpc":"2.0","id":"r2","method":"workspace/symbol","params":{"query":"m","x":-1e400}}')
    s.emit("send", '{"jsonrpc":"2.0","id":"r3","method":"workspace/symbol","params":{"query":"m","x":1e2147483648}}')
    s.emit("send", '{"jsonrpc":"2.0","id":"r4","method":"workspace/symbol","params":{"query":"m","x":' + "9" * 400 + '}}')
    s.emit("send", '{"jsonrpc":"2.0","id":1e400,"method":"workspace/symbol","params":{"query":"m"}}')
    s.emit("send", '{"jsonrpc":"2.0","id":"r5","method":"workspace/symbol","params":{"query":"m","x":[1.7976931348623157e308,1e-400,0e2147483648]}}')
    # Bodies that are not JSON or not a message, and messages in unusual shapes.
    for text in ['', 'x', '{}', '[1,]', '{"method":"m"} x', '{"id":1,"error":{"code":1}}', '{"method":"\\q"}',
                 '[' * 130 + ']' * 130, '[90,"textDocument/documentSymbol",{"textDocument":{"uri":"' + URI + '"}}]',
                 '{"jsonrpc":"2.0","id":91,"id":92,"method":"textDocument/documentSymbol","params":{"textDocument":{"uri":"' + URI + '"}}}',
                 '["textDocument/documentSymbol",{"textDocument":{"uri":"' + URI + '"}}]', '{"jsonrpc":"2.0","id":93,"method":"workspace/symbol","params":{"query":"m"}}\n ']:
        s.emit("send", text)
    s.request("shutdown")


def run(program, lines):
    out = subprocess.run([program], input="\n".join(lines) + "\n", capture_output=True, text=True, encoding="utf-8")
    if out.returncode != 0:
        sys.exit(f"{program} exited with {out.returncode}: {out.stderr[-2000:]}")
    return out.stdout.split("\n")[:-1]


def first_difference(a, b):
    i = 0
    while i < min(len(a), len(b)) and a[i] == b[i]:
        i += 1
    lo = max(0, i - 80)
    return f"  at {i}:\n  blood:  {a[lo:i + 120]!r}\n  oracle: {b[lo:i + 120]!r}"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--blood", default="target/playground-oracle")
    parser.add_argument("--oracle", default=os.path.join(HERE, "target", "release", "playground-oracle"))
    parser.add_argument("--only", choices=["api", "lsp"])
    parser.add_argument("--samples", type=int, default=12)
    args = parser.parse_args()

    files = corpus()
    lines, labels = [], []
    if args.only != "lsp":
        for name, text in [(f"inline {i}", t) for i, t in enumerate(INLINE)] + files:
            for kind in ["check", "format", "compile"]:
                lines.append(command(kind, text))
                labels.append(f"{kind} {name}")
    if args.only != "api":
        programs = [(n, t) for n, t in files if n.startswith("examples/") or n.startswith("crates/emela-driver/")]
        lsp_cases(lines, labels, programs, args.samples)
        invalid_params_cases(lines, labels)

    blood = run(args.blood, lines)
    oracle = run(args.oracle, lines)
    if len(blood) != len(labels) or len(oracle) != len(labels):
        sys.exit(f"expected {len(labels)} results; blood wrote {len(blood)}, the oracle {len(oracle)}")
    differ = 0
    for label, a, b in zip(labels, blood, oracle):
        if a != b:
            differ += 1
            print(f"DIFF {label}\n{first_difference(a, b)}")
    print(f"{len(labels) - differ}/{len(labels)} results match")
    sys.exit(1 if differ else 0)


if __name__ == "__main__":
    main()
