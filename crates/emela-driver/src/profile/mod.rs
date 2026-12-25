//! Running a profiling build of the native target under the sampling profiler of the operating
//! system (`[cmd.profile]`): `sample` on macOS and `perf` on Linux.
//!
//! [`Profiler::check`] makes sure that the profiler starts before the program does.
//! [`Profiler::attach`] attaches it to the started program, rather than starting the program
//! through it: the program keeps its standard input and output and its exit code, and what the
//! profiler writes to standard error is kept apart from what the program writes. The price is the
//! first moments of the program, which the profile may miss. [`Session::finish`] reads the
//! samples once the program has ended ([`sample`], [`perf`]), and [`report`] folds them into the
//! profile file and the summary.
//!
//! Inlined functions: `perf` gives the address of every sample, which `addr2line` turns into the
//! inlined functions at it. `sample` gives the samples of a function without telling which
//! address had how many, so on macOS an inlined function is counted in the one it was inlined
//! into.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use emela_codegen_c::Symbol;

use crate::diagnostic::code;
use crate::diagnostic::{Diagnostic, Location};
use crate::run::{join_reader, read_to_end_on_thread};

mod interrupt;
mod perf;
mod report;
mod sample;

pub(crate) use report::TestTime;

/// The profile in the output directory, in folded stacks: one line per distinct stack, the frames
/// from the outermost joined by `;`, a space and the number of samples. Its name and format are
/// unspecified.
pub const PROFILE_FILE: &str = "profile.folded";
/// The table of the symbols of a profiling build in the output directory: the symbol, the name in
/// the emitted C, the path of the Emela function and its location, separated by tabs. It is for a
/// person who reads the output of another profiler or of `addr2line`, where GCC leaves the names
/// of the emitted C.
pub const SYMBOLS_FILE: &str = "symbols.tsv";

/// The samples per second.
const FREQUENCY: u32 = 1000;

/// The longest standard error of the profiler in a note, as for E9103 (`[diag.list]`).
const MAX_STDERR: usize = 4000;

/// The profilers this module can read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Sample,
    Perf,
}

impl Tool {
    fn of_this_system() -> Tool {
        if cfg!(target_os = "macos") {
            Tool::Sample
        } else {
            Tool::Perf
        }
    }

    fn command(self) -> &'static str {
        match self {
            Tool::Sample => "sample",
            Tool::Perf => "perf",
        }
    }
}

/// The profiler for the executable of a profiling build.
#[derive(Debug, Clone)]
pub struct Profiler {
    tool: Tool,
    /// The program to start: [`Tool::command`], unless a test gives another.
    command: PathBuf,
    out_dir: PathBuf,
    executable: PathBuf,
    symbols: Vec<Symbol>,
}

impl Profiler {
    pub(crate) fn new(
        command: Option<PathBuf>,
        out_dir: &Path,
        executable: &Path,
        symbols: Vec<Symbol>,
    ) -> Profiler {
        let tool = Tool::of_this_system();
        Profiler {
            tool,
            command: command.unwrap_or_else(|| tool.command().into()),
            out_dir: out_dir.to_path_buf(),
            executable: executable.to_path_buf(),
            symbols,
        }
    }

    /// Whether the profiler can be used, before the program is started: E9101 when it cannot be
    /// started, and E9104 when `perf` cannot record a program that does nothing (the operating
    /// system does not allow it). `sample` has no such trial; what it needs is only known once
    /// it samples the program.
    pub(crate) fn check(&self) -> Result<(), Diagnostic> {
        let mut command = Command::new(&self.command);
        match self.tool {
            // Without arguments it writes its usage and ends.
            Tool::Sample => {}
            Tool::Perf => {
                command.args(["record", "-o", "/dev/null", "--", "true"]);
            }
        }
        let output = command
            .stdin(Stdio::null())
            .output()
            .map_err(|err| self.spawn_error(&err))?;
        if self.tool == Tool::Perf && !output.status.success() {
            return Err(self.failed(&String::from_utf8_lossy(&output.stderr)));
        }
        Ok(())
    }

