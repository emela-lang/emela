---
title: Go to the definitions in the bundled core and std
authors: [Satoru314]
status: implemented
issue:
touches: [lsp.navigation, lsp.bundled-source]
requires: []
related: []
pr: 893
decided: 2026-11-29
---

# Go to the definitions in the bundled core and std

## Summary

`textDocument/definition` and `textDocument/typeDefinition` return locations in the bundled core and std. The server writes their sources, read-only, under `~/.emela/bundled/<version>/`, points into those files, and answers requests in an opened copy from the bundled modules.

## Motivation

- The bundled core and std are embedded in the binary and have no files (`[lib.layers]`). So `[lsp.navigation]` returns `null` for a jump to their definitions.
- A reader of a program reads the declarations it uses. From `SystemConsole` in `with SystemConsole`, a jump to `handler SystemConsole: Console` and from there to `effect Console` shows which operations Console has and their signatures. This is the most direct way to learn what an effect can do.
- Without it, a reader looks for `crates/emela-core/lib/std/console.emel` in the repository or for `[api.std.console]` in the specification. A user without a checkout of the repository can only search the specification, and nothing guarantees that either matches the version of the compiler at hand.
- Hover shows the `##` comment (`[lsp.doc]`), but not the declaration itself or the declarations around it (the effect a handler implements, the other operations of the effect).
- A jump reaches the definitions in one's own code and in the Pomes it depends on, but not those of the standard library. The difference shows first in `Std.Console`, which a learner of the language uses before anything else.

## Proposal

### Meaning

- For a definition in the bundled core or std, `textDocument/definition` returns a location in a copy of its source (`[lsp.navigation]`). `textDocument/typeDefinition` does the same for a type in the bundled core or std.
- The copies are under `~/.emela/bundled/<version>/`, where `<version>` is the string that `emela --version` prints (`~/.emela/bundled/0.28.2+abc1234/std/console.emel`). Inside it, the paths follow the paths of the modules (`core/...`, `std/console.emel`). The directory is under `~/.emela/` with the cache of Pomes (`[pome.fetch]`).
- The first time a request would return a location in the copies after the server starts, the server compares the directory with the bundled core and std. If it is missing or differs, the server writes the whole of core and std to a temporary directory and renames it to `~/.emela/bundled/<version>/`, replacing the old one, so that a partly written directory is never seen. The comparison is needed because a build with uncommitted changes, or one outside git, can print the same version for different sources.
- The files are read-only (0444) and the directories too (0555), as in the cache of Pomes.
- If the directory cannot be written, the request returns `null`, as now. The server writes the reason to its standard error once while it runs, and tries again on the next request that needs the copies. It does not fall back to another directory.
- A document opened under `~/.emela/bundled/<version>/` for the version of the running server is the bundled module its path names. The server does not read its contents, does not check it as a single file, and publishes no diagnostics for it. definition, typeDefinition and hover in it answer from the bundled module in the binary, so a jump from a copy reaches another copy. `didChange` for it is ignored. A document under the directory of another version gets no checks and no answers.
- The copies are not included in references or symbols, and changes to them do not change the bundled core and std. `textDocument/references` is unchanged: references inside the bundled core and std are not returned.
- Only the language server writes the directory. Other commands do not read or write it. Directories of older versions are not removed, as in the cache of Pomes. `~/.emela/bundled/` can be removed as a whole; the server writes it again on the next jump.

## Diagnostics

None.

## Compatibility

Clients that received `null` receive a location. No program changes meaning.

## Implementation

`emela-lsp` and `emela-driver`: keep the path of each bundled module, write the directory on the first jump after start (to a temporary directory, renamed into place), map spans in bundled modules to those paths, and map a document under the directory back to its bundled module.

## Alternatives

- A URI scheme of its own (`emela-bundled:`) whose contents are served by a custom request. Nothing is written to disk, but each editor extension has to support the request, and editors without an extension cannot open the location.
- Pointing to the sources in a checkout of the repository. Most users do not have one, and its version may differ from the compiler's.
- The cache directory of the OS. Emela uses no such directory elsewhere; `~/.emela/` already holds the cache of Pomes.
- The project's `target/`. The copies would be repeated in every project, and files inside the project can be taken as files of the project (`[lsp.project]`).
- Writing each file the first time a jump reaches it. Read-only files cannot be updated in place when the sources differ, so the whole version is written at once (38 `.emel` files, about 400KB).
- Reporting a failure to write with `window/showMessage` or `window/logMessage`. The server uses neither elsewhere, and they are not added for this.
- Checking an opened copy as a single file. It would report reserved names (E0203) and could not jump further into the other copies.
- No change: hover already shows the documentation.

## Prior art

## Open questions

## Decision

The bundled core and std have no files, so a jump to their definitions returned `null`, and a reader could not go from `with SystemConsole` to the handler and to the effect it implements; the sources in a checkout of the repository or the specification may not match the compiler at hand, and hover shows the documentation but not the declarations around it. The server writes the sources of the version it runs under `~/.emela/bundled/<version>/`, next to the cache of Pomes, and points into them. The whole version is written to a temporary directory and renamed into place, read-only as the cache of Pomes is, and compared again after each start, because a build with uncommitted changes can print the same version for different sources. A copy opened in the editor is the bundled module its path names: it is not checked as a single file, which would report reserved names, and it answers definition, typeDefinition and hover, so a jump continues from it. When the directory cannot be written, the request returns `null` as before and the reason goes to standard error once, without a second directory and without messages the server does not use elsewhere. A URI scheme of its own was not taken, since editors without an extension could not open it; the project's `target/` and the cache directory of the OS were not taken either. Only the language server writes the directory, and old versions are kept.
