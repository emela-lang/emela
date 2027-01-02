//! `emela compiler` run as a process (`[cmd.compiler]`): the answers a build tool reads, that the
//! output is the one `emela build` and `emela test` make, and the results that a program written by
//! `emit --tests` writes (`[cmd.test.events]`).
//!
//! The commands run with no program on PATH, so a stage that starts one fails. The tests that run
//! the output skip native without a C compiler and WASM without wasmtime, with a message.
//!
//! The run on Bun in `.github/workflows/ci-rust.yml` leaves out this module, except the tests whose
//! names begin with `js_`. Give a test that runs the JS output such a name.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

const MAIN: &str = "import Std.Console.{Console}
import Std.Platform.{Platform}

fn main() {
  with Platform() {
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

/// Runs `emela` with no program on PATH and no cache of Pomes.
fn emela(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_emela"))
        .args(args)
        .current_dir(cwd)
        .env("PATH", "")
        .env_remove("EMELA_CC")
        // Not read, and not an error (`[cmd.compiler]`).
        .env("EMELA_CC_ARGS", "--no-such-flag")
        .env("EMELA_POMEPROXY", "off")
        .env("EMELA_POME_CACHE", cwd.join("no-cache"))
        .env("NO_COLOR", "1")
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// The answer of `emela compiler <args>`, after checking that it agrees with the exit code and
/// that nothing is written to standard error.
fn ask(cwd: &Path, args: &[&str]) -> Value {
    let output = emela(cwd, &[&["compiler"], args].concat());
    assert_eq!(text(&output.stderr), "");
    let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(answer["api"], 1);
    assert_eq!(
        output.status.code(),
        Some(if answer["ok"] == true { 0 } else { 1 })
    );
    answer
}

/// [`ask`] for a request without errors.
fn ask_ok(cwd: &Path, args: &[&str]) -> Value {
    let answer = ask(cwd, args);
    assert_eq!(answer["ok"], true, "{}", answer["rendered"]);
    answer
}

fn canonical(path: &Path) -> String {
    path.canonicalize().unwrap().to_str().unwrap().to_owned()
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

/// What `inputs` promises: while this stays the same, so does the answer.
fn state(answer: &Value) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let paths = |key: &str| -> Vec<PathBuf> {
        serde_json::from_value(answer["inputs"][key].clone()).unwrap()
    };
    let files = paths("files").into_iter().map(|path| {
        assert!(!path.is_dir(), "{} is a directory", path.display());
        let contents = std::fs::read(&path).ok();
        (path, contents)
    });
    let dirs = paths("dirs").into_iter().map(|path| {
        let names = std::fs::read_dir(&path).ok().map(|entries| {
            let mut names: Vec<OsString> = entries.map(|e| e.unwrap().file_name()).collect();
            names.sort();
            format!("{names:?}").into_bytes()
        });
        (path, names)
    });
    files.chain(dirs).collect()
}

/// `emit` writes the files of `build`, and `emit --tests` those of `test`, on every target.
#[test]
fn emit_writes_what_build_and_test_write() {
    let dir = project(&[("Pome.toml", ""), ("src/main.emel", MAIN)]);
    for target in ["js", "native", "wasm"] {
        for tests in [false, true] {
            let args = ["emit", "--target", target, "--out-dir", "api", "--tests"];
            let answer = ask_ok(dir.path(), &args[..if tests { 6 } else { 5 }]);
            let output = &answer["output"];
            assert_eq!(output["target"], target);
            assert_eq!(output["dir"], canonical(&dir.path().join("api")));
            // With no program on PATH, the command writes its files and fails after them.
            let command = if tests { "test" } else { "build" };
            emela(
                dir.path(),
                &[command, "--target", target, "--out-dir", "command"],
            );
            let files = tree(&dir.path().join("api"));
            assert!(
                files == tree(&dir.path().join("command")),
                "{target} {tests}"
            );
            let mut named: Vec<PathBuf> = serde_json::from_value(output["files"].clone()).unwrap();
            named.sort();
            assert_eq!(named, files.keys().cloned().collect::<Vec<_>>());
            let entry = match (target, tests) {
                ("js", false) => json!("main.mjs"),
                ("js", true) => json!("emela_test.mjs"),
                ("wasm", _) => json!("main.wasm"),
                _ => Value::Null,
            };
            assert_eq!(output["entry"], entry);
            assert_eq!(output["packages"].is_null(), target != "js");
            assert_eq!(output["cc"].is_null(), target != "native");
            assert_eq!(output["wasmtime"].is_null(), target != "wasm");
            assert_eq!(output["tests"].is_null(), !tests);
            assert_eq!(output["http_service"], false);
            for out in ["api", "command"] {
                std::fs::remove_dir_all(dir.path().join(out)).unwrap();
            }
        }
    }
}

/// The default output directories are those of `build` and `test`.
#[test]
fn the_default_output_directories() {
    let dir = project(&[("Pome.toml", ""), ("src/main.emel", MAIN)]);
    let base = PathBuf::from(canonical(dir.path()));
    for (args, out) in [
        (&["emit"][..], "js"),
        (&["emit", "--target", "native"], "native"),
        (&["emit", "--tests"], "test"),
        (&["emit", "--tests", "--target", "wasm"], "test-wasm"),
    ] {
        let answer = ask_ok(dir.path(), args);
        let out = base.join("target/emela").join(out);
        assert_eq!(answer["output"]["dir"], out.to_str().unwrap());
    }
}

#[test]
fn emit_tests_names_the_tests() {
    let dir = project(&[("Pome.toml", ""), ("src/main.emel", MAIN)]);
    let answer = ask_ok(dir.path(), &["emit", "--tests"]);
    assert_eq!(
        answer["output"]["tests"],
        json!({ "names": ["one", "two"], "filtered_out": 0, "event_prefix": "\u{1e}emela-test " })
    );
    let answer = ask_ok(dir.path(), &["emit", "--tests", "--filter", "two"]);
    let tests = &answer["output"]["tests"];
    assert_eq!(tests["names"], json!(["two"]));
    assert_eq!(tests["filtered_out"], 1);
}

/// Errors in the command-line arguments have no answer.
#[test]
fn argument_errors_are_not_answered() {
    let dir = project(&[("Pome.toml", ""), ("src/main.emel", MAIN)]);
    for args in [
        &["emit", "--filter", "two"][..],
        &["emit", "--tests", "--require-main"],
        &["check", "--target", "js"],
        &["emit", "--no-opt"],
    ] {
        let output = emela(dir.path(), &[&["compiler"], args].concat());
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(text(&output.stdout), "");
        assert_ne!(text(&output.stderr), "");
    }
}

/// `emela` is what `--version` prints, and `project` describes the project.
#[test]
fn the_version_and_the_project() {
    let dir = project(&[("Pome.toml", ""), ("src/main.emel", MAIN), ("one.emel", "")]);
    let answer = ask_ok(dir.path(), &["check"]);
    let version = text(&emela(dir.path(), &["--version"]).stdout);
    assert_eq!(
        version.trim(),
        format!("emela {}", answer["emela"].as_str().unwrap())
    );
    assert_eq!(answer["diagnostics"], json!([]));
    assert_eq!(answer["rendered"], "");
    assert_eq!(answer["output"], Value::Null);
    let base = canonical(dir.path());
    assert_eq!(
        answer["project"],
        json!({
            "base": base,
            "entry": canonical(&dir.path().join("src/main.emel")),
            "library_only": false,
            "single_file": false,
        })
    );
    let single = project(&[("one.emel", MAIN)]);
    let answer = ask_ok(single.path(), &["check", "one.emel"]);
    assert_eq!(answer["project"]["single_file"], true);
}

/// Columns count code points, and `end` is just after the last character. `rendered` is the text
/// of the command whose diagnostics are reported.
#[test]
fn diagnostics_have_positions() {
    let dir = project(&[
        ("Pome.toml", ""),
        ("src/main.emel", "fn main() {\n  dbg(\"日本\" + nope)\n}\n"),
    ]);
    for (request, command) in [
        (&["check"][..], "check"),
        (&["emit"], "build"),
        (&["emit", "--tests"], "test"),
    ] {
        let answer = ask(dir.path(), request);
        assert_eq!(answer["ok"], false);
        assert_eq!(answer["output"], Value::Null);
        assert!(answer["project"].is_object() && answer["inputs"].is_object());
        let diagnostic = answer["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["message"].as_str().unwrap().contains("nope"))
            .unwrap();
        assert_eq!(diagnostic["severity"], "error");
        assert_eq!(
            diagnostic["location"],
            json!({
                "path": canonical(&dir.path().join("src/main.emel")),
                "start": { "line": 2, "column": 14 },
                "end": { "line": 2, "column": 18 },
            })
        );
        let plain = emela(dir.path(), &[command]);
        let rendered = answer["rendered"].as_str().unwrap();
        assert_eq!(rendered, text(&plain.stderr));
        assert!(rendered.contains("src/main.emel:2:14"), "{rendered}");
    }
}

/// `notes` are the lines after `= `, and a location without a position is a whole file.
#[test]
fn notes_and_whole_files() {
    let dir = project(&[
        ("Pome.toml", "[build]\ntarget = \"x\"\n"),
        ("src/main.emel", "fn main() {}\n"),
    ]);
    for request in ["check", "emit"] {
        let answer = ask(dir.path(), &[request]);
        let diagnostic = &answer["diagnostics"][0];
        assert_eq!(diagnostic["code"], "E2302");
        assert_eq!(
            diagnostic["location"],
            json!({
                "path": canonical(&dir.path().join("Pome.toml")),
                "start": null,
                "end": null,
            })
        );
        assert_eq!(diagnostic["labels"], json!([]));
        let notes: Vec<String> = serde_json::from_value(diagnostic["notes"].clone()).unwrap();
        let rendered = answer["rendered"].as_str().unwrap();
        assert!(!notes.is_empty());
        for note in notes {
            assert!(rendered.contains(&format!("   = {note}\n")), "{note}");
        }
        assert!(answer["project"].is_object());
        let (files, _) = inputs(&answer, dir.path());
        assert!(files.contains(&"Pome.toml".to_owned()), "{files:?}");
    }
}

/// The flags of experimental features are taken as by `emela check`: an unknown one is W2304.
#[test]
fn experimental_flags() {
    let dir = project(&[("Pome.toml", ""), ("src/main.emel", MAIN)]);
    for stage in ["check", "emit"] {
        let answer = ask_ok(dir.path(), &[stage, "--experimental-no-such-thing"]);
        assert_eq!(answer["diagnostics"][0]["code"], "W2304");
        assert_eq!(answer["diagnostics"][0]["severity"], "warning");
    }
}

/// `inputs` of an answer, as paths relative to `root` (`/`-separated): (`files`, `dirs`).
fn inputs(answer: &Value, root: &Path) -> (Vec<String>, Vec<String>) {
    let root = root.canonicalize().unwrap();
    let relative = |key: &str| -> Vec<String> {
        let paths: Vec<PathBuf> = serde_json::from_value(answer["inputs"][key].clone()).unwrap();
        paths
            .iter()
            .map(|path| {
                let path = path.strip_prefix(&root).unwrap_or_else(|_| {
                    panic!("{} is not under {}", path.display(), root.display())
                });
                path.to_string_lossy().replace('\\', "/")
            })
            .collect()
    };
    (relative("files"), relative("dirs"))
}

/// The files read and the directories listed, without the modules bundled with the compiler.
/// `check` and `emit --tests` read the test root, and `emit` does not. The project directory is
/// not among them, so that the output does not change them.
#[test]
fn inputs_are_what_was_read() {
    let dir = project(&[
        ("Pome.toml", ""),
        ("src/main.emel", "fn main() {}\n"),
        ("src/util/text.emel", ""),
        ("test/main_test.emel", "@test\nfn t() { assert 1 == 1 }\n"),
    ]);
    let sources = ["Pome.toml", "src/main.emel", "src/util/text.emel"];
    let with_tests = [&sources[..], &["test/main_test.emel"]].concat();
    for (args, files, dirs) in [
        (
            &["check"][..],
            &with_tests[..],
            &["src", "src/util", "test"][..],
        ),
        (&["emit"], &sources, &["src", "src/util"]),
        (
            &["emit", "--tests"],
            &with_tests,
            &["src", "src/util", "test"],
        ),
    ] {
        let answer = ask_ok(dir.path(), args);
        let (found_files, found_dirs) = inputs(&answer, dir.path());
        assert_eq!(found_files, files, "{args:?}");
        assert_eq!(found_dirs, dirs, "{args:?}");
        // Asking again changes nothing.
        let before = state(&answer);
        assert_eq!(ask_ok(dir.path(), args), answer);
        assert_eq!(state(&answer), before);
    }
}

/// A test root that is not there is listed, and adding it is noticed.
#[test]
fn a_missing_test_root_is_an_input() {
    let dir = project(&[("Pome.toml", ""), ("src/main.emel", MAIN)]);
    let answer = ask_ok(dir.path(), &["check"]);
    assert_eq!(inputs(&answer, dir.path()).1, ["src", "test"]);
    let before = state(&answer);
    std::fs::create_dir(dir.path().join("test")).unwrap();
    assert_ne!(state(&answer), before);
}

/// The host files copied to the output, and the directories they are copied from, since a file
/// added there is copied too. A C source compiled where it is counts as well.
#[test]
fn inputs_have_the_host_files() {
    let dir = project(&[
        ("Pome.toml", ""),
        ("src/main.emel", &with_host("./js/host.mjs")),
        ("src/js/host.mjs", "export const f = () => 1;\n"),
        ("src/js/near.mjs", ""),
        (
            "src/host.c",
            "#include \"emela.h\"\nint32_t f(void) { return 1; }\n",
        ),
    ]);
    let answer = ask_ok(dir.path(), &["emit"]);
    let (files, dirs) = inputs(&answer, dir.path());
    assert_eq!(
        files,
        [
            "Pome.toml",
            "src/host.c",
            "src/js/host.mjs",
            "src/js/near.mjs",
            "src/main.emel"
        ]
    );
    assert_eq!(dirs, ["src", "src/js"]);
    for change in ["src/js/added.mjs", "src/js/near.mjs"] {
        let before = state(&answer);
        std::fs::write(dir.path().join(change), "// changed\n").unwrap();
        assert_ne!(state(&answer), before, "{change}");
    }

    let answer = ask_ok(dir.path(), &["emit", "--target", "native"]);
    let (files, _) = inputs(&answer, dir.path());
    assert_eq!(files, ["Pome.toml", "src/host.c", "src/main.emel"]);
    // Not copied, so absolute.
    let sources: Vec<String> =
        serde_json::from_value(answer["output"]["cc"]["sources"].clone()).unwrap();
    assert!(sources.contains(&canonical(&dir.path().join("src/host.c"))));
}

/// A file that `@external` points to and that is not there is an input too: the answer changes
/// when it appears.
#[test]
fn a_missing_host_file_is_an_input() {
    let dir = project(&[("one.emel", &with_host("./host.mjs"))]);
    let answer = ask(dir.path(), &["emit", "one.emel"]);
    assert_eq!(answer["ok"], false);
    assert_eq!(answer["diagnostics"][0]["code"], "E9002");
    // The files also have the `Pome.toml` looked for in the directory and those above it.
    let host = PathBuf::from(canonical(dir.path())).join("host.mjs");
    let before = state(&answer);
    assert!(before.contains(&(host, None)), "{before:?}");
    std::fs::write(dir.path().join("host.mjs"), "export const f = () => 1;\n").unwrap();
    ask_ok(dir.path(), &["emit", "one.emel"]);
}

/// A dependency in a directory (`[replace]`) is listed by the path it resolves to.
#[test]
fn inputs_have_a_replaced_dependency() {
    let manifest = |name: &str, more: &str| {
        format!(
            "[pome]\nname = \"example.com/{name}\"\nversion = \"0.1.0\"\nemela = \"0.1.0\"\n{more}"
        )
    };
    let root = project(&[
        (
            "app/Pome.toml",
            &manifest(
                "app",
                "\n[dependencies]\n\"example.com/dep\" = \"v0.1.0\"\n\n[replace]\n\"example.com/dep\" = { path = \"../dep\" }\n",
            ),
        ),
        (
            "app/src/main.emel",
            "import Dep\n\nfn main() { _ = Dep.f() }\n",
        ),
        ("dep/Pome.toml", &manifest("dep", "")),
        ("dep/src/lib.emel", "pub fn f() -> Int { 1 }\n"),
    ]);
    let app = root.path().join("app");
    let install = emela(&app, &["pome", "install"]);
    assert!(
        install.status.success(),
        "{}",
        String::from_utf8_lossy(&install.stderr)
    );
    let answer = ask_ok(&app, &["check"]);
    let (files, dirs) = inputs(&answer, root.path());
    for file in [
        "app/Pome.lock",
        "app/Pome.toml",
        "dep/Pome.toml",
        "dep/src/lib.emel",
    ] {
        assert!(files.contains(&file.to_owned()), "{file} in {files:?}");
    }
    assert!(dirs.contains(&"dep/src".to_owned()), "{dirs:?}");
    for change in ["app/Pome.toml", "dep/src/lib.emel", "dep/src/added.emel"] {
        let before = state(&answer);
        std::fs::write(root.path().join(change), "# changed\n").unwrap();
        assert_ne!(state(&answer), before, "{change}");
    }
}

/// A dependency that could not be fetched may be fetched next time, so there are no inputs.
#[test]
fn a_failed_fetch_has_no_inputs() {
    let manifest = "[pome]\nname = \"example.com/app\"\nversion = \"0.1.0\"\nemela = \"0.1.0\"\n\n[dependencies]\n\"example.com/dep\" = \"v0.1.0\"\n";
    let dir = project(&[("Pome.toml", manifest), ("src/main.emel", "fn main() {}\n")]);
    // Without a lock, the answer depends only on files.
    let answer = ask(dir.path(), &["check"]);
    assert_eq!(answer["ok"], false);
    let (files, _) = inputs(&answer, dir.path());
    assert!(files.contains(&"Pome.lock".to_owned()), "{files:?}");

    let hash = format!("h1:{}=", "A".repeat(43));
    std::fs::write(
        dir.path().join("Pome.lock"),
        format!(
            "version = 1\n\n[[pome]]\npath = \"example.com/dep\"\nversion = \"v0.1.0\"\ncommit = \"{}\"\nhash = \"{hash}\"\nmanifest = \"{hash}\"\n",
            "0".repeat(40)
        ),
    )
    .unwrap();
    let answer = ask(dir.path(), &["check"]);
    assert_eq!(answer["ok"], false);
    assert_eq!(answer["inputs"], Value::Null, "{}", answer["rendered"]);
    assert_eq!(answer["project"]["base"], canonical(dir.path()));
    let plain = emela(dir.path(), &["check"]);
    assert_eq!(answer["rendered"], text(&plain.stderr));
}

/// A file that exists and cannot be read, and output that cannot be written, are not decided by
/// the contents of files.
#[cfg(unix)]
#[test]
fn what_permissions_decide_has_no_inputs() {
    use std::os::unix::fs::PermissionsExt;

    let dir = project(&[
        ("Pome.toml", ""),
        ("src/main.emel", MAIN),
        ("out/main.mjs/in-the-way", ""),
        ("work/keep", ""),
    ]);
    // `rendered` has the path as `build` shows it, and `location` is absolute.
    let work = dir.path().join("work");
    let answer = ask(&work, &["emit", "..", "--out-dir", "../out"]);
    let diagnostic = &answer["diagnostics"][0];
    assert_eq!(diagnostic["code"], "E9003");
    assert_eq!(
        diagnostic["location"]["path"],
        canonical(&dir.path().join("out/main.mjs"))
    );
    assert_eq!(answer["inputs"], Value::Null);
    let plain = emela(&work, &["build", "..", "--out-dir", "../out"]);
    assert_eq!(answer["rendered"], text(&plain.stderr));

    let main = dir.path().join("src/main.emel");
    std::fs::set_permissions(&main, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&main).is_ok() {
        eprintln!("skipping the unreadable file: permissions do not apply to this user");
        return;
    }
    let answer = ask(dir.path(), &["check"]);
    assert_eq!(answer["diagnostics"][0]["code"], "E9002");
    assert_eq!(answer["inputs"], Value::Null);
}

/// Contents that are not UTF-8 were read, so they are an input.
#[test]
fn a_file_that_is_not_text_is_an_input() {
    let dir = project(&[("Pome.toml", "")]);
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/main.emel"), b"\xff\xfe").unwrap();
    let answer = ask(dir.path(), &["check"]);
    assert_eq!(answer["ok"], false);
    let (files, _) = inputs(&answer, dir.path());
    assert!(files.contains(&"src/main.emel".to_owned()), "{files:?}");
}

/// A library has no output but tests, and `--require-main` reports an entry without `main`.
#[test]
fn an_entry_without_main() {
    let library = project(&[
        ("Pome.toml", ""),
        ("src/lib.emel", "pub fn f() {}\n\n@test\nfn t() { f() }\n"),
    ]);
    let answer = ask_ok(library.path(), &["emit"]);
    assert_eq!(answer["project"]["library_only"], true);
    assert_eq!(answer["output"], Value::Null);
    assert!(!library.path().join("target").exists());
    let answer = ask(library.path(), &["emit", "--require-main"]);
    assert_eq!(answer["diagnostics"][0]["code"], "E2009");
    let answer = ask_ok(library.path(), &["emit", "--tests"]);
    assert_eq!(answer["output"]["tests"]["names"], json!(["t"]));
}

/// A path that does not exist may become a file or a directory.
#[test]
fn a_path_that_does_not_exist() {
    let dir = project(&[]);
    for request in ["check", "emit"] {
        let answer = ask(dir.path(), &[request, "missing"]);
        assert_eq!(answer["ok"], false);
        assert_eq!(answer["diagnostics"][0]["code"], "E9001");
        assert_eq!(answer["project"], Value::Null);
        assert_eq!(
            inputs(&answer, dir.path()),
            (vec!["missing".to_owned()], vec!["missing".to_owned()])
        );
    }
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
    assert_eq!(answer["rendered"], text(&built.stderr));
    let (files, _) = inputs(&answer, dir.path());
    assert!(files.contains(&"Pome.toml".to_owned()), "{files:?}");
}

/// `emit` reports what `build` does and `check` does not: an external function without the
/// target.
#[test]
fn emit_reports_the_errors_of_build() {
    let js_only = with_host("node:os").replace("@external(c, \"./host.c\", \"f\")\n", "");
    let dir = project(&[("Pome.toml", ""), ("src/main.emel", &js_only)]);
    ask_ok(dir.path(), &["check"]);
    let answer = ask(dir.path(), &["emit", "--target", "native"]);
    assert_eq!(answer["diagnostics"][0]["code"], "E5001");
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

/// The packages of `@external` and of the host files that the output imports. A file that is only
/// copied does not count.
#[test]
fn packages_are_named() {
    let dir = project(&[
        ("Pome.toml", ""),
        ("src/main.emel", &with_host("some-package/deep")),
    ]);
    let answer = ask_ok(dir.path(), &["emit"]);
    assert_eq!(answer["output"]["packages"], json!(["some-package"]));

    let dir = project(&[
        ("Pome.toml", ""),
        ("src/main.emel", &with_host("./js/host.mjs")),
        (
            "src/js/host.mjs",
            "import fs from 'node:fs';\nimport { g } from './g.mjs';\nexport const f = () => g;\n",
        ),
        ("src/js/g.mjs", "export { g } from '@scope/g';\n"),
        ("src/js/near.mjs", "import 'unused';\n"),
    ]);
    let answer = ask_ok(dir.path(), &["emit"]);
    assert_eq!(answer["output"]["packages"], json!(["@scope/g"]));
}

/// An HTTP service is started from `serve.mjs`, and with `wasmtime serve`; its tests are not.
#[test]
fn an_http_service() {
    let dir = project(&[
        ("Pome.toml", ""),
        (
            "src/main.emel",
            "import Std.Http\nimport Std.Http.Request.{Request}\nimport Std.Http.Response.{Response}\n\n@entry(Http.serve)\npub fn app(request: Request) -> Response {\n  Response.new(200, request.url)\n}\n\n@test\nfn t() { assert 1 == 1 }\n",
        ),
    ]);
    let answer = ask_ok(dir.path(), &["emit", "--require-main"]);
    assert_eq!(answer["output"]["http_service"], true);
    assert_eq!(answer["output"]["entry"], "serve.mjs");
    let answer = ask_ok(dir.path(), &["emit", "--target", "wasm"]);
    assert_eq!(answer["output"]["http_service"], true);
    assert_eq!(
        answer["output"]["wasmtime"]["args"],
        json!(["serve", "-S", "p3=y,cli=y,inherit-env=y"])
    );
    let answer = ask_ok(dir.path(), &["emit", "--target", "wasm", "--tests"]);
    assert_eq!(answer["output"]["wasmtime"]["args"][0], "run");
}

/// Runs the output of an answer as a build tool does, only from what the answer says. `None` when
/// this machine does not have the program that the target needs.
fn run_output(cwd: &Path, output: &Value) -> Option<Output> {
    let list = |value: &Value| -> Vec<String> { serde_json::from_value(value.clone()).unwrap() };
    let dir = Path::new(output["dir"].as_str().unwrap());
    let starts = |program: &Path| {
        let ok = Command::new(program)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success());
        if !ok {
            eprintln!("skipping: cannot start `{}`", program.display());
        }
        ok
    };
    let mut command = match output["target"].as_str().unwrap() {
        "js" => {
            let host = std::env::var_os("EMELA_JS_HOST").unwrap_or("node".into());
            let mut command = Command::new(host);
            command.arg(dir.join(output["entry"].as_str().unwrap()));
            command
        }
        "native" => {
            let cc = emela_driver::cc_command().0;
            if !starts(&cc) {
                return None;
            }
            let executable = output["cc"]["executable"].as_str().unwrap();
            let built = Command::new(cc)
                .args(list(&output["cc"]["flags"]))
                .args(["-o", executable])
                .args(list(&output["cc"]["sources"]))
                .args(list(&output["cc"]["libs"]))
                .current_dir(dir)
                .output()
                .unwrap();
            assert!(built.status.success(), "{}", text(&built.stderr));
            Command::new(dir.join(executable))
        }
        _ => {
            let wasmtime = emela_driver::wasmtime_program();
            if !starts(&wasmtime) {
                return None;
            }
            let mut command = Command::new(wasmtime);
            command
                .args(list(&output["wasmtime"]["args"]))
                .arg(dir.join(output["entry"].as_str().unwrap()));
            command
        }
    };
    let output = command
        .current_dir(cwd)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    Some(output)
}

/// The output runs with what the answer says, on every target.
fn runs(target: &str) {
    let dir = project(&[("Pome.toml", ""), ("src/main.emel", MAIN)]);
    let answer = ask_ok(dir.path(), &["emit", "--target", target]);
    if let Some(ran) = run_output(dir.path(), &answer["output"]) {
        assert_eq!(text(&ran.stdout), "hi\n", "{}", text(&ran.stderr));
        assert_eq!(ran.status.code(), Some(0));
    }
}

const TESTS: &str = "import Std.Process.{Process, Stdout}

error Broken

@test
fn passes() { assert 1 == 1 }

@test
fn writes_no_newline() {
  with Process() {
    stdout <- Stdout
    stdout.print(\"no newline\")
  }
}

@test
fn fails_an_assert() {
  assert 1 == 2
}

@test
fn fails_with_an_error() -> () fails Broken {
  fail Broken
}

@test
fn passes_after() { assert 2 == 2 }
";

/// The result lines of `[cmd.test.events]`: each starts at `event_prefix`, wherever it is in a
/// line, and `done` comes last. The exit code is 0 although tests failed.
fn writes_results(target: &str) {
    let dir = project(&[("Pome.toml", ""), ("src/main.emel", TESTS)]);
    let answer = ask_ok(dir.path(), &["emit", "--tests", "--target", target]);
    let output = &answer["output"];
    let Some(ran) = run_output(dir.path(), output) else {
        return;
    };
    assert_eq!(ran.status.code(), Some(0), "{}", text(&ran.stderr));
    let prefix = output["tests"]["event_prefix"].as_str().unwrap();
    let mut events: Vec<Value> = Vec::new();
    let mut written = String::new();
    for line in text(&ran.stdout).lines() {
        match line.split_once(prefix) {
            Some((before, event)) => {
                written.push_str(before);
                events.push(serde_json::from_str(event).unwrap());
            }
            None => written.push_str(line),
        }
    }
    assert_eq!(written, "no newline");
    assert_eq!(events.pop(), Some(json!({ "event": "done" })));
    let names: Vec<_> = events.iter().map(|e| e["name"].clone()).collect();
    assert_eq!(Value::from(names), output["tests"]["names"]);
    let ok = |name: &str| json!({ "event": "result", "name": name, "outcome": "ok" });
    assert_eq!(events[0], ok("passes"));
    assert_eq!(events[1], ok("writes_no_newline"));
    assert_eq!(events[2]["outcome"], "defect");
    assert_eq!(events[2]["location"], "src/main.emel:18:3");
    assert!(
        events[2]["message"]
            .as_str()
            .unwrap()
            .starts_with("assertion failed: 1 == 2"),
        "{}",
        events[2]
    );
    assert_eq!(
        events[3],
        json!({
            "event": "result",
            "name": "fails_with_an_error",
            "outcome": "error",
            "message": "Broken",
        })
    );
    assert_eq!(events[4], ok("passes_after"));
}

#[test]
fn js_output_runs() {
    runs("js");
    writes_results("js");
}

#[test]
fn native_output_runs() {
    runs("native");
    writes_results("native");
}

#[test]
fn wasm_output_runs() {
    runs("wasm");
    writes_results("wasm");
}

/// When a test ends the program, the results before it were written and `done` is missing.
fn an_early_exit_has_no_done(target: &str) {
    let source = "@external(js, \"./exit.mjs\", \"quit\")\n@external(c, \"./exit.c\", \"quit\")\n\
                  fn quit() -> Int\n\neffect Host { fn quit() -> Int }\n\
                  handler Native: Host { fn quit() { quit() } }\n\n\
                  @test\nfn first() { assert 1 == 1 }\n\n\
                  @test\nfn quits() {\n  with Native {\n    host <- Host\n    _ = host.quit()\n  }\n}\n\n\
                  @test\nfn third() { assert 1 == 1 }\n";
    let dir = project(&[
        ("Pome.toml", ""),
        ("src/main.emel", source),
        (
            "src/exit.mjs",
            "export function quit() { process.exit(0); }\n",
        ),
        (
            "src/exit.c",
            "#include \"emela.h\"\n#include <stdlib.h>\nint32_t quit(void) { _Exit(0); }\n",
        ),
    ]);
    let answer = ask_ok(dir.path(), &["emit", "--tests", "--target", target]);
    let output = &answer["output"];
    assert_eq!(output["tests"]["names"], json!(["first", "quits", "third"]));
    let Some(ran) = run_output(dir.path(), output) else {
        return;
    };
    assert_eq!(ran.status.code(), Some(0));
    assert_eq!(
        text(&ran.stdout),
        format!(
            "{}{{\"event\":\"result\",\"name\":\"first\",\"outcome\":\"ok\"}}\n",
            output["tests"]["event_prefix"].as_str().unwrap()
        ),
        "{target}"
    );
}

#[test]
fn js_early_exit_has_no_done() {
    an_early_exit_has_no_done("js");
}

#[test]
fn native_early_exit_has_no_done() {
    an_early_exit_has_no_done("native");
}
