//! The native target's acceptance corpus (`crates/emela-codegen-c/tests/programs`) and the programs of
//! the generator tests (`runtime/generators`) run on the WASM target.
//!
//! Each `NAME.emel` has `NAME.expected`, the exit code, stdout and stderr of the JS target. The
//! WASM run must give the same result. The corpus declares `print` with `@external(js, ...)` and
//! `@external(c, ...)`. The WASM target supports only the externals of `Std`, so this harness
//! replaces the declaration with a function that prints through `Std.Console` and
//! `SystemConsole`, and the declaration of `sleep` with one that waits with `SystemClock`.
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
    // The programs call their own external functions, and the target does not take
    // `@external(wasm, ...)` of a user yet (`[target.wasm.external]`).
    Skipped {
        feature: "custom external host",
        reason: "the programs' own external functions have no WASM host",
        expected_failures: &["has no `@external(wasm, ...)` for target `wasm`"],
        programs: &["interrupted_before_host_wait", "unsigned_external"],
    },
    Skipped {
        feature: "a wait that the host will not complete",
        reason: "the programs' `never` has no WASM host",
        expected_failures: &["has no `@external(wasm, ...)` for target `wasm`"],
        programs: &[
            "exhaustion_host",
            "exhaustion_host_release",
            "exhaustion_join",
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

/// `exit: N` (`exit N` in a snapshot), `--- stdout`, `--- stderr`: the format the C corpus test parses.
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
            .trim_start_matches("exit")
            .trim_start_matches([':', ' '])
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

/// The programs of the generator tests, whose snapshots hold the output of the JS target.
fn generators() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/runtime/generators")
}

/// The programs in `dir`, sorted by name.
fn programs(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut programs: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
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
/// `Std.Console` (whose WASI 0.3 stdout host the WASM target provides) and imports `Std.Console`, and
/// the `sleep` external with one that waits with `Std.Clock` and gives its argument.
/// `print` of the corpus is a `pure fn`, but this one has Io, so a function that prints and has a
/// `uses` clause must contain Io in it.
/// Programs without them (for example `core_bool`) are returned unchanged.
fn with_wasm_hosts(src: &str) -> String {
    let is_print = |line: &str| {
        line.strip_prefix("pure ")
            .unwrap_or(line)
            .starts_with("fn print(")
    };
    let is_sleep = |line: &str| line == "suspend fn sleep(ms: Int) -> Int";
    let mut out = String::new();
    if src.lines().any(is_print) {
        out.push_str("import Std.Console.{Console, SystemConsole}\n");
    }
    if src.lines().any(is_sleep) {
        out.push_str("import Std.Clock.{Clock, SystemClock}\n");
    }
    let mut attributes = Vec::new();
    for line in src.lines() {
        if line.starts_with("@external(") {
            attributes.push(line);
            continue;
        }
        if is_print(line) {
            out.push_str(
                "fn print(s: String) -> () uses { Io } {\n  console <- Console\n  with SystemConsole { console.print_line(s) }\n}\n",
            );
        } else if is_sleep(line) {
            out.push_str(
                "fn sleep(ms: Int) -> Int uses { Async, Io } {\n  clock <- Clock\n  with SystemClock { clock.sleep(ms) }\n  ms\n}\n",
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
    for (name, path) in programs(&corpus()) {
        if skip_of(&name).is_some() {
            continue;
        }
        trials.push(Trial::test(
            format!("programs_behave_as_on_js::{name}"),
            move || {
                let expected = std::fs::read_to_string(path.with_extension("expected"))
                    .unwrap_or_else(|_| panic!("{name}.expected is missing"));
                program_behaves_as_on_js(&name, &path, &expected);
                Ok(())
            },
        ));
    }
    for (name, path) in programs(&generators()) {
        // Its `never` has no WASM host.
        if name.starts_with("host_exhaustion") {
            continue;
        }
        trials.push(Trial::test(
            format!("generators_behave_as_on_js::{name}"),
            move || {
                let snapshot = generators()
                    .with_file_name(format!("snapshots/tests__runtime__generators__{name}.snap"));
                let snapshot = std::fs::read_to_string(&snapshot)
                    .unwrap_or_else(|e| panic!("{}: {e}", snapshot.display()));
                let expected = snapshot.splitn(3, "---\n").nth(2).expect("a header");
                program_behaves_as_on_js(&format!("generators_{name}"), &path, expected);
                Ok(())
            },
        ));
    }
    libtest_mimic::run(&Arguments::from_args(), trials).exit_code()
}

/// The program `name` at `path` gives the `expected` result on the WASM target.
fn program_behaves_as_on_js(name: &str, path: &Path, expected: &str) {
    if !have_wasmtime() {
        return;
    }
    let src = std::fs::read_to_string(path).unwrap();
    let expected = parse_expected(expected);
    match run_wasm(name, &with_wasm_hosts(&src)) {
        Ok(got) => assert!(
            (got.0, got.1.as_str(), got.2.as_str())
                == (
                    expected.code,
                    expected.stdout.as_str(),
                    expected.stderr.as_str(),
                ),
            "\n{name}: expected exit {}\n--- stdout\n{}--- stderr\n{}\ngot exit {}\n--- stdout\n{}--- stderr\n{}",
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
            let src = with_wasm_hosts(&std::fs::read_to_string(&path).unwrap());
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
