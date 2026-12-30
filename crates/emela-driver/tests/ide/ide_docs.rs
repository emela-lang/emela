//! Doc comments in IDE queries, including private definitions, dependencies and std.

use std::path::Path;

use emela_driver::{
    Analysis, Dependencies, DependencyPome, DependencyRef, Frontend, Input, MemoryFiles, Typecheck,
    TypedProgram, check_with_all_std,
};
use line_index::TextSize;

const MAIN: &str = "/app/src/main.emel";
type Ide = Typecheck;

fn checked(fs: &MemoryFiles, dependencies: Dependencies) -> (Analysis, TypedProgram) {
    let mut input = Input::resolve(fs, Path::new("/app")).unwrap();
    input.dependencies = dependencies;
    let (analysis, program) = check_with_all_std(fs, &input, &mut Typecheck::default());
    (analysis, program.unwrap())
}

fn at(text: &str, needle: &str, within: usize) -> TextSize {
    ((text.find(needle).unwrap() + within) as u32).into()
}

fn hover_doc(
    analysis: &Analysis,
    program: &TypedProgram,
    text: &str,
    needle: &str,
    within: usize,
) -> String {
    let file = analysis.sources.file_id(Path::new(MAIN)).unwrap();
    let hover = Ide::hover(program, analysis, file, at(text, needle, within))
        .unwrap_or_else(|| panic!("no hover: {needle}"));
    hover
        .contents
        .split_once("\n\n---\n\n")
        .unwrap_or_else(|| panic!("{needle}: {hover:?}"))
        .1
        .to_owned()
}

const PRIVATE: &str = r#"## A private function.
##
##     twice(2)
fn twice(x: Int) -> Int { x + x }

## A private record.
type Point(
  ## Horizontal distance.
  x: Int,
)

## A private enum.
enum Shape {
  ## A point variant.
  Dot(
    ## Variant payload.
    point: Point,
  )
}

## A private error.
error Missing(
  ## Missing key.
  key: Int,
)

## A private effect.
effect Log {
  ## Logs a value.
  fn write(value: Int) -> ()
}

## A private handler.
handler Silent(prefix: Int): Log {
  ## Initializes logging.
  init { Self(prefix: 0) }
  ## Releases logging.
  release { () }
  ## Implements logging.
  fn write(value) { () }
}

## A private layer.
layer Logging { Silent() }

## A private trait.
trait Measure {
  ## Measures the value.
  fn measure(self) -> Int
}

## Measures points.
impl Point: Measure {
  ## A concrete measure.
  fn measure(self) { self.x }
}

## A private constant.
const LIMIT = 4

fn main() -> Int {
  p = Point(x: LIMIT)
  with Logging() {
    log <- Log
    log.write(p.x)
    twice(Measure.measure(p))
  }
}
"#;

