---
title: Request queues, for replying to one chosen waiting task
authors: [somnicattus]
status: draft
issue: 1109
touches: [task, task.request-queue (new), api.std.request-queue (new), lib.layers, module.resolution, trait.builtin, dyn.memory, diag.list, glossary.context]
requires: []
related: []
---

# Request queues, for replying to one chosen waiting task

## Summary

`Std.RequestQueue` adds a request queue, a queue of requests each of which waits for one reply: a task that asks (`desk.ask(request)`) waits until its request is replied to, and a task that takes requests gets them as values of the type `Pending[Q, A]` and replies to them when it chooses, in any order (`desk.reply(p, value)`). A request is open while its ask waits and closes when it is replied to or when the task that asked is interrupted; `reply` and `is_open` return False for a closed one. The module is stable from the start, and it gives the situations that `resume` covers today a primitive of their own.

## Motivation

### No way to resume one chosen waiting task

When several tasks wait, there is no way to choose one of them and let only that one continue:

- Queue and Semaphore serve waiting tasks one at a time in the order they started to wait (`[task.queue]`, `[task.semaphore]`). Deferred resumes every waiting task (`[task.deferred]`).
- A task that asks cannot make a container for its own answer (a Deferred or a Queue) and hand it to the task that answers. A capability cannot leave the with that made it (`[effect.escape]`): it is E4405 where the capability enters the type of the Queue that carries the requests, or of the State that the answering task keeps. The same holds for a container made on the answering side and handed to the asking task. A container made in a with that both sides can see works only when the number of containers is known in advance.

So with the tools of chapter 11, the only way is to wake every waiting task and let each check whether it is its turn and wait again if not. Written with interruptions in mind, this is hard to get right: an answer meant for a task that was interrupted can reach the next one.

Outside chapter 11, a handler can today keep the `resume` of each caller of a suspend fn operation and call the one it chooses. It relies on a handler holding a continuation for as long as it likes, which #1078 proposes to remove. This proposal does not depend on #1078: it gives the situations below a primitive of their own, with or without `resume`.

### Where it is needed

- A manual virtual clock, in the part that wakes the sleeping tasks in the order of their wake-up times when a test calls `advance(ms)`. The rest of such a clock is not what a request queue does: waiting until every task that is going to sleep has done so before the time moves, and setting the time to each sleeper's own wake-up time as it wakes, need to know that no task can make progress. The std TestClock learns that from the runtime function `when_stalled`, which is not public, and a request queue does not tell it.
- A mock whose order of responses the test controls (an Http handler for tests, for example).
- A task that receives requests and answers them in an order different from the order of the requests, or answers several of them at once.

### Request-reply as a primitive

Each of these is a queue of requests where every request gets exactly one reply. A task that wants to handle replies as a stream keeps a Queue of its own and asks from tasks that offer the replies into it, so the primitive only promises one reply per ask.

The shape is the one the specification already has at the boundary with the host, brought between tasks. A call of an `@external suspend fn` waits until the host completes it, and the host learns from an AbortSignal that the caller no longer waits (`[ext.call]`, `[target.js.abort]`). In a request queue, the task that takes a request stands where the host stands:

| At the boundary with the host | In a request queue |
|---|---|
| A call of an `@external suspend fn` waits until the host completes it | `ask` waits until the request is replied to |
| The host function does the work | The task that took the request does the work |
| The AbortSignal aborts when the waiting fiber is interrupted | The request closes when the task that asked is interrupted |
| The host can check the signal and stop | The task that took the request can check `is_open` and stop |
| A completion after the abort reaches no one, since the continuation was discarded | A `reply` to a closed request does nothing and returns False |

#1078 gives the role of letting a waiting task continue to external functions at the boundary with the host, and to Deferred, Queue and Semaphore between tasks. A request queue adds to the second group the one shape it lacks: a reply to one chosen waiting task.

## Proposal

### Syntax

None. The proposal adds a module of the standard library, `Std.RequestQueue`, and the section `[task.request-queue]`.

