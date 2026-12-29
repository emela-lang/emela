# Appendix B. Commands `[cmd]`

This appendix defines the externally visible behavior of the `emela` command. `emela test` is in 13.4 and `[cmd.test]`, `emela pome` is in `[cmd.pome]`, `emela doctor` is in `[cmd.doctor]`, `emela lint` is in `[cmd.lint]`, and `emela compiler` is in `[cmd.compiler]`.

## emela check, build, run `[cmd.build]`

- Takes one path, which defaults to `.`. When a directory is given, the target is the whole project of the ancestor `Pome.toml` (4.1). The directory given can be the project directory or a directory inside the source root or the test root. A directory outside them (`scripts/`) is a compile error (E2006, the same as fmt). Even when a directory inside the source root or the test root is given, the whole project is checked, because type checking spans modules. `emela test` does the same.
- The command writes `main.mjs`, translated from the entry, and the runtime to the output directory. The fns with `@export(js, ...)` and the exports made by `@entry` are exported from `main.mjs` (`[target.js.module]`). `emela run` also writes to the default output directory (4.1) before running, and overwrites the previous output without deleting it. `--out-dir` changes the output directory.
- Arguments to the program are written after `--`. Diagnostics are reported before the program is launched.
- The JS host is the command in the environment variable `EMELA_JS_HOST` if it is set and not empty, otherwise the command in `EMELA_NODE` if it is set and not empty, otherwise `node` on PATH. It MUST accept the options `--input-type=module -e` as node does; Node and Bun do.
- `EMELA_NODE` is deprecated. When it is read, W9101 is reported, also when `EMELA_JS_HOST` is set and takes precedence. It is read until the minor version after the one that deprecates it.
- For `js`, before starting the program, the command reads the version of the JS host by starting it with `--input-type=module -e` and a module that writes `bun <process.versions.bun>` when `process.versions.bun` is defined, and `node <process.versions.node>` otherwise. A host that wrote `bun` is Bun, and is compared with the minimum version of Bun that `[target]` requires; a host that wrote `node` is compared with the minimum version of Node. When the version is older than the minimum, it is E9101 and the program is not started: the message is ``` `<executable>` is <Host> <version>, but target `js` needs <Host> <minimum> or later ```, with the note `install Node.js 22 or later or Bun 1.4.3 or later, or set EMELA_JS_HOST to a newer JS host`. `<executable>` is the command of the JS host, `<Host>` is `Node` or `Bun`, `<version>` is the version written by the host, and `<minimum>` is the minimum that `[target]` gives for that host. If the version cannot be read, including when the host cannot be started, the program is started. The same check is made by `emela test` (`[cmd.test]`).
- For `native`, the command writes the executable `main` and the header `emela.h` to the output directory, with other implementation-defined files (`[target.native.output]`). The C compiler is chosen as in `[target.native.cc]` (E9101, E9103).
- `build` and `run` take the flag `--profile`, which makes a profiling build, and for `run` runs the program under a sampling profiler (`[cmd.profile]`). `check` does not take it.
- The exit code is as follows.
  - 1 if the diagnostics include an error. 0 if there are only warnings.
  - When `run` reaches the program, the exit code of the program: 0, or the value of the `ExitCode` that `main` returned (`[dyn.error]`), when main ends with a value; 1 for an error (14.3); 101 for a defect (7.5); 141 for a write to a closed standard output (`[api.std.process]`).
  - 128 + the signal number when stopped by a signal. On Windows, where a process is not stopped by a signal, the exit code that Windows reports for the program.

Experimental features:

- `check`, `build` and `run` take a flag `--experimental-<name>` for each experimental feature `name` (`[intro.experimental]`). It enables that feature for that run, for the Pome being built (in single-file mode, for the files read), in addition to the `[experimental]` of its `Pome.toml`. It does not apply to dependencies, and it cannot disable a feature enabled in `Pome.toml`. A flag that starts with `--experimental-` and does not name a known experimental feature, or names a stable or removed one, is not an error: it is the warning W2304. `--help` lists the flags of the experimental features the compiler knows.
- The language server applies only `Pome.toml` (`[lsp.project]`), so a feature enabled only by a flag does not show in the diagnostics of an editor.

Build target and output directory:

- `build`, `run`, and `test` select the build target with `--target <js|native|wasm>`. When omitted, it is `[build].target` in `Pome.toml`, and if that is also absent, `js` (`[module.pome]`). `check` takes no build target.
- The default output directory of `build` and `run` is `target/emela/<target>` (`target/emela/js`, `target/emela/native`, `target/emela/wasm`) in the project (in single-file mode, in the directory that contains the file). The default output directory of `test` is as in `[cmd.test.out-dir]`. `--out-dir` changes the output directory of `build` and `run` for every target.
- Giving `build` or `run` a file inside the test root is a compile error (E2006, ``... is under the test root, which only check and test read``). `build` and `run` do not read the test root.

