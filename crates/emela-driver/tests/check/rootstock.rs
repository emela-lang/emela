//! The modules under `Rootstock` (`[lib.layers]`, `[module.resolution]`): only the bundled core
//! and std can import them, and nothing a program sees names them.
//!
//! Most tests add bundled modules of their own ([`core`]), since what the modules under
//! `Rootstock` contain is not specified.

use std::path::Path;

use emela_driver::{
    Analysis, CoreSource, Dependencies, DependencyPome, DependencyRef, Features, Frontend, Input,
    MemoryFiles, Resolve, TypedProgram, check, collect_docs, render,
};
use emela_resolve::hir::{DefId, DefModule};
use emela_types::{Row, RowElem, Ty};
use line_index::{TextRange, TextSize};

type Typecheck = emela_driver::Typecheck;

const MAIN: &str = "/app/src/main.emel";

/// A type, functions and a trait for the bundled sources only. `Cell` and `peek` have no body:
/// the frontend takes any `@intrinsic` of the bundled sources.
const GRAFT: &str = "\
@intrinsic
pub opaque type Cell[A]

@intrinsic
pub fn cell[A](value: A) -> Cell[A]

@intrinsic
pub fn peek[A](cell: Cell[A]) -> A

pub fn grafted_fn(n: Int) -> Int { n }

pub trait Grafted {
  fn grafted(self) -> Int
}

impl Int: Grafted {
  fn grafted(self) { self + 1 }
}
";

/// A module of std on [`GRAFT`].
const SCION: &str = "\
import Rootstock.Graft
import Rootstock.Graft.{Cell, Grafted, grafted_fn}

pub opaque type Scion(cell: Cell[Int])

pub fn new(n: Int) -> Scion { Scion(Graft.cell(n)) }

pub fn get(scion: Scion) -> Int { grafted_fn(Graft.peek(scion.cell)).grafted() }
";

fn source(module: &str, text: &str) -> CoreSource {
    CoreSource {
        module: module.into(),
        text: text.into(),
    }
}

fn core() -> Vec<CoreSource> {
    let mut core = CoreSource::bundled();
    core.push(source("Rootstock.Graft", GRAFT));
    core.push(source("Std.Scion", SCION));
    core
}

fn checked_with(core: Vec<CoreSource>, main: &str) -> (Analysis, TypedProgram) {
    let fs = MemoryFiles::new([("/app/Pome.toml", ""), (MAIN, main)]);
    let input = Input::resolve(&fs, Path::new("/app")).unwrap();
    let mut frontend = Typecheck::new(Resolve::default().with_core(core));
    let (analysis, program) = check(&fs, &input, &mut frontend);
    (analysis, program.unwrap())
}

fn checked(main: &str) -> (Analysis, TypedProgram) {
    checked_with(core(), main)
}

fn rendered(main: &str) -> String {
    let (analysis, _) = checked(main);
    render(&analysis.diagnostics, &analysis.sources, false)
}

/// The labels offered at the end of `before` in the main module, whose text goes on with `after`.
fn complete(before: &str, after: &str) -> Vec<String> {
    let (analysis, program) = checked(&format!("{before}{after}"));
    let file = analysis.sources.file_id(Path::new(MAIN)).unwrap();
    let offset = TextSize::of(before);
    Typecheck::complete(&program, &analysis, file, offset)
        .into_iter()
        .map(|c| c.label)
        .collect()
}

/// `[module.resolution]`, `[kw.annotation]`: the bundled std imports a module under `Rootstock`,
/// which may have `@intrinsic` types and fns, and a program uses that std.
#[test]
fn the_bundled_sources_import_them() {
    let main = "import Std.Scion\n\nfn main() {\n  n = Scion.new(1).get()\n  dbg(n)\n  ()\n}\n";
    assert_eq!(rendered(main), "");
}

/// `[module.resolution]`: for a program the modules do not exist (E2004), whether or not there is
/// one of that name, and the note tells whom they are for.
#[test]
fn a_program_cannot_import_them() {
    insta::assert_snapshot!(rendered(
        "\
import Rootstock.Graft
import Rootstock.Graft.{Cell, peek}
import Rootstock.Nothing
import Missing

fn main() { () }
"
    ));
}

