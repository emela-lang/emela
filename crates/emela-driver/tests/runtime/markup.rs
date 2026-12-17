//! Markup in `.emelx` files (experimental, Project Calyx) through `emela check` and `emela run`.
//! The programs are the examples in `experiments/emelx/examples`.

use std::path::Path;

use emela_driver::{CoreJs, Input, Lower, MemoryFiles, Output, RunOptions, check, run};

const HTML: &str = include_str!("../../../../experiments/emelx/examples/html_text/html.emel");
const HTML_MAIN: &str = include_str!("../../../../experiments/emelx/examples/html_text/main.emelx");
const UI: &str = include_str!("../../../../experiments/emelx/examples/counter/ui.emel");
const COUNTER_MAIN: &str =
    include_str!("../../../../experiments/emelx/examples/counter/main.emelx");
const CALYX: &str = include_str!("../../../../experiments/emelx/examples/calyx/calyx.emel");
const CALYX_COUNTER: &str =
    include_str!("../../../../experiments/emelx/examples/calyx/counter.emelx");
const CALYX_MAIN: &str = include_str!("../../../../experiments/emelx/examples/calyx/main.emelx");
const CALYX_DOM: &str = include_str!("../../../../experiments/emelx/examples/calyx/dom.mjs");

/// Runs the project and returns the exit code, the output and the codes of the warnings. There must
/// be no error.
fn run_project_warned(name: &str, files: &[(&str, &str)]) -> (i32, String, Vec<String>) {
    // On disk: the JS output copies the host files (`dom.mjs`) from the source root.
    let dir = std::env::temp_dir().join(format!(
        "emela-driver-markup-src-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in [("app/Pome.toml", "")].iter().chain(files) {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let fs = emela_driver::OsFs;
    let input = Input::resolve(&fs, &dir.join("app")).unwrap();
    let options = RunOptions {
        out_dir: std::env::temp_dir()
            .join(format!("emela-driver-markup-{}-{name}", std::process::id())),
        js_host: "node".into(),
        args: Vec::new(),
        output: Output::Capture,
    };
    let (analysis, output) = run(
        &fs,
        &input,
        &mut Lower::default(),
        &mut CoreJs,
        &options,
        |_, _| {},
    );
    let _ = std::fs::remove_dir_all(&options.out_dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        analysis
            .diagnostics
            .iter()
            .all(|d| d.severity == emela_driver::Severity::Warning),
        "{:?}",
        analysis.diagnostics
    );
    let warnings = analysis
        .diagnostics
        .iter()
        .map(|d| d.code.map_or_else(|| d.message.clone(), str::to_owned))
        .collect();
    let output = output.unwrap();
    (
        output.code,
        String::from_utf8(output.stdout).unwrap(),
        warnings,
    )
}

/// [`run_project_warned`] for a project without warnings.
fn run_project(name: &str, files: &[(&str, &str)]) -> (i32, String) {
    let (code, stdout, warnings) = run_project_warned(name, files);
    assert!(warnings.is_empty(), "{warnings:?}");
    (code, stdout)
}

fn check_codes(files: &[(&str, &str)]) -> Vec<String> {
    let mut sources = vec![("app/Pome.toml", "")];
    sources.extend(files.iter().copied());
    let fs = MemoryFiles::new(sources);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let (analysis, _) = check(&fs, &input, &mut Lower::default());
    analysis
        .diagnostics
        .iter()
        .map(|d| d.code.map_or_else(|| d.message.clone(), str::to_owned))
        .collect()
}

#[test]
fn html_text_example_runs() {
    let (code, stdout) = run_project(
        "html",
        &[
            ("app/src/html.emel", HTML),
            ("app/src/main.emelx", HTML_MAIN),
        ],
    );
    assert_eq!(code, 0);
    assert_eq!(
        stdout,
        concat!(
            "<div class=\"page\"><h1>Hello, &lt;Ann&gt; &amp; co</h1><br><ul><li>one</li>",
            "<li>two</li></ul><p>it's   two lines</p><a href=\"/about?a=1&amp;b=2\">About</a>",
            "</div>\nTrue\n"
        )
    );
}

#[test]
fn counter_example_draws_again_only_what_changed() {
    let (code, stdout) = run_project(
        "counter",
        &[
            ("app/src/ui.emel", UI),
            ("app/src/main.emelx", COUNTER_MAIN),
        ],
    );
    assert_eq!(code, 0);
    let lines: Vec<&str> = stdout.lines().collect();
    assert!(lines[0].starts_with("mount:   [column [label Count: 0 ] [label Twice: 0 ]"));
    // The first click (+2) draws again the two texts that read the count, and the label of the
    // third button; the label that reads nothing is not drawn again.
    assert_eq!(
        &lines[1..4],
        [
            "  drew again: Count: 2",
            "  drew again: Twice: 4",
            "  drew again: +1"
        ]
    );
    assert!(!stdout.contains("drew again: This label"));
    // The third button's `on_click` is a thunk evaluated at the click: at 3 it resets.
    assert!(stdout.contains("click 2: [column [label Count: 0 ]"));
}

/// Components with state (`Calyx.component`) run as tasks: nested ones keep states of their own,
/// one hidden by its parent is interrupted and starts again from its initial state, and one made
/// with `Calyx.closable` ends itself.
#[test]
fn calyx_components_hold_state_and_end() {
    let (code, stdout, warnings) = run_project_warned(
        "calyx",
        &[
            ("app/src/calyx.emel", CALYX),
            ("app/src/counter.emelx", CALYX_COUNTER),
            ("app/src/main.emelx", CALYX_MAIN),
            ("app/src/dom.mjs", CALYX_DOM),
        ],
    );
    assert_eq!(code, 0);
    // `outer` passes a thunk that reads its `State[Model]` to a counter, which provides its own
    // `State[Model]`: the thunk reads the counter's (W4410, see NOTES.md).
    assert_eq!(warnings, ["W4410"]);
    let scene = |title: &str| -> Vec<&str> {
        let start = format!("== {title}");
        stdout
            .lines()
            .skip_while(|l| *l != start)
            .skip(1)
            .take_while(|l| !l.starts_with("== "))
            .collect()
    };
    let nested = scene("nested");
    // Two counters of their own; the page's step reaches both. The page is printed by the DOM
    // of `dom.mjs`.
    assert!(
        nested[6].contains("<label>a: 1</label><label>(1)</label>")
            && nested[6].contains("<label>b: 0</label><label>(0)</label>"),
        "{nested:?}"
    );
    assert!(
        nested[12].contains("<label>step 2</label>")
            && nested[12].contains(
                "<label>a: 1</label><label>(2)</label><button data-click=\"1.0\">+2</button>"
            )
            && nested[12].contains(
                "<label>b: 2</label><label>(4)</label><button data-click=\"2.0\">+2</button>"
            ),
        "{nested:?}"
    );
    let unmount = scene("unmount");
    // Hiding the slow counter while it sleeps interrupts it: nothing is written when its second
    // would have passed, and it starts again from 0.
    let toggle = r#"<div><div class="column"><button data-click="0.0">toggle</button>"#;
    assert_eq!(
        &unmount[unmount.len() - 8..],
        [
            "click #0.0:".to_owned(),
            "  unmounted #1".to_owned(),
            format!("  {toggle}</div></div>"),
            "wait 2000ms:".to_owned(),
            format!("  {toggle}</div></div>"),
            "click #0.0:".to_owned(),
            "  mounted #1".to_owned(),
            format!(
                r#"  {toggle}<div class="row"><label>slow: 0</label><button data-click="1.0">start</button></div></div></div>"#
            ),
        ]
    );
    let closes = scene("closes itself").join("\n");
    assert!(closes.contains(r#"<label class="last">last: dismissed</label>"#));
    assert!(closes.contains(r#"<label class="last">last: expired</label>"#));

    // `each` matches the rows by key: a new todo mounts a row, reversing keeps each row's state
    // ("milk (done)") and moves it, removing a todo unmounts its row. The child that reads the
    // list is drawn again: "clear" takes every row off and draws the empty branch, with a
    // component in it. What is typed reaches `adder` (`Input`), whose own state shows it; typing
    // does not draw the list again, so the component of the empty branch stays.
    let todos = scene("todos");
    let lifetimes: Vec<&str> = todos
        .iter()
        .filter(|l| !l.starts_with("  <"))
        .map(|l| l.trim())
        .collect();
    assert_eq!(
        lifetimes,
        [
            "mount:",
            "mounted #0",
            "mounted #1",
            "mounted #2",
            "mounted #3",
            "type #1.0 \"bread\":",
            "click #1.1:",
            "mounted #4",
            "click #2.0:",
            "click #0.0:",
            "click #0.2:",
            "unmounted #3",
            "click #0.7:",
            "mounted #5",
            "unmounted #2",
            "unmounted #4",
            "click #1.1:",
            "type #1.0 \"tea\":",
            "click #1.1:",
            "mounted #6",
            "unmounted #5",
        ]
    );
    let field = |value: &str| {
        format!(
            r#"<input placeholder="what to do" data-input="1.0" value="{value}"><button data-click="1.1">add {value}</button>"#
        )
    };
    let row = |title: &str, slot: u32, x: u32| {
        format!(
            r#"<div class="row"><div class="row"><label>{title}</label><button data-click="{slot}.0">done</button></div><button data-click="0.{x}">x</button></div>"#
        )
    };
    assert!(todos[7].contains(&field("bread")), "{todos:?}");
    assert!(todos[10].contains(&field("")), "{todos:?}");
    let reversed = [
        row("bread", 4, 4),
        row("eggs", 3, 2),
        row("milk (done)", 2, 1),
    ]
    .concat();
    assert!(todos[14].contains(&reversed), "{todos:?}");
    assert!(todos[22].contains("<label>0 to do</label>"));
    assert!(
        todos[22].contains("<p>nothing to do</p><div class=\"row\"><label>rest</label>"),
        "{todos:?}"
    );
    assert!(todos[26].contains(&field("tea")), "{todos:?}");
    assert!(todos[30].contains(&row("tea", 6, 8)), "{todos:?}");
}

/// Markup is only read in `.emelx`; a `.emel` and a `.emelx` of the same name are one module.
#[test]
fn emelx_is_a_module_and_emel_has_no_markup() {
    let codes = check_codes(&[
        (
            "app/src/main.emel",
            "import Html.{p, text}\n\nfn main() {\n  x = <p>a</p>\n}\n",
        ),
        ("app/src/html.emel", HTML),
    ]);
    assert!(codes.iter().any(|c| c == "E1102"), "{codes:?}");

    let codes = check_codes(&[
        ("app/src/main.emelx", "fn main() {\n  ()\n}\n"),
        ("app/src/main.emel", "fn main() {\n  ()\n}\n"),
    ]);
    assert_eq!(codes, ["E2003"]);
}

/// The errors of markup are collected together: syntax, names, and the types of the calls it
/// desugars to.
#[test]
fn markup_errors_are_collected() {
    let main = r#"import Html.{a, br, div, p, text}

fn page() -> String {
  <div class="x">
    <span>x</span>
    <a href={1} target="_blank">go</a>
    <br></br>
    <p aria-label="x">y</p>
  </div>
}

fn main() {
  page()
  ()
}
"#;
    let codes = check_codes(&[("app/src/html.emel", HTML), ("app/src/main.emelx", main)]);
    assert_eq!(
        codes,
        ["E1503", "E2101", "E3001", "E3103", "E3103", "E3103"],
        "{codes:?}"
    );
}

/// Default values of parameters (experimental): a call that names the fn and leaves out a
/// parameter with a default value gets the value, by position or by name, with type parameters
/// and effect sets in the parameter's type.
#[test]
fn default_values_fill_missing_arguments() {
    let main = r##"import Std.Console.{Console, SystemConsole}

fn connect(host: String, port: Int = 5432, tls: Bool = False) -> String {
  "#{host}:#{port}#{if tls { " tls" } else { "" }}"
}

fn wrap[A](x: A, more: List[A] = []) -> List[A] {
  [x, ..more]
}

fn shout[R](f: fn() -> String fails {} uses { R } = || "hey") -> String uses { R } {
  f()
}

fn main() {
  with SystemConsole {
    console <- Console
    console.print_line(connect("a"))
    console.print_line(connect("b", 1))
    console.print_line(connect("c", tls: True))
    console.print_line(connect(host: "d", tls: True, port: 2))
    console.print_line("#{List.length(wrap(1))} #{List.length(wrap(1, [2, 3]))}")
    console.print_line(shout())
    console.print_line(shout(|| "ho"))
  }
}
"##;
    let (code, stdout) = run_project("defaults", &[("app/src/main.emel", main)]);
    assert_eq!(code, 0);
    assert_eq!(stdout, "a:5432\nb:1\nc:5432 tls\nd:2 tls\n1 3\nhey\nho\n");
}

/// A default value only on a top-level fn (E2115); it sees the names of the module, not the
/// other parameters (E2101), and uses no effect (E4301).
#[test]
fn default_values_are_checked() {
    let codes = check_codes(&[(
        "app/src/main.emel",
        "effect Log {\n  fn info(msg: String, level: Int = 0) -> ()\n}\n\n\
         fn uses_param(a: Int, b: Int = a) -> Int {\n  a + b\n}\n\n\
         fn effectful(x: Int = noisy()) -> Int {\n  x\n}\n\n\
         fn noisy() -> Int uses { Log } {\n  1\n}\n\n\
         fn main() {\n  fn inner(y: Int = 2) -> Int {\n    y\n  }\n  _ = uses_param(1)\n  _ = effectful()\n  ()\n}\n",
    )]);
    let mut codes = codes;
    codes.sort();
    assert_eq!(codes, ["E2101", "E2115", "E2115", "E4301"]);
}

/// W4410 (experimental): a function passed to `child` reads `State[Model]` by name, and `child`
/// runs it inside a `State.run` of its own `Model`, so it reads that one. With another type the
/// state outside is read and there is no warning.
#[test]
fn an_effect_provided_again_inside_the_callee_is_warned() {
    let src = "import Std.State.{State}

type Model(n: Int)
type Other(n: Int)

fn component[M, R](init: M, body: fn() -> Int fails {} uses { State[M], R }) -> Int uses { R } {
  (v, _) = State.run(init, || body())
  v
}

fn child[R](step: fn() -> Int fails {} uses { R }) -> Int uses { R } {
  component(Model(n: 0), || step())
}

fn same() -> Int uses { State[Model] } {
  m <- State[Model]
  child(|| m.get().n)
}

fn other() -> Int uses { State[Other] } {
  o <- State[Other]
  child(|| o.get().n)
}

fn main() {
  (_, _) = State.run(Model(n: 1), || same())
  (_, _) = State.run(Other(n: 1), || other())
  ()
}
";
    assert_eq!(check_codes(&[("app/src/main.emel", src)]), ["W4410"]);
}

/// An effect alias written as an argument passes the capability of the name E to a `use E`
/// parameter (experimental, the replacement for `f(use E)`, W4401). Anywhere else but the receiver
/// of an operation it is still E4404.
#[test]
fn an_effect_alias_is_passed_as_an_argument() {
    let main = "import Std.Console.{Console, SystemConsole}
import Std.Queue.{Queue}

fn drain(q: use Queue[Int]) -> Int {
  q.poll() match {
    Some(n) -> n + drain(q)
    None -> 0
  }
}

fn main() {
  with SystemConsole, Queue[Int](capacity: 4) {
    q <- Queue[Int]
    _ = q.try_offer(1)
    _ = q.try_offer(2)
    console <- Console
    console.print_line(\"#{drain(q)}\")
    _ = q.try_offer(3)
    console.print_line(\"#{drain(q:)}\")
  }
}
";
    let (code, stdout) = run_project("alias-arg", &[("app/src/main.emel", main)]);
    assert_eq!((code, stdout.as_str()), (0, "3\n3\n"));
    let codes = check_codes(&[(
        "app/src/main.emel",
        "import Std.Queue.{Queue}\n\nfn main() {\n  with Queue[Int](capacity: 4) {\n    q <- Queue[Int]\n    x = q\n    ()\n  }\n}\n",
    )]);
    assert!(codes.iter().any(|c| c == "E4404"), "{codes:?}");
}
