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

/** The absolute path of `path`, which is relative to the directory the program runs in. */
function resolveIn(dir, path) {
  // The working directory may have been removed, which matters only to a relative path.
  if (path.startsWith("/")) return path;
  return under(dir?.startsWith("/") ? dir : under(globalThis.process.cwd(), dir ?? "."), path);
}

/** The absolute path of the file to run, or undefined when there is none. */
function locate({ program, dir }, env) {
  const resolve = (path) => resolveIn(dir, path);
  if (program.includes("/")) {
    const path = resolve(program);
    return exists(path) ? path : undefined;
  }
  for (const entry of (env.get("PATH") ?? "").split(":")) {
    if (entry === "") continue;
    const path = `${resolve(entry)}/${program}`;
    if (isProgram(path)) return path;
  }
  return undefined;
}

// ---- Keeping files away from the shell ----
//
// Node.js on Linux, and Deno, start a program with execvp(3). When the system answers ENOEXEC (it does
// not know the format of the file), that function gives the file to `/bin/sh`. No option of
// `node:child_process` turns this off, and the host has no other way to start a program, so the
// files that the system would answer so are refused before (`canExecute`). Node.js on macOS and Bun
// start programs without such a function, and do not need this.
//
// `canExecute` follows what the kernel accepts: `#!` with an interpreter that it accepts too, the
// executables of this machine, and what is registered with binfmt_misc, such as the binaries of
// another CPU under emulation. For some files it cannot tell. They are started, and on Linux
// `becameShell` then finds the ones that the system refused:
//
// - A file that cannot be read (one with only the execute permission, as sudo is on some systems). The
//   shell cannot read it either, so nothing of it runs.
// - An executable of another CPU where /proc does not show what is registered, as in a container, a
//   32-bit one that the kernel may be built without, and one with headers that not every kernel takes.
//   The shell gets a binary and not a script.
//
// When such a file is the interpreter of a script, the shell would run the script, which it can read.
// So the interpreter is started itself, with the arguments that the kernel gives it (`direct`).

const usesExecvp =
  globalThis.Bun === undefined &&
  (globalThis.Deno !== undefined || globalThis.process?.platform === "linux");

/** The bytes of a file that the kernel looks at to tell its format. */
const HEAD = 256;

/** `length` bytes of the file at `path`, or fewer at its end, or undefined when it cannot be read. */
function readAt(path, offset, length) {
  let fd;
  try {
    // Opening a pipe could wait.
    const stat = fs.statSync(path);
    if (!stat.isFile()) return undefined;
    fd = fs.openSync(path, "r");
    const bytes = Buffer.alloc(length);
    return bytes.subarray(0, fs.readSync(fd, bytes, 0, length, offset));
  } catch {
    return undefined;
  } finally {
    if (fd !== undefined) fs.closeSync(fd);
  }
}

/** Whether `path` is a file that this process may execute. */
function isExecutable(path) {
  try {
    fs.accessSync(path, fs.constants.X_OK);
    return fs.statSync(path).isFile();
  } catch {
    return false;
  }
}

/** Reads the numbers of an ELF file at places in `bytes`. */
const numbers = (bytes, little) => ({
  u16: (at) => (little ? bytes.readUInt16LE(at) : bytes.readUInt16BE(at)),
  u32: (at) => (little ? bytes.readUInt32LE(at) : bytes.readUInt32BE(at)),
  u64: (at) => Number(little ? bytes.readBigUInt64LE(at) : bytes.readBigUInt64BE(at)),
});

/**
 * What the ELF executable at `path`, which starts with `bytes`, is for. Undefined when it is none, or
 * one that every kernel refuses. `sure` is whether every kernel for its machine takes its headers.
 */
