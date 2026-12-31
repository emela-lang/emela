# Errors, defects and exit codes

Emela has two tools for errors: `fail` raises one, `escape` handles it. There is no try/catch. Errors propagate by themselves, without an operator. A function reports a failure with `fails`, not by returning a `Result`.

## Declaring and raising

```emela
error NotFound(id: Int) derive Show
error Invalid(reason: String) derive Show

fn find(id: Int) -> String fails NotFound {
  if id == 1 { "alice" } else { fail NotFound(id:) }
}
```

- An `error` declaration is a type and a constructor. `derive Show` makes it print with its fields when it reaches `main` or a test.
- The errors a function can raise are part of its type: `fails A | B`.
- How the return type is written decides what is allowed:

  | Written | Meaning |
  |---|---|
  | no return type | errors are inferred and propagate |
  | `-> T` | no errors allowed; an unhandled one is E3201 |
  | `-> T fails A \| B` | exactly these errors |

  Writing `-> T` on a function whose body can fail is the common mistake; E3201's help says to handle it with `escape` or declare it with `fails`.

- From an `Option`: `opt |> Option.or_fail(NotFound(id:))`.
- Parsing fails with the prelude error `ParseError(input:)`: `Int.parse(s)`.

## Between values and errors: postfix `!`, `?` and `?T?`

From emela 0.30 on. Use them inside a function, not in its public signature.

| Written | Meaning |
|---|---|
| `opt!` | the value of `Some`; `None` fails with `Option.Missing` |
| `res!` | the value of `Ok(v)`; `Err(e)` fails with `e` |
| `expr?` | an `Option`: `None` if `expr` fails with `Option.Missing`, usually from a `!` inside it (`{ a! + b! }?`) |
| `expr?ParseError?` | a `Result[A, ParseError]`; the other errors keep propagating |

Two `?` cannot touch (E1118): write `e?A? ?B?`, not `e?A??B?`.

A `pub fn` with `Option.Missing` in its errors is W3203: return `Option`, or fail with an error of its own.

## Handling: `escape` is postfix

```emela
fn name_or_guest(id: Int) -> String {
  find(id) escape {
    NotFound(_) -> "guest"
  }
}
```

- `expr escape { arms }`. Each arm's pattern is an error constructor or `_`. The arms produce a value of the same type as `expr`, or `fail` another error, or `panic`.
- Unhandled errors keep propagating. `_ -> ...` handles every error.
- A variable can't be bound to "whichever error happened"; match by constructor (`NotFound(id:) -> ...`).
- Turn a failure into an `Option`: `Some(find(id)) escape { NotFound(_) -> None }`.
- Convert: `load(p) escape { DbError(message:) -> fail Unavailable(reason: message) }`.

## Defects

`panic("...")`, a failed `assert`, division by zero: a defect is a bug, not in any type, and `escape` can't catch it. Use it only for states that should be impossible.

## Exit codes in `main`

- An error that reaches `main` prints `error: <value>` to stderr and exits 1. That is often enough for a CLI: let it propagate.
- For your own message and code, return `ExitCode`:

```emela
import Std.Console.{Console}
import Std.FileSystem.{FileSystem}
import Std.Process.{Process, Args, ExitCode, EXIT_SUCCESS, EXIT_FAILURE}

fn main() -> ExitCode {
  with Process() {
    args <- Args
    console <- Console
    fs <- FileSystem
    args.get(0) match {
      None -> {
        console.print_error_line("usage: app <path>")
        EXIT_FAILURE
      }
      Some(path) -> {
        {
          console.print_line(fs.read_text(path))
          EXIT_SUCCESS
        } escape {
          _ -> {
            console.print_error_line("cannot read #{path}")
            EXIT_FAILURE
          }
        }
      }
    }
  }
}
```

- A block `{ ... }` can be the target of `escape`, so one handler covers several calls.
- I/O operations raise several errors each (`read_text` raises `FileNotFound`, `FileAccessDenied`, `IsADirectory`, `InvalidText`, ...). Handling only `FileNotFound` under `-> ExitCode` leaves the others unhandled (E3201). Use `_` when they all mean the same to you, or list each one; the generated docs list them per operation.

## Testing failures

There is no "assert fails" helper in std. Turn the error into a value with `escape` and compare:

```emela
@test
fn unknown_id_fails() {
  result = Some(find(3)) escape { NotFound(_) -> None }
  assert result == None
}

@test
fn unknown_id_reports_the_id() {
  got = find(3) escape { NotFound(id:) -> "missing #{id}" }
  assert got == "missing 3"
}
```

An error that is not handled in a test fails the test and shows the error.