/// The same for the modules of a dependency.
#[test]
fn a_dependency_cannot_import_them() {
    let fs = MemoryFiles::new([
        ("/app/Pome.toml", ""),
        (
            MAIN,
            "import Quince\n\nfn main() {\n  Quince.f()\n  ()\n}\n",
        ),
        ("/quince/Pome.toml", ""),
        (
            "/quince/src/lib.emel",
            "import Rootstock.Graft\n\npub fn f() -> Int { 1 }\n",
        ),
    ]);
    let mut input = Input::resolve(&fs, Path::new("/app")).unwrap();
    input.dependencies = Dependencies {
        pomes: vec![DependencyPome {
            name: "github.com/acme/quince".into(),
            dir: "/quince".into(),
            last_element: "quince".into(),
            module: None,
            emela: None,
            targets: None,
            version: "v1.0.0".into(),
            dependencies: vec![],
            experimental: Features::default(),
        }],
        project: vec![DependencyRef {
            pome: 0,
            module: None,
        }],
        dev: vec![],
        manifest: "/app/Pome.toml".into(),
        allow_external: vec![],
    };
    let mut frontend = Typecheck::new(Resolve::default().with_core(core()));
    let (analysis, _) = check(&fs, &input, &mut frontend);
    let codes: Vec<_> = analysis.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, [Some("E2004")]);
}

/// They are not visible without an import, the import that a bundled module has does not make its
/// names visible, and no help names them.
#[test]
fn no_help_names_them() {
    let shown = rendered(
        "\
import Std.Scion

fn main() {
  Graft.peek(1)
  Graff.peek(1)
  Scion.grafted_f(1)
  grafted_f(1)
  n: Cel[Int] = 1
  ()
}
",
    );
    for name in [
        "Rootstock",
        "did you mean `Graft`",
        "`grafted_fn`",
        "`Cell`",
    ] {
        assert!(!shown.contains(name), "{name}: {shown}");
    }
    assert_eq!(shown.matches("error[").count(), 5, "{shown}");
}

/// `[type.rules]`: a method call of a program finds neither the fns nor the traits of a module
/// under `Rootstock`, though the module implements the trait for the type.
#[test]
fn no_method_call_finds_them() {
    let shown = rendered(
        "\
import Std.Scion

fn main() {
  1.grafted()
  1.grafted_fn()
  Scion.new(1).peek()
  ()
}
",
    );
    assert_eq!(shown.matches("error[").count(), 3, "{shown}");
    for name in ["Rootstock", "Graft", "Cell"] {
        assert!(!shown.contains(name), "{name}: {shown}");
    }
}

/// `[lsp.completion]`: completion does not show them in a program: not on an import line, not as
/// the left of `.`, not through an import that is E2004, and not among the methods of a value.
#[test]
fn completion_does_not_show_them() {
    let main = "\n\nfn main() { () }\n";
    let roots = complete("import ", main);
    assert!(roots.iter().any(|l| l == "Std"), "{roots:?}");
    assert!(!roots.iter().any(|l| l == "Rootstock"), "{roots:?}");
    assert_eq!(complete("import Rootstock.", main), Vec::<String>::new());
    assert_eq!(
        complete("import Rootstock.Graft.{", &format!("}}{main}")),
        Vec::<String>::new()
    );
    let import = "import Rootstock.Graft.{peek, Cell}\n\nfn main() {\n  ";
    assert_eq!(
        complete(&format!("{import}Graft."), "\n}\n"),
        Vec::<String>::new()
    );
    let names = complete(import, "\n}\n");
    assert!(names.iter().any(|l| l == "List"), "{names:?}");
    let methods = complete("fn main() {\n  n = 1\n  n.", "\n}\n");
    assert!(methods.iter().any(|l| l == "to_string"), "{methods:?}");
    for name in [
        "Graft",
        "Rootstock",
        "peek",
        "Cell",
        "grafted",
        "grafted_fn",
    ] {
        for shown in [&names, &methods] {
            assert!(!shown.iter().any(|l| l == name), "{name}: {shown:?}");
        }
    }
}

/// In the bundled sources they are completed like any other module.
#[test]
fn completion_shows_them_in_the_bundled_sources() {
    let (analysis, program) = checked("fn main() { () }\n");
    let (_, file) = analysis
        .files
        .iter()
        .map(|(m, &f)| (analysis.modules[m].name.to_string(), f))
        .find(|(name, _)| name == "Std.Scion")
        .unwrap();
    let labels = |offset| -> Vec<String> {
        Typecheck::complete(&program, &analysis, file, TextSize::of(offset))
            .into_iter()
            .map(|c| c.label)
            .collect()
    };
    let modules = labels("import Rootstock.");
    assert!(modules.iter().any(|l| l == "Graft"), "{modules:?}");
}

/// The quick fix that adds an import does not offer them.
#[test]
fn no_quick_fix_imports_them() {
    let main = "fn main() {\n  Graft.peek(1)\n  n: Cell[Int] = 1\n  ()\n}\n";
    let (analysis, program) = checked(main);
    let file = analysis.sources.file_id(Path::new(MAIN)).unwrap();
    for name in ["Graft", "Cell"] {
        let at = TextSize::try_from(main.find(name).unwrap()).unwrap();
        let range = TextRange::at(at, TextSize::of(name));
        for action in Typecheck::code_actions(&program, &analysis, file, range) {
            assert!(!action.title.contains("Rootstock"), "{}", action.title);
        }
    }
}

