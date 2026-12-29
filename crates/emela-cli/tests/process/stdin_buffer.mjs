// Reads 100,000 lines of 100 bytes through the built process.mjs, from a stand-in for
// `process.stdin` that gives a chunk of 64 KiB for each wait. Prints the number of lines, and
// whether every array of bytes that process.mjs made is short.

import { EventEmitter } from "node:events";

const LINE = `${"x".repeat(99)}\n`;
const CHUNK = 65536;
const input = new TextEncoder().encode(LINE.repeat(100000));

let longest = 0;
globalThis.Uint8Array = class extends Uint8Array {
  constructor(...args) {
    super(...args);
    longest = Math.max(longest, this.length);
  }
};

let given = 0;
const stdin = new EventEmitter();
stdin.pause = () => {};
stdin.resume = () =>
  setImmediate(() => {
    if (given >= input.length) {
      stdin.emit("end");
      return;
    }
    const chunk = input.subarray(given, given + CHUNK);
    given += chunk.length;
    stdin.emit("data", chunk);
  });
Object.defineProperty(process, "stdin", { value: stdin });

const { waitLine, takeLine, taken } = await import("./target/emela/js/emela_core/std/process.mjs");

let lines = 0;
for (;;) {
  await waitLine();
  if (takeLine() !== 0) break;
  if (`${taken()}\n` !== LINE) throw new Error(`line ${lines} is ${taken()}`);
  lines += 1;
}
const short = longest <= 4 * (CHUNK + LINE.length);
console.log(`${lines} lines, ${short ? "short arrays" : `an array of ${longest} bytes`}`);
