# 8. Effects `[effect]`

Side effects can happen only by calling operations declared with effect, through an effect alias or a capability. A handler holds the implementation, and with provides it.

## 8.1 effect `[effect.decl]`

```emel
effect Logger {
  fn info(msg: String) -> ()
}

effect Clock {
  suspend fn sleep(ms: Int) -> ()
  fn now() -> Instant
}
```

| Kind of operation | Meaning |
|---|---|
| `fn` | When the handler returns a value, the caller continues immediately |
| `suspend fn` | The caller may suspend: other tasks may run until the operation has its result (`[dyn.suspend]`) |

- An operation states the types of its parameters and its return value.
- If an operation can fail, its declaration has `fails`. Without it, the operation does not fail. A handler cannot fail beyond the declared range. As a result, replacing the handler does not change the caller's E.
- An effect can have type parameters (`effect State[S]`). Type parameters are limited to ordinary types. Type arguments cannot be omitted, as in `use State[Int]`. Omitting the type arguments is a compile error (E4008), except in the `uses E` of a type or an enum declaration (`[type.rules]`), and a wrong number of them is a compile error (E3101). A type parameter written only in the fails or uses of a function type would be a set, so it is a compile error (E4009). This holds for a function type in the parameters or the return value of an operation, in the parameters of a handler member, and in the type arguments of the effects after the colon of a handler member. The own `fails S` of an operation or a handler member is accepted as a single error type (7.2), as for fn. In a function type inside a type argument of an effect, omitted fails and uses are empty (as inside declarations in 9.2). However, built-in effects (effects marked `@intrinsic` in the bundled sources; Tasks and Spawn, 11.2, 11.3, and Generator, `[api.std.generator]`) can have set type parameters and type parameters on the operations themselves (`fn start[A](...)`). Writing type parameters on an operation of a user effect is a compile error (E1213; the diagnostic points at the first type parameter). Users cannot write handlers for built-in effects, so no check is needed for handlers that implement polymorphic operations. The type argument of `use State[S]` can be a type parameter of the enclosing fn. Whether an effect is Immediate is determined by the effect's definition and does not depend on its type arguments.
- An effect with type parameters is used only through capabilities and labels. Its capability is made by a named item (`with x = State(0)`, `[effect.with]`) and passed as a value of a capability type (`c: use State[Int]`, `[effect.use]`), for example to the init of a handler, which keeps it in a field (`[effect.handler]`). A label of it fixes its type arguments and is used by name (`effect Hits of State[Int]`, `[effect.label]`). The name of an effect with type parameters is not an element of any R: writing it in a uses clause, in the R of a function type or in an effect set written as a type argument (`Handler[{}, { State[Int] }]`, `[type.fn]`), declaring an effect alias of it (`st <- State[Int]`), binding it with a named item (`with s = State[Int]`, `with tasks = Tasks`, `[effect.with]`), opening a handler member through its name (`E.M(arguments)` as an item of a with or a layer, on the right of `by`, or as an expression in an init), writing it on the right of `by` (`Users by Repo[Int, String]`, `[effect.label]`), and a result type of a function in which a capability set would be its name (`fn f() -> Task[Int]`, `fn g() -> Option[use State[Int]]`, `[type.rules]`) are compile errors (E4306), and an item without a name that would provide it by name — a handler, an item that opens a handler member, an item `X by S` whose X is such an effect (`State[Int] by c`, `[effect.label]`), or an item of a layer — is a compile error (E4109). Where the name itself stands in these places, leaving out its type arguments (`uses { State }`, `with s = State`, `Users by Repo`, `State by c`) is E4306 (or E4109 as the X of `X by S`), not E4008, since writing them would not make it valid; in a capability type (`use State`), also one in a result type, it is E4008. This holds for the effects of std with type parameters (State, and the built-in effects Tasks, Spawn, Queue, Generator and Yield) as for the effects that users declare.
- This is because a call through the name of an effect reaches the innermost handler that provides that name (`[effect.use]`), which the type arguments of the call do not choose, while a capability refers to its own handler and a label has no type parameters. So an R holds the names only of effects without type parameters and of labels, and two names in an R are the same effect when they name the same declaration. The type arguments of an effect appear only in the type of a capability, in the underlying effect of a label, in the effects that a handler or a handler member is declared to implement, and in the `uses E` of a type or an enum declaration (`type Cursor[K](key: K) uses Repo[K]`), which is not a uses clause: it names the effect whose capability the values contain, and puts no name in an R (`[type.rules]`). A capability, a label or a handler of an effect is of it with its type arguments: a capability of `State[String]`, or a label of it, is not one of `State[Int]`.
- A handler that implements an effect with type parameters writes its type arguments (`handler Fixed: State[Int]`). They MAY mention the type parameters of the handler (`handler Memory[S](value: S): State[S]`, `[effect.handler]`).
- An operation cannot have a `uses` clause (op_sig in 17.3; writing one is a compile error (E1211), and the diagnostic points at the range of the uses clause). When the implementation of an operation uses another effect, that effect is a requirement of the handler (requires(H) in 9.4) and is satisfied at the with. As a result, replacing the handler does not change the caller's R. A function type in the declaration of an operation is pure unless written otherwise (9.2), and a user effect cannot have a set type parameter (E4009), so an operation cannot take a function that uses other effects. To use a different capability, provide a different handler at the with. An operation inside `provide` cannot use another effect by name; the setup of the `dyn handler` binds it, and it is a requirement of the handler in the same way (`[effect.dyn-handler]`).
- An effect MAY declare handler members (`handler Open(path: String): ReadFile fails ...`). A handler member is not an operation: it names a handler that every handler of the effect provides. Its parameters are the parameters of that handler's init, and its `fails` is the E of that init. The effects after the colon are the effects that the handler implements, and follow the same rules as the head of a handler (`[effect.handler]`): an effect that a handler cannot implement (a label, a host effect, a host kind, External or a built-in effect) is a compile error (E4003), and listing the same effect twice or two effects that have an operation or a handler member of the same name is a compile error (E4012). A handler member of a built-in effect MAY list a built-in effect (`Semaphore.Permits` opens `Permit`).
- An effect MAY also declare static `handler` members (`handler ReadOnly: ReadFiles`) and dynamic `dyn handler` members (`[suspend] dyn handler Open(path: String) -> ReadFile + WriteFile fails IoError`, `[effect.dyn-handler]`). Both count as handler members for E4003, E4010 and E4012. A static `handler` member takes no parameters, cannot fail, and cannot be declared `suspend`. For a `dyn handler` member without `suspend`, the setup (`[effect.dyn-handler]`) and every `release` block inside its `provide`s MUST satisfy the non-suspending condition below (E4303); opening a `suspend dyn handler` member may suspend, at entry and at exit. Opening a top-level `dyn handler` may suspend at entry if its setup fails the condition, and at exit if a `release` block inside its `provide`s fails it, or if the setup fails it and a `with` that encloses a `provide` may suspend at its end. The end of a `with` that encloses a `provide` counts at entry too, because its items are released there when the setup fails inside it.
- A handler member declared `suspend handler` may suspend when it is opened and when the handler opened is released. The init and the release of a handler that implements a handler member without `suspend` MUST satisfy the same condition as the body of an fn operation below (E4303).
- The body of the implementation of a fn operation (one that is not a suspend fn) MUST satisfy one of the following (E4303). Either one alone guarantees that the body does not suspend.
  - The R of the body is Immediate. A body that calls a suspend fn operation inside the with of a handler that answers on the spot (`fn now() { with InstantClock { clock <- Clock; clock.sleep(1) } ... }`) passes by this condition.
  - The body contains no call that may suspend.
- When the R of the body is not Immediate, E4303 is reported for each call that may suspend, at the position of that call. The search covers the subexpressions of the body, excluding the bodies of anonymous functions. A call inside an anonymous function counts as a call of a function value where that anonymous function is called.
- Whether a call may suspend is determined as follows.
  - A call of an operation (`clock.now()`) is determined by the declaration of the operation. If it is a `suspend fn`, the call may suspend.
  - A call of a function or a function value is determined by the R of the callee's type. If that R is not Immediate, the call may suspend. Calling a closure that captures a capability (`f = || clock.now()`) or an operation taken out as a value (`g = clock.now`) is also a call of a function value.
  - A call of an `@external suspend fn` may suspend.
  - Opening a handler member (`E.M(arguments)` or `x = E.M(arguments)` in a with, `X by E.M(arguments)`, as an item of a layer, or `E.M(arguments)` inside an init, 8.3, 8.4, 8.5, 8.9) is determined by the declaration of the handler member. If it is a `suspend handler`, it may suspend. For a with item (including one expanded from a layer), the end of the with, where the handler opened is released, may suspend too.
  - Opening a handler with a with item may suspend, at the start of the with if its init may suspend, and at the end if its release may. An init or a release may suspend when it satisfies neither of the two conditions above: its R is not Immediate, and it contains a call that may suspend. This includes the items `X by H(...)` and the items of a layer.
  - Opening `Tasks` or `Task.Background` with a with item may suspend at the end of the with, because its release waits for the tasks (`[task.group]`, `[task.background]`). An operation whose R is Immediate can open them, by the first condition.
