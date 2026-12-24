# Blood friction: pkg/blsp

What got in the way while writing `pkg/blsp` on Blood v0.0.19. Each entry has a minimal example and
the workaround used. Newest last.

## Trait methods cannot use services

A handler trait whose methods read files is refused:

```blood
pub trait Handler {
    fn request(mut h: Self, r: Request) -> Response needs { std.sys.Fs };
}
```

`old_syntax: trait method cannot declare needs; traits are strictly pure`, and an impl that calls
`std.sys.Fs` without `needs` is `service_wiring`. A language server's handlers read files, so a
`Server<H: Handler>` cannot call them. Workaround: the drivers take a closure
(`serve_stdio(mut s) { srv, move e => ... }`); a closure literal may capture `mut` state and use
the services of the code that calls the driver.

## Callbacks that forward `fails E` cannot be called

```blood
pub fn respond<P: std.Json, R: std.Json, E>(raw: str, f: P -> R fails E) -> str fails E { ... }
let out: str = try { respond("7") { x: u64 => std.num.parse_u64("${x}1")? } } catch { std.Malformed { .. } => "", std.Overflow { .. } => "" }
```

is refused with `unhandled_failure: this callee forwards an open callback failure row that cannot
be caught exhaustively or listed in a fails clause here`, even inside `try`. Workaround: handlers
return `Result<R, jsonrpc.RpcError>` (`Request.respond_result`).

## `@derive(std.Json)` refuses a default on a flattened field

```blood
@derive(std.Json)
pub struct HoverParams {
    @std.Json(flatten: true) pub text_document_position_params: TextDocumentPositionParams
    @std.Json(flatten: true) pub work_done_progress_params: WorkDoneProgressParams = WorkDoneProgressParams {}
}
```

`derive_attr: flatten cannot be combined with a declared field default`. Without the default every
params value has to spell out its empty mixins. Workaround: the mixin's fields are written into each
type directly (`@std.Json(omit_empty: true) pub work_done_token: Option<NumberOrString> = .None`),
which gives the same JSON.

## `Box<T>` has no `std.Json` impl

`@std.Json(omit_empty: true) pub parent: Option<Box<SelectionRange>> = .None` is refused
(`parent: its type has no Json impl`), and a struct cannot hold `Option<Self>` inline either.
Workaround: `SelectionRange` keeps its chain of parents as `parents: Vec<Range>` with a hand-written
impl that writes and reads them nested.

## No untagged unions in `@derive(std.Json)`

An enum derives the externally tagged form (`{"Name":{..}}`) or `tag: "kind"`, but LSP is full of
`A | B` unions written as the bare value (`boolean | Options`, `string | MarkupContent`). Each one
needs a hand-written `impl std.Json` of about 25 lines that tries the variants in order; this
package has about 30 of them. Workaround: a shared `try_from_json<T>` helper keeps each impl
mechanical.

## No plain type aliases

`pub type Uri = str` is refused (`type Uri needs a rule after where; to wrap a str with no rule,
write struct Uri { raw: str }`). Workaround: URIs are plain `str` fields.

## A test titled like a definition collides with it

`test "PublishDiagnosticsParams" { .. }` in a package that defines `blsp.PublishDiagnosticsParams` is
`duplicate_definition: blsp.PublishDiagnosticsParams is declared in diagnostic.blood and
diagnostic_tests.blood`. Workaround: test titles that are not identifiers.

## A `const str` cannot be passed to a `move str` parameter

`Notification.new(blsp.method.CANCEL_REQUEST, params)` with `fn Notification.new<P>(move method:
str, ..)` is `convention_mismatch: takes argument 1 by move, but this argument is view`. Callers
would write `.clone()` on every method constant. Workaround: constructors that take a method name
borrow it and clone inside.

## `\$` is not an escape

`bloody/AGENTS.md` says to write `\$` for a literal `$`, but `"f(\$1)"` is refused:
``syntax_error: `\$` is not an escape: write `$$` for a literal `$` ``. A `$` before a character
that cannot start a name (`"$1"`, `"$/cancelRequest"`) is already plain text.

## `unmarked_copy` fixes come one layer at a time

`blood lint` flags structs that hold only copyable values; marking them `Copy` makes the structs
that contain them copyable, which the next run flags. It took four runs to reach zero findings, and
`blood lint --fix` did not apply the change. Workaround: a loop that reads the findings and adds
`Copy` until there are none.

## `ensures` cannot see the state before the call

`ensures { r => f.buf.len() == old(f.buf.len()) - consumed }` has no spelling: there is no
`old(..)`. A contract that relates the result to the input's previous state cannot be written.
Workaround: leave the property to tests.

## A test run after editing without `blood load` pays re-analysis

After files change, every `blood test` re-analyses the difference from what `blood load .`
indexed (15 to 25 s here), which hides real timing differences. Workaround: run `blood load .`
again before timing.

## A test file just written is an unknown test target once

Right after regenerating a file of the package (`params_table.blood`) and writing a new test
file, `blood test pkg/blsp/params_tests.blood` answered `refused pkg/blsp/params_tests.blood:
unknown test target` (`refused=1`); the same command a moment later ran the file's tests. Blood
0.0.21. Workaround: run it again, or `blood load .` first.
