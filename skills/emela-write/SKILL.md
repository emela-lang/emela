---
name: emela-write
description: Write, fix and test programs in the Emela programming language (.emel files, Pome.toml projects, the `emela` command). Emela is new and its syntax differs from the languages you know, so guesses fail; use this skill before writing or editing any Emela code, whenever you see .emel files or a Pome.toml, when `emela check` reports diagnostics, and when asked to build a CLI, library or HTTP service in Emela. Not for changing the Emela compiler or its specification.
license: Apache-2.0
compatibility: Requires the emela CLI on PATH (0.29 or later). Running programs on the default target needs Node.js 22 or later, or Bun.
metadata:
  repository: github.com/emela-lang/emela
  version: "1"
---

# emela-write: write programs in Emela

Your guesses about syntax and the standard library will often be wrong, because Emela is newer than your training data. Don't guess and probe in a loop: look things up in the generated docs, and let the compiler correct you. Its `help:` lines are written to be followed.

## Before writing code

1. Start from a project, not a loose file.

   ```sh
   emela new my_app     # an application: src/main.emel, Pome.toml
   ```

   Pome names are lowercase letters, digits, `_` and `-`, and longer than one letter. For a library, rename `src/main.emel` to `src/lib.emel`. `Pome.toml` gets `name = "github.com/your-name/my_app"`; replace it with the repository path when there is one, otherwise leave it. Read the generated `src/main.emel`: it shows imports, `with` and capabilities.

2. Generate the standard library docs as Markdown once, and search them instead of guessing names.

   ```sh
   emela doc --std --format md --out-dir .emela-std    # do not pass a path with --std
   rg -n 'fn read_text' .emela-std
   ```

   Each module is one file (`Std.FileSystem.md`, `Std.Http.md`, ...). The core modules (`List`, `String`, `Int`, `Option`, `Map`, ...) are there too.

## The loop

1. `emela check`: read every diagnostic. Fix the first error first; later ones are often knock-on effects. When there is a `help:` line, do what it says.
2. `emela fmt`: formats in place. Run it before you finish; the layout it produces is the expected one.
3. `emela test`: runs every `@test` fn. `--reporter agent` prints only the failures and a summary line (it is the default when the environment variable `AI_AGENT` is set). The default target is `js`; `--target wasm` runs the tests on `wasmtime`, which must be on PATH (in GitHub Actions, `bytecodealliance/actions/wasmtime/setup@v1`).
4. `emela run -- args...` for an application. It writes `running ...` to stderr before the program starts.

Exit codes: `check` exits 1 when there is an error, 0 when there are only warnings. `run` exits 1 when an error reaches `main`, 101 on a defect (a `panic`, a failed `assert`).

## Wrong guesses that cost the most

