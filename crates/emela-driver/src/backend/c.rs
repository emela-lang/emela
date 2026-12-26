//! The native target (`[target.native]`): the output stage that turns the Core IR into C with
//! emela-codegen-c, compiles it with the C compiler of the machine and runs the executable.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use emela_codegen_c::{
    BUNDLED_DIR, CError, CErrorKind, COutput, EMELA_H, EMELA_H_FILE, Entry, RUNTIME_C,
    RUNTIME_C_FILE, RUNTIME_H, RUNTIME_H_FILE, Symbol, TestEntry, compile_profiling,
    compile_with_lir,
};

use crate::backend::testing::{TestBackend, TestModule};
use crate::check::analysis::Analysis;
use crate::diagnostic::Diagnostic;
use crate::diagnostic::code;
use crate::output::{BuildOutput, OutputFile};
use crate::pipeline::{Backend, Runner};
use crate::profile::{Profiler, SYMBOLS_FILE, symbols_table};
use crate::run::{Output, RunOutput, native_command};

/// The emitted C program in the output directory. Its name is implementation-defined
/// (`[target.native.output]`).
pub const C_ENTRY_FILE: &str = "main.c";
/// The executable the C compiler makes in the output directory (`[target.native.output]`).
pub const C_EXECUTABLE: &str = "main";
/// The environment variable that names the C compiler; `cc` on PATH otherwise. The whole value
/// names one program and is not split at whitespace (`[target.native.cc]`).
pub const CC_ENV: &str = "EMELA_CC";
/// The environment variable that holds flags for the C compiler, split at whitespace and passed
/// after every source file (`[target.native.cc]`).
pub const CC_ARGS_ENV: &str = "EMELA_CC_ARGS";

/// The flags every native build gets, before the sources. `-std=c11`: the C sources of the
/// project are guaranteed C11 or later (`[target.native.cc]`); a later `-std=` in
/// `EMELA_CC_ARGS` overrides it. `-ffp-contract=off`: a multiplication and an addition of Float
/// are rounded one after the other, as on the other targets (`[target]`); GCC fuses them into one
/// rounding under `-std=gnu11` where the CPU has the instruction. `-fno-strict-aliasing`: the
/// runtime reads static objects through the type of a heap object. `-pthread`: completions may
/// come from other threads (spec 12.6). `-I.`: host C files include `"emela.h"` from the output
/// directory.
pub const CC_FLAGS: [&str; 6] = [
    "-std=c11",
    "-O2",
    "-ffp-contract=off",
    "-fno-strict-aliasing",
    "-pthread",
    "-I.",
];

/// The flags a profiling build adds (`[target.native.cc]`).
const PROFILING_CC_FLAGS: [&str; 2] = ["-g", "-fno-omit-frame-pointer"];

/// The libraries every native build links with, after the sources.
pub(crate) const CC_LIBS: [&str; 1] = ["-lm"];

/// Turns the Core IR into C and builds it with the C compiler (`emela build --target native`).
/// Host C files that external functions point to are compiled with it.
#[derive(Debug, Clone)]
pub struct CoreC {
    /// The C sources to compile, relative to the output directory or absolute: set by `emit`.
    sources: Vec<PathBuf>,
    /// The C compiler and the flags passed after the sources; [`cc_command`] if `None`.
    cc: Option<(PathBuf, Vec<String>)>,
    /// Whether the LIR optimisation passes run (`emela_lir::to_heap_with`). On by default.
    optimize: bool,
    /// Which LIR passes run (see [`emela_lir::opt::Options`]). The default: the M3 memory passes
    /// that pay for themselves run, as do switch normalisation and closure devirtualisation with
    /// closure SRA; drop specialisation, reuse and record SRA do not.
    lir_options: emela_lir::opt::Options,
    /// Whether to make a profiling build and run it under the profiler (`[cmd.profile]`).
    profiling: bool,
    /// The profiler to start instead of the one of the operating system (tests).
    profiler_command: Option<PathBuf>,
    /// Precompiled `emela_runtime.o` to link instead of compiling `emela_runtime.c` (tests).
    /// `None` by default, so a normal build compiles the runtime together with the emitted C in
    /// one invocation (`[target.native.cc]`). Ignored for profiling builds.
    runtime_object: Option<PathBuf>,
    /// The symbols of the functions, in a profiling build: set by `emit`.
    symbols: Vec<Symbol>,
    /// The output directory and the executable, set by `finish`.
    built: Option<(PathBuf, PathBuf)>,
}

