//! The files of the sources of the bundled core and std (`[lsp.bundled-source]`): copies that the
//! server writes, or the files of the directory that `EMELA_LIB_DIR` names, which it only reads
//! (`[cmd.lib-dir]`).
//!
//! The copies:
//!
//! ```text
//! <root>/<version>/core/list.emel     a copy, read-only
//! <root>/<version>/std/console.emel
//! <root>/.tmp-<version>-<pid>/        being written, renamed to <version> when whole
//! <root>/.old-<version>-<pid>/        a replaced directory, being removed
//! ```
//!
//! `<root>` is `~/.emela/bundled`. The directory of a version is written whole and renamed into
//! place, so another server that reads it sees it either whole or not at all.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};

use emela_driver::Library;

/// Where the files of the bundled core and std are.
#[derive(Debug, Clone)]
pub struct Bundled(Files);

#[derive(Debug, Clone)]
enum Files {
    /// Copies that the server writes.
    Copies {
        /// `None` when there is no home directory: every write then fails.
        root: Option<PathBuf>,
        /// The version they are of.
        version: String,
    },
    /// The files that core and std were read from.
    Directory {
        dir: PathBuf,
        /// The path of each bundled module, relative to `dir`. Another file in the directory is
        /// a document like any other.
        modules: Vec<PathBuf>,
    },
}

impl Bundled {
    /// The copies of `version` go to `root/<version>/`.
    pub fn new(root: PathBuf, version: &str) -> Bundled {
        Bundled(Files::Copies {
            root: Some(root),
            version: version.to_owned(),
        })
    }

    /// The directory that `library` was read from. `None` when it is the one built into the
    /// compiler, which has no files.
    pub fn in_directory(library: &Library) -> Option<Bundled> {
        Some(Bundled(Files::Directory {
            dir: library.dir()?.to_owned(),
            modules: library
                .sources()
                .iter()
                .map(|source| emela_driver::bundled_path(&source.module))
                .collect(),
        }))
    }

    /// Under `~/.emela/bundled/`, next to the cache of Pomes (`[pome.fetch]`). `version` is the
    /// string that `emela --version` prints.
    pub fn in_home(version: &str) -> Bundled {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        Bundled(Files::Copies {
            root: home.map(|home| home.join(".emela").join("bundled")),
            version: version.to_owned(),
        })
    }
}

/// Where a path is with respect to the copies, or to the directory that stands for them.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// Under the directory of the running version, at this relative path, or the file of a
    /// bundled module in the directory of `EMELA_LIB_DIR`.
    Copy(PathBuf),
    /// Under `<root>` but not in the directory of the running version.
    Other,
    Outside,
}

/// The state of the copies while the server runs.
pub(crate) struct Copies {
    bundled: Bundled,
    /// Whether the directory was found or written equal to the bundled sources since the server
    /// started. It is compared only once: only this server writes it after that.
    ready: Cell<bool>,
    /// Whether a failure to write was reported on standard error.
    reported: Cell<bool>,
}

impl Copies {
    pub(crate) fn new(bundled: Bundled) -> Copies {
        Copies {
            bundled,
            ready: Cell::new(false),
            reported: Cell::new(false),
        }
    }

    pub(crate) fn dir(&self) -> Option<PathBuf> {
        match &self.bundled.0 {
            Files::Copies { root, version } => Some(root.as_ref()?.join(version)),
            Files::Directory { dir, .. } => Some(dir.clone()),
        }
    }

    /// Where `path` is. `normalize` is how the server spells paths with symlinks resolved; a
    /// path is compared both as the editor sent it and resolved.
    pub(crate) fn place(&self, path: &Path, normalize: impl Fn(&Path) -> PathBuf) -> Place {
        let root = match &self.bundled.0 {
            Files::Copies { root: None, .. } => return Place::Outside,
            Files::Copies {
                root: Some(root), ..
            } => root,
            Files::Directory { dir, .. } => dir,
        };
        let resolved_root = normalize(root);
        let resolved = normalize(path);
        let rest = path
            .strip_prefix(root)
            .ok()
            .or_else(|| resolved.strip_prefix(&resolved_root).ok());
        let Some(rest) = rest else {
            return Place::Outside;
        };
        match &self.bundled.0 {
            Files::Copies { version, .. } => match rest.strip_prefix(version) {
                Ok(rel) if !rel.as_os_str().is_empty() => Place::Copy(rel.to_path_buf()),
                _ => Place::Other,
            },
            Files::Directory { modules, .. } if modules.iter().any(|module| module == rest) => {
                Place::Copy(rest.to_path_buf())
            }
            Files::Directory { .. } => Place::Outside,
        }
    }

