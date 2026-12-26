//! Generators on JS (`[api.std.generator]`): the programs of `generators/`, run with
//! `emela run`. The tests of codegen-c (`tests/run.rs`) hold the native target to the same snapshots.

use std::path::Path;

use emela_driver::{
    CoreJs, CoreWasm, Input, Lower, MemoryFiles, Output, RunOptions, Target, build, render, run,
};

fn out_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("emela-driver-gen-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// What the program writes, and its exit code. It has no diagnostics.
fn run_js(name: &str, main: &str) -> String {
    let fs = MemoryFiles::new([("app/Pome.toml", ""), ("app/src/main.emel", main)]);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let options = RunOptions {
        out_dir: out_dir(name),
        js_host: emela_driver::js_host_program(),
        args: Vec::new(),
        output: Output::Capture,
    };
    let (analysis, output) = run(
        &fs,
        &input,
        &mut Lower::default(),
        &mut CoreJs,
        &options,
        |_, _| {},
    );
    let _ = std::fs::remove_dir_all(&options.out_dir);
    assert!(
        analysis.diagnostics.is_empty(),
        "{}",
        render(&analysis.diagnostics, &analysis.sources, false)
    );
    let output = output.unwrap();
    format!(
        "exit {}\n--- stdout\n{}--- stderr\n{}",
        output.code,
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap()
    )
}

/// `for` closes its generator however it ends: at the end, by `break`, by a failure of its body
/// or of the generator, and by an interruption. Waits of the body are waits of the caller.
#[test]
fn for_and_seq() {
    insta::assert_snapshot!(run_js("for", include_str!("generators/for_and_seq.emel")));
}

/// The first input is the argument of the body, and each later one the value of its `yield`.
#[test]
fn next() {
    insta::assert_snapshot!(run_js("next", include_str!("generators/next.emel")));
}

/// Closing runs the releases of the body, which may wait and fail. A task that fails while the
/// generator is stopped unwinds its group when the generator continues.
#[test]
fn closing() {
    insta::assert_snapshot!(run_js("closing", include_str!("generators/closing.emel")));
}

/// The value of the body is the result of the operation, a failure is the operation's, and the
/// body may wait and yield. The deprecated forms still work.
#[test]
fn implementations() {
    insta::assert_snapshot!(run_js(
        "impl",
        include_str!("generators/implementations.emel")
    ));
}

/// With exhaustion: what the body waits for is what the `next` that runs it waits for. The body and
/// its tasks belong to the scope the generator was made in, also while it is stopped.
#[test]
fn exhaustion() {
    insta::assert_snapshot!(run_js(
        "exhaustion",
        include_str!("generators/exhaustion.emel")
    ));
}

/// The host will not complete what the body waits for: `next` ends with the defect of that call, and
/// the releases around it wait for nothing more.
#[test]
fn host_exhaustion() {
    insta::assert_snapshot!(run_js(
        "host",
        include_str!("generators/host_exhaustion.emel")
    ));
}

/// Tasks started in a body are joined, fail and are closed across its steps, also when the `for`
/// is in a function that does not suspend (`[task.group]`).
#[test]
fn task_steps() {
    insta::assert_snapshot!(run_js(
        "task_steps",
        include_str!("generators/task_steps.emel")
    ));
}

/// Releases that wait for the tasks of a generator run to their end, inside each other in functions that
/// do not suspend, and while the task that runs them is interrupted.
#[test]
fn release_steps() {
    insta::assert_snapshot!(run_js(
        "release_steps",
        include_str!("generators/release_steps.emel")
    ));
}

#[test]
fn from_list() {
    insta::assert_snapshot!(run_js("list", include_str!("generators/from_list.emel")));
}

/// Tasks yield in order, calls of `next` at the same time wait in order, and `next` after the end
/// gives the same result again.
#[test]
fn tasks() {
    insta::assert_snapshot!(run_js("tasks", include_str!("generators/tasks.emel")));
}

/// The R of the body is not in the type of the capability.
#[test]
fn capability() {
    insta::assert_snapshot!(run_js("cap", include_str!("generators/capability.emel")));
}

/// The input of a `yield` whose value is discarded is `()`, where no declaration fixes it.
#[test]
fn discarded_input() {
    insta::assert_snapshot!(run_js(
        "input",
        include_str!("generators/discarded_input.emel")
    ));
}

/// What a `for` binds and what `next` returns are known where the code after them is checked, and
/// the input of a `yield` comes from the type of the capability first.
#[test]
fn types() {
    insta::assert_snapshot!(run_js("types", include_str!("generators/types.emel")));
}

/// The annotation `use E` of a parameter does not hide that the closure may wait.
#[test]
fn closure_annotation() {
    insta::assert_snapshot!(run_js(
        "closure",
        include_str!("generators/closure_annotation.emel")
    ));
}

/// The WASM target reports a program that reaches a generator, instead of compiling it wrong.
#[test]
fn unsupported_on_wasm() {
    let main = "import Std.Seq\nfn main() {\n  dbg(Seq.to_list(Seq.from_list([1])))\n  ()\n}\n";
    let fs = MemoryFiles::new([("app/Pome.toml", ""), ("app/src/main.emel", main)]);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let mut frontend = Lower::default().with_target(Target::Wasm);
    let dir = out_dir("wasm");
    let (analysis, _) = build(&fs, &input, &mut frontend, &mut CoreWasm::default(), &dir);
    let _ = std::fs::remove_dir_all(&dir);
    let messages: Vec<&str> = analysis
        .diagnostics
        .iter()
        .map(|d| d.message.as_str())
        .collect();
    assert_eq!(
        messages,
        ["`Std.Generator` is not supported on target `wasm` yet"]
    );
}
