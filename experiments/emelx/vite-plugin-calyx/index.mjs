// A Vite plugin for Calyx apps written in Emela (experimental, Project Calyx).
//
// Emela writes the whole program to one `main.mjs` (`[target.js.module]`). The plugin runs
// `emela build <entry>` when the server starts and again whenever a `.emel` or `.emelx` file
// changes, and hands the output to Vite:
//
// - `calyx:app` is the built `main.mjs`. Its exports are the app's `@export(js, ...)` fns.
// - `virtual:calyx/client` starts the app in the page and, in development, replaces it with the
//   new build when a source changes (HMR).
// - An `@external` file outside the source root (a file reached through a symbolic link, such as
//   the `dom.mjs` of Calyx) is imported by Emela with a `file:` URL; the plugin resolves it to its
//   path so that Vite serves and bundles it like any other module.
//
// Where `emela` is: the option `emela`, else the environment variable `EMELA`, else `emela` on
// the `PATH`.

import { spawn } from "node:child_process";
import { existsSync, readdirSync, lstatSync, realpathSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const APP = "calyx:app";
const CLIENT = "virtual:calyx/client";
const RESOLVED_CLIENT = "\0" + CLIENT;

/**
 * @param {object} options
 * @param {string} options.entry The Emela entry (`main.emelx`), relative to the Vite root.
 * @param {string} [options.emela] The `emela` command.
 */
export default function calyx(options) {
  const emela = options.emela ?? process.env.EMELA ?? "emela";
  let root = process.cwd();
  let entry = "";
  let outDir = "";
  // The directory whose `.emel` and `.emelx` files make the program.
  let sourceDir = "";
  let command = "serve";
  let server = null;

  // One build at a time; a change during a build asks for one more after it.
  let running = null;
  let again = false;
  let lastError = null;

  async function build() {
    if (running) {
      again = true;
      return running;
    }
    running = (async () => {
      do {
        again = false;
        lastError = await runEmela(emela, ["build", entry], path.dirname(entry));
      } while (again);
    })();
    try {
      await running;
    } finally {
      running = null;
    }
    if (lastError) {
      if (command === "build") throw new Error(lastError);
      server?.config.logger.error(lastError, { timestamp: true });
      server?.ws.send({
        type: "error",
        err: { message: lastError, stack: "", plugin: "calyx", id: entry },
      });
    }
    return lastError;
  }

  const isSource = (file) =>
    (file.endsWith(".emel") || file.endsWith(".emelx")) && !file.startsWith(outDir);

  return {
    name: "calyx",

    config(config) {
      root = path.resolve(config.root ?? process.cwd());
      entry = path.resolve(root, options.entry);
      const project = findProject(path.dirname(entry));
      sourceDir = project ? path.join(project, "src") : path.dirname(entry);
      outDir = path.join(project ?? path.dirname(entry), "target", "emela", "js");
      return {
        server: {
          // The plugin builds again from the sources; the files Emela writes are not watched.
          watch: { ignored: ["**/target/emela/**"] },
        },
      };
    },

    configResolved(config) {
      command = config.command;
      // Files reached through symbolic links in the source directory live outside the root.
      // Added to the resolved list so that Vite's default (the workspace root) stays.
      config.server.fs.allow.push(...linkedDirs(sourceDir));
    },

    configureServer(s) {
      server = s;
      // Watch the files behind symbolic links too, by their own paths (only those files: the
      // rest of the directory they are in is not part of the app).
      for (const file of linkedFiles(sourceDir)) s.watcher.add(file);
    },

    async buildStart() {
      await build();
    },

    resolveId(id) {
      if (id === APP) return path.join(outDir, "main.mjs");
      if (id === CLIENT) return RESOLVED_CLIENT;
      if (id.startsWith("file:")) return fileURLToPath(id);
      return null;
    },

    load(id) {
      if (id === RESOLVED_CLIENT) return CLIENT_CODE;
      return null;
    },

    // A source changed: build again, and let the modules Emela wrote go through Vite's HMR.
    async hotUpdate({ file, modules }) {
      if (!isSource(file) && !isLinkedSource(file, sourceDir)) return modules;
      // A change behind a symbolic link is reported twice, through the link and through the
      // file it points to (watched in `configureServer`); only the second counts.
      if (isLink(file)) return [];
      if (this.environment.name === "client") await build();
      else await running;
      if (lastError) return [];
      const graph = this.environment.moduleGraph;
      const built = [];
      for (const [id, mod] of graph.idToModuleMap) {
        if (mod.file && mod.file.startsWith(outDir + path.sep)) {
          graph.invalidateModule(mod);
          if (id === path.join(outDir, "main.mjs")) built.push(mod);
        }
      }
      return built;
    },
  };
}

// Starts the app, and in development replaces it with each new build. The old app is unmounted
// (its components interrupted, their state dropped) before the new one starts on the same root.
const CLIENT_CODE = `
import * as app from ${JSON.stringify(APP)};

let current = app;
let running = current.start();

if (import.meta.hot) {
  import.meta.hot.accept(${JSON.stringify(APP)}, async (next) => {
    if (!next) return;
    current.unmount();
    await running.catch(() => {});
    current = next;
    running = current.start();
  });
}
`;

// The project the entry is in: the first directory upwards with a `Pome.toml` (`[module.name]`).
function findProject(dir) {
  for (let d = dir; ; d = path.dirname(d)) {
    if (existsSync(path.join(d, "Pome.toml"))) return d;
    if (path.dirname(d) === d) return null;
  }
}

// The files that the symbolic links directly in `dir` point to.
function linkedFiles(dir) {
  const files = [];
  for (const name of safeReaddir(dir)) {
    const p = path.join(dir, name);
    if (lstatSync(p).isSymbolicLink()) files.push(realpathSync(p));
  }
  return files;
}

// The directories that the symbolic links directly in `dir` point into.
function linkedDirs(dir) {
  return [...new Set(linkedFiles(dir).map((f) => path.dirname(f)))];
}

// Whether `file` is the target of a symbolic link to an Emela source in `dir`.
function isLinkedSource(file, dir) {
  for (const name of safeReaddir(dir)) {
    if (!name.endsWith(".emel") && !name.endsWith(".emelx")) continue;
    const p = path.join(dir, name);
    if (lstatSync(p).isSymbolicLink() && realpathSync(p) === file) return true;
  }
  return false;
}

function isLink(file) {
  try {
    return lstatSync(file).isSymbolicLink();
  } catch {
    return false;
  }
}

function safeReaddir(dir) {
  try {
    return readdirSync(dir);
  } catch {
    return [];
  }
}

// Runs `emela` and resolves to `null`, or to the error output when it fails.
function runEmela(emela, args, cwd) {
  return new Promise((resolve) => {
    const child = spawn(emela, args, { cwd, stdio: ["ignore", "pipe", "pipe"] });
    let output = "";
    child.stdout.on("data", (d) => (output += d));
    child.stderr.on("data", (d) => (output += d));
    child.on("error", (e) => resolve(`calyx: could not run \`${emela}\`: ${e.message}`));
    child.on("close", (code) =>
      resolve(code === 0 ? null : `calyx: \`${emela} ${args.join(" ")}\` failed\n${output}`),
    );
  });
}