    /// The directory of copies of the running version, written from `sources` (relative path,
    /// text) if it is missing or differs. `None` if it cannot be written: the reason goes to
    /// standard error the first time, and the next call tries again. A directory that core and std
    /// were read from is returned as it is.
    pub(crate) fn ensure(&self, sources: &[(PathBuf, &str)]) -> Option<PathBuf> {
        let dir = self.dir();
        if self.ready.get() {
            return dir;
        }
        let result = match (&self.bundled.0, &dir) {
            (Files::Directory { .. }, _) => return dir,
            (
                Files::Copies {
                    root: Some(root),
                    version,
                },
                Some(dir),
            ) => write(root, dir, version, sources),
            _ => Err("cannot find the home directory".to_owned()),
        };
        match result {
            Ok(()) => {
                self.ready.set(true);
                dir
            }
            Err(reason) => {
                if !self.reported.replace(true) {
                    eprintln!(
                        "emela lsp: cannot write the sources of the bundled core and std: {reason}"
                    );
                }
                None
            }
        }
    }
}

/// Leaves `dir` alone if it already holds exactly `sources`; otherwise writes them to a
/// temporary directory beside it and renames that into its place.
fn write(
    root: &Path,
    dir: &Path,
    version: &str,
    sources: &[(PathBuf, &str)],
) -> Result<(), String> {
    if holds(dir, sources) {
        return Ok(());
    }
    fs::create_dir_all(root).map_err(|e| io_err(root, e))?;
    let pid = std::process::id();
    let tmp = root.join(format!(".tmp-{version}-{pid}"));
    if fs::symlink_metadata(&tmp).is_ok() {
        remove_read_only(&tmp).map_err(|e| io_err(&tmp, e))?;
    }
    let written = (|| {
        fs::create_dir(&tmp).map_err(|e| io_err(&tmp, e))?;
        for (rel, text) in sources {
            let file = tmp.join(rel);
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
            }
            fs::write(&file, text).map_err(|e| io_err(&file, e))?;
        }
        make_read_only(&tmp).map_err(|e| io_err(&tmp, e))
    })();
    if let Err(e) = written {
        let _ = remove_read_only(&tmp);
        return Err(e);
    }
    // A directory cannot be renamed over another that is not empty, so the old one is moved
    // aside first. In between, the directory is missing, never partly written.
    let old = root.join(format!(".old-{version}-{pid}"));
    let replaced = fs::symlink_metadata(dir).is_ok();
    if replaced && let Err(e) = fs::rename(dir, &old) {
        let _ = remove_read_only(&tmp);
        return Err(io_err(dir, e));
    }
    let renamed = fs::rename(&tmp, dir);
    if replaced {
        let _ = remove_read_only(&old);
    }
    match renamed {
        Ok(()) => Ok(()),
        // Another server put the same sources in place first.
        Err(_) if holds(dir, sources) => {
            let _ = remove_read_only(&tmp);
            Ok(())
        }
        Err(e) => {
            let _ = remove_read_only(&tmp);
            Err(io_err(dir, e))
        }
    }
}

/// Whether `dir` holds exactly the files of `sources` with their texts, and nothing else but
/// directories.
fn holds(dir: &Path, sources: &[(PathBuf, &str)]) -> bool {
    let mut found = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = fs::read_dir(&d) else {
            return false;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return false;
            };
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => stack.push(path),
                Ok(kind) if kind.is_file() => {
                    let Ok(rel) = path.strip_prefix(dir) else {
                        return false;
                    };
                    let Some((_, text)) = sources.iter().find(|(r, _)| r == rel) else {
                        return false;
                    };
                    if fs::read(&path).ok().as_deref() != Some(text.as_bytes()) {
                        return false;
                    }
                    found += 1;
                }
                _ => return false,
            }
        }
    }
    found == sources.len()
}

fn make_read_only(dir: &Path) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            make_read_only(&path)?;
        }
        set_read_only(&path, true)?;
    }
    set_read_only(dir, true)
}

/// Removes `dir`, whose files and directories are read-only. No symlink is followed, `dir`
/// itself included: the link is removed, and what it points to is left as it is.
fn remove_read_only(dir: &Path) -> std::io::Result<()> {
    if !fs::symlink_metadata(dir)?.is_symlink() {
        set_read_only(dir, false)?;
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                remove_read_only(&entry.path())?;
            } else if kind.is_file() {
                set_read_only(&entry.path(), false)?;
            }
        }
    }
    fs::remove_dir_all(dir)
}

/// Files 0444 and directories 0555, as in the cache of Pomes; 0644 and 0755 to remove them.
fn set_read_only(path: &Path, read_only: bool) -> std::io::Result<()> {
    let mut perms = fs::metadata(path)?.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(match (read_only, path.is_dir()) {
            (true, true) => 0o555,
            (true, false) => 0o444,
            (false, true) => 0o755,
            (false, false) => 0o644,
        });
    }
    #[cfg(not(unix))]
    perms.set_readonly(read_only);
    fs::set_permissions(path, perms)
}

fn io_err(path: &Path, e: std::io::Error) -> String {
    format!("{}: {e}", path.display())
}
