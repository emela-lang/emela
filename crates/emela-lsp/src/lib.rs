//! The language server.
//!
//! Analysis is left to `emela_driver`; this crate only converts to and from LSP messages. Unsaved
//! contents of open files are overlaid on the file system, so diagnostics match `emela check` and
//! formatting matches `emela fmt`.

mod bundled;
mod cache;
mod convert;
mod overlay;
mod server;

pub use bundled::Bundled;
pub use convert::{SOURCE, path_to_uri, position, uri_to_path};
pub use overlay::Overlay;
pub use server::{Error, Session, capabilities, serve};

use emela_driver::{Frontend, Library, OsFs};
use lsp_server::Connection;

/// Runs the server over stdio (`emela lsp`). Returns after receiving `exit`. `version` is the
/// string that `emela --version` prints; the copies of the bundled core and std go under
/// `~/.emela/bundled/<version>/` (`[lsp.bundled-source]`). `library` is what `frontend` reads
/// core and std from: when that is a directory, the locations in them are its files, and no copies
/// are written.
pub fn run_stdio<F: Frontend>(
    version: &str,
    library: &Library,
    frontend: impl FnMut() -> F,
) -> Result<(), Error> {
    let (connection, io_threads) = Connection::stdio();
    let bundled = Bundled::in_directory(library).unwrap_or_else(|| Bundled::in_home(version));
    serve(&connection, OsFs, Some(bundled), frontend)?;
    drop(connection);
    io_threads.join()?;
    Ok(())
}
