// The Emela JS runtime (the pure subset of 0.20).
//
// Generated code only uses names starting with `$`. Emela identifiers never contain `$`, so they cannot clash.
// For the value representation, see the crate docs (crates/emela-codegen-js/src/lib.rs).
// When inlined, the leading `export ` of each line is stripped, so write `export` only at the start of a line.

// A defect (spec 16.5). An unrecoverable error, thrown with its own class.
// `location` is where a failed assert is (`path:line:column`, spec 13.2), kept outside the message for the test
// runner; undefined for other defects.
export class $Defect extends Error {
  constructor(message, location) {
    super(message);
    this.name = "Defect";
    if (location !== undefined) this.location = location;
  }
}

export function $panic(message) {
  throw new $Defect(message);
}

export function $unreachable() {
  throw new $Defect("unreachable: no match arm matched");
}

// The value of a const (spec 5.6), evaluated by `init` on the first reference and remembered. `cell.state` is 0 (not
// evaluated yet), 1 (being evaluated), 2 (`cell.value` is the value) or 3 (`cell.value` is the defect the evaluation
// raised). A defect is remembered like a value: the value is pure, so evaluating again would raise it again. Its
// message names the const. Referring to a const while it is being evaluated is a defect; that defect keeps its
// message and is not remembered by any const it passes through (each of them would raise it again anyway).
export function $constant(cell, name, init) {
  switch (cell.state) {
    case 2:
      return cell.value;
    case 3:
      throw cell.value;
    case 1: {
      const defect = new $Defect(`const ${name} refers to itself while being evaluated`);
      defect.$selfReference = true;
      throw defect;
    }
  }
  cell.state = 1;
  try {
    const value = init();
    cell.value = value;
    cell.state = 2;
    return value;
  } catch (error) {
    if (error?.name !== "Defect" || error.$selfReference) {
      cell.state = 0;
      throw error;
    }
    // The remembered defect keeps the location of a failed assert.
    const defect = new $Defect(`while evaluating const ${name}: ${error.message}`, error.location);
    cell.value = defect;
    cell.state = 3;
    throw defect;
  }
}

// A failure (spec chapter 7). Errors are returned as values (16.5). `fail e` returns `new $Fail(e)`,
// and if the result of a fallible call is a `$Fail`, it is passed on to the caller or to an escape.
// `error` is the error value, and its `$tag` holds a per-error marker (`{ show }`).
//
// The entry module and the test runner do not load the $Fail class, so they recognize it by a `Symbol.for` key.
// The function under the key returns the display of an unhandled error (`NotFound(id: 1)`).
export class $Fail {
  constructor(error) {
    this.error = error;
  }

  // Notes added when other fibers failed too (11.2) follow the display, one per line.
  [Symbol.for("emela.fail")]() {
    const shown = this.error.$tag.show(this.error);
    return this.notes === undefined ? shown : [shown, ...this.notes].join("\n");
  }
}

// Turns an exception thrown by an external function (spec 12.5) into a defect. A defect (raised inside an Emela
// callback) is kept as is, and so is the runtime's own interruption, which a write of the bundled std raises on a
// closed standard output (`$output`). The message is prefixed with the exception's name (`TypeError: …`).
export function $foreign(error) {
  if (error instanceof $Interrupted) return error;
  if (error instanceof Error) {
    return error.name === "Defect" ? error : new $Defect(`${error.name}: ${error.message}`);
  }
  return new $Defect(`uncaught exception: ${String(error)}`);
}

// Called an external function with no `@external` for the build target (one not reachable from the entry).
export function $noExternal(name) {
  throw new $Defect(`external function \`${name}\` is not available on this target`);
}

// Replaces unpaired surrogates in a string received from the host with the replacement character (spec 12.5).
export function $wellFormed(s) {
  if (typeof s !== "string") return s;
  if (typeof s.toWellFormed === "function") return s.toWellFormed();
  return s.replace(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/g, "\uFFFD");
}

// ---- Suspension and resumption (spec 8.4, 14.5, 16.5) ----
//
// Suspending functions are generators, and suspending calls are chained with `yield*`. A call to a suspend fn
// operation is `yield $perform(op, args)`, an `@external suspend fn` is `yield $await(promise)`, and a fiber
// operation that waits (join, Deferred.await, ...) is `yield` of a `$FiberRequest`; the request is sent up to the
// scheduler ($step) that runs the fiber's outermost generator. The scheduler makes a resume per request and calls the
// operation's implementation. If resume is called right away inside the implementation, execution continues
// without suspending (14.5, item 3). If it is called later, the continuation runs inside that call.

class $Perform {
  constructor(op, args) {
    this.op = op;
    this.args = args;
  }
}

class $Await {
  constructor(promise, controller, name) {
    this.promise = promise;
    // The name of the external function, for the defect of an exhaustion.
    this.name = name;
    // The AbortController whose signal was passed to the external function (12.2); aborted when the waiting
    // continuation is dropped.
    this.controller = controller;
  }
}

// A yield for fairness (11.1): the fiber goes to the end of the queue.
const $PAUSE = Object.freeze({});

// A request of a fiber operation (chapter 11). `run(fiber, wake, wait)` returns what to pass to the waiting fiber
// right away (`{ mode, value }`), or undefined to suspend it until `wake(mode, value)` is called. A `closing` request
// (a scope waiting for its children) is not cut short when the run is unwound.
//
// `wake("served", value)` continues with `value` even if an interruption arrived after the wake: the fiber was given
// what it waited for (permits, a value of a queue) and no longer waits, so the interruption takes effect at its next
// suspension point instead, and nothing it was given is lost (11.9, 11.10). A request that keeps the fiber in a line
// sets `wait.onDrop` to leave the line when the fiber is interrupted while it waits.
//
// `op` is the name of the operation and `target` what answers it (a cell of `$cell`, or a `$Scope`), for the
// exhaustion below.
class $FiberRequest {
  constructor(run, op, target, closing = false) {
    this.run = run;
    this.op = op;
    this.target = target;
    this.closing = closing;
  }
}

export function $perform(op, args) {
  return new $Perform(op, args);
}

export function $await(promise, controller, name) {
  return new $Await(promise, controller, name);
}

// A controller for the AbortSignal passed as the last argument of a suspend fn external function (12.2).
export function $abortable() {
  return new AbortController();
}

// ---- Fairness (11.1) ----
//
// Every suspending call in a suspending function spends one unit of the running fiber's budget
// (`$spend() && (yield $pause())`). When it runs out, the fiber yields: it goes to the end of the queue, and every
// `$HOST_EVERY`th yield of a run goes through the host's event loop instead, so host callbacks (timers, I/O) run
// too. The count does not depend on time, so the order of the fibers is the same on every run.
const $BUDGET = 1000;
const $HOST_EVERY = 16;

const $later = typeof setImmediate === "function" ? setImmediate : (f) => setTimeout(f, 0);

export function $spend() {
  const fiber = $current;
  return fiber !== null && --fiber.budget <= 0;
}

export function $pause() {
  return $PAUSE;
}

// ---- Exhaustion (experimental `generator`, the proposal `exhaustion`) ----
//
// With the feature, nothing yields for fairness: a fiber runs until it waits. The fibers that can run run in the order
// in which they became able to: a woken one when it is woken, a started one when its starter next waits or ends
// (`$Root#started`). The completions of the host are taken after at most `$HOST_SWITCHES` switches.
//
// A run ends with a defect when nothing can run and nothing can wake what waits. A group or a background finds it for
// itself (local exhaustion), whatever runs outside: every fiber it runs waits, and for something answered inside it.
// Everything that answers a wait inside a run has an age (`seq`, from `$ages`), and a capability only reaches the code
// inside the with that made it. So a wait is answered inside a scope exactly when what answers it is not older than
// the with of the scope (`$Scope#from`), and inside every scope around that one too. Each scope counts its fibers,
// those of the scopes inside it included, and those among them that wait inside it; the two are compared where either
// changes, and an equal scope is exhausted once the running fiber has stopped (`$Root#settle`).
//
// The rest is found when the host reports that it will deliver no more completions (`$Root#stalled`): the defect is
// raised where the root fiber waits, so it ends the program unless `Exit.attempt` observes it.
let $exhaustion = false;
let $ages = 0;
const $HOST_SWITCHES = 1000;
const $NOTES = 10;

// Called once at the top of a program that enables the feature.
export function $useExhaustion() {
  $exhaustion = true;
}

// Names a cell (a Deferred, a Semaphore, a Queue) for the notes.
export function $label(cell, name) {
  cell.label = name;
}

// The with of `scope` began when the cell `mark` was made.
export function $since(scope, mark) {
  scope.from = mark.seq;
}

// The defect `message` with a note for each of the waits, in the order they started. `body` is the fiber that runs the
// body of the with (or of main).
function $exhausted(message, waits, body) {
  const lines = [message];
  for (const wait of waits.slice(0, $NOTES)) {
    if (wait.host !== undefined) {
      lines.push(`note: a task waits for \`${wait.host}\``);
      continue;
    }
    const who = $runsFor(wait.fiber, body) ? "the body" : "a task";
    const of = wait.target?.label === undefined ? "" : ` of \`${wait.target.label}\``;
    lines.push(`note: ${who} waits in \`${wait.op}\`${of}`);
  }
  if (waits.length > $NOTES) lines.push(`note: and ${waits.length - $NOTES} more tasks wait`);
  return new $Defect(lines.join("\n"));
}

// Whether `fiber` is `body`, or runs the body of a generator for a `next` that `body` waits for.
function $runsFor(fiber, body) {
  for (let f = fiber; f !== null; f = $nextOf(f)) if (f === body) return true;
  return false;
}

// Attaches the handler and operation names to a suspend fn operation implementation `f` (used in the defect message for a second resume).
export function $suspendOp(handler, op, f) {
  f.$where = `operation \`${op}\` of handler \`${handler}\``;
  f.$op = op;
  // Older than every scope: who resumes it, if anyone, is outside them.
  f.$handler = { label: handler, kind: handler, seq: 0 };
  return f;
}

const $GeneratorPrototype = Object.getPrototypeOf(function* () {}).prototype;

function $isGenerator(x) {
  return typeof x === "object" && x !== null && $GeneratorPrototype.isPrototypeOf(x);
}

// When a suspending call turns out to call a non-suspending function (or fn operation), return its value as is.
export function* $maybe(result) {
  return $isGenerator(result) ? yield* result : result;
}

// ---- The scheduler (spec chapter 11, 14.5) ----
//
// A run (main or a test function) is a `$Root`, a scheduler of fibers on one thread. Every fiber is advanced by
// `$step`, and only one runs at a time: a fiber woken by another (a child that ended, a completed Deferred) is put
// on the queue and runs after the running one suspends. Tasks run in the order they were queued, so the order of
// switches is the same on every run. A resume called from a host callback queues the continuation and drains the
// queue inside that call, so the continuation runs inside the resume (14.5, item 4).
//
// Fairness (11.1) is the `$pause` request above: the fiber goes back to the end of the queue.

// The fiber being stepped, or null outside the scheduler (in host callbacks).
let $current = null;

// The runs that have not ended: the ones a closed standard output interrupts (`$output`).
const $roots = new Set();

class $Root {
  constructor(done) {
    this.done = done;
    this.over = false;
    $roots.add(this);
    // Tasks (functions) waiting to run, and whether the queue is being drained.
    this.queue = [];
    this.running = false;
    // Continuations waiting for a resume, a promise or a fiber request (`{ gen, end, fiber, live, closing }`), in
    // the order they started waiting.
    this.waits = new Set();
    // Fibers that have not ended.
    this.fibers = new Set();
    // A run of `$sync`: it never waits, so yields for fairness continue at once.
    this.sync = false;
    // The number of yields for fairness so far.
    this.pauses = 0;
    // Waiting for the run to stall (`$whenStalled`): `{ at, seq, resolve }`.
    this.sleepers = [];
    this.sleeperSeq = 0;
    // The rest is used only with `$exhaustion`. The root fiber; the tasks started by the running fiber, which become
    // able to run when it stops; the scopes that may be exhausted; whether the queue waits for a turn of the host;
    // whether the defect of a global exhaustion is unwinding the root fiber; and how many `$Generator#serve` are queued.
    this.main = null;
    this.started = [];
    this.suspects = [];
    this.paused = false;
    this.dying = false;
    this.serves = 0;
  }

