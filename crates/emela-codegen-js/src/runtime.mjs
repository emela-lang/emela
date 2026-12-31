// The Emela JS runtime (the pure subset of 0.20).
//
// Generated code only uses names starting with `$`. Emela identifiers never contain `$`, so they cannot clash.
// For the value representation, see the crate docs (crates/emela-codegen-js/src/lib.rs).
// When inlined, the leading `export ` of each line is stripped, so write `export` only at the start of a line.

// A defect (`[target.impl-hint]`). An unrecoverable error, thrown with its own class.
// `location` is where a failed assert is (`path:line:column`, `[test.assert]`), kept outside the message for the test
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

// The value of a const (`[data.const]`), evaluated by `init` on the first reference and remembered. `cell.state` is 0
// (not evaluated yet), 1 (being evaluated), 2 (`cell.value` is the value) or 3 (`cell.value` is the message and the
// location of the defect the evaluation raised). A defect is remembered like a value: the value is pure, so evaluating again
// would raise it again. Its message names the const. Each reference raises a defect of its own, since a raised one may
// get notes. Referring to a const while it is being evaluated is a defect; that defect keeps its message and is not
// remembered by any const it passes through (each of them would raise it again anyway).
export function $constant(cell, name, init) {
  switch (cell.state) {
    case 2:
      return cell.value;
    case 3:
      throw new $Defect(cell.value.message, cell.value.location);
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
    cell.value = { message: `while evaluating const ${name}: ${error.message}`, location: error.location };
    cell.state = 3;
    throw new $Defect(cell.value.message, cell.value.location);
  }
}

// A failure (`[error]`). Errors are returned as values (`[target.impl-hint]`). `fail e` returns `new $Fail(e)`,
// and if the result of a fallible call is a `$Fail`, it is passed on to the caller or to an escape.
// `error` is the error value, and its `$tag` holds a per-error marker (`{ show }`).
//
// The entry module and the test runner do not load the $Fail class, so they recognize it by a `Symbol.for` key.
// The function under the key returns the display of an unhandled error (`NotFound(id: 1)`).
export class $Fail {
  constructor(error) {
    this.error = error;
  }

  // Notes added when other fibers failed too (`[task.group]`) follow the display, one per line.
  [Symbol.for("emela.fail")]() {
    const shown = this.error.$tag.show(this.error);
    return this.notes === undefined ? shown : [shown, ...this.notes].join("\n");
  }
}

// Turns an exception thrown by an external function (`[ext.exception]`) into a defect. A defect (raised inside an
// `@export` fn that the host called) is kept as is, and so is the runtime's own interruption, which a write of the
// bundled std raises on a closed standard output (`$output`). The message is prefixed with the exception's name
// (`TypeError: …`).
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

// Replaces unpaired surrogates in a string received from the host with the replacement character (`[ext.exception]`).
export function $wellFormed(s) {
  if (typeof s !== "string") return s;
  if (typeof s.toWellFormed === "function") return s.toWellFormed();
  return s.replace(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/g, "\uFFFD");
}

// ---- Suspension and resumption (`[effect.handler]`, `[dyn.suspend]`, `[target.impl-hint]`) ----
//
// Suspending functions are generators, and suspending calls are chained with `yield*`. An operation is called like a
// function value: its implementation returns the result (`[effect.handler]`). Which generator goes on when is up to the
// scheduler written in Emela (`Rootstock.Scheduler`), whose functions the output gives to `$scheduler`. What it needs of
// the target is here (`Rootstock.Kernel`): code that can stop (`$code`, `$runCode`, and a `yield` in the code), the state of
// the running launch, and the calls of the host.

// The functions of the scheduler that this file calls (`Scheduler::NAMES` of emela-core). Null in a program that never
// suspends and starts no tasks.
let $s = null;

export function $scheduler(functions) {
  $s = functions;
}

const $GeneratorPrototype = Object.getPrototypeOf(function* () {}).prototype;

// Whether a call that may suspend called a suspending function, and so has a generator to go through.
export function $isGenerator(x) {
  return typeof x === "object" && x !== null && $GeneratorPrototype.isPrototypeOf(x);
}

// Code that will run `run`. It has no generator until it first runs, and none if `run` does not suspend.
export function $code(run) {
  return { run, gen: undefined };
}

export function $runCode(code) {
  if (code.run !== null) {
    const { run } = code;
    code.run = null;
    const r = run();
    if (!$isGenerator(r)) return;
    code.gen = r;
  }
  code.gen.next();
}

