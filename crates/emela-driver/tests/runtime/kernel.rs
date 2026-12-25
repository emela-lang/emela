//! The runtime written in Emela (`Std.Runtime` on `Std.Kernel`, experiment
//! `docs/runtime-in-emela.md`).
//!
//! [`portable`] calls it directly, on JS, native and wasm. [`existing_programs`] runs programs written
//! for the built-in tools: it builds them for JS as they are, puts the functions of `Std.Runtime`
//! in the place of the scheduler of `runtime.mjs` (`kernel/bridge.mjs`), and expects what the
//! program does with `runtime.mjs` itself.

use std::path::{Path, PathBuf};
use std::process::Command;

use emela_driver::{
    Analysis, CoreC, CoreJs, CoreWasm, Input, Lower, OsFs, Output, RunOptions, RunOutput, Target,
    build, cc_command, js_host_program, render, run, wasmtime_program,
};

use crate::wasm_common::have_wasmtime;

const POME: &str = "[experimental]\ngenerator = true\n";

const BRIDGE: &str = include_str!("kernel/bridge.mjs");

/// The functions of `Std.Runtime` that `kernel/bridge.mjs` imports.
const EXPORTS: &[&str] = &[
    "queue",
    "offer",
    "take",
    "try_offer",
    "try_take",
    "size",
    "close",
    "deferred",
    "complete",
    "await",
    "poll",
    "semaphore",
    "acquire",
    "try_acquire",
    "release",
    "available",
    "join",
    "generator",
    "yield_value",
    "next",
    "generator_result",
    "generator_close",
    "scope",
    "fork",
    "immediate",
    "start",
    "drain",
    "stalled",
];

