# Refactoring candidates: pkg/bunify

- `Snapshot` (unify.blood) as a `linear struct`: every snapshot must be closed exactly once, by
  `commit` or `rollback_to`, innermost first. Today only the `assert t.open > 0` at the close
  catches a leak, at run time; a linear token makes a forgotten close a compile error.
- `Table.keys_since_snapshot` returns `(u64, u64)`; a refined range type (`from <= to`) would
  state what the pair means.

## Refactoring pass (end of M1)

Applied:

- `85b41739`: `Table.rollback_to` and `Table.commit` state "close the innermost open snapshot"
  as a `requires` contract instead of an `assert` in the body, so a violation blames the caller.
- `3918de0c`: a property test (`std.Tape`) runs random unions, values, new keys and nested
  snapshots against a naive model of the classes, and checks that a rollback restores every root
  and value. A mutation that skips restoring a value on rollback makes it fail.

Rejected:

- `keys_since_snapshot` as a refined range: refinements apply only to scalars and `str`, not to
  a tuple or struct, and changing the return type would break the public API.

Cross-package proposal:

- `pub linear struct Snapshot` (dropping `@derive(Copy, Eq)`), with `Table.commit(mut t, move s)`
  and `Table.rollback_to(mut t, move s)`. A snapshot that is never closed becomes a compile error
  (`linear_not_consumed`). Checked in a scratch package, where a dot call `t.commit(s)` also
  accepts a linear local without `move`, so the callers in `emela/types/infer.blood` (lines 618,
  630, 649, 698, 714, all locals) should compile unchanged. What breaks is code that keeps
  snapshots in a `Vec` (the ena replay test and the property test in `unify_tests.blood` push and
  pop them; a linear `Vec` needs `Vec.new_linear` and `pop_linear`) or compares them with `==`.
  Not applied because the existing tests would have to change.