### Declarations

```emel
@intrinsic
pub effect RequestQueue[Q, A] {
  suspend fn ask(request: Q) -> A fails RequestQueueClosed
  suspend fn take() -> Pending[Q, A] fails RequestQueueClosed
  fn poll() -> Option[Pending[Q, A]]
  fn reply(to: Pending[Q, A], value: A) -> Bool
  fn is_open(pending: Pending[Q, A]) -> Bool
  fn size() -> Int
  fn close() -> ()
}

@intrinsic
pub handler RequestQueue[Q, A](capacity: Int): RequestQueue[Q, A]

@external
pub type Pending[Q, A] uses RequestQueue[Q, A]

@intrinsic
pub fn request[Q, A](pending: Pending[Q, A]) -> Q

pub error RequestQueueClosed
```

### Meaning

The rules are those of `[task.request-queue]` in the diff of `spec/`. In short:

- `with d = RequestQueue(capacity: c)` makes an empty request queue that holds up to c requests that are not taken, closed ones included. Requests that are taken and not replied to are not counted: each of them is a task waiting in `ask`, and their number has no limit, as for tasks waiting in other suspend operations. c less than 1 is a defect.
- `d.ask(request)` adds a request at the end of d and waits for its reply, whose value is the value of the call. While d is full, it first waits for room. `d.take()` removes the request at the front and returns it as a pending request, waiting while d is empty; `d.poll()` does the same without waiting. The lines of waiting tasks are served in order, as for Queue, so requests come out in the order their asks started.
- `p.request()` is the value p was asked with.
- A request is open while its ask waits. It closes when it is replied to, and when the task that asked is interrupted while it waits. Nothing else closes it.
- A task interrupted while `take` waits for a request (while d is empty) leaves the line of tasks waiting to take, and takes no request, as for Queue.
- An interrupted ask does not take its request back. A request waiting for room is not added (as an interrupted offer of a Queue adds nothing), but a request already in d stays there, closed, until it is taken. The task that takes requests sees every request that was added, and decides with `is_open` what to do with a closed one. A request can stand for work with effects (a write, a payment), and whether that work happens is then decided in one place, the task that takes requests, not by the timing of an interruption.
- `d.reply(p, value)` returns True and resumes the task that asked if p is open. That task no longer waits, so an interruption that arrives before it resumes takes effect at its next suspension point, and the value is not lost. If p is closed, reply does nothing and returns False: a second reply, and a reply after the task that asked was interrupted, return False.
- The tasks that asked resume in the order of the replies to them, whichever tasks replied. A task that replies in the order it chooses (the order of wake-up times, the order a test sets) is then sure that the tasks that asked run in that order.
- `reply` and `is_open` of d take only pending requests taken from d. Another request queue's pending request is a defect: the types cannot catch it, since the parameter of an operation does not record a capability, and returning False would make the mistake look like a closed request. A compile-time check, a rule that the capability recorded in an argument of a capability-bound type of E must be the one the operation is called on, would concern every effect and is left for later.
- `d.is_open(p)` tells whether p is open, so that the task that took p can skip work that no one waits for. Another task can run between it and a later reply, so the value of reply is what tells whether a reply arrived.
- A request that is never replied to keeps its ask waiting, until the group of the task that asked ends, as for a Deferred that no one fills. A task that must not wait that long asks inside `Task.timeout` or `race`, whose interruption closes the request. This is the cancellation of a request: it is the asking side's, and it does not stop work the taking side has started.
- ask fails only with RequestQueueClosed. The task that takes a request cannot make the ask fail; an answer that can be a failure is a value of A.
- `d.size()` is the number of requests in d, closed ones included.
- `d.close()` works as for Queue: the requests already in d stay and can be taken, and the asks that wait for replies keep waiting, whether their requests are in d or taken; `take` on a closed, empty d fails with RequestQueueClosed; `ask` on a closed d fails and adds nothing; `reply` and `is_open` work as before.
- `Pending[Q, A]` is a capability-bound type of `RequestQueue[Q, A]`, so a pending request cannot leave the with of d.
- Its release does nothing. dbg shows the capability as `<request queue>`, and a pending request as `<external Pending>`.

