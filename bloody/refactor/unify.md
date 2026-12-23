# Refactoring candidates: pkg/unify

- `Snapshot` (unify.blood) as a `linear struct`: every snapshot must be closed exactly once, by
  `commit` or `rollback_to`, innermost first. Today only the `assert t.open > 0` at the close
  catches a leak, at run time; a linear token makes a forgotten close a compile error.
- `Table.keys_since_snapshot` returns `(u64, u64)`; a refined range type (`from <= to`) would
  state what the pair means.
