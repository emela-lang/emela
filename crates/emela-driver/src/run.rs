//! Runs the emitted JS on node.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::diagnostic::Diagnostic;
use crate::diagnostic::code;
use crate::profile::Profiler;
use crate::version::Version;

thread_local! {
    /// The working directory for the child runner in this thread (see [`with_program_cwd`]).
    static PROGRAM_CWD: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    /// The longest the child runner in this thread may run (see [`with_program_timeout`]).
    static PROGRAM_TIMEOUT: Cell<Option<Duration>> = const { Cell::new(None) };
}

/// Runs `f` with `dir` as the working directory of the child process (node, wasmtime or native)
/// it starts on this thread. The test harnesses use it to give each example a directory of its
/// own, so examples that write files run in parallel and leave the source tree alone.
///
/// Only the child process changes directory; the driver's own filesystem stays where it was, so
/// a relative `entry` is made absolute before the child starts.
pub fn with_program_cwd<T>(dir: &Path, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<PathBuf>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PROGRAM_CWD.with(|cwd| *cwd.borrow_mut() = self.0.take());
        }
    }

    let previous = PROGRAM_CWD.with(|cwd| cwd.replace(Some(dir.to_path_buf())));
    let _restore = Restore(previous);
    f()
}

pub(crate) fn apply_program_cwd(command: &mut Command) {
    PROGRAM_CWD.with(|cwd| {
        if let Some(dir) = cwd.borrow().as_ref() {
            command.current_dir(dir);
        }
    });
}

/// Runs `f` with `limit` as the longest time a node/wasmtime child started on this thread may
/// run. A child still running after `limit` is killed, and the run or test that started it fails
/// with a diagnostic saying so. The test harnesses use it so a program that hangs fails its own
/// test instead of hanging CI or leaving the child running.
pub fn with_program_timeout<T>(limit: Duration, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<Duration>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PROGRAM_TIMEOUT.with(|timeout| timeout.set(self.0));
        }
    }

    let previous = PROGRAM_TIMEOUT.with(|timeout| timeout.replace(Some(limit)));
    let _restore = Restore(previous);
    f()
}

/// When a child started now must have finished (see [`with_program_timeout`]).
#[derive(Clone, Copy)]
pub(crate) struct Deadline {
    at: Instant,
    limit: Duration,
}

impl Deadline {
    /// The deadline of a child starting now, if this thread has a program timeout.
    pub(crate) fn start() -> Option<Deadline> {
        PROGRAM_TIMEOUT.with(Cell::get).map(|limit| Deadline {
            at: Instant::now() + limit,
            limit,
        })
    }

    pub(crate) fn remaining(self) -> Duration {
        self.at.saturating_duration_since(Instant::now())
    }

    /// Kills `child` for running past the deadline. The error is what the run reports.
    pub(crate) fn stop(self, child: &mut Child) -> io::Error {
        let _ = child.kill();
        let _ = child.wait();
        io::Error::new(
            io::ErrorKind::TimedOut,
            format!("did not finish within {:?} and was stopped", self.limit),
        )
    }
}

/// Waits for `child`, killing it at `deadline`.
pub(crate) fn wait_child(child: &mut Child, deadline: Option<Deadline>) -> io::Result<ExitStatus> {
    let Some(deadline) = deadline else {
        return child.wait();
    };
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if deadline.remaining().is_zero() {
            return Err(deadline.stop(child));
        }
        std::thread::sleep(Duration::from_millis(10).min(deadline.remaining()));
    }
}

/// Runs `command` to the end, through emela's stdio with [`Output::Inherit`] or capturing stdout
/// and stderr with [`Output::Capture`], within the program timeout if there is one.
fn run_child(command: &mut Command, output: Output) -> io::Result<RunOutput> {
    let Some(deadline) = Deadline::start() else {
        return match output {
            Output::Inherit => command.status().map(|status| RunOutput {
                code: exit_code(status),
                stdout: Vec::new(),
                stderr: Vec::new(),
                profile: None,
            }),
            Output::Capture => command.output().map(|out| RunOutput {
                code: exit_code(out.status),
                stdout: out.stdout,
                stderr: out.stderr,
                profile: None,
            }),
        };
    };
    if let Output::Capture = output {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
    }
    let child = command.spawn()?;
    wait_output(child, Some(deadline))
}

