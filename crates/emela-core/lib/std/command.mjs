// Host functions for SystemCommand (command.emel) on JS. Uses `node:child_process`.
//
// A child is made by `prepare`, filled by `addArg` and the like, run by `run`, and read by `error`,
// `exitCode` and the like. An external function cannot fail (`[ext.exception]`), so `run` leaves
// the name of the Emela error in `error` ("" when the program ended) and the handler raises it.
//
// The program is looked up here and not by the host, so that every target finds the same file: in
// the PATH of the environment given to the program, with relative paths resolved from the
// directory it runs in. A missing program is then also told apart from a missing directory, which
// the host reports with the same ENOENT.
//
// `detached` starts the program in a session and process group of its own, whose id is its pid.
// `stop` signals that group. `run` never stops the program itself: the handler calls `stop` in a
// release, which also runs when the waiting fiber is interrupted.
//
// `with Process` imports this module even when the program runs nothing, so it must load on a host
// without `node:child_process` too (the docs playground runs programs in a browser Worker).
// There, `run` leaves CommandFailure.

const onNode = globalThis.process?.versions?.node !== undefined;
const builtin = async (name) =>
  globalThis.process?.getBuiltinModule?.(name) ?? (onNode ? await import(name) : undefined);
const childProcess = await builtin("node:child_process");
const fs = await builtin("node:fs");
const os = await builtin("node:os");

/** How long the group has to end after SIGTERM, in milliseconds, before it gets SIGKILL. */
const GRACE = 2000;
/** How often `stop` looks whether the group has ended, in milliseconds. */
const TICK = 10;

const describe = (e) => (e instanceof Error ? e.message : String(e));

/** A program to run, with the environment of this process or an empty one. */
export const prepare = (program, inheritEnv, limit) => ({
  program,
  args: [],
  dir: undefined,
  env: new Map(inheritEnv ? Object.entries(globalThis.process?.env ?? {}) : []),
  limit,
  error: "",
  message: "",
  code: 0,
  signal: 0,
  stdout: { chunks: [], size: 0 },
  stderr: { chunks: [], size: 0 },
  process: undefined,
  // The program has ended.
  exited: false,
  // The program has ended and its output is closed: there is nothing to stop.
  closed: false,
  // What was written is dropped: `run` is over.
  discard: false,
  // Called when `exited` turns true, by `stop`.
  onExit: undefined,
});

export const addArg = (child, arg) => {
  child.args.push(arg);
};

export const setDir = (child, dir) => {
  child.dir = dir;
};

export const setEnv = (child, name, value) => {
  child.env.set(name, value);
};

export const unsetEnv = (child, name) => {
  child.env.delete(name);
};

const fail = (child, error, message = "") => {
  child.error = error;
  child.message = message;
};

const isFile = (path) => {
  try {
    return fs.statSync(path).isFile();
  } catch {
    return false;
  }
};

const exists = (path) => {
  try {
    fs.statSync(path);
    return true;
  } catch {
    return false;
  }
};

const isDirectory = (path) => {
  try {
    return fs.statSync(path).isDirectory();
  } catch {
    return false;
  }
};

const isExecutable = (path) => {
  if (!isFile(path)) return false;
  try {
    fs.accessSync(path, fs.constants.X_OK);
    return true;
  } catch {
    return false;
  }
};

const under = (base, path) => (path.startsWith("/") ? path : `${base}/${path}`);

/** The absolute path of the file to run, or undefined after leaving the error in `child`. */
function locate(child) {
  let base = globalThis.process.cwd();
  if (child.dir !== undefined) {
    if (!isDirectory(child.dir)) {
      fail(child, "CommandFailure", `the directory \`${child.dir}\` does not exist or is not a directory`);
      return undefined;
    }
    base = under(base, child.dir);
  }
  const { program } = child;
  let candidates = [];
  if (program.includes("/")) candidates = [under(base, program)];
  else if (program !== "" && child.env.has("PATH")) {
    // An empty entry of PATH is the directory the program runs in.
    candidates = child.env
      .get("PATH")
      .split(":")
      .map((entry) => `${under(base, entry === "" ? "." : entry)}/${program}`);
  }
  const found = candidates.find(isExecutable);
  if (found !== undefined) return found;
  // A directory on PATH that has the name of the program is not a program.
  if (candidates.some(program.includes("/") ? exists : isFile)) {
    fail(child, "CommandFailure", "permission denied");
  } else {
    fail(child, "ProgramNotFound");
  }
  return undefined;
}

/**
 * The programs that run. They are in groups of their own, so a signal sent to the group of this
 * process (Ctrl-C on a terminal) does not reach them: a signal that ends this process stops them
 * first.
 */
const running = new Set();
const ENDING = ["SIGINT", "SIGTERM", "SIGHUP"];

/** Waits without running anything else of this program. */
const pause = (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);

/**
 * Whether something of the group of `process` still runs. The host does not collect programs while
 * `onEnding` waits, and on Linux a group of programs that have ended can still be signaled.
 */
function groupRuns(process) {
  if (!signalGroup(process, 0)) return false;
  if (globalThis.process.platform !== "linux") return true;
  return fs.readdirSync("/proc").some((pid) => {
    if (!/^\d+$/.test(pid)) return false;
    try {
      // `pid (name) state ppid pgrp ...`, where the name may hold spaces and parentheses.
      const stat = fs.readFileSync(`/proc/${pid}/stat`, "utf8");
      const [state, , group] = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
      return Number(group) === process.pid && state !== "Z" && state !== "X";
    } catch {
      return false;
    }
  });
}

