//! Markup in `.emelx` files (experimental `markup`, `[fn.markup]`) through the commands.

use std::path::Path;

use emela_driver::{
    CoreJs, DependencyPome, DependencyRef, Features, FmtTarget, Input, Lower, MemoryFiles, OsFs,
    Output, RunOptions, build, check, fmt_targets, render, run,
};

const HTML: &str = include_str!("markup/html.emel");
const MAIN: &str = include_str!("markup/main.emelx");
const ENABLED: &str = "[experimental]\nmarkup = true\n";

fn files(manifest: &str, files: &[(&str, &str)]) -> MemoryFiles {
    let mut all = vec![("app/Pome.toml", manifest)];
    all.extend(files.iter().copied());
    MemoryFiles::new(all)
}

/// The diagnostics of `emela check` for a project that enables markup, as rendered.
fn checked(sources: &[(&str, &str)]) -> String {
    let fs = files(ENABLED, sources);
    let input = Input::resolve(&fs, Path::new("app"))
        .unwrap()
        .with_tests(&fs);
    let (analysis, _) = check(&fs, &input, &mut Lower::default());
    render(&analysis.diagnostics, &analysis.sources, false)
}

/// The output of `emela run` for a program without diagnostics.
fn printed(name: &str, sources: &[(&str, &str)]) -> String {
    let fs = files(ENABLED, sources);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let options = RunOptions {
        out_dir: std::env::temp_dir()
            .join(format!("emela-driver-markup-{}-{name}", std::process::id())),
        js_host: emela_driver::js_host_program(),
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
    assert_eq!(render(&analysis.diagnostics, &analysis.sources, false), "");
    let output = output.unwrap();
    assert_eq!(output.code, 0);
    String::from_utf8(output.stdout).unwrap()
}

/// `[fn.markup]`: elements, fragments, attributes, holes and text, in a library that knows nothing
/// of markup. White space with a line break and a hole with only comments leave nothing.
#[test]
fn markup_is_calls() {
    let stdout = printed(
        "html",
        &[("app/src/html.emel", HTML), ("app/src/main.emelx", MAIN)],
    );
    assert_eq!(
        stdout,
        concat!(
            "<div class=\"page\"><h1>Hello, &lt;Ann&gt; &amp; co</h1><br><ul><li>one</li>",
            "<li>two</li></ul><p>it's   two lines</p><a href=\"/about?a=1&amp;b=2\">About</a>",
            "</div>\nTrue\n"
        )
    );
}

/// `[fn.markup]`, `[fn.args]`: an element is a call of the fn that its tag names, so an attribute or
/// the children that it leaves out have their default values (Experimental `default-arguments`). One
/// without a default value is reported at the element.
#[test]
fn elements_leave_out_default_values() {
    let checked = |main: &str| {
        let main = format!(
            "fn text(s: String) -> String {{ s }}\n\nfn card(title: fn() -> String, size: fn() -> Int = || 1, children: List[fn() -> String] = []) -> String {{\n  \"#{{title()}}#{{size()}}#{{children.length()}}\"\n}}\n\nfn main() {{\n  _ = {main}\n  ()\n}}\n"
        );
        let fs = files(
            "[experimental]\nmarkup = true\ndefault-arguments = true\n",
            &[("app/src/main.emelx", &main)],
        );
        let input = Input::resolve(&fs, Path::new("app")).unwrap();
        let (analysis, _) = check(&fs, &input, &mut Lower::default());
        render(&analysis.diagnostics, &analysis.sources, false)
    };
    assert_eq!(checked("<card title=\"a\" />"), "");
    assert_eq!(checked("<card title=\"a\" size={2}>b</card>"), "");
    let missing = checked("<card size={2} />");
    assert!(
        missing.contains("error[E3101]: missing argument `title` in call of `card`"),
        "{missing}"
    );
    assert!(missing.contains("main.emelx:8:7"), "{missing}");
}

/// `[fn.markup]`: an attribute without a value is the variable of its name, a tag is any fn or
/// function value in scope, and `<f />` passes no `children`. Markup is an expression wherever one
/// can be.
#[test]
fn markup_is_an_expression_anywhere() {
    let main = "\
import Std.Console.{Console, SystemConsole}

fn text(s: String) -> String { \"'#{s}'\" }

fn fragment(children: List[fn() -> String]) -> String {
  \"(#{String.join(children.map(|c| c()), \" \")})\"
}

fn named(name: fn() -> String, size: fn() -> Int, children: List[fn() -> String]) -> String {
  \"#{name()}:#{size()}#{fragment(children)}\"
}

fn hr() -> String { \"--\" }

fn main() {
  with SystemConsole {
    console <- Console
    name = \"n\"
    size = 1
    line = || <hr />
    fn twice() -> String { \"#{<hr />}#{<hr />}\" }
    one = <named name size={size + 1}><line />{line()}</named>
    two: String = <>#{one} a
      b<named size name=\"x#{size}\"></named></>
    [one, two, if size <2 { <twice /> } else { \"\" }, <></>].each(|s| console.print_line(s))
  }
}
\
";
    assert_eq!(
        printed("anywhere", &[("app/src/main.emelx", main)]),
        "n:2(-- --)\n('n:2(-- --) a b' x1:1())\n----\n()\n"
    );
}

/// `[fn.markup]`, `[diag.list]`: the errors of markup, and those of the calls at what is written.
#[test]
fn errors_are_at_what_is_written() {
    let main = "\
import Html.{a, br, div, text}

fn page(class: String) -> String {
  <div>
    <span>x</span>
    <a href={1} target=\"_blank\">go</a>
    <br></br>
    <>x</>
  </div>
}

fn main() {}
";
    insta::assert_snapshot!(checked(&[
        ("app/src/html.emel", HTML),
        ("app/src/main.emelx", main)
    ]));
}

/// `[fn.markup]`, `[diag.list]`: E1501, E1502 and E1503 with their help and the note of the feature.
#[test]
fn syntax_errors() {
    let main = "\
fn page() -> String {
  <input type=\"text\" data-x=\"a\">a > b</div>
}

fn main() {}
";
    insta::assert_snapshot!(checked(&[("app/src/main.emelx", main)]));
}

/// `[module.name]`: `.emel` and `.emelx` files make modules by the same rules, also under the test
/// root. There is no markup in a `.emel` file.
#[test]
fn modules_of_both_kinds_of_files() {
    let library = "pub fn one() -> Int { 1 }\n";
    let main = "import View.{one}\nimport Lists.Both.{two}\n\nfn main() { _ = one() + two() }\n";
    let both = "import View.{one}\n\npub fn two() -> Int { one() + 1 }\n";
    let sources = [
        ("app/src/main.emel", main),
        ("app/src/view.emelx", library),
        ("app/src/lists/both.emel", both),
        (
            "app/test/case.emelx",
            "import View.{one}\n\n@test\nfn t() { assert one() == 1 }\n",
        ),
    ];
    assert_eq!(checked(&sources), "");
    let twice = [
        ("app/src/main.emelx", "fn main() {}\n"),
        ("app/src/main.emel", "fn main() {}\n"),
    ];
    insta::assert_snapshot!(checked(&twice));
    let in_emel = "fn p() -> Int { 1 }\n\nfn main() {\n  _ = <p />\n}\n";
    assert!(checked(&[("app/src/main.emel", in_emel)]).contains("E1102"));
}

/// `[module.name]`: where the feature is not enabled, a `.emelx` file is ignored, and E2004, E2007
/// and E2008 name the feature when one would give what is missing.
#[test]
fn without_the_feature() {
    let out = std::env::temp_dir().join(format!("emela-driver-markup-{}-off", std::process::id()));
    let rendered = |sources: &[(&str, &str)], path: &str| {
        let fs = files("", sources);
        let input = Input::resolve(&fs, Path::new(path)).unwrap();
        let (analysis, _) = build(&fs, &input, &mut Lower::default(), &mut CoreJs, &out);
        let _ = std::fs::remove_dir_all(&out);
        render(&analysis.diagnostics, &analysis.sources, false)
    };
    let import = "import View\nimport Other\n\nfn main() {}\n";
    let view = "<\n";
    insta::assert_snapshot!(rendered(
        &[("app/src/main.emel", import), ("app/src/view.emelx", view)],
        "app"
    ));
    insta::assert_snapshot!(rendered(&[("app/src/main.emelx", view)], "app"));
    insta::assert_snapshot!(rendered(&[("app/src/lib.emelx", view)], "app"));
    insta::assert_snapshot!(rendered(
        &[("app/src/main.emelx", view)],
        "app/src/main.emelx"
    ));
    assert!(!rendered(&[], "app").contains("markup"));
    // Two files of one name are no duplicate, as only one of them is a module.
    let main = "fn main() {}\n";
    assert_eq!(
        rendered(
            &[("app/src/main.emel", main), ("app/src/main.emelx", view)],
            "app"
        ),
        ""
    );
}

/// `[cmd.build]`: the flag enables the feature too, also for the entry and for a single file.
#[test]
fn enabled_by_a_flag() {
    let sources = [
        ("app/src/lib.emelx", "fn a() {}\n"),
        ("one.emelx", MAIN),
        ("html.emel", HTML),
    ];
    let fs = files("", &sources);
    for path in ["app", "one.emelx"] {
        let flags = vec!["markup".to_owned()];
        let input = Input::resolve_with(&fs, Path::new(path), flags).unwrap();
        assert_eq!(input.library_only, path == "app");
        let (analysis, _) = check(&fs, &input, &mut Lower::default());
        assert_eq!(render(&analysis.diagnostics, &analysis.sources, false), "");
        assert!(analysis.entry.is_some());
    }
}

/// `[fmt.markup]`: a directory gives its `.emelx` files where the project enables the feature. A
/// file given by itself is formatted anywhere.
#[test]
fn files_to_format() {
    let sources = [("app/src/main.emel", ""), ("app/src/view.emelx", "")];
    let displayed = |manifest: &str, path: &str| {
        let (targets, failures) = fmt_targets(&files(manifest, &sources), &[path.into()]);
        assert!(failures.is_empty());
        let display = |t: FmtTarget| t.display;
        targets.into_iter().map(display).collect::<Vec<_>>()
    };
    assert_eq!(
        displayed(ENABLED, "app"),
        ["src/main.emel", "src/view.emelx"]
    );
    assert_eq!(displayed("", "app"), ["src/main.emel"]);
    assert_eq!(displayed("", "app/src/view.emelx"), ["src/view.emelx"]);
}

/// `[module.name]`, `[module.pome]`: whether the `.emelx` files of a dependency are modules is told
/// by its own `Pome.toml`, not by that of the project.
#[test]
fn dependencies_enable_it_for_themselves() {
    let rendered = |enabled: &[&str]| {
        let sources = [
            (
                "app/src/main.emel",
                "import Kit\n\nfn main() { _ = Kit.one() }\n",
            ),
            ("deps/kit/src/lib.emelx", "pub fn one() -> Int { 1 }\n"),
        ];
        let fs = files("", &sources);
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
            experimental: Features::new(enabled.iter().copied()),
        });
        input.dependencies.project.push(DependencyRef {
            pome: 0,
            module: None,
        });
        let (analysis, _) = check(&fs, &input, &mut Lower::default());
        render(&analysis.diagnostics, &analysis.sources, false)
    };
    assert_eq!(rendered(&["markup"]), "");
    assert!(rendered(&[]).contains("undefined module `Kit`"));
}

/// `[target.js.module]`: `.emelx` files are not copied next to the host files where they are sources.
#[test]
fn sources_are_not_copied_to_the_output() {
    let dir = std::env::temp_dir().join(format!("emela-driver-markup-{}-copy", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let main = "@external(js, \"./host.mjs\", \"one\")\npure fn one() -> Int\n\nfn main() { _ = dbg(one()) }\n";
    for (path, text) in [
        ("src/main.emel", main),
        ("src/view.emelx", "fn a() {}\n"),
        ("src/host.mjs", "export const one = () => 1;\n"),
    ] {
        std::fs::write(dir.join(path), text).unwrap();
    }
    let copied = |manifest: &str| {
        std::fs::write(dir.join("Pome.toml"), manifest).unwrap();
        let input = Input::resolve(&OsFs, &dir).unwrap();
        let out = dir.join("out");
        let (analysis, _) = build(&OsFs, &input, &mut Lower::default(), &mut CoreJs, &out);
        assert!(!analysis.has_errors(), "{:?}", analysis.diagnostics);
        let entries = std::fs::read_dir(out.join("emela_project")).unwrap();
        let mut names: Vec<_> = entries
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        std::fs::remove_dir_all(out).unwrap();
        names
    };
    assert_eq!(copied(""), ["host.mjs", "view.emelx"]);
    assert_eq!(copied(ENABLED), ["host.mjs"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `[effect.use]`: an effect alias is no value, also as a tag and where markup calls a fn without
/// writing its name (E4404).
#[test]
fn an_effect_alias_is_no_tag() {
    let main = "\
import Std.Console.{Console}

fn tag() -> String uses Console {
  log <- Console
  <log />
}

fn words() -> String uses Console {
  text <- Console
  <>a</>
}

fn fragment(children: List[fn() -> String]) -> String { \"\" }

fn main() {}
";
    insta::assert_snapshot!(checked(&[("app/src/main.emelx", main)]));
}