#[test]
fn private_declarations_children_and_references() {
    let fs = MemoryFiles::new([("/app/Pome.toml", ""), (MAIN, PRIVATE)]);
    let (analysis, program) = checked(&fs, Dependencies::default());
    assert_eq!(
        analysis
            .diagnostics
            .iter()
            .filter(|d| d.severity == emela_driver::Severity::Error)
            .count(),
        0
    );
    for (needle, within, expected) in [
        ("fn twice", 3, "A private function.\n\n    twice(2)"),
        ("twice(Measure", 0, "A private function.\n\n    twice(2)"),
        ("type Point", 5, "A private record."),
        ("Point(x: LIMIT)", 0, "A private record."),
        ("\n  x: Int", 3, "Horizontal distance."),
        ("p.x)", 2, "Horizontal distance."),
        ("enum Shape", 5, "A private enum."),
        ("Dot(", 0, "A point variant."),
        ("point: Point", 0, "Variant payload."),
        ("error Missing", 6, "A private error."),
        ("key: Int", 0, "Missing key."),
        ("effect Log", 7, "A private effect."),
        ("fn write(value: Int)", 3, "Logs a value."),
        ("log.write", 4, "Logs a value."),
        ("handler Silent", 8, "A private handler."),
        ("fn write(value)", 3, "Implements logging."),
        ("init {", 0, "Initializes logging."),
        ("release {", 0, "Releases logging."),
        ("impl Point: Measure", 0, "Measures points."),
        ("layer Logging", 6, "A private layer."),
        ("trait Measure", 6, "A private trait."),
        ("fn measure(self) ->", 3, "Measures the value."),
        ("Measure.measure(p)", 8, "Measures the value."),
        ("fn measure(self) {", 3, "A concrete measure."),
        ("const LIMIT", 6, "A private constant."),
    ] {
        assert_eq!(
            hover_doc(&analysis, &program, PRIVATE, needle, within),
            expected,
            "{needle}"
        );
    }
    let file = analysis.sources.file_id(Path::new(MAIN)).unwrap();
    let items = Ide::complete(&program, &analysis, file, at(PRIVATE, "twice(Measure", 0));
    for (name, doc) in [
        ("twice", "A private function.\n\n    twice(2)"),
        ("Point", "A private record."),
        ("Dot", "A point variant."),
        ("LIMIT", "A private constant."),
    ] {
        assert_eq!(
            items
                .iter()
                .find(|i| i.label == name)
                .unwrap()
                .documentation
                .as_deref(),
            Some(doc)
        );
    }
    let labels = Ide::complete(&program, &analysis, file, at(PRIVATE, "Point(x: LIMIT)", 6));
    assert_eq!(labels[0].label, "x:");
    assert_eq!(
        labels[0].documentation.as_deref(),
        Some("Horizontal distance.")
    );
    let fields = Ide::complete(&program, &analysis, file, at(PRIVATE, "p.x)", 2));
    assert_eq!(fields[0].label, "x");
    assert_eq!(
        fields[0].documentation.as_deref(),
        Some("Horizontal distance.")
    );
    let methods = Ide::complete(
        &program,
        &analysis,
        file,
        at(PRIVATE, "Measure.measure(p)", 8),
    );
    assert_eq!(
        methods[0].documentation.as_deref(),
        Some("Measures the value.")
    );
    let sig =
        Ide::signature_help(&program, &analysis, file, at(PRIVATE, "log.write(p.x)", 10)).unwrap();
    assert_eq!(sig.documentation.as_deref(), Some("Logs a value."));
}

/// The doc comments of names that are neither defined nor called as a plain name (issue #1419): a
/// handler member, at its declaration and at an item of a `with` that opens it, and a method. An
/// inner handler shows its own (`[lsp.hover]`).
#[test]
fn handler_members_and_methods() {
    let text = r#"import Std.Semaphore.{Semaphore}

effect Reader {
  fn read() -> String
}

## Files on a disk.
effect Files {
  ## Opens the file at `path`.
  handler Open(path: String): Reader
  ## Makes an empty file.
  handler Scratch(): Reader
}

handler Mem: Files {
  ## Opens a file in memory.
  handler Open(path: String): Reader {
    init(path: String) { Self(path:) }
    fn read() { self.path }
  }
  handler Scratch(): Reader {
    init() { Self() }
    fn read() { "" }
  }
}

type Point(x: Int)

## Doubles the point.
fn double(p: Point) -> Point { Point(x: p.x * 2) }

fn main() -> Int {
  with files = Mem {
    with r = files.Open("a") { r.read() }
  }
  with Mem {
    with r = Files.Scratch() { r.read() }
  }
  with s = Semaphore(permits: 2) {
    with p = s.Permits(n: 1) { p.count() }
  }
  [1, 2].map(|n| Point(x: n).double().x).length()
}
"#;
    let fs = MemoryFiles::new([("/app/Pome.toml", ""), (MAIN, text)]);
    let (analysis, program) = checked(&fs, Dependencies::default());
    assert!(!analysis.has_errors(), "{:?}", analysis.diagnostics);
    for (needle, within, expected) in [
        (
            "handler Open(path: String): Reader\n",
            8,
            "Opens the file at `path`.",
        ),
        ("files.Open", 6, "Opens the file at `path`."),
        (
            "handler Open(path: String): Reader {",
            8,
            "Opens a file in memory.",
        ),
        ("Files.Scratch", 0, "Files on a disk."),
        ("Files.Scratch", 6, "Makes an empty file."),
        (".double()", 1, "Doubles the point."),
        (".map(", 1, "Applies `f` to each element."),
    ] {
        assert_eq!(
            hover_doc(&analysis, &program, text, needle, within),
            expected,
            "{needle}"
        );
    }
    let permits = hover_doc(&analysis, &program, text, "s.Permits", 2);
    assert!(
        permits.starts_with("Waits until `n` permits are free"),
        "{permits}"
    );
    // An inner handler without a comment does not show that of the member it implements.
    let file = analysis.sources.file_id(Path::new(MAIN)).unwrap();
    let scratch = at(text, "handler Scratch(): Reader {", 8);
    let hover = Ide::hover(&program, &analysis, file, scratch).unwrap();
    assert!(!hover.contents.contains("---"), "{hover:?}");
    // The signature help of a method shows its comment too.
    let sig = Ide::signature_help(&program, &analysis, file, at(text, ".double()", 8)).unwrap();
    assert_eq!(sig.label, "double() -> Point");
    assert_eq!(sig.documentation.as_deref(), Some("Doubles the point."));
}

