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
// `with Process()` imports this module even when the program runs nothing, so it must load on a
// host without `node:child_process` too (the docs playground runs programs in a browser Worker).
// There, and on Windows, `run` leaves CommandFailure.

const onNode = globalThis.process?.versions?.node !== undefined;
const builtin = async (name) =>
  globalThis.process?.getBuiltinModule?.(name) ??
  (onNode ? await import(name).catch(() => undefined) : undefined);
const childProcess = await builtin("node:child_process");
const fs = await builtin("node:fs");
const os = await builtin("node:os");

/** How long the group has to end after SIGTERM, in milliseconds, before it gets SIGKILL. */
const GRACE = 2000;
/** How often a stop looks whether the group has ended, in milliseconds. */
const TICK = 10;

const describe = (e) => (e instanceof Error ? e.message : String(e));

/** A program to run, with the environment of this process or an empty one. */
export const prepare = (program, inheritEnv, limit) => ({
  program,
  args: [],
  dir: undefined,
  inheritEnv,
  // The changes to the environment: a name and its value, or undefined to leave it out.
  changes: [],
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
  // Nothing of the group was left when the program ended. Its id may belong to another group from
  // then on, so it is not signaled any more.
  groupEnded: false,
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
  child.changes.push([name, value]);
};

export const unsetEnv = (child, name) => {
  child.changes.push([name, undefined]);
};

const fail = (child, error, message = "") => {
  child.error = error;
  child.message = message;
};

/** The environment given to the program. */
function environment(child) {
  const env = new Map(child.inheritEnv ? Object.entries(globalThis.process.env) : []);
  for (const [name, value] of child.changes) {
    if (value === undefined) env.delete(name);
    else env.set(name, value);
  }
  return env;
}

/** A file on PATH that this process may execute. */
const isProgram = (path) => {
  try {
    if (!fs.statSync(path).isFile()) return false;
    fs.accessSync(path, fs.constants.X_OK);
    return true;
  } catch {
    return false;
  }
};

/** Whether there is something at `path`. Throws when the host does not let this process look. */
const exists = (path) => {
  try {
    fs.statSync(path);
    return true;
  } catch (e) {
    if (e?.code === "ENOENT" || e?.code === "ENOTDIR") return false;
    throw e;
  }
};

const under = (base, path) => (path.startsWith("/") ? path : `${base}/${path}`);

/** The absolute path of the file to run, or undefined when there is none. */
function locate({ program, dir }, env) {
  // The working directory may have been removed, which matters only to a relative path.
  const base = () => (dir?.startsWith("/") ? dir : under(globalThis.process.cwd(), dir ?? "."));
  const resolve = (path) => (path.startsWith("/") ? path : under(base(), path));
  if (program.includes("/")) {
    const path = resolve(program);
    return exists(path) ? path : undefined;
  }
  return (env.get("PATH") ?? "")
    .split(":")
    .filter((entry) => entry !== "")
    .map((entry) => `${resolve(entry)}/${program}`)
    .find(isProgram);
}

/**
 * Fails for a text file that does not start with `#!`, which the system cannot execute. The host may
 * start it with execvp(3), which gives such a file to a shell.
 */
function refuseText(path) {
  const head = new Uint8Array(256);
  let size;
  let fd;
  try {
    // Something else than a file, as a pipe, is the host's to refuse: opening it could wait.
    if (!fs.statSync(path).isFile()) return;
    fd = fs.openSync(path, "r");
    size = fs.readSync(fd, head, 0, head.length, 0);
  } catch {
    // It may be executed but not read.
    return;
  } finally {
    if (fd !== undefined) fs.closeSync(fd);
  }
  if (head[0] === 0x23 && head[1] === 0x21) return;
  // Every format of an executable has a zero byte in its header.
  if (!head.subarray(0, size).includes(0)) throw new Error(`spawn ${path} ENOEXEC`);
}

/**
 * The programs that run. They are in groups of their own, so a signal sent to the group of this
 * process (Ctrl-C on a terminal) does not reach them: a signal that ends this process stops them
 * first.
 */
const running = new Set();
const ENDING = ["SIGINT", "SIGTERM", "SIGHUP"];
/** Those of `ENDING` that `onEnding` listens to. */
let listening = [];

/** Waits without running anything else of this program. */
const pause = (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);

/** Signals the process group of the program. False if nothing of it is left. */
function signalGroup(process, signal) {
  if (process.pid === undefined) return false;
  try {
    globalThis.process.kill(-process.pid, signal);
    return true;
  } catch {
    // ESRCH, or EPERM when only processes that have ended and were not collected are left (macOS).
    return false;
  }
}

/**
 * Whether something of the group of `process` still runs. On Linux a process that has ended can be
 * signaled until its parent has collected it, which this process does not do while `onEnding` waits
 * and which nothing may do in a container, so the state of each process is read there.
 */
function groupRuns(process) {
  if (!signalGroup(process, 0)) return false;
  if (globalThis.process.platform !== "linux") return true;
  // Twice, since a process may end after it has started another one that the first look missed.
  return procHasGroup(process.pid) || procHasGroup(process.pid);
}

/** Whether /proc has a process of `group` that has not ended. True where there is no /proc. */
function procHasGroup(group) {
  let entries;
  try {
    entries = fs.readdirSync("/proc");
  } catch {
    return true;
  }
  return entries.some((pid) => {
    if (!/^\d+$/.test(pid)) return false;
    try {
      // `pid (name) state ppid pgrp ...`, where the name may hold spaces and parentheses.
      const stat = fs.readFileSync(`/proc/${pid}/stat`, "utf8");
      const [state, , pgrp] = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
      return Number(pgrp) === group && state !== "Z" && state !== "X";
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
  // Another listener decides what the signal does, and this process does not end by it.
  if (globalThis.process.listenerCount(name) > 1) return;
  const left = () => [...running].filter((child) => groupRuns(child.process));
  for (const child of running) signalGroup(child.process, "SIGTERM");
  let deadline = performance.now() + GRACE;
  let still = left();
  while (still.length > 0 && performance.now() < deadline) {
    pause(TICK);
    still = left();
  }
  for (const child of still) signalGroup(child.process, "SIGKILL");
  // What does not even end by SIGKILL (it waits in the kernel) does not hold this process for ever.
  deadline = performance.now() + GRACE;
  while (left().length > 0 && performance.now() < deadline) pause(TICK);
  unlisten();
  // Ends this process as if there were no listener.
  globalThis.process.kill(globalThis.process.pid, name);
  // The signal may come a moment later.
  pause(GRACE);
}

/** The signals that this process ignores, as a set of bits, where the system tells it. */
function ignoredSignals() {
  try {
    const status = fs.readFileSync("/proc/self/status", "utf8");
    return BigInt(`0x${/^SigIgn:\s*([0-9a-f]+)/m.exec(status)[1]}`);
  } catch {
    return 0n;
  }
}

/** Before a program starts, so that no signal comes between the two. */
function listen() {
  if (listening.length > 0) return;
  // A listener would take the place of ignoring the signal, as under nohup.
  const ignored = ignoredSignals();
  listening = ENDING.filter((name) => ((ignored >> BigInt(os.constants.signals[name] - 1)) & 1n) === 0n);
  for (const name of listening) globalThis.process.on(name, onEnding);
}

function unlisten() {
  for (const name of listening) globalThis.process.removeListener(name, onEnding);
  listening = [];
}

function removeRunning(child) {
  running.delete(child);
  if (running.size === 0) unlisten();
}

/** Starts the program. False after leaving the error in `child`. */
function start(child) {
  if (childProcess?.spawn === undefined || globalThis.process.platform === "win32") {
    fail(child, "CommandFailure", "running a program is not supported on this platform");
    return false;
  }
  try {
    // Fails with the host's text unless it is a directory that the program can run in.
    if (child.dir !== undefined) fs.statSync(child.dir === "" ? "" : `${child.dir}/.`);
    const env = environment(child);
    const file = locate(child, env);
    if (file === undefined) {
      fail(child, "ProgramNotFound");
      return false;
    }
    fs.accessSync(file, fs.constants.X_OK);
    refuseText(file);
    listen();
    child.process = childProcess.spawn(file, child.args, {
      argv0: child.program,
      cwd: child.dir,
      env: Object.fromEntries(env),
      stdio: ["pipe", "pipe", "pipe"],
      detached: true,
      shell: false,
    });
  } catch (e) {
    fail(child, "CommandFailure", describe(e));
  }
  if (child.process?.pid !== undefined) running.add(child);
  else if (running.size === 0) unlisten();
  return child.process !== undefined;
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
    process.on("error", (e) => {
      // Not started (`pid` is undefined), so no `exit` follows. Other errors have nothing to add.
      if (process.pid !== undefined) return;
      child.exited = child.closed = true;
      if (child.error === "") fail(child, "CommandFailure", describe(e));
      child.onExit?.();
      finish();
    });
    process.on("exit", (code, name) => {
      child.exited = true;
      child.code = code ?? 0;
      child.signal = name === null || name === undefined ? 0 : (os.constants.signals[name] ?? 0);
      if (!signalGroup(process, 0)) {
        child.groupEnded = true;
        removeRunning(child);
      }
      child.onExit?.();
    });
    process.on("close", () => {
      // A program that did not start closes too, after its `error`.
      if (process.pid === undefined) return;
      child.closed = true;
      // `stop` still has the rest of the group to end.
      if (child.onExit === undefined) removeRunning(child);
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
    if (signal?.aborted) finish();
    else signal?.addEventListener("abort", finish, { once: true });
  });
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
    let timer;
    const send = (name) => {
      if (!child.groupEnded) signalGroup(process, name);
    };
    const look = () => {
      if (!child.exited || (!child.groupEnded && groupRuns(process))) return;
      clearInterval(timer);
      child.onExit = undefined;
      removeRunning(child);
      signal?.removeEventListener("abort", onAbort);
      // A process that left the group may still hold these open.
      process.stdout?.destroy();
      process.stderr?.destroy();
      resolve(undefined);
    };
    const onAbort = () => {
      send("SIGKILL");
      look();
    };
    process.stdin?.destroy();
    send("SIGTERM");
    const deadline = performance.now() + GRACE;
    timer = setInterval(() => {
      if (performance.now() >= deadline) send("SIGKILL");
      look();
    }, TICK);
    child.onExit = look;
    signal?.addEventListener("abort", onAbort, { once: true });
    if (signal?.aborted) onAbort();
    else look();
  });
}

function collected({ chunks, size }) {
  const bytes = new Uint8Array(size);
  let at = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, at);
    at += chunk.length;
  }
  return bytes;
}

export const error = (child) => child.error;
export const message = (child) => child.message;
export const signal = (child) => child.signal;
export const exitCode = (child) => child.code;
export const stdout = (child) => collected(child.stdout);
export const stderr = (child) => collected(child.stderr);
