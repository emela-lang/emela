#!/usr/bin/env python3
"""Writes `../testdata/params.tsv`: params for every method in `params_table.py`, valid and broken
in every way this script knows, each with what `serde_json::from_value` makes of them as
`lsp-types` reads them (`ok`, or the error message), asked of this crate (`params-stdin`).

Each line is `method<TAB>params<TAB>expected`, `expected` written as a JSON string (a message
can hold a tab: `unknown variant` quotes the string as it is). `params_tests.blood` reads every
line and checks `Any.read_params` against it. Run from anywhere:

    python3 pkg/blsp/oracle/params_cases.py              # rewrite the file
    python3 pkg/blsp/oracle/params_cases.py --check      # fail if it is out of date
    python3 pkg/blsp/oracle/params_cases.py --full PATH  # write every case to PATH

The cases: a valid example of each method's params (with most optional fields), and for every
value inside it, the example with that value replaced by each of `REPLACEMENTS`, removed, written
twice (a duplicate key), and for objects written as an array of their values; plus the cases in
`EXTRA`. That is about ten thousand cases and 18 MB, mostly copies of the `initialize` example.

The committed file keeps a sample, small enough to travel with the package: in the `initialize`
cases the example is cut down to the path to the changed value (the object that holds it stays
whole unless it is large), and of the cases with the same method and the same message (the value
in `invalid type`, and numbers, names and strings aside) only the first is kept, as is one
accepted case per method and kind of change (replace, remove, duplicate, array); the cases in
`EXTRA` are all kept. For a full check, write the full set with `--full`, put it in
place of `testdata/params.tsv` and run the test.
"""
import json, os, re, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "testdata", "params.tsv")

URI = "file:///w/main.txt"
DOC = {"uri": URI}
POS = {"line": 1, "character": 2}
RANGE = {"start": {"line": 0, "character": 0}, "end": {"line": 3, "character": 4}}
TOKENS = {"workDoneToken": 7, "partialResultToken": "p"}

CAPABILITIES = {
    "workspace": {
        "applyEdit": True,
        "workspaceEdit": {"documentChanges": True, "resourceOperations": ["create", "rename", "delete"],
                          "failureHandling": "textOnlyTransactional", "normalizesLineEndings": True,
                          "changeAnnotationSupport": {"groupsOnLabel": True}},
        "didChangeConfiguration": {"dynamicRegistration": True},
        "didChangeWatchedFiles": {"dynamicRegistration": True, "relativePatternSupport": True},
        "symbol": {"dynamicRegistration": True, "symbolKind": {"valueSet": [1, 2, 3]},
                   "tagSupport": {"valueSet": [1]}, "resolveSupport": {"properties": ["location.range"]}},
        "executeCommand": {"dynamicRegistration": True},
        "workspaceFolders": True,
        "configuration": True,
        "semanticTokens": {"refreshSupport": True},
        "codeLens": {"refreshSupport": True},
        "fileOperations": {"dynamicRegistration": True, "didCreate": True, "willDelete": False},
        "inlineValue": {"refreshSupport": True},
        "inlayHint": {"refreshSupport": True},
        "diagnostic": {"refreshSupport": True},
    },
    "textDocument": {
        "synchronization": {"dynamicRegistration": True, "willSave": True, "willSaveWaitUntil": True, "didSave": True},
        "completion": {"dynamicRegistration": True,
                       "completionItem": {"snippetSupport": True, "documentationFormat": ["markdown", "plaintext"],
                                          "tagSupport": {"valueSet": [1]}, "resolveSupport": {"properties": ["detail"]},
                                          "insertTextModeSupport": {"valueSet": [1, 2]}, "labelDetailsSupport": True},
                       "completionItemKind": {"valueSet": [1, 2]}, "contextSupport": True, "insertTextMode": 2,
                       "completionList": {"itemDefaults": ["commitCharacters"]}},
        "hover": {"dynamicRegistration": True, "contentFormat": ["markdown"]},
        "signatureHelp": {"signatureInformation": {"documentationFormat": ["plaintext"],
                                                   "parameterInformation": {"labelOffsetSupport": True},
                                                   "activeParameterSupport": True}, "contextSupport": True},
        "references": {"dynamicRegistration": True},
        "documentSymbol": {"symbolKind": {"valueSet": [5]}, "hierarchicalDocumentSymbolSupport": True,
                           "tagSupport": {"valueSet": [1]}},
        "definition": {"dynamicRegistration": True, "linkSupport": True},
        "codeAction": {"codeActionLiteralSupport": {"codeActionKind": {"valueSet": ["quickfix", ""]}},
                       "isPreferredSupport": True, "resolveSupport": {"properties": ["edit"]}},
        "documentLink": {"tooltipSupport": True},
        "rename": {"prepareSupport": True, "prepareSupportDefaultBehavior": 1, "honorsChangeAnnotations": True},
        "publishDiagnostics": {"relatedInformation": True, "tagSupport": {"valueSet": [1, 2]}, "versionSupport": False,
                               "codeDescriptionSupport": True, "dataSupport": True},
        "foldingRange": {"rangeLimit": 5000, "lineFoldingOnly": True, "foldingRangeKind": {"valueSet": ["comment", "region"]},
                         "foldingRange": {"collapsedText": False}},
        "selectionRange": {"dynamicRegistration": True},
        "semanticTokens": {"requests": {"range": True, "full": {"delta": True}}, "tokenTypes": ["namespace"],
                           "tokenModifiers": ["declaration"], "formats": ["relative"], "multilineTokenSupport": False},
        "inlayHint": {"resolveSupport": {"properties": ["tooltip"]}},
        "diagnostic": {"relatedDocumentSupport": False},
    },
    "notebookDocument": {"synchronization": {"executionSummaryReport": True}},
    "window": {"workDoneProgress": True, "showMessage": {"messageActionItem": {"additionalPropertiesSupport": True}},
               "showDocument": {"support": True}},
    "general": {"regularExpressions": {"engine": "ECMAScript", "version": "ES2020"},
                "markdown": {"parser": "marked", "version": "1.1.0", "allowedTags": ["div"]},
                "staleRequestSupport": {"cancel": True, "retryOnContentModified": ["textDocument/hover"]},
                "positionEncodings": ["utf-16"]},
    "experimental": {"anything": [1, {"x": None}]},
}

