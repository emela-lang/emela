---
title: Quick fixes for E4001, E4006, E3105, W3101 and W3301
authors: [Alliana]
status: draft
issue:
touches: [lsp.code-action]
requires: []
related: []
---

# Quick fixes for E4001, E4006, E3105, W3101 and W3301

## Summary

The language server offers quick fixes for five more diagnostics: E4001 stubs the missing operations of a handler with `todo()`, E4006 adds an init that makes `Self` with `todo()` for each field, E3105 adds `..` or the missing fields to a constructor pattern, W3101 removes an unreachable arm, and W3301 removes an unused trait from `derive`.

## Motivation

Each of these diagnostics already knows the edit that resolves it, and for most of them the help says so (``add `..` to ignore the remaining fields``, ``remove it from `derive` ``, ``add `init { ... }` that returns `Self(...)` ``). The edit is mechanical, yet it is typed by hand today.

The case that comes up most is a new handler. The operations, their parameter names and whether each is suspend are fixed by the effect's declaration (`[effect.handler]`), and E4001 lists the missing ones, so their stubs can be written for the author, as E3301 already does for the methods of an impl.

## Proposal

The rules are the new items under "The fixes are as follows" in `[lsp.code-action]`.

- E4001: the missing operations at the end of the handler body, with the parameter names of the declaration, `resume` last for a suspend fn, and the body `todo()`. Handler members are not stubbed: an inner handler needs fields and an init that only its author can choose.
- E4006: `init { Self(f: todo(), ...) }` at the start of the handler body, for a handler that is not an inner handler.
- E3105: two fixes, `..` after the fields written, or the missing fields as fields that bind their names.
- W3101: the arm removed, with its lines when nothing else is on them.
- W3301: the trait removed from `derive`, with its `,`, or the whole clause when it is the only trait.

The bodies `todo()` type-check in every position used: an operation's body, a suspend fn's body (whose type MUST be `()`, and `todo()` is Never), and a field of `Self(...)`.

## Diagnostics

- [x] No diagnostic is added or changed.

## Compatibility

Only the language server changes. Existing quick fixes keep their titles and edits.

## Implementation

`crates/emela-driver/src/ide/actions/handlers.rs` (E4001, E4006) and `crates/emela-driver/src/ide/actions/cleanup.rs` (E3105, W3101, W3301), dispatched from `quickfix.rs`. Tests in `crates/emela-driver/tests/ide/actions.rs` apply each edit and check the result again.

## Alternatives

- Stubbing handler members as inner handlers with `todo()`. The init of an inner handler MUST take the parameters of the member, and its fields cannot be guessed, so the stub would be E4011 or meaningless fields.
- For E3105, only `..`. Writing the fields is the fix when the arm is meant to read them, and binding by name (`name:`) is the shortest form that does.

## Prior art

## Open questions

## Decision