| You might write | Write instead |
|---|---|
| `match x { A => 1, B => 2 }` | `x match {` then one arm per line, `A -> 1`, no commas, `}` |
| `// comment`, `/// doc` | `# comment`, `## doc comment` (attached to the next declaration) |
| `"a" + b`, `"a" ++ b` | `"a#{b}"` (interpolation, needs Show) or `String.concat` |
| `try`/`catch`, `Result`, `?`, `.unwrap()` | `fail E(...)` to raise, `expr escape { E(_) -> fallback }` to handle. Errors propagate without an operator. `Result` and postfix `?` and `!` (0.30 on) only convert between values and errors inside a function. See [errors](references/errors.md) |
| `Store.get(k)` on an effect | `store <- Store` as a statement, then `store.get(k)`. See [effects](references/effects.md) |
| `state <- State` | `state <- State[MyType]`: effect type arguments can't be omitted |
| `@derive(Eq)`, `deriving` | `type T(a: Int) derive Eq` / `enum E { ... } derive Eq`. Derive only what is used: on a non-`pub` type an unused derive is W3301. `==` and `<` use Eq and Ord; `Show` is used by `"#{x}"` and `inspect`, not by `dbg` or a failed `assert` |
| `Method.Get`, `Shape::Circle` | Import variants by name (`import Std.Http.Request.{Get, Post}`) and write `Get` |
| `import Std.State` then `State[...]` | `import Std.State.{State}`. `import M` brings only the module name; types, effects, handlers and variants come in through `{...}` |
| `a(); b()` | One statement per line. `;` does not separate statements |
| `let x = ...`, `x = x + 1` in a loop | `x = ...` binds once, inside a block. Rebinding the name shadows it. There is no `while`: use `List.map`/`List.fold`, `for x <- Seq.from_list(xs) { ... }` (`import Std.Seq`; `break` ends it), recursion (self tail calls don't grow the stack), or `loop name(arg: init) { ... }` |
| `PATH = "a.txt"` at the top level | `const PATH: String = "a.txt"` (the type is required) |
| `Option.unwrap_or(o, d)`, `.unwrap()` | `Option.or(o, d)`, `Option.map`, `Option.and_then`, `Option.or_fail(o, SomeError)`, or `match` |
| `Config.LIMIT`, `Int.MIN` | `import Config.{LIMIT}`, then `LIMIT`. A constant can't be written qualified by its module yet (E1101, #1099) |
| `x \|> f == y` | `(x \|> f) == y`. `\|>` binds more loosely than comparisons, `&&` and `\|\|` |
| `a` on one line, `\|\| b` on the next | `(a \|\| b)`, split inside the parentheses if it is long. A line that starts with `\|\|` is read as a lambda with no parameters (E1112), and a line can't end with `\|\|` or `&&` |
| `xs \|> \|x\| f(x) escape { ... }` | `(xs \|> \|x\| f(x)) escape { ... }`. A lambda body runs to the end of the expression, so without the parentheses `escape` only handles failures inside the lambda |
| `f(x) escape { ... } \|> g` | Bind the result first (`y = f(x) escape { ... }`, then `y \|> g`), or put parentheses around the whole `escape`. `escape { ... }` and `match { ... }` end the expression, so no `\|>` can follow (E1109) |
| `E ->` with the body on the next line | `E -> {`, the body, `}`. An arm's body starts on the same line as `->`, in `match` and `escape` alike |
| `n if n > 0 -> ...` in a `match` | `n where n > 0 -> ...`. A guard after `if` is an error (E1406) |
| `E(_)` for an error or variant with several fields | `E(..)` ignores all fields; `_` stands for one field |
| `0xEDB88320` as an `Int` | `Int` is 32-bit signed, so literals from 2^31 up are E3004. Use `Int64`, or build the bits with `Int.shift_left` and `Int.bit_or` |
| `uses { SystemConsole }` | `uses { Console }`: list effects, not handlers (E2106). The handler is chosen by `with` |
| `a.cmp(b)`, `compare(a, b)` | `<`, `>`, `==` work on any `Ord`/`Eq` type, String included. For `List.sort_by(xs, f)`, `f` returns `Ordering`: `Ord.compare(a, b)`, `Less`, `Equal`, `Greater` |
| `fn f(x: Int) -> Int { return x }` | The last expression is the result. There is no `return` |
| `Exit`, `Encode`, `Map` without an import | The prelude is only: `Int Int64 Float Bool String Never List Option Ordering`, `True False Some None Less Equal Greater`, `Eq Ord Show`, `panic todo dbg inspect`, and from 0.30 on `Result` with `Ok` and `Err`. Import everything else. `UInt8`, `UInt` and `UInt64` are specified but not in emela 0.29.x |

Other forms you will need:

```emela
type Todo(id: Int, title: String, done: Bool)

enum Shape {
  Circle(radius: Float)
  Rect(width: Float, height: Float)
}

fn area(shape: Shape) -> Float {
  shape match {
    Circle(radius:)       -> 3.14 * radius * radius
    Rect(width:, height:) -> width * height
  }
}

fn main() {
  todo = Todo(id: 1, title: "docs", done: False)
  finished = Todo(done: True, ..todo)          # update a record
  total = List.range(1, 11)
    |> List.map(|n| n * n)                      # lambdas: |x| expr or |x| { ... }
    |> List.fold(from: 0, f: |acc, n| acc + n)  # named arguments
  dbg(total)                                    # writes to stderr, returns its argument
  ()
}
```

- `name:` alone in a pattern or argument means `name: name` (`NotFound(id:)`).
- `if c { a } else { b }` is an expression.
- Lists: `[1, 2]`, `[x, ..rest]` both builds and matches. Tuples: `(a, b) = pair` destructures, also in lambda parameters (`|(k, v)| ...`) and in the parameters of functions in impls and handlers (`fn insert((k, v), m)`).
- Functions are called qualified by module: `List.map(xs, f)`, `String.split(s, ",")`, `Int.to_string(n)`. With `|>`, the left side is the first argument.

## Effects, errors and where side effects come from

A function that prints, reads files or keeps state declares it with `uses { ... }` (usually inferred) and gets it from a `with` around the call. `main` opens the real handlers; tests open test handlers instead of mocking.

```emela
import Std.Console.{Console}
import Std.Process.{Process}

fn main() {
  with Process() {             # args, stdin/stdout, files, env, network
    console <- Console
    console.print_line("hello")
  }
}
```

Read [references/effects.md](references/effects.md) before defining an effect or handler, or using `State`. Read [references/errors.md](references/errors.md) before handling failures, choosing exit codes, or testing that something fails.

## Tests

```emela
@test
fn area_of_a_rect() {
  assert area(Rect(width: 2.0, height: 3.0)) == 6.0
}
```

- `@test` goes on a fn with no parameters, in any file (a test next to the code can call private fns) or under `test/`.
- `assert a == b` shows both sides when it fails.
- A test may only use `Async`, `Io` and `ProcessHost`; open every other effect inside it with a test handler (`TestConsole`, `TestFileSystem`, your own handler) or an item `State(...)`.

## Choosing designs

- When one value goes through several steps, write the steps with `|>`, in the order they happen, not as nested calls: `known |> List.flatten |> digest |> Some`, not `Some(digest(List.flatten(known)))`. A constructor such as `Some` can be the last step. Three steps or more is a good reason to do so.
- Keep a nested call when it is only one argument among others (`report(file_name(path), step, time)`), or when it builds a value (`Output(status: Exited(code: 0), text:)`). There is no sequence of steps to show there.
- Model a recoverable failure as an `error` declaration and `fail`; handle it with `escape` where you can do something about it. Use `Option` for a value that is simply absent. Use `panic` only for a bug.
- Put I/O behind an effect when you want to test the logic: the logic `uses { MyEffect }`, `main` opens the real handler, tests open an in-memory one.
- Keep pure logic in functions without `uses`; they are the easiest to test.
- For an HTTP service read [references/http.md](references/http.md): each request is a separate launch and nothing is kept in memory between requests.

## When you are stuck

- Search the generated docs for the type or function name, then read that module's file whole; most modules have short examples.
- Make the compiler tell you: a deliberately wrong annotation (for example `-> Int` on a function) makes `emela check` report the inferred type, errors and effects.
- If a form is still unknown after the docs and one or two attempts, say so and show the diagnostic instead of trying many variants.
