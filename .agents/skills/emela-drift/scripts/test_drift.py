#!/usr/bin/env python3
"""Tests drift.py: changes one of the two sides in a copy of the repository, and looks for the
difference. Run it after a change of drift.py."""

import contextlib
import io
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
import drift  # noqa: E402

ROOT = Path(__file__).resolve().parents[4]
KEYWORDS = "spec/language/03-keywords.md"


class DriftTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        directory = tempfile.TemporaryDirectory()
        cls.addClassCleanup(directory.cleanup)
        cls.root = Path(directory.name)
        sources = [
            *(ROOT / "spec").rglob("*.md"),
            *(ROOT / "crates").glob("*/src/**/*.rs"),
            *(ROOT / path for path in (drift.TREE_SITTER, drift.HIGHLIGHTS, drift.VIM, drift.VSCODE)),
        ]
        for source in sources:
            target = cls.root / source.relative_to(ROOT)
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, target)
        cls.before = {title: set(cls.differences(title)) for title in drift.COMPARISONS}

    @classmethod
    def differences(cls, title):
        return drift.COMPARISONS[title](drift.Tree(cls.root))[1]

    def edit(self, path, old, new):
        file = self.root / path
        text = file.read_text(encoding="utf-8")
        self.assertIn(old, text, f"{path} changed: write this test with another text")
        self.addCleanup(file.write_text, text, encoding="utf-8")
        file.write_text(text.replace(old, new, 1), encoding="utf-8")

    def assert_new(self, title, *expected):
        new = set(self.differences(title)) - self.before[title]
        self.assertEqual(len(new), len(expected), new)
        for part in expected:
            self.assertTrue(any(part in difference for difference in new), f"{part} is not in {new}")

    def test_a_code_only_in_the_specification(self):
        self.edit(drift.CODES, 'pub const TYPE_MISMATCH: &str = "E3001";', "")
        self.assert_new("Diagnostic codes", "E3001: in [diag.list], and the implementation does not have it")

    def test_a_code_only_in_the_implementation(self):
        self.edit("spec/diagnostics.md", "\n| E1001 |", "\n| E1999 |")
        self.assert_new("Diagnostic codes", "E1001: not in [diag.list]", "E1999: in [diag.list]")

    def test_a_retired_code_in_the_implementation(self):
        self.edit("spec/diagnostics.md", "| E1001 | E0101 | A string", "| E1001 | E0101 | Retired (was: a string")
        self.assert_new("Diagnostic codes", "E1001: Retired")

    def test_a_code_that_is_not_used(self):
        self.edit(drift.CODES, "// E90xx", 'pub const NEVER_USED: &str = "E9099";\n// E90xx')
        self.edit("spec/diagnostics.md", "\n| E9001 |", "\n| E9099 | | New | |\n| E9001 |")
        self.assert_new("Diagnostic codes", "E9099: in [diag.list], and the implementation defines it without using it")

    def test_a_reserved_word_only_in_the_specification(self):
        self.edit(KEYWORDS, "`fn` `type`", "`fn` `newword` `type`")
        places = "lexer", "tree-sitter grammar", "tree-sitter highlights", "Vim syntax", "VS Code syntax"
        self.assert_new("Reserved words", *(f"{place}: in [kw.reserved]" for place in places))

    def test_a_reserved_word_only_in_the_lexer(self):
        self.edit(drift.LEXER, '"var" |', '"newword" | "var" |')
        self.assert_new("Reserved words", "lexer: a reserved word, and neither")

    def test_a_word_reserved_without_its_feature(self):
        # The lexer reserves `ensure` with the feature only, which the unconditional arm adds to.
        self.edit(drift.LEXER, '"ensure" if features.ensure =>', '"ensure" =>')
        self.assert_new("Reserved words", "reserved with the feature ensure in [kw.reserved], and with none", "in [kw.future], and an ordinary")

    def test_a_word_missing_in_an_editor(self):
        self.edit(drift.VIM, "fail escape", "fail")
        self.edit(drift.VSCODE, "|typeof)", ")")
        self.edit(drift.HIGHLIGHTS, '"derive"', "")
        self.edit(drift.TREE_SITTER, "'opaque', ", "")
        self.assert_new(
            "Reserved words",
            "Vim syntax: in [kw.reserved], and missing: `escape`",
            "VS Code syntax: reserved without syntax in [kw], and not marked: `typeof`",
            "tree-sitter highlights: in [kw.contextual], and missing: `derive`",
        )

    def test_a_feature_and_its_stage(self):
        self.edit("spec/language/01-principles.md", "\n| `markup` |", "\n| `new-feature` |")
        self.assert_new("Experimental features", "`new-feature`", "`markup`: not in the table")

    def test_quick_fixes(self):
        self.edit("spec/tooling/lsp.md", "The quick fixes of W3003, E1402,", "The quick fixes of W3003, E3102,")
        self.edit(drift.FIXES, "Some(code::UNUSED_DERIVE)", "Some(code::NOT_AN_ERROR)")
        self.assert_new("Quick fixes", "E1402: manual", "E3102: automatic", "E3202: has", "W3301: has")

    def test_a_list_that_cannot_be_read_is_an_error(self):
        for title, path, old, new in (
            ("Diagnostic codes", "spec/diagnostics.md", "`[diag.list]`\n", "\n"),
            ("Diagnostic codes", "spec/diagnostics.md", "\n| E1001 |", "\n| **E1001** |"),
            ("Diagnostic codes", drift.SYNTAX_CODES, "fn as_str(self)", "fn code(self)"),
            ("Reserved words", KEYWORDS, "`var` `return`", "The words `var`, `return`"),
            ("Reserved words", drift.LEXER, "fn keyword(", "fn reserved("),
            ("Experimental features", drift.FEATURES, "pub const FEATURES", "pub static ALL"),
            ("Quick fixes", "spec/tooling/lsp.md", "The fixes are as follows.", "The fixes:"),
        ):
            with self.subTest(path=path, old=old):
                self.edit(path, old, new)
                with self.assertRaises(drift.Unreadable):
                    self.differences(title)
                self.doCleanups()

    def test_the_exit_code_of_an_error(self):
        self.edit(drift.LEXER, "fn keyword(", "fn reserved(")
        with contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(drift.compare(self.root), 2)
        self.assertIn("error: fn keyword: not found", output.getvalue())


if __name__ == "__main__":
    unittest.main()
