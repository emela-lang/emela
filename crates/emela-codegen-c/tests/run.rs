//! Programs compiled to C, built with cc and run. Each `tests/programs/NAME.emel` has the output
//! of the JS target in `NAME.expected` (the exit code, stdout and stderr, written by running the
//! program with `emela run`), and the C build must give the same. So must it for the programs of the
//! generator tests of `emela-driver`, whose snapshots hold that output. Every run checks for leaked
//! allocations.
//!
//! The programs of `tests/programs` are built with ASan and UBSan when cc supports them. Their
//! build without the sanitizers is `emela-driver`'s: `codegen_programs_run_the_same_on_js_and_c` of
//! its `parity` tests builds each of them as `emela build` does, with the leak check. The other
//! programs here are built both ways, or only with the sanitizers when neither build is optimised
//! (`EMELA_CC_ARGS=-O0`).
//!
//! The harness is libtest-mimic (`harness = false`), so each program is a test of its own: the
//! test runner spreads them over the CPUs and over the CI shards, which one test that loops over
//! all of them cannot be.

mod common;
#[path = "../../emela-codegen-wasm/tests/common/grapheme_break_test.rs"]
mod grapheme_break_test;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use common::{PRELUDE, Run, cc, out_dir, run, run_c, run_sanitized, to_c};
use emela_codegen_c::CErrorKind;
use libtest_mimic::{Arguments, Trial};