  // Called when nothing can go on: no fiber is runnable and the host has nothing pending (the event loop is empty).
  // Wakes the sleeper with the earliest time (the earliest call among equal times), which is how TestClock moves
  // its time forward (8.8). With no sleeper, unwinds the run as interrupted.
  stalled() {
    if (this.over) return;
    if (this.sleepers.length === 0) {
      if ($exhaustion) this.hostDone();
      else this.interrupt();
      return;
    }
    let first = 0;
    for (let i = 1; i < this.sleepers.length; i++) {
      const a = this.sleepers[i];
      const b = this.sleepers[first];
      if (a.at < b.at || (a.at === b.at && a.seq < b.seq)) first = i;
    }
    const [sleeper] = this.sleepers.splice(first, 1);
    // Through a macrotask: the host does not report a stall again after a handler that only settled promises.
    $later(() => sleeper.resolve());
  }

  finish(ok, value) {
    if (this.over) return;
    this.over = true;
    $roots.delete(this);
    this.queue = [];
    this.started = [];
    this.suspects = [];
    // Stops what the continuations that will not be resumed still wait for (timers, requests), so the host can
    // exit.
    for (const wait of this.waits) wait.controller?.abort();
    this.waits.clear();
    this.sleepers = [];
    this.done(ok, value);
  }

  // The root fiber (main or the test function) ended.
  rootEnded(ok, value) {
    this.finish(ok, value);
  }

  schedule(task) {
    this.queue.push(task);
    if (!this.running && !this.paused) this.drain();
  }

  // Runs `task` once the running fiber stops (`$exhaustion`), or queues it at once.
  start(task) {
    if ($exhaustion) this.started.push(task);
    else this.schedule(task);
  }

  // The running fiber waits or ended (`$exhaustion`): the tasks it started can run, and a scope whose fibers all wait
  // inside it is exhausted, the innermost first.
  settle() {
    if (this.started.length > 0) {
      for (const task of this.started) this.queue.push(task);
      this.started = [];
    }
    // A queued `$Generator#serve` can still wake fibers that wait for a generator.
    while (this.suspects.length > 0 && this.serves === 0 && !this.over) {
      const suspects = this.suspects;
      this.suspects = [];
      for (const scope of suspects) {
        if (!scope.ended && scope.blocked === scope.total) this.exhaust(scope);
      }
    }
  }

  // Counts `wait` in the scopes that answer it (`by` 1), or no longer (`by` -1).
  block(wait, by) {
    const target = wait.target;
    const first = target instanceof $Generator ? target.parent : wait.fiber.inner;
    for (let scope = first; scope !== null; scope = scope.parent) {
      if (target.seq < scope.from) continue;
      scope.blocked += by;
      if (scope.blocked === scope.total) this.suspects.push(scope);
    }
  }

  // Counts a fiber forked into `scope` (`by` 1), or that ended (`by` -1).
  count(scope, by) {
    for (let s = scope; s !== null; s = s.parent) {
      s.total += by;
      if (s.blocked === s.total) this.suspects.push(s);
    }
  }

  // What the fibers inside `scope` (all of them for null) wait for, in the order they started to wait. A scope that
  // waits for its tasks is left out, since the tasks are listed, and so is the caller of an operation whose
  // implementation waits itself. So is the `next` that a generator is running for, since what holds it is in the
  // body, and code stopped at a `yield`, which only its generator continues.
  waiting(scope) {
    return [...this.waits].filter(
      (wait) =>
        !wait.closing &&
        !wait.implWaits?.() &&
        !(wait.target instanceof $Generator && (wait.op === "yield" || $nextOf(wait.target.fiber) === wait.fiber)) &&
        (scope === null || wait.fiber.inside(scope)),
    );
  }

  // Closes the exhausted `scope`: its fibers are interrupted, and it ends with `defect`. What is left when that moves
  // nothing waits in releases, which are cut short.
  exhaust(scope, defect) {
    const before = this.waits.size;
    if (!scope.exhausted) {
      scope.exhausted = true;
      scope.close(
        defect ??
          $exhausted(`deadlock in ${scope.background ? "Task.Background" : "Task.Group"}`, this.waiting(scope), scope.fiber),
      );
    }
    if (this.waits.size === before) this.cut((wait) => wait.fiber.inside(scope));
  }

  // The host will deliver no more completions while something still waits (global exhaustion): the root fiber gets the
  // defect where it waits, or the scope whose tasks it waits for ends with it.
  hostDone() {
    const waits = this.waiting(null);
    const host = waits.find((wait) => wait.host !== undefined);
    const defect = $exhausted(
      host === undefined ? "deadlock" : `the host will not complete \`${host.host}\``,
      waits,
      this.main,
    );
    const wait = waits.filter((w) => $runsFor(w.fiber, this.main)).at(-1);
    let fiber = this.main;
    while (fiber.nexting?.fiber) fiber = fiber.nexting.fiber;
    const scope = fiber.inner;
    this.running = true;
    this.dying = true;
    try {
      if (wait !== undefined) {
        // The host is told that nothing waits any more (12.2).
        wait.controller?.abort();
        wait.wake("throw", defect);
      }
      else if (scope?.bodyDone) this.exhaust(scope, defect);
      else this.interrupt();
    } finally {
      this.running = false;
    }
    this.drain();
    // The host reports again only after more work went through it.
    if (!this.over) $later(() => {});
  }

  // Runs the queued tasks in order. The queue is read from a moving head instead of `shift`, which
  // copies the rest of a long array: with many thousands of fibers queued at once, each would cost
  // the length of the queue. The consumed prefix is cut off once it is most of the array, and when
  // the drain stops. A task may replace the queue (`finish`); reading starts over from the new one.
  drain() {
    this.running = true;
    let q = this.queue;
    let i = 0;
    let switches = 0;
    try {
      while (!this.over) {
        if (q !== this.queue) {
          q = this.queue;
          i = 0;
        }
        if (i >= q.length) break;
        if ($exhaustion && !this.sync && ++switches > $HOST_SWITCHES) {
          this.paused = true;
          $later(() => {
            this.paused = false;
            if (!this.running) this.drain();
          });
          break;
        }
        const task = q[i++];
        if (i > 4096 && i * 2 > q.length) {
          q.splice(0, i);
          i = 0;
        }
        task();
        if ($exhaustion) this.settle();
      }
    } finally {
      if (q === this.queue && i > 0) q.splice(0, i);
      this.running = false;
    }
  }

  // Unwinds the run as interrupted (14.5): every fiber is interrupted, and every waiting continuation is thrown
  // `$Interrupted` at once, which runs the releases of its open withs from the inside (the `finally` blocks). This
  // also cuts short releases left suspended, which are otherwise not interrupted (11.4). Only scopes waiting for
  // their children keep waiting, since the children are unwound too. A release may suspend again; if it is resumed
  // the unwinding goes on, and if it is left suspended, calling this again cuts it short and goes on outward.
  interrupt() {
    if (this.over) return;
    for (const fiber of this.fibers) {
      if (!fiber.unwinding && !fiber.pending.includes(null)) fiber.pending.push(null);
    }
    this.cut(() => true);
    if (!this.running) this.drain();
  }

  // Throws `$Interrupted` at every waiting continuation that `chosen` picks, also in a release.
  cut(chosen) {
    const waits = [...this.waits].reverse().filter((wait) => !wait.closing && chosen(wait));
    for (const wait of waits) {
      // An operation's implementation waits only before it resumes (after resume it does not suspend, E4305), and
      // is unwound by dropping its caller (`unwindImpl`). One whose caller was dropped earlier is in a release that
      // is cut short here.
      const main = wait.end === wait.fiber.end;
      if (!wait.live || (!main && !wait.end.orphaned)) continue;
      const fiber = wait.fiber;
      $drop(this, wait, () => {
        $step(this, fiber, wait.gen, wait.end, "throw", main ? fiber.deliver() : new $Interrupted());
      });
    }
  }
}

// A fiber (11.1). The root fiber runs main or a test function; the others are forked into a scope.
class $Fiber {
  constructor(root, scope) {
    this.root = root;
    // The `$Scope` it was forked into, or the `$Generator` whose body it runs; null for the root fiber.
    this.scope = scope;
    // The innermost scope it is in: the last one whose body runs on it, or `scope`.
    this.inner = scope;
    // The main continuation's wait while it is suspended.
    this.wait = null;
    // Interruptions not yet delivered: null (the whole fiber) or a `$Scope` whose body runs on this fiber.
    this.pending = [];
    // An interruption of the whole fiber has been delivered; it is unwinding.
    this.unwinding = false;
    // Scopes whose body is unwinding by an interruption delivered to this fiber (until the scope receives it).
    this.unwinds = new Set();
    // Above 0 while it runs a release or a scope waits for its children; interruptions wait until then (11.4).
    this.holds = 0;
    // The number of scopes whose body runs on this fiber (the depth of the next one).
    this.scopes = 0;
    // The `yield` it is stopped at (an entry of `$Generator#values`), and the generator whose `next` it waits for.
    this.stopped = null;
    this.nexting = null;
    // The run-time scope of a background whose release waits for its tasks on this fiber.
    this.waiting = null;
    // Once it ended: `{ ok, value }`, and the cause (a `$Cause`, or null when it returned a value).
    this.result = undefined;
    this.cause = null;
    // Called once when it ends.
    this.watchers = [];
    // Suspending calls left before it yields for fairness (11.1).
    this.budget = $BUDGET;
    this.end = (ok, value) => this.finish(ok, value);
    root.fibers.add(this);
  }

  // Calls the forked function `f` and steps what it returns.
  begin(f) {
    if (this.pending.length > 0) {
      this.finish(false, new $Interrupted());
      return;
    }
    const prev = $current;
    $current = this;
    let r;
    try {
      r = f();
    } catch (error) {
      this.finish(false, error);
      return;
    } finally {
      $current = prev;
    }
    if ($isGenerator(r)) $step(this.root, this, r, this.end, "next", undefined);
    else this.finish(true, r);
  }

  finish(ok, value) {
    if (this.result !== undefined) return;
    this.result = { ok, value };
    this.cause = ok
      ? value instanceof $Fail
        ? new $Cause($CAUSE_FAIL, value)
        : null
      : $isInterrupted(value)
        ? new $Cause($CAUSE_INTERRUPT, undefined)
        : new $Cause($CAUSE_DIE, value);
    this.wait = null;
    this.root.fibers.delete(this);
    if (this.scope === null) {
      this.root.rootEnded(ok, value);
      return;
    }
    if ($exhaustion) this.root.count(this.scope, -1);
    this.scope.childEnded(this);
    const watchers = this.watchers;
    this.watchers = [];
    for (const watch of watchers) watch();
  }

  // Asks the fiber to unwind as interrupted (11.4). `target` is null for the whole fiber, or a scope whose body
  // runs on this fiber (only that body unwinds). It takes effect at the fiber's next suspension point, and not while
  // it runs a release.
  interrupt(target) {
    if (this.result !== undefined || this.unwinding) return;
    if (target === null ? this.pending.includes(null) : this.pending.includes(target) || this.unwinds.has(target)) {
      return;
    }
    this.pending.push(target);
    // The release of a background that waits for its tasks passes the interruption on to them (11.3).
    if (this.waiting !== null) this.waiting.interruptedWhileWaiting();
    if (this.holds > 0) return;
    // The body of a scope that is stopped at a `yield` unwinds when the generator continues (`$Generator#go`).
    if (target !== null && $isStopped(this)) return;
    this.unwindWait();
  }

  // Unwinds the wait of the main continuation by the outermost pending interruption.
  unwindWait() {
    const wait = this.wait;
    if (wait === null || !wait.live) return;
    $drop(this.root, wait, () => $step(this.root, this, wait.gen, wait.end, "throw", this.deliver()));
    if (!this.root.running) this.root.drain();
  }

  // Whether `scope` runs this fiber, directly or through a scope inside it.
  inside(scope) {
    for (let s = this.inner; s !== null; s = s.parent) if (s === scope) return true;
    return false;
  }

  // Whether an interruption is to be delivered at the next suspension point: one is pending, or one delivered
  // earlier is still unwinding (code that caught a failure on the way, such as an escape of a `$Fail` an inner
  // scope returned, is unwound again).
  interrupting() {
    return this.holds === 0 && (this.pending.length > 0 || this.unwinding || this.unwinds.size > 0);
  }

  // Whether an interruption delivered to this fiber is unwinding it.
  isUnwinding() {
    return this.unwinding || this.unwinds.size > 0;
  }

  // Takes the outermost interruption (pending or unwinding) and returns the exception that unwinds it.
  deliver() {
    let target = null;
    if (!this.unwinding && !this.pending.includes(null)) {
      for (const scope of [...this.pending, ...this.unwinds]) {
        if (target === null || scope.depth < target.depth) target = scope;
      }
    }
    if (target === null) {
      this.unwinding = true;
      this.pending = [];
      this.unwinds.clear();
    } else {
      this.pending = this.pending.filter((scope) => scope !== target);
      this.unwinds.add(target);
    }
    return new $Interrupted(target);
  }

