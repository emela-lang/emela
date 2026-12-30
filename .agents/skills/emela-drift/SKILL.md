---
name: emela-drift
description: Find where the Emela implementation on main differs from the specification (spec/), and report it without fixing it. Compares the lists both keep with a script (diagnostic codes, reserved words and the grammars of the editors, experimental features, quick fixes), then reads the rules of the given sections and checks each with a small program run by a compiler built from main. Use when asked whether the implementation follows the specification, or after a copy of emela-lang/spec arrived. Triggers include "spec drift", "仕様と実装の食い違い", "spec と実装を比べて", "実装は仕様どおりか", a section name with a request to check it such as "[effect.with] を確かめて", and "emela-drift".
license: Apache-2.0
compatibility: Requires Python 3.9 or later, ripgrep (rg), git, cargo, the emela CLI, Node.js and the GitHub CLI (gh); a C compiler and wasmtime to check a rule about those targets. Run from the root of the emela repository (github.com/emela-lang/emela).
metadata:
  repository: github.com/emela-lang/emela
  version: "1"
---

# emela-drift: compare the implementation with the specification

The result is a report. Do not fix a difference, in the code or in `spec/`, and do not open an issue or a pull request for it: the person who asked decides what to do with each.

`spec/` is a copy of that of emela-lang/spec and can be ahead of the implementation. A difference is therefore not a defect yet: step 4 separates what is known to be unimplemented from the rest.

## 0. Choose the sections

- Arguments that are section names (`effect.with`, `[kw.future]`) are the sections to read.
- Without arguments, they are the sections that the last copy of `spec/` changed:

  ```sh
  .agents/skills/emela-drift/scripts/drift.py sections            # since the commit before the last copy
  .agents/skills/emela-drift/scripts/drift.py sections <commit>   # since another commit
  ```

  Read what changed in them (`git diff <commit> -- spec`) and check the rules that changed, not the whole section.
- Read all of `spec/` only when asked to.

Look at the checkout first: `git fetch origin && git status -sb`. The comparison is with main. If the checkout is not at `origin/main`, or has changes in `crates/`, `editors/` or `spec/`, say so and use a worktree of `origin/main`. If the fetch fails, say which commit you compared.

## 1. Compare the lists

```sh
.agents/skills/emela-drift/scripts/drift.py
```

It needs no build and ends in seconds. It compares:

| List | Specification | Implementation |
|---|---|---|
| Diagnostic codes | `[diag.list]` | `crates/emela-driver/src/diagnostic/code.rs`, `DiagnosticCode` in `emela-syntax` |
| Reserved words and contextual keywords | `[kw.reserved]`, `[kw.future]`, `[kw.contextual]` | the lexer and the parser, the tree-sitter grammar and its highlights, the syntax files of Vim and VS Code |
| Experimental features | `[intro.experimental]` | `FEATURES` in `crates/emela-driver/src/project/experimental.rs` |
| Quick fixes, automatic and manual | `[lsp.code-action]` | `crates/emela-driver/src/ide/actions/quickfix.rs` |

- The exit code is 0 when they agree, 1 when they differ, and 2 when a list cannot be read. After an `error:`, that list was not compared: say so, and do not report it as agreeing. The script then has to follow the new form of the source, with `scripts/test_drift.py` next to it, in a pull request of its own.
- It compares names, not behavior. Look at the text and the code behind each difference before it goes into the report: a rule can say from which version it holds (`E5002`, "from the minor version after ..."), and the script does not read that.
- For a contextual keyword it looks only for the word, not for each position in `[kw.contextual]`.
- The syntax file of Sublime Text and the copy of the queries for Zed are not compared.

## 2. Build the compiler to check with

```sh
cargo build -p emela-cli --locked
emela="$PWD/target/debug/emela"
"$emela" --version      # ends with the commit it was built from
git rev-parse HEAD
```

