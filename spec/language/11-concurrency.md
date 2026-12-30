# 11. Concurrency `[task]`

The unit of concurrent work is the task. A task is started only through the capability of a with item that bounds its lifetime: `Tasks` for tasks whose results are awaited, and `Task.Background` for tasks whose results are not. There is no dedicated syntax for asynchrony or concurrency (async, await). The tools are in `Std.Task` (Task, Tasks, Spawn, Background), `Std.Semaphore`, `Std.Queue`, `Std.Exit` and `Std.Cause`.

The handlers `Tasks`, `Background`, `Semaphore` and `Queue`, and `join` and `attempt`, are `@intrinsic` and implemented by the runtime. The combinators (11.4) are written in plain Emela on top of them. An intrinsic is not syntax, so it does not contradict the policy above of having no dedicated syntax.

## 11.1 Tasks and fibers `[task.basic]`

- A task runs on a fiber: a lightweight unit of execution that switches cooperatively on a single thread. Fibers are not parallel, so tasks are faster only when waits can overlap. Splitting a computation that does not wait into tasks does not change the total time (for parallelism, see 11.7).
- A task runs until it waits for something that is not there yet: an operation whose result is not ready, or a completion of the host. A call that does not wait does not switch tasks.
- The tasks that can run run in the order in which they became able to run.
  - A started task becomes able to run when the task that started it next waits or ends. Several tasks started before that do so in the order in which they were started.
  - A waiting task becomes able to run when its wait is answered. When several waits are answered at once (`close` of a Queue, the end of a task that several tasks join), they are answered in the order in which they started to wait.
  - A waiting task that is interrupted becomes able to run at that point. The tasks of a group or a background are interrupted in the order in which they were started. When a task of a group fails, the body is interrupted after them.
- When it switches tasks, the runtime MAY take the completions that the host has delivered (`[ext.call]`). How often it does is unspecified, but a delivered completion is taken after a bounded number of switches, so tasks that keep waking each other cannot keep the host out, except inside a with whose R is Immediate, which runs to its end first.
- A suspension point is a call of a suspend operation, or of an `@external suspend fn` (`[ext.call]`), or the opening of a handler member declared `suspend handler`. Interruptions take effect there (11.5).
- So programs are written on the assumption that a switch to another task can happen at any call that can suspend. A stretch with no call that can suspend runs atomically. `st.set(st.get() + 1)` is atomic, but in `x = st.get(); helper(); st.set(x + 1)` other tasks can run in between unless the R of `helper` is Immediate.
- An Immediate function runs atomically as seen from other tasks. The tasks started inside it switch only among themselves.

## 11.2 Tasks `[task.group]`

```emel
import Std.Task.{Tasks}

profile = with tasks = Tasks() {
  user = tasks.start(|| fetch_user(1))
  orders = tasks.start(|| fetch_orders(1))
  Profile(user: user.join(), orders: orders.join())
}
```

```emel
## The capability to start tasks whose results are awaited, and to wait for them. E and R are the
## fails and uses of the tasks
@intrinsic
pub effect Tasks[E, R] {
  fn start[A](f: fn() -> A fails E uses { R }) -> Task[A]
  suspend fn join[A](task: Task[A]) -> A
}

## A task started by Tasks. It lives only while the capability does (9.4)
@external
pub type Task[A] uses Tasks

## Provides Tasks. Its release interrupts the tasks left and waits until they have unwound
@intrinsic
pub handler Tasks[E, R]: Tasks[E, R]

@intrinsic
pub fn join[A](task: Task[A]) -> A
```

