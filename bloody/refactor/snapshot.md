# Refactoring notes: pkg/snapshot

## Refactoring pass (end of M1)

Applied:

- `51ace204`: a test of `locate` under `provide { std.sys.MemFs }` that lays out both workspaces a
  package lives in (at the root in its own repository, under `pkg/` here) and a missing fixture.
  The test on the real disk sees only the layout of the checkout it runs in.

Rejected:

- Moving the existing `check` test from `TempDir` to `MemFs`: it passes as it is, and existing
  tests stay unchanged in this pass.
