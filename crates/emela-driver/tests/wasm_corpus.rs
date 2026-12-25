//! The native target's acceptance corpus (`crates/emela-codegen-c/tests/programs`) run on the WASM
//! target.
//!
//! Each `NAME.emel` has `NAME.expected`, the exit code, stdout and stderr of the JS target. The
//! WASM run must give the same result. The corpus declares `print` with `@external(js, ...)` and
//! `@external(c, ...)`. The WASM target supports only the externals of `Std`, so this harness
//! replaces the declaration with a function that prints through `Std.Console` and
//! `SystemConsole`, just as the C test's helper provides the C implementation.
//!
//! The target does not support every feature of the corpus yet. The skips are grouped by feature
//! below, so a program is skipped for one known reason rather than by one growable blocklist.
//! [`skipped_programs_still_fail`] reruns every skipped program: one that now matches its
//! `.expected` fails the test, so a skip cannot outlive the feature it waits for. It also checks
//! that the failure still has the expected message, so a skip cannot hide a different bug.
//!
//! Needs wasmtime 49 or later (`EMELA_WASMTIME` or `wasmtime`); the tests are skipped with a
//! message when it cannot start or is older.
//!
//! The harness is libtest-mimic (`harness = false`), so each program is a test of its own: the
//! test runner spreads them over the CPUs and over the CI shards, which one test that loops over
//! all of them cannot be.

mod wasm_common;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use libtest_mimic::{Arguments, Trial};

use emela_driver::{
    Analysis, CoreWasm, Input, Lower, MemoryFiles, Output, RunOptions, Target, run,
    with_program_timeout,
};
use wasm_common::{PROGRAM_TIMEOUT, have_wasmtime, matches_any, messages, out_dir};

/// One feature the WASM target does not have yet, and the corpus programs that use it.
struct Skipped {
    /// The feature the programs need (shown in the skip message).
    feature: &'static str,
    /// Why the WASM target cannot run them yet.
    reason: &'static str,
    /// A diagnostic or runtime message that must still appear while the feature is missing. Each
    /// names this feature (its own diagnostic, or its missing host function), so a failure from
    /// another missing feature does not keep the skip.
    expected_failures: &'static [&'static str],
    programs: &'static [&'static str],
}

/// The corpus programs whose feature the WASM target does not support yet.
const SKIPPED: &[Skipped] = &[
    // The program's own `sleep` is a custom `suspend fn` external with no WASM host (the
    // `Std.Clock` host only covers the bundled handler), and its races need fibers.
    Skipped {
        feature: "custom sleep host and fiber",
        reason: "the program's `sleep` has no WASM host, and its races need fibers",
        expected_failures: &["has no `@external(wasm, ...)` for target `wasm`"],
        programs: &["suspend_external"],
    },
    // `Tasks` whose tasks have an Immediate R run inside a function that does not suspend
    // (`[task.group]`), which needs a run nested in the program's.
    Skipped {
        feature: "tasks in a function that does not suspend",
        reason: "a group in place needs a run of its own",
        expected_failures: &[
            "opens a `Tasks` or `Background` where nothing suspends",
            "does not support a `Tasks` or `Background` where nothing suspends",
        ],
        programs: &["task_join", "tasks_in_place", "tasks_in_suspending_copies"],
    },
    // The program passes UInt8, UInt and UInt64 to its own external functions, and the target
    // does not take `@external(wasm, ...)` of a user yet (`[target.wasm.external]`).
    Skipped {
        feature: "custom external host",
        reason: "the program's own external functions have no WASM host",
        expected_failures: &["has no `@external(wasm, ...)` for target `wasm`"],
        programs: &["unsigned_external"],
    },
    // The proposal `exhaustion` is in the JS and native runtimes only.
    Skipped {
        feature: "exhaustion",
        reason: "waits nothing can end are interrupted, instead of failing with a defect",
        expected_failures: &["interrupted"],
        programs: &[
            "attempt_interrupted",
            "exhaustion_group",
            "immediate_queue_interrupted",
            "suspend_abandoned",
            "suspend_dropped",
            "exhaustion_immediate",
            "exhaustion_release",
            "exhaustion_std",
        ],
    },
    Skipped {
        feature: "exhaustion with releases that fail",
        reason: "the defect of a release replaces the interruption",
        expected_failures: &["defect: the release of one"],
        programs: &["exhaustion_notes"],
    },
    Skipped {
        feature: "exhaustion: tasks switch only when they wait",
        reason: "tasks still yield for fairness",
        expected_failures: &["b 0\na 20000\n", "b 0\nc 0\nd 0\n"],
        programs: &["exhaustion_order", "task_fairness"],
    },
    Skipped {
        feature: "exhaustion with a custom suspending host",
        reason: "the programs' `sleep` and `never` have no WASM host",
        expected_failures: &["has no `@external(wasm, ...)` for target `wasm`"],
        programs: &[
            "exhaustion_background",
            "exhaustion_host",
            "exhaustion_host_turn",
            "exhaustion_local",
            "exhaustion_join",
            "exhaustion_with",
        ],
    },
    // A const cannot have Io (`[effect.host-access]`), so only a `pure fn` of the program can print
    // in one, and the target does not take it (`[target.wasm.external]`).
    Skipped {
        feature: "printing in a const",
        reason: "a const can print only through an external function of the program",
        expected_failures: &["constant values cannot use effect `Io`"],
        programs: &["const_self_release"],
    },
];