- Tasks is a built-in effect, and only the handler `Tasks` implements it. Users cannot write a handler for it (E4003). Its set type parameters E and R, and the type parameters of its operations, are allowed only for built-in effects (8.1). `Tasks`, `Background` (11.3) and `Generator` (`[api.std.generator]`) are the only handlers with set type parameters.
- `with tasks = Tasks() { body }` makes a group. Its E and R are inferred from the tasks started in it (`[effect.with]`).
- `tasks.start(f)` starts f as a task of the group and returns a `Task[A]`. start is not a suspension point (it is a fn operation). A task interrupted before it starts running ends without calling f.
- The E and R of f MUST be included in the E and R of the group. The R of the group is fixed outside its with, so it cannot contain the capability of the group itself, and neither can the R of f (E4405, `[effect.escape]`). The same holds for the name Tasks that a group without a name provides. A task therefore does not start siblings, and does not join a Task of its own group. The body joins the tasks, and passes a value that one of them needs to the task that it starts next. A task that needs more tasks asks the body for them, for example through a Queue (11.9), or opens a group of its own. A task can use a group outside its own.
- A `use` expression, an effect alias and a named item of Tasks MAY omit its type arguments (`use Tasks`, `tasks <- Tasks`, `with tasks = Tasks`, `[effect.with]`); they are inferred. A uses clause, the type of a parameter and the other type positions MUST write them (E4008, the same rule as for State in 8.1).
- A requirement `Tasks[E1, R1]` in an R is satisfied by a group `Tasks[E2, R2]` with E1 ⊆ E2 and R1 ⊆ R2. A function that starts tasks in a group it does not make writes the type arguments with type parameters, and puts the effects its tasks use in the set, so that another task can add a different error or effect to the same group:

```emel
fn crawl[E, R](tasks: use Tasks[E, { Http, R }], url: String) -> () {
  tasks.start(|| fetch(url))
  ()
}
```

- R is provided outside the with of the group: by the withs that enclose it, and by the other items of the same with (8.3). An item without a name provides its effects to the group wherever it is written in the with. The capability of a named item can be used only when the item is written before the group. A task cannot use a capability made inside the body of the group, or by a named item written after the group in the same with: the R of f then contains a capability that the R of the group cannot contain, because the type arguments of an item are fixed outside its body (`[effect.with]`, `[effect.escape]`).
- The E of the group is added to the E of the with, and its R to the R of the with.
- When the body ends with a value, the tasks left are interrupted, and the release of the group waits until all of them have unwound (including their releases). The value of the with is the value of the body.
- When a task ends with a failure (Fail or Die), its siblings are interrupted, and the failure is delivered to the body at its next suspension point: the body fails there with that cause, and unwinds. The with ends with that failure after all tasks have unwound. When two or more tasks fail, the first failure becomes the result, and later failures are added to the display as notes (`note: another task also failed: <cause>`) (the same as a defect in a release in 14.4).
- If a task ends with a defect while the body is unwinding because of an interruption from outside, that defect becomes the result (the same direction as a defect in a release in 14.4).
- The group closes when its body ends or a task fails. A start on a closed group is a defect (`tasks were used after they closed`), and goes into the notes when it happens during the unwinding caused by a task's failure.
- `Task[A]` is a capability-bound type of Tasks (9.4). The task returned by `tasks.start` records tasks, so it cannot leave the with of the group, and a task that captures a Task of its own group has the group in its R, which is E4405 as above.
- The function `join` calls the operation `join` of the capability that the type of its argument records, and its R is that capability. Calling the operation through a capability (`tasks.join(t)`) is a compile error (E4409).
- There are no tasks that outlive the with that started them. Long-running work is started in a group or a background whose with encloses the work that depends on it.
- For E4301 about a missing effect, if the effect comes from the R of a task of a group, a note points at the call of start, and the help suggests providing the effect outside the with of the group.

```emel
with tasks = Tasks() {
  with PostgresUsers() {
    tasks.start(|| { # error[E4301]: effect `Users` is not provided
      users <- Users
      users.find(1)
    })
  }
  ()
}
# Fix: with PostgresUsers(), tasks = Tasks() { ... }
```

## 11.3 Task.Background `[task.background]`

```emel
with bg = Task.Background(on_failure: |cause| log.warn(Cause.to_string(cause))) {
  bg.start(|| audit(request))
  respond(request)
}
```