fn out_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("emela-driver-kernel-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Builds `main` for JS.
fn build_js(main: &str, dir: &Path, optimize: bool) {
    let app = project(main, dir);
    let input = Input::resolve(&OsFs, &app).unwrap();
    let mut frontend = Lower::default().with_optimize(optimize);
    let (analysis, entry) = build(&OsFs, &input, &mut frontend, &mut CoreJs, dir);
    assert!(
        entry.is_some(),
        "{}",
        render(&analysis.diagnostics, &analysis.sources, false)
    );
}

/// Writes a project with the entry `main`, which may bind to `sleep.mjs` and `sleep.c`, inside
/// `dir`: the files of the host are read from the disk.
fn project(main: &str, dir: &Path) -> PathBuf {
    let app = dir.join("app");
    let src = app.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(app.join("Pome.toml"), POME).unwrap();
    std::fs::write(src.join("main.emel"), main).unwrap();
    for (name, text) in [
        (
            "sleep.mjs",
            include_str!("../../../emela-codegen-c/tests/programs/sleep.mjs"),
        ),
        (
            "sleep.c",
            include_str!("../../../emela-codegen-c/tests/programs/sleep.c"),
        ),
    ] {
        std::fs::write(src.join(name), text).unwrap();
    }
    app
}

/// Exit code, standard output and standard error of the program in `dir`.
fn node(dir: &Path) -> (Option<i32>, String, String) {
    let out = Command::new(emela_driver::js_host_program())
        .arg(dir.join("main.mjs"))
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// The output of `kernel/exports.emel` as a module that exports the functions of `Std.Runtime`.
fn kernel_module() -> String {
    let dir = out_dir("exports");
    // Not optimised, so that no function is inlined away.
    build_js(include_str!("kernel/exports.emel"), &dir, false);
    let js = std::fs::read_to_string(dir.join("main.mjs")).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let mut out = String::new();
    let mut names = Vec::new();
    for line in js.lines() {
        if line.starts_with("export {") || line.starts_with("$launch(") {
            continue;
        }
        if let Some(name) = line
            .strip_prefix("function* ")
            .or_else(|| line.strip_prefix("function "))
            .and_then(|l| l.split('(').next())
        {
            names.push(name.to_owned());
        }
        out.push_str(&line.replace("./emela_runtime.mjs", "./runtime.mjs"));
        out.push('\n');
    }
    out.push_str("export {\n");
    for export in EXPORTS {
        // The part after `$` names the instance.
        let function = names
            .iter()
            .find(|n| {
                n.strip_prefix("Std_Runtime_")
                    .is_some_and(|n| n.split('$').next() == Some(*export))
            })
            .unwrap_or_else(|| panic!("`Std.Runtime.{export}` is not in the output"));
        // `await` is a keyword in JS.
        let export = if *export == "await" { "await_" } else { export };
        out.push_str(&format!("  {function} as {export},\n"));
    }
    out.push_str("};\n");
    out
}

/// Makes the program in `dir` use `Std.Runtime`.
fn use_kernel(dir: &Path, kernel: &str) {
    let main = dir.join("main.mjs");
    let runtime = dir.join("emela_runtime.mjs");
    // What was a request to the scheduler is a call.
    let mut js = std::fs::read_to_string(&main).unwrap();
    for op in ["offer", "take", "join", "deferredAwait", "acquire", "yield"] {
        js = js.replace(&format!("yield ${op}("), &format!("yield* ${op}("));
    }
    std::fs::write(&main, js).unwrap();
    let start = "cancel = $start(";
    let old = std::fs::read_to_string(&runtime).unwrap();
    assert!(old.contains(start));
    let old = old.replace(start, "cancel = globalThis[Symbol.for(\"emela.start\")](");
    std::fs::write(dir.join("runtime.mjs"), old).unwrap();
    std::fs::write(dir.join("kernel.mjs"), kernel).unwrap();
    std::fs::write(&runtime, BRIDGE).unwrap();
}

/// Programs for the built-in tools behave as they do with `runtime.mjs`. The ones left out depend
/// on what `Std.Runtime` does not have: see `docs/runtime-in-emela.md`.
#[test]
fn existing_programs() {
    macro_rules! programs {
        ($($path:literal),* $(,)?) => { [$(($path, include_str!($path))),*] };
    }
    let programs = programs![
        "../../../emela-codegen-c/tests/programs/attempt_cause.emel",
        "../../../emela-codegen-c/tests/programs/builtin_handlers.emel",
        "../../../emela-codegen-c/tests/programs/effect_alias_task.emel",
        "../../../emela-codegen-c/tests/programs/exhaustion_order.emel",
        "../../../emela-codegen-c/tests/programs/immediate_deferred.emel",
        "../../../emela-codegen-c/tests/programs/immediate_semaphore.emel",
        "../../../emela-codegen-c/tests/programs/operation_unwinding.emel",
        "../../../emela-codegen-c/tests/programs/suspend_external.emel",
        "../../../emela-codegen-c/tests/programs/task_background_open.emel",
        "../../../emela-codegen-c/tests/programs/task_deferred.emel",
        "../../../emela-codegen-c/tests/programs/task_failures.emel",
        "../../../emela-codegen-c/tests/programs/task_fairness.emel",
        "../../../emela-codegen-c/tests/programs/task_group.emel",
        "../../../emela-codegen-c/tests/programs/task_main_fails.emel",
        "../../../emela-codegen-c/tests/programs/task_notes.emel",
        "../../../emela-codegen-c/tests/programs/task_queue.emel",
        "../../../emela-codegen-c/tests/programs/task_semaphore.emel",
        "../../../emela-codegen-c/tests/programs/task_unwinding.emel",
        "generators/capability.emel",
        "generators/closing.emel",
        "generators/discarded_input.emel",
        "generators/for_and_seq.emel",
        "generators/from_list.emel",
        "generators/implementations.emel",
        "generators/next.emel",
    ];
    let kernel = kernel_module();
    let failed: Vec<String> = std::thread::scope(|s| {
        let kernel = &kernel;
        let runs: Vec<_> = programs
            .iter()
            .map(|(path, main)| {
                s.spawn(move || {
                    let name = Path::new(path).file_stem().unwrap().to_str().unwrap();
                    let dir = out_dir(name);
                    build_js(main, &dir, true);
                    let expected = node(&dir);
                    use_kernel(&dir, kernel);
                    let got = node(&dir);
                    let _ = std::fs::remove_dir_all(&dir);
                    (expected != got).then(|| format!("{name}\n{expected:?}\n{got:?}"))
                })
            })
            .collect();
        runs.into_iter().filter_map(|r| r.join().unwrap()).collect()
    });
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}

/// The same source of the runtime runs on every target, and leaves nothing allocated on native.
/// Its generator needs nothing from native and wasm, which have no `Std.Generator`.
#[test]
fn portable() {
    let js = run_on(Target::Js, |input, lower, options| {
        run(&OsFs, input, lower, &mut CoreJs, options, |_, _| {})
    });
    insta::assert_snapshot!(js);
    let (cc, mut flags) = cc_command();
    if Command::new(&cc)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        flags.push("-DEMELA_LEAK_CHECK".to_owned());
        let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
        let mut c = CoreC::with_cc(cc, &flags);
        let native = run_on(Target::Native, |input, lower, options| {
            run(&OsFs, input, lower, &mut c, options, |_, _| {})
        });
        assert_eq!(native, js);
    } else {
        eprintln!("skipping C: cannot start the C compiler `{}`", cc.display());
    }
    if have_wasmtime() {
        let wasm = run_on(Target::Wasm, |input, lower, options| {
            let mut backend = CoreWasm::default();
            run(&OsFs, input, lower, &mut backend, options, |_, _| {})
        });
        assert_eq!(wasm, js);
    }
}

/// Runs `kernel/portable.emel` on `target` with `run`, and returns what it did.
fn run_on(
    target: Target,
    run: impl FnOnce(&Input, &mut Lower, &RunOptions) -> (Analysis, Option<RunOutput>),
) -> String {
    let out_dir = out_dir(&format!("portable-{target}"));
    let app = project(include_str!("kernel/portable.emel"), &out_dir);
    let input = Input::resolve(&OsFs, &app).unwrap();
    let options = RunOptions {
        out_dir,
        js_host: if target == Target::Wasm {
            wasmtime_program()
        } else {
            js_host_program()
        },
        args: Vec::new(),
        output: Output::Capture,
    };
    let mut lower = Lower::default().with_target(target);
    let (analysis, output) = run(&input, &mut lower, &options);
    let _ = std::fs::remove_dir_all(&options.out_dir);
    let output = output.unwrap_or_else(|| {
        panic!(
            "{}",
            render(&analysis.diagnostics, &analysis.sources, false)
        )
    });
    format!(
        "exit {}\n{}{}",
        output.code,
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap()
    )
}
