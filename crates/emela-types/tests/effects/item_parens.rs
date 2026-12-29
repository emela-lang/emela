//! Whether an item of a `with` or a layer, or the right of `by`, has parentheses
//! (`[effect.with]`).

use super::render_effects;

/// The declarations the programs here open: a handler of each kind that has parentheses, and one
/// that has none.
const DECLS: &str = r#"
effect Log {
  fn info(msg: String) -> ()
}

effect Audit of Log

effect Read {
  fn read() -> String
}

effect Cell[S] {
  fn get() -> S
  fn put(value: S) -> ()
}

effect Files {
  handler Scratch(): Read
}

effect SourceFiles of Files

effect Source of Read

handler Plain: Log {
  fn info(msg) { () }
}

handler Empty(): Log {
  fn info(msg) { () }
}

handler Constant[S](): Cell[S] {
  fn get() { panic("none") }
  fn put(value) { () }
}

handler WithInit: Log {
  init { Self }
  fn info(msg) { () }
}

handler WithFields(n: Int): Log {
  init { Self(n: 1) }
  fn info(msg) { () }
}

handler WithRelease: Log {
  fn info(msg) { () }
  release { () }
}

handler Blank[S]: Cell[S] {
  init { Self }
  fn get() { panic("none") }
  fn put(value) { () }
}

handler Disk: Files {
  handler Scratch(): Read {
    fn read() { "" }
  }
}

handler Fixed: Read {
  fn read() { "" }
}

layer App {
  Plain
}

layer AppParens() {
  Plain
}

fn log() {
  log <- Log
  log.info("a")
}
"#;

fn check(imports: &str, src: &str) -> String {
    render_effects(&format!("{imports}{DECLS}{src}"))
}

/// The lines of the diagnostics only.
fn diagnostics(imports: &str, src: &str) -> String {
    check(imports, src)
        .lines()
        .filter(|l| l.starts_with('`') || l.starts_with("resolve:"))
        .map(|l| format!("{l}\n"))
        .collect()
}

const BUILTIN: &str = "import Std.Task.{Tasks}\n";

/// What makes or runs something has parentheses, also without arguments: a handler that has an
/// init, fields or a release, a built-in handler, a layer and a handler member. Each item is
/// written in every place that takes it: a `with`, a named item, a layer, and the right of `by`.
const OPENED: &[(&str, &str, &[Place])] = &[
    ("WithInit", "WithInit", &[With, Named, Layer, By]),
    ("WithFields", "WithFields", &[With, Named, Layer, By]),
    ("WithRelease", "WithRelease", &[With, Named, Layer, By]),
    ("Blank[Int]", "Blank", &[With, Named, Layer]),
    ("App", "App", &[With, Layer]),
    ("AppParens", "AppParens", &[With, Layer]),
    // In a named item, the name without parentheses is the effect (`bind_by_name.rs`).
    ("Tasks", "Tasks", &[With, Layer]),
    (
        "Files.Scratch",
        "Files.Scratch",
        &[With, Named, Layer, BySource],
    ),
    (
        "SourceFiles.Scratch",
        "SourceFiles.Scratch",
        &[With, Named, BySource],
    ),
];

/// What only provides effects has none: a handler with only operations and inner handlers, also
/// when its declaration has parentheses.
const PROVIDED: &[(&str, &str, &[Place])] = &[
    ("Plain", "Plain", &[With, Named, Layer, By]),
    ("Empty", "Empty", &[With, Named, Layer, By]),
    ("Constant[Int]", "Constant", &[With, Named, Layer]),
    ("Disk", "Disk", &[With, Named, Layer]),
];

#[derive(Debug, Clone, Copy)]
enum Place {
    With,
    Named,
    Layer,
    /// Right of `by`, for a label of Log.
    By,
    /// Right of `by`, for a label of Read.
    BySource,
}
use Place::*;

/// A program that opens `item` at `place` and has no other mistake.
fn program(item: &str, place: Place) -> String {
    match place {
        With => format!("fn f() {{\n  with {item} {{ () }}\n}}\n"),
        Named => format!("fn f() {{\n  with x = {item} {{ () }}\n}}\n"),
        Layer => format!("layer Opened {{\n  {item}\n}}\n"),
        By => format!(
            "fn audit() {{\n  audit <- Audit\n  audit.info(\"a\")\n}}\n\nfn f() {{\n  with Audit by {item} {{ audit() }}\n}}\n"
        ),
        BySource => format!(
            "fn source() {{\n  source <- Source\n  source.read()\n}}\n\nfn f() {{\n  with Source by {item} {{ source() }}\n}}\n"
        ),
    }
}