```emel
## The capability to start tasks whose results are not awaited
@intrinsic
pub effect Spawn[E, R] {
  fn start(f: fn() -> () fails E uses { R }) -> ()
}

## Provides Spawn. Its release waits until the tasks have ended
@intrinsic
pub handler Background[E, R]: Spawn[E, R] {
  init(on_failure: fn(Cause[E]) -> () uses { R })
}
```

- Spawn is a built-in effect, and only `Task.Background` implements it (E4003). Its type arguments are treated as those of Tasks (11.2): they MAY be omitted in a `use` expression, an effect alias and a named item `x = Spawn` (`[effect.with]`), and a requirement `Spawn[E1, R1]` is satisfied by a provided `Spawn[E2, R2]` with E1 ⊆ E2 and R1 ⊆ R2.
- `bg.start(f)` starts f as a task and returns `()`. f returns `()`: a task whose value is wanted is started in a group. As in 11.2, start is not a suspension point, and a task interrupted before it starts running ends without calling f. The rules of 11.2 on the E and R of f and on where R is provided apply to a background as they are.
- A background does not close. `bg.start(f)` is allowed wherever its capability can be used: in the body, also after a task has failed, and in the items written after the background in the same with, up to the end of their releases. A task cannot use its own background (11.2), so no task is started while the release of the background waits. A start on a background is never a defect.
- The release of a background waits until all its tasks have ended. It does not interrupt them, whether the body ended with a value or a failure. The value or failure of the with is that of the body.
- When the with is interrupted from outside, its tasks are interrupted too. An interruption that arrives while the release waits is held off for the release (11.5), and is passed on to the tasks: they are interrupted, and the release ends after they have unwound.
- A task started after the with was interrupted from outside (while the body unwinds) is interrupted before it starts running.
- A task that ends with a failure (Fail or Die) does not stop its siblings or the body. `on_failure` is called with its cause, in that task, after the task has unwound. The release waits for `on_failure` too.
- The E of `on_failure` is empty. Its R is provided as the R of the tasks. A defect in `on_failure` is treated as a defect in a release (14.4): it becomes the result of the with if the body ended with a value or an error, and a note otherwise.
- `on_failure` is not called for a task interrupted because the with was interrupted.

## 11.4 Combinators `[task.combinators]`

The combinators are written in plain Emela on top of `Tasks` and `Queue` as part of the standard library (`Std.Task`). They are not language features.

| Function | Type | Meaning |
|---|---|---|
| `all` | `all[A, E, R](fs: List[fn() -> A fails E uses { R }]) -> List[A] fails E uses { R }` | Runs all of them concurrently and collects the results in the original order. If one fails, interrupts the rest and fails |
| `race` | `race[A, E, R](fs: List[fn() -> A fails E uses { R }]) -> A fails E uses { R }` | Takes the first one to finish and interrupts the rest. If the first one to finish failed, fails with its cause |
| `both` | `both[A, B, E, R](f: fn() -> A fails E uses { R }, g: fn() -> B fails E uses { R }) -> (A, B) fails E uses { R }` | Runs two functions of different types concurrently and returns a pair. If one fails, interrupts the other and fails |
| `map` | `map[A, B, E, R](xs: List[A], f: fn(A) -> B fails E uses { R }) -> List[B] fails E uses { R }` | Applies f to each element concurrently and collects the results in the original order |
| `timeout` | `timeout[A, E, R](ms: Int, f: fn() -> A fails E uses { R }) -> Option[A] fails E uses { Clock, R }` | Waits for f for up to ms milliseconds. Some if it finishes in time, otherwise interrupts f and returns None. To make it a failure, add `Option.or_fail` |

```emel
pub fn race[A, E, R](fs: List[fn() -> A fails E uses { R }]) -> A fails E uses { R } {
  ended = with first = Queue(capacity: 1), tasks = Tasks() {
    List.map(fs, |f| tasks.start(|| first.try_offer(Exit.attempt(f))))
    first.take() escape {
      QueueClosed -> panic("the queue of race is never closed")
    }
  }
  ended match {
    Success(value) -> value
    Failure(cause) -> Cause.raise(cause)
  }
}
```