impl Default for CoreC {
    fn default() -> Self {
        CoreC {
            sources: Vec::new(),
            cc: None,
            optimize: true,
            lir_options: emela_lir::opt::Options::default(),
            profiling: false,
            profiler_command: None,
            runtime_object: None,
            symbols: Vec::new(),
            built: None,
        }
    }
}

impl CoreC {
    /// Builds with the C compiler `cc` and the flags `flags`, passed where `EMELA_CC_ARGS` is,
    /// instead of [`cc_command`] (tests).
    pub fn with_cc(cc: impl Into<PathBuf>, flags: &[&str]) -> Self {
        CoreC {
            cc: Some((cc.into(), flags.iter().map(|f| (*f).to_owned()).collect())),
            ..CoreC::default()
        }
    }

    /// Turns the LIR optimisation passes on or off (`emela build --no-opt`).
    pub fn with_optimize(mut self, optimize: bool) -> Self {
        self.optimize = optimize;
        self
    }

    /// Chooses which LIR passes run, for a test or a tool that needs a pass the default build
    /// leaves off (`emela_lir::opt::LirRules`). It does not change the default backend.
    pub fn with_lir_options(mut self, options: emela_lir::opt::Options) -> Self {
        self.lir_options = options;
        self
    }

    /// The C sources to compile after `emit`, relative to the output directory or absolute.
    pub(crate) fn sources(&self) -> &[PathBuf] {
        &self.sources
    }

    /// Makes a profiling build, and runs it under the profiler of the operating system
    /// (`emela build --profile` and the others, `[cmd.profile]`).
    pub fn with_profiling(mut self, profiling: bool) -> Self {
        self.profiling = profiling;
        self
    }

    /// Starts `command` as the profiler of a profiling build (tests).
    pub fn with_profiler_command(mut self, command: impl Into<PathBuf>) -> Self {
        self.profiler_command = Some(command.into());
        self
    }

    /// Links the precompiled runtime object at `path` instead of compiling `emela_runtime.c`
    /// (tests). Without this (the default), every build compiles the runtime together with the
    /// emitted C in one invocation (`[target.native.cc]`). Ignored for profiling builds, which
    /// pass extra flags to the compiler.
    pub fn with_runtime_object(mut self, path: impl Into<PathBuf>) -> Self {
        self.runtime_object = Some(path.into());
        self
    }

    fn compile(
        &self,
        module: &emela_core::Module,
        entry: &Entry,
    ) -> Result<COutput, Vec<Diagnostic>> {
        let compile = if self.profiling {
            compile_profiling
        } else {
            compile_with_lir
        };
        compile(module, entry, self.optimize, self.lir_options).map_err(diagnostics)
    }

    fn profiler_of_build(&self) -> Option<Profiler> {
        let (out_dir, executable) = self.built.as_ref().filter(|_| self.profiling)?;
        Some(Profiler::new(
            self.profiler_command.clone(),
            out_dir,
            executable,
            self.symbols.clone(),
        ))
    }

    fn build(&mut self, out_dir: &Path) -> Result<PathBuf, Vec<Diagnostic>> {
        let (cc, flags) = self.cc.clone().unwrap_or_else(cc_command);
        let extra: &[&str] = if self.profiling {
            &PROFILING_CC_FLAGS
        } else {
            &[]
        };
        let mut sources = self.sources.clone();
        if !self.profiling
            && let Some(object) = &self.runtime_object
            && let Some(slot) = sources
                .iter_mut()
                .find(|p| p.as_path() == Path::new(RUNTIME_C_FILE))
        {
            *slot = object.clone();
        }
        let executable =
            build_executable(&cc, extra, &flags, out_dir, &sources).map_err(|d| vec![d])?;
        self.built = Some((out_dir.to_path_buf(), executable.clone()));
        Ok(executable)
    }

    fn output(&mut self, out: COutput) -> BuildOutput {
        let mut files = vec![
            OutputFile::new(C_ENTRY_FILE, out.main),
            OutputFile::new(RUNTIME_C_FILE, RUNTIME_C),
            OutputFile::new(RUNTIME_H_FILE, RUNTIME_H),
            OutputFile::new(EMELA_H_FILE, EMELA_H),
        ];
        self.sources = vec![PathBuf::from(C_ENTRY_FILE), PathBuf::from(RUNTIME_C_FILE)];
        for (path, contents) in out.bundled {
            let path = PathBuf::from(BUNDLED_DIR).join(path);
            self.sources.push(path.clone());
            files.push(OutputFile::new(path, contents));
        }
        self.sources
            .extend(out.host_files.into_iter().map(PathBuf::from));
        if self.profiling {
            files.push(OutputFile::new(SYMBOLS_FILE, symbols_table(&out.symbols)));
        }
        self.symbols = out.symbols;
        BuildOutput {
            files,
            entry: C_ENTRY_FILE.into(),
        }
    }
}

