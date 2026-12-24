# Refactoring candidates: emela/lsp

Places where a Blood feature that Rust lacks would make the port clearer, left for a later pass
because they mean restructuring.

- The server's services. Every handler names `emela.driver.FileSystem, std.sys.Fs, std.sys.Stdio,
  std.sys.Env, std.sys.Process`. A service of the server's own (`LspHost`: read the overlaid
  file system, write the copies of the bundled sources, report on standard error, look up the
  cache of Pomes) would name what a request may do, and let the tests provide an in-memory
  `std.sys.MemFs` for the copies instead of a temporary directory.
- `Serve`'s phases as types: `ServePhase` and the `match` in `Serve.run` keep the lifecycle at run
  time. A `linear` handshake value (`AwaitingInitialized` consumed by `initialized`) would make a
  message handled in the wrong phase a type error.
- A response token (`blsp`'s proposed linear token in `Event.Request`) would make
  `Server.request`'s single `send` at the end checked rather than written by hand.
- `Checked.program` as a `Vec` of at most one (see `friction/lsp.md`): an accessor in `std` that
  lends an `Option`'s payload would let it be an `Option` again.
- Positions: `convert.offset` returns a byte offset that may point past the end of its line, as
  `line-index` does. A refined type for offsets within a `SourceFile` would state where the
  driver may receive such an offset.
