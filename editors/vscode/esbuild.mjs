// Bundles the extension and its dependencies into out/extension.js, so the package does not
// carry node_modules. Type checking is left to `tsc --noEmit` (`npm run check`).

import { readdirSync, readFileSync, writeFileSync } from "node:fs";

import * as esbuild from "esbuild";

const production = process.argv.includes("--production");
const watch = process.argv.includes("--watch");

// The licenses that the packages in the bundle may be under. They ask for no more than the notice
// that the plugin below writes; check that before adding one.
const accepted = ["ISC", "MIT"];

// Writes the licenses of the packages in the bundle, whose copyright notices have to be in every
// copy of it, to out/THIRD-PARTY-LICENSES.txt.
const licenses = {
  name: "licenses",
  setup(build) {
    build.onEnd(({ metafile }) => {
      if (!metafile) return;
      const packages = new Set();
      for (const [path, { bytesInOutput }] of Object.entries(metafile.outputs["out/extension.js"].inputs)) {
        const directory = path.match(/^.*node_modules\/(@[^/]+\/)?[^/]+/)?.[0];
        if (directory && bytesInOutput > 0) packages.add(directory);
      }
      const parts = ["The extension contains the following packages."];
      const errors = [];
      for (const directory of [...packages].sort()) {
        const { name, version, license } = JSON.parse(readFileSync(`${directory}/package.json`, "utf8"));
        const files = readdirSync(directory, { withFileTypes: true })
          .filter((file) => file.isFile())
          .map((file) => file.name)
          .filter((file) => /^(licen[cs]e|copying|copyright|notice|third-?party-?notices)/i.test(file))
          .sort();
        if (!accepted.includes(license)) {
          errors.push({ text: `${name} ${version} is under ${license}, which is not accepted` });
        }
        if (!files.some((file) => /^(licen[cs]e|copying)/i.test(file))) {
          errors.push({ text: `${name} ${version} has no license file` });
        }
        parts.push(`${"=".repeat(80)}\n${name} ${version} (${license})\n${"=".repeat(80)}`);
        for (const file of files) parts.push(readFileSync(`${directory}/${file}`, "utf8").replace(/\r\n/g, "\n").trim());
      }
      if (errors.length === 0) writeFileSync("out/THIRD-PARTY-LICENSES.txt", `${parts.join("\n\n")}\n`);
      return { errors };
    });
  },
};

const context = await esbuild.context({
  entryPoints: ["src/extension.ts"],
  bundle: true,
  outfile: "out/extension.js",
  format: "cjs",
  platform: "node",
  target: "node18",
  // Provided by VSCode at run time.
  external: ["vscode"],
  minify: production,
  sourcemap: !production,
  logLevel: "warning",
  metafile: true,
  plugins: [licenses],
});

if (watch) {
  await context.watch();
} else {
  await context.rebuild();
  await context.dispose();
}
