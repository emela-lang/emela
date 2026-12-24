# bloody: the Blood port of Emela

This directory ports the Rust implementation in `../crates/` to [Blood](https://github.com/anomalyco/blood)
v0.0.21, tests included. It lives on the branch `experimental/bloody-emela`.

## Source of truth

- The Rust code at commit `cc709495` (main, 0.29.2) is the reference. Read `../crates/`, never change it,
  and never change `../spec/` (it is a mirror; see `../AGENTS.md`).
- The oracle binary built from that commit is `~/.cache/bloody-emela/emela-oracle-cc709495`. When the
  Blood port and the oracle disagree on any observable output, the oracle is right.
- Observable output must match byte for byte: diagnostics, `emela fmt`, generated JS/C/Wasm, run
  results, and every dump that a Rust test snapshots. Internal structure may differ where Blood needs
  it (arenas and indices instead of `Rc`, loops instead of deep recursion, and so on).

## Blood

- Toolchain: `~/.blood/bin/blood` (`export PATH="$HOME/.blood/bin:$PATH"`), pinned to `0.0.21` in
  `workspace.blood`.
- Read `~/ghq/github.com/anomalyco/blood/skills/blood/SKILL.md` and its `references/` before writing Blood.
  `blood guide <topic>`, `blood map --sig 'std.text.*'` and `blood show --docs SYM` answer most questions.
  The checkout `~/ghq/github.com/anomalyco/blood` has the tag `v0.0.21`; read `std/` and `pkg/` there for idioms
  (`git -C ~/ghq/github.com/anomalyco/blood show v0.0.21:<path>`).
- Things that bite when porting Rust: closures are second-class (no closure in a local or a field; pass
  a literal at the call or use an enum/trait); no guaranteed tail calls; `$` in a string literal is
  interpolation (write `$$` for a literal `$`; `\$` is an error); `let` is mutable; parameters borrow unless `mut`/`move`; `v[i]` traps,
  `get_view`/`get_cloned` do not.
- Work from this directory: `blood load .` once per checkout, then `blood test <path or -k name>` while
  working, and `blood check <path> && blood lint <path>` before committing. A bare `blood lint` also lints the fetched
  Blood packages; lint `pkg emela` or your own paths. `package.lock` is shared by the whole workspace: if
  you add a dependency, commit the regenerated lock; merge conflicts in it are resolved by re-running
  `blood pkg lock`. Tests run with this directory
  as the working directory, so test data is reached as `../crates/...`.

## Layout

- `pkg/<name>/`: general-purpose packages that are not about Emela (snapshot testing, CST, union-find,
  LSP, Wasm, ...). `pkg/` will be split out with its history into `Allianaab2m/kekkijyutsu`, a repository
  of Blood packages with one folder per package (used as `blood pkg add github:Allianaab2m/kekkijyutsu@TAG
  --path <name>`). So a package here may depend on other `pkg/` packages but never on anything under
  `emela/`, and must make sense on its own (README, docs, its own tests).
  Each package is MIT OR Apache-2.0 and carries `LICENSE-MIT`, `LICENSE-APACHE` and a `NOTICE.md`
  that names what it ports (crate, version, repository, license) with the upstream license text,
  and its README ends with a `## License` section; copy the shape from an existing package. A
  package is fetched as its folder alone, so these files cannot live only at the repository root.
  Its tests must pass both here and in kekkijyutsu, where the package sits at the workspace root: read
  fixtures with `std.sys.Fs.read_text(binsta.locate("<package>/testdata/<file>"))` (with
  `test_deps: [Dep { name: "binsta", caps: [.Fs] }]`), never with a path that starts with `pkg/` or `../`.
- `emela/<crate>/`: one package per Rust crate. `crates/emela-types` becomes `emela/types` with
  `name: "emela.types"` and namespaces under `emela.types`. Keep the Rust module tree: `src/lower/expr.rs`
  becomes `emela/core/lower/expr.blood` (drop `src/`). Name things after their Rust counterparts in
  `snake_case`/`PascalCase` so a reader can go back and forth.
- Rust-only build glue (`build.rs`, proc macros, `wasm-bindgen`) has no counterpart; reproduce what it
  produces (for example, embed the `.emel` standard library files that `include_str!` pulls in).

## Tests

- Every Rust `#[test]` becomes a Blood `test` whose title is the Rust test function's name. Integration
  tests in `crates/X/tests/foo.rs` go to `emela/X/tests/foo_tests.blood`; a `#[cfg(test)] mod tests` in
  `src/a/b.rs` goes to `emela/X/a/b_tests.blood`. Port the Rust test helpers too.
- Snapshots: read the Rust crate's `.snap` file in place with `binsta.check("../crates/X/tests/snapshots/NAME.snap", actual)`,
  and inline `assert_snapshot!(x, @"...")` with `binsta.check_inline(actual, "...")`. Never copy, edit
  or regenerate a `.snap` file, and never weaken an assertion to make it pass.
- Data-driven tests (libtest-mimic, `test_data/` directories) become one Blood test per Rust harness that
  walks the same files and reports every failing case before failing.
- A test that cannot pass yet keeps its body and gets `@skip("pending: <reason>")`. A skipped test is
  unfinished work, not a result; list the reasons in your report.
- A difference against the oracle that the Rust tests do not cover still counts as a bug.

## Blood features that Rust lacks

The port ends (at the end of M1) with a refactoring pass that uses what Blood has and Rust does not, to
make the code easier to follow, with the same observable output and the same tests. Examples:

- refined types (`type Offset = u64 where ...`, `T.check(n)`) for indices, spans, arities and other values
  whose invariant Rust keeps only in comments or `debug_assert!`;
- `requires` / `ensures` contracts on functions whose callers must keep a rule (an IR pass's input shape,
  a range inside the text);
- services (`needs` / `provide`) for what Rust threads through as `&mut` contexts or trait objects:
  diagnostics sinks, file access (`std.sys.MemFs` in tests instead of temp dirs), fetching, clocks;
- `fails { ... }` rows instead of `Result` plumbing, `linear` types for things that must be finished or
  closed (a tree builder's open nodes), `@derive(std.Json)` and the derived CLI instead of hand-written
  (de)serialization and argument parsing, property tests and `verify` for laws the Rust tests state by example.

While porting, use one of these when it falls out naturally and changes no behaviour. When it would
mean restructuring, do not detour: add the place, the feature and what it would make clearer to
`refactor/<area>.md` (one file per package or crate), and keep porting.

## Recording

- Blood friction (a missing std function, a compiler bug, a rule that forced a workaround) goes into
  `friction/<area>.md` (one file per package or crate, so parallel work does not conflict) with a
  minimal example and the workaround. Do not open issues on anomalyco/blood.
- Decisions inside the port are rustdoc-style `///` comments in English where they are made.

## Commits

- Commit small, working steps often; the history of the port is part of the deliverable.
- Messages follow the repository: `feat(bloody/<crate>): <Japanese summary>`, `test(bloody/...)`,
  `fix(bloody/...)`, `chore(bloody): ...`. Never write a bare `@name` in a message.
- Stage only paths under `bloody/`. The main checkout has unrelated untracked files; never `git add -A`.
- Do not push, open pull requests or create repositories.
