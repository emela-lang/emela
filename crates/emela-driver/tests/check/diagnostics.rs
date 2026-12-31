//! Collecting and rendering diagnostics. Uncolored output is snapshotted.

use std::path::Path;

use emela_driver::{Analysis, Frontend, Input, MemoryFiles, check};

mod default_arguments;
mod dyn_handler;
mod effects;
mod ensure;
mod exports;
mod generators;
mod operators;
mod project;
mod scoped_with;
mod types;
mod variants;

/// [`check_every`] without the warnings of the deprecated forms of a handler (W4003, W4004, W4005).
/// Many programs of the tests keep these forms, which are accepted until 0.31. `dyn_handler` covers
/// the warnings.
fn check_files(files: &[(&str, &str)], path: &str, frontend: &mut impl Frontend) -> Analysis {
    let mut analysis = check_every(files, path, frontend);
    let deprecated = [Some("W4003"), Some("W4004"), Some("W4005")];
    (analysis.diagnostics).retain(|d| !deprecated.contains(&d.code));
    analysis
}

fn check_every(files: &[(&str, &str)], path: &str, frontend: &mut impl Frontend) -> Analysis {
    let fs = MemoryFiles::new(files.iter().copied());
    let input = Input::resolve(&fs, Path::new(path)).unwrap();
    check(&fs, &input, frontend).0
}
