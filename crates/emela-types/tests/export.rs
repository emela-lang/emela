//! `@export` and `@entry` (spec 12.7, 12.8): boundary types and the effects of an exported fn.

use crate::common;

use crate::common::check_program_with;
use common::resolve_main;
use emela_resolve::hir::DefKind;
use emela_types::{CheckOptions, DiagnosticKind, add_entry_exports};

fn diagnostics(src: &str) -> Vec<DiagnosticKind> {
    let (mut program, entry, _) = resolve_main(src);
    add_entry_exports(&mut program, Some(entry));
    let options = CheckOptions {
        entry: Some(entry),
        ..CheckOptions::default()
    };
    check_program_with(&program, &options)
        .diags
        .into_iter()
        .map(|d| d.kind)
        .collect()
}

/// Every parameter and the return value of an `@export` fn are boundary types (E5101).
#[test]
fn export_parameters_and_return_are_boundary_types() {
    let found = diagnostics(
        r#"
@export(js, "f")
pub fn f(a: Int, b: List[Int]) -> List[Int] { b }
"#,
    );
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found
            .iter()
            .any(|d| matches!(d, DiagnosticKind::NotBoundary { ty, .. } if ty == "List[Int]")),
        "{found:?}"
    );
}

/// An `@external` type is a boundary type whatever its type arguments are (`[ext.boundary]`).
#[test]
fn external_types_are_boundary_types() {
    let found = diagnostics(
        r#"
import Std.Array.{Array}

@external
type Conn

@external
type Handle[A]

@export(js, "f")
pub fn f(a: Conn, b: Handle[Int], c: Array[Handle[List[Int]]]) -> Handle[fn() -> () fails {} uses {}] { panic("") }
"#,
    );
    assert!(found.is_empty(), "{found:?}");
}

/// A function type is not a boundary type, so an `@export` fn that is not an entry adapter has none
/// in its parameters or its return value (E5101, `[ext.export]`).
#[test]
fn an_exported_fn_has_no_function_type() {
    let found = diagnostics(
        r#"
@export(js, "f")
pub fn f(a: Int, g: fn(Int) -> Int fails {} uses {}) -> fn(Int) -> Int fails {} uses {} { g }
"#,
    );
    let rets: Vec<bool> = found
        .iter()
        .map(|d| match d {
            DiagnosticKind::NotBoundary { ty, ret, .. } if ty.starts_with("fn(Int)") => *ret,
            d => panic!("{d:?}"),
        })
        .collect();
    assert_eq!(rets, [false, true], "{found:?}");
}

/// The R of an `@export` fn is empty except for Async (E4301), with the export-specific context.
#[test]
fn export_effects_are_checked() {
    let found = diagnostics(
        r#"
effect Logger {
  fn info(msg: String) -> ()
}

@export(js, "f")
pub fn f() {
  logger <- Logger
  logger.info("x")
}
"#,
    );
    assert!(
        found.iter().any(|d| matches!(
            d,
            DiagnosticKind::UnhandledEffects { context: emela_types::EffectContext::Export { name, .. }, .. }
                if name == "f"
        )),
        "{found:?}"
    );
}

/// The E of an `@export` fn is empty, even when a `fails` clause declares it (E4301).
#[test]
fn export_errors_are_checked() {
    let found = diagnostics(
        r#"
error Timeout

@export(js, "f")
pub fn f() -> Int fails Timeout { fail Timeout }
"#,
    );
    assert!(
        found.iter().any(|d| matches!(
            d,
            DiagnosticKind::ExportFails { function, errors }
                if function == "f" && errors.as_str() == "Timeout"
        )),
        "{found:?}"
    );
}

/// `@entry` requires the fn to fit the adapter's first parameter, including its E and R (E5105).
#[test]
fn entry_checks_the_effects_of_the_function() {
    let adapter = r#"
error Timeout

@export(js, "default", "serve")
pub fn serve(app: fn(Int) -> Int fails {} uses {}) -> Int { app(1) }
"#;
    let ok = diagnostics(&format!(
        "{adapter}\n@entry(serve)\npub fn app(n: Int) -> Int {{ n }}\n"
    ));
    assert!(ok.is_empty(), "{ok:?}");

    let found = diagnostics(&format!(
        "{adapter}\n@entry(serve)\npub fn app(n: Int) -> Int fails Timeout {{ fail Timeout }}\n"
    ));
    assert!(
        found
            .iter()
            .any(|d| matches!(d, DiagnosticKind::EntryMismatch { .. })),
        "{found:?}"
    );
}

/// A type parameter is not a boundary type, and is shown by its name, not `'0`.
#[test]
fn export_boundary_types_show_type_parameter_names() {
    let found = diagnostics(
        r#"
@export(js, "f")
pub fn f[A](x: A) -> A { x }
"#,
    );
    assert!(
        found
            .iter()
            .any(|d| matches!(d, DiagnosticKind::NotBoundary { ty, .. } if ty == "A")),
        "{found:?}"
    );
}

