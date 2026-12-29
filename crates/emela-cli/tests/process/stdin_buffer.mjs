// Reads 100,000 lines of 100 bytes and then a line of 1 MiB through the built process.mjs, from a
// stand-in for `process.stdin` that gives chunks of 64 KiB while it is resumed. Prints whether every
// array of bytes that process.mjs made for the short lines is short, and whether it looked for a
// newline once in each byte.

import { EventEmitter } from "node:events";

// No two lines are the same, so that a byte left over from another line does not go unnoticed.
const line = (i) => String(i).padStart(9, "0").repeat(11);
const LINES = 100000;
const LONG = Array.from({ length: 1 << 17 }, (_, i) => String(i).padStart(8, "0")).join("");
const CHUNK = 65536;
const text = `${Array.from({ length: LINES }, (_, i) => line(i)).join("\n")}\n${LONG}\n`;
const input = new TextEncoder().encode(text);

let longest = 0;
let searched = 0;
globalThis.Uint8Array = class extends Uint8Array {
  constructor(...args) {
    super(...args);
    longest = Math.max(longest, this.length);
  }

  indexOf(...args) {
    const at = super.indexOf(...args);
    searched += at < 0 ? this.length : at + 1;
    return at;
  }
};

const stdin = new EventEmitter();
let given = 0;
let resumed = false;
let scheduled = false;
const schedule = () => {
  if (scheduled) return;
  scheduled = true;
  setImmediate(() => {
    scheduled = false;
    if (!resumed) return;
    if (given >= input.length) {
      stdin.emit("end");
      return;
    }
    const chunk = input.subarray(given, given + CHUNK);
    given += chunk.length;
    stdin.emit("data", chunk);
    schedule();
  });
};
stdin.pause = () => {
  resumed = false;
};
stdin.resume = () => {
  resumed = true;
  schedule();
};
Object.defineProperty(process, "stdin", { value: stdin });

const { waitLine, takeLine, taken } = await import("./target/emela/js/emela_core/std/process.mjs");

const next = async (expected) => {
  await waitLine();
  if (takeLine() !== 0 || taken() !== expected) {
    throw new Error(`${taken().slice(0, 200)} instead of ${expected.slice(0, 200)}`);
  }
};
for (let i = 0; i < LINES; i += 1) await next(line(i));
const short = longest <= 4 * (CHUNK + line(0).length);
console.log(`${LINES} lines, ${short ? "short arrays" : `an array of ${longest} bytes`}`);
await next(LONG);
// A line is looked for when an operation starts to wait, for each chunk, and when it is taken: the
// newline itself is found more than once.
const once = searched <= input.length + 4 * LINES;
console.log(`a line of ${LONG.length} bytes, ${once ? "searched once" : `${searched} bytes searched`}`);