Entry and main:

- When a directory is given and neither `src/main.emel` nor `src/lib.emel` exists, `check` passes, and `build` and `run` report a compile error (E2007).
- When a directory is given and `src/main.emel` does not exist but `src/lib.emel` does, the project is a library-only project, and `lib.emel` is the entry for checking and testing. `build` only checks and outputs nothing. `run` is a compile error (E2009), whether or not `lib.emel` has a fn `main`. If `src/main.emel` exists, it is the entry. When a file is given, that file is the entry, including `lib.emel`.
- If the entry module has no fn named `main` and the program is not an HTTP service (`[lib.http-service]`), `run` reports a compile error (E2009, located at the entry file), and neither outputs anything nor launches the program. Something named `main` that is not a fn (a const and so on) does not count. This error is reported only when there are no other errors (syntax, names, types). `build` outputs even without main (8.3).

JS output:

- The command writes the entry `main.mjs` and, next to it, the runtime `emela_runtime.mjs` to the output directory. When host files of the bundled core are used, they are written under `emela_core/` in the output directory, in the same layout as the core sources.
- Files that `@external` points to are copied to the output directory and imported from `main.mjs` by relative path. Files of the project are placed under `emela_project/`, and files of dependencies under `emela_pomes/<source path>@<version>/` (for a dependency with `[replace]`, `emela_pomes/<source path>@replace/`), in the same layout as from the source root.
- What is copied is everything under the source root of the Pome that contains the pointed-to file, except `.emel` files and entries starting with `.`. This lets a host file import neighboring files by relative path. In single-file mode, only the pointed-to file is copied.
- The previous output is overwritten without being deleted (the same holds for `emela_core/` and the rest).

Starting the program:

- Before starting the program, `run` writes one line ``running `<command>` `` to standard error, for every build target. The line comes after the diagnostics and before any output of the program. It is not written when the program is not started (an error in the diagnostics, the JS host too old (E9101), or wasmtime too old (E9101)). When the command is written but cannot be started (the JS host or the executable not found), the diagnostic about it follows the line.
- `<command>` is the program that is started followed by its arguments, separated by single spaces: the JS host with its options for `js`, the executable `main` for `native`, and wasmtime with its options for `wasm` (`[target.wasm.output]`), each followed by the arguments after `--`.
- Each word is written as is when it is not empty and consists only of ASCII letters, digits and the characters `-_./=:@%+,`. Otherwise it is enclosed in single quotes, and each `'` inside it is written as `'\''`. Pasting the line into a POSIX shell starts the same command.
- The rule above is the same on every platform. Paths that the command builds (the entry module, `main.wasm`, the executable) are written with `/` as the separator.
- For `js`, the command is the JS host followed by the path of `main.mjs`, or of `serve.mjs` for an HTTP service (``running `node target/emela/js/main.mjs` ``).

Running the program (JS):

- For an HTTP service, `run` runs `serve.mjs` (`[target.js.module]`) with the JS host with the arguments after `--`, instead of what follows.
- `run` starts the JS host with `main.mjs` followed by the arguments after `--`, and `main.mjs` launches `main` (`[target.js.module]`). The return value of `main` is discarded, except that when the return type of `main` is `ExitCode` the program exits with its exit code. The rest of this part applies equally when the JS host is started with `main.mjs` without `emela`.
- A `main` that can suspend is awaited on the event loop until it finishes.
- The standard error output and exit code when execution stops are as follows. The exit code is determined after writing to standard error finishes (writes to a pipe are not cut off midway).

| How it stops | Standard error | Exit code |
|---|---|---|
| `main` ended with a value of `ExitCode` (`[dyn.error]`) | nothing | the exit code of the value |
| An error that reached `main` (14.3) | `error: <display of the error value>` | 1 |
| defect (7.5) | `defect: <message>` | 101 |
| A write to a closed standard output (`[api.std.process]`) | nothing | 141 |
| An exception that is not a defect | the JS host's stack display | 1 |

- The display of the error value is the same as inspect (10.6) if the error type satisfies Show (for `error DbError(message: String) derive Show`, `error: DbError(message: "down")`), and only the name otherwise (`error: Retry`).
- A defect thrown inside a host callback also ends with `defect: <message>` and 101, like a defect of `main`. When stopping on a defect, remaining host work such as timers is not run. An exception that is not a defect thrown inside a host callback prints the stack and ends with 1.

Diagnostics and help:

- `flash`, `--board`, `--embedded-config` and the target `c-embedded` are not accepted by the command-line parser. They produce a usage error without writing build output.
- The form and destination of diagnostics are in Appendix A (`[diag]`).
- The text of `--help` is written in English.