  // Continues the main continuation queued with `mode` and `value`. If an interruption arrived in the meantime, it is
  // delivered instead, unless the fiber was `served` (`$FiberRequest`).
  resume(gen, end, mode, value, served = false) {
    if (!served && mode !== "throw") {
      if (end === this.end ? this.interrupting() : end.orphaned && this.holds === 0) {
        mode = "throw";
        value = end === this.end ? this.deliver() : new $Interrupted();
      }
    }
    $step(this.root, this, gen, end, mode, value);
  }

  // Calls `settled()` once the fiber has ended: right away (returning its result) or later (passing its result to
  // `wake`). `settled` returns `{ mode, value }`.
  watch(wake, settled) {
    if (this.result !== undefined) return settled();
    this.watchers.push(() => {
      const now = settled();
      wake(now.mode, now.value);
    });
    return undefined;
  }
}

// Runs the generator `gen` that called a suspending function to completion. `done(ok, value)` is called with
// `(true, return value)` when it finishes and `(false, exception)` on a defect. It is not called while it stays
// suspended without resume.
// Returns the function the launcher calls when the event loop runs dry (`$Root#stalled`). It wakes the earliest
// TestClock sleeper if any. Otherwise, if the run has not ended, it unwinds the run as interrupted, running the
// releases of the open withs (`$Root#interrupt`), and then `done(false, …)` is called with `$Interrupted` (or a
// defect a release raised).
export function $start(gen, done) {
  const root = new $Root(done);
  const main = new $Fiber(root, null);
  root.main = main;
  root.schedule(() => $step(root, main, gen, main.end, "next", undefined));
  return () => root.stalled();
}

// The stall functions (`$start`'s result) of the launches of exported functions that have not ended.
const $exportLaunches = new Set();
let $exportWatching = false;

// Runs the generator `gen` of an exported function that may suspend as one launch (16.6.2), and returns a Promise of
// its value. The Promise rejects with the defect or the interruption the launch ends with. When the host reports that
// its event loop is empty (`beforeExit`, where the host has one), the launches that have not ended are stalled, as
// the launcher does for main.
export function $export(gen) {
  return new Promise((resolve, reject) => {
    let ended = false;
    let stalled;
    stalled = $start(gen, (ok, value) => {
      ended = true;
      $exportLaunches.delete(stalled);
      if (ok) resolve(value);
      else reject(value);
    });
    if (ended) return;
    $exportLaunches.add(stalled);
    if (!$exportWatching && typeof globalThis.process?.on === "function") {
      $exportWatching = true;
      globalThis.process.on("beforeExit", () => {
        for (const stall of [...$exportLaunches]) stall();
      });
    }
  });
}

// The `fetch` of an HTTP service (`[lib.http-service]`): runs `launch()` (a `$export` of the entry for `request`) and
// returns a Promise of the response. The Promise resolves when the launch hands over the response (`respond` of
// `http.mjs`), before the launch ends; the end of the launch goes to `ctx.waitUntil` where the host has it (Cloudflare
// Workers). A launch that ends with a defect or an interruption before it answers rejects the Promise; one that ends
// so after it answered writes the line `serve.mjs` writes for a rejected Promise to standard error.
// The function that answers goes on the request under a registered symbol, because `respond` is in another module.
export function $serve(request, ctx, launch) {
  return new Promise((resolve, reject) => {
    let answered = false;
    request[Symbol.for("emela.respond")] = (outgoing) => {
      answered = true;
      resolve(outgoing);
    };
    const end = launch().then(resolve, (e) => {
      if (!answered) return reject(e);
      globalThis.console.error(e?.name === "Interrupted" ? "interrupted" : `defect: ${e?.message ?? e}`);
    });
    if (typeof ctx?.waitUntil === "function") ctx.waitUntil(end);
  });
}

// A continuation unwound while interrupted (11.4, 14.5). Thrown into a fiber when it is interrupted, by `$sync`
// when a suspend operation inside a non-suspending function is not resumed in place, and by `Cause.raise` of an
// Interrupt. It unwinds like a defect, but `Exit.attempt` does not catch it. `scope` is the scope whose body is
// being interrupted, or null when the whole fiber is. The launcher and the test runner report it as `interrupted`.
export class $Interrupted extends Error {
  constructor(scope = null) {
    super("interrupted");
    this.name = "Interrupted";
    this.scope = scope;
  }
}

// Runs a suspending call inside a non-suspending function to completion in place (InstantClock, 8.7).
// When R is Immediate, a suspend operation is either resumed in place or dropped without being
// resumed; if dropped, throws $Interrupted. Returns `result` as is when it is not a generator.
export function $sync(result) {
  if (!$isGenerator(result)) return result;
  let out;
  const root = new $Root((ok, value) => {
    out = { ok, value };
  });
  root.sync = true;
  const fiber = new $Fiber(root, null);
  root.main = fiber;
  root.schedule(() => $step(root, fiber, result, fiber.end, "next", undefined));
  const exhausted = $exhaustion && out === undefined ? $syncExhausted(root, fiber) : undefined;
  // Not resumed in place: unwind it right away, running the releases of its open withs (14.5).
  // Each round cuts short the releases left suspended, so this ends.
  while (out === undefined && root.waits.size > 0) root.interrupt();
  if (exhausted !== undefined) {
    root.over = true;
    $roots.delete(root);
    throw $withRelease(exhausted, out?.ok === false ? out.value : undefined);
  }
  if (out === undefined) {
    root.over = true;
    $roots.delete(root);
    throw new $Interrupted();
  }
  if (!out.ok) throw out.value;
  return out.value;
}

// The defect of code in a non-suspending function that stopped (`$exhaustion`): nothing outside can wake what it waits
// for, so its with is exhausted. The driver is the handler that would answer the innermost wait.
function $syncExhausted(root, body) {
  const waits = root.waiting(null);
  return $exhausted(`deadlock in ${waits.at(-1)?.target?.kind}`, waits, body);
}

// `exhausted`, with a note on the defect `error` of a release that ran after it, if there is one.
function $withRelease(exhausted, error) {
  if (error !== undefined && !$isInterrupted(error)) {
    new $Cause($CAUSE_DIE, exhausted).note(new $Cause($CAUSE_DIE, error));
  }
  return exhausted;
}

// A call to a suspend fn operation inside a non-suspending function.
export function $syncPerform(op, args) {
  return $sync(
    (function* () {
      return yield $perform(op, args);
    })(),
  );
}

// A request to the scheduler (`Deferred.await`, `Permits`, `offer`, `take`) inside a non-suspending function
// (issue #942). The capability was made where R is Immediate, so no other fiber can serve it later.
export function $syncWait(request) {
  return $sync(
    (function* () {
      return yield request;
    })(),
  );
}

// Advances `gen` (a continuation of `fiber`) with `mode` ("next" or "throw") and `input` until it next suspends or
// finishes. When it finishes, calls `end(ok, value)`. While it is suspended, it is in `root.waits`.
function $step(root, fiber, gen, end, mode, input) {
  const prev = $current;
  $current = fiber;
  try {
    $advance(root, fiber, gen, end, mode, input);
  } finally {
    $current = prev;
  }
}

function $advance(root, fiber, gen, end, mode, input) {
  const main = end === fiber.end;
  for (;;) {
    if (root.over) return;
    let r;
    try {
      r = gen[mode](input);
    } catch (error) {
      end(false, error);
      return;
    }
    if (r.done) {
      end(true, r.value);
      return;
    }
    const request = r.value;
    // An interruption takes effect when the fiber reaches a suspension point, unless it runs a release (11.4).
    if (main && fiber.interrupting()) {
      mode = "throw";
      input = fiber.deliver();
      continue;
    }
    // The same for an implementation whose caller was interrupted while it waited for it (`unwindImpl`).
    if (!main && end.orphaned && fiber.holds === 0) {
      mode = "throw";
      input = new $Interrupted();
      continue;
    }
    const closing = request instanceof $FiberRequest && request.closing;
    const wait = { gen, end, fiber, live: true, closing, controller: undefined, onDrop: undefined, unwindImpl: undefined };
    if ($exhaustion) $describe(wait, request);
    const suspend = () => {
      root.waits.add(wait);
      if (wait.counts) root.block(wait, 1);
      if (main) fiber.wait = wait;
      else end.track?.(wait);
    };
    // Takes the suspended `gen` back to continue it, unless it was unwound in the meantime (`$Fiber#interrupt`,
    // `$Root#interrupt`).
    const take = () => {
      if (!wait.live) return false;
      wait.live = false;
      root.waits.delete(wait);
      if (wait.counts) root.block(wait, -1);
      if (fiber.wait === wait) fiber.wait = null;
      return true;
    };
    // Within the same fiber it continues on the spot; otherwise it is queued.
    const cont = (mode, value) => {
      if (!take()) return;
      const served = mode === "served";
      if (served) mode = "next";
      if ($current === fiber) $step(root, fiber, gen, end, mode, value);
      else root.schedule(() => fiber.resume(gen, end, mode, value, served));
    };
    if (request === $PAUSE) {
      fiber.budget = $BUDGET;
      if (root.sync) {
        mode = "next";
        input = undefined;
        continue;
      }
      suspend();
      const go = () => {
        if (take()) fiber.resume(gen, end, "next", undefined);
      };
      if (++root.pauses % $HOST_EVERY === 0) $later(() => root.schedule(go));
      else root.queue.push(go);
      return;
    }
    wait.wake = cont;
    if (request instanceof $Await) {
      // The function answered on the spot, so there is nothing to wait for.
      if ($exhaustion && typeof request.promise?.then !== "function") {
        mode = "next";
        input = request.promise;
        continue;
      }
      wait.controller = request.controller;
      suspend();
      // A host exception (rejection) becomes a defect and is thrown at the waiting point (12.5).
      Promise.resolve(request.promise).then(
        (value) => cont("next", value),
        (error) => cont("throw", $foreign(error)),
      );
      return;
    }
    const now =
      request instanceof $FiberRequest ? request.run(fiber, cont, wait) : $performOp(root, fiber, cont, request, wait);
    if (now === undefined) {
      suspend();
      return;
    }
    mode = now.mode;
    input = now.value;
  }
}

// Notes on `wait` what it waits for (`$exhaustion`): the external function (`host`), or the operation (`op`) and what
// answers it (`target`). It `counts` in the scopes around it when only the program can answer it. The caller of an
// operation does not: while the implementation runs it is the one that waits, and after that only a resume that was
// kept somewhere, perhaps by the host, continues the caller.
function $describe(wait, request) {
  wait.host = undefined;
  wait.op = undefined;
  wait.target = undefined;
  wait.counts = false;
  if (request instanceof $Await) wait.host = request.name;
  else if (request instanceof $FiberRequest) {
    wait.op = request.op;
    wait.target = request.target;
    wait.counts = true;
  } else {
    wait.op = request.op?.$op;
    wait.target = request.op?.$handler;
  }
}

// Calls a suspend fn operation's implementation with a fresh resume as the last argument. Returns what to pass to the continuation
// right away (`{ mode, value }`) if any, or undefined if it suspended.
//
// What is passed to the continuation is exactly one of: the resumed value, a failure of the implementation (`$Fail`, which becomes the
// value of the operation call), or a defect, whichever comes first. A failure of the implementation after resume becomes a defect.
function $performOp(root, fiber, cont, request, wait) {
  const where = request.op?.$where ?? "a suspend operation";
  let sync = true;
  let now;
  let used = false;
  const pass = (mode, value) => {
    used = true;
    if (sync) now = { mode, value };
    else cont(mode, value);
  };
  const resume = (value) => {
    if (root.over) return undefined;
    if (used) throw new $Defect(`resume called twice in ${where}`);
    pass("next", value);
    return undefined;
  };
  const settled = (ok, value) => {
    if (!ok) {
      if (used) root.finish(false, value);
      else pass("throw", value);
    } else if (value instanceof $Fail) {
      if (used) root.finish(false, new $Defect(`${where} failed after resume: ${value[Symbol.for("emela.fail")]()}`));
      else pass("next", value);
    }
  };
  try {
    const result = request.op(...request.args, resume);
    // A suspending implementation (a generator) waits as a separate continuation of the same fiber until it
    // resumes; after resume it does not suspend (E4305), so it runs to its end inside resume or right after it. If
    // the caller is dropped (interrupted) before it is resumed, the implementation is unwound too, which aborts what
    // it waits for (12.2). The withs of the implementation are inside those of the caller, so the caller goes on
    // unwinding (`then`) only once the implementation has ended, its releases included (14.5).
    if ($isGenerator(result)) {
      let waiting = null;
      let after = null;
      let ended = false;
      const end = (ok, value) => {
        ended = true;
        settled(ok, value);
        const then = after;
        after = null;
        if (then !== null && !root.over) then();
      };
      end.orphaned = false;
      end.track = (w) => {
        waiting = w;
      };
      wait.implWaits = () => waiting !== null && waiting.live;
      wait.unwindImpl = (then) => {
        if (ended) return false;
        after = then;
        end.orphaned = true;
        // Without a live wait, the implementation has been woken and is queued: it is interrupted when it runs.
        if (waiting !== null && waiting.live) {
          const w = waiting;
          $drop(root, w, () => $step(root, fiber, w.gen, w.end, "throw", new $Interrupted()));
        }
        return true;
      };
      $step(root, fiber, result, end, "next", undefined);
    }
    else settled(true, result);
  } catch (error) {
    settled(false, error);
  }
  sync = false;
  return now;
}