// The state of the launch that is running (`Launch` of the scheduler), or undefined.
let $state;
// The launches that a closed standard output interrupts (`$output`): those entered that have not ended.
const $launches = new Set();
const $endedLaunches = new WeakSet();

export function $enter(state) {
  $state = state;
  if (!$endedLaunches.has(state)) $launches.add(state);
}

export function $launchState(make) {
  if ($state === undefined) $enter(make());
  return $state;
}

export const $later = typeof setImmediate === "function" ? setImmediate : (f) => setTimeout(f, 0);

// A call of an `@external suspend fn` (`[target.js.abort]`). The function gets `signal` as its last argument, and
// `promise` is what it returned.
class $HostCall {
  #controller = new AbortController();
  promise = undefined;
  live = true;
  failed = false;
  value = undefined;

  get signal() {
    return this.#controller.signal;
  }

  waits() {
    return typeof this.promise?.then === "function";
  }

  // Nothing takes what the host gives from now on. A rejection must not end the process as an unhandled one, also when
  // the call was not waited for yet (`$whenDone`).
  cancel() {
    this.live = false;
    this.#controller.abort();
    if (this.waits()) Promise.resolve(this.promise).catch(() => {});
  }

  // What the function gave, once it is not waited for any more.
  result() {
    if (this.failed) throw this.value;
    return this.waits() ? this.value : this.promise;
  }
}

export function $hostCall() {
  return new $HostCall();
}

export function $whenDone(call, done) {
  const end = (failed, value) => {
    if (!call.live) return;
    call.failed = failed;
    call.value = value;
    done(failed);
  };
  // A host exception (rejection) becomes a defect and is thrown at the waiting point (`[target.js.abort]`).
  Promise.resolve(call.promise).then(
    (value) => end(false, value),
    (error) => end(true, $foreign(error)),
  );
}

export function $cancel(call) {
  call.cancel();
}

// Runs the generator `gen` that called a suspending function to completion, as one launch. `done(ok, value)` is called with
// `(true, return value)` when it finishes and `(false, exception)` on a defect. It is not called while it stays
// suspended.
// Returns two functions of the launcher. `stalled` is for when the event loop runs dry (`stalled` of the scheduler): it
// ends what waits for the host with a defect, or unwinds the launch as interrupted if nothing does. `crash` is for an
// exception that a callback of the host threw after the call that got the callback returned: it unwinds the launch, which
// runs its releases, and `done` is then called with `(false, exception)` of the first one.
export function $start(gen, done) {
  let ok = true;
  let value;
  let crashed;
  const launch = $s.start(
    function* () {
      try {
        value = yield* gen;
      } catch (error) {
        ok = false;
        value = error;
      }
    },
    () => {
      $endedLaunches.add($state);
      $launches.delete($state);
      if (crashed !== undefined) {
        $s.crashed($state, $thrown(ok ? undefined : value));
        ok = false;
        value = crashed.error;
      }
      done(ok, value);
    },
  );
  return {
    stalled: () => $s.stalled(launch),
    crash: (error) => {
      // The launch is still the running one, so the exception left the scheduler itself: it cannot unwind.
      if ($state === launch) {
        done(false, error);
        return;
      }
      crashed ??= { error };
      $s.crash(launch, $causeOf(error));
    },
  };
}

// The `stalled` functions (`$start`) of the launches of exported functions that have not ended.
const $exportLaunches = new Set();
let $exportWatching = false;