## Profiling `[cmd.profile]`

`emela build --profile`, `emela run --profile` and `emela test --profile` (`[cmd.test.target]`) make a profiling build of the program. `run` and `test` then run it under a sampling profiler of the operating system and report where its time goes, by Emela function.

```
emela build --profile [path]
emela run --profile [path] [-- args...]
emela test --profile [path] [filter]
```

Targets:

- `--profile` is supported only with `--target native`. With another build target it is an error in the command-line arguments, reported in the same way as an unknown value of `--target`, and nothing is built.
- It works on the platforms that the native target supports (`[target]`). The profiler is `sample` on macOS and `perf` on Linux.

The profiling build:

- The program is built as without `--profile`, at the same optimisation level, with these additions:
  - The C compiler is also given the options that produce debug information and keep frame pointers (`[target.native.cc]`).
  - The symbol of each function of the executable that comes from an Emela function starts with the path of that function in the program (`Main.fib`). What follows the path (how copies made by monomorphisation are told apart, for example) is unspecified. A profiler, a debugger or a backtrace started by the user shows these names without help from the command.
- The program behaves as without `--profile`: its output and its exit code are the same (`[cmd.build]`, `[cmd.test.exit]`).
- The output directory is the same as without `--profile`. A later build without `--profile` replaces the executable.
- `build --profile` stops after building. `run --profile` and `test --profile` go on as follows.

Running:

- The command starts the program under the profiler, which samples the call stack at a fixed interval. The interval is implementation-defined. The profile MAY miss the first moments of the program, before the profiler is attached to it.
- When the program ends, the command writes the profile to the output directory and prints a summary to standard error. It does so however the program ends (with a value, an error or a defect), and the exit code is the exit code of the program.
- When the profiler cannot be started, it is E9101. When it starts but fails, or the operating system does not allow it to sample the program, it is E9104. In both cases the exit code is 1.
- A frame of the profile is an Emela function, named by its path in the program (`Main.fib`) and located at its definition. The profile does not need to resolve lines inside a function.
- A function that the compiler inlined into another appears either as a frame of its own, marked as inlined, or counted in the function it was inlined into. Which inlining is shown as its own frame is implementation-defined.
- Frames of the runtime and of the C library are counted, and each is named as one group (`<runtime>`, `<libc>`), not by its symbol.
- The summary lists the functions with the most samples in which they are the innermost Emela frame (self time), with the number of samples, their share of all samples, the location of the function, and whether it was inlined. It also shows the total number of samples, and says so in one line when there are too few for the shares to mean much; the threshold is implementation-defined.
- With `test --profile`, the whole test process is profiled as one run (`[target.native.run]`), and the summary also lists the elapsed time of each test, longest first. The output of the reporter (`[cmd.test.reporter]`) on standard output does not change.
- The command MAY write other files next to the profile, to view it (a page for a browser, for example).
- The names and formats of the profile and of these files, and the layout of the summary, are unspecified, and any version MAY change them. `--profile` is not an experimental feature (`[intro.experimental]`) and is not read from `Pome.toml`: it does not change the meaning of the program.

## emela doctor `[cmd.doctor]`

- Reports, for each build target, whether the external programs it uses can be found and started and whether their versions are new enough, and reports the routes used to fetch Pomes. It installs nothing, changes no environment variables, and does not go to the network.
- Takes one path, which defaults to `.`. When the path is in a project (4.1), the build target of the project (`[cmd.build]`) is required. Outside a project, no target is required. `--target <js|native|wasm>` makes that target required instead.
- Each program is resolved by the same rule as the command that uses it, and is checked as follows.

  | Target | Program | Rule | Passes when |
  |---|---|---|---|
  | `js` | the JS host | `[cmd.build]` | it starts and the version read as in `[cmd.build]` is one that `[target]` supports for that host |
  | `native` | the C compiler | `[target.native.cc]` | it starts, and it compiles and links a program against the C library; the first line of its `--version` is reported as its version |
  | `wasm` | wasmtime | `[target.wasm.run]` | it starts and its major version is 49 or later |