- The first to finish decides the result of `race`, and nothing that ends after it changes that: its value or its cause goes into the queue as an Exit (11.6), so a task that fails later, before the others are interrupted, does not fail the group. `timeout` is written in the same way: `None` is the result when the time runs out before f ends, even if f fails before it is interrupted. A defect in the release of an interrupted task is still the result, as in any group (11.2).
- What the tasks that lose a `race` did before they are interrupted is not undone. When two functions each take a value from a Queue (`Task.race([|| a.take(), || b.take()])`) and both Queues have one, both values are taken, and the one of the task that loses is lost. To wait for the first of several sources without losing a value, put their values into one Queue, as the variants of an enum.
- `timeout` measures the time in a task of its own, which does not run while another task runs without waiting (`[task.basic]`). The time therefore does not run out during a computation that does not wait. If f ends with such a computation, `timeout` can return its result after more than ms milliseconds, and if the computation never ends, `timeout` does not return.
- Everyday code needs only the combinators. A group and start appear only in more involved forms, such as joining partway or using a Queue.

```emel
(user, orders) = Task.both(|| fetch_user(1), || fetch_orders(1))
users = Task.map(ids, |id| fetch(id))
```

- Something to run later is wrapped in `|| ...` and passed. The style is direct and does not make the computation itself a value, so the wrapping cannot be avoided. The syntax of anonymous functions keeps it short (6.1).
- A version that takes the first success (ignoring tasks that fail, and failing with the last cause if all of them fail) can be written on top of `attempt` (11.6) and Queue.
- A limit on how many run at the same time ("1000 items, at most 10 concurrently") is written with a Semaphore (11.8): `Task.map(ids, |id| Semaphore.with_permit(db, || load(id)))`.

## 11.5 Interruption `[task.interrupt]`

- What is no longer continued is closed: it is interrupted. A task of a group is interrupted when the body of its group ends, and when a sibling in its group fails. The body of a group is interrupted when a task of the group fails (11.2). A generator whose with ends (`[api.std.generator]`) and the code inside an exhausted with (`[dyn.suspend]`) are interrupted too. A task of a background is interrupted only in two cases: when the with of the background is interrupted from outside, including a task started after that interruption (11.3), and when that with is exhausted (`[dyn.suspend]`). There is no function that interrupts a task. To stop one task, start it in a group of its own and end the with of that group, or close a Queue (11.9) as a stop signal.
- An interruption takes effect when the target task reaches its next suspension point. A wait that has already been answered returns its result first: a value taken from a Queue, an accepted offer and the permits of a Semaphore are not lost.
- An interrupted task unwinds from that point. For the withs along the way, the releases of the handlers run from the inside out.
- A task is not interrupted while a release is running, except by local exhaustion (`[dyn.with]`). The interruption takes effect after the running release finishes. The release of a background passes the interruption on to its tasks (11.3).
- An interruption that has arrived continues as unwinding until it reaches the frame that catches it (the release of a group or a background, or the top level of the program). Even if the task returns to normal processing along the way, for example because escape receives the failure of an inner group, it is interrupted again at the next suspension point.

## 11.6 Causes of failure `[task.cause]`

When a computation fails, the cause is one of the following two. The side that receives it can observe this distinction.

| Cause | Source | Appears in the type |
|---|---|---|
| Fail | fail | Yes (E) |
| Die | defect | No |

An interruption is not a cause: it is never received as a value. Whether an allocation failure is observable as a `Die` cause is implementation-defined (`[dyn.memory]`).

A cause is represented by `Cause[E]` in `Std.Cause`. As in 7.1, no type can be made for a value that is "one of E", so Cause is an opaque type from which the error value inside cannot be taken out. It can only be inspected for its kind and raised again. After raising it again, the caller can receive it as a concrete error by writing escape.