/// `exit: N`, `--- stdout`, `--- stderr`: the format the C corpus test parses.
struct Expected {
    code: i32,
    stdout: String,
    stderr: String,
}

fn parse_expected(text: &str) -> Expected {
    let (head, rest) = text.split_once("\n--- stdout\n").expect("an exit line");
    let (stdout, stderr) = rest.split_once("--- stderr\n").expect("a stderr section");
    Expected {
        code: head
            .trim_start_matches("exit: ")
            .parse()
            .expect("an exit code"),
        stdout: stdout.to_owned(),
        stderr: stderr.to_owned(),
    }
}

/// The corpus directory.
fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../emela-codegen-c/tests/programs")
}

/// The corpus programs, sorted by name.
fn programs() -> Vec<(String, PathBuf)> {
    let mut programs: Vec<(String, PathBuf)> = std::fs::read_dir(corpus())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "emel"))
        .map(|path| {
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            (name, path)
        })
        .collect();
    programs.sort();
    assert!(!programs.is_empty());
    programs
}

fn skip_of(name: &str) -> Option<&'static Skipped> {
    SKIPPED.iter().find(|skip| skip.programs.contains(&name))
}

/// Replaces the corpus `print` external with a function that writes the line through
/// `Std.Console` (whose WASI 0.3 stdout host the WASM target provides) and imports `Std.Console`.
/// `print` of the corpus is a `pure fn`, but this one has Io, so a function that prints and has a
/// `uses` clause must contain Io in it.
/// Programs without `print` (for example `core_bool`) are returned unchanged.
fn with_wasm_print(src: &str) -> String {
    let is_print = |line: &str| {
        line.strip_prefix("pure ")
            .unwrap_or(line)
            .starts_with("fn print(")
    };
    if !src.lines().any(is_print) {
        return src.to_owned();
    }
    let mut out = String::from("import Std.Console.{Console, SystemConsole}\n");
    let mut attributes = Vec::new();
    for line in src.lines() {
        if line.starts_with("@external(") {
            attributes.push(line);
            continue;
        }
        if is_print(line) {
            out.push_str(
                "fn print(s: String) -> () uses { Io } {\n  with SystemConsole { (use Console).print_line(s) }\n}\n",
            );
        } else {
            for attribute in attributes.iter() {
                out.push_str(attribute);
                out.push('\n');
            }
            out.push_str(line);
            out.push('\n');
        }
        attributes.clear();
    }
    out
}

type Outcome = (i32, String, String);

/// Runs `src` on the WASM target, or returns the diagnostics that stopped it.
fn run_wasm(name: &str, src: &str) -> Result<Outcome, Box<Analysis>> {
    // A program enables experimental features with lines `# experimental: <name>`
    // (`[intro.experimental]`).
    let manifest: String = src
        .lines()
        .filter_map(|line| line.strip_prefix("# experimental: "))
        .fold(String::new(), |mut out, name| {
            if out.is_empty() {
                out.push_str("[experimental]\n");
            }
            out.push_str(&format!("{} = true\n", name.trim()));
            out
        });
    let fs = MemoryFiles::new([
        ("app/Pome.toml", manifest.as_str()),
        ("app/src/main.emel", src),
    ]);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let options = RunOptions {
        out_dir: out_dir("corpus", name),
        js_host: emela_driver::wasmtime_program(),
        args: Vec::new(),
        output: Output::Capture,
    };
    let (analysis, output) = with_program_timeout(PROGRAM_TIMEOUT, || {
        run(
            &fs,
            &input,
            &mut Lower::default().with_target(Target::Wasm),
            &mut CoreWasm::default(),
            &options,
            |_, _| {},
        )
    });
    let _ = std::fs::remove_dir_all(&options.out_dir);
    match output {
        Some(output) if !analysis.has_errors() => Ok((
            output.code,
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )),
        _ => Err(Box::new(analysis)),
    }
}