/**
 * It does not return to the event loop while it waits: the fibers that wait for the programs would
 * go on, and start the next ones.
 */
function onEnding(name) {
  const processes = [...running].map((child) => child.process);
  for (const process of processes) signalGroup(process, "SIGTERM");
  const deadline = performance.now() + GRACE;
  while (performance.now() < deadline && processes.some(groupRuns)) pause(TICK);
  for (const process of processes) signalGroup(process, "SIGKILL");
  for (const ending of ENDING) globalThis.process.removeListener(ending, onEnding);
  // Ends this process as if there were no listener.
  globalThis.process.kill(globalThis.process.pid, name);
  // The signal may come a moment later.
  pause(GRACE);
}

function addRunning(child) {
  if (running.size === 0) for (const ending of ENDING) globalThis.process.on(ending, onEnding);
  running.add(child);
}

function removeRunning(child) {
  if (!running.delete(child) || running.size > 0) return;
  for (const ending of ENDING) globalThis.process.removeListener(ending, onEnding);
}

/** Starts the program. False after leaving the error in `child`. */
function start(child) {
  if (childProcess === undefined || globalThis.process.platform === "win32") {
    fail(child, "CommandFailure", "this host cannot run programs");
    return false;
  }
  try {
    const file = locate(child);
    if (file === undefined) return false;
    child.process = childProcess.spawn(file, child.args, {
      argv0: child.program,
      cwd: child.dir,
      env: Object.fromEntries(child.env),
      stdio: ["pipe", "pipe", "pipe"],
      detached: true,
      shell: false,
    });
  } catch (e) {
    fail(child, "CommandFailure", describe(e));
    return false;
  }
  if (child.process.pid !== undefined) addRunning(child);
  return true;
}

/**
 * Runs the program, and returns a promise resolved once it has ended and its output is closed,
 * once there is an error, or once `signal` aborts.
 */
export function run(child, stdin, signal) {
  if (!start(child)) return undefined;
  const { process } = child;
  return new Promise((resolve) => {
    const finish = () => {
      child.discard = true;
      signal?.removeEventListener("abort", finish);
      resolve(undefined);
    };
    signal?.addEventListener("abort", finish, { once: true });
    process.on("error", (e) => {
      // Not started (`pid` is undefined), so no `exit` follows. Other errors have nothing to add.
      if (process.pid !== undefined) return;
      child.exited = child.closed = true;
      if (child.error === "") fail(child, "CommandFailure", describe(e));
      finish();
    });
    process.on("exit", (code, name) => {
      child.exited = true;
      child.code = code ?? 0;
      child.signal = name === null || name === undefined ? 0 : (os.constants.signals[name] ?? 0);
      child.onExit?.();
    });
    process.on("close", () => {
      child.closed = true;
      removeRunning(child);
      finish();
    });
    for (const stream of ["stdout", "stderr"]) {
      const { chunks } = child[stream];
      process[stream]?.on("error", () => {});
      process[stream]?.on("data", (chunk) => {
        // Still read, so that a program that is being stopped does not block on its output.
        if (child.discard) return;
        chunks.push(chunk);
        child[stream].size += chunk.length;
        if (child[stream].size > child.limit) {
          fail(child, "OutputTooLarge");
          finish();
        }
      });
    }
    // The program may end or close its standard input before it has read all of it (EPIPE).
    process.stdin?.on("error", () => {});
    process.stdin?.end(stdin);
  });
}

/** Signals the process group of the program. False if nothing of it is left. */
function signalGroup(process, signal) {
  try {
    globalThis.process.kill(-process.pid, signal);
    return true;
  } catch {
    // ESRCH, or EPERM when only processes that have ended and were not collected are left (macOS).
    return false;
  }
}

/**
 * Stops the group of the program unless `run` saw its end: SIGTERM, then SIGKILL after `GRACE`, or
 * at once if `signal` aborts (the launch ends). Resolves once the program, and what is left of its
 * group, have ended.
 */
export function stop(child, signal) {
  const { process } = child;
  if (process === undefined || child.closed) return undefined;
  return new Promise((resolve) => {
    let killed = false;
    let timer;
    const kill = () => {
      killed = true;
      signalGroup(process, "SIGKILL");
    };
    const onAbort = () => {
      kill();
      look();
    };
    const look = () => {
      if (!child.exited || (!killed && signalGroup(process, 0))) return;
      clearInterval(timer);
      removeRunning(child);
      child.onExit = undefined;
      signal?.removeEventListener("abort", onAbort);
      // A process that left the group may still hold these open.
      process.stdout?.destroy();
      process.stderr?.destroy();
      resolve(undefined);
    };
    process.stdin?.destroy();
    signalGroup(process, "SIGTERM");
    const deadline = performance.now() + GRACE;
    timer = setInterval(() => {
      if (!killed && performance.now() >= deadline) kill();
      look();
    }, TICK);
    child.onExit = look;
    if (signal?.aborted) onAbort();
    else signal?.addEventListener("abort", onAbort, { once: true });
  });
}

const collected = ({ chunks }) => (chunks.length === 1 ? chunks[0] : Buffer.concat(chunks));

export const error = (child) => child.error;
export const message = (child) => child.message;
export const signal = (child) => child.signal;
export const exitCode = (child) => child.code;
export const stdout = (child) => collected(child.stdout);
export const stderr = (child) => collected(child.stderr);