function elf(path, bytes) {
  if (bytes.length < 52 || bytes.toString("latin1", 0, 4) !== "\x7fELF") return undefined;
  const wide = bytes[4] === 2;
  const little = bytes[5] === 1;
  if ((!wide && bytes[4] !== 1) || (!little && bytes[5] !== 2) || (wide && bytes.length < 64)) return undefined;
  const { u16, u32, u64 } = numbers(bytes, little);
  const type = u16(16);
  // The program headers: where they are, the size of one, and the size of all.
  const at = wide ? u64(32) : u32(28);
  const entry = u16(wide ? 54 : 42);
  const size = entry * u16(wide ? 56 : 44);
  // Executables are of the type ET_EXEC or ET_DYN.
  if ((type !== 2 && type !== 3) || entry !== (wide ? 56 : 32) || size === 0 || size > 65536) return undefined;
  const table = readAt(path, at, size);
  if (table?.length !== size) return undefined;
  // Some kernels take no more than a page.
  let sure = size <= 4096;
  let linked = false;
  const header = numbers(table, little);
  for (let i = 0; i < size; i += entry) {
    const kind = header.u32(i);
    const offset = wide ? header.u64(i + 8) : header.u32(i + 4);
    const length = wide ? header.u64(i + 32) : header.u32(i + 16);
    if (kind === 3 && !linked) {
      // PT_INTERP, of which the first counts: the path of the dynamic linker, which ends with a zero.
      linked = true;
      if (length < 2 || length > 4096) return undefined;
      const name = readAt(path, offset, length);
      if (name?.length !== length || name[length - 1] !== 0) return undefined;
    } else if (kind === 0x6474e553) {
      sure &&= length <= 1024 && isPropertyNote(readAt(path, offset, length), wide, little);
    }
  }
  return { wide, little, machine: u16(18), sure };
}

/** Whether `note` is a well-formed PT_GNU_PROPERTY, which some kernels check. */
function isPropertyNote(note, wide, little) {
  if (note === undefined || note.length < 16) return false;
  const { u32 } = numbers(note, little);
  // The size of the name, the size of the properties, NT_GNU_PROPERTY_TYPE_0 and the name.
  const end = 16 + u32(4);
  if (u32(0) !== 4 || u32(8) !== 5 || note.toString("latin1", 12, 16) !== "GNU\0" || end > note.length) return false;
  let last = -1;
  let at = 16;
  while (at < end) {
    if (at + 8 > end) return false;
    const kind = u32(at);
    const size = u32(at + 4);
    // In ascending order. 0xc0000000 is that of AArch64 (and none of x86), with 4 bytes.
    if (kind <= last || at + 8 + size > end || (kind === 0xc0000000 && size !== 4)) return false;
    last = kind;
    const unit = wide ? 8 : 4;
    at += 8 + Math.ceil(size / unit) * unit;
  }
  return at === end;
}

/** The 32-bit machines (`e_machine`) whose programs the kernel of a 64-bit one may run too. */
const COMPAT = new Map([
  // x86-64: i386 and x32.
  [62, [3, 62]],
  // AArch64: ARM.
  [183, [40]],
]);

/**
 * Whether the system runs an ELF executable without help, by the machine of the host. Undefined when
 * that depends on the kernel.
 */
function isOfThisMachine(file) {
  const path = "/proc/self/exe";
  const self = readAt(path, 0, HEAD);
  const own = self && elf(path, self);
  // Other kernels also look at the flags of the file.
  if (!own || !COMPAT.has(own.machine)) return undefined;
  if (file.little !== own.little) return false;
  if (file.wide !== own.wide) return COMPAT.get(own.machine).includes(file.machine) ? undefined : false;
  if (file.machine !== own.machine) return false;
  return file.sure ? true : undefined;
}

/** Whether binfmt_misc has an interpreter for the file, or undefined when it does not show. */
function isRegistered(path, bytes) {
  const dir = "/proc/sys/fs/binfmt_misc";
  try {
    if (!fs.readFileSync(`${dir}/status`, "utf8").startsWith("enabled")) return false;
    return fs.readdirSync(dir).some((name) => {
      if (name === "status" || name === "register") return false;
      const entry = fs.readFileSync(`${dir}/${name}`, "utf8");
      if (!entry.startsWith("enabled")) return false;
      const field = (key) => new RegExp(`^${key} (.*)$`, "m").exec(entry)?.[1];
      const extension = field("extension");
      if (extension !== undefined) return path.slice(path.lastIndexOf("/") + 1).endsWith(extension);
      const magic = Buffer.from(field("magic") ?? "", "hex");
      const mask = Buffer.from(field("mask") ?? "", "hex");
      const offset = Number(field("offset") ?? 0);
      return (
        magic.length > 0 &&
        magic.every((byte, i) => (((bytes[offset + i] ?? 0) ^ byte) & (mask[i] ?? 0xff)) === 0)
      );
    });
  } catch {
    return undefined;
  }
}

