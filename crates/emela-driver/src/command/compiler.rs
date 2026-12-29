//! `emela compiler` (`[cmd.compiler]`): the stages of the compiler for a build tool, answered with
//! JSON.
//!
//! A request runs the pipeline up to the written output and stops there. What `emela build`, `run`
//! and `test` do after it (the C compiler, the JS host, wasmtime) is for the tool, and the answer
//! holds what the tool needs for it. The output is the one of `emela build` and `emela test`,
//! since both come from the same functions.

use std::path::{Path, PathBuf};

use emela_codegen_js::{SERVE_FILE, TEST_EVENT_PREFIX};
use serde_json::{Value, json};

use crate::backend::c::{C_EXECUTABLE, CC_FLAGS, CC_LIBS, CoreC};
use crate::backend::js::CoreJs;
use crate::backend::testing::{LowerTests, TestBackend, TestModule, emit_selected};
use crate::backend::wasm::CoreWasm;
use crate::check::analysis::Analysis;
use crate::diagnostic::code;
use crate::diagnostic::{
    Diagnostic, HELP_PREFIX, Location, Severity, Span, error_count, render::render,
};
use crate::frontend::{Lower, Typecheck};
use crate::library::Library;
use crate::output::lock::OutputLock;
use crate::output::{BuildOutput, host_files, imports, write_output};
use crate::pipeline::{Backend, CORE_DIR, Frontend, check, emit_output};
use crate::project::{Input, project_target};
use crate::run::{wasmtime_run_args, wasmtime_serve_args};
use crate::source::{Recording, SourceDb, absolute_path};
use crate::target::Target;

/// `api` of the answer. It goes up when a key is removed or changes its meaning, or when
/// `severity` or `outcome` gets a new value; a new key leaves it as it is.
pub const API_VERSION: u32 = 1;

/// What to write (`emela compiler emit`).
#[derive(Debug, Clone)]
pub struct EmitRequest {
    pub target: Target,
    pub out_dir: PathBuf,
    /// Whether an entry without `main` is E2009, as in `emela run`.
    pub require_main: bool,
    /// Write a program that runs tests instead of the entry.
    pub tests: Option<TestSelection>,
}

#[derive(Debug, Clone)]
pub struct TestSelection {
    /// A substring of test names; `None` selects all.
    pub filter: Option<String>,
}

/// One request: the version of the compiler, and the file system that has recorded what the
/// command read so far and records the rest (`inputs`). Each method returns the answer, and
/// whether there were no errors.
pub struct CompilerRequest<'a> {
    pub version: &'a str,
    pub fs: &'a Recording,
}

impl CompilerRequest<'_> {
    /// `emela compiler check`.
    pub fn check(&self, input: &Input, library: &Library) -> (String, bool) {
        let mut frontend = Typecheck::default().with_library(library);
        let (mut analysis, _) = check(self.fs, input, &mut frontend);
        if let Err(diagnostic) = project_target(self.fs, input) {
            analysis.diagnostics.insert(0, diagnostic);
        }
        self.analysis(input, &analysis, None)
    }

    /// `emela compiler emit`: writes the output that `request` asks for.
    pub fn emit(&self, input: &Input, library: &Library, request: &EmitRequest) -> (String, bool) {
        let mut c = CoreC::default();
        let (analysis, emitted) = match request.target {
            Target::Js => emit(self.fs, input, library, request, &mut CoreJs),
            Target::Native => emit(self.fs, input, library, request, &mut c),
            Target::Wasm => emit(self.fs, input, library, request, &mut CoreWasm::default()),
        };
        if analysis
            .diagnostics
            .iter()
            .any(|d| d.code == Some(code::CANNOT_WRITE_OUTPUT))
        {
            // Permissions or a file in the way, which are not inputs.
            self.fs.depends_on_more();
        }
        let output = emitted.map(|emitted| output_json(request, &emitted, c.sources()));
        self.analysis(input, &analysis, output)
    }

    /// Errors found before the stages run. `input` is the project, when it was determined.
    pub fn failure(
        &self,
        input: Option<&Input>,
        diagnostics: &[Diagnostic],
        sources: &SourceDb,
    ) -> (String, bool) {
        let rendered = render(diagnostics, sources, false);
        self.answer(input, diagnostics, sources, &rendered, None)
    }

    /// [`CompilerRequest::failure`] for an error that the other commands print as one line,
    /// without the number of errors after it: the manifest, the lockfile and the dependencies.
    pub fn line_failure(&self, input: &Input, message: &str) -> (String, bool) {
        let diagnostic = Diagnostic::error(message.to_owned());
        let rendered = format!("error: {message}\n");
        self.answer(
            Some(input),
            &[diagnostic],
            &SourceDb::new(),
            &rendered,
            None,
        )
    }

    fn analysis(
        &self,
        input: &Input,
        analysis: &Analysis,
        output: Option<Value>,
    ) -> (String, bool) {
        let rendered = render(&analysis.diagnostics, &analysis.sources, false);
        self.answer(
            Some(input),
            &analysis.diagnostics,
            &analysis.sources,
            &rendered,
            output,
        )
    }

    fn answer(
        &self,
        input: Option<&Input>,
        diagnostics: &[Diagnostic],
        sources: &SourceDb,
        rendered: &str,
        output: Option<Value>,
    ) -> (String, bool) {
        let ok = error_count(diagnostics) == 0;
        let answer = json!({
            "api": API_VERSION,
            "emela": self.version,
            "ok": ok,
            "diagnostics": diagnostics
                .iter()
                .map(|d| diagnostic_json(d, sources))
                .collect::<Vec<_>>(),
            "rendered": rendered,
            "project": input.map(|input| json!({
                "base": text(&input.base),
                "entry": input.entry.as_deref().map(text),
                "library_only": input.library_only,
                "single_file": input.single_file,
            })),
            "inputs": self.fs.inputs().map(|inputs| json!({
                "files": texts(&inputs.files),
                "dirs": texts(&inputs.dirs),
            })),
            "output": output,
        });
        (answer.to_string(), ok)
    }
}