/// An `@export` fn whose first parameter is a function type is an entry adapter: its first
/// parameter need not be a boundary type, but the others and the return value are (E5101).
#[test]
fn entry_adapter_skips_the_first_parameter() {
    let found = diagnostics(
        r#"
@export(js, "default", "serve")
pub fn serve(app: fn(List[Int]) -> Int fails {} uses {}, n: List[Int]) -> Int { app(n) }
"#,
    );
    // The first parameter's `List[Int]` is allowed; the second is not.
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found
            .iter()
            .any(|d| matches!(d, DiagnosticKind::NotBoundary { ty, .. } if ty == "List[Int]")),
        "{found:?}"
    );
}

/// An `@entry` whose adapter exports `main` twice gives two exports at the same place, the
/// `@entry`. The duplicate between them is reported there once, by [`add_entry_exports`], and
/// taking `main` of the launcher (`[target.js.module]`) is not reported again for it.
#[test]
fn an_entry_that_takes_main_twice_is_reported_once() {
    let (mut program, entry, _) = resolve_main(
        r#"
@export(js, "main")
@export(js, "main")
pub fn serve(app: fn(Int) -> Int fails {} uses {}) -> Int { app(1) }

@entry(serve)
pub fn app(n: Int) -> Int { n }

fn main() { () }
"#,
    );
    let mut found = add_entry_exports(&mut program, Some(entry));
    let main = program
        .defs
        .iter()
        .find(|(_, d)| d.name == "main" && d.kind == DefKind::Fn)
        .map(|(id, _)| id);
    let options = CheckOptions {
        entry: Some(entry),
        main,
        ..CheckOptions::default()
    };
    found.extend(check_program_with(&program, &options).diags);
    let kinds: Vec<DiagnosticKind> = found.into_iter().map(|d| d.kind).collect();
    assert_eq!(
        kinds,
        [DiagnosticKind::DuplicateExport {
            name: "main".into(),
            target: "js".into(),
        }]
    );
}

/// `ExitCode` of `Std.Process` is not a boundary type, so an `@export` fn cannot return it
/// (E5101, `[ext.export]`, `[api.std.process]`).
#[test]
fn exit_code_is_not_a_boundary_type() {
    let found = diagnostics(
        r#"
import Std.Process.{EXIT_SUCCESS, ExitCode}

@export(js, "f")
pub fn f() -> ExitCode { EXIT_SUCCESS }
"#,
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found.iter().any(
            |d| matches!(d, DiagnosticKind::NotBoundary { ty, ret: true, .. } if ty == "ExitCode")
        ),
        "{found:?}"
    );
}

/// An `@export` fn that is not an entry adapter is given only Async (`[effect.host]`): a
/// ProcessHost left in its R is E4301.
#[test]
fn export_is_not_given_process_host() {
    let found = diagnostics(
        r#"
@external(js, "./fs.mjs", "readText")
fn read_host(path: String) -> String uses { ProcessHost }

effect Files {
  fn read(path: String) -> String
}

handler SystemFiles: Files {
  fn read(path) { read_host(path) }
}

@export(js, "f")
pub fn f() -> String {
  files <- Files
  with SystemFiles { files.read("a") }
}
"#,
    );
    assert!(
        found.iter().any(|d| matches!(
            d,
            DiagnosticKind::UnhandledEffects { effects, context: emela_types::EffectContext::Export { name, .. }, .. }
                if name == "f" && effects == &["ProcessHost"]
        )),
        "{found:?}"
    );
}

/// An entry adapter whose first parameter's function type uses Async and a host kind may have
/// them in its R, and the fn made by `@entry` is given them (`[ext.entry]`). A fn that needs a
/// host effect the adapter does not declare does not fit it (E5105).
#[test]
fn entry_adapter_provides_its_host_effect() {
    let found = diagnostics(
        r#"
@external(js, "./fs.mjs", "readText")
fn read_host(path: String) -> String uses { ProcessHost }

@external(js, "./dom.mjs", "title")
fn title_host() -> String uses { PageHost }

effect Files {
  fn read(path: String) -> String
}

handler SystemFiles: Files {
  fn read(path) { read_host(path) }
}

handler PageFiles: Files {
  fn read(path) { title_host() }
}

@export(js, "default", "fetch")
pub fn serve(app: fn(String) -> String fails {} uses { Async, ProcessHost }, req: String) -> String
  uses { Async, ProcessHost } {
  files <- Files
  with SystemFiles { files.read(req) }
  app(req)
}

@entry(serve)
pub fn app(req: String) -> String {
  files <- Files
  with SystemFiles { files.read(req) }
}
"#,
    );
    assert!(found.is_empty(), "{found:?}");

    let found = diagnostics(
        r#"
@external(js, "./dom.mjs", "title")
fn title_host() -> String uses { PageHost }

effect Files {
  fn read(path: String) -> String
}

handler PageFiles: Files {
  fn read(path) { title_host() }
}

@export(js, "default", "fetch")
pub fn serve(app: fn(String) -> String fails {} uses { Async, ProcessHost }, req: String) -> String
  uses { Async, ProcessHost } {
  app(req)
}

@entry(serve)
pub fn app(req: String) -> String {
  files <- Files
  with PageFiles { files.read(req) }
}
"#,
    );
    assert!(
        found
            .iter()
            .any(|d| matches!(d, DiagnosticKind::EntryMismatch { .. })),
        "{found:?}"
    );
}
