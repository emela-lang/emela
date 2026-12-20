//! `emela compiler`: the stages of the compiler for a build tool, answered with JSON.
//!
//! A request runs the pipeline up to the written output and stops there. What `emela build`, `run`
//! and `test` do after it (the C compiler, the JS host, wasmtime) is for the tool, and the answer
//! holds what the tool needs for it: the entry, the command line of the C compiler, and the names
//! of the tests. The output is the one of `emela build` and `emela test`, since both come from the
//! same functions.
//!
//! This is not in the specification, and the answer may change in any version. [`API_VERSION`]
//! tells a tool whether it can read the answer.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::backend::c::{C_EXECUTABLE, CC_FLAGS, CC_LIBS, CoreC};
use crate::backend::js::CoreJs;
use crate::backend::testing::{LowerTests, TestBackend, TestModule, emit_selected};
use crate::backend::wasm::CoreWasm;
use crate::check::analysis::Analysis;
use crate::diagnostic::{Diagnostic, Location, Severity, Span, error_count, render};
use crate::frontend::{Lower, Typecheck};
use crate::output::BuildOutput;
use crate::output::host_files::{POMES_DIR, PROJECT_DIR, TESTS_DIR};
use crate::pipeline::{Backend, Frontend, check, emit_with};
use crate::project::{Input, project_target};
use crate::source::{FileSystem, SourceDb};
use crate::target::Target;

/// The version of the answers. It goes up when a key is removed or changes its meaning; a new key
/// leaves it as it is.
pub const API_VERSION: u32 = 2;