```emel
pub enum Exit[A, E] { Success(A), Failure(Cause[E]) } # Std.Exit

pub opaque type Cause[E] # Std.Cause
pub enum CauseKind { Fail, Die }
pub fn kind[E](c: Cause[E]) -> CauseKind
pub fn to_string[E](c: Cause[E]) -> String # error: ... / defect: ...
pub fn raise[A, E](c: Cause[E]) -> A fails E # Fail fails, Die is a defect
```

| Function | Type | Meaning |
|---|---|---|
| `join` | `join[A](task: Task[A]) -> A` | Waits for the task to finish and returns its value |
| `Exit.attempt` | `attempt[A, E, R](f: fn() -> A fails E uses { R }) -> Exit[A, E] uses { R }` | Runs f in place and turns Fail and Die into values. It starts no task |
| `Cause.raise` | As above | Raises a received cause again |

- Only the task that calls join waits. Other tasks keep running in the meantime. Nothing marks the caller (8.2). The value of a finished task is remembered, and from the second time on it is returned immediately.
- A task's Fail and Die go to its group (11.2), and a task is interrupted only when its whole group unwinds, so join returns a value whenever the calling task is not itself unwinding. While a release holds off an interruption (11.5), join on a task that failed or was interrupted unwinds the calling task as interrupted (the type of join has no E).
- To keep a task's error from reaching its group, wrap it with attempt inside the task, or start it in a background (11.3).

```emel
tasks.start(|| {
  console <- Console
  Exit.attempt(|| handle(conn)) match {
    Success(_)     -> ()
    Failure(cause) -> console.print_error_line(Cause.to_string(cause))
  }
})
```

- attempt is a boundary where a defect can be turned into a value (7.5). Outside attempt, a defect passes through escape as before.
- attempt does not receive an interruption of its own task. If it did, a task could swallow the interruption and keep running. attempt during unwinding does not receive Die either (to keep the defect of a release in the result).

## 11.7 Parallelism `[task.parallel]`

Parallel execution on multiple threads is outside the scope of the first version. In the future, parallel primitives limited to pure functions, and messaging between workers with separate heaps, will be considered. Threads and locks will not be exposed in the language.

## 11.8 Semaphore `[task.semaphore]`

A Semaphore limits how many tasks run a piece of code at the same time. It has a fixed number of permits. Permits are resources opened with a handler member: its init takes them and its release gives them back.

```emel
@intrinsic
pub effect Semaphore {
  suspend handler Permits(n: Int): Permit
  handler TryPermits(n: Int): Permit fails NoPermits
  fn available() -> Int
}

@intrinsic
pub effect Permit {
  fn count() -> Int
}

@intrinsic
pub handler Semaphore(permits: Int): Semaphore

pub error NoPermits

pub fn with_permits[A, E, R](s: use Semaphore, n: Int, f: fn() -> A fails E uses { R }) -> A
  fails E
  uses { R } {
  with _held = s.Permits(n:) { f() }
}

pub fn try_with_permits[A, E, R](
  s: use Semaphore,
  n: Int,
  f: fn() -> A fails E uses { R },
) -> Option[A]
  fails E
  uses { R } {
  Some(with _held = s.TryPermits(n:) { f() }) escape {
    NoPermits -> None
  }
}
```

```emel
with db = Semaphore(permits: 10) {
  rows = Task.map(ids, |id| Semaphore.with_permit(db, || load(id)))
}
```