DIAGNOSTIC = {"range": RANGE, "severity": 1, "code": "E1", "codeDescription": {"href": "https://e.example/E1"},
              "source": "emela", "message": "bad", "relatedInformation": [{"location": {"uri": URI, "range": RANGE}, "message": "here"}],
              "tags": [1], "data": {"k": [1, 2]}}

EXAMPLES = {
    "initialize": {"processId": 1, "rootPath": "/w", "rootUri": "file:///w", "initializationOptions": {"a": 1},
                   "capabilities": CAPABILITIES, "trace": "off", "workspaceFolders": [{"uri": "file:///w", "name": "w"}],
                   "clientInfo": {"name": "c", "version": "1"}, "locale": "en", "workDoneToken": "t"},
    "textDocument/completion": {"textDocument": DOC, "position": POS, **TOKENS, "context": {"triggerKind": 2, "triggerCharacter": "."}},
    "textDocument/hover": {"textDocument": DOC, "position": POS, "workDoneToken": 1},
    "textDocument/signatureHelp": {"textDocument": DOC, "position": POS, "workDoneToken": "w", "context": {
        "triggerKind": 1, "triggerCharacter": "(", "isRetrigger": False, "activeSignatureHelp": {
            "signatures": [{"label": "f(a)", "documentation": {"kind": "markdown", "value": "d"},
                            "parameters": [{"label": [2, 3], "documentation": "p"}, {"label": "a"}], "activeParameter": 0}],
            "activeSignature": 0, "activeParameter": 0}}},
    "textDocument/definition": {"textDocument": DOC, "position": POS, **TOKENS},
    "textDocument/typeDefinition": {"textDocument": DOC, "position": POS},
    "textDocument/implementation": {"textDocument": DOC, "position": POS},
    "textDocument/declaration": {"textDocument": DOC, "position": POS},
    "textDocument/references": {"textDocument": DOC, "position": POS, **TOKENS, "context": {"includeDeclaration": True}},
    "textDocument/documentHighlight": {"textDocument": DOC, "position": POS, **TOKENS},
    "textDocument/documentSymbol": {"textDocument": DOC, **TOKENS},
    "workspace/symbol": {"query": "ma", **TOKENS},
    "textDocument/codeAction": {"textDocument": DOC, "range": RANGE, "context": {"diagnostics": [DIAGNOSTIC], "only": ["quickfix"], "triggerKind": 1}, **TOKENS},
    "textDocument/documentLink": {"textDocument": DOC, **TOKENS},
    "textDocument/formatting": {"textDocument": DOC, "options": {"tabSize": 2, "insertSpaces": True, "trimTrailingWhitespace": True,
                                                                 "insertFinalNewline": False, "trimFinalNewlines": True, "custom": "x", "n": 3, "b": False},
                                "workDoneToken": 2},
    "textDocument/rangeFormatting": {"textDocument": DOC, "range": RANGE, "options": {"tabSize": 4, "insertSpaces": False}},
    "textDocument/rename": {"textDocument": DOC, "position": POS, "newName": "n", "workDoneToken": 3},
    "textDocument/prepareRename": {"textDocument": DOC, "position": POS},
    "textDocument/foldingRange": {"textDocument": DOC, **TOKENS},
    "textDocument/selectionRange": {"textDocument": DOC, "positions": [POS, {"line": 0, "character": 0}], **TOKENS},
    "textDocument/semanticTokens/full": {"textDocument": DOC, **TOKENS},
    "textDocument/semanticTokens/range": {"textDocument": DOC, "range": RANGE, **TOKENS},
    "textDocument/inlayHint": {"textDocument": DOC, "range": RANGE, "workDoneToken": 4},
    "$/cancelRequest": {"id": 3},
    "$/setTrace": {"value": "messages"},
    "textDocument/didOpen": {"textDocument": {"uri": URI, "languageId": "emela", "version": 1, "text": "fn main() {}\n"}},
    "textDocument/didChange": {"textDocument": {"uri": URI, "version": 2}, "contentChanges": [{"range": RANGE, "rangeLength": 3, "text": "x"}, {"text": "all"}]},
    "textDocument/didSave": {"textDocument": DOC, "text": "t"},
    "textDocument/didClose": {"textDocument": DOC},
    "textDocument/willSave": {"textDocument": DOC, "reason": 1},
    "workspace/didChangeWatchedFiles": {"changes": [{"uri": URI, "type": 2}]},
    "workspace/didChangeConfiguration": {"settings": {"emela": {"x": 1}}},
    "window/workDoneProgress/cancel": {"token": "t"},
}

