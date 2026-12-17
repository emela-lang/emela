// Clicks through the operations of the benchmark on one framework and checks the rows, so that a
// version can be tried before the runner measures it. `node tools/smoke.mjs calyx` with the
// server of js-framework-benchmark running (`cd jfb/server && npm start`).
import { createRequire } from "node:module";
const require = createRequire(new URL("../jfb/webdriver-ts/package.json", import.meta.url));
const puppeteer = require("puppeteer-core");

const framework = process.argv[2] ?? "calyx";
const chrome =
  process.env.CHROME ??
  `${process.env.HOME}/.cache/puppeteer/chrome/mac_arm-152.0.7977.42/chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing`;
const browser = await puppeteer.launch({ executablePath: chrome, headless: true });
const page = await browser.newPage();
page.on("console", (m) => console.log("console:", m.text()));
page.on("pageerror", (e) => console.log("pageerror:", e.message));
await page.goto(`http://localhost:8080/frameworks/keyed/${framework}/index.html`);
await page.waitForSelector("#run");

const rows = () => page.$$eval("tbody > tr", (trs) => trs.length);
const cell = (n, c) =>
  page.$eval(`tbody > tr:nth-of-type(${n}) > td:nth-of-type(${c})`, (td) => td.textContent.trim());
// Waits until the page stops changing for 1s (Calyx draws in tasks after the click returns).
const settle = () =>
  page.evaluate(
    () =>
      new Promise((resolve) => {
        let last = -1;
        let since = performance.now();
        const look = () => {
          const now = document.querySelectorAll("tbody > tr").length + document.body.innerHTML.length;
          if (now !== last) {
            last = now;
            since = performance.now();
          }
          if (performance.now() - since > 1000) resolve();
          else setTimeout(look, 20);
        };
        look();
      }),
  );
async function click(sel) {
  await page.click(sel);
  await settle();
}
let failed = 0;
function check(what, ok) {
  if (!ok) failed++;
  console.log(`${ok ? "ok  " : "FAIL"} ${what}`);
}

await click("#run");
check("run: 1000 rows", (await rows()) === 1000);
const first = await cell(1, 1);
await click("#run");
check("run again: other ids", (await rows()) === 1000 && (await cell(1, 1)) !== first);
await click("#update");
check(
  "update: rows 1 and 11 end with !!!, row 2 does not",
  (await cell(1, 2)).endsWith(" !!!") &&
    (await cell(11, 2)).endsWith(" !!!") &&
    !(await cell(2, 2)).endsWith("!!!"),
);
const r2 = await cell(2, 1);
const r999 = await cell(999, 1);
const node2 = await page.$("tbody > tr:nth-of-type(2)");
await click("#swaprows");
check("swap: rows 2 and 999", (await cell(2, 1)) === r999 && (await cell(999, 1)) === r2);
check(
  "swap: the row's node moved with it",
  await page.evaluate((n) => n === document.querySelector("tbody > tr:nth-of-type(999)"), node2),
);
await click("tbody > tr:nth-of-type(3) > td:nth-of-type(2) > a");
check("select: row 3 is danger", await page.$eval("tbody > tr:nth-of-type(3)", (tr) => tr.className === "danger"));
check("select: only one", (await page.$$("tbody > tr.danger")).length === 1);
const r5 = await cell(5, 1);
await click("tbody > tr:nth-of-type(4) > td:nth-of-type(3) > a > span");
check("remove: 999 rows and row 4 is the old row 5", (await rows()) === 999 && (await cell(4, 1)) === r5);
await click("#add");
check("append: 1999 rows", (await rows()) === 1999);
await click("#clear");
check("clear: no rows", (await rows()) === 0);
await click("#runlots");
check("runlots: 10000 rows", (await rows()) === 10000);
await click("#clear");
check("clear: no rows", (await rows()) === 0);
await browser.close();
process.exit(failed === 0 ? 0 : 1);