- `with s = Semaphore(permits: p)` makes a semaphore with p permits. p less than 1 is a defect (`semaphore needs at least 1 permit, but got 0`).
- `x = s.Permits(n: n)` waits until n permits are free and takes them. The release of x gives the n permits back. A release runs however the body ends, so the permits are given back when the body ends with a value, an error, a defect or an interruption, and after the releases of the withs inside the body.
- A task interrupted while it waits in the init of Permits leaves the line without taking any permit. The interruption takes effect there (11.5). The init returns no value, so no release runs (14.2).
- `x = s.TryPermits(n: n)` takes n permits if they are free and no task is waiting on s. Otherwise its init fails with NoPermits. It does not suspend.
- n less than 1 is a defect (`` `Permits` needs at least 1 permit, but got 0 ``). n greater than the number of permits s was made with is a defect (`` `Permits` asked for 4 permits of a semaphore with 3 ``). The same holds for TryPermits, with its name in the message.
- `x.count()` is n.
- `with_permits(s, n, f)` opens Permits and runs f in it, and `try_with_permits(s, n, f)` opens TryPermits and runs f in it, returning `Some` of the value of f, or `None` without running f if the permits cannot be taken. If f itself fails with NoPermits (it opened TryPermits of another semaphore and did not escape it), `try_with_permits` also returns `None`. `with_permit(s, f)` and `try_with_permit(s, f)` are `with_permits(s, 1, f)` and `try_with_permits(s, 1, f)`. All four are plain Emela functions of `Std.Semaphore`.
- Tasks that wait are served in the order they started to wait. Permits given back go to the first waiting task when enough are free for it. While it waits, no task behind it takes permits, even if fewer permits would be enough. Giving permits back does not suspend.
- Permits are counted per opening. Opening Permits of the same semaphore inside the body of another takes further permits.
- Tasks started inside the body do not hold the permits. The permits are given back at the release of the Permits item, which, when the body contains the with of a group or a background, is after its tasks have ended.
- `s.available()` counts the permits that no task holds. Another task can run between `available` and a later call, so `available` cannot be used to check and take atomically.
- A Semaphore is a mutable container (14.6). dbg shows the capability as `<semaphore>`.

## 11.9 Queue `[task.queue]`

A Queue passes values between tasks in order. It holds up to a fixed number of values, and it can be closed to say that no more values will come.

```emel
@intrinsic
pub effect Queue[A] {
  suspend fn offer(value: A) -> () fails QueueClosed
  suspend fn take() -> A fails QueueClosed
  fn try_offer(value: A) -> Bool
  fn try_take() -> Option[A]
  fn size() -> Int
  fn close() -> ()
  fn is_closed() -> Bool
}

@intrinsic
pub handler Queue[A](capacity: Int): Queue[A]

pub error QueueClosed
```

```emel
with jobs = Queue(capacity: 100), tasks = Tasks() {
  tasks.start(|| jobs.offer(job))
  next = jobs.take()
}
```

- `with q = Queue(capacity: c)` makes an empty queue that holds up to c values. c less than 1 is a defect (`queue needs a capacity of at least 1, but got 0`). Its type argument is inferred (`[effect.with]`), or written (`Queue[Job](capacity: 100)`).
- `q.offer(value)` adds value at the end of q. While q holds c values, it waits. `q.take()` removes the value at the front of q and returns it. While q is empty, it waits.
- Tasks that wait to offer and tasks that wait to take are each served in the order they started to wait. A value offered while tasks wait to take goes to the first of them. When a value is taken while tasks wait to offer, the value of the first of them is added at the end and that task resumes. The values therefore come out in the order their offers started.
- A task interrupted while it waits leaves the line. An interrupted offer adds nothing. The interruption takes effect there (11.5).
- `q.try_offer(value)` adds value and returns True if q is neither full nor closed. Otherwise it returns False and adds nothing. A value it adds while tasks wait to take goes to the first of them. `q.try_take()` removes the value at the front and returns it as `Some`, or returns `None` if q is empty. As for take, the first task that waits to offer then adds its value and resumes. Neither is a suspension point.
- `q.size()` is the number of values in q. `q.is_closed()` is whether q has been closed.
- `q.close()` closes q. Closing a closed queue does nothing. After q is closed:
  - the values already in q stay, and `take` and `try_take` return them in order;
  - `take` on q when it is empty fails with QueueClosed, and so do the tasks waiting to take when q is closed;
  - `offer` fails with QueueClosed and adds nothing, and so do the tasks waiting to offer when q is closed; their values are not added;
  - `try_offer` returns False.
- Its release does nothing.
- A Queue is a mutable container (14.6). dbg shows the capability as `<queue>`.

## Deferred (removed) `[task.deferred]`

Removed. A Queue does its work (`[task.queue]`).