# Raw JSON text, so that numbers keep their spelling.
REPLACEMENTS = ["null", "true", "false", "0", "5", "-1", "4294967296", "-2147483649", "18446744073709551616",
                "-9223372036854775809", "1.5", "-0", "1e2", "2.5e-7", "1E400", "\"\"", "\"x y\"",
                "\"caf\u00e9\\u0301\\u200b\\t\\u0007\\\"\"", "[]", "[1]", "{}", "{\"a\":1}"]

EXTRA = [
    # Params that are not an object.
    ("textDocument/hover", "[]"), ("textDocument/hover", "5"), ("textDocument/prepareRename", "[]"),
    ("textDocument/prepareRename", f'[{json.dumps(DOC)}]'), ("textDocument/prepareRename", f'[{json.dumps(DOC)},{json.dumps(POS)}]'),
    ("textDocument/prepareRename", f'[{json.dumps(DOC)},{json.dumps(POS)},1]'), ("textDocument/prepareRename", f'[{json.dumps(DOC)},[1,2]]'),
    ("textDocument/prepareRename", f'[{json.dumps(DOC)},[1,2,3]]'), ("textDocument/prepareRename", f'[["{URI}"],[1]]'),
    ("textDocument/hover", f'{{"textDocument":["{URI}"],"position":[1,2]}}'),
    ("textDocument/hover", f'{{"textDocument":["{URI}"],"position":[1,2,3]}}'),
    ("textDocument/hover", f'{{"textDocument":["{URI}"],"position":[1]}}'),
    ("textDocument/hover", f'{{"textDocument":["{URI}", 1],"position":[1, 2]}}'),
    ("$/cancelRequest", "[3]"), ("$/cancelRequest", "[3,4]"), ("$/cancelRequest", "[]"),
    # Errors in more than one place: the first in the order serde meets them.
    ("textDocument/hover", '{"position":{"line":"a"},"textDocument":{"uri":1}}'),
    ("textDocument/hover", '{"textDocument":{"uri":1},"position":{"line":"a"}}'),
    ("textDocument/hover", '{"position":{"line":1},"textDocument":{}}'),
    ("textDocument/rename", f'{{"textDocument":{json.dumps(DOC)},"position":{{"line":"x"}},"newName":5}}'),
    ("textDocument/rename", f'{{"newName":5,"position":{{"line":"x"}},"textDocument":{json.dumps(DOC)}}}'),
    ("textDocument/rename", '{"workDoneToken":[],"newName":"n"}'),
    ("textDocument/completion", '{"context":{},"textDocument":{"uri":"file:///a"}}'),
    ("textDocument/references", '{"textDocument":{"uri":"file:///a"},"position":{"line":0,"character":0}}'),
    ("textDocument/codeAction", '{"textDocument":{"uri":"file:///a"},"context":{"diagnostics":[{}]},"range":5}'),
    ("textDocument/codeAction", '{"textDocument":{"uri":"file:///a"},"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},"context":{"diagnostics":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},"message":"m","code":5000000000}]}}'),
    ("initialize", "{}"), ("initialize", "null"), ("initialize", '{"capabilities":{},"processId":null,"rootUri":null}'),
    ("initialize", '{"capabilities":{"textDocument":{"publishDiagnostics":{"tagSupport":true}}}}'),
    ("initialize", '{"capabilities":{"textDocument":{"publishDiagnostics":{"tagSupport":false}}}}'),
    ("initialize", '{"capabilities":{"textDocument":{"publishDiagnostics":{"tagSupport":{}}}}}'),
    ("initialize", '{"capabilities":{"textDocument":{"publishDiagnostics":{"tagSupport":[[1]]}}}}'),
    ("initialize", '{"capabilities":{"textDocument":{"publishDiagnostics":{"tagSupport":[[1],2]}}}}'),
    ("initialize", '{"capabilities":{},"trace":{"off":null}}'), ("initialize", '{"capabilities":{},"trace":{"off":1}}'),
    ("initialize", '{"capabilities":{},"trace":{"of":null}}'), ("initialize", '{"capabilities":{},"trace":{"off":null,"verbose":null}}'),
    ("initialize", '{"capabilities":{},"trace":{"off":null,"off":2}}'),
    ("initialize", '{"capabilities":{"workspace":{"workspaceEdit":{"failureHandling":"abort","resourceOperations":["move"]}}}}'),
    ("initialize", '{"capabilities":{"textDocument":{"markdown":5,"hover":{"contentFormat":["html"]}}}}'),
    ("initialize", '{"capabilities":{"textDocument":{"semanticTokens":{"requests":{"full":5},"tokenTypes":[],"tokenModifiers":[],"formats":[]}}}}'),
    ("initialize", '{"capabilities":{"textDocument":{"semanticTokens":{"requests":{"full":{"delta":5}},"tokenTypes":[],"tokenModifiers":[],"formats":[]}}}}'),
    ("initialize", '{"capabilities":{"textDocument":{"semanticTokens":{"requests":{},"tokenTypes":[]}}}}'),
    ("initialize", '{"capabilities":{},"processId":-5}'), ("initialize", '{"capabilities":{},"processId":"5"}'),
    ("initialize", '{"capabilities":{},"workspaceFolders":[{"uri":"file:///w"}]}'),
    ("initialize", '{"capabilities":{},"clientInfo":{}}'),
    ("initialize", '{"capabilities":[]}'),
    ("initialize", '{"capabilities":[null]}'),
    ("initialize", '{"capabilities":{},"rootUri":"file:///a b"}'),
    # Formatting properties: the flattened map takes every key the struct does not know.
    ("textDocument/formatting", f'{{"textDocument":{json.dumps(DOC)},"options":{{"tabSize":2,"insertSpaces":true,"x":null}}}}'),
    ("textDocument/formatting", f'{{"textDocument":{json.dumps(DOC)},"options":{{"tabSize":2,"insertSpaces":true,"x":5000000000}}}}'),
    ("textDocument/formatting", f'{{"textDocument":{json.dumps(DOC)},"options":{{"tabSize":2,"insertSpaces":true,"x":[1]}}}}'),
    ("textDocument/formatting", f'{{"textDocument":{json.dumps(DOC)},"options":{{"x":[1]}}}}'),
    ("textDocument/formatting", f'{{"textDocument":{json.dumps(DOC)},"options":[2,true]}}'),
    ("textDocument/formatting", f'{{"textDocument":{json.dumps(DOC)},"options":{{"tabSize":2,"insertSpaces":true,"tabSize":3}}}}'),
    # Duplicate keys: the last value, in the place of the first.
    ("textDocument/hover", '{"textDocument":{"uri":1},"position":{"line":"a"},"textDocument":{"uri":"file:///a"}}'),
    ("textDocument/hover", '{"textDocument":{"uri":"file:///a"},"position":{"line":"a"},"textDocument":{"uri":1}}'),
    # URIs as fluent-uri parses them.
] + [("textDocument/hover", json.dumps({"textDocument": {"uri": u}, "position": POS})) for u in [
    "", "a", "file:///a b", "file:///%", "file:///%4", "file:///%4g", "file:///%41", "%41:x", "1a:b", ":x", "a:b:c",
    "//host", "//host:80/p", "//host:8a/p", "//h:1:2", "//[::1]/p", "//[::1", "//[:::1]/", "//[1:2:3:4:5:6:7:8]",
    "//[1:2:3:4:5:6:7]", "//[1::2::3]", "//[::ffff:1.2.3.4]", "//[::1.2.3.256]", "//[1:2:3:4:5:6:7:1.2.3.4]",
    "//[v1.x]", "//u@[::1]:5/x", "//u@[bad]", "//u@h%zz", "//u@h:x", "http://a/b?c#d", "http://a/b?c#d#e",
    "http://a/b?c d", "a/b:c", "a:b", "./a:b", "?q", "#f", "http://ü", "file:///\u00e9", "file:///C:/x",
    "untitled:Untitled-1", "x://h/p\\q", "http://a@b@c", "//:80", "//a:", "//@", "s://[", "s://]",
]]


