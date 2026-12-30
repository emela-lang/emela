//! Diagnostics of default values of parameters (Experimental `default-arguments`, `[fn.args]`),
//! with and without the feature (`[intro.experimental]`, `[diag.list]`).

use std::path::Path;

use emela_driver::{
    DependencyPome, DependencyRef, Features, Input, MemoryFiles, Typecheck, check, render,
};

use super::check_files;

const ENABLED: &str = "[experimental]\ndefault-arguments = true\n";

/// The errors of `src`, one a line: the line of `src`, the code and the message, and a `*` for one
/// with the note of the feature.
fn errors(manifest: &str, src: &str) -> Vec<String> {
    let analysis = check_files(
        &[("app/Pome.toml", manifest), ("app/src/main.emel", src)],
        "app",
        &mut Typecheck::default(),
    );
    let mut out: Vec<String> = Vec::new();
    let mut in_error = false;
    for line in render(&analysis.diagnostics, &analysis.sources, false).lines() {
        if let Some(message) = line.strip_prefix("error") {
            out.push(message.to_owned());
            in_error = true;
        } else if line.starts_with("warning") {
            in_error = false;
        } else if let Some((_, at)) = line.split_once("main.emel:").filter(|_| in_error) {
            let (at, _) = at.split_once(':').unwrap();
            let last = out.last_mut().unwrap();
            *last = format!("{at}{last}");
        } else if in_error && line.ends_with("note: experimental feature `default-arguments`") {
            out.last_mut().unwrap().push_str(" *");
        }
    }
    out
}

/// A default value in each place that has parameters, but on no parameter of a top-level fn.
const MISPLACED: &str = r#"type Point(x: Int = 1)
enum Shape { Dot(x: Int = 1) }
error Oops(x: Int = 1)
effect Reader { fn read(x: Int = 1) -> Int }
trait Named { fn name(self = 1, x: Int = 1) -> Int }
impl Point: Named { fn name(self, x = 1) { x } }
handler Fixed(n: Int = 1): Reader { fn read(x = 1) { n + x } }
layer Readers(n: Int = 1) { Fixed(n) }
fn main() {
  fn local(x: Int = 1) { x }
  f = |x: Int = 1| x
  g = |x = 1| x
  h = loop go(i: 0 = 1) { i }
  ()
}
"#;

const MISPLACED_LINES: [usize; 13] = [1, 2, 3, 4, 5, 5, 6, 7, 7, 8, 10, 11, 12];

/// `[fn.args]`: E1215 on `self` and on what is not a parameter of a top-level fn, with the note of
/// the feature.
#[test]
fn only_on_a_parameter_of_a_top_level_fn() {
    let found = errors(ENABLED, MISPLACED);
    let expected = MISPLACED_LINES.iter().chain(&[13]).map(|line| {
        format!(
            "{line}[E1215]: a default value can be given only to a parameter of a top-level fn *"
        )
    });
    let found: Vec<_> = found.into_iter().filter(|e| e.contains("E1215")).collect();
    assert_eq!(found, expected.collect::<Vec<_>>());
}

/// `[diag.list]`: without the feature each is E1101 at the `=`, and not E1215.
#[test]
fn misplaced_without_the_feature() {
    let found = errors("", MISPLACED);
    let expected = MISPLACED_LINES.iter().chain(&[13]).map(|line| {
        let close = if matches!(line, 11 | 12) { '|' } else { ')' };
        format!("{line}[E1101]: expected `{close}` *")
    });
    let syntax: Vec<_> = (found.iter())
        .filter(|e| e.contains("[E1101]") || e.contains("[E1215]"))
        .cloned()
        .collect();
    assert_eq!(syntax, expected.collect::<Vec<_>>());
}

/// `[intro.experimental]`: without the feature the `=` is the only error, and its help names the
/// ways to enable the feature.
#[test]
fn without_the_feature() {
    let src =
        "fn port(n: Int = 5432) -> Int { n }\n\nfn main() {\n  _ = port()\n  _ = port(1)\n}\n";
    assert_eq!(errors("", src)[0], "1[E1101]: expected `)` *");
    let analysis = check_files(
        &[("app/Pome.toml", ""), ("app/src/main.emel", src)],
        "app",
        &mut Typecheck::default(),
    );
    let text = render(&analysis.diagnostics, &analysis.sources, false);
    assert!(
        text.contains(
            "help: enable it with `default-arguments = true` in the `[experimental]` of \
             `Pome.toml`, or with `--experimental-default-arguments`"
        ),
        "{text}"
    );
    assert_eq!(errors(ENABLED, src), Vec::<String>::new());
}