/// Waits for `child` with [`wait_child`], and returns what it wrote to the pipes it has.
fn wait_output(mut child: Child, deadline: Option<Deadline>) -> io::Result<RunOutput> {
    // Read both pipes on other threads so a full pipe cannot stall the child.
    let stdout = child.stdout.take().map(read_to_end_on_thread);
    let stderr = child.stderr.take().map(read_to_end_on_thread);
    let status = wait_child(&mut child, deadline)?;
    Ok(RunOutput {
        code: exit_code(status),
        stdout: join_reader(stdout),
        stderr: join_reader(stderr),
        profile: None,
    })
}

/// Reads `pipe` to its end on another thread.
pub(crate) fn read_to_end_on_thread(mut pipe: impl Read + Send + 'static) -> JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = pipe.read_to_end(&mut buf);
        buf
    })
}

/// What [`read_to_end_on_thread`] read, or nothing if there was no pipe.
pub(crate) fn join_reader(reader: Option<JoinHandle<Vec<u8>>>) -> Vec<u8> {
    reader
        .map(|reader| reader.join().unwrap_or_default())
        .unwrap_or_default()
}

pub(crate) fn entry_for_child(entry: &Path) -> PathBuf {
    let has_cwd = PROGRAM_CWD.with(|cwd| cwd.borrow().is_some());
    if has_cwd && entry.is_relative() {
        std::env::current_dir()
            .map(|dir| dir.join(entry))
            .unwrap_or_else(|_| entry.to_path_buf())
    } else {
        entry.to_path_buf()
    }
}

/// The `name` of the defect class, matching `$Defect` in emela-codegen-js's runtime.
pub const DEFECT_NAME: &str = "Defect";
/// The exit code when stopped by a defect.
pub const DEFECT_EXIT_CODE: i32 = 101;
/// The exit code when stopped by an error that reached main (spec 14.3).
pub const ERROR_EXIT_CODE: i32 = 1;
/// The exit code when main's continuation unwound while suspended (spec 14.5).
pub const INTERRUPTED_EXIT_CODE: i32 = 130;
/// The exit code when a write to a standard output whose reader has closed it ended the program
/// (`[api.std.process]`, `[cmd.build]`): 128 + SIGPIPE, which the native target exits with too.
/// Written out in the runtime's `$launchMain`; a test checks that the two agree.
#[cfg(test)]
const CLOSED_STDOUT_EXIT_CODE: i32 = 141;
/// The `Symbol.for` key under which the runtime registers its output (`$output` in
/// emela-codegen-js's runtime), which the launcher and the test runner write through.
#[cfg(test)]
const OUTPUT_KEY: &str = "emela.output";
/// The `Symbol.for` key identifying failure values (`$Fail` in emela-codegen-js's runtime). The
/// key's function returns the error value shown.
pub const FAIL_KEY: &str = "emela.fail";
/// The `Symbol.for` key under which the launcher passes the arguments of the program to
/// `std/process.mjs`. Written out in the runtime's `$launchMain`; a test checks that the two agree.
#[cfg(test)]
const ARGS_KEY: &str = "emela.args";

/// How the child process's stdio is handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// Passes emela's stdio through (the CLI).
    Inherit,
    /// Captures stdout and stderr (tests).
    Capture,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutput {
    /// node's exit code; 128 plus the signal number if stopped by a signal.
    pub code: i32,
    /// Filled only with [`Output::Capture`].
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// The summary of the profile, for a profiling build (`[cmd.profile]`).
    pub profile: Option<String>,
}

/// An environment variable overriding the `wasmtime` executable; `wasmtime` on PATH otherwise.
pub const WASMTIME_ENV: &str = "EMELA_WASMTIME";

pub(crate) fn wasmtime_program_in(env: &dyn Fn(&str) -> Option<OsString>) -> PathBuf {
    env(WASMTIME_ENV)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from("wasmtime"), PathBuf::from)
}

/// `EMELA_WASMTIME` if set, otherwise `wasmtime`.
pub fn wasmtime_program() -> PathBuf {
    wasmtime_program_in(&|key| std::env::var_os(key))
}

