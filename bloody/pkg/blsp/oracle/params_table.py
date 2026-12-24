#!/usr/bin/env python3
"""Writes `../params_table.blood`: how `lsp-types` 0.97 reads the params of the methods a client
sends, as a table that `params.blood` walks to report the errors `serde` and `serde_json` report,
and the characters Rust's `Debug` escapes in a string (asked of this crate: `cargo run -- escapes`).

Reads the `lsp-types` sources from the Cargo registry and follows every type that the params of
`METHODS` reach. Each line of the table is one type:

    <id> S <name> <field>...     a struct; a field is <key>:<type>[:<flags>], flags `o` (missing
                                 is `None`: an `Option` without `deserialize_with`), `d` (has
                                 `#[serde(default)]`), `f` (`#[serde(flatten)]`, key `-`), `t`
                                 (`TagSupport::deserialize_compat`)
    <id> U <name> <variant>...   an untagged enum; a variant is a type, or `-` for a unit variant
    <id> E <name> <variant>...   an enum of unit variants, written as their names
    <id> O <type>                Option<type>
    <id> V <type>                Vec<type>
    <id> M <type>                HashMap<String, type>
    <id> A <type> <n>            [type; n]

A type is a number: one of the lines, or a primitive (0 u32, 1 i32, 2 bool, 3 String, 4 Uri,
5 serde_json::Value, 6 u64). Newtypes and `#[serde(transparent)]` structs are their field's type.
Lines that start with `m` map a method to the type of its params. Run from anywhere:

    python3 pkg/blsp/oracle/params_table.py            # rewrite the table
    python3 pkg/blsp/oracle/params_table.py --check    # fail if the table is out of date
"""
import glob, os, re, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "params_table.blood")
SRC = sorted(glob.glob(os.path.expanduser("~/.cargo/registry/src/*/lsp-types-0.97.0/src")))[0]

# Client-to-server methods whose params `blsp` has types for, and the `lsp-types` params.
METHODS = [
    ("initialize", "InitializeParams"),
    ("textDocument/completion", "CompletionParams"),
    ("textDocument/hover", "HoverParams"),
    ("textDocument/signatureHelp", "SignatureHelpParams"),
    ("textDocument/declaration", "GotoDefinitionParams"),
    ("textDocument/definition", "GotoDefinitionParams"),
    ("textDocument/typeDefinition", "GotoDefinitionParams"),
    ("textDocument/implementation", "GotoDefinitionParams"),
    ("textDocument/references", "ReferenceParams"),
    ("textDocument/documentHighlight", "DocumentHighlightParams"),
    ("textDocument/documentSymbol", "DocumentSymbolParams"),
    ("workspace/symbol", "WorkspaceSymbolParams"),
    ("textDocument/codeAction", "CodeActionParams"),
    ("textDocument/documentLink", "DocumentLinkParams"),
    ("textDocument/formatting", "DocumentFormattingParams"),
    ("textDocument/rangeFormatting", "DocumentRangeFormattingParams"),
    ("textDocument/rename", "RenameParams"),
    ("textDocument/prepareRename", "TextDocumentPositionParams"),
    ("textDocument/foldingRange", "FoldingRangeParams"),
    ("textDocument/selectionRange", "SelectionRangeParams"),
    ("textDocument/semanticTokens/full", "SemanticTokensParams"),
    ("textDocument/semanticTokens/range", "SemanticTokensRangeParams"),
    ("textDocument/inlayHint", "InlayHintParams"),
    ("$/cancelRequest", "CancelParams"),
    ("$/setTrace", "SetTraceParams"),
    ("textDocument/didOpen", "DidOpenTextDocumentParams"),
    ("textDocument/didChange", "DidChangeTextDocumentParams"),
    ("textDocument/didSave", "DidSaveTextDocumentParams"),
    ("textDocument/didClose", "DidCloseTextDocumentParams"),
    ("textDocument/willSave", "WillSaveTextDocumentParams"),
    ("workspace/didChangeWatchedFiles", "DidChangeWatchedFilesParams"),
    ("workspace/didChangeConfiguration", "DidChangeConfigurationParams"),
    ("window/workDoneProgress/cancel", "WorkDoneProgressCancelParams"),
]

FIRST = 7  # the first number after the primitives
PRIMS = {"u32": 0, "i32": 1, "bool": 2, "String": 3, "Uri": 4, "Value": 5, "LSPAny": 5, "u64": 6}