- If the body contains no call that may suspend, its R is not restricted. The R of `fn now() { clock <- Clock; clock.now() }` contains Clock, which becomes a requirement of the handler. Mixing `now` of the outer Clock and `sleep` inside an inner `with InstantClock` in the same body satisfies neither condition and is a compile error (E4303). Accepting it would require looking, for each call, at the innermost with that provides its effect, which makes the rule heavier, so this is not done. A call through a function is treated as possibly suspending even if that function calls only fn operations (`fn now() { stamp() }`, which calls `fn stamp() -> Instant uses { Clock }`, is a compile error (E4303)). That a function does not suspend is not inferred from its body. The implementations of fn operations in every handler are bound by the same rule, so a call of a fn operation does not suspend whichever handler it reaches.
- An operation that involves waiting (waiting on an `@external suspend fn`, calling a suspend operation) MUST be declared as a suspend fn on the effect side. Otherwise its implementation is a compile error (E4303). This is because the caller can learn whether a call suspends only from the effect's declaration. Only operation declarations of effects carry a mark of whether they suspend. Function signatures (`uses { Http }`) and calls do not.
- An effect declared in source MUST have at least one operation or handler member (E4010). The effects without operations and handler members are the host effects Async and `Io` (`[effect.host]`) and External (`[effect.external]`), which only the compiler declares. Host kinds have none either, and are not effects (`[effect.host-kind]`).

## 8.2 use `[effect.use]`

```emel
fn greet(id: Int) {
  log <- Logger
  users <- Users

  user = users.find(id) |> Option.or_fail(NotFound(id:))
  log.info("hello #{user.name}")
  user
}
```

- `x <- E` is a statement that declares x as an effect alias of E for the rest of the block. It does not make a value. E is an effect without type parameters, or a label; an effect with type parameters is E4306 (`[effect.decl]`). A type annotation cannot be written on it.
- `x.op(arguments)` calls the operation op of the innermost handler that provides E by name at the time the call is evaluated (a named item provides nothing by name, `[effect.with]`), and adds E to the R of the innermost function that contains the call. Inside an anonymous function or a local fn, the withs that enclose the function do not provide E to the call; the side that calls the function provides it.
- `x.op` without a call gives a function value whose R contains E. E is resolved each time the function value is called.
- x can be written as an argument of a call, by position (`f(x)`), with a label (`f(log: x)`), with the label alone (`f(log:)`), or on the left side of `|>` (`x |> f(a)` is `f(x, a)`, 6.7). A call `f(..., x, ...)` means `with h = E { f(..., h, ...) }`, where h is a fresh name and E is what the alias names, an effect or a label (`[effect.with]`). Only the arguments of the call itself are replaced: an x in a call or a function inside an argument belongs to that call or function. The arguments that are aliases of the same effect or of the same label share one h; for the others, the with has one item each. Messages name h by the alias, the first one written when several share it.
- Since the call is in the body of a with, its value cannot hold the capability (E4405, 8.6), and it is not in tail position (6.8).
- x can be written only as the receiver of `x.op(...)` or `x.op`, and as an argument of a call. Writing x anywhere else is a compile error (E4404), which includes an initial value of a loop expression (6.8), and an argument of an item of a with or a layer, of the right of `by`, or of a handler member that is opened. To use the capability that provides E by name there, bind it with `with x = E` (`[effect.with]`). A handler member cannot be opened through x (E4404).
- `use E` is written only as a type (below). Written as an expression, in any form (`x = use E`, `(use E).op(...)`, `use E.op(...)`, `f(use E)`), it is a compile error (E4410; only E4402 when E is a host effect, a host kind or External, 8.10, 8.11). The capability that provides an effect E without type parameters by name is bound with a named item `with x = E` (`[effect.with]`), and keeps referring to the same handler:

```emel
with PrimaryDb() {
  with primary = Db {
    with ReplicaDb() {
      db <- Db
      db.query("...") # ReplicaDb
      primary.execute("...") # PrimaryDb
    }
  }
}
```

- Operations can be called only through an effect alias or a capability value, in the form `log.info(...)`. There is no form that calls them directly by effect name (`Logger.info(...)`).
- Writing an operation of a capability value without calling it, as `log.info`, gives a function value. The capability value is evaluated at that position (`c.op` where c is a capability value resolves at the position where it is written), and the type of the function value contains the capability's effect (as for a closure that captures a capability).
- How a capability is recorded in types and in R is in `[type.rules]`. Whether a call of its operation may suspend (E4303) is decided by its effect.
- An item of a with captures the capabilities in the types of its arguments (`q` in `IntQueueSink(queue: q)`, `c` in `Sources.Open(c, 1)`), as a closure captures those of the values it uses. They are in the R of the with (captures(H), 9.4).
- In an operation body and in release, a capability held in a field is in R as any other capability is (`self.inner.read(max)`, `get(self.inner)`, `with H(inner: self.inner)`), and is left out when requires(H) is made from the R of these bodies (9.4). For whether a call may suspend and whether an R is Immediate (E4302, E4303), each capability set in the type of the field counts as the effects of the capability type or capability-bound type it belongs to, wherever that is in the declared type: a field of type `(use Queue[Int], use E1 + E2)` has a set that counts as `Queue[Int]` and a set that counts as E1 and E2.
- Calling an operation adds the operation's `fails` to E.
- The type of a capability of E is written `use E` (or `use E1 + ... + En`). E is an effect, with its type arguments. A label cannot be written there (E2106, 8.9). `use E` is a type, and can be written wherever a type can.
- A capability value can be passed as an argument, put into a data structure, and returned from a function, as any other value. It cannot leave the with that made it (8.6).
- Only the operations of E can be called on a value of type `use E`, or taken as function values. There is no operation that inspects a capability value: no trait other than Capability is satisfied by `use E`, and `==` is not defined for it.
- `use E` satisfies the built-in trait Capability (10.6). A type parameter with `[C: Capability]` accepts a capability of any effect.
- The type of a capability of several effects is written `use E1 + ... + En`. A capability can be passed to a parameter of type `use F1 + ... + Fm` when every Fi is one of the Ej. Only the operations of the Fi can be called through the parameter. There is no way to recover the other effects from it. Passing a capability that does not have some Fi is a compile error (E4403).
- A property that a type has to guarantee, such as contents that do not change or exclusive access, is expressed by a separate effect that no handler implements together with an effect that breaks the property.
- On a capability c of an effect E that has handler members, `c.M(arguments)` opens the handler member M of the handler that provides c. It can be written only as an item of a with (`c.M(arguments)` or `x = c.M(arguments)`, 8.3), as an item of a layer (8.5), on the right of `by` (`X by c.M(arguments)`, 8.9) and inside an init (8.4).
- On a capability c of an effect E that has a static `handler` member M (`[effect.dyn-handler]`), `c.M` (without parentheses) opens M of the handler that provides c, in a with, a layer, or on the right of `by`. Opening a static `handler` member through an effect alias (`x <- E; x.M`) is E4404, as for other handler members. Inside a `dyn handler`, calls on lexically captured capabilities follow the ordinary rules for capability variables without needing capability-field rules.
- Writing an operation that the capability value's effect does not have is a compile error (E4401). The labels of named arguments are the parameter names in the effect's operation declaration.
- The R of a function that calls an operation through an effect alias of X includes X. Even when the call is written inside a branch, X is in the R of the whole function.
- Calls carry no mark (such as await or `!`) that indicates side effects or suspension. Suspend operations are written in the same form as ordinary calls.
- To let a function use the capability of a specific handler, pass the capability.

```emel
fn copy(from: use Db, to: use Db) {
  to.execute(from.query("..."))
}

with primary = PrimaryDb() {
  with replica = ReplicaDb() {
    copy(replica, primary)
  }
}
```

## 8.3 with `[effect.with]`

```emel
with ConsoleLogger { greet(1) }

with AppTest(), FixedClock { greet(1) }

with (
  PostgresUsers(url: db_url, pool_size: 16, timeout_ms: 5000),
  WorkerKv(binding: kv),
  log = ConsoleLogger,
) {
  run_server()
}
```