/// The `wasmtime run` command for a WASI 0.3 component. Callers add stdin/args/output as needed.
///
/// The output is a component exporting `wasi:cli/run@0.3.0`; p3 is not enabled by every
/// wasmtime version, so the flag is explicit even where it is currently the default.
///
/// wasmtime hides the environment variables from a component by default. `inherit-env` shows it
/// those of the command, which the JS host and the C executable inherit (`[target.wasm.run]`).
///
/// The program's work directory is preopened (the `--dir` equivalent), so `Std.FileSystem` sees
/// the same directory the JS and C runs use. The path is the child's work directory (see
/// [`with_program_cwd`]) or `.` when the driver did not set one; the guest resolves relative
/// paths against the preopen, which is what the JS and C handlers do against the process cwd.
///
/// The preopen is the sandbox root, not a view of the host's `/`: the guest can name only
/// paths below it, and an absolute path or a `..` step that leaves it fails with WASI's
/// `not-permitted` (reported by `Std.FileSystem` as `FileAccessDenied`). The directory is
/// preopened for every wasm run, whether or not the program uses files: a component imports the
/// file system only when the program can reach an operation of `SystemFileSystem`, and one that
/// does not import it cannot reach the directory.
pub(crate) fn wasmtime_run_command(wasmtime: &Path, entry: &Path) -> Command {
    let mut command = Command::new(wasmtime);
    command
        .args(wasmtime_run_args())
        .arg(entry_for_child(entry));
    apply_program_cwd(&mut command);
    command
}

/// The arguments of wasmtime before the component, starting with the subcommand
/// (`[target.wasm.run]`). `emela compiler emit` hands them over (`[cmd.compiler]`).
pub(crate) fn wasmtime_run_args() -> Vec<OsString> {
    // The child's work directory is the root `Std.FileSystem` resolves relative paths
    // against. It is passed as an absolute path (see `preopen_dir`) so changing the child's
    // directory cannot resolve it a second time.
    ["run", "-S", "p3=y,inherit-env=y", "--dir"]
        .into_iter()
        .map(OsString::from)
        .chain([preopen_dir().into_os_string()])
        .collect()
}

/// [`wasmtime_run_args`] for an HTTP service. The arguments written after `--` follow them.
pub(crate) fn wasmtime_serve_args() -> Vec<OsString> {
    ["serve", "-S", "p3=y,cli=y,inherit-env=y"]
        .map(OsString::from)
        .to_vec()
}

/// The oldest wasmtime major version that runs WASI 0.3 components with `-S p3=y`.
pub(crate) const WASMTIME_MIN_MAJOR: u32 = 49;

/// A host program that a build target runs on, with the oldest major version it supports.
pub(crate) struct Host {
    /// The name in messages (`wasmtime`).
    name: &'static str,
    /// The name in the note's "install ..." (`Wasmtime`).
    product: &'static str,
    /// The build target that needs it.
    target: &'static str,
    /// The environment variable that overrides the executable.
    env: &'static str,
    min_major: u32,
    code: &'static str,
    version: fn(&str) -> Option<Version>,
}

pub(crate) const WASMTIME: Host = Host {
    name: "wasmtime",
    product: "Wasmtime",
    target: "wasm",
    env: WASMTIME_ENV,
    min_major: WASMTIME_MIN_MAJOR,
    code: code::TOOL_UNAVAILABLE,
    version: crate::run::wasmtime_version,
};

impl Host {
    /// An error when `<program> --version` reports a major version older than `min_major`, which
    /// would fail later with an unrelated error. Nothing is reported when the version cannot be
    /// read: a program that does not start is reported by the run itself.
    fn check_version(&self, program: &Path) -> Result<(), Diagnostic> {
        let Ok(out) = Command::new(program).arg("--version").output() else {
            return Ok(());
        };
        let version = String::from_utf8_lossy(&out.stdout);
        match (self.version)(&version).and_then(|v| v.major) {
            Some(major) if major < self.min_major => Err(Diagnostic::error(format!(
                "`{}` is {}, but target `{}` needs {} {} or later",
                program.display(),
                version.trim(),
                self.target,
                self.name,
                self.min_major,
            ))
            .with_code(self.code)
            .with_note(format!(
                "install {} {} or later, or set {} to a newer {} executable",
                self.product, self.min_major, self.env, self.name
            ))),
            _ => Ok(()),
        }
    }

    /// A diagnostic about failing to start `program`.
    fn spawn_error(&self, program: &Path, err: &io::Error) -> Diagnostic {
        match err.kind() {
            io::ErrorKind::TimedOut => Diagnostic::error(format!("`{}` {err}", program.display())),
            io::ErrorKind::NotFound => {
                Diagnostic::error(format!("`{}` not found", program.display()))
                    .with_code(self.code)
                    .with_note(format!(
                        "install {} {} or later and add it to PATH, or set {} to the {} executable",
                        self.product, self.min_major, self.env, self.name
                    ))
            }
            _ => Diagnostic::error(format!("cannot start `{}`: {err}", program.display()))
                .with_code(self.code),
        }
    }