#[test]
fn pome_and_std_docs_in_all_three_queries() {
    let text = "import Quince\nimport Std.Duration\n\nfn main() -> Int {\n  Quince.answer(1)\n  Duration.to_seconds(Duration.milliseconds(1))\n  0\n}\n";
    let fs = MemoryFiles::new([
        ("/app/Pome.toml", ""),
        (MAIN, text),
        ("/deps/quince/Pome.toml", ""),
        (
            "/deps/quince/src/lib.emel",
            "## From a dependency.\npub fn answer(n: Int) -> Int { n }\n",
        ),
    ]);
    let dependencies = Dependencies {
        pomes: vec![DependencyPome {
            name: "github.com/acme/quince".into(),
            dir: "/deps/quince".into(),
            last_element: "quince".into(),
            module: None,
            emela: Some(env!("CARGO_PKG_VERSION").into()),
            targets: None,
            version: "v1.0.0".into(),
            dependencies: vec![],
            experimental: Default::default(),
        }],
        project: vec![DependencyRef {
            pome: 0,
            module: None,
        }],
        dev: Vec::new(),
        manifest: "/app/Pome.toml".into(),
        allow_external: vec![],
    };
    let (analysis, program) = checked(&fs, dependencies);
    assert!(!analysis.has_errors(), "{:?}", analysis.diagnostics);
    let file = analysis.sources.file_id(Path::new(MAIN)).unwrap();
    for (needle, name, within, doc) in [
        ("Quince.answer(1)", "answer", 7, "From a dependency."),
        (
            "Duration.to_seconds(",
            "to_seconds",
            9,
            "Truncates toward zero.",
        ),
    ] {
        assert_eq!(hover_doc(&analysis, &program, text, needle, within), doc);
        let sig = Ide::signature_help(
            &program,
            &analysis,
            file,
            at(text, needle, within + name.len() + 1),
        )
        .unwrap();
        assert_eq!(sig.documentation.as_deref(), Some(doc));
        let items = Ide::complete(&program, &analysis, file, at(text, needle, within));
        assert_eq!(
            items
                .iter()
                .find(|i| i.label == name)
                .unwrap()
                .documentation
                .as_deref(),
            Some(doc)
        );
    }
}

#[test]
fn empty_comments_and_shadowing_do_not_inherit_docs() {
    let text = "## Function docs.\nfn same() -> Int { 1 }\n##   \nfn blank() -> Int { 0 }\nfn main() -> Int {\n  same = blank()\n  same\n}\n";
    let fs = MemoryFiles::new([("/app/Pome.toml", ""), (MAIN, text)]);
    let (analysis, program) = checked(&fs, Dependencies::default());
    assert!(!analysis.has_errors());
    let file = analysis.sources.file_id(Path::new(MAIN)).unwrap();
    let offset = at(text, "  same\n", 2);
    let hover = Ide::hover(&program, &analysis, file, offset).unwrap();
    assert_eq!(hover.contents, "```emela\nsame: Int\n```");
    let items = Ide::complete(&program, &analysis, file, offset);
    for name in ["same", "blank", "fn"] {
        assert_eq!(
            items
                .iter()
                .find(|i| i.label == name)
                .unwrap()
                .documentation,
            None,
            "{name}"
        );
    }
    let sig = Ide::signature_help(&program, &analysis, file, at(text, "blank()\n", 6)).unwrap();
    assert_eq!(sig.documentation, None);
}

