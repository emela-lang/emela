// Takes a CPU profile of one operation of the benchmark and prints where the time went: the
// functions with the most self time, and the time of the whole operation (click until the page
// settles). `node tools/profile.mjs <op> [framework]`, op: run, replace, update, select, swap,
// remove, runlots, add, clear.
import { createRequire } from "node:module";
import fs from "node:fs";
const require = createRequire(new URL("../jfb/webdriver-ts/package.json", import.meta.url));
const puppeteer = require("puppeteer-core");

const op = process.argv[2] ?? "select";
const framework = process.argv[3] ?? "calyx";
const top = Number(process.env.TOP ?? 25);
const chrome =
  process.env.CHROME ??
  `${process.env.HOME}/.cache/puppeteer/chrome/mac_arm-152.0.7977.42/chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing`;
const browser = await puppeteer.launch({ executablePath: chrome, headless: true });
const page = await browser.newPage();
page.on("pageerror", (e) => console.log("pageerror:", e.message));
await page.goto(`http://localhost:8080/frameworks/keyed/${framework}/index.html`);
await page.waitForSelector("#run");

// Clicks `sel` and resolves when the page has not changed for `quiet` ms, with the time from the
// click to the last change.
const click = (sel, quiet = 500) =>
  page.evaluate(
    (sel, quiet) =>
      new Promise((resolve) => {
        const start = performance.now();
        let last = start;
        const seen = new MutationObserver(() => (last = performance.now()));
        seen.observe(document.body, { subtree: true, childList: true, attributes: true, characterData: true });
        document.querySelector(sel).click();
        const look = () => {
          if (performance.now() - last > quiet) {
            seen.disconnect();
            resolve(last - start);
          } else setTimeout(look, 20);
        };
        look();
      }),
    sel,
    quiet,
  );

const ops = {
  run: { prep: [], sel: "#run" },
  replace: { prep: ["#run"], sel: "#run" },
  update: { prep: ["#run"], sel: "#update" },
  select: { prep: ["#run"], sel: "tbody > tr:nth-of-type(2) > td:nth-of-type(2) > a" },
  swap: { prep: ["#run"], sel: "#swaprows" },
  remove: { prep: ["#run"], sel: "tbody > tr:nth-of-type(4) > td:nth-of-type(3) > a > span" },
  runlots: { prep: [], sel: "#runlots" },
  add: { prep: ["#run"], sel: "#add" },
  clear: { prep: ["#run"], sel: "#clear" },
};
const { prep, sel } = ops[op];
for (const p of prep) await click(p);

const cdp = await page.createCDPSession();
await cdp.send("Profiler.enable");
// THROTTLE=n slows the CPU down n times, as the runner does for some operations.
if (process.env.THROTTLE) await cdp.send("Emulation.setCPUThrottlingRate", { rate: Number(process.env.THROTTLE) });
await cdp.send("Profiler.setSamplingInterval", { interval: 100 });
await cdp.send("Profiler.start");
// REPEAT=n does the operation n times (select alternates between two rows) and prints the
// times per operation.
const repeat = Number(process.env.REPEAT ?? 1);
let ms = 0;
for (let i = 0; i < repeat; i++) {
  const s = op === "select" && i % 2 === 1 ? sel.replace("nth-of-type(2)", "nth-of-type(3)") : sel;
  ms += await click(s, repeat > 1 ? 100 : 500);
}
ms /= repeat;
const { profile } = await cdp.send("Profiler.stop");
await browser.close();
if (process.env.SAVE) fs.writeFileSync(process.env.SAVE, JSON.stringify(profile));

// Self time by function (name, file and line), from the samples.
const byId = new Map(profile.nodes.map((n) => [n.id, n]));
const self = new Map();
const dt = profile.timeDeltas;
for (let i = 0; i < profile.samples.length; i++) {
  const n = byId.get(profile.samples[i]);
  const f = n.callFrame;
  const file = f.url.split("/").pop();
  const key = `${f.functionName || "(anonymous)"} ${file}:${f.lineNumber + 1}`;
  self.set(key, (self.get(key) ?? 0) + (dt[i + 1] ?? 0) / 1000 / repeat);
}
const total = [...self.values()].reduce((a, b) => a + b, 0);
const idle = self.get("(idle) :0") ?? 0;
console.log(`${framework} ${op}: ${ms.toFixed(1)}ms until the page settled; ${(total - idle).toFixed(1)}ms busy in the profile (per operation, ${repeat} times)`);
for (const [k, v] of [...self.entries()].filter(([k]) => !k.startsWith("(idle)")).sort((a, b) => b[1] - a[1]).slice(0, top)) {
  console.log(`${v.toFixed(1).padStart(8)}ms  ${k}`);
}

// With INCL=1, also the time of each function with what it called (each function counted once
// per sample, however deep it recurses).
if (process.env.INCL) {
  const parent = new Map();
  for (const n of profile.nodes) for (const c of n.children ?? []) parent.set(c, n.id);
  const incl = new Map();
  for (let i = 0; i < profile.samples.length; i++) {
    const seen = new Set();
    for (let id = profile.samples[i]; id !== undefined; id = parent.get(id)) {
      const f = byId.get(id).callFrame;
      const key = `${f.functionName || "(anonymous)"} ${f.url.split("/").pop()}:${f.lineNumber + 1}`;
      if (seen.has(key)) continue;
      seen.add(key);
      incl.set(key, (incl.get(key) ?? 0) + (dt[i + 1] ?? 0) / 1000 / repeat);
    }
  }
  console.log("-- with callees");
  for (const [k, v] of [...incl.entries()].filter(([k]) => !k.startsWith("(")).sort((a, b) => b[1] - a[1]).slice(0, top)) {
    console.log(`${v.toFixed(1).padStart(8)}ms  ${k}`);
  }
}