    pub(crate) fn missing_help(&self) -> String {
        format!(
            "install {} {} or later and add it to PATH, or set {} to the {} executable",
            self.product, self.min_major, self.env, self.name
        )
    }

    pub(crate) fn too_old_help(&self) -> String {
        format!(
            "install {} {} or later, or set {} to a newer {} executable",
            self.product, self.min_major, self.env, self.name
        )
    }
}

/// E9101 when `wasmtime --version` reports a version older than [`WASMTIME_MIN_MAJOR`]
/// (`[target.wasm.run]`).
pub(crate) fn check_wasmtime_version(wasmtime: &Path) -> Result<(), Diagnostic> {
    WASMTIME.check_version(wasmtime)
}

/// The work directory to preopen. It is made absolute before the child changes directory, so a
/// relative [`with_program_cwd`] directory is not resolved a second time inside it.
fn preopen_dir() -> PathBuf {
    let dir = program_cwd().unwrap_or_else(|| PathBuf::from("."));
    if dir.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(&dir))
            .unwrap_or(dir)
    } else {
        dir
    }
}

/// The work directory [`with_program_cwd`] set for this thread, if any.
fn program_cwd() -> Option<PathBuf> {
    PROGRAM_CWD.with(|cwd| cwd.borrow().clone())
}

/// A program ready to start: the command, and the diagnostic for failing to start it.
pub struct ProgramCommand {
    command: Command,
    spawn_error: Box<dyn Fn(&io::Error) -> Diagnostic>,
    profiler: Option<Profiler>,
    /// Indexes (the program is 0) of the words that are paths the command built: the
    /// entry module, `main.wasm`, the executable, the preopened directory. They are
    /// shown with `/` as the separator in [`ProgramCommand::command_line`]
    /// (`[cmd.build]`, #1613); the arguments after `--` are the program's own and shown
    /// as they are.
    path_words: Vec<usize>,
}

impl ProgramCommand {
    pub(crate) fn new(
        command: Command,
        spawn_error: impl Fn(&io::Error) -> Diagnostic + 'static,
    ) -> ProgramCommand {
        ProgramCommand {
            command,
            spawn_error: Box::new(spawn_error),
            profiler: None,
            path_words: Vec::new(),
        }
    }

    /// Marks `words` as paths the command built, to be shown with `/` separators.
    pub(crate) fn with_path_words(mut self, words: &[usize]) -> ProgramCommand {
        self.path_words.extend(words);
        self
    }

    /// Runs the program under `profiler` (`[cmd.profile]`). [`ProgramCommand::command_line`] stays
    /// the command of the program.
    pub(crate) fn with_profiler(mut self, profiler: Profiler) -> ProgramCommand {
        self.profiler = Some(profiler);
        self
    }