### Examples

A task that answers in the order of the requests:

```emel
import Std.RequestQueue.{RequestQueue, Pending, RequestQueueClosed}
import Std.Task.{Task}

## Answers every request with its double, in the order they come.
fn double_all(desk: use RequestQueue[Int, Int]) -> Never fails RequestQueueClosed {
  p = desk.take()
  desk.reply(p, p.request() * 2)
  double_all(desk)
}

fn run() -> Int fails RequestQueueClosed {
  with desk = RequestQueue(capacity: 10), tasks = Task.Group {
    tasks.start(|| double_all(desk))
    desk.ask(21)
  }
}
```

The part of a manual virtual clock that a request queue does. A sleeping task asks with its wake-up time; `advance` collects the requests, replies to the ones that are due in the order of their times, and keeps the others. The tasks it wakes run in that order. It does not wait for tasks that have not asked yet, and it wakes every task that is due for the one time `now`, not each at its own time:

```emel
## Sleeps until the clock passes `at`.
fn sleep_until(desk: use RequestQueue[Int, ()], at: Int) -> () fails RequestQueueClosed {
  desk.ask(at)
}

## Wakes the sleepers whose wake-up time is at most `now`, earliest first,
## and returns the ones that keep sleeping.
fn advance(
  desk: use RequestQueue[Int, ()],
  sleepers: List[Pending[Int, ()]],
  now: Int,
) -> List[Pending[Int, ()]] {
  waiting = List.append(sleepers, drain(desk))
  (due, later) = List.partition(waiting, |p| p.request() <= now)
  List.sort_by(due, |a, b| Ord.compare(a.request(), b.request()))
    |> List.map(|p| desk.reply(p, ()))
  later
}

## Takes every request left in `desk`.
fn drain(desk: use RequestQueue[Int, ()]) -> List[Pending[Int, ()]] {
  desk.poll() match {
    Some(p) -> [p, ..drain(desk)]
    None    -> []
  }
}
```

A pending request cannot be kept in State, in a function or in a handler. The type of a State is written in its alias (`sleepers <- State[List[Pending[Int, ()]]]`), and a capability-bound type written there does not record the capability of the request queue, so the pending requests taken through it are not of that type (E3001). A list, the parameters of a loop expression, and a Queue whose type arguments are inferred hold them, since their types are inferred. So a handler that keeps pending requests between calls of its operations holds only the request queue in a field, and a task keeps the pending requests in the parameters of a loop expression, whose types are inferred; the operations of the handler ask that task.

Handing out only one side: the caller gets a function that can only ask.

```emel
client = |q| desk.ask(q)
```

### Typing rules

- No new rule. `RequestQueue` is an `@intrinsic` effect with ordinary type parameters, and `Pending` is a capability-bound type (`[type.rules]`), so the rules of `[effect.escape]` keep a pending request inside the with of its request queue.
- The type arguments of an item `RequestQueue(...)` are fixed outside the with (`[effect.with]`), so Q and A cannot contain a capability made inside the with.

## Diagnostics

- No new code. The row of E4003 lists RequestQueue among the built-in effects that a handler cannot implement. A capacity less than 1 is a defect (`request queue needs a capacity of at least 1, but got 0`), and so is a pending request of another request queue given to `reply` or `is_open` (``a pending request of another request queue was given to `reply` ``).

## Compatibility

No program changes meaning. The new names are in `Std.RequestQueue` and are used through an import.

The module is stable from the start, not an experimental feature (`[intro.experimental]`). It only adds to std, so it lands in a patch release (`docs/release.md`). There are two further reasons:

