//! Integration tests that run `emela pome` as a process, without the network
//! (`EMELA_POMEPROXY=off`). Resolution and fetching are tested in emela-pome.

use std::path::Path;
use std::process::Command;

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn emela(dir: &Path, args: &[&str]) -> Run {
    let output = Command::new(env!("CARGO_BIN_EXE_emela"))
        .args(args)
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .env("EMELA_POMEPROXY", "off")
        .env("EMELA_POME_CACHE", dir.join(".cache"))
        .output()
        .unwrap();
    Run {
        code: output.status.code(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

fn project(deps: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    let manifest = format!(
        "[pome]\nname = \"github.com/me/app\"\nversion = \"0.1.0\"\nemela = \"0.21.0\"\n\n[dependencies]\n{deps}"
    );
    std::fs::write(dir.path().join("Pome.toml"), manifest).unwrap();
    dir
}

#[test]
fn install_writes_an_empty_lock_without_dependencies() {
    let dir = project("");
    let run = emela(&dir.path().join("src"), &["pome", "install"]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(run.stdout, "Pome.lock is up to date\n");
    let lock = std::fs::read_to_string(dir.path().join("Pome.lock")).unwrap();
    assert_eq!(
        lock,
        "# Written by `emela pome`. Do not edit.\nversion = 1\n"
    );

    let list = emela(dir.path(), &["pome", "list"]);
    assert_eq!(list.stdout, "github.com/me/app\n");
}

#[test]
fn reports_errors_with_exit_code_1() {
    let dir = project("\"github.com/acme/x\" = \"v1.0.0\"\n");
    for (args, message) in [
        (&["pome", "install"][..], "nowhere to get it from"),
        (
            &["pome", "add", "github.com/acme/y@v1.0.0"],
            "nowhere to get it from",
        ),
        (
            &["pome", "add", "github.com/acme/y@v2.0.0"],
            "github.com/acme/y/v2",
        ),
        (
            &["pome", "remove", "github.com/acme/none"],
            "is not in [dependencies]",
        ),
        (&["pome", "list"], "run `emela pome install`"),
        (&["pome", "add", "not a path"], "invalid source path"),
    ] {
        let run = emela(dir.path(), args);
        assert_eq!(run.code, Some(1), "{args:?}");
        assert!(
            run.stderr.starts_with("error: ") && run.stderr.contains(message),
            "{args:?}: {}",
            run.stderr
        );
    }
    // Nothing was written.
    assert!(!dir.path().join("Pome.lock").exists());
}

/// `[module.pome]`: the same Pome in both tables is E2308, at `Pome.toml`. `add --dev` does not
/// write it (`[cmd.pome]`).
#[test]
fn a_pome_in_both_tables_is_an_error() {
    let x = "\"github.com/acme/x\" = \"v1.0.0\"\n";
    let both = project(&format!("{x}\n[dev-dependencies]\n{x}"));
    let one = project(x);
    let add = ["pome", "add", "--dev", "github.com/acme/x@v1.0.0"];
    for (dir, args, message) in [
        (
            &both,
            &["check"][..],
            "is in both [dependencies] and [dev-dependencies]",
        ),
        (
            &both,
            &["build"],
            "is in both [dependencies] and [dev-dependencies]",
        ),
        (
            &both,
            &["pome", "install"],
            "is in both [dependencies] and [dev-dependencies]",
        ),
        (
            &one,
            &add,
            "is in [dependencies]; the tests can use it as it is",
        ),
    ] {
        let run = emela(dir.path(), args);
        assert_eq!(run.code, Some(1), "{args:?}");
        assert!(
            run.stderr
                .starts_with(&format!("error[E2308]: `github.com/acme/x` {message}\n"))
                && run.stderr.contains("Pome.toml ]"),
            "{args:?}: {}",
            run.stderr
        );
    }
}

/// `dependencies` that is not a table is not a project without dependencies.
#[test]
fn dependencies_that_are_not_a_table_are_an_error() {
    let dir = project("");
    for key in ["dependencies", "dev-dependencies"] {
        std::fs::write(
            dir.path().join("Pome.toml"),
            format!("{key} = [\"github.com/acme/x\"]\n"),
        )
        .unwrap();
        let run = emela(dir.path(), &["check"]);
        assert_eq!(run.code, Some(1), "{key}");
        assert!(
            run.stderr.contains("expected a map"),
            "{key}: {}",
            run.stderr
        );
    }
}

#[test]
fn needs_a_project() {
    let dir = tempfile::tempdir().unwrap();
    let run = emela(dir.path(), &["pome", "install"]);
    assert_eq!(run.code, Some(1));
    assert!(
        run.stderr.contains("no `Pome.toml` found"),
        "{}",
        run.stderr
    );
}
