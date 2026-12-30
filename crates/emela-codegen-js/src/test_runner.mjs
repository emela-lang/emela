// The Emela test runner (`[test]`). Embedded at the top of the test entry module.
//
// Calls the test functions one by one and writes one result per line to stdout. Each line is `\x1eemela-test ` followed by JSON.
// Displaying the results (`test name ... ok`) is up to the caller (emela-driver).
// When inlined, the leading `export ` of each line is stripped, so write `export` only at the start of a line.

const $TEST_EVENT = "\x1eemela-test ";

// Through the runtime's output, the same synchronous path as what the program writes to standard output, so that
// the results come after it ([api.std.process]). Without the runtime (no test can suspend or write), through
// `process.stdout`.
function $testReport(event) {
  const text = $TEST_EVENT + JSON.stringify(event) + "\n";
  const output = globalThis[Symbol.for("emela.output")];
  if (output === undefined) process.stdout.write(text);
  else output.write(1, text);
}

// If the value returned by a test function is an unhandled error (`[test.constraints]`), returns its display. A
// failure comes back as the runtime's `$Fail` (`[target.js.outcome]`). The $Fail class is not loaded here, so it is
// recognized by a `Symbol.for` key.
function $testUnhandledError(value) {
  const show = value?.[Symbol.for("emela.fail")];
  return typeof show === "function" ? show.call(value) : undefined;
}

// Displays an exception thrown by a test function. A defect is an Error whose `name` is "Defect" (`[target.js.outcome]`).
// Other exceptions (thrown by external functions) are treated as defects too, prefixed with their name.
function $testDescribe(error) {
  if (error instanceof Error) {
    return error.name === "Defect" ? error.message : `${error.name}: ${error.message}`;
  }
  return String(error);
}

// Ties tests left suspended without resume (`[dyn.suspend]`), and exceptions thrown inside host callbacks,
// to the running test. `$testCurrent` is the running test's `{ crash, interrupt }`.
let $testCurrent = null;

// If the event loop is empty but the running test has not finished, that test is left suspended.
process.on("beforeExit", () => {
  $testCurrent?.interrupt();
});

process.on("uncaughtException", (error) => {
  if ($testCurrent !== null) {
    $testCurrent.crash(error);
  } else {
    process.stderr.write(`${error?.stack ?? String(error)}\n`, () => process.exit(1));
  }
});

function $testIsGenerator(value) {
  return Object.prototype.toString.call(value) === "[object Generator]";
}

// Calls one test function and returns its result. A suspending test function (one that returns a generator) is driven by `start` (the runtime's
// `$start`), waiting until it finishes, hits a defect, or unwinds while left suspended.
// The test function is the root fiber of its run: only how it ends is reported. An interruption of a child fiber
// ends that child, and the release of its group or background catches it (`[task.interrupt]`), so it never reaches here.
function $runTest(test, start) {
  return new Promise((resolve) => {
    let over = false;
    let launch;
    const finish = (result) => {
      if (over) return;
      over = true;
      $testCurrent = null;
      resolve(result);
    };
    const value = (v) => {
      const error = $testUnhandledError(v);
      finish(error === undefined ? { outcome: "ok" } : { outcome: "error", message: error });
    };
    // A failed assert's defect has its location (`[test.assert]`), shown apart from the message.
    const defect = (error) =>
      finish(
        error instanceof Error && error.name === "Interrupted"
          ? { outcome: "interrupted" }
          : error instanceof Error && error.name === "Defect" && typeof error.location === "string"
            ? { outcome: "defect", message: $testDescribe(error), location: error.location }
            : { outcome: "defect", message: $testDescribe(error) },
      );
    // Left suspended: unwind it through `stalled`, which runs the releases of its open withs (`[dyn.suspend]`) and then
    // reports `$Interrupted` (or a defect a release raised) to `defect`.
    const interrupt = () => (launch === undefined ? finish({ outcome: "interrupted" }) : launch.stalled());
    // A host callback threw: the test ends, with this defect, once the releases of its open withs have run.
    const crash = (error) => (launch === undefined ? defect(error) : launch.crash(error));
    $testCurrent = { crash, interrupt };
    let v;
    try {
      v = test();
    } catch (error) {
      defect(error);
      return;
    }
    if (typeof start === "function" && $testIsGenerator(v)) {
      launch = start(v, (ok, result) => (ok ? value(result) : defect(result)));
    } else {
      value(v);
    }
  });
}

// `tests` is an array of [display name, function]. A failure in one does not stop the rest (`[test.constraints]`).
// `start` is the runtime's `$start` exported by the output module (undefined if no test function can suspend).
export async function $runTests(tests, start) {
  for (const [name, test] of tests) {
    const result = await $runTest(test, start);
    $testReport({ event: "result", name, ...result });
  }
  $testReport({ event: "done" });
}