// Drops a waiting continuation that is unwound or abandoned: it will not be continued, and what it waits for is
// stopped (the AbortSignal of an external function, 12.2; the implementation of the operation it called). `then`
// unwinds the continuation. It is queued, without draining the queue, or, while an implementation it waits for has not
// ended, called at the end of that implementation.
function $drop(root, wait, then) {
  wait.live = false;
  root.waits.delete(wait);
  if (wait.counts) root.block(wait, -1);
  if (wait.fiber.wait === wait) wait.fiber.wait = null;
  wait.controller?.abort();
  wait.onDrop?.();
  if (!wait.unwindImpl?.(then)) root.queue.push(then);
}

// The host function behind TestClock's `sleep` (8.8, std/clock.mjs). Returns a promise resolved when the run of
// the calling fiber stalls and `at` is the earliest time waited for (`$Root#stalled`). Aborting `signal` (the
// fiber was interrupted) takes it back.
function $whenStalled(at, signal) {
  const root = $current?.root;
  if (root === undefined) throw new $Defect("TestClock was used outside a run");
  return new Promise((resolve) => {
    const sleeper = { at, seq: root.sleeperSeq++, resolve };
    root.sleepers.push(sleeper);
    signal?.addEventListener(
      "abort",
      () => {
        root.sleepers = root.sleepers.filter((s) => s !== sleeper);
      },
      { once: true },
    );
  });
}

// std/clock.mjs reaches the runtime through this key, since the runtime may be inlined into the output.
globalThis[Symbol.for("emela.whenStalled")] = $whenStalled;

// ---- Fiber operations (spec chapter 11) ----

// The run-time scope of a group or a background (`[task.group]`, `[task.background]`). Its body (the rest of the
// with) runs on `fiber`, and its tasks are forked fibers.
class $Scope {
  constructor(fiber, background) {
    this.fiber = fiber;
    this.depth = fiber.scopes;
    // A background: its tasks are not interrupted when the body ends or a task fails.
    this.background = background;
    // For `$exhaustion`: the scope around this one, its age, the age of its with, the fibers inside it (the one that
    // runs its body and its tasks, and those of the scopes inside), how many of them wait inside it, and whether it
    // was exhausted.
    this.parent = fiber.inner;
    this.seq = ++$ages;
    this.from = this.seq;
    this.total = 1;
    this.blocked = 0;
    this.exhausted = false;
    // Tasks that have not ended.
    this.children = new Set();
    // No more starts (a group only): the body ended or something failed. A background does not close
    // (`[task.background]`).
    this.closed = false;
    // A background whose with was interrupted from outside after its body ended (the body unwound by
    // an interruption, or one arrived while the release waits). While the body runs, `interrupted()`
    // looks at the fiber instead.
    this.interruptedOutside = false;
    this.bodyDone = false;
    // The scope returned.
    this.ended = false;
    // The first failure (a Fail or Die `$Cause`) of the body or a task; the result of the scope.
    this.first = undefined;
    // Called when the last task ends while the scope waits for them.
    this.closer = null;
  }

  // A failure of the body or a task. In a group, the first one becomes the result and interrupts the siblings and the
  // body; later ones are added as notes. A failure of a task of a background (a defect of `on_failure`) stops
  // nothing, and the body's result decides what it becomes (`$scope`).
  failed(cause) {
    if (this.first !== undefined) {
      this.first.note(cause);
      return;
    }
    this.first = cause;
    if (this.background) return;
    this.closed = true;
    for (const child of this.children) child.interrupt(null);
    if (!this.bodyDone) this.fiber.interrupt(this);
  }

  // Ends the scope with `defect` (`$Root#exhaust`): its tasks and its body are interrupted.
  close(defect) {
    this.failed(new $Cause($CAUSE_DIE, defect));
    if (!this.background) return;
    this.interruptedOutside = true;
    for (const child of this.children) child.interrupt(null);
    if (!this.bodyDone) this.fiber.interrupt(this);
  }

  childEnded(child) {
    this.children.delete(child);
    const cause = child.cause;
    if (cause !== null && cause.kind !== $CAUSE_INTERRUPT) this.failed(cause);
    if (this.children.size === 0 && this.closer !== null) {
      const closer = this.closer;
      this.closer = null;
      closer();
    }
  }

  // An interruption of the fiber arrived while the release waits: a background passes it on to its tasks (11.3).
  interruptedWhileWaiting() {
    this.interruptedOutside = true;
    for (const child of this.children) child.interrupt(null);
  }

  // Whether the with of a background was interrupted from outside (`[task.background]`). While the body runs, an
  // interruption of the whole fiber or of the body of an enclosing scope (a smaller depth), pending or unwinding,
  // reaches the with from outside; one of an inner scope does not.
  interrupted() {
    if (this.interruptedOutside) return true;
    if (this.bodyDone) return false;
    const fiber = this.fiber;
    if (fiber.unwinding) return true;
    for (const target of [...fiber.pending, ...fiber.unwinds]) {
      if (target === null || target.depth < this.depth) return true;
    }
    return false;
  }
}

// The run-time scope of a group or a background (`FiberOp::Scope`). Runs `body(scope)` on the current fiber. When the
// body ends, a group interrupts the remaining tasks; a background waits for them without interrupting, unless the
// body unwinds by an interruption. Once all of them ended the scope returns. A group returns the first failure of
// the body or a task if any, otherwise how the body ended. A background returns how the body ended, unless a task
// failed (a defect of `on_failure`): that is a defect of its release (14.4).
export function* $scope(body, background = false) {
  const fiber = $current;
  const scope = new $Scope(fiber, background);
  fiber.scopes++;
  fiber.inner = scope;
  let ok;
  let value;
  try {
    value = yield* $maybe(body(scope));
    ok = true;
  } catch (error) {
    ok = false;
    value = error;
  }
  fiber.scopes--;
  fiber.pending = fiber.pending.filter((s) => s !== scope);
  fiber.unwinds.delete(scope);
  scope.bodyDone = true;
  if (!background) scope.closed = true;
  const interrupted = !ok && $isInterrupted(value);
  if (!background) {
    if (ok ? value instanceof $Fail : !interrupted) {
      scope.failed(new $Cause(ok ? $CAUSE_FAIL : $CAUSE_DIE, value));
    }
    for (const child of scope.children) child.interrupt(null);
  } else if (interrupted || fiber.pending.length > 0 || (!ok && fiber.root.dying)) {
    // Nothing can wake its tasks either at a global exhaustion (`dying`).
    scope.interruptedWhileWaiting();
  }
  if (scope.children.size > 0) {
    fiber.holds++;
    if (background) fiber.waiting = scope;
    try {
      yield new $FiberRequest(
        (_, wake) => {
          if (scope.children.size === 0) return { mode: "next", value: undefined };
          scope.closer = () => wake("next", undefined);
          return undefined;
        },
        undefined,
        scope,
        true,
      );
    } finally {
      fiber.holds--;
      if (background) fiber.waiting = null;
    }
  }
  scope.ended = true;
  fiber.inner = scope.parent;
  const first = scope.first;
  // A defect of `on_failure` is a defect of the release of the background (11.3, 14.4).
  if (background && first !== undefined) throw $releaseDefect(ok ? undefined : value, first.value, "Task.Background");
  if (background) {
    if (ok) return value;
    throw value;
  }
  if (first !== undefined) {
    if (first.kind === $CAUSE_FAIL) return first.value;
    throw first.value;
  }
  if (ok) return value;
  throw value;
}

// `tasks.start(f)` (11.2) and `bg.start(f)` (11.3). The task starts running when the current fiber next suspends. A
// background does not close: a task started after its with was interrupted from outside is interrupted before it
// starts running, so it ends without calling `f` and `on_failure` is not called for it (`[task.background]`). The
// release waits for it like any other task.
export function $fork(scope, f) {
  if (scope.closed) throw new $Defect("task group was used after it closed");
  const root = scope.fiber.root;
  const child = new $Fiber(root, scope);
  scope.children.add(child);
  if (scope.background && scope.interrupted()) child.pending.push(null);
  if ($exhaustion) root.count(scope, 1);
  root.start(() => child.begin(f));
  return child;
}

// `Task.join(h)` (11.6). A task that failed or was interrupted has unwound its whole group, so a joiner that sees it
// (only while it runs a release) unwinds as interrupted.
export function $join(h) {
  return new $FiberRequest(
    (_, wake) =>
      h.watch(wake, () => {
        const cause = h.cause;
        if (cause === null) return { mode: "next", value: h.result.value };
        return { mode: "throw", value: new $Interrupted() };
      }),
    "join",
    h.scope,
  );
}

// `Exit.attempt(f)` (11.5). Turns a Fail or a Die of `f` into `Failure(cause)`. An interruption is not caught.
// Returns a generator when `f` returned one.
export function $attempt(f) {
  let r;
  try {
    r = f();
  } catch (error) {
    return $attemptCaught(error);
  }
  return $isGenerator(r) ? $attemptGen(r) : $attemptValue(r);
}

function* $attemptGen(gen) {
  let value;
  try {
    value = yield* gen;
  } catch (error) {
    return $attemptCaught(error);
  }
  return $attemptValue(value);
}

// While the fiber unwinds by an interruption, a defect (a release that failed on the way) is not caught either: it
// stays the fiber's result (14.4).
function $attemptCaught(error) {
  if ($isInterrupted(error) || $current?.isUnwinding()) throw error;
  if ($current !== null) $current.root.dying = false;
  return $exit(1, new $Cause($CAUSE_DIE, error));
}

function $attemptValue(value) {
  return value instanceof $Fail ? $exit(1, new $Cause($CAUSE_FAIL, value)) : $exit(0, value);
}

// `Exit` (`Success(A)` is index 0, `Failure(Cause[E])` is index 1).
function $exit(tag, value) {
  return { $tag: tag, $0: value };
}

// A Deferred (`[task.deferred]`): written at most once. Its lifetime is the with of the built-in handler `Deferred`.
class $DeferredCell {
  constructor() {
    // For `$exhaustion`: its age, and what the defect calls the handler and the capability.
    this.seq = ++$ages;
    this.kind = "Deferred";
    this.label = undefined;
    this.full = false;
    this.value = undefined;
    this.waiters = [];
  }
}

// The init of the built-in handler `Deferred` (`[task.deferred]`).
export function $deferred() {
  return new $DeferredCell();
}

// `complete(value)` of a Deferred (`[task.deferred]`). Wakes every fiber waiting for it.
export function $complete(d, value) {
  if (d.full) return false;
  d.full = true;
  d.value = value;
  const waiters = d.waiters;
  d.waiters = [];
  for (const wake of waiters) wake("next", value);
  return true;
}

// `await()` of a Deferred (`[task.deferred]`).
export function $deferredAwait(d) {
  return new $FiberRequest((_, wake) => {
    if (d.full) return { mode: "next", value: d.value };
    d.waiters.push(wake);
    return undefined;
  }, "await", d);
}

// `poll()` of a Deferred (`[task.deferred]`).
export function $poll(d) {
  return d.full ? { $tag: 0, $0: d.value } : $None;
}

// ---- Generators (`[api.std.generator]`) ----
//
// The body of a Generator runs on a fiber of its own, like the tasks started inside it. `yield` and `next` are requests
// that wait in two first-in first-out lines: `values` (code stopped at a `yield` whose value no `next` has returned)
// and `callers` (calls of `next` that have not returned). Only the first caller is served: it continues the code that
// yielded the value returned last, and takes the first value that waits, or the end of the body.
//
// The body is stepped inside the call of `next`, not through the queue, so a `next` whose body only yields returns
// without letting other fibers run.