# Numbers and strings that `invalid type` spells: through `serde_json`'s number parser and
# zmij's float formatting, and Rust's `Debug` for strings.
SPELLED = ["1.0", "0.1", "1e15", "1e16", "1.5e16", "123456789012345678901234567890", "-123456789012345678901234567890.5",
           "-1.5e-300", "1e-400", "-1e-400", "4.9e-324", "2.2250738585072011e-308", "1.7976931348623157e308",
           "-9223372036854775808", "-9223372036854775807", "9223372036854775808", "18446744073709551615", "-0.0", "0e0",
           "9007199254740993.0", "0.30000000000000004441", "1.00000000000000011102230246251565404236316680908203125",
           "123.456e-5", "1E+2", "1e-7", "0.00001", "0.000001", "12345678901234567890.123", "1e2147483648", "0e2147483648",
           "1e-2147483648", "-5e-324", "100", "-100",
           '"\\u0000"', '"\\u001f\\u007f\\u00a0\\u00ad"', '"\\u0300a\\u0300"', '"\\u200d\\ufeff\\u2028\\ue000\\u0378"',
           '"\\ud83d\\ude00\\udb40\\udc01"', '"it\'s \\\\ \\/ \\b\\f\\n\\r"', '"é中कि"']
EXTRA += [("textDocument/hover", f'{{"textDocument":{json.dumps(DOC)},"position":{{"line":{v},"character":0}}}}') for v in SPELLED]
EXTRA += [("textDocument/hover", f'{{"textDocument":{json.dumps(DOC)},"position":{{"line":0,"character":0}},"workDoneToken":{v}}}') for v in SPELLED]