    /// The command as one line, quoted for a POSIX shell, that `emela run` shows before starting
    /// the program (spec `[cmd.build]`).
    pub fn command_line(&self) -> String {
        std::iter::once(self.command.get_program())
            .chain(self.command.get_args())
            .enumerate()
            .map(|(index, arg)| {
                let word = arg.to_string_lossy();
                if self.path_words.contains(&index) {
                    shell_word(&shown_path_word(&word))
                } else {
                    shell_word(&word)
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Runs the program to the end (see [`run_child`]).
    pub(crate) fn run(mut self, output: Output) -> Result<RunOutput, Diagnostic> {
        let Some(profiler) = self.profiler else {
            return run_child(&mut self.command, output).map_err(|err| (self.spawn_error)(&err));
        };
        if let Output::Capture = output {
            self.command.stdout(Stdio::piped()).stderr(Stdio::piped());
        }
        let deadline = Deadline::start();
        let child = self
            .command
            .spawn()
            .map_err(|err| (self.spawn_error)(&err))?;
        let session = profiler.attach(child.id());
        let mut output = wait_output(child, deadline).map_err(|err| (self.spawn_error)(&err))?;
        output.profile = Some(session.finish(None)?);
        Ok(output)
    }
}

/// A built path as shown on the `running` line: separators are `/` on every platform, and the
/// `\\?\` prefix that canonicalization adds on Windows is dropped, since a pasted line with it
/// does not start the same command on a POSIX shell (`[cmd.build]`, #1613).
fn shown_path_word(word: &str) -> String {
    let word = word
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| word.strip_prefix(r"\\?\").map(str::to_owned))
        .unwrap_or_else(|| word.to_owned());
    word.replace('\\', "/")
}

/// `word` as it would be typed in a POSIX shell: as is when it has no characters the shell
/// treats specially, otherwise in single quotes.
fn shell_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./=:@%+,".contains(&b));
    if plain {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// The command that runs the `.wasm` component `entry` with `wasmtime` (WASI 0.3). `args` are
/// passed to the program. E9101 if the wasmtime is too old.
pub(crate) fn wasmtime_command(
    entry: &Path,
    args: &[OsString],
) -> Result<ProgramCommand, Diagnostic> {
    let wasmtime = wasmtime_program();
    check_wasmtime_version(&wasmtime)?;
    let mut command = wasmtime_run_command(&wasmtime, entry);
    // The last argument is the entry, the one before it the preopened directory.
    let entry_word = command.get_args().count();
    command.args(args).stdin(Stdio::inherit());
    Ok(
        ProgramCommand::new(command, move |err| wasmtime_spawn_error(&wasmtime, err))
            .with_path_words(&[entry_word - 1, entry_word]),
    )
}

/// The command that serves the HTTP service `entry` with
/// `wasmtime serve -S p3=y,cli=y,inherit-env=y` (`[target.wasm.run]`). `args` go to wasmtime, before the component. E9101 if the wasmtime is
/// too old.
pub(crate) fn wasmtime_serve_command(
    entry: &Path,
    args: &[OsString],
) -> Result<ProgramCommand, Diagnostic> {
    let wasmtime = wasmtime_program();
    check_wasmtime_version(&wasmtime)?;
    let mut command = Command::new(&wasmtime);
    command
        .args(wasmtime_serve_args())
        .args(args)
        .arg(entry_for_child(entry))
        .stdin(Stdio::inherit());
    apply_program_cwd(&mut command);
    let entry_word = command.get_args().count();
    Ok(
        ProgramCommand::new(command, move |err| wasmtime_spawn_error(&wasmtime, err))
            .with_path_words(&[entry_word]),
    )
}

/// Runs the `.wasm` component `entry` with `wasmtime` (WASI 0.3). `args` are passed to the
/// program.
pub fn run_wasmtime(
    entry: &Path,
    args: &[OsString],
    output: Output,
) -> Result<RunOutput, Diagnostic> {
    wasmtime_command(entry, args)?.run(output)
}

pub(crate) fn wasmtime_spawn_error(wasmtime: &Path, err: &io::Error) -> Diagnostic {
    WASMTIME.spawn_error(wasmtime, err)
}

/// `node <entry> <args...>`: `main.mjs` launches its `main`, and `serve.mjs` serves an HTTP service.
pub(crate) fn node_command(node: &Path, entry: &Path, args: &[OsString]) -> ProgramCommand {
    let mut command = Command::new(node);
    command
        .arg(entry_for_child(entry))
        .args(args)
        .stdin(Stdio::inherit());
    apply_program_cwd(&mut command);
    let node = node.to_path_buf();
    ProgramCommand::new(command, move |err| spawn_error(&node, err)).with_path_words(&[1])
}

/// Runs the `.mjs` `entry` on node. `args` are passed to the program.
pub fn run_node(
    node: &Path,
    entry: &Path,
    args: &[OsString],
    output: Output,
) -> Result<RunOutput, Diagnostic> {
    node_command(node, entry, args).run(output)
}

/// A diagnostic about failing to start the JS host.
pub(crate) fn spawn_error(node: &Path, err: &io::Error) -> Diagnostic {
    crate::js_host::spawn_error(node, err)
}

pub(crate) fn exit_code(status: ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return 128 + signal;
        }
    }
    1
}

pub(crate) fn wasmtime_version(out: &str) -> Option<Version> {
    let word = out.split_whitespace().nth(1)?;
    crate::version::number(word)
}

/// The command that runs the executable `program` with `args`.
pub(crate) fn native_command(program: &Path, args: &[OsString]) -> ProgramCommand {
    let mut command = Command::new(entry_for_child(program));
    command.args(args).stdin(Stdio::inherit());
    apply_program_cwd(&mut command);
    let program = program.to_path_buf();
    ProgramCommand::new(command, move |err| native_spawn_error(&program, err)).with_path_words(&[0])
}

/// A diagnostic about failing to start a native test/build executable.
pub(crate) fn native_spawn_error(program: &Path, err: &io::Error) -> Diagnostic {
    Diagnostic::error(format!("cannot start `{}`: {err}", program.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_uses_constants() {
        let runtime = emela_codegen_js::RUNTIME;
        let launcher = &runtime[runtime.find("function $launchMain").unwrap()..];
        assert!(launcher.contains(&format!("\"{DEFECT_NAME}\"")));
        assert!(launcher.contains(&format!("stop({DEFECT_EXIT_CODE}, `defect: ")));
        assert!(launcher.contains(&format!("proc.exitCode = {ERROR_EXIT_CODE};")));
        assert!(launcher.contains(&format!("stop({INTERRUPTED_EXIT_CODE}, \"interrupted")));
        assert!(launcher.contains(&format!("proc.exitCode = {INTERRUPTED_EXIT_CODE};")));
        assert!(launcher.contains(&format!("proc.exit({CLOSED_STDOUT_EXIT_CODE});")));
        // The runtime registers the output under the key the test runner reads.
        let key = format!("Symbol.for(\"{OUTPUT_KEY}\")");
        assert!(runtime.contains(&key));
        assert!(emela_codegen_js::TEST_RUNNER.contains(&key));
        assert!(launcher.contains(&format!("Symbol.for(\"{FAIL_KEY}\")")));
        assert!(launcher.contains(&format!("Symbol.for(\"{ARGS_KEY}\")")));
        // The runtime's `$Fail` and the test runner use the same key.
        let key = format!("Symbol.for(\"{FAIL_KEY}\")");
        assert!(runtime.contains(&key));
        assert!(emela_codegen_js::TEST_RUNNER.contains(&key));
    }

    #[test]
    fn command_line_is_the_host_and_the_entry() {
        let command = node_command(
            Path::new("node"),
            Path::new("target/emela/js/main.mjs"),
            &["a b".into(), "it's".into(), "--x=1".into()],
        );
        assert_eq!(
            command.command_line(),
            r#"node target/emela/js/main.mjs 'a b' 'it'\''s' --x=1"#
        );
    }

    #[test]
    fn command_line_shows_built_paths_with_slashes() {
        // #1613 (`[cmd.build]`): the entry is shown with `/` and without `\\?\`, while a
        // program argument keeps its backslashes.
        let command = node_command(
            Path::new("node"),
            Path::new(r"\\?\C:\app\target\emela\js\main.mjs"),
            &[r"a\b".into()],
        );
        assert_eq!(
            command.command_line(),
            r"node C:/app/target/emela/js/main.mjs 'a\b'"
        );
        let command = native_command(Path::new(r"C:\app\target\emela\native\main"), &[]);
        assert_eq!(command.command_line(), "C:/app/target/emela/native/main");
    }

    #[test]
    fn shell_words() {
        assert_eq!(shell_word("main.wasm"), "main.wasm");
        assert_eq!(shell_word("p3=y"), "p3=y");
        assert_eq!(shell_word(""), "''");
        assert_eq!(shell_word("$HOME"), "'$HOME'");
    }

    #[test]
    fn missing_node() {
        let err = run_node(
            Path::new("/nonexistent/emela-test-node"),
            Path::new("main.mjs"),
            &[],
            Output::Capture,
        )
        .unwrap_err();
        assert_eq!(err.message, "`/nonexistent/emela-test-node` not found");
        assert_eq!(err.notes.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn program_timeout_kills_the_child() {
        let started = Instant::now();
        let err = with_program_timeout(Duration::from_millis(100), || {
            run_child(Command::new("sleep").arg("30"), Output::Capture)
        })
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[cfg(unix)]
    #[test]
    fn program_timeout_keeps_the_output_of_a_child_that_finishes() {
        let out = with_program_timeout(Duration::from_secs(30), || {
            run_child(
                Command::new("sh").args(["-c", "echo out; echo err >&2; exit 3"]),
                Output::Capture,
            )
        })
        .unwrap();
        assert_eq!(out.code, 3);
        assert_eq!(out.stdout, b"out\n");
        assert_eq!(out.stderr, b"err\n");
    }
}