    /// Attaches the profiler to the program `pid`, which has just started. A failure is reported
    /// by [`Session::finish`], after the program has ended.
    pub(crate) fn attach(self, pid: u32) -> Session {
        // A profile of an earlier run must not pass for the one of this run.
        let _ = std::fs::remove_file(self.out_dir.join(PROFILE_FILE));
        let _ = std::fs::remove_file(self.raw());
        let mut command = Command::new(&self.command);
        match self.tool {
            Tool::Sample => sample::attach(&mut command, pid, &self.raw()),
            Tool::Perf => perf::attach(&mut command, pid, &self.raw()),
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        // Ctrl-C at a terminal goes to the process group of the terminal. The profiler has its
        // own, so that it stops because the program has ended, and not before.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let child = command.spawn();
        Session {
            profiler: self,
            child,
            // After both processes have started, because they would inherit it.
            _ignore: interrupt::Ignore::start(),
        }
    }

    /// The file the profiler itself writes. It is removed once it is read.
    fn raw(&self) -> PathBuf {
        self.out_dir.join(match self.tool {
            Tool::Sample => "profile.sample.txt",
            Tool::Perf => "perf.data",
        })
    }

    /// E9101 (`[cmd.profile]`).
    fn spawn_error(&self, err: &io::Error) -> Diagnostic {
        let d = Diagnostic::error(format!("cannot start `{}`: {err}", self.command.display()))
            .with_code(code::TOOL_UNAVAILABLE);
        match self.tool {
            Tool::Perf if err.kind() == io::ErrorKind::NotFound => {
                d.with_help("install perf for the running kernel and add it to PATH")
            }
            _ => d,
        }
    }

    /// E9104, with `stderr` of the profiler as a note (`[cmd.profile]`).
    fn failed(&self, stderr: &str) -> Diagnostic {
        let mut d = Diagnostic::error(format!(
            "`{}` failed to profile the program",
            self.command.display()
        ))
        .with_code(code::PROFILER_FAILED);
        let stderr = stderr.trim();
        if !stderr.is_empty() {
            d = d.with_note(crate::backend::c::truncate(stderr, MAX_STDERR));
        }
        if self.tool == Tool::Perf && perf::not_permitted(stderr) {
            d = d.with_help(
                "allow sampling with `sysctl kernel.perf_event_paranoid=1` as root, or run as a \
                 user with CAP_PERFMON",
            );
        }
        d
    }
}

/// A profiler attached to a running program.
pub(crate) struct Session {
    profiler: Profiler,
    child: io::Result<Child>,
    _ignore: interrupt::Ignore,
}

impl Session {
    /// Reads the samples after the program has ended, writes the profile to the output directory
    /// and returns the summary. `tests` are the times of the tests of `emela test`.
    pub(crate) fn finish(self, tests: Option<&[TestTime]>) -> Result<String, Diagnostic> {
        let profiler = &self.profiler;
        let mut child = self.child.map_err(|err| profiler.spawn_error(&err))?;
        let stderr = child.stderr.take().map(read_to_end_on_thread);
        let status = child.wait().map_err(|err| profiler.spawn_error(&err))?;
        let stderr = join_reader(stderr);
        let stderr = String::from_utf8_lossy(&stderr);
        let names = Names::new(&profiler.symbols);
        let raw = profiler.raw();
        let ended_before = match profiler.tool {
            Tool::Sample => sample::ended_before(&stderr),
            Tool::Perf => perf::ended_before(&stderr),
        };
        let samples = if ended_before {
            // The program ended before the profiler was attached to it, so the profile misses all
            // of it.
            Vec::new()
        } else if !status.success() {
            return Err(profiler.failed(&stderr));
        } else {
            let read = match profiler.tool {
                Tool::Sample => sample::read(&raw, &profiler.executable, &names),
                Tool::Perf => perf::read(&profiler.command, &raw, &profiler.executable, &names),
            };
            read.map_err(|err| profiler.failed(&format!("{stderr}\n{err}")))?
        };
        let _ = std::fs::remove_file(&raw);
        let report = report::Report::new(&profiler.symbols, samples);
        let path = profiler.out_dir.join(PROFILE_FILE);
        std::fs::write(&path, report.folded()).map_err(|err| {
            Diagnostic::error(format!("cannot write output: {err}"))
                .with_code(code::CANNOT_WRITE_OUTPUT)
                .at(Location::Path(path.clone()))
        })?;
        Ok(report.summary(&path, tests))
    }
}

/// A frame of a sampled stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Frame {
    /// A C function of the program that comes from an Emela function: the index of its symbol.
    Emela { symbol: usize, inlined: bool },
    /// The rest of the executable: the runtime, the functions that the compiler makes for types
    /// (structural equality), and the C sources of the project.
    Runtime,
    /// Everything outside the executable: the C library and the loader.
    Libc,
}

