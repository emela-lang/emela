#!/usr/bin/env python3
"""Compare the lists that the specification and the implementation both keep.

    drift.py                     compare the lists; needs no build
    drift.py sections [COMMIT]   the sections of spec/ whose text differs from that in COMMIT (default:
                                 the commit before the last one that changed spec/)

`--root DIR` reads another checkout than the one that has this script.

The lists are the diagnostic codes, the reserved words (with the grammars of the editors), the
experimental features and the quick fixes. Exits with 0 when they agree, 1 when they differ, and 2
when a list cannot be read. A list that comes out short is an error, not an agreement: the form of
its source changed, and this script has to follow it.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

HEADING = re.compile(r"#+ .*`\[([a-z0-9.-]+)\]`\s*$")
CODE = re.compile(r"\b[EW]\d{4}\b")
WORD = re.compile(r"`([A-Za-z]+)`")

# Words the parser looks for only to report a form that is not written (E1403, E1101). They are
# identifiers everywhere, so [kw.contextual] does not list them.
ONLY_IN_ERRORS = {"implements", "default"}


class Unreadable(Exception):
    """A list is not where it was, or not in the form it had."""


def at_least(count, items, what):
    if len(items) < count:
        raise Unreadable(f"{what}: found {len(items)}, expected at least {count}")
    return items


def one(pattern, text, what, flags=re.S):
    match = re.search(pattern, text, flags)
    if not match:
        raise Unreadable(f"{what}: not found")
    return match.group(1)


def split_sections(text):
    """The text under each named heading, up to the next named heading."""
    sections, name = {}, None
    for line in text.splitlines():
        if heading := HEADING.match(line):
            name = heading.group(1)
            sections[name] = []
        if name:
            sections[name].append(line)
    return {name: "\n".join(lines).strip() for name, lines in sections.items()}


def table(text, what):
    """The rows of the tables in a section, without the heads."""
    rows = [
        [cell.strip() for cell in re.split(r"(?<!\\)\|", line.strip())[1:-1]]
        for line in text.splitlines()
        if line.startswith("|")
    ]
    rules = [i for i, row in enumerate(rows) if all(re.fullmatch(r":?-+:?", c) for c in row)]
    if not rules:
        raise Unreadable(f"{what}: no table")
    heads = {i - 1 for i in rules} | set(rules)
    return [row for i, row in enumerate(rows) if i not in heads]


def without_comments(rust):
    return re.sub(r"^\s*//.*$", "", rust, flags=re.M)


def rust_fn(text, name):
    return one(rf"^(?:pub(?:\(\w+\))? )?fn {name}\(.*?\n?(\{{\n.*?^\}})", text, f"fn {name}", re.S | re.M)


class Tree:
    def __init__(self, root):
        self.root = Path(root)
        self.sections = {}
        for path in sorted((self.root / "spec").rglob("*.md")):
            self.sections.update(split_sections(path.read_text(encoding="utf-8")))

    def section(self, name):
        if name not in self.sections:
            raise Unreadable(f"[{name}] is not in spec/")
        return self.sections[name]

    def read(self, path):
        try:
            return (self.root / path).read_text(encoding="utf-8")
        except FileNotFoundError:
            raise Unreadable(f"{path} does not exist") from None

    def rust(self, crate="*"):
        for path in sorted((self.root / "crates").glob(f"{crate}/src/**/*.rs")):
            yield path, without_comments(path.read_text(encoding="utf-8"))


# What the specification says


def spec_codes(tree):
    """Each code of [diag.list], with its meaning."""
    codes = {}
    for row in table(tree.section("diag.list"), "[diag.list]"):
        if not CODE.fullmatch(row[0]) or len(row) < 4:
            raise Unreadable(f"[diag.list]: a row that is not a code: {row}")
        codes[row[0]] = row[2]
    return at_least(100, codes, "codes of [diag.list]")


def spec_words(tree):
    """The words of [kw]: reserved, unused (a part of reserved), future and contextual, and those of
    an experimental feature as {word: feature}."""
    text = tree.section("kw.reserved")
    reserved, unused = set(), set()
    for category, words in table(text, "[kw.reserved]"):
        reserved |= set(WORD.findall(words))
        if "not used" in category:
            unused |= set(WORD.findall(words))
    features = {}
    for paragraph in re.findall(r"^Experimental .*$", text, re.M):
        match = re.match(r"Experimental \(`([a-z-]+)`\)\. (.*?) (?:is|are) also (?:a )?reserved word", paragraph)
        if not match:
            raise Unreadable(f"[kw.reserved]: which words are reserved? {paragraph[:80]}")
        features |= dict.fromkeys(WORD.findall(match.group(2)), match.group(1))

    lists = re.findall(r"^`[a-zA-Z]+`(?: `[a-zA-Z]+`)*$", tree.section("kw.future"), re.M)
    contextual = {}
    for words, position in table(tree.section("kw.contextual"), "[kw.contextual]"):
        feature = re.match(r"Experimental \(`([a-z-]+)`\)", position)
        contextual |= dict.fromkeys(WORD.findall(words), feature and feature.group(1))
    return {
        "reserved": at_least(20, reserved, "words of [kw.reserved]"),
        "unused": unused,
        "features": features,
        "future": at_least(10, set(WORD.findall(" ".join(lists))), "words of [kw.future]"),
        "contextual": at_least(5, contextual, "words of [kw.contextual]"),
    }


def spec_features(tree):
    rows = table(tree.section("intro.experimental"), "[intro.experimental]")
    return at_least(1, {name for row in rows for name in re.findall(r"^`([a-z-]+)`$", row[0])}, "features of [intro.experimental]")


def spec_fixes(tree):
    """The codes with a quick fix in [lsp.code-action], and those whose fix is automatic."""
    text = tree.section("lsp.code-action")
    automatic = set(CODE.findall(one(r"The quick fixes of ([^\n]*?) are automatic\.", text, "automatic quick fixes")))
    fixes = set()
    for item in re.findall(r"^  - (.*)$", one(r"^- The fixes are as follows\.\n((?:  .*\n?)+)", text, "list of quick fixes", re.M), re.M):
        # `E1 and E2 (what they are): the fix`, whose fix may name other codes.
        head = re.sub(r"`[^`]*`", "", item)
        while (shorter := re.sub(r"\([^()]*\)", "", head)) != head:
            head = shorter
        codes = CODE.findall(head.split(":")[0])
        if not codes:
            raise Unreadable(f"[lsp.code-action]: a quick fix of which code? {item[:80]}")
        fixes |= set(codes)
    return at_least(10, fixes, "quick fixes of [lsp.code-action]"), at_least(5, automatic, "automatic quick fixes of [lsp.code-action]")


# What the implementation has

CODES = "crates/emela-driver/src/diagnostic/code.rs"
SYNTAX_CODES = "crates/emela-syntax/src/diagnostic.rs"
LEXER = "crates/emela-syntax/src/lexer/name.rs"
FEATURES = "crates/emela-driver/src/project/experimental.rs"
FIXES = "crates/emela-driver/src/ide/actions/quickfix.rs"
TREE_SITTER = "editors/tree-sitter-emela/grammar.js"
HIGHLIGHTS = "editors/tree-sitter-emela/queries/highlights.scm"
VIM = "editors/nvim/syntax/emela.vim"
VSCODE = "editors/vscode/syntaxes/emela.tmLanguage.json"


def code_names(tree):
    """The code of each constant (`code::X`) and each variant (`DiagnosticCode::X`)."""
    constants = dict(re.findall(r'const (\w+): &str =\s*"([EW]\d{4})"', without_comments(tree.read(CODES))))
    variants = {}
    arms = one(r"fn as_str\(self\).*?\{(.*?)\n    \}", without_comments(tree.read(SYNTAX_CODES)), "DiagnosticCode::as_str")
    for names, code in re.findall(r'((?:Self::\w+[\s|]*)+)=>\s*"([EW]\d{4})"', arms):
        variants |= dict.fromkeys(re.findall(r"Self::(\w+)", names), code)
    for name, variant in re.findall(r"const (\w+): &str =\s*DiagnosticCode::(\w+)", tree.read(CODES)):
        constants[name] = variants[variant]
    return at_least(80, constants, f"codes of {CODES}"), at_least(30, variants, f"codes of {SYNTAX_CODES}")


def lexer_words(tree):
    """The words `keyword` always reserves, with their tokens, and those it reserves with a feature,
    with the feature. A word can be in both."""
    body = rust_fn(without_comments(tree.read(LEXER)), "keyword")
    always, with_feature = {}, {}
    for names, feature, kind in re.findall(r'((?:"\w+"[\s|]*)+)(?:if features\.(\w+)\s*)?=>\s*(\w+)', body):
        words = re.findall(r'"(\w+)"', names)
        if feature:
            with_feature |= dict.fromkeys(words, feature.replace("_", "-"))
        else:
            always |= dict.fromkeys(words, kind)
    if set(always) | set(with_feature) != set(re.findall(r'"(\w+)"', body)):
        raise Unreadable(f"{LEXER}: an arm of `keyword` in a form that is not known")
    return at_least(30, always, f"words of {LEXER}"), with_feature


def parser_words(tree):
    words = set()
    for _, text in tree.rust("emela-syntax"):
        words |= set(re.findall(r'contextual_kw\([^()"]*"(\w+)"', text))
    return at_least(5, words, "contextual keywords of the parser")


def implemented_features(tree):
    names = {}
    for _, text in tree.rust():
        names |= dict(re.findall(r'pub const (\w+): &str = "([a-z-]+)";', text))
    entries = re.findall(
        r"Feature \{\s*name: ([\w:]+|\"[a-z-]+\"),.*?stage: Stage::(\w+)",
        one(r"pub const FEATURES[^=]*= &\[(.*?)\n\];", tree.read(FEATURES), "FEATURES"),
        re.S,
    )
    features = {}
    for name, stage in entries:
        constant = name.split("::")[-1]
        if not name.startswith('"') and constant not in names:
            raise Unreadable(f"{FEATURES}: the value of {name} is not known")
        features[name.strip('"') if name.startswith('"') else names[constant]] = stage
    return at_least(1, features, "FEATURES")


def implemented_fixes(tree, constants, variants):
    text = without_comments(tree.read(FIXES))

    def codes(body):
        found = {constants[name] for name in re.findall(r"\bcode::([A-Z_]+)", body)}
        return found | {variants[name] for name in re.findall(r"\bDiagnosticCode::(\w+)", body)}

    # A condition on another diagnostic (`d.code == ...`) is not a code that has a fix.
    fixes = re.sub(r"\b(?!diagnostic\b)\w+\.code == Some\([^)]*\)", "", rust_fn(text, "quickfixes"))
    return (
        at_least(10, codes(fixes), f"quick fixes of {FIXES}"),
        at_least(5, codes(rust_fn(text, "has_automatic_fix")), f"automatic quick fixes of {FIXES}"),
    )


# The words of the editors, each as (words with syntax, words marked as an error, contextual words).
# A word marked as an error is one that is reserved and has no syntax.


def tree_sitter_words(tree):
    text = re.sub(r"^\s*(?://|\*|/\*).*$", "", tree.read(TREE_SITTER), flags=re.M)
    reserved = set(re.findall(r"'(\w+)'", one(r"const RESERVED = \[(.*?)\];", text, f"RESERVED of {TREE_SITTER}")))
    rules = re.sub(r"field\('\w+'", "", text[text.index("rules: {") :])
    others = {w for w in re.findall(r"'(\w+)'", rules) if w.isalpha()} - reserved
    return at_least(20, reserved, f"RESERVED of {TREE_SITTER}"), None, others


def highlighted_words(tree):
    text = re.sub(r"^\s*;.*$", "", tree.read(HIGHLIGHTS), flags=re.M)
    text = re.sub(r"\(#[^)]*\)", "", text)
    words = {w for w in re.findall(r'"(\w+)"', text)}
    # A word that is a node of its own (`self: _ => 'self'`) is highlighted by the name of the node.
    for node, word in re.findall(r"^\s*(\w+): _ => '(\w+)',", tree.read(TREE_SITTER), re.M):
        if word.isalpha() and f"({node})" in text:
            words.add(word)
    return at_least(20, words, f"words of {HIGHLIGHTS}")


def vim_words(tree):
    text = re.sub(r"\n\s*\\", " ", tree.read(VIM))
    syntax, errors, contextual = set(), set(), set()
    for group, rest in re.findall(r"^syntax keyword (\w+)\s+(.*)$", text, re.M):
        words = {w for w in rest.split() if w.isalpha()} - {"contained", "skipwhite", "skipnl"}
        if group == "emelaReserved":
            errors |= words
        elif group not in ("emelaTodo", "emelaBoolean", "emelaPreludeConstructor"):
            syntax |= words
    for group, rest in re.findall(r"^syntax match (\w+)\s+(\".*)$", text, re.M):
        if group in ("emelaContextual", "emelaStorageClass", "emelaDelegationBy"):
            pattern = rest[1 : rest.index('"', 1)]
            contextual |= set(re.findall(r"(?<![A-Za-z\\])[a-z]{2,}", pattern))
    return at_least(20, syntax, f"words of {VIM}"), at_least(5, errors, f"emelaReserved of {VIM}"), contextual - syntax


def vscode_words(tree):
    words, errors = set(), set()

    def visit(node):
        if isinstance(node, list):
            for item in node:
                visit(item)
        elif isinstance(node, dict):
            for key in ("match", "begin"):
                pattern = node.get(key)
                if isinstance(pattern, str):
                    found = {
                        word
                        for group in re.findall(r"\\b\(?([A-Za-z]+(?:\|[A-Za-z]+)*)\)?(?=\\[bs])", pattern)
                        for word in group.split("|")
                    }
                    # The names of types and constructors are not keywords.
                    found = {w for w in found if w[0].islower() or w == "Self"}
                    (errors if "illegal.reserved" in node.get("name", "") else words).update(found)
            for value in node.values():
                visit(value)

    visit(json.loads(tree.read(VSCODE)))
    return at_least(20, words, f"words of {VSCODE}"), at_least(5, errors, f"reserved words of {VSCODE}"), None


# The comparisons. Each returns what it compared, for the report, and the differences.


def quoted(words):
    return " ".join(f"`{word}`" for word in sorted(words))


def feature_note(feature, features):
    if feature is None:
        return ""
    stage = features.get(feature)
    return f" (experimental `{feature}`{'' if stage else ', which the implementation does not have'})"


def compare_codes(tree):
    spec, features = spec_codes(tree), implemented_features(tree)
    constants, variants = code_names(tree)
    used = set()
    for path, text in tree.rust():
        if path != tree.root / CODES:
            used |= {constants[name] for name in re.findall(r"\b[A-Z][A-Z_]+\b", text) if name in constants}
        if path != tree.root / SYNTAX_CODES:
            used |= {variants[name] for name in re.findall(r"\bDiagnosticCode::(\w+)", text) if name in variants}
    implemented = set(constants.values()) | set(variants.values())

    differences = []
    for code in sorted(set(spec) | implemented, key=lambda c: (c[1:], c)):
        if code not in spec:
            differences.append(f"{code}: not in [diag.list], and the implementation has it")
            continue
        meaning = spec[code]
        retired = meaning.startswith("Retired")
        if retired and code in implemented:
            differences.append(f"{code}: Retired in [diag.list], and the implementation has it")
        elif not retired and code not in implemented:
            feature = re.match(r"Experimental \(`([a-z-]+)`\)", meaning)
            note = feature_note(feature and feature.group(1), features)
            differences.append(f"{code}: in [diag.list], and the implementation does not have it{note}")
        elif not retired and code not in used:
            differences.append(f"{code}: in [diag.list], and the implementation defines it without using it")
    retired = sum(meaning.startswith("Retired") for meaning in spec.values())
    return f"{len(spec)} codes of [diag.list] ({retired} retired), {len(implemented)} of the implementation", differences


def compare_words(tree):
    spec, features = spec_words(tree), implemented_features(tree)
    (always, with_feature), parser = lexer_words(tree), parser_words(tree)
    differences = []

    def differ(place, message, words):
        if words:
            differences.append(f"{place}: {message}: {quoted(words)}")

    plain = set(always)
    without_syntax = {word for word, kind in always.items() if kind == "RESERVED_KW"}
    differ("lexer", "in [kw.reserved], and an ordinary name", spec["reserved"] - plain)
    differ("lexer", "in [kw.reserved], and has the token of the words without syntax", spec["reserved"] & without_syntax)
    differ("lexer", "in [kw.future], and an ordinary name", spec["future"] - plain)
    differ("lexer", "a reserved word, and neither in [kw.reserved] nor in [kw.future]", plain - spec["reserved"] - spec["future"])
    for word in sorted(set(spec["features"]) | set(with_feature)):
        wanted, found = spec["features"].get(word), with_feature.get(word)
        if wanted != found:
            differ(
                "lexer",
                f"reserved with the feature {wanted or 'none'} in [kw.reserved], and with {found or 'none'} in the lexer"
                + feature_note(wanted, features),
                {word},
            )

    contextual = set(spec["contextual"])
    known = contextual | spec["reserved"] | spec["future"] | set(spec["features"]) | ONLY_IN_ERRORS
    for word in sorted(contextual - parser):
        differ("parser", "in [kw.contextual], and not known" + feature_note(spec["contextual"][word], features), {word})
    differ("parser", "contextual, and not in [kw.contextual]", parser - known)

    # The editors do not know which features a module enables, so a word of a feature has to be known
    # with its syntax, whatever it is without the feature.
    syntax = spec["reserved"] - spec["unused"]
    errors = spec["unused"] | (spec["future"] - set(spec["features"]))
    by_feature = {**{w: f for w, f in spec["contextual"].items() if f}, **spec["features"]}
    allowed = syntax | contextual | set(spec["features"])
    sources = {
        "tree-sitter grammar": tree_sitter_words(tree),
        "tree-sitter highlights": (highlighted_words(tree), None, None),
        "Vim syntax": vim_words(tree),
        "VS Code syntax": vscode_words(tree),
    }
    for place, (with_syntax, as_errors, others) in sources.items():
        found = with_syntax | (others or set())
        differ(place, "in [kw.reserved], and missing", syntax - found)
        differ(place, "in [kw.contextual], and missing", {w for w, f in spec["contextual"].items() if not f} - found)
        for word in sorted(set(by_feature) - found):
            differ(place, "missing" + feature_note(by_feature[word], features), {word})
        differ(place, "a keyword, and not in [kw]", found - allowed - errors - ONLY_IN_ERRORS)
        differ(place, "a keyword with syntax, and has none in [kw]", found & errors)
        if as_errors is not None:
            differ(place, "reserved without syntax in [kw], and not marked", errors - as_errors)
            differ(place, "marked as reserved without syntax, and not so in [kw]", as_errors - errors - set(spec["features"]))
    count = len(spec["reserved"]), len(spec["future"]), len(contextual), len(spec["features"])
    return "%d words of [kw.reserved], %d of [kw.future], %d of [kw.contextual], %d of a feature" % count, differences


def compare_features(tree):
    spec, features = spec_features(tree), implemented_features(tree)
    differences = [f"`{name}`: experimental in [intro.experimental], and not in FEATURES" for name in sorted(spec - set(features))]
    for name, stage in sorted(features.items()):
        if (stage == "Experimental") != (name in spec) and (name in spec or stage == "Experimental"):
            listed = "in" if name in spec else "not in"
            differences.append(f"`{name}`: {listed} the table of [intro.experimental], and {stage} in FEATURES")
    return f"{len(spec)} features of [intro.experimental], {len(features)} of FEATURES", differences


def compare_fixes(tree):
    spec, spec_automatic = spec_fixes(tree)
    fixes, automatic = implemented_fixes(tree, *code_names(tree))
    differences = []
    for code in sorted(spec_automatic - spec):
        differences.append(f"{code}: automatic in [lsp.code-action], which does not describe its fix")
    for code in sorted(spec | fixes, key=lambda c: (c[1:], c)):
        if code not in fixes:
            differences.append(f"{code}: has a quick fix in [lsp.code-action], and none in the implementation")
        elif code not in spec:
            differences.append(f"{code}: has a quick fix in the implementation, and none in [lsp.code-action]")
        elif (code in spec_automatic) != (code in automatic):
            manual = "manual", "automatic"
            differences.append(
                f"{code}: {manual[code in spec_automatic]} in [lsp.code-action], and {manual[code in automatic]} in the implementation"
            )
    return f"{len(spec)} codes with a quick fix in [lsp.code-action], {len(fixes)} in the implementation", differences


COMPARISONS = {
    "Diagnostic codes": compare_codes,
    "Reserved words": compare_words,
    "Experimental features": compare_features,
    "Quick fixes": compare_fixes,
}


def compare(root):
    """Prints the differences and returns the exit code."""
    tree, status = Tree(root), 0
    for title, comparison in COMPARISONS.items():
        print(f"## {title}")
        try:
            compared, differences = comparison(tree)
        except (Unreadable, KeyError, ValueError) as error:
            # The last two come from a source in a form that the patterns here do not expect.
            print(f"error: {error if isinstance(error, Unreadable) else repr(error)}\n")
            status = 2
            continue
        print(f"{compared}; {len(differences)} differences")
        for difference in differences:
            print(f"- {difference}")
        print()
        if differences:
            status = max(status, 1)
    return status


def changed_sections(root, commit):
    def git(*arguments):
        return subprocess.run(["git", "-C", str(root), *arguments], check=True, capture_output=True, encoding="utf-8").stdout

    if commit is None:
        last = git("log", "-1", "--format=%H", "--", "spec").strip()
        commit = f"{last}^"
    commit = git("rev-parse", "--verify", f"{commit}^{{commit}}").strip()
    before = {}
    for path in git("ls-tree", "-r", "-z", "--name-only", "--full-tree", commit, "spec").split("\0"):
        if path.endswith(".md"):
            before.update(split_sections(git("show", f"{commit}:{path}")))
    after = Tree(root).sections
    print(f"since {git('log', '-1', '--format=%h %s', commit).strip()}")
    for name in [*after, *(name for name in before if name not in after)]:
        if name not in before:
            print(f"added    {name}")
        elif name not in after:
            print(f"removed  {name}")
        elif before[name] != after[name]:
            print(f"changed  {name}")
    return 0


def main(arguments):
    root = Path(__file__).resolve().parents[4]
    if arguments[:1] == ["--root"] and len(arguments) > 1:
        root, arguments = Path(arguments[1]).resolve(), arguments[2:]
    if not arguments:
        return compare(root)
    if arguments[0] == "sections" and len(arguments) <= 2:
        try:
            return changed_sections(root, *(arguments[1:] or [None]))
        except subprocess.CalledProcessError as error:
            print(f"error: {error.stderr.strip()}", file=sys.stderr)
            return 2
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