struct Emitted {
    output: BuildOutput,
    http_service: bool,
    /// The names of the tests the output runs, and the number of the others.
    tests: Option<(Vec<String>, usize)>,
}

fn emit<B: Backend<emela_core::Module> + TestBackend<TestModule>>(
    fs: &Recording,
    input: &Input,
    library: &Library,
    request: &EmitRequest,
    backend: &mut B,
) -> (Analysis, Option<Emitted>) {
    let target = request.target;
    let mut backend = RecordHostFiles {
        fs,
        target,
        backend,
    };
    let Some(tests) = &request.tests else {
        let mut frontend = Lower::default().with_library(library).with_target(target);
        let (mut analysis, output) =
            emit_output(fs, input, &mut frontend, &mut backend, request.require_main);
        let emitted = output.and_then(|output| {
            let _lock = OutputLock::take(&request.out_dir, || {
                eprintln!(
                    "waiting for another `emela` that uses `{}`",
                    request.out_dir.display()
                );
            });
            match write_output(&request.out_dir, &output) {
                Ok(_) => Some(Emitted {
                    output,
                    http_service: frontend.is_http_service(),
                    tests: None,
                }),
                Err(diagnostic) => {
                    analysis.diagnostics.push(diagnostic);
                    None
                }
            }
        });
        return (analysis, emitted);
    };
    let mut frontend = LowerTests::default()
        .with_library(library)
        .with_target(target);
    let (mut analysis, program) = check(fs, input, &mut frontend);
    let emitted = emit_selected(
        &mut analysis,
        program,
        &mut backend,
        tests.filter.as_deref(),
        &request.out_dir,
    )
    .map(|emitted| Emitted {
        output: emitted.output,
        http_service: false,
        tests: Some((emitted.selected, emitted.filtered_out)),
    });
    (analysis, emitted)
}

/// A backend that records the host files of the program before it emits it.
struct RecordHostFiles<'a, B> {
    fs: &'a Recording,
    target: Target,
    backend: &'a mut B,
}

impl<B> RecordHostFiles<'_, B> {
    fn record(&self, module: &emela_core::Module, analysis: &Analysis) {
        // Only the JS output has copies: a C source is compiled where it is.
        let copied = self.target == Target::Js;
        let language = self.target.language();
        host_files::record(self.fs, module, &analysis.host_roots, language, copied);
    }
}

impl<B: Backend<emela_core::Module>> Backend<emela_core::Module> for RecordHostFiles<'_, B> {
    fn emit(
        &mut self,
        module: &emela_core::Module,
        analysis: &Analysis,
    ) -> Result<BuildOutput, Vec<Diagnostic>> {
        self.record(module, analysis);
        self.backend.emit(module, analysis)
    }
}