- It is what the proposal for #1078 points to in place of keeping `resume`. When `resume` is first deprecated (a warning in a patch release, before its removal in a minor release), the warning sends programs to a request queue, which must then be stable.
- The extensions left for later (`ask_or_withdraw`, and explicit withdrawal through a ticket, in Alternatives) only add operations and do not change the meaning of `ask`, so they can be added to a stable module.

## Implementation

- The runtime holds, for each request queue, the line of requests not taken yet, the lines of tasks waiting for room to ask and waiting to take, and, for each pending request, whether its ask still waits. It is the machinery of Queue (lines served in order; an interrupted task leaves its line) with one more step: the ask of a request stays waiting after the request is taken, until a reply or an interruption. `is_open` reads the state that `reply` needs anyway to return True or False.
- The runtime resumes the tasks that asked in the order of the replies to them.
- Every target (JS, wasm, native) implements it as an intrinsic, as it does Queue and Deferred.
- The std TestClock could be rewritten with it instead of `when_stalled`; that is outside this proposal.

## Alternatives

### Add an address to Deferred

A Deferred is already a container filled once. Giving it a value that refers to it (an address), which can be passed to the answering task, would cover the same situations with fewer new names. It is not chosen because it gives Deferred a second role: a Deferred would need to close at the end of its with (unobservable today), and `complete` through an address would need its own rules. Deferred stays a container shared by the tasks inside its with.

### A reply box opened by the asking task, and an address

The asking task opens a reply box in its own with and gets an address from it, a value that it sends to the answering task through a Queue or State. This is the shape described in #1109. It needs more parts (the box, the address, and a Queue to carry requests), the life of the address needs rules of its own, and sending to an address needs an effect, since an address is not a capability: a value through which a container is written is close to the Ref rejected in `[open.list]` #21. In a request queue the reply box is the waiting `ask` itself, the pending request closes exactly when that `ask` stops waiting, and replying goes through the capability.

### Separate effects for the two sides

The two sides could be separate effects (one with `ask`, one with `take`, `poll`, `reply`, `is_open`, `size` and `close`), implemented by one handler, so that a capability of both (`use E1 + E2`, `[effect.use]`) is passed to each side as only one of them. Deferred and Queue have one effect for both sides, and a program can restrict a side itself with a closure or an effect of its own, so one effect is enough.

### A reply that makes `ask` fail

A variant of `reply` could make the `ask` fail with an error, with the error type as a third type parameter (`RequestQueue[Q, A, E]`). It is not added, now or later: it would let the side that takes requests move the task that asked onto its failure path, which is more than replying gives it. What counts as a failure is decided by the task that asked. An answer that can be a failure is a value of A: an enum with variants for success and for failures, or a function value that the task that asked calls (`RequestQueue[Q, fn() -> Int fails Oops]`, replied to with `|| fail Oops`), so that the failure starts at that call, on the side that asked.

### Being told when a request closes

The host is told of an abort through an event of the AbortSignal, but the task that took a request learns that it closed only by calling `is_open`. An operation that waits until a request closes (`suspend fn until_closed(pending: Pending[Q, A]) -> ()`, used in a `race` with the work) would tell it instead. It is not added, because it would make a request queue a path for interruptions:

- A request queue connects tasks asynchronously: requests and replies are values that each side handles when it chooses. With `until_closed`, an interruption of the task that asked, which comes from the structure that task runs in (its group ending, a `Task.timeout`), would become at once an interruption of work in the task that took the request, which runs in a structure of its own. A task is interrupted only by its own group or background (`[task.interrupt]`); `until_closed` would add a way for one task to interrupt another across a queue, without either of them saying so.
- A stop signal between tasks is already possible, and explicit: a Deferred that both tasks can see, completed by the task that wants the stop and awaited in a `race` by the task that stops (`[task.deferred]`). The task that wants it says so by completing the Deferred; nothing happens to the other task because of how the first one ends.
- `is_open` keeps the closing of a request as a fact that the task that took it reads when it chooses, between the steps of its work. That is all the situations in Motivation need.

### An interrupted ask removes its request from the queue

