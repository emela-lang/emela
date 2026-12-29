//! `emela lint --fix` (`[cmd.lint]`): the rounds of the automatic quick fixes, and the writing of
//! the files. The fixes are those of the language server ([`Frontend::fix_all`]).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use emela_resolve::{DirEntry, SourceFs};

use crate::check::analysis::Analysis;
use crate::command::fmt::WriteFile;
use crate::diagnostic::code;
use crate::diagnostic::{Diagnostic, Location};
use crate::ide::actions::apply_edits;
use crate::pipeline::{Frontend, lint};
use crate::project::Input;
use crate::source::FileSystem;

/// How many rounds may leave as many diagnostics as before, or more, until the fixes count as not
/// ending.
///
/// Every fix takes away the diagnostic it is for, so the number of diagnostics goes down in a round
/// except where a fix lets the check go on to what an error hid. A round that does not lower it is
/// therefore rare, however many rounds there are. Fixes that undo each other, or that leave their
/// own diagnostic, come to one again and again. The number can go down only so often in between,
/// so the rounds always end.
const MAX_STALLED_ROUNDS: usize = 32;

/// Applies the automatic quick fixes until none is left, and writes the files that changed with
/// `write` (an absolute path and the new contents). Returns the last check, with the errors of
/// writing.
///
/// Nothing is written before the last round, and nothing at all when a program without errors would
/// get one: that is a defect of a fix, reported as an internal error.
///
/// `frontend` makes a frontend for each round. `found` is as in [`lint`].
pub fn lint_fix<F: Frontend>(
    fs: &dyn FileSystem,
    input: &Input,
    mut frontend: impl FnMut() -> F,
    found: &[Diagnostic],
    write: WriteFile<'_>,
) -> Analysis {
    let mut edited = Edited {
        fs,
        files: BTreeMap::new(),
    };
    let mut had_errors = None;
    let mut before = usize::MAX;
    let mut stalled = 0;
    loop {
        let (mut analysis, program) = lint(&edited, input, &mut frontend(), found);
        let had_errors = *had_errors.get_or_insert(analysis.has_errors());
        let count = analysis.diagnostics.len();
        if count >= before {
            stalled += 1;
        }
        before = count;
        if stalled > MAX_STALLED_ROUNDS {
            analysis.diagnostics.push(not_written(
                "the automatic quick fixes do not come to an end",
            ));
            return analysis;
        }
        // Without a program (an import cycle), the language server offers no fix either.
        let fixed = program
            .map(|program| round::<F>(&program, &analysis, input))
            .unwrap_or_default();
        if !fixed.is_empty() {
            edited.files.extend(fixed);
            continue;
        }
        if !had_errors && analysis.has_errors() {
            analysis.diagnostics.push(not_written(
                "the automatic quick fixes made an error in a program that had none",
            ));
            return analysis;
        }
        for (path, text) in &edited.files {
            // Fixes that cancel out leave the file as it was.
            if fs.read_to_string(path).is_ok_and(|old| old == *text) {
                continue;
            }
            if let Err(err) = write(path, text) {
                analysis.diagnostics.push(
                    Diagnostic::error(format!("cannot write file: {err}"))
                        .with_code(code::CANNOT_WRITE_OUTPUT)
                        .at(Location::Path(path.clone())),
                );
            }
        }
        return analysis;
    }
}

fn not_written(what: &str) -> Diagnostic {
    Diagnostic::error(format!("internal error: {what}")).with_note("no file was written")
}

/// The new contents of the files that one round changes.
fn round<F: Frontend>(
    program: &F::Program,
    analysis: &Analysis,
    input: &Input,
) -> Vec<(PathBuf, String)> {
    analysis
        .files
        .iter()
        .filter(|&(module, _)| {
            if input.single_file {
                // The files it imports are read, but only the file given is rewritten.
                analysis.entry == Some(module)
            } else {
                !analysis.is_bundled_or_dependency(module)
            }
        })
        .filter_map(|(_, &file)| {
            let action = F::fix_all(program, analysis, file)?;
            let source = &analysis.sources[file];
            let text = apply_edits(source.text(), &action.edits);
            (text != source.text()).then(|| (source.path().to_owned(), text))
        })
        .collect()
}

/// A file system with the contents that the rounds so far gave to some of its files.
struct Edited<'a> {
    fs: &'a dyn FileSystem,
    files: BTreeMap<PathBuf, String>,
}

impl SourceFs for Edited<'_> {
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<DirEntry>> {
        self.fs.read_dir(dir)
    }
}

impl FileSystem for Edited<'_> {
    fn absolute(&self, path: &Path) -> io::Result<PathBuf> {
        self.fs.absolute(path)
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        match self.files.get(path) {
            Some(text) => Ok(text.clone()),
            None => self.fs.read_to_string(path),
        }
    }

    fn is_file(&self, path: &Path) -> bool {
        self.fs.is_file(path)
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.fs.is_dir(path)
    }
}
