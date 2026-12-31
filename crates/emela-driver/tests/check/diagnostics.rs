//! Collecting and rendering diagnostics. Uncolored output is snapshotted.

use std::path::Path;

use emela_driver::{Analysis, Frontend, Input, MemoryFiles, check};

mod default_arguments;
mod dyn_handler;
mod effects;
mod ensure;
mod exports;
mod float_features;
mod generators;
mod operators;
mod project;
mod scoped_with;
mod types;
mod variants;

fn check_files(files: &[(&str, &str)], path: &str, frontend: &mut impl Frontend) -> Analysis {
    let fs = MemoryFiles::new(files.iter().copied());
    let input = Input::resolve(&fs, Path::new(path)).unwrap();
    check(&fs, &input, frontend).0
}
