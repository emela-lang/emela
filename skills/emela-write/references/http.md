# HTTP services and JSON

## The entry

```emela
import Std.Http
import Std.Http.Request.{Request, Get, Post}
import Std.Http.Response.{Response}

@entry(Http.serve)
pub fn app(request: Request) -> Response {
  (request.method, Request.segments(request)) match {
    (Get, ["hello", name]) -> Response.new(200, "hello, #{name}")
    (Post, ["echo"])       -> Response.new(200, request.body)
    _                      -> Response.new(404, "not found")
  }
}
```

- `emela run` serves on `127.0.0.1:8080` (JS target). The native target can't serve HTTP yet.
- Route on `(request.method, Request.segments(request))`. Segments are percent-decoded, without empty ones. `Request.query(request)` gives `List[(String, String)]`.
- `Response.new(status, body) |> Response.add_header("content-type", "application/json")`.
- If `app` ends with an error or a defect, the client gets 500 and the cause goes to stderr. Use `-> Response` and handle errors yourself to choose the status (400, 404).
- Wrap I/O in `with Platform() { ... }` or `with Process() { ... }` inside `app`.

## State between requests

Each request is a separate launch, and launches share no memory. A `with` inside `app` runs its `init` and `release` once per request. So:

- Don't look for a global mutable variable or a long-lived in-memory store; there is none.
- Keep the routing logic pure over a `State[Store]` and test it with an item `State(...)`.
- For data that must survive across requests, load and save it in `app` (a file through `FileSystem`, or an external service through `Http`). Say in your answer that this is the design and that concurrent requests can race on a file.

```emela
fn handle(req: Request) -> Response uses { State[Store] } { ... }

@test
fn creates_a_todo() {
  req = Request.new(Post, "http://localhost/todos")
  with State(empty_store()) {
    res = handle(Request(body: "{\"title\":\"milk\"}", ..req))
    assert res.status == 201
  }
}
```

## JSON

```emela
import Std.Json
import Std.Dynamic.{Dynamic, Encode, Decode}

type Todo(id: Int, title: String) derive Encode, Decode

fn to_json(todo: Todo) -> String {
  Json.encode(todo)
}

fn from_json(body: String) -> Option[Todo] {
  Some(Json.decode(body)) escape { _ -> None }
}
```

- `Encode` and `Decode` are imported from `Std.Dynamic` before they can be derived.
- `Json.decode` is driven by the expected type: annotate the binding (`todo: Todo = Json.decode(body)`) or the return type.
- `Json.decode` fails on malformed JSON and on a shape that doesn't match; `escape { _ -> ... }` turns that into a 400.
- `@key("name")` on a field changes its JSON key.
- Build ad-hoc JSON with `Dynamic` values (`Dynamic.object([("error", Dynamic.Text(msg))])`) and `Json.to_string`.

## Testing

Call `app` (or the pure `handle`) directly with `Request.new(Get, "http://localhost/path")`; no network is needed. Responses derive `Eq`, so `assert res == Response.new(200, "...")` works, as does comparing `res.status` and `res.body`.