def mutations(value, path=()):
    """(path, how, replacement text or None for removal) for every value under `value`."""
    out = []
    if isinstance(value, dict):
        for k, v in value.items():
            out.append((path + (k,), "remove", None))
            out.append((path + (k,), "duplicate", None))
            for r in REPLACEMENTS:
                out.append((path + (k,), "replace", r))
            if isinstance(v, dict) and v:
                out.append((path + (k,), "array", None))
            out.extend(mutations(v, path + (k,)))
    elif isinstance(value, list):
        for i, v in enumerate(value):
            for r in REPLACEMENTS[:6] + ["\"x\"", "{}"]:
                out.append((path + (i,), "replace", r))
            out.extend(mutations(v, path + (i,)))
    return out


def render(value, path, how, replacement):
    """`value` as JSON text with the mutation applied at `path`."""
    if not path:
        raise ValueError
    key = path[0]
    if isinstance(value, dict):
        parts = []
        for k, v in value.items():
            if k == key and len(path) == 1:
                if how == "remove":
                    continue
                if how == "duplicate":
                    parts.append(f"{json.dumps(k)}:\"dup\"")
                    parts.append(f"{json.dumps(k)}:{json.dumps(v)}")
                    continue
                if how == "array":
                    parts.append(f"{json.dumps(k)}:{json.dumps(list(v.values()))}")
                    continue
                parts.append(f"{json.dumps(k)}:{replacement}")
            elif k == key:
                parts.append(f"{json.dumps(k)}:{render(v, path[1:], how, replacement)}")
            else:
                parts.append(f"{json.dumps(k)}:{json.dumps(v)}")
        return "{" + ",".join(parts) + "}"
    items = []
    for i, v in enumerate(value):
        if i == key and len(path) == 1:
            items.append(replacement)
        elif i == key:
            items.append(render(v, path[1:], how, replacement))
        else:
            items.append(json.dumps(v))
    return "[" + ",".join(items) + "]"


