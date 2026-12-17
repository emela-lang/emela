import { defineConfig } from "vite";
import calyx from "../../vite-plugin-calyx/index.mjs";

export default defineConfig({
  plugins: [calyx({ entry: "app/main.emelx" })],
});
