// Prints the results of one run of the runner (a copy of `webdriver-ts/results`) as Markdown
// tables: the median of the total time (and of the script time) of each CPU benchmark, and the
// median of each memory benchmark, by framework. A cell also shows the ratio to vanillajs.
//
//   node tools/table.mjs results/raw/<label>
import fs from "node:fs";
import path from "node:path";

const dir = process.argv[2];
const order = ["vanillajs", "solid", "svelte", "vue", "react-hooks", "calyx-base", "calyx", "calyx-loop"];
const results = fs
  .readdirSync(dir)
  .filter((f) => f.endsWith(".json"))
  .map((f) => JSON.parse(fs.readFileSync(path.join(dir, f), "utf8")));

const name = (r) => r.framework.replace(/-v[^-]*-keyed$/, "").replace(/-keyed$/, "");
const frameworks = [...new Set(results.map(name))].sort(
  (a, b) => (order.indexOf(a) + 99) % 99 - ((order.indexOf(b) + 99) % 99),
);
const benchmarks = [...new Set(results.map((r) => r.benchmark))].sort();
const find = (b, f) => results.find((r) => r.benchmark === b && name(r) === f);

function table(title, type, key, unit) {
  const rows = benchmarks.filter((b) => results.some((r) => r.benchmark === b && r.type === type));
  if (rows.length === 0) return;
  console.log(`\n${title}\n`);
  console.log(`| | ${frameworks.join(" | ")} |`);
  console.log(`|---|${frameworks.map(() => "---:").join("|")}|`);
  for (const b of rows) {
    const base = find(b, "vanillajs")?.values[key]?.median;
    const cells = frameworks.map((f) => {
      const v = find(b, f)?.values[key];
      if (!v) return "-";
      const ratio = base ? ` (${(v.median / base).toFixed(1)})` : "";
      return `${v.median.toFixed(1)}${ratio}`;
    });
    console.log(`| ${b} | ${cells.join(" | ")} |`);
  }
  console.log(`\n${unit}．括弧は vanillajs との比．`);
}

table("CPU：合計の中央値（ms）", "cpu", "total", "ms");
table("CPU：script の中央値（ms）", "cpu", "script", "ms");
table("メモリ：中央値（MB）", "memory", "DEFAULT", "MB");