/**
 * The interpreter that a file starting with `#!` names, and its argument if there is one. Undefined
 * when it names none, or one that is not UTF-8, whose file this host cannot look at.
 */
function interpreter(bytes) {
  const text = bytes.toString("latin1", 2);
  const end = text.indexOf("\n");
  const line = (end === -1 ? text : text.slice(0, end)).replace(/^[ \t]+/, "").replace(/[ \t]+$/, "");
  if (line === "") return undefined;
  const name = /^[^ \t\0]*/.exec(line)[0];
  // A name that goes on after what the kernel looks at.
  if (end === -1 && bytes.length === HEAD && text.endsWith(name)) return undefined;
  const decode = (part) => Buffer.from(part, "latin1").toString();
  const path = decode(name);
  if (Buffer.from(path).toString("latin1") !== name) return undefined;
  // All the rest is one argument, up to a zero.
  const argument = line[name.length] === "\0" ? "" : line.slice(name.length).replace(/^[ \t]+/, "").split("\0")[0];
  return { name: path, argument: argument === "" ? undefined : decode(argument) };
}

const isScript = (bytes) => bytes?.[0] === 0x23 && bytes[1] === 0x21;

/** The first bytes of a Mach-O executable, for one machine or for several. */
const MACH_O = new Set(["cefaedfe", "cffaedfe", "cafebabe", "cafebabf"]);

/**
 * Whether the system knows the format of the file at `path`, or undefined when that cannot be told.
 * Also true when it answers with another error than ENOEXEC, which the host then reports. `resolve`
 * gives the path of a relative one.
 */
function canExecute(path, resolve, depth = 0) {
  // More interpreters than the kernel follows (ELOOP).
  if (depth > 5) return true;
  const bytes = readAt(path, 0, HEAD);
  if (bytes === undefined) return isExecutable(path) ? undefined : true;
  const registered = globalThis.process.platform === "linux" ? isRegistered(path, bytes) : false;
  if (registered) return true;
  if (isScript(bytes)) {
    const by = interpreter(bytes);
    if (by === undefined) return false;
    return by.name === "" || canExecute(resolve(by.name), resolve, depth + 1);
  }
  if (globalThis.process.platform !== "linux") return MACH_O.has(bytes.toString("hex", 0, 4));
  const file = elf(path, bytes);
  if (file === undefined) return false;
  const own = isOfThisMachine(file);
  return own === false && registered === undefined ? undefined : own;
}

/**
 * The start of `file` with its interpreter in the place of a script, for a file of which `canExecute`
 * cannot tell: the file that is no script, and the arguments as the kernel makes them.
 */
function direct(file, argv0, args, resolve) {
  // The kernel gives the first script by its path, and an interpreter that is one as it is named.
  let named = file;
  for (;;) {
    const bytes = readAt(file, 0, HEAD);
    const by = isScript(bytes) ? interpreter(bytes) : undefined;
    if (by === undefined) return { file, argv0, args };
    args = [...(by.argument === undefined ? [] : [by.argument]), named, ...args];
    argv0 = named = by.name;
    file = resolve(by.name);
  }
}

/** What the kernel shows of a process, or undefined: its name, its state and its arguments. */
function look(pid) {
  try {
    // `pid (name) state ...`. A process that has ended is still there, without its arguments, until
    // the host collects it in its event loop.
    const stat = fs.readFileSync(`/proc/${pid}/stat`, "latin1");
    const end = stat.lastIndexOf(")");
    const args = fs.readFileSync(`/proc/${pid}/cmdline`, "utf8").split("\0");
    return { name: stat.slice(stat.indexOf("(") + 1, end), ended: stat[end + 2] === "Z", args };
  } catch {
    return undefined;
  }
}

