---
title: Reading the bundled core and std from a directory for development
authors: [Alliana]
status: accepted
issue:
touches: [cmd.lib-dir, cmd.doctor, lib.layers, lsp.bundled-source]
requires: []
related: []
pr: 991
decided: 2026-12-08
---

# Reading the bundled core and std from a directory for development

## Summary

A new environment variable `EMELA_LIB_DIR` names a directory that holds the sources of the bundled core and std. When it is set, every command reads core, std and their host files from that directory instead of the copies built into the compiler. It is meant for developing core and std: a change to a `.emel` file takes effect without building the compiler again.

## Motivation

The sources of core and std are built into the compiler (`[lib.layers]`). A change to them takes effect only after the compiler is built again.

- Locally, every edit of a `.emel` file under `lib/` needs a build of the compiler before `emela test` in `tests/laws` sees it.
- In CI, a pull request that changes only `lib/**/*.emel` and `tests/laws/` builds the compiler and its tests (about 2.5 minutes) and runs the whole Rust test suite (about 2 more minutes), although the check it needs is the laws and the examples (about 30 seconds). With `EMELA_LIB_DIR`, CI can run the laws with a compiler already built from the base commit and the directory of the pull request, and leave the Rust tests to the merge queue.

The current specification gives no way to make a compiler use other sources of core and std.

## Proposal

### Meaning

New section `[cmd.lib-dir]` in Appendix B, and a sentence in `[lib.layers]` that points to it:

- When the environment variable `EMELA_LIB_DIR` is set and not empty, its value is a directory, and the sources of the bundled core and std, together with their host files (`.mjs`, `.c`), are read from it instead of the copies built into the compiler. A relative path is resolved against the current directory.
- The directory has the same layout as the bundled sources: `core/list.emel`, `std/console.emel`, `std/console.mjs`.
- The set of bundled modules does not change: the compiler reads, for each module it bundles, the file at that module's path. Other files in the directory are not read. Adding a module to core or std still needs a change to the compiler.
- Sources read from the directory are the bundled core and std in every respect: `@intrinsic` and `@internal` are allowed in them (3.5), and the version is still the one that `emela --version` prints.
- A file that is missing is E9001, and one that cannot be read is E9002. The command does not fall back to the built-in copies.
- The variable is for developing core and std. Its behavior MAY change in any release without deprecation.

### Tools

- `emela doctor` (`[cmd.doctor]`): when `EMELA_LIB_DIR` is set, the first line is followed by a line `EMELA_LIB_DIR=<value>`. With `--format json`, the new key `lib_dir` holds the value, or `null`.
- The language server (`[lsp.bundled-source]`): when `EMELA_LIB_DIR` is set, the server reads core and std from the directory when it starts. Locations in core and std are the files in the directory, and `~/.emela/bundled/` is neither read nor written. A document opened at the path of a bundled module in the directory is that module, with the same rules as a copy: the server does not check it as a single file, publishes no diagnostics for it, and ignores `didChange` for it. Changes to the files take effect when the server starts again.
- No command warns that the variable is set. `emela doctor` shows it.

## Diagnostics

- [ ] No new code: E9001 and E9002 cover a missing or unreadable file in the directory

## Compatibility

Additive. Without the variable nothing changes.

## Implementation

- `emela-driver` already reads core through `Frontend::core_sources`; a frontend that reads the directory replaces the default when the variable is set. Host files (`emela_core::bundled_files`) go through the same switch.
- CI: a push to `main` keeps the Linux `emela` binary as an artifact. `scripts/ci/changes.sh` reports whether only `lib/**/*.emel`, `tests/laws/`, proposals and documentation changed; then a pull request skips the build, the Rust tests and the playground, and runs the laws and the examples with the binary of the base commit and `EMELA_LIB_DIR=crates/emela-core/lib`. If that binary is not there, it falls back to the full build. The merge queue runs everything, so snapshots and LSP tests that a change of core or std breaks are caught there.

## Alternatives

- A warning (a new W9xxx) from every command while the variable is set, so that it is not left set by mistake. It would appear in every run of the laws in CI; `emela doctor` showing the value is enough.

- Read core and std from the directory only in debug builds, at the path of the source tree. No variable to specify, but the path of the checkout is built into the binary, so CI cannot use a binary built elsewhere.
- Distribute core and std as files beside the compiler (`~/.emela/std/<version>/`). Changes how the compiler is installed and needs checks that the files match the compiler. Not needed to solve the problem here.
- Distribute std as a Pome with its own version. Contradicts `[lib.layers]`: the platform and effect layers are tied to the compiler.

## Prior art

- Zig reads its standard library from a directory found relative to the executable, and `--zig-lib-dir` overrides it.
- Go reads the standard library from `GOROOT`, which can be set by the environment variable of that name.

## Open questions

## Decision

The sources of core and std are built into the compiler, so a change to a `.emel` file under `lib/` took effect only after the compiler was built again, both locally and in CI, where a pull request that changes only core, std and the laws built and tested the whole compiler although it needs only the laws and the examples. `EMELA_LIB_DIR` names a directory from which every command reads the bundled core and std and their host files, so a compiler already built from the base commit can check the sources of a pull request. The set of bundled modules stays fixed by the compiler, the sources keep every right of the bundled ones, and a missing or unreadable file is E9001 or E9002 without falling back to the built-in copies, so a run never silently checks sources other than those of the directory. No command warns while the variable is set, because the warning would appear in every run of the laws in CI and `emela doctor` already reports the value. Reading the source tree in debug builds was rejected because it builds the path of the checkout into the binary, so CI cannot use a binary built elsewhere. Installing core and std as files beside the compiler, or releasing std as a Pome, changes how the compiler is distributed and contradicts `[lib.layers]`, and neither is needed for this problem. The variable is for developing core and std, and its behavior may change in any release without deprecation.