- Always run `"$emela"`, never `emela`: the one on `PATH` is a release or an older build. If the commits differ, build again.
- The report names the binary: its path and the output of `--version`.

## 3. Read the rules and check them

1. Read the section, and the sections that it needs to be understood:

   ```sh
   scripts/spec show effect.with
   ```

2. Make a list of the rules: one line per normative sentence, which is a MUST or a MUST NOT, "is a compile error", a warning, an order of evaluation, a value or a type. Leave out informative sections, `[open.list]`, and what the text gives only as a reason. Keep an "Experimental (`name`)" rule apart: without the feature in `FEATURES`, it is unimplemented and is not checked.
3. Decide what each program must do before running it, from the text alone. Do not read the implementation or its tests first, or they become the expectation.
4. Write one small program for each rule in a temporary directory outside the repository, each with an empty `Pome.toml` and `src/main.emel`:
   - For a compile error, the smallest program that MUST be rejected, and its neighbour that MUST be accepted, so that the program is rejected for the rule and for nothing else.
   - For an order or a value, a program that prints it.
   - For a form with more than one way to write it (`x = E` and `x = L`; an item of a with, on the right of `by`, and in a layer), one for each way that the rule names.
5. Run each and compare the code, the place, the help that `[diag.list]` gives, the output and the exit code:

   ```sh
   "$emela" check <dir>
   "$emela" run <dir>
   "$emela" fmt --check <dir>/src/main.emel
   ```

   - A rule about a result holds on every target (`[target]`): run it on each one (`--target`) whose tools are there, and say which were left out. `emela test` takes `--target`; look at `"$emela" run --help` for the rest.
   - A rule about the formatter or the language server is checked with `fmt`, `lint --fix`, or a test in `crates/emela-lsp/tests/server/` that you read and do not change.
6. When the result is not the expected one, suspect the program first:
   - Read the diagnostic in full. An error for another reason says nothing about the rule: change the program and run it again.
   - Look for a rule of another section in the way. `main` may fail and has the host effects, so check a rule about E or R in another function that writes its return type and its `uses`. The type of an integer literal is open until the inference of the definition ends (`[lex.literal]`), so use a value whose type is known where a rule depends on that.
   - Reduce it to the smallest program that still shows the difference, and read the sentence and the sections it refers to once more, with their exceptions.
   - Only then look at the code (`scripts/spec refs <name>`), to learn whether it is a decision or an oversight.

For several long sections, sections can be given to subagents, each with the path of the binary, the sections and this step. Run their programs again yourself before reporting a difference.

## 4. Look for what is known

For each difference, look for the work that covers it:

```sh
gh issue list --state all --search "<feature, code or section name>"
gh pr list --state open --search "<feature, code or section name>"
gh issue list --label implementation --state open
gh pr list --label spec-mirror                       # a copy that is not merged yet
gh pr list --repo emela-lang/spec --state open --search "<section name>"
```

Read the issue: it covers the difference only when it says so. Its title is not enough. A closed issue does not make a difference known; name it beside the difference.

## 5. Report

Answer in the language of the person who asked. Begin with the commit, the binary (path and `--version`), the sections, and the number of rules checked. Then these four, apart, and "none" for an empty one:

1. Differences. For each: the section name, the sentence, the smallest program, what the specification expects, and what happened (the diagnostic or the output as printed). For a difference of the lists, the two places instead of the program.
2. Known to be unimplemented: the difference in one line and the number of the issue or pull request. Work that has an open pull request, or that the person says is under way, is "in progress".
3. Where the specification is ambiguous: the sentence, the readings, and what the implementation does. Two readings are not a difference.
4. Rules that were not checked, and why (no tool for the target, no way to observe it, the feature is not implemented, no time).

- A difference is something you ran and saw. Do not write a guess from reading the code as a difference: check it, or put it under 4.
- Do not report that a section agrees when you checked a part of its rules. Say which part.
- Stop at the report.
