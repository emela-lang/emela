//! Programs compiled to C, built with cc and run. Each `tests/programs/NAME.emel` has the output
//! of the JS target in `NAME.expected` (the exit code, stdout and stderr, written by running the
//! program with `emela run`), and the C build must give the same. Every run checks for leaked
//! allocations, and runs again with ASan and UBSan when cc supports them.
//!
//! The harness is libtest-mimic (`harness = false`), so each program is a test of its own: the
//! test runner spreads them over the CPUs and over the CI shards, which one test that loops over
//! all of them cannot be.

mod common;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use common::{PRELUDE, cc, run, to_c};
use emela_codegen_c::CErrorKind;
use libtest_mimic::{Arguments, Trial};

fn main() -> ExitCode {
    let mut trials = vec![
        Trial::test("grapheme_builtins_are_rejected", || {
            grapheme_builtins_are_rejected();
            Ok(())
        }),
        Trial::test("split_by_graphemes_at_run_time_is_a_defect", || {
            split_by_graphemes_at_run_time_is_a_defect();
            Ok(())
        }),
        Trial::test("callbacks_to_c_are_rejected", || {
            callbacks_to_c_are_rejected();
            Ok(())
        }),
        Trial::test(
            "unsigned_results_of_external_suspend_fns_are_rejected",
            || {
                unsigned_results_of_external_suspend_fns_are_rejected();
                Ok(())
            },
        ),
    ];
    for (name, path) in programs() {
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

/// The programs of `tests/programs`, sorted by name.
fn programs() -> Vec<(String, PathBuf)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs");
    let mut programs: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "emel"))
        .map(|p| (p.file_stem().unwrap().to_str().unwrap().to_owned(), p))
        .collect();
    programs.sort();
    assert!(!programs.is_empty());
    programs
}

/// The program `name` at `path`, built plainly and with the sanitizers in its own directory,
/// gives its `.expected` result.
fn program_behaves_as_on_js(name: &str, path: &Path) {
    if cc().is_none() {
        return;
    }
    let src = std::fs::read_to_string(path).unwrap();
    let expected = parse_expected(
        &std::fs::read_to_string(path.with_extension("expected"))
            .unwrap_or_else(|_| panic!("{name}.expected is missing")),
    );
    let got = run(name, &src).expect("cc is available");
    assert!(
        (got.code, &got.stdout, &got.stderr) == (expected.code, &expected.stdout, &expected.stderr),
        "\n{name}: expected exit {}\n{}{}\ngot exit {}\n{}{}",
        expected.code,
        expected.stdout,
        expected.stderr,
        got.code,
        got.stdout,
        got.stderr
    );
}

/// The message of the only error compiling `src` (after [`PRELUDE`]) to C.
fn error_of(src: &str) -> (CErrorKind, String) {
    let errors = to_c(&format!("{PRELUDE}{src}")).expect_err("compiling should fail");
    assert_eq!(errors.len(), 1, "{errors:#?}");
    (errors[0].kind, errors[0].message.clone())
}

fn grapheme_builtins_are_rejected() {
    assert_eq!(
        error_of("fn main() { print(Int.to_string(String.length(\"a\"))) }\n"),
        (
            CErrorKind::Unsupported,
            "`String.length` needs the Unicode grapheme cluster tables, which target `native` does not support yet".into()
        )
    );
    assert_eq!(
        error_of("fn main() { print(String.join(String.split(\"ab\", \"\"), \",\")) }\n").1,
        "`String.split` with an empty separator needs the Unicode grapheme cluster tables, which target `native` does not support yet"
    );
}

/// An empty separator that turns up at run time splits ASCII text by characters, and is a defect
/// on other text (C has no grapheme cluster tables yet): releases run and `Exit.attempt` catches
/// it.
fn split_by_graphemes_at_run_time_is_a_defect() {
    if cc().is_none() {
        return;
    }
    let src = r#"
fn sep(n: Int) -> String { if n == 0 { "" } else { "," } }

effect Name {
  fn name() -> String
}

handler Res: Name {
  init { Self }
  fn name() { "res" }
  release { print("release res") }
}

fn main() -> () uses { Async } {
  print(String.join(String.split("abc", sep(0)), "|"))
  r = Exit.attempt(|| String.split("aé", sep(0)))
  r match {
    Success(_) -> print("split")
    Failure(c) -> print(Cause.to_string(c))
  }
  with Res { print(String.join(String.split("é", sep(0)), "|")) }
}
"#;
    let src = format!(
        "import Std.Exit.{{Exit, Success, Failure}}\nimport Std.Cause.{{Cause}}\n{PRELUDE}{src}"
    );
    let got = run("split_defect", &src).expect("cc is available");
    let message = "`String.split` with an empty separator on non-ASCII text needs the Unicode \
                   grapheme cluster tables, which target `native` does not support yet";
    assert_eq!(
        (got.code, got.stdout.as_str(), got.stderr.as_str()),
        (
            101,
            format!("a|b|c\ndefect: {message}\nrelease res\n").as_str(),
            format!("defect: {message}\n").as_str()
        )
    );
}

/// `[ext.c-host]` has no completion function for UInt8, UInt or UInt64, so an external
/// `suspend fn` that returns one cannot be completed on this target.
fn unsigned_results_of_external_suspend_fns_are_rejected() {
    let (kind, message) = error_of(
        r#"
@external(c, "emela_wait")
suspend fn wait() -> UInt

fn main() {
  dbg(wait())
  ()
}
"#,
    );
    assert_eq!(kind, CErrorKind::Unsupported);
    assert_eq!(
        message,
        "external suspend fn `wait` returns UInt, which target `native` cannot complete yet"
    );
}

fn callbacks_to_c_are_rejected() {
    let (kind, message) = error_of(
        r#"
@external(c, "emela_on")
fn on(f: fn(Int) -> Int) -> () uses {}

fn main() { on(|x| x) }
"#,
    );
    assert_eq!(kind, CErrorKind::Callback);
    assert_eq!(
        message,
        "external function `on` takes a callback, which target `native` does not support yet"
    );
}