- For `native`, after the C compiler starts, the command compiles and links a small C program in a temporary directory, which it removes afterwards. The program includes the headers that the runtime uses, and the command line has the same flags as a build, including those of `EMELA_CC_ARGS` at the same position. The executable is not started. When the program cannot be compiled or linked, the status is `failed`, the message contains the first line of the standard error of the C compiler that reports an error, and the help is ``install the C headers and the C library of the system, or set EMELA_CC to another compiler``.
- When `EMELA_CC_ARGS` is set, the line of the C compiler is followed by a line with its value.
- For `js`, the report names the host and its version as the host wrote them (`node 24.11.0`, `bun 1.4.4`).
- A program passes or fails with one of these reasons: it was not found, it could not be started, its version is older than required, or its version could not be read. A program whose version could not be read passes, as in `[target.wasm.run]`.
- The Pome section reports the values in effect of `EMELA_POMEPROXY` and `EMELA_POMESUMDB`, the number of prefixes in `EMELA_POMEPRIVATE` (`[module.pome]`), and whether git starts. The prefixes themselves are not written, so that the output can be pasted into a public report. git is required when `EMELA_POMEPRIVATE` is set or when `direct` is the only entry of `EMELA_POMEPROXY`. The userinfo part of a URL (`user:token@`) is written as `***@`. Nothing is fetched and no proxy is contacted.
- Output without `--format`, written to standard output:
  - The first line is the same as `emela --version`. When `EMELA_LIB_DIR` is set (`[cmd.lib-dir]`), it is followed by a line `EMELA_LIB_DIR=<value>`. Then a blank line.
  - For each target in the order `js`, `native`, `wasm`, a line with the target's name, followed by ` (required)` when required. Under it, one line per program, indented by two spaces: `ok`, `missing`, `too-old` or `failed`, then the program's name and version and the executable resolved in parentheses, or a sentence that names the target and the program that it lacks. A program that fails is followed by a line with the help of the diagnostic that the command using it would report (E9101, E9101, E9101), aligned with the sentence.
  - Then a blank line and the Pome section in the same form.
  - Color is used under the same conditions as diagnostics (`[diag]`). When it is, the first of the two spaces before `ok` is written as `✓`, and the first of the two spaces before `missing`, `too-old` and `failed` as `✗`. Without color, the lines are as described above.
- With `--format json`, the command writes one JSON object to standard output instead:

  ```json
  {
    "emela": "0.28.0+4e84642",
    "lib_dir": null,
    "targets": [
      {
        "target": "wasm",
        "required": true,
        "programs": [
          {
            "name": "wasmtime",
            "status": "missing",
            "executable": "wasmtime",
            "version": null,
            "message": "target `wasm` needs wasmtime 49 or later, but `wasmtime` is not on PATH",
            "help": "install Wasmtime 49 or later and add it to PATH, or set EMELA_WASMTIME to the wasmtime executable"
          }
        ]
      }
    ],
    "pome": {
      "proxy": ["https://pomes.emela.dev", "direct"],
      "sumdb": "https://sum.emela.dev",
      "private": 0,
      "git": { "name": "git", "status": "ok", "executable": "/usr/bin/git", "version": "2.51.0", "message": null, "help": null }
    }
  }
  ```

  `lib_dir` is the value of `EMELA_LIB_DIR` when it is set, and `null` otherwise. `status` is one of `ok`, `missing`, `too-old` and `failed`. `executable` is the absolute path when the program was found, and the name that was looked up otherwise. Keys may be added in later versions; existing keys keep their meaning.
- The exit code is 0 when every program of every required target passes and git passes when it is required, and 1 otherwise.

## emela compiler `[cmd.compiler]`

`emela compiler` runs the stages of the compiler for a build tool. It starts no C compiler, JS host or wasmtime.

- `emela compiler check [path]` checks as `emela check` does. `emela compiler emit [path]` also writes the output, and stops there. The path is determined by the same rules as for `emela check` (`[cmd.build]`).
- Both take `--experimental-<name>` as `emela check` does (`[cmd.build]`).
- Both write one JSON object, the answer, to standard output, and nothing to standard error. This includes the errors found before there is a project to check: a path that does not exist, a `Pome.toml` that cannot be read, a dependency that cannot be fetched. An error in the command-line arguments is reported as for the other commands, without an answer.
- The exit code is 0 if `ok` is true, and 1 otherwise.
- The answer has these keys.

  | Key | Value |
  |---|---|
  | `api` | The version of the form of the answer, an integer |
  | `emela` | The version that `emela --version` prints |
  | `ok` | Whether the diagnostics include no error |
  | `diagnostics` | The diagnostics, in the order of `[diag]` |
  | `rendered` | The text that `emela check` (for `emit`, the command whose diagnostics it reports, below) writes to standard error for the diagnostics, including the last line with the counts, without color. Empty when there are no diagnostics |
  | `project` | `base` (the project directory), `entry` (null when there is none), `library_only` and `single_file`; null when no project was determined |
  | `inputs` | `files` and `dirs`, the files and directories that the answer depends on; null when it depends on something else (below) |
  | `output` | What `emit` wrote; null for `check`, when there is an error, and for a library-only project without `--tests` |

