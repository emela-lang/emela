# Blood friction: emela/lsp

What got in the way while porting `crates/emela-lsp` (and the CLI's `emela lsp`) to Blood
v0.0.19. Each entry has a minimal example and the workaround used. Newest last.

## A closure keeps the services of the place it is written

```blood
priv fn read_in(over: Map<str, str>, f: () -> str) -> str needs { emela.driver.FileSystem } {
    provide { Wrap(over) } { f() }
}
read_in(m) { => emela.driver.FileSystem.read_to_string("/a") ?? "" }   // reads without `Wrap`
```

The Rust `CheckCache::get_or_check(fs, input, |fs| check(fs))` hands the closure the recording
file system. In Blood the closure's `FileSystem` is the one around the closure literal, so a
layer provided inside the callee is never seen. Workaround: `CheckCache` has `reuse` and `insert`,
and the caller runs the check itself inside `provide { Recorder(log) }`.

## No view into the payload of an `Option` of a large struct

```blood
pub fn typed(c: Checked<Program>) -> Option<view emela.driver.TypedProgram> from { c } {
    match c.program {
        .Some(.Typed(p)) => .Some(p)   // not_copyable: `.clone()` on a type parameter needs `std.Clone`
        _ => .None
    }
}
```

Matching on the field copies the payload, and `TypedProgram` is not `Clone`; two-level matches
fail the same way. `Option` has no accessor that lends its payload. Workaround: the program is
kept in a `Vec` of at most one, and `get_view(0)` lends it.

## A recording layer needs a `Shared<Mutex<..>>`

A layer takes `view` or `move` state, not `mut`, and `std.cell.Cell` holds only `Copy` values,
so a layer cannot append to a `Vec` it was given. Workaround (as in `emela/pome`'s tests): the
log is a `std.sync.Shared<std.sync.Mutex<Vec<Read>>>`, released after the check.

## `priv` is private to the file

`server/navigation.blood` cannot call a `priv fn Server.read_overlaid` of `server.blood` in the
same namespace (`no method`). Workaround: the helpers used from both files are `pub`.

## Iterating a `Map` as pairs

`for (k, v) in map` is refused (`no impl of the required trait for std.Map<..>`). Workaround:
`for k in map.keys_view()` with `map.get_view(k)` or `map.lookup(k)`.

## `Vec.remove` and `Vec.insert` fail with `NotFound`

Moving an entry of a cache to the front with `remove(i)` then `insert(0, e)` needs two `try`s
for indices that are known to be valid. Workaround: rebuild the vector with
`for e in move std.mem.take(mut v)`.

## A linear child process and `?`

```blood
let child = std.sys.spawn_io(cmd, options)?
errdefer std.sys.IoChild.abort(move child)   // use_after_move: `child` moved here
lsp_send(mut child, body)?                      // linear_not_consumed without the errdefer
```

Workaround: the conversation is a helper that returns a `Result`; the test waits for the child
first and checks the result after.

## `Serve` instead of a thread

The Rust server runs on a thread that blocks on a channel, and the tests read its messages with
a timeout. Blood's concurrency would need the server and its services to be `shareable`.
Workaround: the server is a state machine fed with the messages that arrived (`Serve.push`,
`Serve.run`), which also makes the tests deterministic.
