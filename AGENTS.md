# AGENTS.md

The entry point for coding agents (Claude Code, Codex, Copilot, Cursor and others) and people working on the specification of Emela in this repository.

## The specification

- The specification of the language, the standard library, the targets and the tools is in `spec/`. Its layout and rules are in `spec/README.md`; its terms and requirement keywords (RFC 2119) are in `spec/glossary.md`.
- Every section has a stable name (`[effect.handler]`) besides its number. Refer to sections by name.
- Look things up with `scripts/spec` (`index`, `show <name>`, `refs <name>`, `check`).
- Decisions inside the implementation are documented as rustdoc or comments in English in the code that makes them. Observable behavior belongs in `spec/`, not only in the code.
- The optimisation architecture (its layers, terms and invariants) is in [`docs/optimization.md`](docs/optimization.md).

## Changing the specification

- The specification is kept in [emela-lang/spec](https://github.com/emela-lang/spec). `spec/` and `tools/spec` here are copies that emela-bot updates in a pull request with the label `spec-mirror`; a pull request of this repository that changes them fails CI.
- A change that alters meaning goes through a proposal there: a pull request adds the proposal together with its changes to `spec/`, and two members of the Core team, or the language's author alone, adopt it by approving the pull request. A change that does not alter meaning (typos, wording, an inconsistency whose answer is fixed) is a pull request there without a proposal. The process is in the README of emela-lang/spec.
- When an implementation finds that `spec/` is wrong or incomplete, fix it in emela-lang/spec, not in the implementation's pull request. An agent approves no proposal, and opens or merges a pull request only when asked.

## Writing

- The specification and code comments are in English. Discussions (pull request descriptions and review comments) may be in Japanese.
- Do not explain behavior by analogy with other languages or implementations ("the same as X", "like X"). Name the concept and state the rule.
- Code examples in the specification match the output of `emela fmt`.

## Skills

Skills are in `.agents/skills/` in the [Agent Skills](https://agentskills.io/specification) format. The directories of the same names in `.claude/skills/` are links to them.

| Skill | When to use it |
|---|---|
| `emela-spec` | To check what the specification says, before designing, implementing or proposing |
| `emela-implement` | To implement an adopted proposal in the compiler and tools, tests first, and open its pull request |
| `emela-drift` | To find where the implementation differs from the specification, and report it |

For an agent that does not read `.agents/skills/`, link its skills directory to `.agents/skills/<name>`. The skill for writing a proposal (`emela-proposal`) is in emela-lang/spec.
