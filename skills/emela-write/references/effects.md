# Effects, handlers and capabilities

An effect is an interface of operations. A handler implements it. A `with` opens handlers around a block, and code inside gets a capability for an effect with `name <- Effect`. A function's `uses { ... }` lists the effects it needs; it is inferred when you leave it out.

## Calling operations

```emela
fn greet() {
  console <- Console          # a statement, at the start of a block
  console.print_line("hi")
}
```

- Not `Console.print_line(...)` (E2106) and not `(use Console).print_line(...)` (E4410: `use E` is a type, not an expression).
- An effect with type parameters needs them: `state <- State[Int]` (E4008 otherwise).
- Import the effect by name: `import Std.Console.{Console}`.
- To pass the capability to a function, write the name as an argument: `show(console)`, `show(to: console)`, `show(console:)` or `console |> show`. It is a capability for that call only: the result and the error of the call cannot hold it (E4405), and the call is not a tail call.
- Anywhere else only `name.op(...)` and `name.op` can be written (E4404): not `x = name`, `[name]`, the initial value of a `loop`, or an argument of a `with` item. To use the capability there, or to keep it in a closure that an external function calls, bind it: `with console = Console { ... }`. It opens no new handler, and cannot leave the `with` (E4405).

## Declaring an effect and a handler

```emela
pub effect Store {
  fn get(key: String) -> Option[String]
  fn put(key: String, value: String) -> ()
}

pub handler MemoryStore: Store {
  fn get(key) {                       # parameter types come from the effect
    state <- State[Map[String, String]]
    Map.get(state.get(), key)
  }

  fn put(key, value) {
    state <- State[Map[String, String]]
    state.update(|m| Map.insert(m, key, value))
  }
}
```

- An operation may declare `fails E`, but never `uses` (E1211).
- The parameters of an operation in a handler, and of a function in an impl, take their types from the declaration, so they are usually written without types. Each is a pattern, as in a lambda (`fn insert((key, value), m)`, `fn on_event(_)`); a type written after it must be the declared one (E3001).
- `fn get by self.inner.get` implements an operation by passing its parameters on, without parameters and a body. The right of `by` is an operation of a capability, a method without its call, or a function (`fn info by console_log`), and is evaluated at each call. The same form implements a function of an impl (`fn query by self.inner.query`, `fn compare by compare_users`); there `self` can only be in the receiver of a method (E2108).
- A handler does not write `uses` either. What its bodies use (here `State[...]`) becomes a requirement of the handler, satisfied by whatever encloses the `with` that opens it. `emela doc` shows these requirements as `uses { ... }` under the handler; that line is not source syntax.
- A handler can have fields and `init`/`release` blocks for setup and teardown:

  ```emela
  handler PrefixStore(prefix: String): Store {
    init {
      config <- Config
      Self(prefix: config.prefix())   # builds the handler's value
    }

    release {
      console <- Console
      console.print_line("closing #{self.prefix}")
    }

    fn get(key) { Some("#{self.prefix}/#{key}") }

    fn put(key, value) { () }
  }
  ```

## Opening handlers

```emela
fn main() {
  with SystemConsole, MemoryStore {
    store <- Store
    ...
  }
}
```

- Several handlers in one `with`, separated by commas. A later handler for the same effect wins.
- `X by S` provides only the effect or label X, from a handler (`Logger by FileLog(path: "a")`), an opened handler member, another effect or label (`Logger by Audit`), or a capability (`Logger by log`, `Logger by self.log`). A capability is not released at the end of that `with`. `effect Audit of Logger` declares a label, used by name (`audit <- Audit`); a capability of it has the type `use Logger`.
- `with Process() { ... }` opens the system handlers a CLI needs (console, args, stdin, files, env, TCP, running other programs). `with Platform() { ... }` opens the ones that don't need a process.
- `layer Name { H1 H2 }` names a bundle of handlers, opened as `with Name() { ... }`.
- An item has parentheses when something is made or run for it, also without arguments: a handler with `init`, fields or `release` (`PrefixStore()`), a layer (`Process()`), a handler member (`Files.Scratch()`) and a built-in handler (`tasks = Tasks()`). A handler with only operations has none (`SystemConsole`; `SystemConsole()` is E4104). The same holds for the items of a layer and the right of `by`. Leaving the parentheses out is E4108.

## State

`State[S]` is the effect for a mutable value. The item `State(initial)` of a `with` opens a new one, and the body reads it with `get`. Without a name it provides `State[S]`; with a name (`with hits = State(0), misses = State(0)`) the name is its capability, passed to functions as `c: use State[Int]`. `State.run` is deprecated.

```emela
import Std.State.{State}

fn bump() -> Int uses { State[Int] } {
  state <- State[Int]
  state.update(|n| n + 1)
  state.get()
}

@test
fn bumps_twice() {
  with State(0) {
    bump()
    assert bump() == 2
    state <- State[Int]
    assert state.get() == 2
  }
}
```

Handlers that keep data (`MemoryStore` above, `TestConsole`, `TestFileSystem`) require a `State`, so tests list an item `State(...)` in the same `with`:

```emela
@test
fn put_then_get() {
  with State(Map.empty()), MemoryStore {
    store <- Store
    store.put("a", "1")
    assert store.get("a") == Some("1")
  }
}
```

## Testing with handlers

Write the logic against the effect, and open a different handler in tests:

```emela
handler NoUsers: Users {
  fn find(id) { fail NotFound(id:) }
}

@test
fn unknown_users_get_the_guest_greeting() {
  with NoUsers {
    assert greeting_or_guest(1) == "Hello, guest!"
  }
}
```

The std test handlers (`TestConsole`, `TestFileSystem`, `TestHttp`, ...) are listed in each module's generated doc with an example.
