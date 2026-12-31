# 14. Dynamic semantics `[dyn]`

Evaluation is strict and proceeds from left to right, and the initialization on entering a with and the release on leaving it come in pairs: a release runs only for a handler whose init has returned, and every such handler is released, except in the cases listed in `[dyn.with]`. The details of this chapter were decided in the triage of 18.2. The formal semantics is planned to be defined on a core calculus obtained by desugaring the surface syntax.

## 14.1 Evaluation order `[dyn.order]`

- All arguments are evaluated before the function is called (call by value).
- Subexpressions are evaluated from left to right, in the order they are written in the source. Named arguments are also evaluated in the order they are written, not in the order of the declaration. The `..expr` of a list literal or a constructor call is evaluated after the other elements and fields.
- match evaluates the scrutinee exactly once and tries the arms from top to bottom. A guard is evaluated after its pattern matches. Only the body of the arm that matches is evaluated. If no arm matches, it is a defect (type checking guarantees exhaustiveness, so this does not normally happen).
- An if, `&&` and `||` are evaluated as a match (`[fn.if]`, `[fn.operator]`). So `&&` and `||` do not evaluate the right side when the left side determines the result.
- Experimental (`option-error-operators`). `expr!` evaluates `expr` and then matches on its value, and `expr?` is evaluated as the escape around `expr` that it stands for (`[error.escape]`).
- Experimental (`ensure`). An ensure statement and the rest of its block are evaluated as an if or a match (`[fn.ensure]`). So only one of the rest and the instead block is evaluated.

## 14.2 Running a with `[dyn.with]`

`with H1, ..., Hn { body }` runs in the following order.

1. Evaluate the arguments of the items (`H(arguments)`, `L(arguments)`, 8.3, 8.5) in the order the items are written. For a layer with arguments that has at least one non-overridden expanded item, its arguments are evaluated once, and the pure argument expressions of its non-overridden expanded items are evaluated with those parameter values before any init runs. Then sort the handlers, the handler member items and the items `x = E` by their dependencies, and run the inits of the handlers and handler member items in that order. An item that opens a handler member (`E.M(arguments)` or `c.M(arguments)`, with or without `x =`, in a layer, or on the right of `by`) runs the init of M of the innermost handler that provides E by name (or of the handler that provides c), and is ordered with the other items by its requirements (only E or c). An item `x = E` runs no init and has no release in step 3: it is ordered with the other items by its requirement E, after the item of the same with that provides E, if any, and binds x to the capability that provides E by name at that point (`[effect.with]`). A `Tasks` or a `Task.Background` whose type arguments contain the capability of a named item written before it in the same with (`[effect.with]`), whether the item opens a handler or is `x = E`, is ordered after that item (`[task.group]`), so that it is released before the handler that the capability refers to.
2. Evaluate the body.
3. Run the releases in the reverse order of initialization.
4. The result of the body (a value, an error, a defect or an interruption) is the result of the with.

- Step 3 runs however the body ends. A release does not run, or is cut off, only in these cases. In each of them, the program may be unable to go on to run or finish a release.
  - When the program cannot obtain the memory it needs, whether the releases run is implementation-defined (`[dyn.memory]`). Running a release can itself need memory, and the targets behave differently when memory runs out.
  - A release that waits inside an exhausted with (`[dyn.suspend]`). The releases that run when the with closes can wait as any other release. When all the code inside the with waits again for what this with or a with inside it made, the releases that wait are cut off there, and `Exit.attempt` does not observe it. The release of a group, a background or a generator is not cut off: it closes the code it waits for, and waits for it to unwind.
  - When the process ends before the program leaves the with, no more releases run, because no code of the program runs after the process ends. This happens when an external function ends the process (for example, a C function calls `abort` or is stopped by a signal, `[ext.exception]`), when an exported fn is called while a launch is running on the same thread (`[target.native.export]`), and when the process is ended from outside the program (by a signal, such as the one Ctrl-C sends, or when the host stops). An exported fn called during a launch ends the process because the runtime may be in the middle of an allocation or a switch between tasks, where no code of the program can run safely.
- If evaluating an argument fails, no init has run yet, so nothing is released, and the with ends with that error.
- If an init fails, only the handlers already initialized are released, in reverse order, and the body is not evaluated. The release of the handler that failed is not run (because its init returned no value). The with ends with the error of that init.
- The effects used in the operation bodies of a handler are provided by handlers outside the with, or by the handlers of items without a name initialized earlier in the same with.
- Handlers opened inside an init (8.4) are released after the release of the handler that opened them, in reverse order. A handler opened through a handler that a with inside the init opens, by an item with a name or without, or through an identity that such a with makes (`x = E`), is released at the end of that with instead (8.4).
- Experimental (`dyn-handler`). For a `dyn handler` item (`[effect.dyn-handler]`), step 1 runs its body until it reaches a `provide` (opening any inner `with` items enclosing that `provide`). After step 2 finishes, step 3 runs the `release` block inside that `provide` (if any) and then releases the inner `with` items enclosing the `provide` from the inside out. If the body of the `dyn handler` ends before reaching a `provide` (with an error, a defect or an interruption), neither `provide` nor its `release` runs, and any already-opened inner `with` items release as they unwind. The operations inside the `provide` use the capabilities that they captured in step 1, wherever they are called.