def read_items():
    text = ""
    for f in sorted(glob.glob(SRC + "/**/*.rs", recursive=True)):
        text += open(f, encoding="utf-8").read() + "\n"
    text = re.sub(r"//[^\n]*", "", text)
    items = {}
    pat = re.compile(r"((?:#\[[^\]]*\]\s*)*)pub (struct|enum|type) (\w+)\s*(<[^>{=]*>)?\s*(\{|\(|=|;)")
    for m in pat.finditer(text):
        attrs, kind, name, generics, opener = m.groups()
        start = m.end()
        if opener == "{":
            depth, i = 1, start
            while depth:
                depth += {"{": 1, "}": -1}.get(text[i], 0)
                i += 1
            body = text[start:i - 1]
        elif opener == "(":
            depth, i = 1, start
            while depth:
                depth += {"(": 1, ")": -1}.get(text[i], 0)
                i += 1
            body = text[start:i - 1]
        elif opener == "=":
            body = text[start:text.index(";", start)]
        else:
            body = ""
        params = [g.strip() for g in generics[1:-1].split(",")] if generics else []
        if name in items:
            continue
        items[name] = (kind, opener, attrs, body, params)
    return items


def serde_attrs(attrs):
    out = []
    for a in re.findall(r"#\[serde\(((?:[^()]|\([^()]*\))*)\)\]", attrs, re.S):
        for part in re.findall(r'(\w+(?:\s*=\s*"[^"]*")?)', a):
            out.append(re.sub(r"\s+", "", part))
    return out


def split_top(s, sep=","):
    out, depth, cur = [], 0, ""
    for c in s:
        if c in "<([{":
            depth += 1
        elif c in ">)]}":
            depth -= 1
        if c == sep and depth == 0:
            out.append(cur)
            cur = ""
        else:
            cur += c
    if cur.strip():
        out.append(cur)
    return [x.strip() for x in out]


def camel(name):
    parts = name.split("_")
    return parts[0] + "".join(p[:1].upper() + p[1:] for p in parts[1:])