impl Backend<emela_core::Module> for CoreC {
    fn emit(
        &mut self,
        module: &emela_core::Module,
        _: &Analysis,
    ) -> Result<BuildOutput, Vec<Diagnostic>> {
        let out = self.compile(module, &Entry::Main)?;
        Ok(self.output(out))
    }

    fn finish(&mut self, out_dir: &Path, _entry: PathBuf) -> Result<PathBuf, Vec<Diagnostic>> {
        self.build(out_dir)
    }

    fn runner(&self) -> Runner {
        Runner::Native
    }

    fn profiler(&self) -> Option<Profiler> {
        self.profiler_of_build()
    }
}

impl TestBackend<TestModule> for CoreC {
    fn test_names(&self, program: &TestModule) -> Vec<String> {
        program.tests.iter().map(|t| t.name.clone()).collect()
    }

    fn emit_tests(
        &mut self,
        program: &TestModule,
        selected: &[usize],
        _: &Analysis,
    ) -> Result<BuildOutput, Vec<Diagnostic>> {
        let tests = selected
            .iter()
            .map(|&i| TestEntry {
                name: program.tests[i].name.clone(),
                function: program.tests[i].function,
            })
            .collect();
        let out = self.compile(&program.module, &Entry::Tests(tests))?;
        Ok(self.output(out))
    }

    fn finish(&mut self, out_dir: &Path, _entry: PathBuf) -> Result<PathBuf, Vec<Diagnostic>> {
        self.build(out_dir)
    }

    fn runner(&self) -> Runner {
        Runner::Native
    }

    fn profiler(&self) -> Option<Profiler> {
        self.profiler_of_build()
    }
}

/// emela-codegen-c's errors as diagnostics (spec `[target.native.unsupported]`). They have no location:
/// the Heap IR that codegen reads carries no source positions.
fn diagnostics(errors: Vec<CError>) -> Vec<Diagnostic> {
    errors
        .into_iter()
        .map(|e| {
            let d = Diagnostic::error(e.message);
            match e.kind {
                CErrorKind::Callback => d.with_code(code::CALLBACK_EXTERNAL),
                CErrorKind::BoundaryType => d.with_code(code::BOUNDARY_TYPE_ON_C),
                CErrorKind::Unsupported | CErrorKind::Internal => d,
            }
        })
        .collect()
}

