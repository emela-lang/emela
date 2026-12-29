//! `EMELA_LIB_DIR` in the commands (`[cmd.lib-dir]`), run as processes: which commands read the
//! directory, and what they do when a file of it is missing. What is read from it is tested in
//! emela-driver's tests/project/lib_dir.rs.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Uses a function that only the directory of [`Fixture`] has in core.
const MAIN: &str = "import Std.Console.{Console, SystemConsole}

fn main() {
  with SystemConsole {
    console <- Console
    console.print_line(\"answer #{Option.answer()}\")
  }
}

@test
fn t() { assert Option.answer() == 42 }
";

/// A project in `app/`, and in `lib/` a copy of the sources of core and std with a function added
/// to core and the output of Console on JS changed.
struct Fixture(tempfile::TempDir);

impl Fixture {
    fn new() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("../emela-core/lib");
        copy(&bundled, &dir.path().join("lib"));
        let fixture = Fixture(dir);
        std::fs::create_dir_all(fixture.path("app/src")).unwrap();
        std::fs::write(fixture.path("app/Pome.toml"), "").unwrap();
        std::fs::write(fixture.path("app/src/main.emel"), MAIN).unwrap();
        let option = fixture.path("lib/core/option.emel");
        let text = std::fs::read_to_string(&option).unwrap();
        std::fs::write(&option, text + "\npub fn answer() -> Int { 42 }\n").unwrap();
        std::fs::write(
            fixture.path("lib/std/console.mjs"),
            "export const printLine = (text) => console.log(`lib: ${text}`);\n\
             export const printErrorLine = (text) => console.error(text);\n",
        )
        .unwrap();
        fixture
    }

    fn path(&self, path: &str) -> PathBuf {
        self.0.path().join(path)
    }

    /// Runs `emela` in `app/`.
    fn emela(&self, lib_dir: Option<&str>, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_emela"));
        command
            .args(args)
            .current_dir(self.path("app"))
            .env("NO_COLOR", "1")
            .env_remove("EMELA_LIB_DIR")
            .stdin(Stdio::null());
        if let Some(dir) = lib_dir {
            command.env("EMELA_LIB_DIR", dir);
        }
        command.output().unwrap()
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let to = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy(&path, &to);
        } else {
            std::fs::write(to, std::fs::read(&path).unwrap()).unwrap();
        }
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

/// A relative path is resolved against the current directory, and no command warns that the
/// variable is set. Empty is the same as not set.
#[test]
fn check_reads_the_directory() {
    let fixture = Fixture::new();
    let absolute = fixture.path("lib");
    for dir in ["../lib", absolute.to_str().unwrap()] {
        let output = fixture.emela(Some(dir), &["check"]);
        assert_eq!(stderr(&output), "", "{dir}");
        assert_eq!(output.status.code(), Some(0), "{dir}");
    }
    for dir in [None, Some("")] {
        let output = fixture.emela(dir, &["check"]);
        assert!(stderr(&output).contains("answer"), "{}", stderr(&output));
        assert_eq!(output.status.code(), Some(1), "{dir:?}");
    }
}

#[test]
fn build_run_and_test_read_the_directory() {
    let fixture = Fixture::new();
    let output = fixture.emela(Some("../lib"), &["build"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let host = fixture.path("app/target/emela/js/emela_core/std/console.mjs");
    assert!(std::fs::read_to_string(host).unwrap().contains("lib: "));

    let output = fixture.emela(Some("../lib"), &["run"]);
    assert_eq!(stdout(&output), "lib: answer 42\n", "{}", stderr(&output));
    assert_eq!(output.status.code(), Some(0));

    let output = fixture.emela(Some("../lib"), &["test"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
}

/// `emela lint --fix` writes no file of the directory.
#[test]
fn lint_reads_the_directory() {
    let fixture = Fixture::new();
    let option = fixture.path("lib/core/option.emel");
    let before = std::fs::read_to_string(&option).unwrap();
    for args in [&["lint"][..], &["lint", "--fix"]] {
        let output = fixture.emela(Some("../lib"), args);
        let text = stderr(&output);
        assert!(!text.contains("error"), "{args:?}: {text}");
        assert!(!text.contains("option.emel"), "{args:?}: {text}");
    }
    assert_eq!(std::fs::read_to_string(&option).unwrap(), before);
}

#[test]
fn doc_std_reads_the_directory() {
    let fixture = Fixture::new();
    let output = fixture.emela(Some("../lib"), &["doc", "--std", "--format", "md"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let page = fixture.path("app/target/emela/doc/Option.md");
    assert!(std::fs::read_to_string(page).unwrap().contains("answer"));
}

#[test]
fn the_version_is_the_same() {
    let fixture = Fixture::new();
    let version = |dir| stdout(&fixture.emela(dir, &["--version"]));
    assert_eq!(version(Some("../lib")), version(None));
}

/// Every command that reads core stops, the language server included.
#[test]
fn a_missing_file_stops_the_command() {
    let fixture = Fixture::new();
    std::fs::remove_file(fixture.path("lib/core/list.emel")).unwrap();
    std::fs::remove_file(fixture.path("lib/std/clock.mjs")).unwrap();
    for args in [
        &["check"][..],
        &["build"],
        &["run"],
        &["test"],
        &["lint"],
        &["lint", "--fix"],
        &["doc"],
        &["doc", "--std"],
        &["lsp"],
    ] {
        let output = fixture.emela(Some("../lib"), args);
        let text = stderr(&output);
        assert_eq!(text.matches("error[E9001]").count(), 2, "{args:?}: {text}");
        assert!(text.contains("list.emel"), "{args:?}: {text}");
        assert!(text.contains("clock.mjs"), "{args:?}: {text}");
        assert!(text.contains("2 errors"), "{args:?}: {text}");
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert_eq!(stdout(&output), "", "{args:?}");
    }
}

/// `[cmd.compiler]`: the files read from the directory are inputs, and so is one that is missing.
#[test]
fn compiler_lists_the_files_of_the_directory() {
    let fixture = Fixture::new();
    let ask = |dir: Option<&str>| -> serde_json::Value {
        let output = fixture.emela(dir, &["compiler", "check"]);
        assert_eq!(stderr(&output), "");
        serde_json::from_slice(&output.stdout).unwrap()
    };
    // The files of the inputs under the directory, relative to it. The path before the name of the
    // temporary directory may be spelled in more than one way (symbolic links, `\\?\` on Windows).
    let lib = fixture.path("lib");
    let root = lib.parent().unwrap().file_name().unwrap();
    let lib = format!("/{}/lib/", root.to_str().unwrap());
    let files = |answer: &serde_json::Value| -> Vec<String> {
        let files: Vec<PathBuf> =
            serde_json::from_value(answer["inputs"]["files"].clone()).unwrap();
        files
            .iter()
            .map(|file| file.to_str().unwrap().replace('\\', "/"))
            .filter_map(|file| Some(file.split_once(&lib)?.1.to_owned()))
            .collect()
    };
    let answer = ask(Some("../lib"));
    assert_eq!(answer["ok"], true, "{}", answer["rendered"]);
    let read = files(&answer);
    for file in [
        "core/list.emel",
        "rootstock/repr.emel",
        "std/console.emel",
        "std/console.mjs",
        "std/console.c",
    ] {
        assert!(read.iter().any(|f| f == file), "no {file} in {read:?}");
    }
    // A file that is not read is not an input.
    assert!(!read.iter().any(|f| f == "README.md"), "{read:?}");

    std::fs::remove_file(fixture.path("lib/core/list.emel")).unwrap();
    let answer = ask(Some("../lib"));
    assert_eq!(answer["ok"], false);
    assert_eq!(answer["diagnostics"][0]["code"], "E9001");
    assert!(files(&answer).iter().any(|f| f == "core/list.emel"));

    // The files bundled with the compiler are not listed.
    assert_eq!(files(&ask(None)), Vec::<String>::new());
}
