//! `emela lint` as a process (`[cmd.lint]`): what is written, the exit codes and the flags. The
//! lints and the rounds of `--fix` are tested in emela-driver.

use std::path::PathBuf;
use std::process::Command;

struct Project {
    dir: PathBuf,
}

#[derive(Debug)]
struct Run {
    code: Option<i32>,
    stderr: String,
}

impl Project {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let dir =
            std::env::temp_dir().join(format!("emela-cli-lint-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, text) in files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Project { dir }
    }

    fn emela(&self, args: &[&str]) -> Run {
        let output = Command::new(env!("CARGO_BIN_EXE_emela"))
            .args(args)
            .current_dir(&self.dir)
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        assert_eq!(output.stdout, b"", "nothing goes to standard output");
        Run {
            code: output.status.code(),
            stderr: String::from_utf8(output.stderr).unwrap(),
        }
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.dir.join(path)).unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const OMITTED: &str = "pub fn one( n: Int ) { n }\n";

/// Without `--fix`, no file is written, and a lint alone makes the exit code 1. `check` reports
/// nothing for the same project.
#[test]
fn reports_lints_without_writing() {
    let project = Project::new("report", &[("Pome.toml", ""), ("src/main.emel", OMITTED)]);
    let run = project.emela(&["lint"]);
    assert_eq!(run.code, Some(1), "{run:?}");
    assert!(
        run.stderr
            .starts_with("warning[W3003]: public function `one` omits `-> Int`\n"),
        "{run:?}"
    );
    assert!(run.stderr.ends_with("\n1 warning\n"), "{run:?}");
    assert_eq!(project.read("src/main.emel"), OMITTED);

    let run = project.emela(&["check"]);
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
}

/// `--fix` writes the files of the project, does not format them, and exits with 0 when nothing
/// remains.
#[test]
fn fixes_in_place() {
    let project = Project::new(
        "fix",
        &[
            ("Pome.toml", ""),
            ("src/main.emel", OMITTED),
            ("src/clean.emel", "pub fn two() -> Int { 2 }\n"),
        ],
    );
    // A file that does not change is not written to: it need not be writable.
    let clean = project.dir.join("src/clean.emel");
    let before = std::fs::metadata(&clean).unwrap().modified().unwrap();
    let run = project.emela(&["lint", "--fix"]);
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
    assert_eq!(
        project.read("src/main.emel"),
        "pub fn one( n: Int ) -> Int { n }\n"
    );
    assert_eq!(
        std::fs::metadata(&clean).unwrap().modified().unwrap(),
        before
    );
    let run = project.emela(&["lint", "."]);
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
}

/// `[cmd.lint]`: 1 for an error, 2 for an argument error; the experimental flags are those of
/// `check`.
#[test]
fn exit_codes_and_flags() {
    let project = Project::new(
        "codes",
        &[
            ("app/Pome.toml", ""),
            ("app/src/main.emel", "fn f() -> Int { \"one\" }\n"),
            ("one.emel", "pub fn one() -> Int { 1 }\n"),
        ],
    );
    let run = project.emela(&["lint", "app"]);
    assert_eq!(run.code, Some(1), "{run:?}");
    assert!(run.stderr.starts_with("error[E3001]"), "{run:?}");
    assert_eq!(project.emela(&["lint", "one.emel"]).code, Some(0));
    assert_eq!(project.emela(&["lint", "missing"]).code, Some(1));
    assert_eq!(project.emela(&["lint", "--fxi"]).code, Some(2));
    let run = project.emela(&["lint", "one.emel", "--experimental-from-the-future"]);
    assert_eq!(run.code, Some(1), "{run:?}");
    assert!(run.stderr.starts_with("warning[W2304]"), "{run:?}");
}
