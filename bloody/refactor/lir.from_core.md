# Refactoring candidates: emela/lir (from_core)

- `Lower.open` / `Lower.close` must pair up, which Rust and this port check only with
  `assert l.open.len() == 1` in `finish` and `assert` in `push` / `term` (a statement after a
  terminator). A `linear` handle returned by `open` and consumed by `close` (or a scoped
  `l.seq() { l => .. }` that opens and closes around a closure) would make an unbalanced sequence
  a compile error; `branch`, `empty` and `tag_switch` are already that shape.
- Closure bodies save and restore `Lower.fail` and `Lower.fails` by hand around the body
  (`lambda`, `box_result`, and `fail` alone in `with_`). A scoped helper taking the body as a
  closure would keep the restore from being forgotten on a new path.
- `Shared.errors` is a `Vec` threaded through `Lower`; a diagnostics service (`needs { .. }`)
  provided by `from_core` would take it out of the conversion's state.
- `Open.cache_mark <= Lower.cache.len()`, `Row.arm < arms.len()` and "a `Case` has at least one
  key" are invariants kept in comments; refined types (`type CacheMark = u64 where ..`) or
  `requires` on `Lower.close` would state them.
- `pat.PatRef` holds copies of the arms' patterns where Rust borrows them, and `switch_on` copies
  each row it specializes. Patterns could live in an arena (`Vec<Pat>` built once per `match`)
  with `PatRef` holding indices (`Copy`), which would remove the copies and the clone of a row's
  tests.
- `Lower.expr` is the only reason `Div` exists: `fails { Div }` already replaced Rust's
  `Result<Val, Div>`; `branch`, `arm_body` and `lambda` could use `catch { Div {} => .. }` instead
  of `match (try ..)` where that reads better.
