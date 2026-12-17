// Draws the page once after a build and writes it into `dist/index.html`, so that the built app
// is served with its HTML (SSR at build time). Run after `vite build` and `vite build --ssr`
// (`npm run build`).
import { readFileSync, writeFileSync } from "node:fs";
import { fill } from "../../vite-plugin-calyx/index.mjs";

const app = await import("./dist-ssr/main.js");
const page = "dist/index.html";
writeFileSync(page, fill(readFileSync(page, "utf8"), await app.render()));
console.log(`prerendered ${page}`);