fn main() -> ExitCode {
    let mut trials = vec![
        Trial::test("official_grapheme_break_test", || {
            official_grapheme_break_test();
            Ok(())
        }),
        Trial::test("callbacks_to_c_are_rejected", || {
            callbacks_to_c_are_rejected();
            Ok(())
        }),
        Trial::test("unicode_tables_header_is_self_contained", || {
            unicode_tables_header_is_self_contained();
            Ok(())
        }),
        Trial::test("sanitizers_report_undefined_behaviour", || {
            sanitizers_report_undefined_behaviour();
            Ok(())
        }),
    ];
    for (name, path) in emel_files("tests/programs") {
        trials.push(Trial::test(
            format!("programs_behave_as_on_js::{name}"),
            move || {
                let expected = std::fs::read_to_string(path.with_extension("expected"))
                    .unwrap_or_else(|_| panic!("{name}.expected is missing"));
                program_behaves_as_on_js(&name, &path, &expected, run_sanitized);
                Ok(())
            },
        ));
    }
    for (name, path) in emel_files("../emela-driver/tests/runtime/generators") {
        trials.push(Trial::test(
            format!("generators_behave_as_on_js::{name}"),
            move || {
                let snapshot = path
                    .parent()
                    .unwrap()
                    .with_file_name(format!("snapshots/tests__runtime__generators__{name}.snap"));
                let snapshot = std::fs::read_to_string(&snapshot)
                    .unwrap_or_else(|e| panic!("{}: {e}", snapshot.display()));
                let expected = snapshot.splitn(3, "---\n").nth(2).expect("a header");
                program_behaves_as_on_js(&format!("generators_{name}"), &path, expected, run);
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
            .trim_start_matches("exit")
            .trim_start_matches([':', ' '])
            .parse()
            .expect("an exit code"),
        stdout: stdout.to_owned(),
        stderr: stderr.to_owned(),
    }
}

/// The programs of `dir` (relative to this crate), sorted by name.
fn emel_files(dir: &str) -> Vec<(String, PathBuf)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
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

/// The program `name` at `path`, built and run by `run`, gives the result `expected`.
fn program_behaves_as_on_js(
    name: &str,
    path: &Path,
    expected: &str,
    run: fn(&str, &str) -> Option<Run>,
) {
    if cc().is_none() {
        return;
    }
    let src = std::fs::read_to_string(path).unwrap();
    let expected = parse_expected(expected);
    let got = run(name, &src).expect("cc is available");
    assert!(
        (got.code, &got.stdout, &got.stderr) == (expected.code, &expected.stdout, &expected.stderr),
        "\n{name}: expected exit {}\n--- stdout\n{}--- stderr\n{}\ngot exit {}\n--- stdout\n{}--- stderr\n{}",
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

/// A string literal for an Emela source: everything outside printable ASCII is escaped.
fn literal(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '#' => out.push_str("\\#"),
            ' '..='~' => out.push(c),
            _ => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
        }
    }
    out.push('"');
    out
}

/// Every case of the official `GraphemeBreakTest.txt` (Unicode 17.0.0), the file the WASM
/// runtime is tested with: `String.length`, `String.chars` and `String.split(s, "")` (with the
/// separator known only at run time) agree with the graphemes of the case. A failing case prints
/// its index.
fn official_grapheme_break_test() {
    if cc().is_none() {
        return;
    }
    let cases = grapheme_break_test::cases();
    let mut src = String::from(concat!(
        "fn sep(n: Int) -> String { if n < 0 { \",\" } else { \"\" } }\n\n",
        "fn check(n: Int, s: String, want: String, len: Int) {\n",
        "  got = String.join(String.chars(s), \"\\u{1f}\")\n",
        "  split = String.join(String.split(s, sep(n)), \"\\u{1f}\")\n",
        "  if got == want && split == want && String.length(s) == len {\n",
        "    ()\n",
        "  } else {\n",
        "    print(Int.to_string(n))\n",
        "  }\n",
        "}\n\n",
        "fn main() {\n",
    ));
    for (i, graphemes) in cases.iter().enumerate() {
        src.push_str(&format!(
            "  check({i}, {}, {}, {})\n",
            literal(&graphemes.concat()),
            literal(&graphemes.join("\u{1f}")),
            graphemes.len()
        ));
    }
    src.push_str("}\n");
    let out = to_c(&format!("{PRELUDE}{src}")).expect("the program compiles");
    let got = run_c("grapheme_break_test", &out);
    let failed: Vec<String> = got
        .stdout
        .lines()
        .map(|line| {
            let n: usize = line.parse().expect("a case index");
            format!("case {n}: {:?}", cases[n])
        })
        .collect();
    assert!(
        got.code == 0 && got.stderr.is_empty() && failed.is_empty(),
        "exit {}, stderr {:?}, {} of {} cases failed:\n{}",
        got.code,
        got.stderr,
        failed.len(),
        cases.len(),
        failed.join("\n")
    );
}

/// The generated tables are a header that a C compiler accepts with nothing before it.
fn unicode_tables_header_is_self_contained() {
    let Some(cc) = cc() else {
        return;
    };
    let dir = out_dir("unicode-tables-header");
    let header = "emela_unicode_tables.h";
    std::fs::write(
        dir.join(header),
        include_str!("../src/emela_unicode_tables.h"),
    )
    .unwrap();
    let output = std::process::Command::new(cc)
        .args(["-std=c11", "-fsyntax-only", "-x", "c", header])
        .current_dir(&dir)
        .output()
        .expect("cannot start cc");
    assert!(
        output.status.success(),
        "cc rejects {header} on its own:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A build with the sanitizers fails at undefined behaviour, and its stderr says what was wrong,
/// and where in `main.c`.
fn sanitizers_report_undefined_behaviour() {
    let Some(sanitizers) = common::sanitizers() else {
        return;
    };
    let wrong = [
        (
            "volatile int n = 2147483647;\n  n = n + 1;",
            "signed integer overflow",
        ),
        (
            "em_ref volatile o = NULL;\n  volatile int n = EM_SLOT(o, 1, i);",
            "member access within null pointer",
        ),
    ];
    for (statements, error) in wrong {
        let mut out = to_c("fn main() { () }\n").unwrap();
        let main = "int main(int argc, char **argv) {\n";
        assert_eq!(out.main.matches(main).count(), 1, "{}", out.main);
        out.main = out.main.replace(main, &format!("{main}  {statements}\n"));
        let got = common::build_and_run(
            &out_dir("undefined-behaviour-san"),
            &out,
            &["-O0", sanitizers, "-fno-sanitize-recover=all"],
        );
        assert_ne!(got.code, 0, "{got:?}");
        assert!(
            got.stderr
                .lines()
                .any(|line| line.starts_with("main.c:") && line.contains(error)),
            "the stderr does not name the error of `{statements}`: {got:?}"
        );
    }
}

fn callbacks_to_c_are_rejected() {
    let (kind, message) = error_of(
        r#"
@external(c, "emela_on")
pure fn on(f: fn(Int) -> Int) -> ()

fn main() { on(|x| x) }
"#,
    );
    assert_eq!(kind, CErrorKind::Callback);
    assert_eq!(
        message,
        "external function `on` takes a callback, which target `native` does not support yet"
    );
}