class $Generator {
  constructor(driver) {
    this.driver = driver;
    // The scheduler of the function that made it, or null outside one.
    this.home = $current?.root ?? null;
    // The scheduler the body runs on, from the first `next`.
    this.root = null;
    // The fiber of the body, from the first `next`.
    this.fiber = null;
    // `{ fiber, input, started, wake, now }` in the order in which `next` was called.
    this.callers = new $Line();
    // `{ generator, fiber, value, wake }` in the order in which they were yielded.
    this.values = new $Line();
    // The entry of `values` that `next` returned last; its code is stopped until the next `next`.
    this.last = null;
    this.serving = false;
    // Called when the body ends, while the release waits for it.
    this.closer = null;
    // For `$exhaustion`: the scope it was made in. The body counts there, and so do the waits in a `next` and at a
    // `yield`, since only code in that scope can call `next` (`$Root#block`). It is no driver that finds an exhaustion
    // itself: what its body waits for counts in the scopes around it (`NaN` never equals `blocked`).
    this.parent = $current?.inner ?? null;
    this.seq = ++$ages;
    this.from = this.seq;
    this.total = NaN;
    this.blocked = 0;
    this.kind = "Generator";
    this.label = undefined;
  }

  // Serves the callers at the front while there is something to give them.
  serve() {
    if (this.serving) return;
    this.serving = true;
    try {
      while (this.callers.length > 0) {
        const caller = this.callers.front();
        const end = this.fiber?.result;
        if (end === undefined && !caller.started) {
          caller.started = true;
          this.go(caller.input);
        } else if (this.values.length > 0) {
          this.last = this.values.shift();
          this.callers.shift();
          caller.give("next", { $tag: 0, $0: this.last.value });
        } else if (end !== undefined) {
          this.callers.shift();
          if (end.ok) caller.give("next", $None);
          else caller.give("throw", $isInterrupted(end.value) ? new $Interrupted() : end.value);
        } else {
          return;
        }
      }
    } finally {
      this.serving = false;
    }
  }

  // Runs the body, or the code whose value was returned last, with `input` until it suspends. Neither runs when the
  // code that yielded was interrupted, or the `next` before this one was interrupted before it returned: the body is
  // still running then.
  go(input) {
    if (this.fiber === null) {
      this.fiber = new $Fiber(this.root, this);
      if ($exhaustion) this.root.count(this.parent, 1);
      this.fiber.begin(() => this.driver(this, input));
      return;
    }
    const entry = this.last;
    if (entry === null) return;
    this.last = null;
    entry.fiber.stopped = null;
    // A scope around the `yield` failed while it was stopped: the outermost one unwinds instead (`$Fiber#interrupt`).
    let unwind = null;
    for (let fiber = entry.fiber; fiber !== null; fiber = fiber === this.fiber ? null : $nextOf(fiber)) {
      if (fiber.pending.length > 0 && fiber.holds === 0) unwind = fiber;
    }
    if (unwind !== null) {
      unwind.unwindWait();
      return;
    }
    const prev = $current;
    $current = entry.fiber;
    try {
      entry.wake("next", input);
    } finally {
      $current = prev;
    }
  }

  // The body ended (the generator is the scope of its fiber). The tasks started inside it ended before.
  childEnded() {
    this.closer?.();
    this.serve();
  }
}

// The fiber that waits in the `next` that runs the body of a generator on `fiber`, or null.
function $nextOf(fiber) {
  const g = fiber.scope;
  return g instanceof $Generator && g.callers.length > 0 ? g.callers.front().fiber : null;
}

// Whether `fiber` is stopped at a `yield`, or waits in a `next` of a generator whose body is (a `yield` to an outer
// generator).
function $isStopped(fiber) {
  for (;;) {
    if (fiber.stopped !== null) return true;
    const inner = fiber.nexting?.fiber;
    if (inner === undefined || inner === null) return false;
    fiber = inner;
  }
}

// The init of the built-in handler `Generator`. `driver(generator, input)` calls the body.
export function $generator(driver) {
  return new $Generator(driver);
}

// `yield value`: the value goes to the end of the line, and the code stops until the `next` after the one that
// returns it.
export function $yield(generator, value) {
  return new $FiberRequest((fiber, wake, wait) => {
    const entry = { generator, fiber, value, wake };
    fiber.stopped = entry;
    generator.values.push(entry);
    wait.onDrop = () => {
      fiber.stopped = null;
      if (generator.last === entry) generator.last = null;
      else generator.values.remove(entry);
    };
    // Once this wait is in place: a second caller may continue this code at once.
    if (!generator.serving) {
      const root = fiber.root;
      root.serves++;
      root.queue.push(() => {
        root.serves--;
        generator.serve();
      });
    }
    return undefined;
  }, "yield", generator);
}

// Starts to wait for `next(input)`. Returns the caller, whose `now` is what to continue with if it is known already.
function $callNext(g, fiber, input, wake) {
  let waiting = false;
  const caller = {
    fiber,
    input,
    started: false,
    now: undefined,
    give(mode, value) {
      if (fiber !== null) fiber.nexting = null;
      if (waiting) wake(mode, value);
      else caller.now = { mode, value };
    },
  };
  if (fiber !== null) fiber.nexting = g;
  g.callers.push(caller);
  g.serve();
  waiting = true;
  return caller;
}

// `next(input)`: `Some` of what was yielded, or `None` once the body ended (its value is `$generatorResult`). A call
// that is interrupted leaves the line. The body goes on, and what it yields is returned by the next call.
export function* $generatorNext(g, input) {
  if (g.home !== $current.root) return $generatorNextSync(g, input);
  g.root ??= g.home;
  return yield new $FiberRequest((fiber, wake, wait) => {
    // What it was given is not lost to an interruption that arrives before it continues.
    const caller = $callNext(g, fiber, input, (mode, value) => wake(mode === "next" ? "served" : mode, value));
    wait.onDrop = () => {
      fiber.nexting = null;
      g.callers.remove(caller);
      g.serve();
    };
    return caller.now;
  }, "next", g);
}

// The value (or the `$Fail`) the body ended with.
export function $generatorResult(g) {
  return g.fiber.result.value;
}

// The release: a body that has not ended is unwound as interrupted, which ends its tasks and runs the releases of its
// withs. How it ends is discarded, except a defect of one of them, which is a defect of this release.
export function* $generatorClose(g) {
  if (g.fiber === null) return undefined;
  if (g.root !== $current.root) return $generatorCloseSync(g);
  if (g.fiber.result !== undefined) return undefined;
  const fiber = $current;
  fiber.holds++;
  try {
    yield new $FiberRequest((_, wake) => {
      g.closer = () => wake("next", undefined);
      g.fiber.interrupt(null);
      return undefined;
    }, undefined, g, true);
  } finally {
    fiber.holds--;
  }
  return $closed(g);
}

function $closed(g) {
  const { ok, value } = g.fiber.result;
  if (!ok && !$isInterrupted(value)) throw value;
  return undefined;
}

// `next(input)` in a function that does not suspend. The body has a scheduler of its own, which lives across the calls
// and never waits: a body that waits for something that is not there on the spot is unwound (`$sync`).
export function $generatorNextSync(g, input) {
  if (g.root === null) {
    g.root = new $Root(() => {});
    g.root.sync = true;
    g.parent = null;
    $roots.delete(g.root);
  }
  const root = g.root;
  let now;
  root.schedule(() => {
    const caller = $callNext(g, null, input, (mode, value) => {
      now = { mode, value };
    });
    now ??= caller.now;
  });
  const exhausted = $exhaustion && now === undefined ? $syncExhausted(root, g.fiber) : undefined;
  while (now === undefined && root.waits.size > 0) root.interrupt();
  if (exhausted !== undefined) {
    throw $withRelease(exhausted, now?.mode === "throw" ? now.value : undefined);
  }
  if (now === undefined) throw new $Interrupted();
  if (now.mode === "throw") throw now.value;
  return now.value;
}

export function $generatorCloseSync(g) {
  if (g.fiber === null || g.fiber.result !== undefined) return undefined;
  const root = g.root;
  root.schedule(() => g.fiber.interrupt(null));
  while (g.fiber.result === undefined && root.waits.size > 0) root.interrupt();
  if (g.fiber.result === undefined) throw new $Interrupted();
  return $closed(g);
}

// ---- Semaphore and Queue (`[task.semaphore]`, `[task.queue]`) ----
//
// Fibers wait in first-in first-out lines. A fiber given what it waits for (permits, a value, the news that the
// queue is closed) is taken out of the line and woken as `served`. A fiber interrupted while it waits leaves its
// line when its wait is dropped (`wait.onDrop`). Their lifetimes are the withs of their built-in handlers, and every
// fiber that can use one ends before that with does, so no line is left when it ends.

// A first-in first-out line read from a moving head: taking the front does not move the rest, so a long line or
// queue costs constant time per entry. The taken prefix is cut off once it is most of the array.
class $Line {
  constructor() {
    this.items = [];
    this.head = 0;
  }

  get length() {
    return this.items.length - this.head;
  }

  front() {
    return this.items[this.head];
  }

  push(entry) {
    this.items.push(entry);
  }

  shift() {
    const entry = this.items[this.head];
    this.items[this.head++] = undefined;
    if (this.head === this.items.length) {
      this.items = [];
      this.head = 0;
    } else if (this.head > 32 && this.head * 2 > this.items.length) {
      this.items.splice(0, this.head);
      this.head = 0;
    }
    return entry;
  }

  // Takes `entry` out, if it is in the line.
  remove(entry) {
    const i = this.items.indexOf(entry, this.head);
    if (i >= 0) this.items.splice(i, 1);
  }

  // Takes every entry out, front first.
  takeAll() {
    const all = this.items.slice(this.head);
    this.items = [];
    this.head = 0;
    return all;
  }
}

function $leave(line, entry) {
  line.remove(entry);
}

class $SemaphoreCell {
  constructor(permits) {
    this.seq = ++$ages;
    this.kind = "Semaphore";
    this.label = undefined;
    this.permits = permits;
    this.free = permits;
    // `{ n, wake }`, in the order the fibers started to wait.
    this.line = new $Line();
  }

  // Gives permits to the fibers at the front of the line while enough are free for the first.
  serve() {
    while (this.line.length > 0 && this.line.front().n <= this.free) {
      const entry = this.line.shift();
      this.free -= entry.n;
      entry.wake("served", undefined);
    }
  }
}

function $semaphoreDefect(s, n, name) {
  if (n < 1) return new $Defect(`\`${name}\` needs at least 1 permit, but got ${n}`);
  if (n > s.permits) return new $Defect(`\`${name}\` asked for ${n} permits of a semaphore with ${s.permits}`);
  return undefined;
}

// The init of the built-in handler `Semaphore` (`[task.semaphore]`).
export function $semaphore(permits) {
  if (permits < 1) throw new $Defect(`semaphore needs at least 1 permit, but got ${permits}`);
  return new $SemaphoreCell(permits);
}

// The init of the handler member `Permits` (`[task.semaphore]`): waits until `n` permits are free and no fiber is
// ahead in the line.
export function $acquire(s, n) {
  return new $FiberRequest((_, wake, wait) => {
    const defect = $semaphoreDefect(s, n, "Permits");
    if (defect !== undefined) return { mode: "throw", value: defect };
    if (s.line.length === 0 && s.free >= n) {
      s.free -= n;
      return { mode: "next", value: undefined };
    }
    const entry = { n, wake };
    s.line.push(entry);
    wait.onDrop = () => {
      $leave(s.line, entry);
      s.serve();
    };
    return undefined;
  }, "Permits", s);
}

// The init of the handler member `TryPermits` (`[task.semaphore]`): takes the permits only if no fiber waits and
// enough are free.
export function $tryAcquire(s, n) {
  const defect = $semaphoreDefect(s, n, "TryPermits");
  if (defect !== undefined) throw defect;
  if (s.line.length > 0 || s.free < n) return false;
  s.free -= n;
  return true;
}

// The release of `Permits` and `TryPermits` (`[task.semaphore]`).
export function $release(s, n) {
  s.free += n;
  s.serve();
}

// `available()` of a Semaphore (`[task.semaphore]`).
export function $available(s) {
  return s.free;
}

class $QueueCell {
  constructor(capacity) {
    this.seq = ++$ages;
    this.kind = "Queue";
    this.label = undefined;
    this.capacity = capacity;
    this.items = new $Line();
    this.closed = false;
    // `{ wake }` of fibers waiting to take (only while `items` is empty), and `{ value, wake }` of fibers waiting to
    // offer (only while `items` is full).
    this.takers = new $Line();
    this.offerers = new $Line();
  }

  // Adds `value`: to the first fiber waiting to take, or at the end. The caller has checked that it fits.
  put(value) {
    if (this.takers.length > 0) this.takers.shift().wake("served", { $tag: 0, $0: value });
    else this.items.push(value);
  }

  // Removes the value at the front; the value of the first fiber waiting to offer takes its place at the end.
  shift() {
    const value = this.items.shift();
    if (this.offerers.length > 0) {
      const entry = this.offerers.shift();
      this.items.push(entry.value);
      entry.wake("served", true);
    }
    return value;
  }
}