- `project` and `inputs` are present when `ok` is false, as far as they were determined.
- Every path in the answer is absolute, except the paths in `output`, which are relative to `output.dir` (below).
- `api` is 1 in the first version of the answer. It goes up when a key is removed or changes its meaning, or when a key whose value is one of listed strings (`severity`, `outcome`) gets a new value, which MAY happen in any release. A key MAY be added without a change of `api`.
- A diagnostic has `severity` (`error` or `warning`), `code` (null when it has none), `message`, `location` (null when it has none), `labels` and `notes`. `labels` are the secondary locations, each with `message` and `location`, in the order of their locations. `notes` is a list of strings, the notes and help of the diagnostic in the order they are printed, each as printed after `= ` (`note: ...`, `help: ...`).
- A location has `path`, `start` and `end`. `start` and `end` have `line` and `column`, counted as in `[diag]`; both are null when the location is a whole file or directory. `start` is the position of the first character of the range, and `end` the position just after its last character, so `start` and `end` are the same for an empty range.

Inputs:

- `inputs.files` lists every file whose contents or existence the answer or the output depends on: the `.emel` files, `Pome.toml` and `Pome.lock`, the files that `@external` points to, and the files copied to the output directory, of the project and of its dependencies (including the targets of `[replace]`). A file that was looked for and does not exist is listed too.
- `inputs.dirs` lists every directory whose entries the answer or the output depends on: the source roots and their subdirectories, and the directories whose files are copied to the output directory. A subdirectory is listed by itself. A directory that was looked for and does not exist (a test root that is not there) is listed too.
- `check` and `emit --tests` also list the files and directories of the test root and of `[dev-dependencies]`; `emit` without `--tests` does not.
- When the errors stop before a project is determined, `inputs` lists what was read or looked for (the path given, `Pome.toml`). A path given that does not exist is listed in both `inputs.files` and `inputs.dirs`.
- Both lists are sorted by path, and have no duplicates.
- The answer and the output are the same as long as all of these are the same: the arguments, the current directory, the compiler, the values of the environment variables `EMELA_LIB_DIR`, `EMELA_POME_CACHE`, `EMELA_POMEPROXY`, `EMELA_POMEPRIVATE` and `EMELA_POMESUMDB`, the home directory when `EMELA_POME_CACHE` is not set (`[module.pome]`), the contents and existence of `inputs.files`, and the existence of `inputs.dirs` and the names of their entries. No other environment variable changes them, except through the home directory.
- `inputs` is null when the answer depends on something other than these, which is when a dependency could not be fetched, a file or directory that exists could not be read, or the output could not be written. A tool runs the command again in that case.
- The files bundled with the compiler are not listed. Those read from the directory of `EMELA_LIB_DIR` (`[cmd.lib-dir]`) are.
- The files that a C source of a host includes are not listed: the C compiler reads them, and `emela compiler` does not.

Output of `emit`:

- `emit` reports the diagnostics that `emela build` (with `--tests`, `emela test`) with the same options reports before it starts another program. They MAY include errors that `check` does not report.
- `emit` writes the files that `emela build` with the same `--target` and `--out-dir` writes before it starts another program. The defaults of both options are those of `build`. For a library-only project it writes nothing, as `build` does.
- `--require-main` reports an entry without `main` as `emela run` does (E2009).
- `--tests` writes the program that `emela test` writes instead, to the output directory of `[cmd.test.out-dir]` by default, on any target. `--filter <text>` selects the tests whose names contain the text (`[test.command]`). The program writes its results as in `[cmd.test.events]`.
- `--filter` without `--tests`, and `--require-main` with `--tests`, are errors in the command-line arguments.
- `output` has these keys. `dir` is absolute. The other paths in it are relative to `dir`, except the C sources that are not copied there (`[target.native.output]`), which are absolute.

  | Key | Value |
  |---|---|
  | `target` | The build target |
  | `dir` | The output directory |
  | `entry` | The file that a host is started with: for `js`, the module that `emela run` passes to the JS host (`serve.mjs` for an HTTP service), or with `--tests` the launcher module that `emela test` passes (`[cmd.test.out-dir]`); for `wasm`, `main.wasm`; null for `native`, whose program is `cc.executable` |
  | `files` | Every file written |
  | `packages` | For `js`, the packages that the JS output imports, without the modules of the host (`node:`); null for the other targets |
  | `http_service` | Whether the program is an HTTP service (`[lib.http-service]`) |
  | `cc` | For `native`, `flags`, `sources`, `libs` and `executable`; null for the other targets |
  | `wasmtime` | For `wasm`, `args`, the arguments that `emela run` (with `--tests`, `emela test`) passes to wasmtime before `main.wasm` (`[target.wasm.run]`), starting with the subcommand; null for the other targets |
  | `tests` | With `--tests`, `names` (the selected tests, in the order they run, named as in `[cmd.test.output]`), `filtered_out` (the number of the others) and `event_prefix` (`[cmd.test.events]`); null without it |