- `with H { body }` provides the effects that H implements within the body. Its value is the value of the body.
- The item list of a with MAY be enclosed in parentheses (`with (H1, H2) { body }`), with the same meaning. Inside the parentheses, line breaks continue the list by rule 2 of `[lex.continuation]`. At least one item is required (`with () { ... }` is a syntax error, E1101). A trailing comma is allowed in both forms (`[grammar.expr]`).
- Provided effects are removed from the R of the body. However, as with escape, they are not removed from opaque effect sets (such as the hidden set of a parameter's function type). The R of `fn run(f: fn() -> ()) { with ConsoleLogger { f() } }` remains the effect set of f (7.3).
- To remove an effect precisely in the types as well, write the provided effect out in the function type (`uses { Logger, R }`; the same as `fails Timeout | E` for errors). An effect written out is outside the set variable, so with removes it.

```emel
fn run[R](f: fn() -> () uses { Logger, R }) -> () uses { R } {
  with ConsoleLogger { f() } # R is just R. Logger is removed
}
```
- The requirements of handlers listed in the same with can be satisfied by an item without a name in the same with that provides a different effect. A named item provides nothing by name (below), so it does not satisfy those requirements. A requirement of an item on an effect that the same item provides by name is satisfied by the outer side: for an item of a handler, the effects that the handler implements; for an item `X by S` (8.9), only X. The requirement E of an item `x = E` (below) can also be satisfied by an item without a name in the same with that provides E. A cycle among the requirements of handlers in the same with is a compile error. The capabilities that an item captures (`[effect.use]`) are not among these requirements.
- A with whose body is the rest of its block can be written as a statement, `scoped with H` (`[fn.block]`). The rules of this section hold for it.
- H is a handler or a layer. An item has parentheses when something is made or run for it, also when there are no arguments:
  - A handler that has an init, fields or a release, a built-in handler (marked `@intrinsic` in the bundled sources, such as `Tasks` and `Queue`), a layer and a handler member MUST have parentheses (`PrimaryDb()`, `tasks = Tasks()`, `AppBase()`, `Files.Scratch()`). Leaving them out is a compile error (E4108, or E4104 where an argument is needed). For a built-in handler that has the name of its effect, a named item without parentheses refers to the effect instead (below, `[module.resolution]`).
  - Any other handler, which has only operations and inner handlers, MUST NOT have them (`ConsoleLogger`, `log = ConsoleLogger`, `users = InMemoryRepo[UserId, User]`; E4104). It has no init to call, and the item only provides its effects. Neither does an effect or a label on the right of `by` (`X by Y`, 8.9) or in a named item (`x = E`, `x = L`).
  - A top-level `dyn handler` and a `dyn handler` member MUST have parentheses (`NodeServer(port: 8080)`, `InMemoryFiles()`, `Files.Open("a.txt")`; without them it is E4104 when an argument is needed, and E4108 otherwise), and a static `handler` and a static `handler` member MUST NOT have them (`SystemFiles`, `Sandbox.ReadOnly`, `sb.ReadOnly`; E4104). A `handler` that has an init, fields or a release, and a handler member declared with parentheses, are not static, and keep their parentheses. Binding a static `handler` member (`x = Sandbox.ReadOnly`, `x = sb.ReadOnly`) opens the member and provides its capability, so it is not E4105.
  - The same holds on the right of `by` (8.9) and for the items of a layer (8.5).
- Items that open a handler member (`E.M(arguments)`, `c.M(arguments)`, below) and items `X by S`, which provide an effect or a label X with a source S (8.9), can also be written, and a named item can bind the capability that provides an effect or a label by name (`x = E`, `x = L`, below). When several items without a name are listed with commas, a later one takes precedence for the same effect. A layer is expanded into its items (handlers and handler members) before being listed. A handler or an item that opens a handler member is not even initialized when a later item overrides it (the E of its init is not included in the E of the with). A named item (`x = Item`, below) provides nothing by name, so it is never overridden, and it is always initialized (an item `x = E` has no init).
- The arguments of an item `H(arguments)` are evaluated outside the with, in the order the items are written, before any init runs. The effects provided by the items of the same with cannot be used in the arguments. The E and R of the arguments of a handler that is not overridden are added to the E and R of the with. The arguments of a handler overridden by a later item are not evaluated, and their E and R are not included in the E and R of the with; they are still resolved and type-checked. A layer that takes parameters is written as `L(arguments)` (8.5); its arguments are evaluated outside the with in the same way, once per item even when several items of the layer refer to the same parameter. When every item expanded from the layer is overridden by later items of the same with, the layer's arguments are not evaluated and their E and R are not included in the E and R of the with (they are still resolved and type-checked); if at least one expanded item is not overridden, all of the layer's arguments are evaluated and their E and R are included.
- For a handler with type parameters (`[effect.handler]`), an item determines its type arguments once, at the position of the item, as a call determines the type arguments of a function; the handler is not polymorphic inside the body. They are inferred from the arguments of init, and, for `x = Item`, from how x is used. They MAY be written after the name (`with x = Memory[Int](initial: 0)`, `with users = InMemoryRepo[UserId, User]`). Writing type arguments for a handler without type parameters, or a wrong number of them, is a compile error (E3101). The bounds of the type parameters are checked at the item (E3302).
- Type arguments of an item that are not determined are a compile error (E4107). This is decided when the inference of the enclosing top-level declaration ends: a type argument left as a variable that appears in the type of the declaration is generalized with it (`fn peek() { with x = Blank { x.get() } }`, with `handler Blank[S]: State[S]`, is `∀ S. fn() -> S`), and only one that does not appear there is E4107.
- The type arguments of an item are fixed at the position of the with, outside its body. They cannot contain a capability made inside the body.
- The type arguments of `Tasks` and `Task.Background` can contain the capabilities of the named items written before them in the same with, and not of those written after them (`[task.group]`, `[task.background]`).
- The handlers that the calls inside an anonymous function or a local fn need are passed by the side that calls the function. The withs that enclose the function do not provide them. A capability value that the function captures keeps referring to its handler. This is because the R of these functions is enclosed in their types (9.4) and does not appear in the R of the enclosing function.
- A loop expression (`[fn.loop]`) is not one of these functions. It runs where it is written, its R is part of the R of the enclosing function (9.4), and the withs that enclose it provide its handlers.
- The capability of a named item keeps referring to its handler even if an inner with overrides the same effect.
- The R of main MUST be empty except for what main is given by the host: the host effects Async and `Io` and the host kind ProcessHost (`[effect.host]`). main is the fn named `main` in the entry module. If the entry has no main, `emela run` reports a compile error (E2009). Something named `main` that is not a fn (such as a const) does not count as main. `emela build` MAY produce output even without main. The R MUST be empty even if a uses clause is written. The R of the value of a const is also empty. The same holds for an `@export` fn (`[ext.export]`).
- The return type of main is `()` or `ExitCode` (`[api.std.process]`); another type, other than Never, is W3001 (`[dyn.error]`). This is separate from the rule on R above.
- Each item of a with that opens a handler runs its init and makes a capability. Leaving the with releases it, and the capability ends. An item `x = E` (below) opens no handler and makes no capability.
- An item can be written as `x = Item` (a named item). Within the body, x is bound to the capability of the item (of type `use F`, 8.2), and refers to the handler of that item even when another item of the same with provides the same effect. An item without a name provides its effect by name only. A named item provides nothing by name: the effects that the body uses by name (through the R of a function the body calls, or through an effect alias) are provided by the withs that enclose this with, or by the caller. The rule holds for every item that can be bound: a handler (`x = H`), a handler member (`x = E.M(...)`, `x = c.M(...)`), and an effect or a label (`x = E`, `x = L`). To provide an effect by name, the item is written without a name. Two items of one with that bind the same name (`with x = A, x = B { ... }`) are a compile error (E2109). A with inside the body MAY bind the name again.
- An item without a name MUST NOT provide an effect with type parameters (E4109, `[effect.decl]`): `with State(0) { ... }`, `with Tasks() { ... }` and `with State[Int] by c { ... }` are compile errors. Such an effect is opened as a named item (`with count = State(0)`, `with tasks = Tasks()`), and its capability is passed to what uses it. The rule holds for a handler that implements several effects when one of them has type parameters, for an item that opens a handler member whose effects(M) include one, and for an item `X by S` whose X is an effect with type parameters (`[effect.label]`).
- `E.M(arguments)`, where E is an effect and M one of its handler members, can be written as an item, without a name or as `x = E.M(arguments)`. It calls the init of M of the innermost handler that provides E by name at that position. `c.M(arguments)`, where c is a capability of E, calls the init of M of the handler that provides c. The arguments are treated as for `H(arguments)`. The item requires E (or c), not the requirements of the inner handler. Both forms can also be written on the right of `by`, where the handler opened serves the left side (`X by E.M(arguments)`, 8.9).
- An item that opens a handler member M provides the effects after the colon of the declaration of M (`[effect.decl]`). Without a name, it provides them by name as an item of a handler does: it takes part in the precedence among the items without a name, and it can meet the requirements of the other items of the same with.
- An item can be written as `x = E`, where E is an effect without type parameters, or a label; an effect with type parameters is E4306 (`[effect.decl]`). It binds x to the capability that provides E by name at the item: an item without a name of the same with that provides E, as for the requirements of the other items, or else the innermost with outside this with that provides E by name, or, if the same function has no such with, the one passed from the caller. The item opens no handler: it runs no init and no release, and the capability ends with the with that made it.
- The item `x = E` gives that capability a new identity, x. Types and R tell identities apart (`[type.rules]`): calling an operation through x adds x to R, and this with removes x from the R of the body. x keeps referring to that capability even if a with inside the body provides E again by name, and x cannot leave this with (E4405, 8.6), although the capability lives longer. A capability can have several identities: the one that the item that opens it makes, and one for each item `x = E` that binds it.
- The item `x = E` requires E. As every named item, it provides nothing by name, it is never overridden, and it does not satisfy the requirements of the other items of the same with. For a label L of E, x is a capability of the underlying effect E (`use E`, 8.9): a label has no capability type. E cannot be a host effect (Async, `Io`), a host kind or External (E4402, 8.10, 8.11). An effect or a label written as an item on its own is a compile error (E2106, 8.9).
- A built-in handler that has the name of its effect (`[module.resolution]`) is a handler in a named item when it is written with parentheses (`Tasks()`, `Queue(capacity: 100)`, `State(0)`, `Semaphore(permits: 1)`, `Generator(...)`), and the effect when it is written without them: `with sem = Semaphore` binds Semaphore, while Tasks, Queue, State and Generator have type parameters and are E4306 (`[effect.decl]`).

```emel
fn audit(log: use Logger, msg: String) {
  log.info("audit: #{msg}")
}

fn handle(msg: String) uses { Logger } {
  with log = Logger {
    log.info(msg)
    audit(log, msg)
  }
}
```

- A layer cannot be bound (`with x = AppBase()` is a compile error, E4105), since it provides more than one effect.
- An item `X by S` cannot be bound to a name (`x = L by H`, E1101): a handler that is used through a capability is opened as `x = H`, and an effect or a label that is already provided by name is bound as `x = E` or `x = L`.
- A handler that implements several effects provides all of them. Its init and release run once.

```emel
with primary = PrimaryDb() {
  with replica = ReplicaDb() {
    replica.query("...") # ReplicaDb
    primary.execute("...") # PrimaryDb
  }
}
```

## 8.4 handler `[effect.handler]`

```emel
handler ConsoleLogger: Logger {
  fn info(msg) { console_log(msg) }
}

handler PostgresUsers(conn: Connection): Users {
  init {
    config <- Config
    Self(conn: pg_connect(config.db_url()))
  }

  release {
    pg_close(self.conn)
  }

  fn find(id) { ... self.conn ... }
}

handler SystemClock: Clock {
  fn sleep(ms) { sleep_milliseconds(ms) }
  fn now() { date_now() }
}
```

- A handler is written as `handler Name: Effect`. The colon means that the left side satisfies the right side (the same as `[A: Ord]`, `trait Ord: Eq`, and `impl User: Show` (10.2)). Writing `handler H implements E` is a compile error (E1403), and the diagnostic shows the form `handler H: E`. The diagnostic points at the `implements` token.
- A handler is a declaration, and it implements each operation of the effects after its colon exactly once (`handler SystemTx(conn: Connection): Query + Execute`). All of them share the same `self`. Listing two effects that have an operation or a handler member of the same name is a compile error (E4012). Listing the same effect twice is a compile error (E4012). The types of an operation's parameters and return value are determined by the effect's declaration. The return type is not written. A parameter is a pattern, as a parameter of an anonymous function is (6.1), and its type can be written after it. A written type MUST be the type that the declaration gives (E3001). The labels of named arguments in a call are the parameter names of the effect's declaration (8.2), not those of the handler. The number of parameters MUST be the same as in the declaration; an operation written with `by` (below) has none. A missing operation is a compile error (E4001, which lists all missing operations), implementing the same operation twice is a compile error (E4002), and a different number of parameters is a compile error (E3101). Implementing an operation that the effect does not have is a compile error (E2102).
- The value of the body of an operation is its result. `suspend` is written only in a declaration without a body: an operation or a handler member of an effect, or an external function. So the implementation is written `fn` for a suspend fn too; whether its body may suspend follows from the declaration (8.1). An implementation written `suspend fn` is a compile error (E4017).
- The E of an operation's body MUST be contained in the `fails` of the operation's declaration. requires(H) is defined in 9.4 from the Rs of init, release, and the operation bodies, after the External of the module of H (`[effect.external]`) is removed from each.
- A handler with state declares fields after its name. Fields are referenced through `self`, as in `self.conn`.
- A handler MAY declare type parameters after its name, before its fields (`handler Memory[S](value: S): State[S]`). Type parameters are limited to ordinary types. A type parameter that appears only in the fails or uses of a function type would be a set, so it is a compile error (E4009). A type parameter MAY have bounds (`[K: Eq]`), and the functions of the bounds can be called in the handler. The type arguments are determined at each item of a with, a layer, or the right of `by` (`[effect.with]`, `[effect.layer]`, `[effect.label]`).
- Each type parameter of a handler MUST appear in the effects after its colon, in the type of a field, or in the type of a parameter of its init (E4013). A type parameter that appears only in the bodies of init, release or the operations, or nowhere, is an error: the type of a handler cannot be written in a type position, so such a parameter would tell nothing apart.
- The type parameters of a handler are visible in its fields, in the effects after its colon, and in its init, release, operations (their parameters and bodies) and inner handlers.
- The type of a handler value with type parameters is the handler applied to them (`self: Memory[S]`). init returns a value of that type: inside the init of `Memory[S]`, `Self(value: 1)` does not have the type `Memory[S]` and is a type mismatch (E3001).
- An inner handler cannot declare type parameters (E1213). It can use the type parameters of its outer handler.
- `init` runs once when entering the with and returns the handler value. It is required for a handler with fields (E4006). A handler without fields can also have init and release. The init of a handler without fields returns the value `Self` for a handler without parentheses, and `Self()` for `handler H()`. self cannot be used inside init (because the value has not been made yet). In the operations of a handler without state, self is still the handler value and its type is the handler type (`ConsoleLogger`), as in a handler with state. It has no fields to access (E3106).
- A handler value can be made only inside that handler's init. If it could be made outside, init and release could be skipped. Making it outside, by the name of the handler or by `Self`, is a compile error (E4005). The inside of an anonymous function inside init counts as inside init. A record update (`H(n: 1, ..self)`) also makes a value, so it cannot be written in an operation body.
- Inside the init of a handler, its value is constructed as `Self(...)`, with the fields of the handler as the arguments (`Self(conn: ...)`; `Self` for a handler without parentheses, `Self()` for `handler H()`). It does not run init. `Self(...)` takes no `..` (E2111), is not a constructor pattern, and does not construct types in traits and impls.
- The name of a handler does not stand for its value. It is written to open the handler, as an item of a with or a layer or on the right of `by` (`[effect.with]`, `[effect.layer]`, `[effect.label]`), and to refer to its declaration. The following uses of the name of a handler, an inner handler included, are compile errors:
  - a constructor or a record update inside the init of the handler (`PostgresUsers(conn: ...)`, `ConsoleLogger`, `H()`, `Counter(n: 2, ..a)`): E4014. The value is written with `Self`, and in place of a record update every field is listed in `Self(...)` (`Self(n: 2, m: a.m)`).
  - a constructor pattern that names the handler, wherever it is written (`Counter(n:)`, `Counter(..)`, `H()`, `Plain`): E4015. The fields are read with `.` instead (`self.n`).
- The effect aliases inside `init` are the requirements of the handler (`config <- Config`). There is no syntax for writing requirements in the handler's header.
- `init` MAY take parameters (`init(url: String) { ... }`). Their types MUST be written. Arguments are passed by writing `H(url: ...)` as an item of a with or a layer, or on the right side of `by` (`[effect.with]`, `[effect.layer]`, `[effect.label]`). A handler whose init takes no parameters is opened as `H()`; giving it an argument is a compile error (E4104). A handler that has no init, fields or release is opened as `H`. Neither depends on whether its declaration has parentheses (`handler H(): E`).
- A field of a handler can have the type `use E`. The capability it holds outlives the handler: it comes from an argument of init, which is evaluated outside the with (`[effect.with]`), from a requirement of the init, or from a handler member that the init opens.
- The set of a field of a capability type or a capability-bound type (9.4) is decided when an item of a with runs the init.
- A parameter of type `use E` of an operation is decided at each call and is an unknown set in the implementation; it cannot be stored in a field or in State.
- In an init, the fields given to `Self(...)` MUST NOT record a capability made by a with inside the init, an identity that such a with makes (`x = E`, `[effect.with]`), or the name of an effect that a with inside the init provides by name (E4405). The capabilities received as arguments of init, and the handlers opened by the init outside such a with, can be stored.
- The result type of an operation MUST NOT contain a capability type, or a capability-bound type of another effect (E4406). The result type of an operation of E can contain a capability-bound type of E itself (`start` of Tasks returns `Task[A]`); the value records the capability the operation is called on, or the name E when it is called through the name of E, an effect without type parameters (9.4).
- `self` in an operation body and in release is the capability of the handler, with the added power of reading the fields. It can be passed to a parameter of type `use E`. A closure that captures `self` has the capability in its R.
- A handler of an effect with handler members implements each of them with an inner handler of the same name (`handler Open(handle: Handle, path: String): ReadFile { ... }`). The parentheses after the name declare its fields, and its init MUST take the parameters of the handler member, with the same names and types. A missing handler member is E4001, as for an operation. If the handler member is not a `suspend handler`, the init and the release of the inner handler are checked as the body of an fn operation (E4303, 8.1).
- The requirements of an inner handler (requires(H), 9.4) are requirements of the outer handler, and are provided where the outer handler is provided.
- An inner handler cannot be referred to by name outside its outer handler, and cannot refer to the `self` of its outer handler.
- Inside an init, a handler member can be written as an expression. `E.M(arguments)` runs the init of the handler member M of the innermost handler that provides E by name, and `c.M(arguments)`, where c is a capability of E, runs that of the handler that provides c. Its value is the capability of the handler opened. The handler opened lives as long as the handler whose init opened it: it is released after that handler's release, in the reverse order of opening. If the init fails, the handlers it opened so far are released in reverse order. A handler opened through a handler that a with inside the init opens, by an item with a name or without, or through an identity that such a with makes (`x = E`, `[effect.with]`), does not outlive that with: it is released at the end of that with, before the release of the handler that provides it, in the reverse order of opening. A handler member of the handler's own effect refers to the outer handler.
- `H(...)` at a with is a call of init, not a construction of the handler value. The handler value is constructed only by `Self(...)` inside init (E4005, E4014).
- `release` runs once when leaving the with. It runs however the with ends: normal completion, error, defect, or interruption. It does not run, or is cut off, only in the cases listed in `[dyn.with]`.
- The E of release MUST be empty (E4007, reported for each expression that can raise an error). Cleanup that can fail escapes inside release or turns the failure into a defect with panic. The value of release is discarded, so its type does not matter. release MAY call suspend operations (it is not interrupted; 11.5), but it MUST NOT use a capability of Yield (`[api.std.generator]`, E4016): neither its R nor the capabilities in the fields that it uses can have one. A generator made inside the release gives its body a capability of its own, which the body can use. An operation of another effect that the release calls is checked as any other call, by its own R, so a handler of that effect can yield (`[api.std.generator]`). release is not a fn operation, so the E4303 check does not apply to it.

```emel
handler ConsoleLogger: Logger {
  fn info by console_log
}

handler LoggingRepo(inner: use Repo): Repo {
  init(inner: use Repo) { Self(inner: inner) }

  fn query by self.inner.query

  fn get(id) {
    log <- Logger
    log.info("get #{id}")
    self.inner.get(id)
  }
}

handler LoggingTcp(inner: use Tcp): Tcp {
  init(inner: use Tcp) { Self(inner: inner) }

  fn read by self.inner.read
  fn write by self.inner.write
}
```

- An operation of a handler or of an inner handler MAY be written `fn name by e`, without parameters and a body: it delegates to e. Let p1, ..., pn be the parameters of the operation's declaration. The body is one call with e as the callee, in the three forms of `[trait.impl]` (a method reference, an operation and a function value), with p1, ..., pn as the arguments; an operation has no `self` parameter, so a method reference also passes all of them. In e, `self` is the capability of the handler, as in an operation body, and in an inner handler it is the inner handler. e is evaluated each time the operation is called.
- The body of a method reference or of an operation is checked as that call (E3101, E3001). For a function value, e is checked with the expected type `fn(P1, ..., Pn) -> T fails E uses R` given by the operation's declaration, where R is left unconstrained: the parameter and result types of e MUST be those types (E3001, also for another number of parameters), its E only needs to be contained in E, and its R is not limited by the expected type.
- The E and the R of the call and of the evaluation of e are those of the operation body. So delegating to an operation of a capability held in a field (`fn query by self.inner.query`) calls it through `self` and adds nothing to requires(H) (9.4), and the E4303 check applies to the delegation of an fn operation.
- The following forms are deprecated. Each is accepted with a warning, and the next minor version removes it. A `dyn handler` (`[effect.dyn-handler]`) is written instead, except where the item says otherwise.
  - a top-level handler with fields, an init or a release (W4004)
  - a top-level handler with empty parentheses and no init or release (`handler Empty(): Log`, W4004). It is opened without parentheses, so it is written `handler Empty: Log`, not as a `dyn handler`
  - a handler member declared with parentheses in an effect (`handler Open(path: String): ReadFile`, W4004). The inner handlers that implement it are not reported, because the declaration of the member decides their form
  - a handler member written as an expression in an init (W4005)
- W4003 is reported at each use by name of an effect in an operation body of a handler declared with `handler`, in an inner handler of it at any depth (its init, its operation bodies and its release) and in an operation body of a static `handler` member of it, other than the effects that a with inside the body provides, the host effects, the host kinds and the External of the module. The init and the release of the top-level handler itself are not reported, and a use in a `dyn handler` member is E4301 (`[effect.dyn-handler]`). The use still reaches the handler that provides the effect at the with that opens the top-level handler, and is in requires(H). A `dyn handler` binds the effect before `provide` instead (`[effect.dyn-handler]`).

### 8.4.1 Dynamic handlers `[effect.dyn-handler]`

A `dyn handler` separates lifecycle-bearing providers (parameters, setup, optional `release`) from static `handler`s, which have no parameters, fields, init or release, both at the top level and as members of an `effect`. A `dyn handler` is a handler, and a static `handler` member and a `dyn handler` member are handler members: the rules on handlers and handler members in the other sections apply to them, with the parameters and the setup (below) of a `dyn handler` in place of the parameters and the body of an init, except where this section says otherwise. A `dyn handler` has no fields, and no handler value is constructed with `Self(...)`.

```emel
effect Files {
  suspend dyn handler Open(path: String) -> ReadFile + WriteFile fails IoError
}

handler SystemFiles: Files {
  dyn handler Open(path) {
    fd = sys_open(path)
    provide {
      fn read(max) { sys_read(fd, max) }
      fn write(chunk) { sys_write(fd, chunk) }
      release { sys_close(fd) escape { _ -> () } }
    }
  }
}

dyn handler NodeServer(port: Int) -> Server fails BindError {
  srv = sys_listen(port)
  provide {
    fn accept() { sys_accept(srv) }
    release { sys_close_server(srv) escape { _ -> () } }
  }
}

dyn handler LoggedFiles() -> Files {
  with log = Logger {
    provide {
      dyn handler Open(path) {
        log.info("open #{path}")
        fd = sys_open(path)
        provide {
          fn read(max) { sys_read(fd, max) }
          fn write(chunk) { sys_write(fd, chunk) }
          release { sys_close(fd) escape { _ -> () } }
        }
      }
    }
  }
}
```

- A top-level `dyn handler` is written `dyn handler Name[TypeParams](params) -> Effect1 + ... + EffectN [fails ErrorSet] { body }`. Empty parentheses (`()`) are required when it takes no parameters. Type parameters follow the rules of `[effect.handler]` (E4009, E4013: each MUST appear in the implemented effects or parameter types). A bodyless top-level `dyn handler` is allowed only with `@intrinsic` in the bundled sources (E1101 elsewhere). The built-in handlers, and the handler members of the built-in effects, are declared in this form.
- An `effect` MAY declare static `handler` members (`handler ReadOnly: ReadFiles`) and dynamic `dyn handler` members (`[suspend] dyn handler Open(path: String) -> ReadFile + WriteFile [fails IoError]`). Writing `suspend` on a top-level `dyn handler` or on an implementation is a compile error (E4017).
- Inside a `handler` or `provide { ... }`, a static `handler` member is implemented as `handler M { ... }` (omitting `: E`), and a `dyn handler` member is implemented as `dyn handler M(pat_params) { ... }` (omitting `-> E` and `fails`). Member implementations cannot declare type parameters of their own (E1213). A parameter of the implementation of a `dyn handler` member is a pattern, as a parameter of an operation's implementation is, and its type can be left out, since the member's declaration gives it. In a function type written there, an omitted `fails` or `uses` is taken from that declaration (`[type.fn]`): with `dyn handler Open(f: fn() -> String fails IoError) -> ReadFile`, `dyn handler Open(f: fn() -> String) { ... }` means the same as `dyn handler Open(f) { ... }`. The labels of named arguments at an item that opens the member are the parameter names of the `effect`'s declaration. Parameter count mismatch is E3101, written parameter type mismatch is E3001, and implementing a static member as `dyn handler` or a `dyn handler` member as static `handler` is E4011.
- Neither a `dyn handler` (top-level or member) nor a static `handler` member can be called as an expression outside `with`, `layer`, or the right of `by` (E4106).
- **Provide positions.** The provide positions of a `dyn handler` body are:
  - the last expression of the body,
  - the last expression of each branch of an `if` or a `match` in a provide position,
  - the last expression of the body of a `with` in a provide position,
  - the last expression of the rest and of the `instead` block of an `ensure` statement whose block is in a provide position (`[fn.ensure]`),
  - the last expression of a block expression in a provide position.
- A provide position that is an `if`, a `match`, a `with` or a block expression is checked at the provide positions inside it. Every other provide position MUST be a `provide { ... }` expression or an expression of type Never. A `provide` outside a `dyn handler` body or outside a provide position is a compile error (E4018), and a provide position that is none of these is a compile error (E4019). An `if` without `else` in a provide position is E4019, because its missing branch is `()` (`[fn.if]`). The target and arms of `escape`, the right-hand side of `&&` and `||`, anonymous functions, local `fn`s, `loop` expressions, and `fn` / `release` / static `handler` member bodies inside a `provide` are not provide positions. A nested `dyn handler` member inside a `provide` starts its own provide positions.
- **Setup.** The setup of a `dyn handler` is its whole body except the `provide` expressions. It includes the paths that end with an expression of type Never and reach no `provide`, and the `with`s that enclose a `provide`, with the releases of their items. Its E and its R are those of the body with each `provide` taken as an expression of type Never with empty E and R.
- **`provide { ... }` and `release`.** A `provide { ... }` implements every operation and member of the effects after `->` of the enclosing `dyn handler` exactly once (E4001, E4002, E2102), and MAY contain at most one `release { ... }` block (E4020). Operations, nested members, and `release` lexically capture parameters, local bindings, capabilities from `with` items enclosing the `provide`, and outer `dyn handler` bindings. Different branches MAY provide different `provide { ... }` blocks.
- The `E` of `release` MUST be empty (E4007), and `release` MUST NOT use a capability of `Yield` (E4016). `release` MAY suspend, is not interrupted (`[task.interrupt]`), and follows `[dyn.with]` and `[dyn.defect]`.
- **`self` and capability-bound types.** Inside the operation bodies and the `release` of a `provide { ... }`, `self` follows the rules of `self` in a `handler` without fields (`[effect.handler]`). Writing `self` in the setup is E2108, also in the setup of a nested `dyn handler M`. In the operation bodies of a nested `handler M`, and in the operation bodies and the `release` of the `provide { ... }` of a nested `dyn handler M`, `self` is the inner handler. The outer `self` cannot be used anywhere in a nested member. A value of a capability-bound type of `E` (`[type.rules]`, E4407) can be constructed only where `self` can be used (and in anonymous functions inside it), not in the setup.
- **`by` delegation.** In `fn name by e` inside `provide { ... }` or a static `handler`, captured capabilities (`fn query by inner.query`) and captured values (`fn find by conn.find_user`) follow the ordinary rules of `[effect.handler]` without any handler-field special case.
- **Effects used by name.** An operation inside `provide { ... }` is a closure: what it takes from outside is the values and the capabilities that it captures. Its body MUST NOT use an effect by name (E4301), directly (`log <- Logger`, `Files.Open(path)` as an item of a with), through a function that has the effect in its R, or by opening a handler that requires it, other than the effects that a with inside the body provides. The same holds for the setup, the operations and the `release` of a member implementation inside `provide { ... }`, and of a `dyn handler` member implemented directly in a `handler`. The callers of an operation and the withs that open a member cannot be asked for an effect, because neither declaration has a uses clause (`[effect.decl]`). The host effects, the host kinds and the External of the module are used as in any other body: the host is their only provider, so they are bound without being written, the first two at the with that opens the handler (they are in requires(H)) and External by the declaration of the handler (`[effect.external]`).
- The setup and the `release` of a top-level `dyn handler` MAY use effects by name. An unnamed `with` that encloses them provides its effects to them, and not to the operations inside `provide`. The others are in requires(H) (`[type.rules]`). In a `dyn handler` member too, an unnamed `with` in its setup provides its effects to the rest of the setup inside it and to the `release`, and not to the operations.
- To use an effect that the handler requires in its operations, bind it in the setup with a named item (`with log = Logger { provide { ... } }`, `[effect.with]`) and call the captured capability (`log.info(...)`). To call a function that has the effect in its R, or to open a handler that requires it, provide the capability by name to that call or with (`with Logger by log { audit(id) }`, `[effect.label]`).
- An effect with type parameters is not used by name in the setup or the `release` either (E4306), nor provided by name to them by an item without a name (E4109, `[effect.decl]`). A `dyn handler` that uses one takes its capability as a parameter (`dyn handler TestConsole(out: use State[List[String]], err: use State[List[String]]) -> Console`), or opens a handler of it as a named item of a with that encloses the `provide` (`with count = State(0) { provide { ... } }`). The operations, the members and the `release` capture the capability.
- A member implementation captures what the top-level `dyn handler` bound in its setup. A named item in the setup of the member itself (`with log = Logger { ... }`) uses the effect by name, so it is E4301. A static `handler` has no setup, so a handler whose `dyn handler` member needs an effect is written as a `dyn handler`, with empty parentheses when it has no parameters (`LoggedFiles` in the example).
- **Errors `E`.** For a `dyn handler` member declaration in an `effect`, or a bodyless `@intrinsic` top-level `dyn handler`, omitting `fails` declares empty `E`. For a top-level `dyn handler` with a body, `fails` is optional: omitting it infers the `E` of the setup (reporting W3003 on a `pub dyn handler` when inferred `E` is non-empty, `[module.pub-signature]`); writing `fails Err` (including `fails {}`) requires the `E` of the setup to be contained in `Err` (E3201) and makes `Err` the `E` of opening the `dyn handler`. The `E` of the setup of a member implementation MUST be contained in the `fails` of the member's declaration (E3201).
- **Tasks.** When a `Tasks` `with` inside a `dyn handler` encloses a `provide`, the body of the group is the body of the outer `with` that opened the `dyn handler`, and the rules of `[task.group]` apply to it as they are. A task failure unwinds that outer body from its next suspension point, and neither an `escape` nor an `Exit.attempt` in it receives the failure. The item ends with the failure, also when the outer body ends with a value. An operation that calls `start` after a task has failed raises the defect of a closed group at the call of the operation. The `release` inside the `provide` runs before the release of the group, and a `join` in it on a task that failed or was interrupted ends that `release` (`[task.cause]`). A handler opened by a `with` that encloses the `with` of the group is released after all the tasks have unwound, so what the tasks use is opened there.

## 8.5 layer `[effect.layer]`

```emel
layer AppBase {
  EnvConfig
  ConsoleLogger
  SystemClock
}

layer AppLive(db_url: String, kv: String) {
  AppBase()
  PostgresUsers(url: db_url)
  WorkerKv(binding: kv)
}

fn main() {
  url = read_db_url()
  with AppLive(db_url: url, kv: "cache") { run_server() }
}
```

- A layer is a declaration that bundles items to be opened together when the layer is opened in a with or in another layer. It lists handlers, handler members (`E.M(arguments)`, or `c.M(arguments)` through a capability parameter of the layer), or other layers. Which of them have parentheses is decided as for an item of a with (`[effect.with]`). Named items (`x = Item`), items `X by S` (8.9) and items that open a handler member of a label (`L.M(...)`) cannot be written in a layer. Every item of a layer is an item without a name, so an item that provides an effect with type parameters is a compile error (E4109, `[effect.with]`). A layer that needs such an effect takes its capability as a parameter and passes it to its items (`layer App(users: use Repo[Int, String]) { RepoDirectory(users:) }`).
- A layer MAY declare parameters after its name (`layer AppLive(db_url: String, kv: String) { ... }`). Each parameter MUST have a concrete type (E3006); duplicate parameter names are a compile error (E2109). Empty parentheses (`layer AppBase() { ... }`) are allowed and mean the same as omitting them. A layer with parameters MUST be given arguments when written as an item of a with or of another layer (E4104). A layer without parameters is opened as `AppBase()`, whether or not its declaration has parentheses; giving it an argument is a compile error (E4104). Arguments are passed as in a function call (`[fn.args]`), and a trailing `..` in the arguments is a compile error (E2111). A parameter MAY have a capability type (`use E`) or a capability-bound type, giving the layer a capability set parameter decided at each with or nested layer where the layer is opened (`[type.rules]`).
- The order of the list has no meaning. The compiler determines the initialization order from requires(H) (9.4) and `{ E }` or `{ c }` for handler member items, and release runs in the reverse order. This is because effects used by operation bodies and release are also provided by handlers initialized earlier (14.2). Where the requirements do not determine the order, the written order is kept.
- The arguments of an item of a layer (`H(arguments)`, `E.M(arguments)`, `c.M(arguments)`, or a nested layer `L(arguments)`) are limited to pure expressions (E and R are empty), as for the right-hand side of a const (`[data.const]`): `fail` cannot be written, and function calls and references to the layer's parameters (including pure expressions combining them) can. The order of the items has no meaning, so arguments with E or R would have no defined order of evaluation. To pass a value that is not pure, take it as a parameter of the layer, or list the handler after the layer in the with (`with AppBase(), WorkerKv(binding: name) { ... }`).
- A handler member item in a layer (`E.M(arguments)` or `c.M(arguments)`) provides `effects(M)` by name and requires `{ E }` or `{ c }`, as an unbound handler member item does in a with (`[effect.with]`). Because a layer is expanded into its items in a with, `E.M(arguments)` opens M of the innermost handler that provides E by name at that with (including an item from the same layer, another layer, or a later item that overrides the layer's provider of E), and `c.M(arguments)` opens M of the handler that provides the capability passed for c.
- A top-level `dyn handler` (`H(arguments)`) and a static `handler` member (`E.M` or `c.M`, without parentheses) can be listed as items of a layer under the same rules (`[effect.dyn-handler]`).
- The type arguments of a handler with type parameters listed in a layer are determined from the arguments of its init (including references to the layer's parameters). If they are not, they MUST be written after the name of the handler; otherwise it is a compile error (E4107). A layer has no body to infer them from.
- A layer in which two items (handlers or handler members) provide the same effect is a compile error (E4102), and layers that include each other are a compile error (E4103). The error is reported only once, at the layer declaration.
  - E4102 is reported at the position of the member that brought in the second provider. Listing the same handler or handler member twice is also E4102.
- A handler that implements several effects, or a handler member whose declaration lists several effects, counts as providing each of them for E4102.
  - E4103 is reported once, at the position of the layer defined first in the cycle.
  - A cycle in item requirements (E4101) is reported at the position of the layer member.
  - Duplication and cycles that occur only within a nested layer are reported in the inner layer and are not repeated in the outer layer. In a with, too, cycles that occur only within one layer are not reported.
- A requirement not satisfied within the layer is not a compile error and remains in the R of the with (the same as requires(H) in 8.3). So do the capabilities that its items capture (`[effect.use]`). The R MUST be empty in main and tests, so it becomes a compile error there. A layer that receives some of its requirements from outside can be written.
- To replace only some items, list them after the layer, as in `with AppTest(), FixedClock { ... }`.

## 8.6 Capabilities must not leak `[effect.escape]`

A capability cannot leak.

```emel
fn make_greeter() {
  with log = ConsoleLogger {
    || log.info("hi") # E4405: the R of the closure contains log, which leaves the with
  }
}
```

- If the type of the value of a with body, or the R of the with, contains a capability made by that with, or an identity that it makes (`x = E`, `[effect.with]`), it is a compile error (E4405).
- A with that provides E by name counts the name E in types as its own capability.
- A function provides E by name to an argument when the R of the function type of that parameter has E written out and the R of the function does not have E (`f` of `run[R](f: fn() -> () uses { Logger, R })`, `[effect.with]`). At a call of such a function, if the result type of the function passed to that parameter contains the name E, it is a compile error (E4405). A hidden set variable does not write E out, so it does not provide E by name.
- A type fixed outside the with (the type argument of an outer `State`, the parameter types of an operation of a handler provided outside) cannot contain the capability, so other paths out do not type check. They are reported as E4405 too, at the place where the capability enters the type fixed outside.
- An error cannot hold a capability (E4411, `[error.decl]`), so no capability leaves in an error.
- A closure that is used up inside the with (`List.map(names, |n| log.info(n))`) is fine.
- An effect alias (8.2) is not a capability. A closure that captures it has E in its R, which the caller provides.
- An effect alias written as an argument of a call is bound by a with around that call (8.2), so the capability cannot leave the call.

```emel
fn hold(log: use Logger) { || log.info("late") }

fn make() uses { Logger } {
  log <- Logger
  hold(log) # E4405: the R of the closure contains the capability, which leaves the call
}
```

- Inside a `dyn handler`, capabilities made by a `with` that encloses a `provide` MAY be captured by the operations, nested members, and `release` of that `provide` (those `with`s end after the outer `with` body, `[effect.dyn-handler]`). Capabilities made by a `with` that closed before a `provide` remain E4405.

## 8.7 Async `[effect.async]`

- Async is a host effect (`[effect.host]`) that represents "being resumed later". The rules of `[effect.host]` apply: only the host provides it, `handler H: Async` is a compile error (E4003), and `use Async` is a compile error (E4402).
- Only an `@external suspend fn` (`[ext.call]`) requires Async, and only calling what requires Async adds it to the requirements of a handler. SystemClock waits on an external function, so Async remains in the R of `with SystemClock { ... }`.
- A handler that answers on the spot (such as a handler `InstantClock` whose `sleep` returns at once) does not require Async. `with InstantClock { ... }` does not actually suspend, and Async does not appear in the types either.
- A set that has Async has `Io` too (`[effect.host-access]`).
- The constraint Immediate, which requires that something does not suspend, is defined in 9.5.

## 8.8 State `[effect.state]`

Mutable state is represented by State, an effect in the bundled core. A state is opened by the built-in handler State as an item of a with, and lives until the end of that with. Values themselves stay immutable.

```emel
pub effect State[S] {
  fn get() -> S
  fn set(value: S) -> ()
  fn update(f: fn(S) -> S) -> ()
}

@intrinsic
pub dyn handler State[S](initial: S) -> State[S]
```

```emel
fn bump(c: use State[Int]) {
  c.update(|n| n + 1)
}

fn counts() -> (Int, Int) {
  with hits = State(0), misses = State(0) {
    bump(hits)
    bump(hits)
    bump(misses)
    (hits.get(), misses.get())
  }
}
```

- `with x = State(initial) { body }` opens a new state whose value is initial, and binds x to its capability (`use State[S]`). The value of the with is the value of the body; the body reads the state at the end with `get` when it needs it. State has a type parameter, so an item `State(initial)` without a name, in a with or a layer, is a compile error (E4109, `[effect.decl]`).
- State is a built-in handler with the name of its effect (`[module.resolution]`). Its type argument is determined as for any handler with type parameters (`[effect.with]`, `[effect.label]`): from initial, from how x is used, or, in an item `X by State(0)`, from the underlying effect of the label X (`Hits by State(0)`). It can be a named item of a with and the right of `by`.
- The state ends at the end of the with. Its release does nothing. When the body fails, the state is discarded and only the error propagates. To also get the state at the point of failure, escape inside the body and turn the error into a value.
- Even if the body suspends, the state carries over after it resumes.
- A State is a mutable container (14.6). dbg shows the capability as `<state>`.
- The function passed to update is pure, because it is a function type inside an operation declaration (9.2). Therefore update runs atomically, and even when the state is shared between fibers, intermediate states are not visible (11.1).
- To have two states of the same type, open each as a named item and pass its capability (`bump(hits)` above), or plug them into two labels of State (`effect Hits of State[Int]`, 8.9).
- A handler that uses state takes the capability of a State as an argument of init and keeps it in a field. Calling its operations through `self` does not add State to requires(H); the capability enters captures(H) at the with (`[effect.use]`, `[type.rules]`). The test handlers of std take this form. The bundled TestConsole's `print_line` appends lines to the end of the state `out`, and `print_error_line` to the end of the state `err`, in the order they are written. TestClock runs on virtual time kept in the state `now`. `sleep` really waits, and when no fiber can make progress and no host work is pending, it advances the time in the state to the earliest scheduled wake-up time and wakes that fiber. Fibers wake in order of their scheduled times, and fibers with the same time wake in the order they called sleep. With a single fiber, the result is the same as sleep advancing the time and continuing directly. In a with whose R is Immediate, the time advances when no code inside the with can run. The wait is for the runtime, not for the host, so TestClock has no requirements beyond its captured capability `now`. A negative `ms` is treated as 0 (the same applies to SystemClock). In TestClock, the scheduled wake-up time of `sleep(0)` is the current time, so the call lets the other fibers run but does not advance the time. While a fiber repeats `sleep(0)` without waiting for anything else, TestClock does not advance the time.
- The arguments of the items of a with are evaluated outside the with (`[effect.with]`), so a test opens the states as named items of an outer with, gives their capabilities to the test handler, and reads them in the body of the outer with.

```emel
handler TestConsole(out: use State[List[String]], err: use State[List[String]]): Console {
  init(out: use State[List[String]], err: use State[List[String]]) { Self(out:, err:) }

  fn print_line(text) { self.out.update(|lines| List.append(lines, [text])) }
  fn print_error_line(text) { self.err.update(|lines| List.append(lines, [text])) }
}

@test
fn greets() {
  with out = State([]), err = State([]) {
    with TestConsole(out:, err:) { greet(1) }
    assert out.get() == ["Hello, alice!"]
  }
}
```

## 8.9 Labels `[effect.label]`

To provide the same effect with different handlers in different places, use labels. A label is a separate effect that has the same operations as some effect. An item `X by S` of a with provides an effect or a label X by name, with the handler that its source S denotes.

```emel
effect AuditLog of Console
effect DebugLog of Console

fn report() -> () uses { AuditLog, DebugLog } {
  with Console by AuditLog { audit() } # AuditLog serves the Console inside audit
  with Console by DebugLog { debug() }
}

fn main() {
  # SystemConsole serves DebugLog
  with SystemConsole, AuditLog by FileLog, DebugLog by Console {
    report()
  }
}
```

- `effect L of E` declares an effect L that has the same operations as E. L is called a label of E, and E is called the underlying effect of L. In R, L and E count as different effects. The operations called through an effect alias of L (`x <- L`) are the operations of E, and calling them adds L to R. Whether L is Immediate (9.5) is determined by E.
- A label L of E has the handler members of E. An item `L.M(arguments)` or `x = L.M(arguments)` of a with opens M of the innermost handler that provides L by name, and requires L.
- A label L of E also has the static `handler` members (`L.M`, `x = L.M`, without parentheses) and `dyn handler` members (`L.M(arguments)`, `x = L.M(arguments)`) of E, and `effects(M)` is the effects after `:` (for a static member) or `->` (for a `dyn handler` member). A `dyn handler` and a static or dynamic handler member can stand as the source S of `X by S`, with parentheses for `dyn handler` forms and without parentheses for static `handler` forms. In a `dyn handler` and in a static `handler`, `self` has no fields, so a `cap_path` is `self` alone or a variable and its fields; in a `handler` with fields, `self.field` stays.
- A label is not a capability type: `use L` is a compile error (E2106). A capability is a capability of the effects that its handler implements, whatever name the handler is provided under. A named item `x = L` binds x to the capability that provides L by name, with the type `use E` of the underlying effect E (`[effect.with]`).
- The underlying effect MUST be a user effect that has operations or handler members. Writing a label, or a built-in effect such as Async or Tasks, is a compile error (E4201). This keeps the underlying effect always determined in one step. To separate the contents, declare `effect X of Console` flatly and plug it in with `X by AuditLog`.
- A label of an effect with type parameters writes the type arguments of the underlying effect (`effect Hits of State[Int]`). The label itself has no type parameters, so only concrete types can be written. The types of the operations are determined by those type arguments. Omitting the type arguments is a compile error (E4008). The right of `by` is then a handler (`Hits by State(0)`), an item that opens a handler member through an effect without type parameters, a capability or a label (`Hits by CounterPool.Counter()`, `Hits by pool.Counter()`), another label of the same effect with the same type arguments, or a capability of it (`Hits by count`). The effect itself on the right of `by` would be required by name, and is a compile error (E4306, `[effect.decl]`): `Users by Repo[Int, String]` (with `effect Users of Repo[Int, String]`), and `Hits by State[Int]` (without parentheses, `State` refers to the effect, `[module.resolution]`). Labels can also be used to have two states of the same type (8.8).
- Writing a handler for a label is a compile error (E4003). Plug in a handler of the underlying effect with `by` instead (`L by H`).
- In addition to handlers and layers, a with can contain items `X by S`. X is an effect without type parameters, or a label. Let E be X when X is an effect, and the underlying effect of X when X is a label. The item provides {X} by name, with the handler that the source S denotes. S is one of the following.
  - A handler of E, `H(arguments)` or `H`. The item opens it, as an item of a handler does (8.3). Requires the requirements of H. If H implements several effects, it serves X through E.
  - An item that opens a handler member, `F.M(arguments)` or `c.M(arguments)`, where F is an effect without type parameters or a label and c a capability (`[effect.with]`), and effects(M) (the effects after the colon of the declaration of M, `[effect.decl]`) contain E. The handler opened serves X through E. Requires {F} or {c}.
  - An effect or a label Y, other than X, that is E or a label of E. The handler that provides Y by name serves X. Requires {Y}. `L by E` removes the distinction of L and goes back to the outer E (merging); `E by L` makes the provider of L serve E within the body. When E has type parameters, Y MUST NOT be E (E4306, `[effect.decl]`), and a label of E is one whose underlying effect has the type arguments of E: with `effect Hits of State[Int]` and `effect Names of State[String]`, `Hits by Names` is a compile error (E4203).
  - A capability of E: a variable, or a field reached from a variable or from `self`, whose type is a `use` with E among its effects (`use E`, `use F + E`), or `self` in a handler that implements E. The handler of the capability serves X. The capabilities in the type of the source are in the R of the with (captures(H), 9.4).
- A source that is none of these for E is a compile error (E4203). So is a source that is X itself (`Console by Console`): the item would provide X with the handler that already provides it. A layer written as a source is E2106.
- X MUST NOT be a host effect (Async, `Io`), a host kind or External (E2106). No handler implements them (E4003), and a with does not provide them (`[effect.host]`, `[effect.external]`).
- X MUST NOT be an effect with type parameters (`State[Int] by c`, `Queue[Node] by q`; E4109, `[effect.with]`), even when its type arguments are omitted (`State by c`). X MAY be a built-in effect without type parameters (`Semaphore by s`).
- The item provides only X: it does not provide the other effects of H or effects(M) by name, nor does it bind a variable.
- A requirement of the source on X itself is satisfied by the outer side, and its other requirements can be satisfied by the items of the same with (8.3). In `with SystemConsole, AuditLog by PrefixConsole`, where PrefixConsole is a handler of Console that requires Console, SystemConsole satisfies that requirement. In `with Console by PrefixConsole`, the outer side does.
- A handler on the right side of `by` is written as an item of a with is, `H(arguments)` or `H` (`[effect.with]`), and MAY have type arguments when it has type parameters (`Hits by Memory[Int](initial: 0)`). The arguments and the type arguments are treated as for an item of a with, except that the type arguments are inferred from the arguments of init and from E (`Hits by Blank`, with `effect Hits of State[Int]` and `handler Blank[S]: State[S]`, gives S = Int). E is written with its type arguments, so it fits in one way only. The arguments of `F.M(arguments)` and `c.M(arguments)` on the right of `by` are treated as for an item of a with.
- A capability on the right of `by` is evaluated outside the with, as the arguments of an item are (8.3), so it cannot be the capability of a named item of the same with (E2101). No init runs for it, and nothing is released at the end of the with.
- An item `X by S` is an item without a name for the rules of 8.3: it is listed with commas, it takes part in the precedence among the items that provide X, and it can meet the requirements of the other items of the same with. Requirements are satisfied and the initialization order is determined in the same way as for handlers (8.3, 14.2). In `with SystemConsole, AuditLog by Console`, the Console on the right is satisfied by SystemConsole in the same with.
- An item `X by S` cannot be bound to a name (`x = L by H`, E1101), and cannot be listed in a layer (8.5).
- Writing an effect or a label as an item on its own (`with Console { ... }`, `with AuditLog { ... }`) is a compile error (E2106). Writing two items `X by S` for the same X in one with is also a compile error (E4204).
- If a label is not provided, R is not empty in main and tests, which is a compile error (E4301). This prevents an audit log from silently mixing into standard output. To mix them, the caller writes `L by E` explicitly.
- Function signatures write the label as is (`uses { AuditLog, DebugLog }`). Whether it falls to E is decided by the caller, so E is not written. The LSP also shows types with the label as is, and on the name of a label it shows the declaration (`effect DebugLog of Console`).
- An item `X by S` whose X appears neither in the R of the body nor in the requirements of other items in the same with produces a warning (W4201). No warning is produced when the R of the body includes a hidden set.
- A label has no body. Writing `{ ... }` after the declaration is a compile error (E1109).
- Labels are distinguished by name (nominal). Two separately declared labels are different effects even if their underlying effect is the same, and labels with the same name in different modules are also different.
- An item `X by S` whose source is an effect, a label or a capability does not create a new handler. It provides again, under the name X, the handler that an outer with provides by name (or that of an item without a name initialized earlier in the same with), or the handler of the capability. An item whose source is a handler initializes it and provides it. An item whose source opens a handler member opens it, as the item of a with does, and provides the handler opened.

## 8.10 Host effects `[effect.host]`

- A host effect is an effect whose only handler is the host. `Async` (`[effect.async]`) and `Io` (`[effect.host-access]`) are the host effects: with Async, the host can resume a computation later; with `Io`, a computation may reach the host.
- Host kinds (`[effect.host-kind]`) are provided in the same way, and the following rules hold for both.
- Users cannot write a handler for a host effect or a host kind. `handler H: Async`, `handler H: Io` and `handler H: ProcessHost` are compile errors (E4003), and such a handler provides nothing even when written in a with. `use` of a host effect or a host kind, and binding one with a named item (`x = Async`, `x = Io`, `x = ProcessHost`, `[effect.with]`), are compile errors (E4402).
- They enter R only in the following ways. What requires Async adds it (`[effect.async]`), and `Io` with it (`[effect.host-access]`). Calling an external function that is not a pure fn, or calling `dbg` (`[lib.prelude]`), adds `Io` (`[effect.host-access]`). Calling an external function declared with `uses { ProcessHost }` or `uses { PageHost }` adds that host kind (`[ext.call]`). A handler whose init, release or operation bodies make such calls requires them (requires(H) in `[effect.handler]`), so they remain in the R of a with that lists the handler, or a layer that contains it. The same holds for a `dyn handler` whose setup, `provide` operations, `release` or nested members make such calls (`[effect.dyn-handler]`).
- A with does not remove a host effect or a host kind. Only the entry of a launch provides them.

| Entry | Host effects provided | Host kinds provided |
|---|---|---|
| `main` (`[effect.with]`) | Async, `Io` | ProcessHost |
| A test function (`[test.constraints]`) | Async, `Io` | ProcessHost |
| An `@export` fn that is not an entry adapter (`[ext.export]`) | Async, `Io` | None |
| An entry adapter (`[ext.entry]`) | Async, `Io` | The host kind the adapter declares, if any |

### 8.10.1 Host kinds `[effect.host-kind]`

- A host kind is a requirement that the host of a launch is of a kind. `ProcessHost` and `PageHost` are the host kinds.
  - `ProcessHost`: the host is a process of the operating system, with arguments, standard input and output, environment variables and a file system.
  - `PageHost`: the host is a page of a web browser.
- A host kind is not an effect. It has no operations and no handler, and no meaning at run time: it decides only which entries type check. It is an element of R, as effects, labels and capabilities are (`[type.rules]`), and is written in a uses clause (`fn f() uses { ProcessHost }`). It is provided as a host effect is (`[effect.host]`).
- A host kind is Immediate (`[type.effect-bound]`).
- Host kinds do not name targets. A program whose entry type checks runs on every target that supports that entry (`[target]`). A target and a kind of host are independent: the js target runs in a process and in a page, and code that requires `ProcessHost` runs on every target.

### 8.10.2 Access to the host `[effect.host-access]`

```emel
import Std.Random.{Random, SystemRandom}

fn roll() -> Int uses { Io } {
  with SystemRandom {
    random <- Random
    random.int()
  }
}

const LUCKY: Int = roll() # E4301: the value of a const cannot use Io
```

- `Io` is the host effect of reaching the host: a computation with `Io` in its R may read or change something outside the program through the host, such as the clock, a source of random numbers, the standard streams, files or the network. Two evaluations of it with the same arguments may give different results, and the host may observe each of them.
- A call of an external function that is not a pure fn adds `Io` (`[ext.call]`), and a function value that refers to one has `Io` in the uses of its type. A call of a function whose type has `Io` in its R adds it, as for any effect; `dbg` of the Prelude is one (`[lib.prelude]`). A pure fn adds nothing (`[ext.decl]`).
- A set that has Async has `Io` too. Async written in a uses clause, a function type or a set type argument stands for both (`uses { Async }` is `uses { Async, Io }`), and whatever adds Async to R adds `Io` with it (`[effect.async]`). No with removes Async, and every place that does not accept `Io` does not accept Async, so `Io` beside Async would say nothing more. Where a set is shown, `Io` is left out when Async is in it (`[type.inference]`).
- `Io` in an R does not say that the computation reaches the host. `with SystemRandom { 1 }` has `Io`, since the handler requires it, although no operation is called. A computation whose R has no `Io` reaches the host only through the handlers of the effects and capabilities in its R, and `Io` is in the R of the with that lists such a handler, with the exceptions below.
- `Io` has no operations, and is Immediate (`[type.effect-bound]`).
- A with does not remove `Io` (`[effect.host]`). The External of a module is removed in the bodies of the handlers of that module, and `Io` is not: a with that lists such a handler, or a layer that contains one, keeps `Io` in its R. External says whose handlers call the external functions of a module; `Io` says that the computation may reach the host at all. Every System handler of std requires `Io` (`[lib.layers]`).
- As a result, a function whose E and R are empty (a pure function, `[type.judgment]`) does not reach the host, except through a pure fn whose declaration is wrong (`[ext.call]`). Where only pure functions are accepted, a function that opens a System handler is a compile error (E4301): the value of a const (`[data.const]`), the arguments of a layer item (`[effect.layer]`), a function type written with `uses {}` (`[type.fn]`), the function types inside a declaration, and an implementation of a trait function whose declaration has no uses clause (`[trait.effects]`).
- The name `Io` is visible without an import, as `Async` is (`[module.resolution]`). It can be written in a uses clause and in the R of a function type. A definition or an import named `Io` in a module shadows it (W2102).

## 8.11 External `[effect.external]`

```emel
@external(js, "./write.mjs", "hostWrite")
fn host_write(s: String) -> ()

fn tagged(tag: String, msg: String) { host_write("[#{tag}] #{msg}") } # R: { External, Io }

pub handler FileLog: Log {
  fn info(msg) { tagged("info", msg) } # External is removed here, and Io is not
}
```

- Every module has one effect `External`, which stands for the host side effects of external functions. Written in a module, `External` names the External of that module; the Externals of two modules are different effects. In another module, the External of M is written `M.External`. It can be written wherever an effect can, except in the declaration of an external function.
- The name `External` is treated as a name of the Prelude (`[module.resolution]`). A definition or an import named `External` in a module shadows it (W2102). In that module, `External` names the definition or the import, and the built-in External of that module has no name: it is not written, and is only inferred. In another module, `M.External` names that definition of M, and the built-in External of M has no name there either.
- Every external function, except a pure fn (`[ext.decl]`), has in its type the External of the module that declares it (`[ext.call]`). External is not written in the declaration. A call adds that External to R, in the module that declares the function and in any other module that calls it (an `@external` fn MAY be pub, `[ext.decl]`). A reference as a value adds nothing to R by itself: a function value that refers to such an external function, or calls one, has that External in the uses of its type.
- The External of a module M is removed from the R of the init, the release and the operation bodies of the handlers declared in M, inner handlers included (`[effect.handler]`). It is likewise removed from the R of the bodies of top-level `handler`s and `dyn handler`s declared in M (setup, `provide` operations, `release`, and nested static `handler` and `dyn handler` members). It is not removed from the types of the anonymous functions and local fns written inside those bodies. No other place removes it: a with does not, and an entry does not.
- As a result, a value that calls an external function can be carried wherever its type allows, other modules included, and Emela code calls it only inside the handlers of its module. The host does not call it: a function is not given to the host (`[ext.boundary]`). Which handler of the module, and which instance, calls it is not restricted; the state of an instance is reached through `self` (`[effect.handler]`).
- A handler for External is a compile error (E4003), `use External` and a named item `x = External` are compile errors (E4402), and External cannot be listed without a name in a with, nor in a layer.
- External has no operations, and is Immediate (`[type.effect-bound]`).