/// The C compiler and the flags of `EMELA_CC_ARGS` (`[target.native.cc]`): `EMELA_CC` if it is
/// not only whitespace, as one program, otherwise `cc`.
pub(crate) fn cc_command_in(env: &dyn Fn(&str) -> Option<OsString>) -> (PathBuf, Vec<String>) {
    let program = env(CC_ENV)
        .filter(|v| !v.to_string_lossy().trim().is_empty())
        .map_or_else(|| PathBuf::from("cc"), PathBuf::from);
    let args = env(CC_ARGS_ENV)
        .map(|v| {
            v.to_string_lossy()
                .split_whitespace()
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    (program, args)
}

/// The C compiler and the flags of `EMELA_CC_ARGS`, from the environment of this process
/// ([`cc_command_in`]).
pub fn cc_command() -> (PathBuf, Vec<String>) {
    cc_command_in(&|key| std::env::var_os(key))
}

/// The command that compiles and links `sources` (relative to `dir`, or absolute) into the
/// executable `dir/main`, as every native build does (`[target.native.cc]`): the fixed flags,
/// `extra` (those of a profiling build), the sources, the math library, and then `args` (`EMELA_CC_ARGS`), so that they take precedence
/// and a library given there is linked after the sources that use it. `emela doctor` compiles its
/// test program with the same command.
pub(crate) fn cc_invocation(
    cc: &Path,
    extra: &[&str],
    args: &[String],
    dir: &Path,
    sources: &[PathBuf],
) -> Command {
    let mut command = Command::new(cc);
    command
        .args(CC_FLAGS)
        .args(extra)
        .arg("-o")
        .arg(C_EXECUTABLE)
        .args(sources)
        .args(CC_LIBS)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null());
    command
}

/// Compiles `sources` (relative to `out_dir`, or absolute) with `cc` into the executable
/// `out_dir/main`, with the flags `extra` before the sources and `args` after them. E9101 if cc cannot start, E9103 if it fails
/// (with its messages as a note).
pub fn build_executable(
    cc: &Path,
    extra: &[&str],
    args: &[String],
    out_dir: &Path,
    sources: &[PathBuf],
) -> Result<PathBuf, Diagnostic> {
    let output = cc_invocation(cc, extra, args, out_dir, sources)
        .output()
        .map_err(|err| cc_spawn_error(cc, &err))?;
    if !output.status.success() {
        let messages = String::from_utf8_lossy(&output.stderr);
        // The emitted files are implementation-defined, so the message names none of them
        // (`[target.native.cc]`).
        let mut d = Diagnostic::error(format!(
            "`{}` failed to compile the output of target `native`",
            cc.display(),
        ))
        .with_code(code::CC_FAILED);
        let messages = messages.trim();
        if !messages.is_empty() {
            d = d.with_note(truncate(messages, 4000));
        }
        return Err(d);
    }
    Ok(out_dir.join(C_EXECUTABLE))
}

pub(crate) fn truncate(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n...", &text[..end])
}

/// E9101 (`[target.native.cc]`). A program with whitespace in its name came from `EMELA_CC`, and
/// most likely carries flags, so the help points to `EMELA_CC_ARGS`.
fn cc_spawn_error(cc: &Path, err: &io::Error) -> Diagnostic {
    let d = Diagnostic::error(format!("cannot start `{}`: {err}", cc.display()))
        .with_code(code::TOOL_UNAVAILABLE);
    if has_whitespace(cc) {
        d.with_help(cc_args_help())
    } else if err.kind() == io::ErrorKind::NotFound {
        d.with_help(cc_missing_help())
    } else {
        d
    }
}

fn has_whitespace(program: &Path) -> bool {
    program.to_string_lossy().contains(char::is_whitespace)
}

/// Runs the executable `program` with `args`.
pub fn run_native(
    program: &Path,
    args: &[OsString],
    output: Output,
) -> Result<RunOutput, Diagnostic> {
    native_command(program, args).run(output)
}

pub(crate) fn cc_missing_help() -> String {
    format!("install a C11 compiler and add it to PATH as `cc`, or set {CC_ENV} to the compiler")
}

/// The help of E9101 when the value of `EMELA_CC` contains whitespace (`[target.native.cc]`).
pub(crate) fn cc_args_help() -> String {
    format!("{CC_ENV} names only the compiler; pass flags in {CC_ARGS_ENV}")
}

/// The help of E9101 for the program `cc`: [`cc_args_help`] when its name contains whitespace,
/// otherwise [`cc_missing_help`].
pub(crate) fn cc_unavailable_help(cc: &Path) -> String {
    if has_whitespace(cc) {
        cc_args_help()
    } else {
        cc_missing_help()
    }
}

/// Compiles the embedded C runtime into a relocatable object at `object` inside `stage_dir`,
/// using the same fixed flags ([`CC_FLAGS`]) and trailing `args` as [`build_executable`] (tests).
/// `stage_dir` must exist; the runtime sources are written there for the compilation.
pub fn compile_runtime_object(
    cc: &Path,
    args: &[String],
    stage_dir: &Path,
    object: &Path,
) -> Result<(), Diagnostic> {
    std::fs::write(stage_dir.join(RUNTIME_C_FILE), RUNTIME_C)
        .and_then(|()| std::fs::write(stage_dir.join(RUNTIME_H_FILE), RUNTIME_H))
        .and_then(|()| std::fs::write(stage_dir.join(EMELA_H_FILE), EMELA_H))
        .map_err(|err| Diagnostic::error(format!("cannot write runtime sources: {err}")))?;
    let output = Command::new(cc)
        .args(CC_FLAGS)
        .arg("-c")
        .arg(RUNTIME_C_FILE)
        .arg("-o")
        .arg(object)
        .args(args)
        .current_dir(stage_dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| cc_spawn_error(cc, &err))?;
    if !output.status.success() {
        let messages = String::from_utf8_lossy(&output.stderr);
        let mut d = Diagnostic::error(format!(
            "`{}` failed to compile the output of target `native`",
            cc.display(),
        ))
        .with_code(code::CC_FAILED);
        let messages = messages.trim();
        if !messages.is_empty() {
            d = d.with_note(truncate(messages, 4000));
        }
        return Err(d);
    }
    Ok(())
}