- For `native`, running a C compiler (`[target.native.cc]`) in `dir` with `flags`, `-o`, `executable`, `sources` and `libs`, in this order, makes the executable that `emela build` (with `--tests`, `emela test`) makes with that compiler when `EMELA_CC_ARGS` is not set. `emela compiler` reads neither `EMELA_CC` nor `EMELA_CC_ARGS`.
- A tool that adds flags puts compile flags after `flags` and libraries after `libs`. A flag added by a tool that changes how the emitted C, the runtime and the bundled C sources are compiled or linked MAY make the executable give results that differ from the other targets, or end abnormally: `[target]` does not hold for it. Which flags do so is not listed. The values of `flags` and `libs` are implementation-defined.
- For `wasm`, running wasmtime with `args`, `entry` and the arguments of the program, in this order, runs the program as `emela run` does (with `--tests`, as `emela test` does). For an HTTP service, the arguments written after `--` of `emela run` (`[target.wasm.run]`) go between `args` and `entry`.

## Core and std from a directory `[cmd.lib-dir]`

- When the environment variable `EMELA_LIB_DIR` is set and not empty, its value names a directory, and every command reads the sources of the bundled core and std, together with the host files that their `@external` names (`.mjs`, `.c`), from that directory instead of the copies built into the compiler. A relative path is resolved against the current directory.
- The directory has the layout of the bundled sources: `core/list.emel`, `std/console.emel`, `std/console.mjs`.
- The set of bundled modules does not change. For each module that the compiler bundles, the command reads the file at that module's path; other files in the directory are not read. A module is added to core or std only by a change to the compiler.
- The sources read from the directory are the bundled core and std in every respect: `@intrinsic` is allowed in them (3.5), they can import the modules under `Rootstock`, and `emela --version` prints the same version.
- A file of the directory that is missing is E9001, and one that cannot be read is E9002. The command does not fall back to the copies built into the compiler.
- No command warns that the variable is set; `emela doctor` reports its value (`[cmd.doctor]`).
- The variable is for developing core and std. Its behavior MAY change in any release without deprecation.

## emela fmt `[cmd.fmt]`

- `emela fmt [path...]` formats and rewrites the `.emel` files in the given files and directories. The path defaults to `.`.
- A directory requires `Pome.toml` (E2301). For the project directory, the target is everything under the source root and the test root. For a directory inside either root, the target is everything under it. A directory outside them is a compile error (E2006).
- Entries starting with `.` are skipped. Files whose names are not valid module names are also formatted.
- A file with a syntax error is not rewritten. The command reports diagnostics and continues with the other files.
- `--check` does not rewrite, and prints the files that need formatting to standard output, one per line. `-` formats standard input and writes to standard output.
- The exit code is 1 if the diagnostics include an error or if `--check` finds files that need formatting, and 2 for an argument error.
- On successful formatting, nothing is printed to standard output.
- The paths `--check` prints are the same relative paths as in diagnostics. No diff is printed.
- With `-`, if the input is already formatted, it is written as is. On a syntax error, nothing is written to standard output, the diagnostic is reported to standard error with the path `<stdin>`, and the command ends with 1. `--check -` prints the single line `<stdin>` and ends with 1 if formatting is needed. Mixing `-` with other paths is an argument error (2). A file named `-` is written as `./-`.
- A given file is handled by the same rules as `[module.name]`. If `Pome.toml` exists and the file is outside the source root, it is E2006. If there is no `Pome.toml`, the file is in single-file mode. Even in single-file mode, only the given file is formatted, and imports are not followed.
- Formatting a file whose name is not a valid module name reports no name diagnostic.
- A file given more than once is formatted only once. Files are formatted in the order of their absolute paths.
- Diagnostics for syntax errors are reported with a code. A failed formatter verification (`[fmt.io]`) is reported as an `internal error: …` diagnostic without a code, and the file is not rewritten.
- A file whose formatted result is the same as the original is not written to (its modification time does not change).
- A file that cannot be read is E9002, and a file that cannot be written is E9003.

## emela lint `[cmd.lint]`

`emela lint [path]` checks a project and reports lints (`[diag]`) besides the diagnostics of `emela check`. With `--fix`, it also applies the automatic quick fixes.

- The path, what is checked, and the flags `--experimental-<name>` are as for `emela check` (`[cmd.build]`).
- Lints are reported for the files of the project, those under the test root included, and not for dependencies, core or std. They are reported only when the check has no error.
- Without `--fix`, no file is written.
- The exit code is 1 if any diagnostic is reported, warnings and lints included, and 0 otherwise. It is 2 for an argument error.

With `--fix`:

