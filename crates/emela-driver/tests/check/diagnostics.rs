//! Collecting and rendering diagnostics. Uncolored output is snapshotted.

use std::path::Path;

use emela_driver::{Analysis, Frontend, Input, MemoryFiles, check};

mod default_arguments;
mod dyn_handler;
mod effects;
mod ensure;
mod exports;
mod generators;
mod generic_effects;
mod operators;
mod project;
mod scoped_with;
mod types;
mod variants;

/// [`check_every`] without the warnings of [`crate::HANDLER_FORMS`] and [`crate::BY_NAME`], which
/// `dyn_handler` and `generic_effects` cover.
fn check_files(files: &[(&str, &str)], path: &str, frontend: &mut impl Frontend) -> Analysis {
    let mut analysis = check_except(&crate::HANDLER_FORMS, files, path, frontend);
    (analysis.diagnostics).retain(|d| !crate::BY_NAME.contains(&d.code));
    analysis
}

/// [`check_every`] without the diagnostics of `codes`.
fn check_except(
    codes: &[Option<&str>],
    files: &[(&str, &str)],
    path: &str,
    frontend: &mut impl Frontend,
) -> Analysis {
    let mut analysis = check_every(files, path, frontend);
    (analysis.diagnostics).retain(|d| !codes.contains(&d.code));
    analysis
}

fn check_every(files: &[(&str, &str)], path: &str, frontend: &mut impl Frontend) -> Analysis {
    let fs = MemoryFiles::new(files.iter().copied());
    let input = Input::resolve(&fs, Path::new(path)).unwrap();
    check(&fs, &input, frontend).0
}