An ask interrupted while its request is in the queue could remove the request, so that the task that takes requests never sees it. It is not what `ask` does: a request can stand for work with effects, and whether that work happens would then depend on whether the interruption came before or after the request was taken, with no sign of it on the side that takes requests. `ask` keeps the request, closed, and leaves the decision to the task that takes requests, which can skip it after `is_open`.

A task that means its interruption as a withdrawal could use a separate operation, `ask_or_withdraw`: `ask`, except that a request still in the queue is removed when the task is interrupted. It is left for a later proposal, since none of the situations in Motivation needs it. Adding it does not change the meaning of `ask`. Whether it then comes as a primitive of its own or together with tickets (below) is a separate question, for that proposal.

### Explicit withdrawal through a ticket

The task that asks cannot withdraw its request explicitly: it is waiting in `ask`, and nothing that it or another task holds refers to its request. Handing such a thing to another task through State or a closure is not possible either, because there is nothing to hand. Explicit withdrawal needs a value that refers to the request, issued before the wait starts. A later proposal can add it:

```emel
fn issue(request: Q) -> Ticket[Q, A] fails RequestQueueClosed
suspend fn await(ticket: Ticket[Q, A]) -> A
fn withdraw(ticket: Ticket[Q, A]) -> Bool
```

- A ticket is the value on the asking side that a pending request is on the taking side: both refer to the same request. It also holds the reply, which is filled once and awaited, as the value of a Deferred is.
- `issue`, `await` and `withdraw` are operations of `RequestQueue`, called through the capability (`desk.withdraw(t)`), not functions on `Ticket` (`t.withdraw()`). Withdrawing changes the state that the runtime holds for the request queue, and a function on a value that changed it would let anything holding the value change it without the capability, which is the Ref rejected in `[open.list]` #21. Only what reads a value without changing state is a function, as `request` is.
- With tickets, a request no longer belongs to one waiting task: the task that holds the ticket and the tasks that await it can differ. A request then closes only by an operation, and two are needed: one that closes it and leaves it in the queue, and `withdraw`, which removes it if it is not taken yet and returns whether it did, so the task that withdraws learns whether it came in time.
- `ask` is then `issue`, then `await`, closing the request if the task is interrupted while it waits; this has not been tried. `ask_or_withdraw` (above) could be written the same way with `withdraw` in place of closing, but tickets do not require it, and it does not require tickets.
- With tickets, more than one task can await one ticket, so the rule that the tasks that asked resume in the order of the replies has to be restated for them.
- It needs rules of its own (a ticket dropped without `await`, more than one `await`, whether `issue` waits for room), and none of the situations in Motivation needs to know whether a withdrawal came in time, so it is left for a later proposal. Adding it does not change the meaning of `ask`.

### Keep `resume`

Keeping the `resume` of each caller covers these situations today. It is the only shape in which a handler holds a continuation after its body ends, and #1078 proposes to remove it for the reasons given there. Whatever is decided there, a request queue states the request-reply shape directly: the continuation stays with the runtime, and the closing of a pending request follows the waiting ask.

### Wake every waiting task and let it check

Possible with Deferred and Queue, but hard to write correctly when tasks can be interrupted, as described in Motivation.

### Make `when_stalled` public

It tells when no task can make progress, which a virtual clock needs and a request queue does not give. It does not let a task reply to one chosen waiting task, which a mock and an answering task that chooses its own order need. The two do different things; making `when_stalled` public is not part of this proposal.

## Prior art

- Erlang/OTP `gen_server`: a `handle_call` callback can return `noreply` and keep the caller's `From`, and `gen_server:reply(From, Reply)` replies later, in any order.
- Go: a request carries a channel for its reply, and the server sends the reply on it.
- Akka Typed: a message carries a `replyTo` actor reference; the ask pattern makes one for a single reply.
- Tokio: a request sent over an `mpsc` channel carries a `oneshot::Sender` for its reply.

## Open questions

## Decision