#[test]
fn what_runs_something_has_parentheses() {
    for &(item, name, places) in OPENED {
        for &place in places {
            let src = program(&format!("{item}()"), place);
            assert_eq!(diagnostics(BUILTIN, &src), "", "{src}");
        }
        for &place in places {
            let src = program(item, place);
            let at = item.split('[').next().unwrap();
            let kind = match name {
                "App" | "AppParens" => "layer",
                name if name.contains('.') => "handler member",
                _ => "handler",
            };
            assert_eq!(
                diagnostics(BUILTIN, &src),
                format!("`{at}` ItemWithoutParens {{ name: \"{name}\", kind: \"{kind}\" }}\n"),
                "{src}"
            );
        }
    }
}

#[test]
fn what_only_provides_effects_has_none() {
    for &(item, name, places) in PROVIDED {
        for &place in places {
            let src = program(item, place);
            assert_eq!(diagnostics(BUILTIN, &src), "", "{src}");
            let src = program(&format!("{item}()"), place);
            assert_eq!(
                diagnostics(BUILTIN, &src),
                format!(
                    "`()` UnexpectedInitArgs {{ name: \"{name}\", kind: \"handler\", parens: false }}\n"
                ),
                "{src}"
            );
        }
    }
}

/// An item without the parentheses it has to have is checked as with them: the types,
/// E and R are the same.
#[test]
fn an_item_without_parentheses_is_opened_as_with_them() {
    let without_warnings = |src: &str| -> String {
        check(BUILTIN, src)
            .lines()
            .filter(|l| !l.contains("ItemWithoutParens"))
            .map(|l| format!("{l}\n"))
            .collect::<String>()
            .replace("()", "")
    };
    for &(item, _, places) in OPENED {
        for &place in places {
            assert_eq!(
                without_warnings(&program(item, place)),
                without_warnings(&program(&format!("{item}()"), place)),
                "{item} {place:?}"
            );
        }
    }
}

/// An argument given to an init or a layer without parameters is E4104, and the parentheses stay.
/// A label takes neither, on either side of `by`, and neither does an effect right of `by`.
/// Where arguments are missing, only E4104 is reported.
#[test]
fn arguments_and_parentheses_that_do_not_fit() {
    let src = r#"
handler Remote(url: String): Log {
  init(url: String) { Self(url:) }
  fn info(msg) { () }
}

layer Live(url: String) {
  Remote(url:)
}

fn audit() {
  audit <- Audit
  audit.info("a")
}

fn f() {
  with WithInit(1) { log() }
  with App(1) { log() }
  with Plain(1) { log() }
  with Plain, Audit by Log { audit() }
  with Plain, Audit by Log() { audit() }
  with Plain, Audit() by Log { audit() }
  with Audit() { log() }
  with Remote { log() }
  with Live { log() }
  with Audit by Remote { audit() }
}
"#;
    insta::assert_snapshot!(diagnostics(BUILTIN, src));
}

/// `[module.resolution]`: the name of a built-in handler that is also the name of its effect is
/// the handler where parentheses follow, and the effect everywhere else, a named item included. In
/// an item without a name, the name without parentheses is reported as that of the handler.
#[test]
fn the_name_of_a_built_in_handler_and_its_effect() {
    insta::assert_snapshot!(render_effects(
        r#"
import Std.Queue.{Queue}
import Std.Task.{Tasks}

fn wait(tasks: use Tasks[{}, {}]) -> Int { tasks.start(|| 1).join() }

fn by_effect() uses { Tasks[{}, {}] } {
  tasks <- Tasks[{}, {}]
  tasks.start(|| 1).join()
}

fn opened() {
  with tasks = Tasks(), q = Queue(capacity: 1) {
    q.offer(wait(tasks))
  }
}

fn opened_by_name() {
  with Tasks() { by_effect() }
}

fn without_parentheses() {
  with tasks = Tasks { wait(tasks) }
}

fn missing() {
  with q = Queue { q.offer(1) }
}
"#
    ));
}