/// `emela doc --std` documents what a program can use.
#[test]
fn the_documentation_leaves_them_out() {
    let (analysis, program) = checked("fn main() { () }\n");
    let docs = collect_docs(&program, &analysis, true);
    let names: Vec<_> = docs.iter().map(|m| m.name.as_str()).collect();
    assert!(names.contains(&"Std.Scion"), "{names:?}");
    assert!(
        !names.iter().any(|n| n.starts_with("Rootstock")),
        "{names:?}"
    );
}

/// `[lib.api-rules]`: no declaration of the bundled sources that a program can use has a type of a
/// module under `Rootstock` in its signature, so no type shown to a program names one.
#[test]
fn no_public_signature_has_their_types() {
    assert_eq!(leaks(CoreSource::bundled()), Vec::<String>::new());
    // An opaque type hides its fields.
    assert_eq!(leaks(core()), Vec::<String>::new());

    let mut core = core();
    core.push(source(
        "Std.Leaky",
        "\
import Rootstock.Graft
import Rootstock.Graft.{Cell}

pub type Open(cell: Cell[Int])

pub fn make() -> List[Cell[Int]] { [Graft.cell(1)] }

fn private() -> Cell[Int] { Graft.cell(1) }
",
    ));
    assert_eq!(leaks(core), ["Std.Leaky.Open", "Std.Leaky.make"]);
}

/// The definitions of the bundled modules a program can import or use without an import whose
/// types name a definition of a module under `Rootstock`.
fn leaks(core: Vec<CoreSource>) -> Vec<String> {
    let (analysis, program) = checked_with(core, "fn main() { () }\n");
    assert_eq!(
        render(&analysis.diagnostics, &analysis.sources, false),
        "",
        "the bundled sources check cleanly"
    );
    let hir = &program.hir;
    let rootstock = |def: DefId| match hir.defs[def].module {
        DefModule::Source(m) => hir.modules[m].name.segments()[0] == "Rootstock",
        _ => false,
    };
    let mut found = Vec::new();
    for (def, data) in hir.defs.iter() {
        let DefModule::Source(module) = data.module else {
            continue;
        };
        let visible = data.is_pub || data.parent.is_some_and(|p| hir.defs[p].is_pub);
        if !visible || data.is_opaque || rootstock(def) {
            continue;
        }
        let named = |ty: &Ty| names(ty, &|d| rootstock(d), &program);
        let types = &program.types;
        if types.sigs.get(def).is_some_and(|s| {
            named(&s.scheme.ty)
                || s.scheme
                    .params
                    .iter()
                    .any(|p| p.traits.iter().any(|&t| rootstock(t)))
        }) {
            found.push(format!("{}.{}", hir.modules[module].name, data.name));
        }
    }
    found.sort();
    found.dedup();
    found
}

/// Whether `ty` names a definition for which `is` holds.
fn names(ty: &Ty, is: &dyn Fn(DefId) -> bool, program: &TypedProgram) -> bool {
    let row = |row: &Row| {
        row.elems().iter().any(|e| match e {
            RowElem::Of(ty) => names(ty, is, program),
            RowElem::Var(_) | RowElem::Bound(_) => false,
            RowElem::Tag(tag) => is(tag.def) || tag.args.iter().any(|t| names(t, is, program)),
            RowElem::Cap(cap) => cap.tag.as_ref().is_some_and(|t| is(t.def)),
            RowElem::BoundCap(_, tag) => tag.as_ref().is_some_and(|t| is(t.def)),
        })
    };
    match ty {
        Ty::Fn(f) => {
            f.params.iter().any(|p| names(p, is, program))
                || names(&f.ret, is, program)
                || row(&f.fails)
                || row(&f.uses)
        }
        Ty::Tuple(tys) => tys.iter().any(|t| names(t, is, program)),
        Ty::List(ty) => names(ty, is, program),
        Ty::Named(con, args) => {
            is(program.types.ty_table.def(*con)) || args.iter().any(|t| names(t, is, program))
        }
        Ty::Set(_, set) => row(set),
        _ => false,
    }
}