// The init of the built-in handler `Queue` (`[task.queue]`).
export function $queue(capacity) {
  if (capacity < 1) throw new $Defect(`queue needs a capacity of at least 1, but got ${capacity}`);
  return new $QueueCell(capacity);
}

// `offer(value)` of a Queue (`[task.queue]`). False when the queue is closed (lowering makes it the failure
// `QueueClosed`).
export function $offer(q, value) {
  return new $FiberRequest((_, wake, wait) => {
    if (q.closed) return { mode: "next", value: false };
    if (q.items.length < q.capacity) {
      q.put(value);
      return { mode: "next", value: true };
    }
    const entry = { value, wake };
    q.offerers.push(entry);
    wait.onDrop = () => $leave(q.offerers, entry);
    return undefined;
  }, "offer", q);
}

// `take()` of a Queue (`[task.queue]`). `None` when the queue is closed and empty.
export function $take(q) {
  return new $FiberRequest((_, wake, wait) => {
    if (q.items.length > 0) return { mode: "next", value: { $tag: 0, $0: q.shift() } };
    if (q.closed) return { mode: "next", value: $None };
    const entry = { wake };
    q.takers.push(entry);
    wait.onDrop = () => $leave(q.takers, entry);
    return undefined;
  }, "take", q);
}

// `try_offer(value)` of a Queue (`[task.queue]`).
export function $tryOffer(q, value) {
  if (q.closed || q.items.length >= q.capacity) return false;
  q.put(value);
  return true;
}

// `poll()` of a Queue (`[task.queue]`).
export function $queuePoll(q) {
  return q.items.length > 0 ? { $tag: 0, $0: q.shift() } : $None;
}

// `size()` of a Queue (`[task.queue]`).
export function $size(q) {
  return q.items.length;
}

// `close()` of a Queue (`[task.queue]`). The fibers waiting to take or to offer stop with `QueueClosed`.
export function $close(q) {
  if (q.closed) return;
  q.closed = true;
  for (const entry of q.takers.takeAll()) entry.wake("served", $None);
  for (const entry of q.offerers.takeAll()) entry.wake("served", false);
}

// ---- The kernel (`Std.Kernel`, experiment `docs/runtime-in-emela.md`) ----
//
// Code that can stop is a stack of generators: the code itself and, above it, the implementations of the suspend fn
// operations that it waits for. A `resume` of the older form of implementations is answered here too; without it, an
// operation would be a call and the stack one generator.

class $Code {
  constructor(f) {
    this.f = f;
    this.stack = null;
    // What the top of the stack continues with, and the `$Await` it waits for.
    this.input = undefined;
    this.mode = "next";
    this.host = null;
    // Above 0 in a release (`$hold`).
    this.holds = 0;
  }
}

// The code that runs, or null.
let $code = null;

const $KERNEL_STOP = Object.freeze({});

export function $kernelCreate(f) {
  return new $Code(f);
}

export function $kernelStop() {
  return $KERNEL_STOP;
}

export function $kernelHeld(code) {
  return code.holds > 0;
}

export function $kernelResume(code, interrupt) {
  const prev = $code;
  $code = code;
  try {
    return $kernelAdvance(code, interrupt);
  } finally {
    $code = prev;
  }
}

function $kernelAdvance(code, interrupt) {
  if (interrupt) {
    if (code.stack === null) return 3;
    code.mode = "throw";
    code.input = new $Interrupted();
  }
  if (code.stack === null) {
    const r = code.f();
    if (!$isGenerator(r)) return 2;
    code.stack = [{ gen: r, resumed: null }];
  }
  for (;;) {
    const top = code.stack.at(-1);
    const { mode, input } = code;
    code.mode = "next";
    code.input = undefined;
    let r;
    try {
      r = top.gen[mode](input);
    } catch (error) {
      code.stack.pop();
      if (code.stack.length === 0) {
        if ($isInterrupted(error)) return 3;
        throw error;
      }
      code.mode = "throw";
      code.input = error;
      continue;
    }
    if (r.done) {
      code.stack.pop();
      if (code.stack.length === 0) return 2;
      code.input = r.value instanceof $Fail ? r.value : top.resumed.value;
      continue;
    }
    if (r.value === $KERNEL_STOP) return 0;
    if (r.value instanceof $Await) {
      code.host = r.value;
      return 1;
    }
    const resumed = { value: undefined };
    try {
      const out = r.value.op(...r.value.args, (value) => {
        resumed.value = value;
      });
      if ($isGenerator(out)) code.stack.push({ gen: out, resumed });
      else code.input = out instanceof $Fail ? out : resumed.value;
    } catch (error) {
      code.mode = "throw";
      code.input = error;
    }
  }
}

export function $kernelHostWait(code, wake) {
  const host = code.host;
  const settle = (mode, input) => {
    if (code.host !== host) return;
    code.host = null;
    code.mode = mode;
    code.input = input;
    wake();
  };
  Promise.resolve(host.promise).then(
    (value) => settle("next", value),
    (error) => settle("throw", $foreign(error)),
  );
}

export function $kernelHostCancel(code) {
  code.host?.controller?.abort();
  code.host = null;
}

export function $kernelNote(cause, later) {
  cause.note(later);
}

// `CauseKind` (`Fail`, `Die`, in that order). How an interrupted fiber ended is kept as a third kind, which is never a
// value of `CauseKind` (an interruption is not a cause, 11.6).
const $CAUSE_FAIL = 0;
const $CAUSE_DIE = 1;
const $CAUSE_INTERRUPT = 2;
const $causeKinds = [Object.freeze({ $tag: 0 }), Object.freeze({ $tag: 1 })];

// Why a fiber did not end with a value (11.5). `value` is the `$Fail` of a Fail and the thrown exception of a Die.
class $Cause {
  constructor(kind, value) {
    this.kind = kind;
    this.value = value;
  }

  // Adds a later failure `other` as a note to the display of this one (11.2).
  note(other) {
    const note = `note: another task also failed: ${$causeToString(other)}`;
    if (this.kind === $CAUSE_FAIL) (this.value.notes ??= []).push(note);
    else if (this.value instanceof Error) this.value.message += `\n${note}`;
  }
}

export function $causeKind(c) {
  return $causeKinds[c.kind];
}

export function $causeToString(c) {
  switch (c.kind) {
    case $CAUSE_FAIL:
      return `error: ${c.value[Symbol.for("emela.fail")]()}`;
    default:
      return `defect: ${$foreign(c.value).message}`;
  }
}

// `Cause.raise(c)` (11.6). A Fail is returned as the failure, and a Die is thrown again.
export function $causeRaise(c) {
  if (c.kind === $CAUSE_FAIL) return c.value;
  throw c.value;
}

// Marks the start of a release that may suspend: the current fiber is not interrupted until `$unhold` (11.4).
export function $hold() {
  const fiber = $code ?? $current;
  if (fiber !== null) fiber.holds++;
  return fiber;
}

export function $unhold(fiber) {
  if (fiber !== null) fiber.holds--;
}

// ---- Releasing handlers (spec 8.4, 8.6, 14.2, 14.4) ----

// What a with ends with when the release of handler `name` threw `error` (a defect, or `$Interrupted` if a suspend
// operation in it was dropped). `thrown` is what the body (and the releases inside it) threw, or undefined if it
// ended with a value or an error, or was closed as interrupted.
// If the body already ended in a defect, that first defect stays the result and the release's defect is added to
// its message as a note. Otherwise the release's defect becomes the result (14.4).
export function $releaseDefect(thrown, error, name) {
  if (thrown === undefined || $isInterrupted(thrown)) return error;
  if (thrown instanceof Error && !$isInterrupted(error)) {
    const message = error instanceof Error ? error.message : String(error);
    thrown.message += `\nnote: the release of handler ${name} also failed: ${message}`;
  }
  return thrown;
}

function $isInterrupted(x) {
  return x instanceof Error && x.name === "Interrupted";
}

// A failed assert (spec 13.2). `text` is the source text of the expression and may be empty. `location` is where the
// assert is, or undefined.
export function $assertFail(text, location) {
  throw new $Defect(text === "" ? "assertion failed" : `assertion failed: ${text}`, location);
}

// A failed comparison assert. Both sides are received as displayed strings (displayed only on failure).
export function $assertCmp(text, op, left, right, location) {
  const head = text === "" ? `left ${op} right` : text;
  throw new $Defect(`assertion failed: ${head}\n  left: ${left}\n right: ${right}`, location);
}

// A failed assert whose message was built by the caller (sides shown through a written Show impl).
export function $assertDefect(message, location) {
  throw new $Defect(message, location);
}

// Division and remainder on Int (32-bit). Truncates toward zero; the remainder takes the sign of the dividend.
// `| 0` wraps the 2^31 / -1 overflow and turns -0 into 0.
export function $idiv(a, b) {
  if (b === 0) throw new $Defect("division by zero");
  return (a / b) | 0;
}

export function $irem(a, b) {
  if (b === 0) throw new $Defect("division by zero");
  return (a % b) | 0;
}

// Division and remainder on Int64 (BigInt). BigInt `/` truncates toward zero.
export function $ldiv(a, b) {
  if (b === 0n) throw new $Defect("division by zero");
  return BigInt.asIntN(64, a / b);
}

export function $lrem(a, b) {
  if (b === 0n) throw new $Defect("division by zero");
  return a % b;
}

// Division and remainder on UInt8 and UInt, which are non-negative numbers: the quotient of two
// integers below 2^32 is never rounded up to the next integer, so `Math.trunc` gives it.
export function $udiv(a, b) {
  if (b === 0) throw new $Defect("division by zero");
  return Math.trunc(a / b);
}

export function $urem(a, b) {
  if (b === 0) throw new $Defect("division by zero");
  return a % b;
}

// Division and remainder on UInt64, a non-negative BigInt.
export function $uldiv(a, b) {
  if (b === 0n) throw new $Defect("division by zero");
  return a / b;
}

export function $ulrem(a, b) {
  if (b === 0n) throw new $Defect("division by zero");
  return a % b;
}

// A List is a chain of cons cells `{ h, t }`, and the empty list is `null`.
export function $list(items, tail = null) {
  let list = tail;
  for (let i = items.length - 1; i >= 0; i--) list = { h: items[i], t: list };
  return list;
}

// Structural equality. Walks with an explicit stack so long lists do not use up the call stack.
export function $eq(a, b) {
  const stack = [a, b];
  while (stack.length > 0) {
    const y = stack.pop();
    const x = stack.pop();
    if (x === y) continue;
    if (typeof x !== "object" || typeof y !== "object" || x === null || y === null) {
      // NaN is not equal to NaN (as in IEEE).
      return false;
    }
    if (Array.isArray(x)) {
      if (!Array.isArray(y) || x.length !== y.length) return false;
      for (let i = 0; i < x.length; i++) stack.push(x[i], y[i]);
      continue;
    }
    const kx = Object.keys(x);
    if (kx.length !== Object.keys(y).length) return false;
    for (const k of kx) {
      if (!Object.hasOwn(y, k)) return false;
      stack.push(x[k], y[k]);
    }
  }
  return true;
}

// Strings are ordered lexicographically by code point. Returns a negative number, 0, or a positive number.
export function $scmp(a, b) {
  const xs = a[Symbol.iterator]();
  const ys = b[Symbol.iterator]();
  for (;;) {
    const x = xs.next();
    const y = ys.next();
    if (x.done || y.done) return (x.done ? 0 : 1) - (y.done ? 0 : 1);
    const d = x.value.codePointAt(0) - y.value.codePointAt(0);
    if (d !== 0) return d;
  }
}

// The Prelude's `todo()`.
export function $todo() {
  throw new $Defect("not yet implemented");
}

// ---- Standard output and standard error ([api.std.process]) ----
//
// On a host with a standard output, every write of the program goes through `$output`: SystemStdout,
// SystemStderr, SystemConsole, `dbg`, the lines the launcher writes when execution stops, and the results of the
// test runner. It writes synchronously to file descriptor 1 or 2, so writes keep their order across all of them,
// also when both descriptors are one pipe: there is no buffer to hand over before a write to standard error or a
// wait for standard input. `console.log` is not mixed in, because Node queues its write when the descriptor would
// block and synchronous writes would overtake it.
//
// A host has a standard output when it gives `node:fs` through `process.getBuiltinModule` (Node and Bun). On any
// other host (a browser, a Worker), writes go to `console.log` and `console.error` without their final `\n`, which
// is all `Console` promises there; what SystemStdout does there is not specified.

const $fs = (() => {
  try {
    return globalThis.process?.getBuiltinModule?.("node:fs");
  } catch {
    return undefined;
  }
})();
const $hasStdout = typeof $fs?.writeSync === "function";

