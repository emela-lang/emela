//! Keeping two processes from using one output directory at the same time.
//!
//! The lock is a lock of the operating system on [`LOCK_FILE`] in the directory. The system releases
//! it when the process ends, however it ends, so a file that is left over locks nothing.

use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use same_file::Handle;

/// Removed with the lock: the directory holds the output and nothing else (`[cmd.compiler]`,
/// `[cmd.test.out-dir]`).
const LOCK_FILE: &str = ".emela-lock";

/// An output directory that no other process locks while this value lives.
#[derive(Debug)]
pub(crate) struct OutputLock {
    held: Option<(Handle, PathBuf)>,
}

impl OutputLock {
    /// Locks `dir`, which is made if it does not exist. While another process has it locked, calls
    /// `waiting` once and waits.
    ///
    /// Locks nothing if the file cannot be made or the file system has no locks: writing the output
    /// reports a directory that cannot be written.
    pub(crate) fn take(dir: &Path, waiting: impl FnOnce()) -> OutputLock {
        let path = dir.join(LOCK_FILE);
        let mut waiting = Some(waiting);
        let mut lock = || {
            std::fs::create_dir_all(dir)?;
            loop {
                let file = Handle::from_file(lock_file(&path, &mut waiting)?)?;
                // Another process removed this file while this one waited for it: the directory is
                // locked with the file that has the name now.
                if same_entry(&file, &path)? {
                    return Ok::<_, io::Error>(file);
                }
            }
        };
        OutputLock {
            held: lock().ok().map(|file| (file, path)),
        }
    }
}

/// Opens and locks the file at `path`, which is made if it does not exist.
fn lock_file(path: &Path, waiting: &mut Option<impl FnOnce()>) -> io::Result<File> {
    let file = open(path)?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            if let Some(waiting) = waiting.take() {
                waiting();
            }
            file.lock()?;
        }
        Err(TryLockError::Error(err)) => return Err(err),
    }
    Ok(file)
}

/// Opens the file at `path`, which is made if it does not exist.
///
/// Windows refuses access to a file while another process removes it, which takes a moment. The
/// refusal is final only if it lasts.
fn open(path: &Path) -> io::Result<File> {
    let mut left = if cfg!(windows) { 100 } else { 0 };
    loop {
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path);
        match file {
            Err(err) if left > 0 && err.kind() == io::ErrorKind::PermissionDenied => {
                left -= 1;
                std::thread::sleep(Duration::from_millis(1));
            }
            file => return file,
        }
    }
}

/// Whether `file` is still the regular file at `path`, rather than one that another process
/// removed while this one waited for its lock.
///
/// An open file does not keep its name on Windows either: `remove_file` frees the name at once
/// where the file system can, and another process can make a new file with it.
fn same_entry(file: &Handle, path: &Path) -> io::Result<bool> {
    let at_path = std::fs::symlink_metadata(path).and_then(|meta| {
        if !meta.file_type().is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "lock path is not a regular file",
            ));
        }
        Handle::from_path(path)
    });
    match at_path {
        Ok(at_path) => Ok(at_path == *file),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        // The file is being removed (see `open`).
        Err(err) if cfg!(windows) && err.kind() == io::ErrorKind::PermissionDenied => Ok(false),
        Err(err) => Err(err),
    }
}

impl Drop for OutputLock {
    /// Removes the file while holding the lock so the directory holds only the output.
    fn drop(&mut self) {
        if let Some((_, path)) = &self.held {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc;

    use super::*;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("emela-output-{name}-{}", std::process::id()))
    }

