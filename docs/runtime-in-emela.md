# The runtime in Emela: an experiment

This document reports an experiment on the branch `experimental/runtime-in-emela`: writing the part
of the runtime that does not depend on the target in Emela, in std, once for JS, native and wasm.
It specifies nothing. Where a rule of the language would have to change, the document says so and
leaves the decision open ([Points for the specification](#points-for-the-specification)).

## Result

- The scheduler, tasks and their scopes, Queue, Semaphore, Deferred, the line of a Generator and
  global exhaustion are written in Emela: `crates/emela-core/lib/std/runtime.emel`, 972 lines, on
  seven intrinsics (`kernel.emel`) and cells.
- On JS, 25 of 46 existing programs run on it unmodified in a test, with the output they have on
  `runtime.mjs`; 4 more give the same output but do not exercise it much, and are not in the test.
  The other 17 depend on something that is missing here ([What does not pass](#what-does-not-pass)).
- On native the same source runs, with the same output as JS and nothing left allocated. This
  includes a generator, which the native target does not have otherwise.
- On wasm it does not run: the intrinsics are not implemented there, and the compiler says so.
- It is 1.1 to 1.2 times as slow as the present runtime on JS and about 3 times on native.

## The line between the target and std

What each target keeps:

| Part | JS | native | wasm |
|---|---|---|---|
| Code that can stop and be continued | generator functions | state machines, frames | state machines, frames |
| Unwinding a stopped piece of code | `throw` into the generator | a defect value given to the innermost frame | frames unwound in place |
| `Exit.attempt`, causes, notes, releases of withs | kept | kept | kept |
| Asking the host, cancelling, being told that it is done | Promises, `AbortSignal` | the event loop, `em_task` | `async_bridge`, timers |
| Being told that nothing more will come | `beforeExit` | the event loop is empty | the event loop is empty |
| Cells | kept | kept | kept |

What moves to std: the queue of jobs and the order of tasks, what a waiting task waits for, waking,
interruption (who is interrupted, when it is delivered, held releases), groups and backgrounds, the
first failure and the notes, `join`, Queue, Semaphore, the line of a Generator, calls from
functions that do not suspend, and exhaustion.

Two decisions made the shared part small:

- The body of a scope and the body of a generator are fibers of their own. An interruption is then
  one boolean per fiber. `runtime.mjs` runs the body of a scope on the fiber of its with, and has to
  track which of several scopes an interruption unwinds.
- No value passes through the kernel. An operation that waits makes a typed cell, and whoever
  serves it writes the cell before waking it. The kernel needs no type for "any value", and the
  shared part contains no cast.

## The intrinsics

`Std.Kernel` declares them. Each needs only what the target already has.

| Intrinsic | Meaning |
|---|---|
| `create(f)` | Code that runs `f` and can stop. It does not start |
| `resume(code, interrupt)` | Runs the code until it stops or ends. With `interrupt`, it unwinds from where it stopped. Returns `STOPPED`, `HOST`, `ENDED` or `INTERRUPTED` |
| `stop()` | Stops the running code. The only one that suspends |
| `held(code)` | Whether the code is in a release, where an interruption is not delivered |
| `host_wait(code, wake)` | The code stopped for the host (`HOST`): calls `wake` when the host is done |
| `host_cancel(code)` | Cancels that operation of the host |
| `note(cause, later)` | Adds a later cause as a note on the first one |

Besides these it uses `cell`, `read` and `write` (the builtins behind `State.run`), and
`Exit.attempt` and `Cause.raise`, which exist. `Exit.attempt` turns a failure or a defect into a
value, so `resume` never has to return one.

One more is needed and was not made: a way to let the host in. `drain` runs until no job is left,
so two tasks that keep waking each other never let a completion of the host arrive
(`exhaustion_host_turn`). Either `drain` returns after a number of jobs and the target calls it
again, or there is an eighth intrinsic that runs a function in a later turn of the host.

## What the language lacks for this

- State of a module. The scheduler keeps its state in cells inside a `const`. Compile-time
  evaluation copied such a const, which is wrong once a cell is in it; `opt/ceval.rs` now leaves
  these consts alone. The language has no way to say "one mutable value for the program".
- Declarations that only std may use. `Code`, `Cell` and `stop` break guarantees of the type system
  in the hands of a program: a stored `Code` keeps capabilities after their with has ended, and a
  cell lets a value escape its scope. Nothing marks a module of std as internal.
- `Tasks` as a handler written in Emela. A handler cannot make the body of its with fail with the
  failure of a task, and cannot interrupt the body. `Runtime.scope` is a function that takes the
  body instead, so the compiler has to keep turning the with into a call of it, as it does today.
- `join` needs the capability that the type of a task records, which a program cannot name. The
  draft `concurrency-primitives` already says this.
- A handler that opens another in its init and keeps it in a field. Without it, Semaphore and
  Background cannot be handlers on top of Queue and Tasks.
- Mutual tail calls. Only a call of a function to itself is a loop. `advance` and the function that
  picks the next fiber called each other, and overflowed the stack on JS in a program with 200,000
  switches (`generators/from_list`). The code now has one function that calls itself.
- Function types in parameters need an explicit `fails {} uses {}` to be stored in a cell.

Memory on native did not become a problem. Reference counting does not free cycles, and a scope,
its body and its tasks refer to each other. Clearing two cells when a scope ends and one when a
fiber ends was enough for the programs tried, also when they fail or end by exhaustion. This has to
be kept by hand: nothing checks it.

## Lines

Counted in files, comments included. "Removable" is an estimate from reading each section of the
runtimes, not the result of removing them.

| | Today | Removable | Added for the kernel |
|---|---|---|---|
| JS, `runtime.mjs` (the concurrent part) | about 1,780 | about 1,500 | 125 (written) |
| native, `emela_runtime.c` (suspension to Queue) | about 3,700 | about 2,000 | about 200 (written) |
| wasm, `emit/runtime/fiber/` | 8,275 | 5,500 to 6,000 | 400 to 600 (a guess, not written) |

The largest parts that stay are the event loop and the host boundary on native, and the frames and
the unwinding on wasm. About 9,000 lines would go, for these in Emela:

- 972 lines now (790 without comments and blank lines);
- 150 to 250 more for local exhaustion with its notes, letting the host in, and the virtual time of
  TestClock. Deferred (37 lines) would go with `concurrency-primitives`.

native and wasm also have no Generator yet, and would not need one written for them.

## The prototype

- `crates/emela-core/lib/std/kernel.emel`, `runtime.emel`: bundled as `Std.Kernel` and
  `Std.Runtime`. Nothing in the compiler or in std uses them, so programs call
  the present runtime as before; the JS runtime contains the kernel as unused code.
- `FiberOp::Kernel` in the Core IR, and its implementation in `runtime.mjs` and `emela_runtime.c`.
- `crates/emela-driver/tests/runtime/kernel.rs`:
  - `portable` calls `Std.Runtime` directly, on JS and native, with the leak check;
  - `existing_programs` builds a program for JS as it is, and replaces the scheduler of
    `runtime.mjs` with the functions compiled from `Std.Runtime` (`kernel/bridge.mjs`). This works
    on JS only, because its values have no static representation. For the other targets the
    lowering would have to call `Std.Runtime`, which was not tried.

The comparison uses the feature `generator`, under which tasks switch only when they wait, because
the shared part has no yields for fairness.

### What does not pass

46 programs were compared: those of `emela-codegen-c/tests/programs` about tasks, suspension,
attempts and exhaustion, and all of `tests/runtime/generators`.

| Programs | Reason |
|---|---|
| `exhaustion_background`, `exhaustion_group`, `exhaustion_host`, `exhaustion_immediate`, `exhaustion_local`, `exhaustion_release`, `immediate_deferred_interrupted`, `suspend_abandoned`, `generators/exhaustion` | Local exhaustion and the notes on the defect are not written. Only the end of the whole program by exhaustion is, with the message `deadlock` |
| `attempt_interrupted`, `attempt_unwinding`, `suspend_after_resume`, `suspend_dropped`, `suspend_resume` | They store, drop or misuse `resume`, which the draft `generator` removes. The kernel does not support it |
| `exhaustion_host_turn` | The host is not let in (see above). The program does not end |
| `task_background` | One note is worded `another task also failed` instead of `the release of handler Task.Background also failed` |
| `generators/tasks` | A task that is interrupted while it is stopped at a `yield` unwinds at once. In `runtime.mjs` it unwinds at the next `next` |

### Speed

Rough: the best of three runs of a release build, the start of the process included, on one machine.

| | present | in Emela |
|---|---|---|
| JS, 300,000 values through a queue of capacity 1 | 0.150 s | 0.176 s |
| JS, 60,000 groups of two tasks, joined | 0.283 s | 0.316 s |
| native, the queue | 0.020 s | 0.053 s |
| native, the groups | 0.027 s | 0.073 s |

## Points for the specification

These are not decided here.

1. Whether std may contain modules that only std can import, and how that is written. Without it,
   `Std.Kernel` is part of the public API.
2. Whether a const may hold mutable state in such a module, or the kernel gives the scheduler one
   root value.
3. When an interruption reaches a task that is stopped at a `yield`, because a sibling failed: at
   once, or at the next `next`. The draft `generator` gives the rule for closing a generator, and
   for the group it refers to the one that is interrupted from outside. Interrupting at once is
   simpler here.
4. Whether the body of a scope is a task like the others. The prototype relies on it, and no program
   showed a difference, but the notes of an exhaustion name "the body" and "a task" separately, so
   the shared part would have to remember which is which.
5. Whether mutual tail calls are loops. This is a matter of the whole language, and the runtime can
   do without.

## What is not known

- wasm. Its frames and its unwinding in place look sufficient for `create`, `resume` and `stop`, but
  nothing was built. The estimate for wasm is the least certain number here, and also the largest.
- The cost of local exhaustion. Counting the waits of each scope adds work to every wait, and the
  names in the notes have to come from the compiler. The speed above does not include it.
- The lowering of `with tasks = Task.Group`, Queue and the rest to calls of `Std.Runtime`. With it
  the optimiser would see the scheduler, which may help or may enlarge every program: the size of
  the output was not measured.
- Exported functions, several runs at a time in one process, the test runner and TestClock. The
  scheduler has one global state, and only `main` was tried. TestClock runs through a stand-in in
  `bridge.mjs`.
- Stack traces and debugging of a scheduler that is itself compiled code.

## Assessment

Direction (A) works on JS and native. The next step with the most information is wasm: implement the
seven intrinsics there and run `portable`. If that holds, local exhaustion comes next, since it is
the largest piece of the shared part that is still missing.