/// Hover over a std fn whose R is inferred in one group with another fn shows its own invisible
/// set, not a type parameter index of the other fn, and calling it from `main` needs no effect
/// (issue #684).
#[test]
fn hover_on_std_set_filter_shows_its_own_sets() {
    let text =
        "import Std.Set\n\nfn main() {\n  _ = Set.filter(Set.from_list([1]), |x| x > 0)\n  ()\n}\n";
    let fs = MemoryFiles::new([("/app/Pome.toml", ""), (MAIN, text)]);
    let (analysis, program) = checked(&fs, Dependencies::default());
    assert!(!analysis.has_errors(), "{:?}", analysis.diagnostics);
    let file = analysis.sources.file_id(Path::new(MAIN)).unwrap();
    let hover = Ide::hover(&program, &analysis, file, at(text, "Set.filter", 5)).unwrap();
    let signature = hover.contents.split_once("\n\n---\n\n").unwrap().0;
    assert!(
        signature.contains("-> Set[A] fails E(f) uses { R(f) }"),
        "{signature}"
    );
}

/// `[lsp.completion]`, `[fn.markup]`: a comma in the text of markup divides no arguments, and a
/// `(` in the text of a fragment begins none.
#[test]
fn signature_help_reads_markup() {
    let text = "\
fn text(s: String) -> String { s }
fn p(children: List[fn() -> String]) -> Int { children.length() }
fn fragment(children: List[fn() -> String]) -> Int { children.length() }
fn f(a: Int, b: Int) -> Int { a + b }

fn main() {
  _ = f(<p>it's a, b {text(\"c\")}</p>, 12)
  _ = <>(d, e)</>
}
";
    let fs = MemoryFiles::new([
        ("/app/Pome.toml", "[experimental]\nmarkup = true\n"),
        ("/app/src/main.emelx", text),
    ]);
    let (analysis, program) = checked(&fs, Dependencies::default());
    assert!(
        analysis.diagnostics.is_empty(),
        "{:?}",
        analysis.diagnostics
    );
    let file = (analysis.sources.file_id(Path::new("/app/src/main.emelx"))).unwrap();
    let help = |needle| Ide::signature_help(&program, &analysis, file, at(text, needle, 1));
    let active = |needle| help(needle).map(|sig| (sig.label, sig.active));
    let f = "f(a: Int, b: Int) -> Int".to_owned();
    assert_eq!(active(" b {"), Some((f.clone(), Some(0))));
    assert_eq!(active("12"), Some((f, Some(1))));
    assert_eq!(active(" e)"), None);
}

/// `[lsp.completion]`: the signature help shows a default value as it is written.
#[test]
fn signature_help_shows_default_values() {
    let text = "type Price(yen: Int)\n\nfn connect(host: String, port: Int = 5_432, tls: Bool = False) -> String { \"#{host}#{port}#{tls}\" }\n\nfn off(price: Price, rate: Int = 10) -> Int { price.yen - rate }\n\nfn main() {\n  _ = connect(\"a\")\n  _ = Price(1).off()\n  ()\n}\n";
    let fs = MemoryFiles::new([
        (
            "/app/Pome.toml",
            "[experimental]\ndefault-arguments = true\n",
        ),
        (MAIN, text),
    ]);
    let (analysis, program) = checked(&fs, Dependencies::default());
    let file = analysis.sources.file_id(Path::new(MAIN)).unwrap();
    let label = |needle: &str| {
        let at = at(text, needle, needle.len());
        (Ide::signature_help(&program, &analysis, file, at).unwrap()).label
    };
    assert_eq!(
        label("_ = connect("),
        "connect(host: String, port: Int = 5_432, tls: Bool = False) -> String"
    );
    assert_eq!(label(".off("), "off(rate: Int = 10) -> Int");
}

/// `[lsp.hover]`: a type inside a default value names the type parameters of the fn.
#[test]
fn hover_inside_a_default_value() {
    let text = "fn count[A](xs: List[A], more: List[A] = []) -> Int { xs.length() + more.length() }\n\nfn main() {\n  _ = count([1])\n  ()\n}\n";
    let fs = MemoryFiles::new([
        (
            "/app/Pome.toml",
            "[experimental]\ndefault-arguments = true\n",
        ),
        (MAIN, text),
    ]);
    let (analysis, program) = checked(&fs, Dependencies::default());
    let file = analysis.sources.file_id(Path::new(MAIN)).unwrap();
    let hover = Ide::hover(&program, &analysis, file, at(text, "[])", 0)).unwrap();
    assert!(hover.contents.contains("List[A]"), "{hover:?}");
}