class Gen:
    def __init__(self, items):
        self.items = items
        self.ids = {}
        self.lines = []

    def new_id(self, key):
        n = FIRST + len(self.lines)
        self.ids[key] = n
        self.lines.append(None)
        return n

    def set(self, n, line):
        self.lines[n - FIRST] = f"{n} {line}"

    def ty(self, t, env):
        t = re.sub(r"\s+", " ", t.strip())
        t = re.sub(r"^(std::collections::|std::borrow::|serde_json::|crate::|lsp_types::)", "", t)
        if t in env:
            return env[t]
        if t in PRIMS:
            return PRIMS[t]
        m = re.fullmatch(r"\[(.*);\s*(\d+)\]", t)
        if m:
            inner = self.ty(m.group(1), env)
            key = ("A", inner, m.group(2))
            if key not in self.ids:
                self.set(self.new_id(key), f"A {inner} {m.group(2)}")
            return self.ids[key]
        m = re.fullmatch(r"(\w+)\s*<(.*)>", t)
        if m:
            head, args = m.group(1), split_top(m.group(2))
            if head == "Option":
                return self.wrap("O", self.ty(args[0], env))
            if head == "Vec":
                return self.wrap("V", self.ty(args[0], env))
            if head == "Box":
                return self.ty(args[0], env)
            if head == "Cow":
                return PRIMS["String"]
            if head == "HashMap":
                assert args[0] == "String", t
                return self.wrap("M", self.ty(args[1], env))
            return self.named(head, [self.ty(a, env) for a in args])
        return self.named(t, [])

    def wrap(self, kind, inner):
        key = (kind, inner)
        if key in self.ids:
            return self.ids[key]
        n = self.new_id(key)
        self.set(n, f"{kind} {inner}")
        return n

    def struct_line(self, name, body, camel_case, env):
        out = []
        for chunk in split_top(body):
            m = re.fullmatch(r"((?:#\[(?:[^\[\]]|\[[^\]]*\])*\]\s*)*)(?:pub )?(\w+)\s*:\s*(.*)", chunk, re.S)
            assert m, (name, chunk)
            fattrs, fname, ftype = m.groups()
            if 'cfg(feature = "proposed")' in fattrs:
                continue  # lsp-types is built without `proposed`
            flags = ""
            key_name = camel(fname) if camel_case else fname
            for a in serde_attrs(fattrs):
                if a.startswith("rename="):
                    key_name = a.split('"')[1]
                elif a in ("default", 'default="Default::default"'):
                    flags += "d"
                elif a == "flatten":
                    flags += "f"
                    key_name = "-"
                elif a == 'deserialize_with="TagSupport::deserialize_compat"':
                    flags += "t"
                elif a.startswith("skip_serializing_if") or a.startswith("serialize_with"):
                    pass
                else:
                    raise SystemExit(f"{name}.{fname}: unsupported serde attribute {a}")
            ftype = ftype.strip()
            if ftype.startswith("Option<") and "t" not in flags:
                flags += "o"
            if "t" in flags:
                ftype = "TagSupport<" + re.fullmatch(r"Option<TagSupport<(.*)>>", ftype).group(1) + ">"
            out.append(f"{key_name}:{self.ty(ftype, env)}" + (f":{flags}" if flags else ""))
        return " ".join([f"S {name}"] + out)

    def named(self, name, args):
        key = (name, tuple(args))
        if key in self.ids:
            return self.ids[key]
        kind, opener, attrs, body, params = self.items[name]
        env = dict(zip(params, args))
        sa = serde_attrs(attrs)
        if kind == "type":
            n = self.ty(body, env)
            self.ids[key] = n
            return n
        if kind == "struct" and opener == "(":
            fields = split_top(body)
            assert len(fields) == 1, name
            n = self.ty(re.sub(r"^pub\s+", "", fields[0]), env)
            self.ids[key] = n
            return n
        if kind == "struct":
            assert not [a for a in sa if a not in ('rename_all="camelCase"',)], (name, sa)
            n = self.new_id(key)
            self.set(n, self.struct_line(name, body, 'rename_all="camelCase"' in sa, env))
            return n
        # Enums.
        n = self.new_id(key)
        variants = split_top(body)
        if "untagged" in sa:
            out = []
            for v in variants:
                m = re.fullmatch(r"(\w+)\s*\((.*)\)", v, re.S)
                if m:
                    out.append(str(self.ty(m.group(2), env)))
                elif re.fullmatch(r"\w+", v):
                    out.append("-")
                elif re.fullmatch(r"(\w+)\s*\{(.*)\}", v, re.S):
                    vm = re.fullmatch(r"(\w+)\s*\{(.*)\}", v, re.S)
                    vn = self.new_id((name, vm.group(1)))
                    self.set(vn, self.struct_line(f"{name}::{vm.group(1)}", vm.group(2), False, env))
                    out.append(str(vn))
                else:
                    raise SystemExit(f"{name}: unsupported untagged variant {v}")
            self.set(n, f"U {name} " + " ".join(out))
            return n
        assert all(a in ('rename_all="lowercase"', 'rename_all="camelCase"') for a in sa), (name, sa)
        out = []
        for v in variants:
            if 'cfg(feature = "proposed")' in v:
                continue
            m = re.fullmatch(r"((?:#\[[^\]]*\]\s*)*)(\w+)", v.strip(), re.S)
            if not m:
                raise SystemExit(f"{name}: unsupported variant {v}")
            vname = m.group(2)
            if 'rename_all="lowercase"' in sa:
                vname = vname.lower()
            elif 'rename_all="camelCase"' in sa:
                vname = vname[:1].lower() + vname[1:]
            for a in serde_attrs(m.group(1)):
                if a.startswith("rename="):
                    vname = a.split('"')[1]
            out.append(vname)
        self.set(n, f"E {name} " + " ".join(out))
        return n


def generate():
    g = Gen(read_items())
    methods = [(m, g.ty(t, {})) for m, t in METHODS]
    body = "\n".join(g.lines + [f"m {m} {n}" for m, n in methods])
    escapes = subprocess.run(["cargo", "run", "--offline", "-q", "--", "escapes"], cwd=HERE, check=True,
                             capture_output=True, text=True).stdout.strip()
    return (
        "/// Generated by `oracle/params_table.py` from the sources of `lsp-types` 0.97 and from Rust's\n"
        "/// `Debug` for `str`; do not edit. The format is described there.\n"
        "namespace blsp\n\n"
        f'priv const SHAPES: str = r#"\n{body}\n"#\n\n'
        "/// The characters `str`'s `Debug` writes as `\\u{...}`, as ranges `first-last` in hex.\n"
        f'priv const DEBUG_ESCAPES: str = "{escapes}"\n'
    )


text = generate()
if "--check" in sys.argv:
    if open(OUT, encoding="utf-8").read() != text:
        sys.exit("params_table.blood is out of date: run python3 pkg/blsp/oracle/params_table.py")
else:
    open(OUT, "w", encoding="utf-8").write(text)
