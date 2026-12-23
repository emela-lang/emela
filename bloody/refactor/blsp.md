# Refactoring notes: pkg/blsp

Places where a Blood feature that Rust lacks would make `pkg/blsp` clearer, noted while building it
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

## Refactoring pass (end of M1)

Applied:

- `ddb0012c`: `Framer.next` drops the buffer on failure with `errdefer f.buf.clear()` and
  `Framer.finish` on every path with `defer`, instead of catching `ProtocolError` only to clear
  and fail again; two tests pin the drop after a bad header and in `finish`.
- `1ea7fed3`: `Request.respond` and `respond_result` return the InvalidParams response from the
  `catch` arm of `decode_params` instead of turning its `fails` row into a `Result` and matching
  on it (private helper `Response.failed`).
- `872dfa8a`: `put_tagged` states "the inner text is an object" as
  `requires is_object_text(inner)`; before, `"[1]"` wrote broken JSON.
- `446305df`: `serve_stdio` had no test; two tests run it under `provide { std.sys.Stdio.Capture }`
  (a whole lifecycle compared byte for byte, and input that ends without `exit`).
- `43d98137`: the per-batch steps both drivers repeated (apply cancels, handle messages until
  `exit`) are one private `serve_batch`. Plain deduplication, what is left of the transport
  service below.
- `8e9e2b41`: a `std.Tape` property test frames 0 to 4 random UTF-8 bodies, feeds them in random
  chunks of 1 to 16 bytes and expects the same bodies back.
- `0935133f`: a `std.Tape` property test of `Message.parse(Message.encode(m)) == m` for generated
  requests, notifications, ok and error responses with integer or string ids.
- `802d111a`: `semantic_tokens_to_data` and `semantic_tokens_from_data` `ensures` five integers
  per token, which states the token-data invariant a `Vec` cannot carry as a refinement.
- `eb6a23d3`: the README's test section names the new tests.

Rejected:

- One driver over a `service Transport`: a layer cannot capture `mut` state
  (`layer_captures_borrow`), so a memory layer cannot use the caller's `MemoryConnection`, and the
  drivers differ in shape (stdio blocks until exit and returns `u8`, memory returns after the
  pushed input with `Option<u8>`). Only the shared step was factored out.
- Refined token data and `Content-Length`: refinements do not apply to `Vec`; `Content-Length`
  has no rule beyond `u64`, and its parse errors are the check.
- `Range` with `start <= end`: a struct cannot be refined, and `lsp-types` accepts any range.
- `ensures` on `Framer.next` (the buffer shrinks by the frame's length): `ensures` has no access
  to the state before the call. The new `errdefer` tests and the split property cover it.
- `pkg/verify`: the built-in `std.Tape` tests were enough, with no new dependency.

Cross-package proposal:

- A `linear` answer token in `Event.Request` that only `Server.respond` consumes, so a request
  the application forgets to answer does not compile. Every `match` on `Event.Request` and the
  `on_event` closures of `serve_stdio` and `MemoryConnection.serve` change shape. Nothing in
  `bloody/emela` uses `pkg/blsp` yet, but it breaks users of the standalone package.

Oracle: `python3 pkg/blsp/oracle/check.py` finds 178 of 178 cases.