- The command checks the project and applies the automatic quick fixes (`[lsp.code-action]`) of all the diagnostics reported. It repeats this on the result until no automatic quick fix is left.
- When the ranges of two fixes overlap, the one that starts first is applied, and the other waits for the next round. Of two that start at the same position, the one of the diagnostic reported first is applied.
- Only `.emel` files of the project are rewritten, those under the test root included. In single-file mode, only the given file is rewritten.
- Files are written after the last round. A file that does not change is not written to. A file that cannot be written is E9003.
- When the first check had no error and the check of the result has one, the command reports an `internal error: …` diagnostic without a code and writes no file.
- The rewritten files are not formatted. `emela fmt` does that (`[cmd.fmt]`).
- The diagnostics reported, and the exit code, are those of the last check.

## emela pome `[cmd.pome]`

Operations on dependencies are placed under `emela pome` (4.7). Each of them rewrites `Pome.toml` and `Pome.lock` consistently. `<src>` can be a source path or the `github:` shorthand.

| Command | What it does |
|---|---|
| `emela pome add [--allow-external] [--dev] <src>[@<version>]` | Adds a dependency. When version is omitted, the latest tag. `--dev` adds it to `[dev-dependencies]` |
| `emela pome remove <src>` | Removes a dependency, whether it is in `[dependencies]` or `[dev-dependencies]` |
| `emela pome install` | Creates the lock to match `Pome.toml` and fetches the dependencies |
| `emela pome update [<src>]` | Raises the requirement to the latest tag of that Pome (all of them when omitted) |
| `emela pome list` | Prints the resolved dependency graph. Marks Pomes reachable only from the dependency graph of tests |
| `emela pome verify` | Checks the contents of cached dependencies against the hashes in the lock |
| `emela pome publish [<version>] [--dry-run]` | Compares the public API of a version of your own Pome with the previous version, has the proxy ingest it, and checks the sumdb record against the local contents |

- `add`, `install`, and `update` check whether the `.emel` files of the fetched versions contain `@external`. If a Pome not allowed by `[external]` (including transitive dependencies) contains it, the command lists the files containing `@external`, writes nothing, and ends with 1. `add --allow-external` adds to `allow` in `[external]` the Pomes that use `@external` among the Pome being added and the Pomes that this `add` newly brings into the lock.
- `remove` also checks `@external` like `add`, `install`, and `update`, and if there is a Pome that is not allowed, it writes nothing and ends with 1. How files containing `@external` are counted is in `[pome.lock]`.
- A Pome that was already in the lock is not allowed by `add --allow-external`, even if this `add` changes its version, and the error remains: add it to `allow` by hand. Agreeing to give the host to the Pome being added does not extend to a Pome the project already depended on.
- `add <src>@<version>` writes the version even if it is lower than the current requirement (the requirement can be lowered). `@latest` and an omitted version use the `@latest` version of `[pome.fetch]`.
- `add --dev` writes nothing and ends with 1 if it points to a Pome in `[dependencies]` (E2308). When `add` without `--dev` points to a Pome in `[dev-dependencies]`, it moves it from `[dev-dependencies]` to `[dependencies]`. When moving, it moves the entry in its written form and then writes the version.
- `update` only raises requirements and never lowers them. It raises the requirements in both `[dependencies]` and `[dev-dependencies]`. It also raises the requirements of dependencies with `[replace]`, and leaves `[replace]` as it is.
- `remove` leaves `[replace]` in place.
- `install` fetches the versions in the lock, verifying them with the hashes in the lock, and does not query the sumdb. Only versions not in the lock are checked against the sumdb. The same holds for the `Pome.toml` files read while walking the dependency graph.
- `list` prints one entry per line: the source path and the requirement. If the selected version is greater than the requirement, it appends ` -> <version>`, and for a replaced dependency it appends ` => <directory>`. Lines for Pomes in `[dev-dependencies]` and Pomes marked `dev` in the lock get `(dev)`. Cycles are not followed.
- `update` prints the dependencies whose list of files containing `@external` in the lock changed, together with the version changes. Because the permission is given per source path, it does not stop even if the list grows.
- `verify` prints mismatched dependencies one per line and ends with 1. The cache is read-only, but the command exists to detect that another tool has rewritten it.
- `verify` checks only the dependencies in the cache, and does not treat dependencies missing from the cache as a problem. It prints mismatched dependencies to standard output and `error: N dependencies differ from Pome.lock` to standard error. If everything matches, it prints `the cached dependencies match Pome.lock` and ends with 0.
- `publish` does not rewrite `Pome.toml` or `Pome.lock`. When version is omitted, it uses `[pome].version`. It proceeds in the following order, and if it stops at any step, it reports an error.
  1. A local tag `v<version>` exists, and its `Pome.toml` satisfies the conditions of 4.7 (matching `name` and `version`, restrictions on the contents).
  2. `git ls-remote` shows that the same tag in the repository points to the same commit as the local one. If it does not, the command suggests pushing the tag. `publish` does not push.
  3. Computes `h1:` locally from the tree of the tag.
  4. Compares the public API with the previous version, and warns if the version bump is not large enough (W9001, "Comparing the public API" below). It does not stop even if there are warnings.
  5. Requests `<p>/@v/<version>.info` from the first proxy in `EMELA_POMEPROXY` to have it ingest the version.
  6. Looks up the sumdb record and verifies it as in 4.7. If `h1:` matches the local one, it prints the record and finishes. If it differs, different contents were recorded first (for example because the tag was moved), so the command suggests a tag for a new version.