def prune(example, path):
    """`example` (the `initialize` params) cut down to the path to `path`'s value: every object on
    the way keeps only the key that leads there, and so does the one that holds the value when it
    is large (over 300 bytes of JSON); at the top,
    `capabilities` (required) stays, as `{}` when the path does not go through it."""
    if len(path) <= 1:
        out = dict(example)
        if path != ("capabilities",):
            out["capabilities"] = {}
        return out
    def keep(value, rest):
        if len(rest) == 1:
            if isinstance(value, dict) and len(json.dumps(value)) > 300:
                return {rest[0]: value[rest[0]]}
            return value
        key = rest[0]
        if isinstance(value, dict):
            return {key: keep(value[key], rest[1:])}
        return [keep(v, rest[1:]) if i == key else v for i, v in enumerate(value)]
    out = {k: v for k, v in example.items() if k != "capabilities"} if path[0] != "capabilities" else {}
    out["capabilities"] = {}
    out[path[0]] = keep(example[path[0]], path[1:]) if len(path) > 1 else example[path[0]]
    return out


def cases(full):
    """(method, params, kind) for every case; `kind` names the change, for the sample."""
    out = []
    for method, example in EXAMPLES.items():
        out.append((method, json.dumps(example, separators=(",", ":")), "example"))
        for path, how, replacement in mutations(example):
            base = example if full or method != "initialize" else prune(example, path)
            kind = f"{how} {replacement}" if how == "replace" else how
            out.append((method, render(base, path, how, replacement), kind))
    out.extend((m, p, "extra") for m, p in EXTRA)
    seen, unique = set(), []
    for c in out:
        if c[:2] not in seen:
            seen.add(c[:2])
            unique.append(c)
    return unique


def shape(message):
    """A message with the names, numbers and strings in it left out."""
    message = re.sub(r"^invalid type: .*, expected", "invalid type: _, expected", message)
    message = re.sub(r"`[^`]*`", "`_`", message)
    message = re.sub(r'string "(?:[^"\\]|\\.)*"', "string _", message)
    return re.sub(r"[0-9]+", "0", message)


def generate(full):
    cs = cases(full)
    stdin = "".join(f"{m}\t{p}\n" for m, p, _ in cs)
    res = subprocess.run(["cargo", "run", "--offline", "-q", "--", "params-stdin"], cwd=HERE, input=stdin,
                         check=True, capture_output=True, text=True).stdout.splitlines()
    assert len(res) == len(cs)
    lines, seen = [], set()
    for (m, p, kind), r in zip(cs, res):
        if r == "bad message":
            continue  # lsp-server refuses the whole message (a number out of range)
        expected = r[4:] if r.startswith("err\t") else r
        if not full and kind != "extra":
            key = (m, kind.split(" ")[0]) if expected == "ok" else (m, shape(expected))
            if key in seen:
                continue
            seen.add(key)
        assert "\t" not in p and "\n" not in p
        lines.append(f"{m}\t{p}\t{json.dumps(expected, ensure_ascii=False)}\n")
    return "".join(lines)


if "--full" in sys.argv:
    path = sys.argv[sys.argv.index("--full") + 1]
    text = generate(True)
    open(path, "w", encoding="utf-8").write(text)
    print(f"{text.count(chr(10))} cases")
    sys.exit(0)
text = generate(False)
if "--check" in sys.argv:
    if open(OUT, encoding="utf-8").read() != text:
        sys.exit("testdata/params.tsv is out of date: run python3 pkg/blsp/oracle/params_cases.py")
else:
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    open(OUT, "w", encoding="utf-8").write(text)
    print(f"{text.count(chr(10))} cases")