fn main() -> ExitCode {
    let mut trials = vec![
        Trial::test("skipped_programs_still_fail", || {
            skipped_programs_still_fail();
            Ok(())
        }),
        Trial::test("skip_categories_are_explained", || {
            skip_categories_are_explained();
            Ok(())
        }),
    ];
    // A skipped program is not a test of its own: `skipped_programs_still_fail` runs it.
    for (name, path) in programs() {
        if skip_of(&name).is_some() {
            continue;
        }
        trials.push(Trial::test(
            format!("programs_behave_as_on_js::{name}"),
            move || {
                program_behaves_as_on_js(&name, &path);
                Ok(())
            },
        ));
    }
    libtest_mimic::run(&Arguments::from_args(), trials).exit_code()
}

/// The program `name` at `path` gives its `.expected` result on the WASM target.
fn program_behaves_as_on_js(name: &str, path: &Path) {
    if !have_wasmtime() {
        return;
    }
    let src = std::fs::read_to_string(path).unwrap();
    let expected = parse_expected(
        &std::fs::read_to_string(path.with_extension("expected"))
            .unwrap_or_else(|_| panic!("{name}.expected is missing")),
    );
    match run_wasm(name, &with_wasm_print(&src)) {
        Ok(got) => assert!(
            (got.0, got.1.as_str(), got.2.as_str())
                == (
                    expected.code,
                    expected.stdout.as_str(),
                    expected.stderr.as_str(),
                ),
            "\n{name}: expected exit {}\n{}{}\ngot exit {}\n{}{}",
            expected.code,
            expected.stdout,
            expected.stderr,
            got.0,
            got.1,
            got.2
        ),
        Err(analysis) => panic!("\n{name}: WASM did not build:\n{}", messages(&analysis)),
    }
}

/// Every skip names a corpus program, and no skipped program matches its `.expected` yet: once it
/// does, the feature landed and the entry must be removed from [`SKIPPED`]. A program that now
/// fails for a different reason also fails the test, so the skip stays tied to its feature.
fn skipped_programs_still_fail() {
    if !have_wasmtime() {
        return;
    }
    let mut failures = Vec::new();
    for skip in SKIPPED {
        for &name in skip.programs {
            let path = corpus().join(format!("{name}.emel"));
            if !path.exists() {
                failures.push(format!(
                    "{name} ({}) is not in the corpus: remove it from the skip list",
                    skip.feature
                ));
                continue;
            }
            let src = with_wasm_print(&std::fs::read_to_string(&path).unwrap());
            let expected = parse_expected(
                &std::fs::read_to_string(path.with_extension("expected"))
                    .unwrap_or_else(|_| panic!("{name}.expected is missing")),
            );
            match run_wasm(name, &src) {
                Ok(got)
                    if (got.0, got.1.as_str(), got.2.as_str())
                        == (
                            expected.code,
                            expected.stdout.as_str(),
                            expected.stderr.as_str(),
                        ) =>
                {
                    failures.push(format!(
                        "{name} now matches its expected output on WASM: the {} skip is stale",
                        skip.feature
                    ));
                }
                Ok(got) => {
                    let text = format!("{}{}", got.1, got.2);
                    if !matches_any(&text, skip.expected_failures) {
                        failures.push(format!(
                            "{name} ({}) still fails, but not with the expected message:\n{text}",
                            skip.feature
                        ));
                    }
                }
                Err(analysis) => {
                    let diagnostics = messages(&analysis);
                    if !matches_any(&diagnostics, skip.expected_failures) {
                        failures.push(format!(
                            "{name} ({}) still fails, but not with the expected message:\n{diagnostics}",
                            skip.feature
                        ));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}

/// Every skip category names its feature and the failure that must still be present, so an entry
/// cannot be an unexplained exclusion.
fn skip_categories_are_explained() {
    for skip in SKIPPED {
        assert!(!skip.feature.is_empty());
        assert!(!skip.reason.is_empty());
        assert!(!skip.expected_failures.is_empty());
    }
}