- `--dry-run` skips 2, 5, and 6. It is used to run only the checks and the public API comparison after tagging locally and before pushing. Because an ingested version cannot be withdrawn, this lets you push after seeing the warnings.
- When `[pome].license` of the version does not follow the syntax of `[pome.manifest]`, `publish` reports an error. When `[pome].license` is omitted, `publish` warns that the Pome declares no license, and continues.
- `publish` is not a required step for publishing. It exists so that the author, rather than the dependents, finds ingestion errors (a mismatched `Pome.toml`, symbolic links, and so on) and version bump errors first. A Pome matched by `EMELA_POMEPRIVATE`, and the case where `EMELA_POMEPROXY` has no proxy, are errors (except with `--dry-run`).

Common:

- The commands look for `Pome.toml` from the current directory up through its ancestors. They take no argument that passes a path.
- Every command builds the new `Pome.toml` and lock first, and writes the two only after all dependencies are resolved. If it fails midway, neither file changes.
- When rewriting `Pome.toml`, comments, order, and the form of tables (`{ version, module }`) are preserved.
- When `[dev-dependencies]` becomes empty, the whole table is removed. `[dependencies]` is kept even when empty.
- An error is printed as one line starting with `error: ` to standard error, and the command ends with exit code 1.

Output:

- `add`, `remove`, `install`, and `update` print what changed to standard output. When requirements in `Pome.toml` change, they are printed under the heading `Pome.toml:`, and when the lock changes, under the heading `Pome.lock:`, one per line. If the lock does not change, the command prints `Pome.lock is up to date`.
- The form of a line is `+ <source path> <version>` for an addition, `- <source path> <version>` for a removal, and `  <source path> <old version> -> <new version>` for a change. Test dependencies get ` (dev)`. A Pome added to `allow` by `add --allow-external` is printed under `Pome.toml:` as `+ [external] <source path>`.
- For a dependency whose `external` list in the lock changed, added files are printed as `+ <path>` and removed files as `- <path>` under the heading `@external of <source path>:`.

Comparing the public API:

- The public API is the pub definitions (functions, type, enum, error, effect, trait, const, handler, layer) of all modules in the source root except `src/main.emel`, together with their types. Public functions with omitted type annotations (4.5) are compared by their inferred types.
- The version compared against (the previous version) is the largest version in the proxy's `@v/list` that has the same major and is smaller than the current version. Prerelease versions are included. If there is no previous version, no comparison is made. The previous version is fetched by the same path as dependencies and verified with the sumdb.
- The following changes are treated as incompatible.
  - Removing a pub definition or module, making it non-pub, or renaming it.
  - Changing the number, types, or names (6.2) of a function's parameters, or its return type. Adding an error to fails. Adding an effect to uses. Adding a bound to a type parameter.
  - Adding, removing, or changing fields of a type or error. Making it opaque (4.4).
  - Adding, removing, or changing variants of an enum (this breaks exhaustive matches in dependents).
  - Adding, removing, or changing operations of an effect or methods of a trait (this breaks implementers).
  - Changing the type of a const.
- Adding pub definitions or modules, and making something no longer opaque, are treated as compatible additions. Removing errors from fails and effects from uses are treated as compatible (18.1 #41).
- The required bump is major if there are incompatible changes, minor if there are only compatible additions, and patch if the public API does not change. While at v0, each is shifted down by one: incompatible changes require minor, and compatible additions require patch. `v0.0.z` and prerelease versions are not compared.
- Behavior changes that do not change types are not examined.

Other commands:

- A new Pome is created with `emela new <name>`. With `--lib`, it is a library (`src/lib.emel`).

## emela lsp `[cmd.lsp]`

- Takes no arguments and runs as a language server over standard input and output.
- On receiving the exit notification, it ends with 0. When it stops on a protocol error, it prints one line to standard error and ends with 1.
- Reads the test root and `[dev-dependencies]` (`[module.pome]`). Dependencies are read only from the cache, and the server does not go to the network (`[pome.lock]`).
