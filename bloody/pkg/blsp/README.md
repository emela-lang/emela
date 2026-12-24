# blsp

Language Server Protocol 3.17 for [Blood](https://github.com/anomalyco/blood): the protocol types
with their exact JSON, base-protocol framing over stdio or in memory, and a server loop with the
`initialize` / `initialized` / `shutdown` / `exit` lifecycle, typed request handling and
cancellation.

Its JSON matches what the Rust crates `lsp-types` 0.97 and `lsp-server` 0.10 write, byte for byte,
so a server ported from Rust sends the same bytes.

```blood
pub fn main() -> u8 needs { std.sys.Stdio } {
    let result = blsp.InitializeResult { capabilities: blsp.ServerCapabilities { hover_provider: .Some(.Simple(true)) } }
    let s = blsp.Server.new(result)
    try {
        blsp.serve_stdio(mut s) { srv, move e =>
            if e is .Request(r) {
                if r.method == blsp.method.HOVER {
                    srv.respond(r.respond { p: blsp.HoverParams =>
                        blsp.Hover { contents: .Scalar(.String("line ${p.text_document_position_params.position.line}")) }
                    })
                } else {
                    srv.respond(blsp.Response.error(r.id.clone(), blsp.ERROR_METHOD_NOT_FOUND, "unsupported"))
                }
            }
        }?
    } catch {
        blsp.ProtocolError { message } => {
            std.sys.Stdio.eprintln(message)
            2
        },
    }
}
```

## What is in it

- Types (`namespace lsp`): positions, ranges, locations, text edits, document identifiers, markup,
  diagnostics and `publishDiagnostics`, workspace edits with document changes and resource
  operations, document sync, watched files, capability registration, `initialize` with client and
  server capabilities, window messages, work done progress, cancellation and tracing; and the
  params and results of hover, completion, signature help, go to definition / declaration / type
  definition / implementation, references, document highlights, document and workspace symbols,
  code actions, formatting and range formatting, rename and prepareRename, document links, folding
  ranges, selection ranges, semantic tokens (full and range) and inlay hints.
- `Any`: any JSON value (`LSPAny`), kept as compact JSON text.
- `blsp.method.*`: the method names of LSP 3.17.
- `Message`, `Request`, `Response`, `Notification`, `RequestId`, error codes (`ERROR_*`) and
  `Message.parse` / `Message.encode`.
- `Framer` and `frame`: `Content-Length` framing, fed in chunks of any size.
- `StdioConnection` and `MemoryConnection`: framed messages over stdio, or over in-memory byte
  streams that tests and embedding hosts (a browser worker, say) drive one message at a time.
- `Server` and `Event`: the lifecycle as a state machine without I/O, and the drivers
  `serve_stdio` and `MemoryConnection.serve`.

## How the JSON is written

- Field names, order and optionality follow `lsp-types`: camelCase keys in declaration order, an
  optional field that `lsp-types` skips when absent is left out (`omit_empty`), and the few that it
  writes as `null` (`InitializeParams.processId` and `rootUri`, `documentSelector`, an
  `OptionalVersionedTextDocumentIdentifier`'s `version`) are written as `null`.
- Numeric kinds (`DiagnosticSeverity`, `SymbolKind`, `CompletionItemKind`, ...) are one-field
  structs written as the number, with the protocol's values as constants
  (`DiagnosticSeverity.ERROR`), so a value the protocol adds later still reads. String kinds that
  the protocol leaves open (`CodeActionKind`, `SemanticTokenType`, `PositionEncodingKind`, ...)
  are the same over a string. Closed string sets (`MarkupKind`, `FoldingRangeKind`, `TraceValue`)
  are enums.
- Unions (`A | B`) are enums written as the JSON of the variant they hold. Reading tries the
  variants in order and keeps the first that decodes, skipping unknown keys, as `serde`'s untagged
  enums do; so, as with `lsp-types`, registration options with an `id` read back as the plain
  options that come first.
- `OneOf<A, B>` is `lsp-types`' generic union. Where `lsp-types` has several option structs that
  are only `WorkDoneProgressOptions` (`HoverOptions`, `DefinitionOptions`, ...), this package uses
  `WorkDoneProgressOptions` itself; the JSON is the same.
- `lsp-types` flattens progress and registration mixins into many params and options. Their fields
  are written into those types directly here (`work_done_token`, `partial_result_token`,
  `work_done_progress`, `document_selector`, `id`), in the same place in the JSON.
- `SelectionRange` holds its chain of parents as a list (`parents`) and writes it nested as
  `parent`, since a Blood struct cannot hold itself.
- URIs are strings, and are neither parsed nor normalized.
- `WorkspaceEdit.changes` and `FormattingOptions.properties` are written in insertion order.
  `lsp-types` keeps them in hash maps, whose order varies from run to run.
- `Any` re-encodes what it reads without insignificant whitespace, keeping member order and the
  text of numbers, which is what `serde_json` writes for the same value except that `serde_json`
  also rewrites numbers such as `1e2`.

## Messages and framing

Reading and writing follow `lsp-server` 0.10:

- A body with an `id` and a `method` is a request; with an `id` and a `result` or `error`, a
  response; with a `method`, a notification. An `id` that is not an integer or a string reads as
  absent. `"jsonrpc"` and unknown keys are ignored and `"params": null` means no params.
- Messages are written with `"jsonrpc":"2.0"` first, then `id`, then `method` and `params` (left
  out when `null`), or `result` or `error`.
- Header lines end in `\r\n`; a header is `Name: value`; names compare without ASCII case; headers
  other than `Content-Length` are ignored; a later `Content-Length` replaces an earlier one; the
  length is decimal digits with an optional `+`; the body must be UTF-8. Input that ends between
  messages or after complete header lines ends cleanly; input that ends inside a line or a body is
  an error.

A framing error or a body that is not a message is a `ProtocolError`, which ends `serve_stdio` as
it ends `lsp-server`'s reader.

## The server

`Server.handle` takes one message and returns an `Event` for the application; everything the
server sends collects in an outbox (`Server.take_outbox`) that the driver writes.

| Message | Before `initialize` | Running | After `shutdown` |
|---|---|---|---|
| `initialize` | answered with the configured result (or by the application with `Server.new_manual`); `Event.Initialize` | `InvalidRequest` | `InvalidRequest` |
| other request | `ServerNotInitialized` (-32002) | `Event.Request` | `InvalidRequest` (-32600) |
| `shutdown` | `ServerNotInitialized` | answered `null`; `Event.Shutdown` | `InvalidRequest` |
| `initialized` | dropped | `Event.Initialized` | dropped |
| `exit` | `Event.Exit { code: 1 }` | `Event.Exit { code: 1 }` | `Event.Exit { code: 0 }` |
| `$/cancelRequest` | dropped | handled (below) | dropped |
| other notification | dropped | `Event.Notification` | dropped |
| response | dropped | `Event.Response` | `Event.Response` |

A request whose `$/cancelRequest` arrives before the request is handed to the application is
answered with `RequestCancelled` (-32800) instead. The drivers read every message that is already
available, apply the cancels among them first (`Server.note_cancels`), and then handle them in
order, so a request queued behind a slow one can be cancelled.

Answer a request with `Server.respond`. `Request.respond { p: P => result }` decodes the params as
`P` and answers with the result, or with `InvalidParams` when they do not decode;
`Request.respond_result` takes a handler that returns `Result<R, jsonrpc.RpcError>`. A closure can
capture the application's state by `mut` and use the services of the code that calls the driver,
so handlers can read files. `Server.notify`, `Server.request`, `Server.publish_diagnostics`,
`Server.log_message`, `Server.create_progress` and `Server.progress` send to the client.

## Why not `pkg/jsonrpc` for messages

Error objects are `jsonrpc.RpcError` and the standard codes come from `pkg/jsonrpc`. Messages are
read and written here because `jsonrpc.parse_message` refuses bodies that LSP clients send and
`lsp-server` accepts (`"params": null`, which some clients send with `shutdown`, and a body
without `"jsonrpc"`), and because its encoders put `id` last, where `lsp-server` puts it right
after `"jsonrpc"`. Framing is not in `pkg/jsonrpc` at all.

## Not covered

- Types for notebooks, colors, code lens results, call and type hierarchy, monikers, linked
  editing, inline values, inline completion, pull diagnostics, `workspace/executeCommand` params,
  `workspace/applyEdit`, `workspace/configuration`, file operations, `window/showMessageRequest`
  and semantic token deltas. Their capabilities are kept as `Any`, and their methods are in
  `blsp.method`; build their params as your own `@derive(std.Json)` types or as `Any`.
- In `ClientCapabilities`, the per-feature capabilities of completion, signature help, document
  symbols, code actions, folding, semantic tokens, inlay hints, diagnostics, workspace symbols,
  file operations and `showMessage` are kept as `Any`; decode them with `Any.decode` into your own
  type. `lsp-types` also reads `tagSupport: true` or `false`; `DiagnosticTagSupport` reads only
  the object form.
- Batches (JSON arrays of messages), which LSP does not use.
- Concurrency: the server handles one message at a time.

## Tests and the oracle

`blood test pkg/blsp` runs the tests. Every type is checked against the exact text `lsp-types`
writes for the same value: in both directions where `lsp-types` reads its own output back to the
same value, and otherwise against the text it writes after reading. Framing and message reading
are checked against what `lsp-server` reads from the same bytes, and the lifecycle end to end over
the in-memory connection and over standard input and output (`std.sys.Stdio.Capture`). Property
tests (`std.Tape`) check that framed bodies split at random points come out whole and that a
generated message reads back as it was written.

The expected text comes from `oracle/`, a Rust program that writes each case with `lsp-types` and
`lsp-server`. `python3 oracle/check.py` runs it and checks that every line it prints appears
verbatim in the tests.

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License 2.0
(`LICENSE-APACHE`), at your option.

This package is a port of `lsp-types` and `lsp-server`; their notices are in `NOTICE.md`.