impl<B: TestBackend<TestModule>> TestBackend<TestModule> for RecordHostFiles<'_, B> {
    fn test_names(&self, program: &TestModule) -> Vec<String> {
        self.backend.test_names(program)
    }

    fn emit_tests(
        &mut self,
        program: &TestModule,
        selected: &[usize],
        analysis: &Analysis,
    ) -> Result<BuildOutput, Vec<Diagnostic>> {
        self.record(&program.module, analysis);
        self.backend.emit_tests(program, selected, analysis)
    }
}

fn output_json(request: &EmitRequest, emitted: &Emitted, c_sources: &[PathBuf]) -> Value {
    let output = &emitted.output;
    let entry = match request.target {
        Target::Js if emitted.http_service => Some(SERVE_FILE.to_owned()),
        Target::Js | Target::Wasm => Some(text(&output.entry)),
        // What runs is the executable, which the C compiler makes.
        Target::Native => None,
    };
    let packages = match (request.target, &entry) {
        (Target::Js, Some(entry)) => Some(imports::packages(output, entry)),
        _ => None,
    };
    let cc = (request.target == Target::Native).then(|| {
        json!({
            "flags": CC_FLAGS,
            "sources": texts(c_sources),
            "libs": CC_LIBS,
            "executable": C_EXECUTABLE,
        })
    });
    let wasmtime = (request.target == Target::Wasm).then(|| {
        let args = if emitted.http_service {
            wasmtime_serve_args()
        } else {
            wasmtime_run_args()
        };
        let args: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();
        json!({ "args": args })
    });
    json!({
        "target": request.target.name(),
        "dir": text(&absolute_path(&request.out_dir)),
        "entry": entry,
        "files": output.files.iter().map(|file| text(&file.path)).collect::<Vec<_>>(),
        "packages": packages,
        "http_service": emitted.http_service,
        "cc": cc,
        "wasmtime": wasmtime,
        "tests": emitted.tests.as_ref().map(|(names, filtered_out)| json!({
            "names": names,
            "filtered_out": filtered_out,
            "event_prefix": TEST_EVENT_PREFIX,
        })),
    })
}

fn diagnostic_json(diagnostic: &Diagnostic, sources: &SourceDb) -> Value {
    let mut labels: Vec<_> = diagnostic.labels.iter().collect();
    labels.sort_by_key(|l| (l.span.file, l.span.range.start(), l.span.range.end()));
    let labels: Vec<Value> = labels
        .iter()
        .map(|label| {
            json!({
                "message": label.message,
                "location": span_json(label.span, sources),
            })
        })
        .collect();
    let notes: Vec<String> = diagnostic
        .notes
        .iter()
        .map(|note| match note.strip_prefix(HELP_PREFIX) {
            Some(help) => format!("help: {help}"),
            None => format!("note: {note}"),
        })
        .collect();
    json!({
        "severity": match diagnostic.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        },
        "code": diagnostic.code,
        "message": diagnostic.message,
        "location": diagnostic.location.as_ref().map(|location| match location {
            Location::Span(span) => span_json(*span, sources),
            Location::File(file) => path_json(sources[*file].path()),
            Location::Path(path) => path_json(path),
        }),
        "labels": labels,
        "notes": notes,
    })
}

/// Lines and columns from 1, with the column in code points (`[diag]`). [`crate::SourceFile`]
/// counts it in bytes.
fn span_json(span: Span, sources: &SourceDb) -> Value {
    let file = &sources[span.file];
    let position = |offset| {
        let at = file.line_col(offset);
        let end = usize::from(offset);
        let before = &file.text()[end - at.col as usize..end];
        json!({ "line": at.line + 1, "column": before.chars().count() + 1 })
    };
    json!({
        "path": location_path(file.path()),
        "start": position(span.range.start()),
        "end": position(span.range.end()),
    })
}

/// A location that is a whole file or directory.
fn path_json(path: &Path) -> Value {
    json!({ "path": location_path(path), "start": null, "end": null })
}

/// A source bundled with the compiler is not a file, and keeps the path that diagnostics show
/// (`<core>/list.emel`).
fn location_path(path: &Path) -> String {
    if path.starts_with(CORE_DIR) {
        text(path)
    } else {
        text(&absolute_path(path))
    }
}

/// A path that is not Unicode is written with U+FFFD: JSON has no other form for it.
fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn texts(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|path| text(path)).collect()
}