/// What to write (`emela compiler emit`).
#[derive(Debug, Clone)]
pub struct EmitRequest {
    pub target: Target,
    pub out_dir: PathBuf,
    /// Whether the optimisation passes of the IRs run.
    pub optimize: bool,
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

/// The answer of `emela compiler check`, and whether there were no errors.
pub fn check_response(fs: &dyn FileSystem, input: &Input, version: &str) -> (String, bool) {
    let (mut analysis, _) = check(fs, input, &mut Typecheck::default());
    if let Err(diagnostic) = project_target(fs, input) {
        analysis.diagnostics.insert(0, diagnostic);
    }
    answer(version, input, &analysis, None)
}

/// Writes the output that `request` asks for. The answer of `emela compiler emit`, and whether
/// there were no errors. `output` is null if there were errors, and for a library, which has no
/// output (`[cmd.build]`).
pub fn emit_response(
    fs: &dyn FileSystem,
    input: &Input,
    request: &EmitRequest,
    version: &str,
) -> (String, bool) {
    // The entry and the C sources are relative to the output directory, so the tool may start the
    // C compiler there (`-I.`).
    let mut c = CoreC::default().with_optimize(request.optimize);
    let (analysis, emitted) = match request.target {
        Target::Js => emit(fs, input, request, &mut CoreJs),
        Target::Native => emit(fs, input, request, &mut c),
        Target::Wasm => emit(
            fs,
            input,
            request,
            &mut CoreWasm::default().with_optimize(request.optimize),
        ),
    };
    let output = emitted.map(|emitted| {
        let cc = (request.target == Target::Native).then(|| {
            json!({
                "flags": CC_FLAGS,
                "sources": c.sources(),
                "libs": CC_LIBS,
                "executable": C_EXECUTABLE,
            })
        });
        json!({
            "target": request.target.name(),
            "dir": request.out_dir,
            "entry": emitted.output.entry,
            "files": emitted.output.files.iter().map(|f| &f.path).collect::<Vec<_>>(),
            "digest": (!has_host_files(&emitted.output, c.sources()))
                .then(|| digest(&emitted.output)),
            "packages": packages(&emitted.output),
            "http_service": emitted.http_service,
            "cc": cc,
            "tests": emitted.tests,
        })
    });
    answer(version, input, &analysis, output)
}

/// Whether `output` has host files of the program, which may include or import any file: one for C
/// is compiled where it is, and one for JS is copied but may import a package.
fn has_host_files(output: &BuildOutput, c_sources: &[PathBuf]) -> bool {
    let copied = output.files.iter().any(|file| {
        [PROJECT_DIR, TESTS_DIR, POMES_DIR]
            .iter()
            .any(|dir| file.path.starts_with(dir))
    });
    copied || c_sources.iter().any(|source| source.is_absolute())
}

/// The packages that the JS output imports, from `@external` with the name of a package: what a
/// tool has to find outside of the output. The modules of the host (`node:`) are not among them.
/// Empty for the other targets.
fn packages(output: &BuildOutput) -> Vec<&str> {
    let mut names: Vec<&str> = output
        .files
        .iter()
        .filter(|file| file.path.extension().is_some_and(|e| e == "mjs"))
        .flat_map(|file| file.text().lines())
        .filter(|line| line.starts_with("import "))
        .filter_map(|line| line.split('"').nth(1))
        .filter(|from| !["./", "../", "node:"].iter().any(|p| from.starts_with(p)))
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// A hash of the paths and the contents of everything in `output`: a tool that has only read the
/// output and its packages need not run again while they stay the same. The length in front of each part keeps the
/// parts apart.
fn digest(output: &BuildOutput) -> String {
    let mut files: Vec<_> = output.files.iter().collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut hash = Sha256::new();
    for file in files {
        for part in [file.path.as_os_str().as_encoded_bytes(), &file.contents] {
            hash.update((part.len() as u64).to_le_bytes());
            hash.update(part);
        }
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The answer to a request that has no input to work on: a path that does not exist, dependencies
/// that cannot be fetched, an unknown target.
pub fn failure_response(version: &str, diagnostics: &[Diagnostic], sources: &SourceDb) -> String {
    let rendered = rendered(diagnostics, sources);
    failure_with(version, diagnostics, sources, &rendered)
}

/// [`failure_response`] for an error that the other commands print as a line, without the number
/// of errors after it: the manifest, the lockfile and the dependencies.
pub fn line_failure_response(version: &str, message: &str) -> String {
    let diagnostic = Diagnostic::error(message.to_owned());
    let rendered = format!("error: {message}\n");
    failure_with(version, &[diagnostic], &SourceDb::new(), &rendered)
}

fn failure_with(
    version: &str,
    diagnostics: &[Diagnostic],
    sources: &SourceDb,
    rendered: &str,
) -> String {
    to_text(&json!({
        "api": API_VERSION,
        "emela": version,
        "ok": false,
        "diagnostics": diagnostics_json(diagnostics, sources),
        "rendered": rendered,
        "project": null,
        "sources": [],
        "output": null,
    }))
}

struct Emitted {
    output: BuildOutput,
    http_service: bool,
    /// The tests the output runs, or null.
    tests: Value,
}

fn emit<B: Backend<emela_core::Module> + TestBackend<TestModule>>(
    fs: &dyn FileSystem,
    input: &Input,
    request: &EmitRequest,
    backend: &mut B,
) -> (Analysis, Option<Emitted>) {
    let Some(tests) = &request.tests else {
        let mut frontend = Lower::default()
            .with_target(request.target)
            .with_optimize(request.optimize);
        let (analysis, emitted) = emit_with(
            fs,
            input,
            &mut frontend,
            backend,
            &request.out_dir,
            request.require_main,
        );
        let emitted = emitted.map(|(output, _)| Emitted {
            output,
            http_service: frontend.is_http_service(),
            tests: Value::Null,
        });
        return (analysis, emitted);
    };
    let mut frontend = LowerTests::default()
        .with_target(request.target)
        .with_optimize(request.optimize);
    let (mut analysis, program) = check(fs, input, &mut frontend);
    let emitted = emit_selected(
        &mut analysis,
        program,
        backend,
        tests.filter.as_deref(),
        &request.out_dir,
    )
    .map(|emitted| Emitted {
        output: emitted.output,
        http_service: false,
        tests: json!({
            "names": emitted.selected,
            "filtered_out": emitted.filtered_out,
            "event_prefix": emela_codegen_js::TEST_EVENT_PREFIX,
        }),
    });
    (analysis, emitted)
}

fn answer(
    version: &str,
    input: &Input,
    analysis: &Analysis,
    output: Option<Value>,
) -> (String, bool) {
    let ok = error_count(&analysis.diagnostics) == 0;
    let text = to_text(&json!({
        "api": API_VERSION,
        "emela": version,
        "ok": ok,
        "diagnostics": diagnostics_json(&analysis.diagnostics, &analysis.sources),
        "rendered": rendered(&analysis.diagnostics, &analysis.sources),
        "project": {
            "base": input.base,
            "entry": input.entry,
            "library_only": input.library_only,
            "single_file": input.single_file,
        },
        "sources": sources(analysis),
        "output": output,
    }));
    (text, ok)
}

/// The `.emel` files that were read, without the modules bundled with the compiler. The files
/// `@external` points to and `Pome.toml` are not among them.
fn sources(analysis: &Analysis) -> Vec<&Path> {
    analysis
        .files
        .iter()
        .filter(|&(module, _)| !analysis.modules.is_core(module))
        .map(|(_, &file)| analysis.sources[file].path())
        .collect()
}

/// What `emela build` writes to standard error, without color.
fn rendered(diagnostics: &[Diagnostic], sources: &SourceDb) -> String {
    render::render(diagnostics, sources, false)
}

fn diagnostics_json(diagnostics: &[Diagnostic], sources: &SourceDb) -> Vec<Value> {
    diagnostics
        .iter()
        .map(|d| {
            let labels: Vec<Value> = d
                .labels
                .iter()
                .map(|label| {
                    json!({
                        "message": label.message,
                        "location": span_json(label.span, sources),
                    })
                })
                .collect();
            json!({
                "severity": match d.severity {
                    Severity::Error => "error",
                    Severity::Warning => "warning",
                },
                "code": d.code,
                "message": d.message,
                "location": d.location.as_ref().map(|location| match location {
                    Location::Span(span) => span_json(*span, sources),
                    Location::File(file) => path_json(sources[*file].path()),
                    Location::Path(path) => path_json(path),
                }),
                "labels": labels,
                "notes": d.notes,
            })
        })
        .collect()
}

/// `start` and `end` are positions from 1, with the column in UTF-8 bytes.
fn span_json(span: Span, sources: &SourceDb) -> Value {
    let file = &sources[span.file];
    let position = |offset| {
        let at = file.line_col(offset);
        json!({ "line": at.line + 1, "column": at.col + 1 })
    };
    json!({
        "path": file.path(),
        "start": position(span.range.start()),
        "end": position(span.range.end()),
    })
}

/// A location that is a whole file or directory.
fn path_json(path: &Path) -> Value {
    json!({ "path": path, "start": null, "end": null })
}

fn to_text(value: &Value) -> String {
    serde_json::to_string(value).expect("a JSON value is always written")
}