/**
 * Whether execvp(3) has given `file` to the shell, called right after the start for a file of which
 * `canExecute` could not tell. The shell is then started as `/bin/sh <file> ...`. The kernel names a
 * process after the file that it executes, which is the script and not `sh` for one with `#!`.
 */
function becameShell(pid, file) {
  if (globalThis.process.platform !== "linux" || file.endsWith("/sh")) return false;
  const own = look("self")?.name;
  // The host goes on a moment before the kernel has set the name, which is that of this process until
  // then, and the arguments.
  for (let i = 0; i < 1000; i++) {
    const seen = look(pid);
    if (seen === undefined) return false;
    const unset = seen.name === own && !file.endsWith(`/${own}`);
    if (seen.ended || (!unset && seen.args.length > 1)) {
      return seen.name === "sh" && (seen.ended || (seen.args[0] === "/bin/sh" && seen.args[1] === file));
    }
  }
  return false;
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

/** Whether there is a process of this id, also one that this process may not signal. */
function processExists(pid) {
  try {
    globalThis.process.kill(pid, 0);
    return true;
  } catch (e) {
    return e?.code !== "ESRCH";
  }
}

/** Signals the process group of the program. False if nothing of it is left. */
function signalGroup(child, signal) {
  const pid = child.process?.pid;
  if (pid === undefined || child.groupEnded) return false;
  // The host has collected the program. While something of its group is left, the system gives its id
  // to no other process, so a process of that id is a new one, whose group is not that of the program.
  if (child.exited && processExists(pid)) {
    child.groupEnded = true;
    return false;
  }
  try {
    globalThis.process.kill(-pid, signal);
    return true;
  } catch {
    // ESRCH, or EPERM when only processes that have ended and were not collected are left (macOS).
    return false;
  }
}

/**
 * Whether something of the group of the program still runs. On Linux a process that has ended can be
 * signaled until its parent has collected it, which this process does not do while `onEnding` waits
 * and which nothing may do in a container, so the state of each process is read there.
 */
function groupRuns(child) {
  if (!signalGroup(child, 0)) return false;
  if (globalThis.process.platform !== "linux") return true;
  // Twice, since a process may end after it has started another one that the first look missed.
  return procHasGroup(child.process.pid) || procHasGroup(child.process.pid);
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
  const left = () => [...running].filter((child) => groupRuns(child));
  for (const child of running) signalGroup(child, "SIGTERM");
  let deadline = performance.now() + GRACE;
  let still = left();
  while (still.length > 0 && performance.now() < deadline) {
    pause(TICK);
    still = left();
  }
  for (const child of still) signalGroup(child, "SIGKILL");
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
    const resolve = (path) => resolveIn(child.dir, path);
    const known = usesExecvp ? canExecute(file, resolve) : true;
    if (known === false) throw new Error(`spawn ${file} ENOEXEC`);
    listen();
    const given = { file, argv0: child.program, args: child.args };
    const started = known === undefined ? direct(file, given.argv0, given.args, resolve) : given;
    child.process = childProcess.spawn(started.file, started.args, {
      argv0: started.argv0,
      cwd: child.dir,
      env: Object.fromEntries(env),
      stdio: ["pipe", "pipe", "pipe"],
      detached: true,
      shell: false,
    });
    if (known === undefined && child.process.pid !== undefined && becameShell(child.process.pid, started.file)) {
      signalGroup(child, "SIGKILL");
      fail(child, "CommandFailure", `spawn ${file} ENOEXEC`);
    }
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
      // Node.js gives code 0 and no name for a signal that it has no name for (SIGRTMIN on Linux), which
      // is what it gives for a program that exited with 0: the two cannot be told apart.
      child.signal = name === null || name === undefined ? 0 : (os.constants.signals[name] ?? 0);
      if (!signalGroup(child, 0)) {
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
    // `start` has found that this is not the program.
    if (child.error !== "" || signal?.aborted) finish();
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
    const look = () => {
      if (!child.exited || groupRuns(child)) return;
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
      signalGroup(child, "SIGKILL");
      look();
    };
    process.stdin?.destroy();
    signalGroup(child, "SIGTERM");
    const deadline = performance.now() + GRACE;
    timer = setInterval(() => {
      if (performance.now() >= deadline) signalGroup(child, "SIGKILL");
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