    #[test]
    fn the_second_waits_for_the_first() {
        let dir = temp("lock");
        let first = OutputLock::take(&dir, || panic!("nothing has locked it"));
        let (send, events) = mpsc::channel();
        let second = std::thread::spawn({
            let dir = dir.clone();
            move || {
                let _lock = OutputLock::take(&dir, || send.send("waits").unwrap());
                send.send("locked").unwrap();
            }
        });
        assert_eq!(events.recv(), Ok("waits"));
        assert!(events.recv_timeout(Duration::from_millis(50)).is_err());
        drop(first);
        assert_eq!(events.recv(), Ok("locked"));
        second.join().unwrap();
        // The file is gone with the lock: this fails if the directory is not empty.
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn one_at_a_time_while_the_file_is_removed_and_made_again() {
        let dir = temp("turns");
        let (holders, turns) = (AtomicU32::new(0), AtomicU32::new(0));
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..50 {
                        let lock = OutputLock::take(&dir, || {});
                        assert!(lock.held.is_some());
                        assert_eq!(holders.fetch_add(1, Ordering::SeqCst), 0);
                        std::thread::yield_now();
                        turns.fetch_add(1, Ordering::SeqCst);
                        holders.fetch_sub(1, Ordering::SeqCst);
                    }
                });
            }
        });
        assert_eq!(turns.into_inner(), 400);
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn a_file_left_over_locks_nothing() {
        let dir = temp("left-over");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(LOCK_FILE), "left-over").unwrap();
        drop(OutputLock::take(&dir, || panic!("nothing has locked it")));
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn unlinking_without_writing_still_reacquires_the_current_file() {
        let dir = temp("unlinked");
        let path = dir.join(LOCK_FILE);
        std::fs::create_dir_all(&dir).unwrap();
        let raw = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .unwrap();
        raw.lock().unwrap();
        let (send, events) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let waiter = std::thread::spawn({
            let dir = dir.clone();
            move || {
                let lock = OutputLock::take(&dir, || send.send("waits").unwrap());
                send.send("locked").unwrap();
                release_rx.recv().unwrap();
                drop(lock);
            }
        });
        assert_eq!(events.recv(), Ok("waits"));
        // Simulate a holder killed right after unlinking the lock file, before anything is written.
        std::fs::remove_file(&path).unwrap();
        drop(raw);
        assert_eq!(events.recv(), Ok("locked"));
        assert!(path.is_file(), "waiter must hold a lock on the live path");
        let third_waited = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let third = std::thread::spawn({
            let dir = dir.clone();
            let third_waited = third_waited.clone();
            move || {
                let _lock = OutputLock::take(&dir, || {
                    third_waited.store(true, Ordering::SeqCst);
                });
            }
        });
        std::thread::sleep(Duration::from_millis(50));
        assert!(
            third_waited.load(Ordering::SeqCst),
            "a third caller must still wait while the second holds the lock"
        );
        release_tx.send(()).unwrap();
        waiter.join().unwrap();
        third.join().unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn a_removed_file_does_not_lock_beside_the_one_made_after_it() {
        let dir = temp("made-after");
        let path = dir.join(LOCK_FILE);
        std::fs::create_dir_all(&dir).unwrap();
        let first = File::create(&path).unwrap();
        first.lock().unwrap();
        let (send, events) = mpsc::channel();
        let waiter = std::thread::spawn({
            let dir = dir.clone();
            move || {
                let _lock = OutputLock::take(&dir, || send.send("waits").unwrap());
                send.send("locked").unwrap();
            }
        });
        assert_eq!(events.recv(), Ok("waits"));
        // The first removes its file, and another process makes a new one and locks it, before the
        // waiter gets the lock of the removed file.
        std::fs::remove_file(&path).unwrap();
        let third = File::create_new(&path).unwrap();
        third.lock().unwrap();
        drop(first);
        assert!(
            events.recv_timeout(Duration::from_millis(200)).is_err(),
            "two hold the lock of one directory"
        );
        std::fs::remove_file(&path).unwrap();
        drop(third);
        assert_eq!(events.recv(), Ok("locked"));
        waiter.join().unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    /// It is not tried again and again.
    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_read_is_not_locked() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp("unreadable");
        let path = dir.join(LOCK_FILE);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o200)).unwrap();
        // Root reads every file.
        if File::open(&path).is_err() {
            let lock = OutputLock::take(&dir, || panic!("nothing has locked it"));
            assert!(lock.held.is_none());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_directory_that_cannot_be_made_is_not_locked() {
        let file = temp("file");
        std::fs::write(&file, "").unwrap();
        let lock = OutputLock::take(&file.join("out"), || panic!("nothing has locked it"));
        assert!(lock.held.is_none());
        std::fs::remove_file(&file).unwrap();
    }
}
