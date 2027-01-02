//! The integration tests of `emela-cli`, built as one test binary: every file in this
//! directory is a module of it, so the crate and its dependencies are linked once rather than
//! once per file. A file added here is declared below;
//! `every_file_is_a_module` fails when one is missing.

mod cli;
mod compiler_command;
mod direct_entry;
mod doc_command;
mod doctor_command;
mod fmt_command;
mod host_files;
mod lib_dir;
mod lint_command;
mod pome_command;
mod process;
mod readme;
mod suspend;
mod target_selection;
mod test_command;
mod test_root;

/// `stderr` without the warnings about effects with type parameters used or provided by name
/// (W4301, W4102, W4103), which must be its only diagnostics. The programs that use it have no
/// other form until 0.31.
fn without_by_name_warnings(stderr: &str) -> &str {
    let mut rest = stderr;
    let mut count = 0;
    while ["W4301", "W4102", "W4103"]
        .iter()
        .any(|code| rest.starts_with(&format!("warning[{code}]")))
    {
        rest = rest.split_once("\n\n").expect("the end of a warning").1;
        count += 1;
    }
    let s = if count == 1 { "" } else { "s" };
    rest.strip_prefix(&format!("{count} warning{s}\n"))
        .unwrap_or(rest)
}

/// Every `.rs` file in this directory that is not a test binary of its own is declared
/// above. Without the declaration Cargo would not build it, and its tests would not run.
#[test]
fn every_file_is_a_module() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let main = std::fs::read_to_string(dir.join("main.rs")).unwrap();
    let own: &[&str] = &[];
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(module) = name.strip_suffix(".rs") else {
            continue;
        };
        if module == "main" || own.contains(&module) {
            continue;
        }
        assert!(
            main.lines().any(|line| line == format!("mod {module};")),
            "tests/{name} is not declared in tests/main.rs"
        );
    }
}