/// `[fn.args]`: a default expression sees no parameter, has the type of the parameter for every
/// instantiation of the type parameters, and has an empty E and R.
#[test]
fn default_expressions() {
    let found = errors(
        ENABLED,
        r#"error Boom

@external(js, "now")
fn now() -> Int

fn sees(x: Int, y: Int = x) -> Int { x + y }
fn itself(x: Int = x) -> Int { x }
fn typed(x: Int = "s") -> Int { x }
fn every[A](x: A = 1) -> A { x }
fn failing(x: Int = fail Boom) -> Int { x }
fn using(x: Int = now()) -> Int { x }

fn main() { () }
"#,
    );
    let short: Vec<&str> = found.iter().map(|e| e.split(':').next().unwrap()).collect();
    assert_eq!(
        short,
        [
            "6[E2101]",
            "7[E2101]",
            "8[E3001]",
            "9[E3001]",
            "10[E3201]",
            "11[E4301]"
        ]
    );
    // The clauses of the fn do not change the E and R of the default value, so no message names them.
    assert_eq!(found[4], "10[E3201]: unhandled error `Boom` *");
    assert_eq!(
        found[5],
        "11[E4301]: default values cannot use effects `Io`, `Main.External` *"
    );
    // The fn that the implementation makes for a default value is not named.
    assert!(found.iter().all(|e| !e.contains('$')), "{found:?}");
}

/// `[fn.args]`: E3101 says how many arguments the fn takes, or which are missing when the number is
/// right. A label error is the only one of its call.
#[test]
fn arguments_of_a_call() {
    let found = errors(
        ENABLED,
        r##"type Price(yen: Int)
fn connect(host: String, port: Int = 5432, tls: Bool = False) -> String { "#{host}#{port}#{tls}" }
fn off(price: Price, rate: Int = 10) -> Int { price.yen - rate }
fn main() {
  _ = connect()
  _ = connect("a", 1, True, 2)
  _ = connect(port: 1)
  _ = connect(prot: 1)
  _ = connect(port: 1, port: 2)
  _ = Price(1).off(1, 2)
  f = connect
  _ = f("a")
  ()
}
"##,
    );
    assert_eq!(
        found,
        [
            "5[E3101]: wrong number of arguments: `connect` takes 1 to 3, found 0 *",
            "6[E3101]: wrong number of arguments: `connect` takes 1 to 3, found 4 *",
            "7[E3101]: missing argument `host` in call of `connect` *",
            "8[E3103]: no parameter named `prot` in `connect`",
            "9[E3104]: argument `port` given more than once",
            "10[E3101]: wrong number of arguments: `off` takes 0 to 1, found 2 *",
            "12[E3101]: wrong number of arguments: this function takes 3, found 1",
        ]
    );
}

/// `[fn.args]`, `[ext.export]`: external and exported fns can have default values.
#[test]
fn external_and_exported_fns() {
    let src = r#"@external(js, "log")
fn log(text: String, level: Int = 1) -> ()

@export(js, "add")
pub fn add(a: Int, b: Int = 1) -> Int { a + b }

fn logs() {
  log("a")
  log("a", 2)
}

fn main() { () }
"#;
    assert_eq!(errors(ENABLED, src), Vec::<String>::new());
}

