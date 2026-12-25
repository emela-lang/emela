// Puts `Std.Runtime` in the place of the scheduler of the JS runtime (`kernel.rs`): a program
// imports this file as its runtime. `runtime.mjs` is the JS runtime, and `kernel.mjs` is the
// output of `exports.emel`, which exports the functions of `Std.Runtime` under their names.
import { $Defect, $Fail, $Interrupted } from "./runtime.mjs";
import * as k from "./kernel.mjs";

export * from "./runtime.mjs";
export {
  queue as $queue,
  offer as $offer,
  take as $take,
  try_offer as $tryOffer,
  try_take as $queuePoll,
  size as $size,
  close as $close,
  deferred as $deferred,
  complete as $complete,
  await_ as $deferredAwait,
  poll as $poll,
  semaphore as $semaphore,
  acquire as $acquire,
  try_acquire as $tryAcquire,
  release as $release,
  available as $available,
  join as $join,
  yield_value as $yield,
  next as $generatorNext,
} from "./kernel.mjs";

const ev = { __proto__: null };


export const $scope = (body, background = false) => k.scope(body, background, ev);
export const $fork = (scope, f) => run(k.fork(scope, f, ev));
export const $generator = (body) => run(k.generator(body, ev));
export const $generatorClose = (g) => k.generator_close(g);
export const $generatorResult = (g) => run(k.generator_result(g));
// A call from a function that does not suspend.
export const $sync = (result) =>
  typeof result?.next === "function" ? run(k.immediate(() => result, ev)) : result;
export const $syncWait = $sync;
export const $syncPerform = (op, args) =>
  $sync(
    (function* () {
      return yield { op, args };
    })(),
  );
export const $generatorNextSync = (g, input) => $sync(k.next(g, input));
export const $generatorCloseSync = (g) => $sync(k.generator_close(g));
export const $label = () => {};
export const $since = () => {};

// These are generators only because the code they are given may wait. They do not wait themselves.
function run(result) {
  if (typeof result?.next !== "function") return result;
  const r = result.next();
  if (!r.done) throw new $Interrupted();
  return r.value;
}

// The virtual time of `TestClock`: a sleep ends when nothing else can go on.
let sleepers = [];
globalThis[Symbol.for("emela.whenStalled")] = (at, signal) =>
  new Promise((resolve) => {
    const sleeper = { at, resolve };
    sleepers.push(sleeper);
    signal?.addEventListener("abort", () => (sleepers = sleepers.filter((s) => s !== sleeper)));
  });

function wakeSleeper() {
  if (sleepers.length === 0) return false;
  const first = sleepers.reduce((a, b) => (b.at < a.at ? b : a));
  sleepers = sleepers.filter((s) => s !== first);
  setImmediate(() => first.resolve());
  return true;
}

export function $start(gen, done) {
  let stalled = false;
  let ended = false;
  const root = run(
    k.start(
      () => gen,
      (exit) => {
        ended = true;
        // `None`, `Some(Success(value))` or `Some(Failure(cause))`.
        if (exit.$tag === 1) done(false, stalled ? new $Defect("deadlock") : new $Interrupted());
        else if (exit.$0.$tag === 0) done(true, exit.$0.$0);
        else done(exit.$0.$0.value instanceof $Fail, exit.$0.$0.value);
      },
      ev,
    ),
  );
  k.drain();
  return () => {
    if (wakeSleeper()) return;
    stalled = true;
    k.stalled(root);
    if (!ended) done(false, new $Interrupted());
    ended = true;
  };
}

// The launcher of `runtime.mjs` starts the program with this one (`kernel.rs`).
globalThis[Symbol.for("emela.start")] = $start;