/// A stack, from the outermost frame, and the number of its samples.
type Sample = (Vec<Frame>, u64);

/// The symbols by their names.
struct Names<'a> {
    by_symbol: HashMap<&'a str, usize>,
    by_c_name: HashMap<&'a str, usize>,
}

impl<'a> Names<'a> {
    fn new(symbols: &'a [Symbol]) -> Names<'a> {
        let index = |name: fn(&Symbol) -> &str| {
            symbols
                .iter()
                .enumerate()
                .map(|(i, s)| (name(s), i))
                .collect()
        };
        Names {
            by_symbol: index(|s| &s.symbol),
            by_c_name: index(|s| &s.c_name),
        }
    }

    /// The symbol that `name` names: a symbol, or a name in the emitted C. The C compiler adds a
    /// suffix to the parts and the copies it makes of a function (`Main.f.constprop.0`,
    /// `Main.f.cold`).
    fn get(&self, name: &str) -> Option<usize> {
        const CLONES: [&str; 6] = ["constprop", "isra", "part", "cold", "lto_priv", "llvm"];
        let find = |n: &str| {
            self.by_symbol
                .get(n)
                .or_else(|| self.by_c_name.get(n))
                .copied()
        };
        let mut rest = name;
        loop {
            if let Some(i) = find(rest) {
                return Some(i);
            }
            let (head, last) = rest.rsplit_once('.')?;
            let number = last.bytes().all(|b| b.is_ascii_digit());
            if !number && !CLONES.contains(&last) {
                return None;
            }
            rest = head;
        }
    }

    /// The frame of the function `name` of the executable.
    fn frame(&self, name: &str, inlined: bool) -> Frame {
        match self.get(name) {
            Some(symbol) => Frame::Emela { symbol, inlined },
            None => Frame::Runtime,
        }
    }
}

/// The text of [`SYMBOLS_FILE`].
pub(crate) fn symbols_table(symbols: &[Symbol]) -> String {
    symbols
        .iter()
        .map(|s| {
            let location = s.location.as_deref().unwrap_or_default();
            format!("{}\t{}\t{}\t{location}\n", s.symbol, s.c_name, s.path)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn symbol(symbol: &str, c_name: &str, path: &str, wrapper: bool) -> Symbol {
        Symbol {
            symbol: symbol.into(),
            c_name: c_name.into(),
            path: path.into(),
            location: Some("src/main.emel:1".into()),
            wrapper,
        }
    }

    #[test]
    fn names_are_symbols_or_c_names_without_the_suffixes_of_the_c_compiler() {
        let symbols = [
            symbol("Main.f", "e0_f", "Main.f", false),
            symbol("Main.f.part", "e1_part", "Main.f.part", false),
        ];
        let names = Names::new(&symbols);
        assert_eq!(names.get("Main.f"), Some(0));
        assert_eq!(names.get("e0_f"), Some(0));
        assert_eq!(names.get("Main.f.constprop.0.isra.1"), Some(0));
        // A local fn named `part`, not a part of `f`.
        assert_eq!(names.get("Main.f.part"), Some(1));
        assert_eq!(names.get("Main.g"), None);
        assert_eq!(names.get("em_drop"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_help_names_the_setting_when_sampling_is_not_permitted() {
        let profiler = Profiler::new(None, Path::new("out"), Path::new("out/main"), Vec::new());
        let d = profiler.failed("Error:\nAccess to performance monitoring is limited.\n");
        assert_eq!(d.code, Some("E9104"));
        assert_eq!(d.message, "`perf` failed to profile the program");
        assert!(d.notes[1].contains("kernel.perf_event_paranoid"), "{d:?}");
    }
}