/// `[fn.args]`: the E and R of a default value are empty also where the fn has clauses, and the help
/// does not say to extend them.
#[test]
fn help_for_errors_and_effects_of_a_default_value() {
    let analysis = check_files(
        &[
            ("app/Pome.toml", ENABLED),
            (
                "app/src/main.emel",
                r#"error Boom
effect Reader { fn read() -> Int }

fn failing(x: Int = fail Boom) -> Int fails Boom { if x == 0 { fail Boom } else { x } }

fn using(x: Int = {
  reader <- Reader
  reader.read()
}) -> Int uses { Reader } {
  reader <- Reader
  reader.read() + x
}

fn main() { () }
"#,
            ),
        ],
        "app",
        &mut Typecheck::default(),
    );
    let text = render(&analysis.diagnostics, &analysis.sources, false);
    for expected in [
        "error[E3201]: unhandled error `Boom`",
        "help: handle it with `escape`\n",
        "error[E4301]: default values cannot use effect `Reader`",
        "help: provide it with `with`\n",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    for clause in ["`fails`", "`uses`"] {
        assert!(!text.contains(clause), "{text}");
    }
}

/// `[fn.args]`: a default value on a parameter of a fn of a trait is E1215 and nothing else: it is not
/// checked, and a call still needs the argument.
#[test]
fn a_default_value_in_a_trait_means_nothing() {
    let found = errors(
        ENABLED,
        r#"trait Named { fn name(self, x: Int = "bad") -> Int }
type Point(y: Int)
impl Point: Named { fn name(self, x) { self.y + x } }
fn main() {
  _ = Point(1).name()
  _ = Point(1).name(1, 2)
  ()
}
"#,
    );
    assert_eq!(
        found,
        [
            "1[E1215]: a default value can be given only to a parameter of a top-level fn *",
            "5[E3101]: wrong number of arguments: `name` takes 1, found 0",
            "6[E3101]: wrong number of arguments: `name` takes 1, found 2",
        ]
    );
}

/// `[diag.list]`: E3101 names every parameter that is missing.
#[test]
fn several_missing_arguments() {
    let found = errors(
        ENABLED,
        "fn sum(a: Int, b: Int = 1, c: Int = 2, d: Int) -> Int { a + b + c + d }\n\nfn main() {\n  _ = sum(b: 1, c: 2)\n  ()\n}\n",
    );
    assert_eq!(
        found,
        ["4[E3101]: missing arguments `a`, `d` in call of `sum` *"]
    );
}

/// `[fn.args]`, `[module.pome]`: the module of the call decides whether a parameter can be left out,
/// not the Pome that declares the fn. A call that the feature would accept says how to enable it.
#[test]
fn the_module_of_the_call_decides() {
    let rendered = |manifest: &str, call: &str| {
        let main = format!("import Kit\n\nfn main() {{\n  _ = {call}\n  ()\n}}\n");
        let fs = MemoryFiles::new([
            ("app/Pome.toml", manifest),
            ("app/src/main.emel", main.as_str()),
            (
                "deps/kit/src/lib.emel",
                "pub type Price(yen: Int)\n\npub fn sum(a: Int, b: Int = 1) -> Int { a + b }\n\npub fn twice(a: Int) -> Int { sum(a) * 2 }\n\npub fn off(price: Price, rate: Int = 1) -> Int { price.yen - rate }\n",
            ),
        ]);
        let mut input = Input::resolve(&fs, Path::new("app")).unwrap();
        input.dependencies.manifest = "/app/Pome.toml".into();
        input.dependencies.pomes.push(DependencyPome {
            name: "github.com/acme/kit".into(),
            dir: "/deps/kit".into(),
            last_element: "kit".into(),
            module: None,
            emela: None,
            targets: None,
            version: "v1.0.0".into(),
            dependencies: Vec::new(),
            experimental: Features::new(["default-arguments"]),
        });
        input.dependencies.project.push(DependencyRef {
            pome: 0,
            module: None,
        });
        let (analysis, _) = check(&fs, &input, &mut Typecheck::default());
        render(&analysis.diagnostics, &analysis.sources, false)
    };
    let help = "help: enable it with `default-arguments = true`";
    for (call, callee) in [
        ("Kit.sum(1)", "sum"),
        ("1 |> Kit.sum", "sum"),
        ("Kit.Price(3).off()", "off"),
    ] {
        assert_eq!(rendered(ENABLED, call), "", "{call}");
        let text = rendered("", call);
        assert!(text.contains("error[E3101]: wrong number"), "{text}");
        assert!(text.contains(&format!("{callee}` takes ")), "{text}");
        assert!(
            text.contains("note: experimental feature `default-arguments`"),
            "{text}"
        );
        assert!(text.contains(help), "{text}");
    }
    // Every argument is passed, and the dependency uses its own setting.
    for call in ["Kit.sum(1, 2)", "Kit.twice(1)", "Kit.Price(3).off(1)"] {
        assert_eq!(rendered("", call), "", "{call}");
    }
    // The feature would not accept these.
    for call in ["Kit.sum()", "Kit.sum(1, 2, 3)", "Kit.sum(b: 1)"] {
        let text = rendered("", call);
        assert!(text.contains("` takes 2, found"), "{text}");
        assert!(!text.contains("experimental"), "{text}");
    }
}