// Set once a write found the reader of the descriptor gone. Later writes to it are discarded.
let $stdoutClosed = false;
let $stderrClosed = false;
// What `$writeAll` waits on for 1 ms when the descriptor would block.
let $waitCell;
const $encoder = new TextEncoder();

// Writes every byte of `bytes` to `fd`. A descriptor that someone made non-blocking (Node does for a pipe once
// `process.stdout` is touched) refuses a write with EAGAIN while the reader is behind: the writer waits 1 ms and
// writes the rest again, so a slow reader slows the program instead of a buffer growing.
function $writeAll(fd, bytes) {
  let at = 0;
  while (at < bytes.length) {
    try {
      at += $fs.writeSync(fd, bytes, at, bytes.length - at);
    } catch (error) {
      if (error?.code !== "EAGAIN") throw error;
      $waitCell ??= new Int32Array(new SharedArrayBuffer(4));
      Atomics.wait($waitCell, 0, 0, 1);
    }
  }
}

// Writes `text` to standard output (`fd` 1) or standard error (`fd` 2).
//
// A write to a standard output whose reader has closed it (EPIPE) does not return: every fiber of every run is
// interrupted (11.4), and the fiber that wrote unwinds as interrupted from here. The launcher then exits with 141
// and writes nothing. A closed standard error discards the write, and the program goes on. Other errors of the
// host (no descriptor at all) discard the write, as `console.log` does.
export function $output(fd, text) {
  if (!$hasStdout) {
    const line = text.endsWith("\n") ? text.slice(0, -1) : text;
    if (fd === 2) console.error(line);
    else console.log(line);
    return;
  }
  if (fd === 2 ? $stderrClosed : $stdoutClosed) return;
  try {
    $writeAll(fd, $encoder.encode(text));
  } catch (error) {
    if (error?.code !== "EPIPE") return;
    if (fd === 2) {
      $stderrClosed = true;
      return;
    }
    $stdoutClosed = true;
    for (const root of [...$roots]) {
      for (const fiber of [...root.fibers]) {
        if (fiber !== $current) fiber.interrupt(null);
      }
    }
    throw new $Interrupted();
  }
}

// std/process.mjs, std/console.mjs and the test runner reach the output through this key, since the runtime may be
// inlined into the output.
globalThis[Symbol.for("emela.output")] = { write: $output, stdoutClosed: () => $stdoutClosed };

// Launches `main` when this `main.mjs` is the entry module of the JS host (`[target.js.module]`). `entry` is
// `import.meta.main` of `main.mjs`, and `url` its `import.meta.url`. A host that does not define `import.meta.main`
// (older releases of Node 22) is asked through the real path of `process.argv[1]` instead.
export function $launch(entry, url, main) {
  const proc = globalThis.process;
  if (typeof proc?.on !== "function") return;
  if (entry === true) $launchMain(proc, main);
  else if (entry === undefined) {
    $startedWith(proc, url).then((started) => {
      if (started) $launchMain(proc, main);
    });
  }
}
// Whether the real path of `process.argv[1]` is the path of `url`. `false` when either cannot be read: under
// `node -e '...' word`, `process.argv[1]` is a word, not a file, and importing `main.mjs` there must not throw.
// `node:fs` is imported only on Node and Bun, and only when `process.getBuiltinModule` is missing (before Node 22.3).
async function $startedWith(proc, url) {
  try {
    const script = proc.argv?.[1];
    if (typeof script !== "string" || proc.versions?.node === undefined) return false;
    const fs = proc.getBuiltinModule?.("node:fs") ?? (await import("node:fs"));
    const nodeUrl = proc.getBuiltinModule?.("node:url") ?? (await import("node:url"));
    return fs.realpathSync(script) === nodeUrl.fileURLToPath(url);
  } catch {
    return false;
  }
}
// Runs `main` and exits with the standard error and the exit code of `[cmd.build]`.
function $launchMain(proc, main) {
  let over = false;
  function closed() {
    if (!$stdoutClosed) return false;
    proc.exit(141);
    return true;
  }
  function stop(code, text) {
    if (closed()) return;
    proc.exitCode = code;
    $output(2, text);
    proc.stderr.write("", () => proc.exit(code));
  }
  function finish(value) {
    over = true;
    if (closed()) return;
    const show = value?.[Symbol.for("emela.fail")];
    if (typeof show === "function") {
      $output(2, `error: ${show.call(value)}\n`);
      proc.exitCode = 1;
    }
  }
  function crash(error) {
    if (over) return;
    over = true;
    if (error instanceof Error && error.name === "Interrupted") {
      stop(130, "interrupted\n");
    } else if (error instanceof Error && error.name === "Defect") {
      stop(101, `defect: ${error.message}\n`);
    } else {
      stop(1, `${error?.stack ?? String(error)}\n`);
    }
  }
  let cancel;
  proc.on("uncaughtException", crash);
  proc.on("beforeExit", () => {
    if (over) return;
    if (cancel !== undefined) {
      cancel();
      return;
    }
    over = true;
    if (closed()) return;
    $output(2, "interrupted\n");
    proc.exitCode = 130;
  });
  globalThis[Symbol.for("emela.args")] = proc.argv.slice(2);
  try {
    const value = main();
    if (Object.prototype.toString.call(value) === "[object Generator]") {
      cancel = $start(value, (ok, result) => (ok ? finish(result) : crash(result)));
    } else {
      finish(value);
    }
  } catch (error) {
    crash(error);
  }
}

// The Prelude's `dbg(value)`. `show` is the display function generated from the value's type.
export function $dbg(value, show) {
  $output(2, `${show(value)}\n`);
  return value;
}

// `dbg(value)` for a value shown through its Show impl: the shown text, printed as it is.
export function $debugPrint(text) {
  $output(2, `${text}\n`);
}

// The Prelude's `inspect(value)` (spec 10.6). `show` is the display function generated from the
// value's type.
export function $inspect(value, show) {
  return show(value);
}

// The cell that holds the state of `State.run` (spec 8.8). Only the lowering creates and reads it.
export function $cellNew(value) {
  return { value };
}

export function $cellGet(cell) {
  return cell.value;
}

export function $cellSet(cell, value) {
  cell.value = value;
}

// The Prelude's Option (`Some(A)` is index 0, `None` is index 1).
export const $None = Object.freeze({ $tag: 1 });

// ---- String (spec 16.2) ----

let $segmenter;

function $graphemes(s) {
  $segmenter ??= new Intl.Segmenter(undefined, { granularity: "grapheme" });
  return $segmenter.segment(s);
}

// String.length is the number of grapheme clusters.
export function $strlen(s) {
  let n = 0;
  for (const _ of $graphemes(s)) n++;
  return n;
}

// String.byte_size is the number of bytes when encoded as UTF-8.
export function $strbytes(s) {
  let n = 0;
  for (const c of s) {
    const p = c.codePointAt(0);
    n += p < 0x80 ? 1 : p < 0x800 ? 2 : p < 0x10000 ? 3 : 4;
  }
  return n;
}

export function $strcat(a, b) {
  return a + b;
}

// Substring matching works on sequences of code points (grapheme boundaries are ignored).
export function $strhas(s, sub) {
  return s.includes(sub);
}

export function $strstarts(s, prefix) {
  return s.startsWith(prefix);
}

export function $strends(s, suffix) {
  return s.endsWith(suffix);
}

// String.chars is a list of strings, one per grapheme cluster.
export function $strchars(s) {
  const items = [];
  for (const { segment } of $graphemes(s)) items.push(segment);
  return $list(items);
}

// An empty separator splits per grapheme (like chars). JS split("") splits per UTF-16 unit, so it is not used.
export function $strsplit(s, sep) {
  if (sep === "") return $strchars(s);
  return $list(s.split(sep));
}

export function $strjoin(parts, sep) {
  let out = "";
  for (let p = parts; p !== null; p = p.t) {
    if (p !== parts) out += sep;
    out += p.h;
  }
  return out;
}

// Whitespace is the 25 characters with the Unicode White_Space property. JS trim includes U+FEFF and excludes U+0085, so it is not used.
const $ws = "[\\t\\n\\v\\f\\r \\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000]";
const $trimRe = new RegExp(`^${$ws}+|${$ws}+$`, "g");

export function $strtrim(s) {
  return s.replace($trimRe, "");
}

// String.code_points is a list of code point values. Iterating over a string advances per code point.
export function $strcodepoints(s) {
  const items = [];
  for (const c of s) items.push(c.codePointAt(0));
  return $list(items);
}

// None unless it is a Unicode scalar value (0 to 10FFFF, excluding surrogates).
export function $strfromcodepoint(n) {
  if (n < 0 || n > 0x10ffff || (n >= 0xd800 && n <= 0xdfff)) return $None;
  return { $tag: 0, $0: String.fromCodePoint(n) };
}

// String.to_ascii_lowercase changes only ASCII A to Z, and to_ascii_uppercase only a to z: every
// other character, including non-ASCII letters, is copied unchanged.
export function $strAsciiLower(s) {
  return s.replace(/[A-Z]/g, (c) => String.fromCharCode(c.charCodeAt(0) + 32));
}

export function $strAsciiUpper(s) {
  return s.replace(/[a-z]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 32));
}

// ---- Bytes (`[api.std.bytes]`) ----
//
// A Bytes is a `Uint8Array` that nothing changes after it is made (`[target.js.value]`). The
// functions that make one always allocate a new array, so a Bytes never shares a buffer with
// another value or with the host.

// None if an element is outside 0 to 255.
export function $bytesFromList(xs) {
  const items = [];
  for (let p = xs; p !== null; p = p.t) {
    if (p.h < 0 || p.h > 255) return $None;
    items.push(p.h);
  }
  return { $tag: 0, $0: Uint8Array.from(items) };
}

export function $bytesToList(b) {
  return $list(Array.from(b));
}

export function $bytesSize(b) {
  return b.length;
}

export function $bytesGet(b, i) {
  return i >= 0 && i < b.length ? { $tag: 0, $0: b[i] } : $None;
}

// Both ends are clamped to 0 to the size; empty if `from` is not less than `to`.
export function $bytesSlice(b, from, to) {
  const f = Math.min(Math.max(from, 0), b.length);
  const t = Math.min(Math.max(to, 0), b.length);
  return f < t ? b.slice(f, t) : new Uint8Array(0);
}

export function $bytesConcat(parts) {
  let size = 0;
  for (let p = parts; p !== null; p = p.t) size += p.h.length;
  const out = new Uint8Array(size);
  let at = 0;
  for (let p = parts; p !== null; p = p.t) {
    out.set(p.h, at);
    at += p.h.length;
  }
  return out;
}

const $utf8Encoder = new TextEncoder();
// `ignoreBOM` keeps a leading BOM as U+FEFF. The input is already valid UTF-8 (`decode_utf8`
// checks it in Emela), so nothing is replaced.
const $utf8Decoder = new TextDecoder("utf-8", { ignoreBOM: true });

export function $bytesEncodeUtf8(s) {
  return $utf8Encoder.encode(s);
}

export function $bytesDecodeValidUtf8(b) {
  return $utf8Decoder.decode(b);
}

// The source form `Bytes.hex("89504e47")`, as the Show impl in `std/bytes.emel` writes it.
export function $showBytes(b) {
  let digits = "";
  for (const x of b) digits += x.toString(16).padStart(2, "0");
  return `Bytes.hex("${digits}")`;
}

// A Bytes received from the host (`[target.js.value]`): a `Uint8Array` (or a subclass such as
// Node.js `Buffer`) of this realm, copied so that later changes to the host's buffer do not reach
// it. Only the bytes the view shows are copied. `message` is the defect for any other value.
export function $hostBytes(b, message) {
  if (!(b instanceof Uint8Array)) throw new $Defect(message);
  return new Uint8Array(b);
}

// A UInt8 or a UInt from the host (`[target.js.value]`): a number that is an integer in the range
// of the type. `+ 0` turns -0 into 0.
export function $hostUint(v, max, message) {
  if (typeof v !== "number" || !Number.isInteger(v) || v < 0 || v > max) {
    throw new $Defect(message);
  }
  return v + 0;
}

// A UInt64 from the host: a bigint from 0 to 2^64 - 1.
export function $hostUint64(v, message) {
  if (typeof v !== "bigint" || v < 0n || v > 18446744073709551615n) throw new $Defect(message);
  return v;
}

// ---- Array (`[api.std.array]`) ----
//
// An Array is a JS `Array` that nothing changes after it is made (`[target.js.value]`). The
// functions that make one always make a new array, so `set` copies (`[target.impl-hint]`), and an
// Array never shares its elements' storage with another value or with the host. Arrays from the
// host are copied by `$hostArray`, so every Array is dense.

export function $arrayFromList(xs) {
  const out = [];
  for (let p = xs; p !== null; p = p.t) out.push(p.h);
  return out;
}

