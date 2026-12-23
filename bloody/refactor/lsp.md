# Refactoring notes: pkg/lsp

Places where a Blood feature that Rust lacks would make `pkg/lsp` clearer, noted while building it
and left for the refactoring pass. Every change must keep the JSON and the framing byte for byte.

- `linear` answer obligations. `Event.Request` could carry a `linear` token that only
  `Server.respond` consumes, so a request the application forgets to answer does not compile.
  Today nothing checks it. Needs the event type and the drivers to change shape.
- One driver over a transport service. `serve_stdio` and `MemoryConnection.serve` are two loops
  over the same steps. A `service Transport { fn recv(); fn send(m) }` with `Transport.Stdio` and
  `Transport.Memory` layers would leave one loop, picked by `provide`. Needs stateful layers that
  keep a `Framer`.
- Refined types. `Content-Length` and the token data length (a multiple of 5) are checked by hand
  at the edges; a `where` type for token data (`len % 5 == 0`) would state the invariant once.
  `Range` could carry `start <= end`, but `lsp-types` accepts any range, so this would only fit a
  constructor, not decoding.
- `requires` / `ensures` on `Framer.next` (the buffer shrinks by exactly the frame's length) and on
  `put_tagged` (the inner text is an object).
- Property tests with `verify`: `Message.parse(Message.encode(m)) == m` for generated messages, and
  framing split at random points. The tests cover these with fixed cases and an exhaustive split of
  one message.
- `@derive(std.Json)` is already used for every plain struct and closed string enum; only unions,
  internally tagged enums with struct payloads, flat token data and `FormattingOptions` are written
  by hand (see `friction/lsp.md`).
