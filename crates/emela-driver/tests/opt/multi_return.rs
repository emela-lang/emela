//! Functions that return the parts of their value end to end: with `LirRules::multi_return_words`
//! at 0, 2 and 4, native C and WASM run the same programs with the same observable result, and the
//! C build leaks nothing and allocates fewer values the more words a result may have.
//!
//! The programs are those of the C corpus, whose expected output the backends test on their own.
//!
//! Needs a C compiler (`EMELA_CC` or `cc`) and wasmtime (`EMELA_WASMTIME` or `wasmtime`); a test is
//! skipped with a message when its toolchain is missing.

use std::path::{Path, PathBuf};
use std::process::Command;

use emela_driver::{
    Backend, CoreWasm, Input, Lower, OsFs, Output, RunOptions, Target, cc_command, js_host_program,
    run, wasmtime_program,
};
use emela_lir::opt::{LirRules, Options};

const LIMITS: [usize; 3] = [0, 2, 4];

fn program(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../emela-codegen-c/tests/programs")
        .join(format!("{name}.emel"))
}

fn options(words: usize) -> Options {
    Options {
        rules: LirRules {
            multi_return_words: words,
            ..LirRules::default()
        },
    }
}

fn starts(program: &Path, args: &[String]) -> bool {
    let ok = Command::new(program)
        .args(args)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("skipping: cannot start `{}`", program.display());
    }
    ok
}

/// The exit code, stdout and stderr of `path` built by `backend`.
fn observe<B: Backend<emela_core::Module>>(
    path: &Path,
    backend: &mut B,
    target: Target,
    host: PathBuf,
    name: &str,
) -> (i32, String, String) {
    let out_dir = std::env::temp_dir().join(format!(
        "emela-multi-return-{}-{target:?}-{name}",
        std::process::id()
    ));
    let input = Input::resolve(&OsFs, path).unwrap();
    let run_options = RunOptions {
        out_dir: out_dir.clone(),
        js_host: host,
        args: Vec::new(),
        output: Output::Capture,
    };
    // The Core IR optimiser would expand the functions at their calls.
    let mut frontend = Lower::default().with_target(target).with_optimize(false);
    let (analysis, output) = run(
        &OsFs,
        &input,
        &mut frontend,
        backend,
        &run_options,
        |_, _| {},
    );
    let _ = std::fs::remove_dir_all(&out_dir);
    assert!(!analysis.has_errors(), "{:?}", analysis.diagnostics);
    let output = output.expect("the program ran");
    (
        output.code,
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// The allocations of `tag` in the report on stderr, or of everything for `total`.
fn allocations(stderr: &str, tag: &str) -> u64 {
    let total = "emela-alloc-total ".to_owned();
    let line = format!("emela-alloc {tag} ");
    let prefix = if tag == "total" { &total } else { &line };
    stderr
        .lines()
        .find_map(|l| l.strip_prefix(prefix.as_str()))
        .map_or(0, |n| n.trim().parse().unwrap())
}

/// `stderr` without the allocation summary lines that `-DEMELA_ALLOC_STATS` prints.
fn strip_allocs(stderr: &str) -> String {
    stderr
        .lines()
        .filter(|l| !l.starts_with("emela-alloc ") && !l.starts_with("emela-alloc-total "))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn native_keeps_its_behaviour_and_allocates_less() {
    let (cc, mut flags) = cc_command();
    if !starts(&cc, &flags) {
        return;
    }
    flags.push("-DEMELA_LEAK_CHECK".to_owned());
    flags.push("-DEMELA_ALLOC_STATS".to_owned());
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    let observe = |name: &str, words: usize| {
        let mut backend =
            crate::c_common::with_cached_runtime(&cc, &flags).with_lir_options(options(words));
        let run_name = format!("{name}-{words}");
        observe(
            &program(name),
            &mut backend,
            Target::Native,
            js_host_program(),
            &run_name,
        )
    };
    let output = |run: &(i32, String, String)| (run.0, run.1.clone(), strip_allocs(&run.2));

    // The leak check fails a run with its own exit code.
    let [off, two, four] = LIMITS.map(|words| observe("multi_return", words));
    assert_eq!(off.0, 0, "{}", off.2);
    assert_eq!(output(&two), output(&off), "{}", two.2);
    assert_eq!(output(&four), output(&off), "{}", four.2);
    let total = |run: &(i32, String, String)| allocations(&run.2, "total");
    assert!(total(&two) < total(&off), "{} {}", total(&two), total(&off));
    assert!(
        total(&four) < total(&two),
        "{} {}",
        total(&four),
        total(&two)
    );
    // `Cut` has four words with its tag, `Wide` five.
    let of = |tag| [&off, &two, &four].map(|run| allocations(&run.2, tag));
    let cut = of("Cut");
    assert!(cut[0] > 0 && cut[0] == cut[1] && cut[2] == 0, "{cut:?}");
    let wide = of("Wide");
    assert!(wide[0] > 0 && wide[0] == wide[2], "{wide:?}");

    let [off, two, four] = LIMITS.map(|words| observe("multi_return_defect", words));
    assert_eq!(output(&two), output(&off), "{}", two.2);
    assert_eq!(output(&four), output(&off), "{}", four.2);
}

#[test]
fn wasm_keeps_its_behaviour() {
    let wasmtime = wasmtime_program();
    if !starts(&wasmtime, &[]) {
        return;
    }
    for name in ["multi_return", "multi_return_defect"] {
        let [off, two, four] = LIMITS.map(|words| {
            let mut backend = CoreWasm::default().with_lir_options(options(words));
            let run_name = format!("{name}-{words}");
            observe(
                &program(name),
                &mut backend,
                Target::Wasm,
                wasmtime.clone(),
                &run_name,
            )
        });
        assert_eq!(two, off);
        assert_eq!(four, off);
    }
}