// The Core IR fusion of `Array.from_list(List.map(List.range(lo, hi), f))`: the array of `f(i)`
// for each `i` from `lo` up to `hi`, making neither the range nor the mapped list. A defect from
// `f` is thrown out of the loop like any other defect; the unfinished array is left to the
// collector.
export function $arrayMapRange(lo, hi, f) {
  const n = hi > lo ? hi - lo : 0;
  const out = new Array(n);
  for (let i = 0; i < n; i++) out[i] = f(lo + i);
  return out;
}

export function $arrayToList(a) {
  return $list(a);
}

export function $arraySize(a) {
  return a.length;
}

export function $arrayGet(a, i) {
  return i >= 0 && i < a.length ? { $tag: 0, $0: a[i] } : $None;
}

// The Core IR fusion of `Option.or(Array.get(a, i), d)`: `d` has already been evaluated.
export function $arrayGetOr(a, i, d) {
  return i >= 0 && i < a.length ? a[i] : d;
}

// The Core IR fusion of `match Array.get(a, i)`: the caller's bounds test picked the element.
export function $arrayLoadUnchecked(a, i) {
  return a[i];
}

// `Array.set` of an array that the loop calling it owns (the compiler proved that no one else can
// see it): the element is written in place. The bounds are checked as in `$arraySet`.
export function $arrayPut(a, i, value) {
  if (!(i >= 0 && i < a.length)) {
    throw new $Defect(`Array.set was given position ${i} in an array of size ${a.length}`);
  }
  a[i] = value;
  return a;
}

export function $arraySet(a, i, value) {
  if (!(i >= 0 && i < a.length)) {
    throw new $Defect(`Array.set was given position ${i} in an array of size ${a.length}`);
  }
  const out = a.slice();
  out[i] = value;
  return out;
}

// Both ends are clamped to 0 to the size; empty if `from` is not less than `to`.
export function $arraySlice(a, from, to) {
  const f = Math.min(Math.max(from, 0), a.length);
  const t = Math.min(Math.max(to, 0), a.length);
  return f < t ? a.slice(f, t) : [];
}

export function $arrayConcat(parts) {
  const out = [];
  for (let p = parts; p !== null; p = p.t) {
    for (let i = 0; i < p.h.length; i++) out.push(p.h[i]);
  }
  return out;
}

// The source form `Array.from_list([1, 2])`, as the Show impl in `std/array.emel` writes it.
export function $showArray(a, show) {
  return `Array.from_list([${a.map(show).join(", ")}])`;
}

// An Array received from the host (`[target.js.value]`): a value with `Array.isArray`, copied so
// that later changes to the host's array do not reach it, each element converted by `convert`
// (`null` when the elements pass as they are). A hole is read as `undefined`. `message` is the
// defect for any other value.
export function $hostArray(a, message, convert) {
  if (!Array.isArray(a)) throw new $Defect(message);
  const out = new Array(a.length);
  for (let i = 0; i < a.length; i++) out[i] = convert === null ? a[i] : convert(a[i]);
  return out;
}

// ---- Numeric conversions (spec 16.1) ----

export function $itof(n) {
  return n;
}

export function $itol(n) {
  return BigInt(n);
}

// Int64 to Int wraps to the low 32 bits.
export function $ltoi(n) {
  return Number(BigInt.asIntN(32, n));
}

export function $icheckedAdd(a, b) {
  const r = a + b;
  return r > 2147483647 || r < -2147483648 ? $None : { $tag: 0, $0: r };
}

export function $icheckedSub(a, b) {
  const r = a - b;
  return r > 2147483647 || r < -2147483648 ? $None : { $tag: 0, $0: r };
}

export function $lcheckedAdd(a, b) {
  const r = a + b;
  return BigInt.asIntN(64, r) === r ? { $tag: 0, $0: r } : $None;
}

export function $lcheckedSub(a, b) {
  const r = a - b;
  return BigInt.asIntN(64, r) === r ? { $tag: 0, $0: r } : $None;
}

// ---- The unsigned integer types (`[api.uint8]`, `[api.uint]`, `[api.uint64]`) ----
// A UInt8 or a UInt is a number from 0 to the largest value, and a UInt64 a BigInt.

export function $u8FromInt(n) {
  return n >= 0 && n <= 255 ? { $tag: 0, $0: n } : $None;
}

export function $u8FromIntBits(n) {
  return n & 255;
}

export function $u8checkedAdd(a, b) {
  const r = a + b;
  return r > 255 ? $None : { $tag: 0, $0: r };
}

// For UInt8 and UInt: the difference of two values is exact, and below 0 only on overflow.
export function $ucheckedSub(a, b) {
  const r = a - b;
  return r < 0 ? $None : { $tag: 0, $0: r };
}

export function $u8not(a) {
  return ~a & 255;
}

export function $u8shl(a, by) {
  return $shiftBy(by) >= 8 ? 0 : (a << by) & 255;
}

export function $u8shr(a, by) {
  return $shiftBy(by) >= 8 ? 0 : a >>> by;
}

export function $uFromInt64(n) {
  return n >= 0n && n <= 4294967295n ? { $tag: 0, $0: Number(n) } : $None;
}

export function $uFromIntBits(n) {
  return n >>> 0;
}

export function $uToIntBits(n) {
  return n | 0;
}

export function $ucheckedAdd(a, b) {
  const r = a + b;
  return r > 4294967295 ? $None : { $tag: 0, $0: r };
}

export function $uand(a, b) {
  return (a & b) >>> 0;
}

export function $uor(a, b) {
  return (a | b) >>> 0;
}

export function $uxor(a, b) {
  return (a ^ b) >>> 0;
}

export function $unot(a) {
  return ~a >>> 0;
}

export function $ushl(a, by) {
  return $shiftBy(by) >= 32 ? 0 : (a << by) >>> 0;
}

export function $ushr(a, by) {
  return $shiftBy(by) >= 32 ? 0 : a >>> by;
}

export function $ulToUInt(n) {
  return n <= 4294967295n ? { $tag: 0, $0: Number(n) } : $None;
}

export function $ulFromInt64(n) {
  return n >= 0n ? { $tag: 0, $0: n } : $None;
}

export function $ulToInt64(n) {
  return n <= 9223372036854775807n ? { $tag: 0, $0: n } : $None;
}

export function $ulFromInt64Bits(n) {
  return BigInt.asUintN(64, n);
}

export function $ulToInt64Bits(n) {
  return BigInt.asIntN(64, n);
}

export function $ulcheckedAdd(a, b) {
  const r = a + b;
  return BigInt.asUintN(64, r) === r ? { $tag: 0, $0: r } : $None;
}

export function $ulcheckedSub(a, b) {
  const r = a - b;
  return r < 0n ? $None : { $tag: 0, $0: r };
}

export function $ulnot(a) {
  return BigInt.asUintN(64, ~a);
}

export function $ulshl(a, by) {
  return $shiftBy(by) >= 64 ? 0n : BigInt.asUintN(64, a << BigInt(by));
}

export function $ulshr(a, by) {
  return $shiftBy(by) >= 64 ? 0n : a >> BigInt(by);
}

// Float to Int. A defect if the rounded result is out of Int range or NaN. `| 0` turns -0 into 0.
function $ftoi(x, r) {
  if (!(r >= -2147483648 && r <= 2147483647)) {
    throw new $Defect(`cannot convert ${$showFloat(x)} to Int`);
  }
  return r | 0;
}

export function $ffloor(x) {
  return $ftoi(x, Math.floor(x));
}

export function $fceil(x) {
  return $ftoi(x, Math.ceil(x));
}

// 0.5 rounds away from zero. Math.round rounds toward positive infinity, so negative numbers are rounded without their sign.
export function $fround(x) {
  return $ftoi(x, x < 0 ? -Math.round(-x) : Math.round(x));
}

export function $ftrunc(x) {
  return $ftoi(x, Math.trunc(x));
}

// ---- Bitwise operations (spec 6.6) ----
// A negative shift amount is a defect; an amount at or above the width (32 or 64) shifts out every bit.
// JS `<<` and friends only look at the low 5 bits of the shift amount, so out-of-range amounts are handled first.

function $shiftBy(by) {
  if (by < 0) throw new $Defect(`negative shift amount: ${by}`);
  return by;
}

export function $iand(a, b) {
  return a & b;
}

export function $ior(a, b) {
  return a | b;
}

export function $ixor(a, b) {
  return a ^ b;
}

export function $inot(a) {
  return ~a;
}

export function $ishl(a, by) {
  return $shiftBy(by) >= 32 ? 0 : a << by;
}

export function $ishr(a, by) {
  return a >> Math.min($shiftBy(by), 31);
}

export function $iushr(a, by) {
  return $shiftBy(by) >= 32 ? 0 : (a >>> by) | 0;
}

// Int64 is a BigInt. and / or / xor / not act on two's complement, so no wrapping is needed.
export function $land(a, b) {
  return a & b;
}

export function $lor(a, b) {
  return a | b;
}

export function $lxor(a, b) {
  return a ^ b;
}

export function $lnot(a) {
  return ~a;
}

export function $lshl(a, by) {
  return $shiftBy(by) >= 64 ? 0n : BigInt.asIntN(64, a << BigInt(by));
}

export function $lshr(a, by) {
  return a >> BigInt(Math.min($shiftBy(by), 63));
}

export function $lushr(a, by) {
  return $shiftBy(by) >= 64 ? 0n : BigInt.asIntN(64, BigInt.asUintN(64, a) >> BigInt(by));
}

// ---- Display (a provisional Show implementation, spec 10.6) ----
// Display functions determined by type are built by the generated code. This holds the ones for primitive types, lists, and tuples.

export function $showInt(n) {
  return String(n);
}

export function $showInt64(n) {
  return String(n);
}

export function $showBool(b) {
  return b ? "True" : "False";
}

// `Int.parse` (spec 15.3): decimal digits with an optional sign, within the Int range. `None` otherwise.
export function $iparse(s) {
  if (!/^[+-]?[0-9]+$/.test(s)) return $None;
  const n = Number(s);
  if (n < -2147483648 || n > 2147483647) return $None;
  return { $tag: 0, $0: n | 0 };
}

// `parse` of UInt8, UInt and UInt64 (`[api.uint8]`): decimal digits with an optional `+`, within
// the range of the type. `None` otherwise.
const $unsignedDigits = /^\+?[0-9]+$/;

export function $u8parse(s) {
  if (!$unsignedDigits.test(s)) return $None;
  const n = Number(s);
  return n > 255 ? $None : { $tag: 0, $0: n };
}

export function $uparse(s) {
  if (!$unsignedDigits.test(s)) return $None;
  const n = Number(s);
  return n > 4294967295 ? $None : { $tag: 0, $0: n };
}

export function $ulparse(s) {
  if (!$unsignedDigits.test(s)) return $None;
  const n = BigInt(s.startsWith("+") ? s.slice(1) : s);
  return n > 18446744073709551615n ? $None : { $tag: 0, $0: n };
}

// `Float.parse` (spec 15.3): the forms `Float.to_string` writes. `None` otherwise.
export function $fparse(s) {
  if (!/^[+-]?([0-9]+(\.[0-9]+)?([eE][+-]?[0-9]+)?|Infinity)$|^NaN$/.test(s)) return $None;
  return { $tag: 0, $0: Number(s) };
}

// A finite Float with an integral value gets a decimal point, like `1.0`, so it can be told apart from an Int.
export function $showFloat(x) {
  const s = String(x);
  return Number.isFinite(x) && /^-?\d+$/.test(s) ? s + ".0" : s;
}

export function $showUnit(_) {
  return "()";
}

// A function value in the debug display (`dbg`, spec 10.6).
export function $showFn(_) {
  return "<fn>";
}

// Strings are shown as written in source. Escapes are `\"`, `\\`, `\n`, and `\#` (only before `#{`).
// Control characters with no escape in the language are shown as `\t`, `\r`, or `\u{…}` (undecided in spec 18.1 #11).
const $strEscRe = /["\\]|#(?=\{)|[\u0000-\u001f\u007f]/g;

export function $showString(s) {
  const body = s.replace($strEscRe, (c) => {
    switch (c) {
      case '"':
        return '\\"';
      case "\\":
        return "\\\\";
      case "#":
        return "\\#";
      case "\n":
        return "\\n";
      case "\t":
        return "\\t";
      case "\r":
        return "\\r";
      default:
        return `\\u{${c.codePointAt(0).toString(16)}}`;
    }
  });
  return `"${body}"`;
}

export function $showList(xs, show) {
  const items = [];
  for (let p = xs; p !== null; p = p.t) items.push(show(p.h));
  return `[${items.join(", ")}]`;
}

export function $showTuple(t, shows) {
  return `(${t.map((x, i) => shows[i](x)).join(", ")})`;
}
