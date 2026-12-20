//! `emela compiler` run as a process: the answers a build tool reads, and that the output is the
//! one `emela build` and `emela test` make.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};

const MAIN: &str = "import Std.Console.{Console}
import Std.Platform.{Platform}

fn main() {
  with Platform {
    console <- Console
    console.print_line(\"hi\")
  }
}

@test
fn one() { assert 1 == 1 }

@test
fn two() { assert 2 == 2 }
";

fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

/// Runs `emela` with no program on PATH, so a stage that starts one fails.
fn emela(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_emela"))
        .args(args)
        .current_dir(cwd)
        .env("PATH", "")
        .env_remove("EMELA_CC")
        .env("NO_COLOR", "1")
        .output()
        .unwrap()
}

/// The answer of `emela compiler <args>`, after checking that it agrees with the exit code and
/// that nothing is written to standard error.
fn ask(cwd: &Path, args: &[&str]) -> Value {
    let output = emela(cwd, &[&["compiler"], args].concat());
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(answer["api"], 2);
    assert_eq!(
        output.status.code(),
        Some(if answer["ok"] == true { 0 } else { 1 })
    );
    answer
}

/// The files under `dir`, by relative path.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, files);
            } else {
                let name = path.strip_prefix(root).unwrap().to_owned();
                files.insert(name, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(dir, dir, &mut files);
    files
}

#[test]
fn emit_writes_what_build_writes() {
    let dir = project(&[("Pome.toml", ""), ("src/main.emel", MAIN)]);
    for target in ["js", "native", "wasm"] {
        let answer = ask(
            dir.path(),
            &["emit", "--target", target, "--out-dir", "api"],
        );
        let output = &answer["output"];
        assert_eq!(output["target"], target);
        assert_eq!(output["dir"], "api");
        // With no C compiler, `build --target native` leaves the C sources and fails.
        emela(
            dir.path(),
            &["build", "--target", target, "--out-dir", "build"],
        );
        let files = tree(&dir.path().join("api"));
        assert!(files == tree(&dir.path().join("build")), "{target}");
        let mut named: Vec<PathBuf> = serde_json::from_value(output["files"].clone()).unwrap();
        named.sort();
        assert_eq!(named, files.keys().cloned().collect::<Vec<_>>());
        assert!(named.iter().any(|f| output["entry"] == json!(f)));
        assert_eq!(output["cc"].is_null(), target != "native");
        for out in ["api", "build"] {
            std::fs::remove_dir_all(dir.path().join(out)).unwrap();
        }
    }
}

#[test]
fn emit_tests_names_the_tests() {
    let dir = project(&[("Pome.toml", ""), ("src/main.emel", MAIN)]);
    let answer = ask(dir.path(), &["emit", "--tests", "--filter", "two"]);
    let tests = &answer["output"]["tests"];
    assert_eq!(tests["names"], json!(["two"]));
    assert_eq!(tests["filtered_out"], 1);
    assert_eq!(answer["output"]["entry"], "emela_test.mjs");
}

#[test]
fn diagnostics_have_positions() {
    let dir = project(&[
        ("Pome.toml", ""),
        ("src/main.emel", "fn main() {\n  nope\n}\n"),
    ]);
    for request in ["check", "emit"] {
        let answer = ask(dir.path(), &[request]);
        assert_eq!(answer["ok"], false);
        assert_eq!(answer["output"], Value::Null);
        let diagnostic = &answer["diagnostics"][0];
        assert_eq!(diagnostic["severity"], "error");
        assert_eq!(
            diagnostic["location"]["start"],
            json!({ "line": 2, "column": 3 })
        );
        assert_eq!(
            diagnostic["location"]["end"],
            json!({ "line": 2, "column": 7 })
        );
        let plain = emela(dir.path(), &["check"]);
        assert_eq!(answer["rendered"], String::from_utf8(plain.stderr).unwrap());
    }
}

#[test]
fn sources_are_the_files_of_the_program() {
    let dir = project(&[
        ("Pome.toml", ""),
        ("src/main.emel", "fn main() {}\n"),
        ("src/util/text.emel", ""),
    ]);
    let answer = ask(dir.path(), &["check"]);
    let mut sources: Vec<PathBuf> = serde_json::from_value(answer["sources"].clone()).unwrap();
    sources.sort();
    let src = dir.path().canonicalize().unwrap().join("src");
    assert_eq!(answer["ok"], true);
    assert_eq!(sources, [src.join("main.emel"), src.join("util/text.emel")]);
}

/// A library has no output, and `--require-main` reports an entry without `main`.
#[test]
fn an_entry_without_main() {
    let library = project(&[("Pome.toml", ""), ("src/lib.emel", "pub fn f() {}\n")]);
    let answer = ask(library.path(), &["emit"]);
    assert_eq!(answer["ok"], true);
    assert_eq!(answer["project"]["library_only"], true);
    assert_eq!(answer["output"], Value::Null);
    let answer = ask(library.path(), &["emit", "--require-main"]);
    assert_eq!(answer["diagnostics"][0]["code"], "E2009");
}

/// What fails before there is a project is answered too.
#[test]
fn a_request_without_a_project_is_answered() {
    let dir = project(&[]);
    let answer = ask(dir.path(), &["check", "missing"]);
    assert_eq!(answer["ok"], false);
    assert_eq!(answer["project"], Value::Null);
    let dir = project(&[
        ("Pome.toml", "[build]\ntarget = \"x\"\n"),
        ("src/main.emel", "fn main() {}\n"),
    ]);
    assert_eq!(
        ask(dir.path(), &["emit"])["diagnostics"][0]["code"],
        "E2302"
    );
}

/// `rendered` is what the other commands print, for a broken manifest as well.
#[test]
fn a_broken_manifest_is_shown_as_by_build() {
    let dir = project(&[
        ("Pome.toml", "[pome\n"),
        ("src/main.emel", "fn main() {}\n"),
    ]);
    let built = emela(dir.path(), &["build"]);
    let answer = ask(dir.path(), &["emit"]);
    assert_eq!(answer["ok"], false);
    assert_eq!(
        answer["rendered"].as_str().unwrap(),
        String::from_utf8(built.stderr).unwrap()
    );
}

/// The digest stays while the output does, and changes with it.
#[test]
fn the_digest_is_of_the_output() {
    let dir = project(&[("Pome.toml", ""), ("src/main.emel", MAIN)]);
    let digest = |out: &str| {
        let answer = ask(
            dir.path(),
            &["emit", "--target", "native", "--out-dir", out],
        );
        answer["output"]["digest"].as_str().unwrap().to_owned()
    };
    let first = digest("a");
    assert_eq!(digest("b"), first);
    let changed = MAIN.replace("\"hi\"", "\"ho\"");
    std::fs::write(dir.path().join("src/main.emel"), changed).unwrap();
    assert_ne!(digest("a"), first);
}

/// `main` calls `f`, which the host has in `js` and in `./host.c`.
fn with_host(js: &str) -> String {
    format!(
        "@external(js, \"{js}\", \"f\")\n@external(c, \"./host.c\", \"f\")\n\
         fn f() -> Int\n\neffect Host {{ fn get() -> Int }}\n\
         handler Native: Host {{ fn get() {{ f() }} }}\n\n\
         fn main() {{\n  with Native {{\n    host <- Host\n    _ = host.get()\n  }}\n}}\n"
    )
}

/// A host file may read any file, so the output alone does not tell what a tool reads.
#[test]
fn a_program_with_host_files_has_no_digest() {
    let dir = project(&[
        ("Pome.toml", ""),
        ("src/main.emel", &with_host("./host.mjs")),
        ("src/host.mjs", "export const f = () => 1;\n"),
        (
            "src/host.c",
            "#include \"emela.h\"\nint32_t f(void) { return 1; }\n",
        ),
    ]);
    for target in ["js", "native"] {
        let answer = ask(dir.path(), &["emit", "--target", target]);
        assert_eq!(answer["ok"], true, "{}", answer["rendered"]);
        assert_eq!(answer["output"]["digest"], Value::Null, "{target}");
        assert_eq!(answer["output"]["packages"], json!([]), "{target}");
    }
}

/// A package is named, so that a tool can tell where it is.
#[test]
fn packages_are_named() {
    let dir = project(&[
        ("Pome.toml", ""),
        ("src/main.emel", &with_host("some-package")),
        ("src/host.c", ""),
    ]);
    let answer = ask(dir.path(), &["emit", "--target", "js"]);
    assert_eq!(answer["ok"], true, "{}", answer["rendered"]);
    assert_eq!(answer["output"]["packages"], json!(["some-package"]));
    assert!(answer["output"]["digest"].is_string());
}
