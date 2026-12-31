//! Generators on JS (`[api.std.generator]`): the programs of `generators/`, run with
//! `emela run`. The tests of codegen-c (`tests/run.rs`) hold the native target to the same snapshots,
//! and `wasm_corpus.rs` the WASM target.

use std::path::Path;

use emela_driver::{CoreJs, Input, Lower, MemoryFiles, Output, RunOptions, render, run};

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
        crate::only_deprecations(&analysis),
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

/// The right side of a `for` may end by a failure or a defect alone: the type of its result, which the
/// `for` drops, need not be determined. Each `next` after a defect or an error ends as the first.
#[test]
fn failing_source() {
    insta::assert_snapshot!(run_js(
        "failing",
        include_str!("generators/failing_source.emel")
    ));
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
/// body may wait and yield.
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

/// The program goes on after that defect: a later `next` raises an ordinary one, and interrupts no
/// tasks around it (`[task.background]`).
#[test]
fn host_exhaustion_again() {
    insta::assert_snapshot!(run_js(
        "host_again",
        include_str!("generators/host_exhaustion_again.emel")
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

/// `for` where an expression is expected, the functions of `Std.Seq` that start nothing, a generator that
/// is never continued, `Step` as a value, and `yield` as an ordinary name (`[fn.loop]`, `[api.std.seq]`).
#[test]
fn forms() {
    insta::assert_snapshot!(run_js("forms", include_str!("generators/forms.emel")));
}

/// A release that reaches a `yield` through another effect gives its value while the body runs to its
/// end, and waits for nothing that comes while the generator is closed (`[dyn.suspend]`).
#[test]
fn release_through_an_effect() {
    insta::assert_snapshot!(run_js(
        "release_through_an_effect",
        include_str!("generators/release_through_an_effect.emel")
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