/// Nothing of the runtime that the objects of std are written on shows in a program: neither the
/// names of the bundled modules under `Rootstock` nor what the values of std are made of.
#[test]
fn a_program_sees_nothing_of_the_runtime() {
    // `body` is the body of a fn with a value of each type.
    let with_values = |body: &str| {
        format!(
            "\
import Std.Generator.{{Generator}}
import Std.Queue.{{Queue}}
import Std.Semaphore.{{Permit, Semaphore}}
import Std.Task.{{Task, Tasks}}

fn f(
  task: Task[Int],
  queue: use Queue[Int],
  permits: use Permit,
  numbers: use Generator[Int, (), (), {{}}],
) -> () uses {{ Async }} {{
  {body}
  ()
}}

fn main() {{ () }}
"
        )
    };
    let expression = |e: &str| format!("fn main() {{\n  {e}\n  ()\n}}\n");
    let bundled = |main: &str| {
        let (analysis, _) = checked_with(CoreSource::bundled(), main);
        render(&analysis.diagnostics, &analysis.sources, false)
    };
    let mut shown = String::new();
    let mut show = |title: &str, main: &str| {
        let errors = bundled(main);
        assert!(errors.contains("error["), "{title} is accepted:\n{main}");
        shown.push_str(&format!("## {title}\n\n{errors}\n"));
        errors
    };

    for module in ["Kernel", "Line", "Repr", "Runtime", "Scheduler"] {
        let main = format!("import Rootstock.{module}\n\nfn main() {{ () }}\n");
        show("an import", &main);
    }
    for name in [
        "Kernel.launch()",
        "Scheduler.waiter()",
        "cell(1)",
        "fork(1, 2)",
    ] {
        show("a name without an import", &expression(name));
    }
    for ty in [
        "Kernel.Owner",
        "Scheduler.Fiber",
        "Cell[Int]",
        "Waiter",
        "Child[Int]",
    ] {
        show("a type", &expression(&format!("x: {ty} = panic(\"\")")));
    }
    // What a program writes appears in the message, and nothing else does.
    let internals = [
        "Rootstock",
        "Kernel",
        "Scheduler",
        "Runtime",
        "Cell",
        "Child",
        "Fiber",
        "Waiter",
        "Line",
    ];
    let hidden = |title: &str, errors: &str| {
        for name in internals {
            assert!(!errors.contains(name), "{title} shows {name}:\n{errors}");
        }
    };
    let members = [
        "fiber",
        "value",
        "cell",
        "items",
        "free",
        "fork(1)",
        "wake()",
        "close_queue()",
    ];
    for value in ["task", "queue", "permits", "numbers"] {
        let body: Vec<String> = members.iter().map(|m| format!("{value}.{m}")).collect();
        let errors = show("members", &with_values(&body.join("\n  ")));
        hidden(value, &errors);
        assert_eq!(errors.matches("error[").count(), members.len(), "{errors}");
        let body = format!("x: String = {value}");
        let errors = show("another type", &with_values(&body));
        hidden(value, &errors);
        assert_eq!(errors.matches("error[").count(), 1, "{errors}");
    }
    let own_intrinsic = "@intrinsic\nfn launch() -> Int\n\nfn main() {\n  launch()\n  ()\n}\n";
    hidden(
        "an intrinsic",
        &show("an intrinsic of a program", own_intrinsic),
    );

    // A program has no modules of that name either (`[module.name]`).
    let fs = MemoryFiles::new([
        ("/app/Pome.toml", ""),
        (MAIN, "import Rootstock.Mine\n\nfn main() { () }\n"),
        ("/app/src/rootstock/mine.emel", "pub fn f() -> Int { 1 }\n"),
    ]);
    let input = Input::resolve(&fs, Path::new("/app")).unwrap();
    let (analysis, _) = check(&fs, &input, &mut Typecheck::default());
    let errors = render(&analysis.diagnostics, &analysis.sources, false);
    shown.push_str(&format!("## a module of a program\n\n{errors}"));
    insta::assert_snapshot!(shown);
}

/// Hovering a value of std tells its type as a program writes it.
#[test]
fn hover_shows_the_types_of_std() {
    let main = "\
import Std.Queue.{Queue}
import Std.Semaphore.{Semaphore}
import Std.Task.{Tasks}

fn main() {
  with tasks = Tasks(), queue = Queue[Int](1), permits = Semaphore(1) {
    task = tasks.start(|| 1)
    queue.try_offer(task.join())
    dbg(permits.available())
  }
  ()
}
";
    let (analysis, program) = checked_with(CoreSource::bundled(), main);
    let file = analysis.sources.file_id(Path::new(MAIN)).unwrap();
    let mut shown = String::new();
    for name in [
        "tasks =",
        "queue =",
        "permits =",
        "task =",
        "start",
        "join",
        "try_offer",
        "available",
    ] {
        let at = TextSize::try_from(main.find(name).unwrap()).unwrap();
        let hover = Typecheck::hover(&program, &analysis, file, at);
        let hover = hover.map_or("nothing".to_owned(), |h| h.contents);
        shown.push_str(&format!("## {name}\n\n{hover}\n\n"));
    }
    assert!(!shown.contains("Rootstock"), "{shown}");
    insta::assert_snapshot!(shown);
}
