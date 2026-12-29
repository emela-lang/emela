//! Where the bundled core and std are read from: the copies built into the compiler, or the
//! directory that `EMELA_LIB_DIR` names (`[cmd.lib-dir]`).
//!
//! A command loads the directory once, before its first check, and gives the [`Library`] to its
//! frontend. A file that cannot be read therefore stops the command with a diagnostic about that
//! file alone, instead of the unresolved names that a core without a module would leave.
//! The environment is read by the commands only: this module takes the variable from its caller.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::diagnostic::{Diagnostic, code};
use crate::ide::links::external_files;
use crate::pipeline::{CoreSource, bundled_path};
use crate::source::{FileSystem, absolute_path};

/// Names the directory to read core and std from (`[cmd.lib-dir]`).
pub const LIB_DIR_ENV: &str = "EMELA_LIB_DIR";

/// The value of [`LIB_DIR_ENV`] in `env`, `None` when it is not set or empty.
pub fn lib_dir(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    env(LIB_DIR_ENV)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// The sources of the bundled modules and the host files that they name. The default is the ones
/// built into the compiler. Cloning is cheap: the contents are shared.
#[derive(Debug, Clone, Default)]
pub struct Library {
    directory: Option<Directory>,
}

#[derive(Debug, Clone)]
struct Directory {
    /// Absolute, spelled as given (symbolic links are not resolved).
    path: PathBuf,
    sources: Arc<[CoreSource]>,
    /// (path relative to the directory with `/`, contents), in the order of
    /// [`emela_core::bundled_files`], then the ones that the compiler does not bundle.
    host_files: Arc<[(String, String)]>,
}

impl Library {
    /// Reads core and std from `dir`, or takes the ones built into the compiler without it. A
    /// relative path is resolved against the current directory.
    ///
    /// Reads the file of each module that the compiler bundles, and the host files that the
    /// `@external`s of these sources name. Every file that cannot be read has its diagnostic:
    /// E9001 when it is missing, and E9002 otherwise. When the directory itself is missing or cannot
    /// be looked at, there is one for the directory.
    pub fn load(fs: &dyn FileSystem, dir: Option<&Path>) -> Result<Library, Vec<Diagnostic>> {
        let Some(dir) = dir else {
            return Ok(Library::default());
        };
        let path = absolute_path(dir);
        if !fs.is_dir(&path) {
            let err = match fs.absolute(&path) {
                Ok(_) => io::ErrorKind::NotADirectory.into(),
                // A parent is a file, so nothing is at the path.
                Err(err) if err.kind() == io::ErrorKind::NotADirectory => {
                    io::ErrorKind::NotFound.into()
                }
                // Not always a missing directory: a parent may not be searchable.
                Err(err) => err,
            };
            return Err(vec![unreadable(&path, &err)]);
        }
        let mut diagnostics = Vec::new();
        let mut read = |file: &Path| match fs.read_to_string(file) {
            Ok(text) => Some(text),
            Err(err) => {
                diagnostics.push(unreadable(file, &err));
                None
            }
        };
        let mut sources = Vec::new();
        let mut named = BTreeSet::new();
        for (module, _) in emela_core::core_sources() {
            let file = path.join(bundled_path(module));
            let Some(text) = read(&file) else {
                continue;
            };
            // Lowering resolves a name in the same way, and reports one that leaves the directory.
            let dir = emela_core::lib_dir(module);
            named.extend(
                external_files(&file, &text)
                    .into_iter()
                    .filter_map(|(_, name)| emela_core::lib_relative(&format!("{dir}/{name}"))),
            );
            sources.push(CoreSource {
                module: (*module).to_owned(),
                text,
                file: Some(file),
            });
        }
        let (mut names, added): (Vec<String>, Vec<String>) = named
            .into_iter()
            .partition(|name| bundled_index(name).is_some());
        names.sort_by_key(|name| bundled_index(name));
        names.extend(added);
        let mut host_files = Vec::new();
        for name in names {
            let file = name
                .split('/')
                .fold(path.clone(), |dir, part| dir.join(part));
            if let Some(contents) = read(&file) {
                host_files.push((name, contents));
            }
        }
        if !diagnostics.is_empty() {
            return Err(diagnostics);
        }
        Ok(Library {
            directory: Some(Directory {
                path,
                sources: sources.into(),
                host_files: host_files.into(),
            }),
        })
    }

    /// The absolute path of the directory, `None` for the copies built into the compiler.
    pub fn dir(&self) -> Option<&Path> {
        self.directory.as_ref().map(|d| d.path.as_path())
    }

    /// The sources of the bundled modules, Prelude first.
    pub fn sources(&self) -> Vec<CoreSource> {
        match &self.directory {
            Some(directory) => directory.sources.to_vec(),
            None => CoreSource::bundled(),
        }
    }

    /// The host files as (path relative to the directory of the library, contents).
    pub fn host_files(&self) -> Vec<(&str, &str)> {
        match &self.directory {
            Some(directory) => directory
                .host_files
                .iter()
                .map(|(path, contents)| (path.as_str(), contents.as_str()))
                .collect(),
            None => emela_core::bundled_files().to_vec(),
        }
    }
}

fn bundled_index(name: &str) -> Option<usize> {
    emela_core::bundled_files()
        .iter()
        .position(|(path, _)| *path == name)
}

/// The path is in the message, as for the other paths that a command is given, so the diagnostic has
/// no location.
fn unreadable(path: &Path, err: &io::Error) -> Diagnostic {
    let diagnostic = match err.kind() {
        io::ErrorKind::NotFound => {
            Diagnostic::error(format!("path `{}` not found", path.display()))
                .with_code(code::PATH_NOT_FOUND)
        }
        _ => Diagnostic::error(format!("cannot read `{}`: {err}", path.display()))
            .with_code(code::CANNOT_READ),
    };
    diagnostic.with_note(format!("core and std are read from `{LIB_DIR_ENV}`"))
}