## 14.3 Error propagation `[dyn.error]`

- `fail e` ends the expressions being evaluated, one after another outward. When it reaches the innermost escape that has an arm matching the tag of e, that arm is evaluated, and its result is the value of the escape expression.
- When a with is left on the way, step 3 of 14.2 runs.
- When main ends normally, the program exits with exit code 0, and the return value is discarded without being shown. The exception is a main whose return type is `ExitCode` (`[api.std.process]`): the program exits with the exit code of the value. To see a value, use `dbg`.
- The return type of main SHOULD be `()` or `ExitCode`. A main whose return type is none of `()`, `ExitCode` and Never is W3001; it still runs, and its value is discarded as above.
- The exit code chosen by an `ExitCode` MAY be 1 or 101. The exit code alone then does not tell it apart from an error or a defect; only the line written to standard error does.
- An error that reaches main is an abnormal termination of the program. One line `error: <the error value shown>` is printed to standard error, and the program exits with exit code 1. If the type of the error satisfies Show, it is shown the same way as by inspect (10.6) (for `error DbError(message: String) derive Show`, `error: DbError(message: "down")`). Otherwise only the name of the error is shown (`error: Retry`). The E of main does not require Show. The exit code tells it apart from a defect (exit code 101, 7.5). The E of main MAY be non-empty.

## 14.4 Defect propagation `[dyn.defect]`

- A defect passes through escape and unwinds to the boundary. Each with on the way runs its releases.
- A release cannot end with an error (its E is empty, 8.4). When a defect happens inside a release, the result is as follows.
  - If the body ended with a value or an error, the defect of the release is the result of the with.
  - If the body already ended with a defect, the first defect is the result, and the defect of the release is added to the output as a note.
  - In both cases, the releases of all the remaining handlers run.
  - The notes have the form `note: the release of handler <name> also failed: <message>`, in the order they happened.
  - When a release becomes a defect while unwinding as interrupted, the result is that defect, not `interrupted`. When a release fails while an exhausted with closes the code inside it, the defect of the exhaustion stays the result, and the failure of the release is a note.
- The defect of an exhaustion (`[dyn.suspend]`) lists what waits, one note for each, in the order in which they started to wait. When the exhaustion is itself in a note (a release that fails with it), the list follows that note.
  - `note: the body waits in <operation>` is for the body of the with, whichever task runs it, and `note: a task waits in <operation>` for a task. `<operation>` is the name of the operation, followed by `of` and the name of the item that made the capability (`` `take` of `a` ``), or the name of the effect when the item has no name (`` `read_line` of `Stdin` ``). For code stopped at a `yield`, it is `` `yield` ``.
  - `note: a task waits for <function>` is for a task, or the body, that waits for the host, with the name of the external function.
  - A wait inside a function of std, for a capability that the function made, is shown by the public function that the program called (``note: the body waits in `Task.race` ``).
  - At most 10 are listed. The rest are counted in one note, `note: and <n> more tasks wait`.

## 14.5 Suspension and exhaustion `[dyn.suspend]`

- A call of a suspend operation, or of an `@external suspend fn` (`[ext.call]`), stops the caller until the call has its result. Other tasks may run meanwhile. How the caller is stopped and continued cannot be observed.
- Exhaustion: nothing can run, and nothing can wake what waits. It is a defect (`[dyn.defect]`).
- Local exhaustion is found by a with. The code inside a with is the inits and the releases of its items, its body, the tasks of the groups and backgrounds that it or a with inside it made, and the bodies of the generators that they made. When all of it waits, and each waits for something that this with or a with inside it made, nothing can wake it, because a capability cannot leave the with that made it (`[effect.escape]`). The innermost with for which this holds closes the code inside it (`[task.interrupt]`), and ends with the defect `deadlock`.
  - It is decided on the spot, whatever runs outside the with.
  - Code stopped at a `yield` waits for a `next` of the generator whose capability it used, which can be a generator around the one that runs the code. It waits for something that the with that made that generator made. While that generator is being closed, no `next` comes, so when a release reaches a `yield` (`[api.std.generator]`), that with is exhausted once nothing else inside it can run.
  - A wait for the time of TestClock is not exhausted: the time advances when nothing else can run (`[effect.state]`).
- Global exhaustion is found by the runtime, when the host reports that it will deliver no more completions (`[target.js.host]`, `[target.native.event-loop]`) while calls of external functions still wait. Each of these calls ends with the defect ``the host will not complete `f` ``, with the name of the external function. A call in a release ends in the same way. The calls end in the order in which they started to wait. Nothing else is closed: code that waits for something else goes on waiting, and may then reach local exhaustion.

## 14.6 Values and memory `[dyn.memory]`

- All values are immutable. Mutable state is limited to State (8.8), host objects held by handlers, Semaphore (11.8), Queue (11.9) and Generator (`[api.std.generator]`).
- When memory is freed cannot be observed, and is unspecified.
- If a program cannot obtain the memory it needs, the result is implementation-defined (`[target.unspecified]`), including whether it is a defect and therefore whether the releases of handlers run and whether the failure can be observed at `Exit.attempt` as a `Die` cause (`[task.cause]`). What, if anything, is written and the exit status are implementation-defined as well. A program MUST NOT depend on any of these.
- Resources are cleaned up in the release of a handler. There are no destructors tied to freeing a value.