// Runs the generator `gen` of an exported function that may suspend as one launch (`[target.js.module]`), and
// returns a Promise of its value. The Promise rejects with the defect or the interruption the launch ends with. When
// the host reports that its event loop is empty (`beforeExit`, where the host has one), the launches that have not
// ended are stalled, as the launcher does for main.
export function $export(gen) {
  return new Promise((resolve, reject) => {
    let ended = false;
    let launch;
    launch = $start(gen, (ok, value) => {
      ended = true;
      $exportLaunches.delete(launch?.stalled);
      if (ok) resolve(value);
      else reject(value);
    });
    if (ended) return;
    $exportLaunches.add(launch.stalled);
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

// A continuation unwound while interrupted (`[task.interrupt]`, `[dyn.suspend]`). The scheduler raises it where the
// code waits. It unwinds like a defect, but `Exit.attempt` does not catch it. The launcher and the test runner
// report it as `interrupted`.
export class $Interrupted extends Error {
  constructor() {
    super("interrupted");
    this.name = "Interrupted";
  }
}

// ---- Causes (`[task]`) ----

// `Kernel.capture(f)`: how `f` ended as an `Exit`, also by an interruption. Returns a generator when `f` returned one.
export function $capture(f) {
  let r;
  try {
    r = f();
  } catch (error) {
    return $exit(1, $causeOf(error));
  }
  return $isGenerator(r) ? $captureGen(r) : $captured(r);
}

function* $captureGen(gen) {
  let value;
  try {
    value = yield* gen;
  } catch (error) {
    return $exit(1, $causeOf(error));
  }
  return $captured(value);
}

function $captured(value) {
  return value instanceof $Fail ? $exit(1, new $Cause($CAUSE_FAIL, value)) : $exit(0, value);
}

// `Exit` (`Success(A)` is index 0, `Failure(Cause[E])` is index 1).
function $exit(tag, value) {
  return { $tag: tag, $0: value };
}

// `CauseKind` (`Fail`, `Die`, in that order). An interruption is a third kind, which only the scheduler sees and which is
// never a value of `CauseKind` (an interruption is not a cause, `[task.cause]`).
const $CAUSE_FAIL = 0;
const $CAUSE_DIE = 1;
const $CAUSE_INTERRUPT = 2;
const $causeKinds = [Object.freeze({ $tag: 0 }), Object.freeze({ $tag: 1 })];

// Why code did not end with a value (`[task.cause]`). `value` is the `$Fail` of a Fail and the thrown exception of
// the others.
class $Cause {
  constructor(kind, value) {
    this.kind = kind;
    this.value = value;
  }
}

// The cause of the thrown `error`.
function $causeOf(error) {
  if ($isInterrupted(error)) return new $Cause($CAUSE_INTERRUPT, error);
  return new $Cause($CAUSE_DIE, error instanceof Error ? error : $foreign(error));
}

export function $interruption() {
  return new $Cause($CAUSE_INTERRUPT, new $Interrupted());
}

export function $isInterruption(c) {
  return c.kind === $CAUSE_INTERRUPT;
}

// Adds a line to the display of the cause (`[task.group]`).
export function $addNote(c, note) {
  if (c.kind === $CAUSE_FAIL) (c.value.notes ??= []).push(note);
  else c.value.message += `\n${note}`;
}

// The cause as another failure, which gets notes of its own. A defect keeps the stack of where it was raised first.
export function $copyCause(c) {
  if (c.kind === $CAUSE_FAIL) {
    const fail = new $Fail(c.value.error);
    if (c.value.notes !== undefined) fail.notes = [...c.value.notes];
    return new $Cause($CAUSE_FAIL, fail);
  }
  const first = $foreign(c.value);
  const defect = new $Defect(first.message, first.location);
  try {
    defect.stack = c.value.stack;
  } catch {
    // JS code that the defect went through can have made its stack unreadable.
  }
  if (first.$selfReference) defect.$selfReference = true;
  return new $Cause(c.kind, defect);
}

// What the scheduler notes about a cause stays with the thrown value.
const $MARKS = Symbol("marks");

export function $marks(c, make) {
  return (c.value[$MARKS] ??= make());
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

// `Cause.raise(c)` (`[task.cause]`). A Fail is returned as the failure, and a Die is thrown again.
export function $causeRaise(c) {
  if (c.kind === $CAUSE_FAIL) return c.value;
  throw c.value;
}

// Marks the start of a release that may suspend: the current fiber is not interrupted until `$unhold`
// (`[task.interrupt]`).
export function $hold() {
  $s.hold();
}

// The end of that release, of handler `name`. `thrown` is as in `$releaseDefect`.
export function $unhold(thrown, name) {
  $s.released($thrown(thrown), name);
}

// ---- Releasing handlers (`[effect.handler]`, `[dyn.with]`, `[dyn.defect]`) ----

// What a with ends with when the release of handler `name` threw `error` (a defect, or `$Interrupted` if a suspend
// operation in it was dropped). `thrown` is what the body (and the releases inside it) threw, or undefined if it
// ended with a value or an error.
// If the body already ended in a defect, that first defect stays the result and the release's defect is added to its
// message as a note. Otherwise the release's defect becomes the result (`[dyn.defect]`). The scheduler decides it
// where the program has one, for the defect of an exhaustion.
export function $releaseDefect(thrown, error, name) {
  if ($s !== null) return $s.release_failed($thrown(thrown), $causeOf(error), name).value;
  if (thrown === undefined || $isInterrupted(thrown)) return error;
  if (!$isInterrupted(error)) {
    thrown.message += `\nnote: the release of handler ${name} also failed: ${$foreign(error).message}`;
  }
  return thrown;
}

// `Option[Cause]` of what the code inside a with threw.
function $thrown(thrown) {
  return thrown === undefined ? $None : { $tag: 0, $0: $causeOf(thrown) };
}

function $isInterrupted(x) {
  return x instanceof Error && x.name === "Interrupted";
}

// A failed assert (`[test.assert]`). `text` is the source text of the expression and may be empty. `location` is where
// the assert is, or undefined.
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

// Structural equality. Walks with an explicit stack so long lists do not use up the call stack. The
// first element or field is compared first: a difference at the head is found before the tail is walked.
// `floats`: the type may have a Float in it. Then an object is also compared with itself, since it is
// not equal to itself if it holds a NaN.
// Many paths may lead to the same objects (`Node(t, t) == Node(u, u)`), so one in about 64 of the pairs
// opened is remembered: its objects go into one group. The objects of a group are equal unless the walk
// has yet to find a difference, so a pair within a group is not opened again. Each pair remembered joins
// two groups, or puts an object compared with itself into its own, so the pairs opened stay in proportion
// to the objects there are, however they are shared. The steps from one pair remembered to the next vary:
// equal steps could keep time with a value that repeats, and miss the part that is shared.
export function $eq(a, b, floats = false) {
  const stack = [a, b];
  let left = 64;
  let seed = 0;
  let groups;
  while (stack.length > 0) {
    const y = stack.pop();
    const x = stack.pop();
    if (typeof x !== "object" || typeof y !== "object" || x === null || y === null) {
      // NaN is not equal to NaN (as in IEEE).
      if (x !== y) return false;
      continue;
    }
    if (x === y && !floats) continue;
    const group = groups && $groupOf(groups, x);
    if (group !== undefined && (x === y || group === $groupOf(groups, y))) continue;
    if (--left === 0) {
      seed = (Math.imul(seed, 1664525) + 1013904223) | 0;
      left = (seed >>> 25) + 1;
      groups ??= new Map();
      const other = $groupOf(groups, y) ?? y;
      groups.set(other, other);
      groups.set(group ?? x, other);
    }
    if (Array.isArray(x)) {
      if (!Array.isArray(y) || x.length !== y.length) return false;
      for (let i = x.length - 1; i >= 0; i--) stack.push(x[i], y[i]);
      continue;
    }
    const keys = Object.keys(x);
    if (keys.length !== Object.keys(y).length) return false;
    for (let i = keys.length - 1; i >= 0; i--) {
      const k = keys[i];
      if (!Object.hasOwn(y, k)) return false;
      stack.push(x[k], y[k]);
    }
  }
  return true;
}

// The object that stands for the group of `x`, or undefined if `x` is in none. Each object of a group
// leads to another one, and the one that stands for the group to itself. Shortens the way there.
function $groupOf(groups, x) {
  let up = groups.get(x);
  while (up !== undefined && up !== x) {
    const next = groups.get(up);
    groups.set(x, next);
    x = up;
    up = next;
  }
  return up;
}

// Strings are ordered lexicographically by code point. Returns a negative number, 0, or a positive number.
export function $scmp(a, b) {
  if (a === b) return 0;
  const n = a.length < b.length ? a.length : b.length;
  for (let i = 0; i < n; i++) {
    let x = a.charCodeAt(i);
    let y = b.charCodeAt(i);
    if (x !== y) {
      // Well-formed UTF-16: shift surrogates above U+E000..U+FFFF to match code point order.
      if (x >= 0xd800) x = x < 0xe000 ? x + 0x2000 : x - 0x0800;
      if (y >= 0xd800) y = y < 0xe000 ? y + 0x2000 : y - 0x0800;
      return x - y;
    }
  }
  return a.length - b.length;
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
// A write to a standard output whose reader has closed it (EPIPE) does not return: every fiber of every launch is
// interrupted (`[task.interrupt]`), and the fiber that wrote unwinds as interrupted from here. The launcher then
// exits with 141 and writes nothing. A closed standard error discards the write, and the program goes on. Other
// errors of the host (no descriptor at all) discard the write, as `console.log` does.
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
    for (const launch of [...$launches]) $s.interrupt_launch(launch);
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
  function fail(error) {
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
  let launch;
  // A callback that the host called later threw. What `main` has open is released before the program ends.
  proc.on("uncaughtException", (error) => {
    if (launch !== undefined && !over) launch.crash(error);
    else fail(error);
  });
  proc.on("beforeExit", () => {
    if (over) return;
    if (launch !== undefined) {
      launch.stalled();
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
      launch = $start(value, (ok, result) => (ok ? finish(result) : fail(result)));
    } else {
      finish(value);
    }
  } catch (error) {
    fail(error);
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

// The Prelude's `inspect(value)` (`[trait.builtin]`). `show` is the display function generated from the
// value's type.
export function $inspect(value, show) {
  return show(value);
}

// The cell that holds the state of a State (`[effect.state]`). Only the lowering creates and reads it.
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

// ---- String (`[target.string]`) ----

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

// The Core IR fusion of `Option.or` and of a `match` on `Bytes.get(b, i)`: `d` has already been
// evaluated. One comparison tests both ends: `>>> 0` makes a negative `i` larger than any size.
export function $bytesGetOr(b, i, d) {
  return (i >>> 0) < b.length ? b[i] : d;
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

// A call of `TextDecoder` costs more than joining up to 16 ASCII characters, except on Bun.
const $joinShortAscii = globalThis.Bun === undefined;

export function $bytesDecodeValidUtf8(b) {
  if ($joinShortAscii && b.length <= 16) {
    let s = "";
    for (let i = 0; i < b.length; i++) {
      if (b[i] >= 0x80) return $utf8Decoder.decode(b);
      s += String.fromCharCode(b[i]);
    }
    return s;
  }
  return $utf8Decoder.decode(b);
}

// `Rootstock.Repr`: a unit is a UTF-16 code unit.
export function $stringUnitAt(s, i) {
  return (i >>> 0) < s.length ? s.charCodeAt(i) : -1;
}

// An engine may give a slice that refers to `s`, and then a short part of a long input keeps all of
// it in memory. V8 copies a slice below 13 units. A longer one is joined to a space. Reading a unit
// makes the engine write the joined string out, and the result refers to that one. The unit has to be
// used: an optimized function leaves out a read whose result is not, and with it the copy.
export function $stringSliceUnits(s, from, to) {
  const part = s.slice(from, to);
  if (part.length < 13) return part;
  const own = " " + part;
  return own.charCodeAt(0) === 32 ? own.slice(1) : part;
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

// By `push`, as V8 looks for a hole at each read of an array that `new Array(n)` made, even a full
// one.
export function $arrayFill(value, count) {
  const out = [];
  for (let i = 0; i < count; i++) out.push(value);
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

// ---- Numeric conversions (`[target.number]`) ----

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

// Correctly rounded square root (`[api.float]`, experimental `float-math`).
export function $fsqrt(x) {
  return Math.sqrt(x);
}

// IEEE 754 binary64 bits as a UInt64, and the inverse (`[api.float]`, experimental `float-bits`).
// Every NaN has the same bits: the engines do not agree on the bits a NaN keeps.
export function $fToBits(x) {
  if (x !== x) return 0x7ff8000000000000n;
  const view = new DataView(new ArrayBuffer(8));
  view.setFloat64(0, x, true);
  return view.getBigUint64(0, true);
}

export function $fFromBits(bits) {
  const view = new DataView(new ArrayBuffer(8));
  view.setBigUint64(0, bits, true);
  return view.getFloat64(0, true);
}

// binary64 to binary32 with the host conversion, bits as a UInt.
export function $fToF32Bits(x) {
  if (x !== x) return 0x7fc00000;
  const view = new DataView(new ArrayBuffer(4));
  view.setFloat32(0, x, true);
  return view.getUint32(0, true);
}

export function $fFromF32Bits(bits) {
  const view = new DataView(new ArrayBuffer(4));
  view.setUint32(0, bits, true);
  return view.getFloat32(0, true);
}

// ---- Bitwise operations (`[fn.operator]`) ----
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

// ---- Display (a provisional Show implementation, `[trait.builtin]`) ----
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

// `Int.parse` (`[api.int]`): decimal digits with an optional sign, within the Int range. `None` otherwise.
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

// `Float.parse` (`[api.float]`): the forms `Float.to_string` writes. `None` otherwise.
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

// A function value in the debug display (`dbg`, `[trait.builtin]`).
export function $showFn(_) {
  return "<fn>";
}

// Strings are shown as written in source. Escapes are `\"`, `\\`, `\n`, and `\#` (only before `#{`).
// Control characters with no escape in the language are shown as `\t`, `\r`, or `\u{…}` (`[trait.builtin]`).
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
