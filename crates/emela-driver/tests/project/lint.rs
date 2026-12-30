//! `emela lint` (`[cmd.lint]`): the lints, and the rounds of `--fix`.

use std::io;
use std::path::{Path, PathBuf};

use emela_driver::{
    Analysis, CodeAction, CodeActionKind, Dependencies, DependencyPome, DependencyRef, Diagnostic,
    Features, FileId, Frontend, Input, MemoryFiles, Parsed, SourceFile, Typecheck, check, code,
    lint, lint_fix,
};
use emela_resolve::ModuleId;
use emela_syntax::SyntaxFeatures;
use line_index::{TextRange, TextSize};

fn project(files: &[(&str, &str)]) -> MemoryFiles {
    MemoryFiles::new([("/app/Pome.toml", "")].iter().chain(files).copied())
}

fn input(fs: &MemoryFiles) -> Input {
    Input::resolve(fs, Path::new("/app"))
        .unwrap()
        .with_tests(fs)
}

fn shown(analysis: &Analysis) -> Vec<String> {
    analysis
        .diagnostics
        .iter()
        .map(|d| format!("{} {}", d.code.unwrap_or("-"), d.message))
        .collect()
}

fn linted(fs: &MemoryFiles, input: &Input) -> Vec<String> {
    shown(&lint(fs, input, &mut Typecheck::default(), &[]).0)
}

/// What `--fix` reports, and the files it writes.
fn fixed(
    fs: &MemoryFiles,
    input: &Input,
    found: &[Diagnostic],
) -> (Vec<String>, Vec<(PathBuf, String)>) {
    let mut written = Vec::new();
    let mut write = |path: &Path, text: &str| {
        written.push((path.to_owned(), text.to_owned()));
        Ok(())
    };
    let analysis = lint_fix(fs, input, Typecheck::default, found, &mut write);
    (shown(&analysis), written)
}

/// The text that `--fix` gives to a project of one file, and what it reports.
fn fixed_main(text: &str) -> (String, Vec<String>) {
    let fs = project(&[("/app/src/main.emel", text)]);
    let (reported, written) = fixed(&fs, &input(&fs), &[]);
    let text = match written.as_slice() {
        [] => text.to_owned(),
        [(path, new)] => {
            assert_eq!(path, Path::new("/app/src/main.emel"));
            new.clone()
        }
        more => panic!("more than one file: {more:?}"),
    };
    (text, reported)
}

const LOGGER: &str = "effect Logger {\n  fn info(msg: String) -> ()\n}\n\n";

/// The quick fix of E1406 is automatic (`[lsp.code-action]`), so `--fix` rewrites a guard written
/// after `if`, and the result has no diagnostic.
#[test]
fn a_guard_after_if_is_fixed() {
    let text = |keyword: &str| {
        format!(
            "error Boom(code: Int)

fn f(o: Option[Int]) -> Int {{
  o match {{
    Some(x) {keyword} x > 0 -> x
    _ -> 0
  }}
}}

fn g() -> Int fails Boom {{
  fail Boom(code: 1)
}}

fn main() {{
  dbg(g() escape {{
    Boom(code:) {keyword} code > 0 -> f(Some(code))
    Boom(_) -> 0
  }})
  ()
}}
"
        )
    };
    assert_eq!(fixed_main(&text("if")), (text("where"), vec![]));
}

/// `[module.pub-signature]`: where W3003 is reported, and the clauses its message shows.
#[test]
fn omitted_annotations_are_reported() {
    let text = format!(
        "{LOGGER}error Bad(n: Int)

pub fn parse(n: Int) {{
  logger <- Logger
  logger.info(\"x\")
  if n > 0 {{ n }} else {{ fail Bad(n:) }}
}}

pub fn only_uses(n: Int) -> Int {{
  logger <- Logger
  logger.info(\"x\")
  n
}}

pub fn only_ret() uses {{ Logger }} {{
  logger <- Logger
  logger.info(\"x\")
}}

pub fn pure_fn(n: Int) {{ n }}

pub fn apply(f: fn(Int) -> Int) {{ f(1) }}

pub fn wrap(f: fn(Int) -> Int) {{ |x| f(x) }}
"
    );
    let fs = project(&[("/app/src/main.emel", &text)]);
    assert_eq!(
        linted(&fs, &input(&fs)),
        [
            "W3003 public function `parse` omits `-> Int fails Bad uses { Logger }`",
            "W3003 public function `only_uses` omits `uses { Logger }`",
            "W3003 public function `only_ret` omits `-> ()`",
            "W3003 public function `pure_fn` omits `-> Int`",
            "W3003 public function `apply` omits `-> Int`",
            "W3003 public function `wrap` omits `-> fn(Int) -> Int fails E(f) uses { R(f) }`",
        ]
    );
    let (analysis, _) = lint(&fs, &input(&fs), &mut Typecheck::default(), &[]);
    let Some(emela_driver::Location::Span(span)) = &analysis.diagnostics[0].location else {
        panic!("no location");
    };
    assert_eq!(&analysis.sources[span.file].text()[span.range], "parse");
    assert_eq!(
        analysis.diagnostics[0].severity,
        emela_driver::Severity::Warning
    );
}

/// `[module.pub-signature]`: a written return type with an omitted fails, an inferred R that is
/// empty or only a hidden set, a fn that is not pub, and one without a body.
#[test]
fn annotations_that_need_not_be_written_are_not_reported() {
    let text = "pub fn no_errors(n: Int) -> Int { n }

pub fn apply(f: fn(Int) -> Int) -> Int fails {} { f(1) }

pub fn call(f: fn(Int) -> Int) -> Int { f(1) }

fn private(n: Int) { n }

@external(js, \"./h.mjs\", \"h\")
pub fn host(n: Int) -> Int
";
    let fs = project(&[("/app/src/main.emel", text)]);
    assert_eq!(linted(&fs, &input(&fs)), Vec::<String>::new());
}

/// The declarations that the programs with W3102 use.
const SCOPES: &str = "effect Logger {
  fn info(msg: String) -> ()
}

handler Quiet: Logger {
  fn info(msg) { () }
}

error Stop()

error Again()

fn work(n: Int) -> Int fails Stop | Again {
  if n == 0 { fail Stop() } else { fail Again() }
}

";

/// The W3102 of a project of one file, as the text of the call and the first line of the construct
/// that the label points at. Every diagnostic is one.
fn self_calls(manifest: &str, text: &str) -> Vec<(String, String)> {
    let text = format!("{SCOPES}{text}");
    let fs = MemoryFiles::new([
        ("/app/Pome.toml", manifest),
        ("/app/src/main.emel", text.as_str()),
    ]);
    let (analysis, _) = lint(&fs, &input(&fs), &mut Typecheck::default(), &[]);
    analysis
        .diagnostics
        .iter()
        .map(|d| {
            assert_eq!(d.code, Some("W3102"), "{:?}", shown(&analysis));
            assert_eq!(d.severity, emela_driver::Severity::Warning);
            let Some(emela_driver::Location::Span(call)) = &d.location else {
                panic!("no location");
            };
            let [label] = d.labels.as_slice() else {
                panic!("not one label: {d:?}");
            };
            let at = |span: &emela_driver::Span| &analysis.sources[span.file].text()[span.range];
            let construct = at(&label.span).lines().next().unwrap();
            (at(call).to_owned(), construct.to_owned())
        })
        .collect()
}

fn pairs(found: &[(String, String)]) -> Vec<(&str, &str)> {
    found
        .iter()
        .map(|(call, construct)| (call.as_str(), construct.as_str()))
        .collect()
}

/// `[fn.loop]`: W3102 in the target of an `escape` and in the body of a `with`, with its message,
/// label and help. It is a lint, so the check that the other commands make does not have it.
#[test]
fn a_self_call_that_is_not_guaranteed_is_reported() {
    let text = format!(
        "{SCOPES}fn count(n: Int) -> Int fails Stop {{
  if n < 0 {{ fail Stop() }}
  if n == 0 {{ 0 }} else {{ count(n - 1) escape {{ Stop() -> 0 }} }}
}}

pub fn walk(n: Int) -> Int {{
  if n == 0 {{ 0 }} else {{ with Quiet {{ walk(n - 1) }} }}
}}
"
    );
    let fs = project(&[("/app/src/main.emel", &text)]);
    let (analysis, _) = lint(&fs, &input(&fs), &mut Typecheck::default(), &[]);
    let found: Vec<_> = analysis
        .diagnostics
        .iter()
        .map(|d| (d.message.as_str(), d.labels[0].message.as_str(), &d.notes))
        .collect();
    let help = |construct: &str| {
        vec![format!(
            "help: write the `{construct}` outside the recursion, or bind the result of the call \
             to a name if the recursion is not meant as a loop"
        )]
    };
    assert_eq!(
        found,
        [
            (
                "self call to `count` is not guaranteed to run in constant stack space",
                "the arms of this `escape` can run after it",
                &help("escape")
            ),
            (
                "self call to `walk` is not guaranteed to run in constant stack space",
                "the body of a `with` is not in tail position",
                &help("with")
            ),
        ]
    );
    let (analysis, _) = check(&fs, &input(&fs), &mut Typecheck::default());
    assert_eq!(shown(&analysis), Vec::<String>::new());
}

/// `[fn.loop]`: the rest of a `scoped with` (Experimental `scoped-with`) is the body of a with, so a
/// self call that ends it is not in tail position.
#[test]
fn a_self_call_in_the_rest_of_a_scoped_with() {
    let found = self_calls(
        "[experimental]\nscoped-with = true\n",
        "pub fn walk(n: Int) -> Int {
  scoped with Quiet
  if n == 0 { 0 } else { walk(n - 1) }
}
",
    );
    assert_eq!(pairs(&found), [("walk(n - 1)", "scoped with Quiet")]);
}

/// `[fn.loop]`: a call looks like a tail call through every construct that hands on its tail
/// position. The innermost `escape` or `with` around it is the one shown.
#[test]
fn what_looks_like_a_tail_call() {
    let found = self_calls(
        "",
        "fn arms(n: Int) -> Int {
  with Quiet {
    n match {
      0 -> 0
      1 -> arms(n - 1)
      _ -> if n > 9 { arms(n - 2) } else { arms(n - 3) }
    }
  }
}

fn both(n: Int) -> Bool {
  with Quiet { n == 0 || n > 0 && both(n - 1) }
}

fn piped(n: Int) -> Int {
  with Quiet { if n > 9 { n - 1 |> piped } else { n - 1 |> piped() } }
}

fn nested(n: Int) -> Int fails Stop {
  if n == 0 { fail Stop() }
  with Quiet { nested(n - 1) escape { Stop() -> nested(n - 2) } }
}

fn arm_in_target(n: Int) -> Int fails Stop {
  { work(n) escape { Again() -> arm_in_target(n - 1) } } escape { Stop() -> 0 }
}

type Box(n: Int)

fn method(b: Box, n: Int) -> Int {
  with Quiet { if n == 0 { b.n } else { b.method(n - 1) } }
}
",
    );
    assert_eq!(
        pairs(&found),
        [
            ("arms(n - 1)", "with Quiet {"),
            ("arms(n - 2)", "with Quiet {"),
            ("arms(n - 3)", "with Quiet {"),
            (
                "both(n - 1)",
                "with Quiet { n == 0 || n > 0 && both(n - 1) }"
            ),
            (
                "n - 1 |> piped",
                "with Quiet { if n > 9 { n - 1 |> piped } else { n - 1 |> piped() } }"
            ),
            (
                "piped()",
                "with Quiet { if n > 9 { n - 1 |> piped } else { n - 1 |> piped() } }"
            ),
            (
                "nested(n - 1)",
                "nested(n - 1) escape { Stop() -> nested(n - 2) }"
            ),
            (
                "nested(n - 2)",
                "with Quiet { nested(n - 1) escape { Stop() -> nested(n - 2) } }"
            ),
            (
                "arm_in_target(n - 1)",
                "{ work(n) escape { Again() -> arm_in_target(n - 1) } } escape { Stop() -> 0 }"
            ),
            (
                "b.method(n - 1)",
                "with Quiet { if n == 0 { b.n } else { b.method(n - 1) } }"
            ),
        ]
    );
}

/// `[fn.loop]`: a local fn is a function whose own calls are looked at, wherever it is declared. A
/// call to it from outside its body, or to the enclosing fn from inside it, is not a self call.
#[test]
fn self_calls_of_local_fns() {
    let found = self_calls(
        "",
        "impl Box: Show {
  fn show(self) {
    fn go(n: Int) -> String { with Quiet { if n == 0 { \"\" } else { go(n - 1) } } }
    with Quiet { go(self.n) }
  }
}

type Box(n: Int)

fn outer(n: Int) -> Int {
  fn inner(m: Int) -> Int { with Quiet { if m == 0 { 0 } else { outer(m - 1) } } }
  with Quiet { inner(n) }
}
",
    );
    assert_eq!(
        pairs(&found),
        [(
            "go(n - 1)",
            "with Quiet { if n == 0 { \"\" } else { go(n - 1) } }"
        )]
    );
}

/// `[fn.loop]`: what is a tail call, what does not look like one, and what is not a self call.
#[test]
fn self_calls_that_are_not_reported() {
    let found = self_calls(
        "",
        "fn tail(n: Int) -> Int {
  work(n) escape {
    Stop() -> 0
    Again() -> tail(n - 1)
  }
}

fn bound(n: Int) -> Int {
  with Quiet {
    rest = if n == 0 { 0 } else { bound(n - 1) }
    rest
  }
}

fn used(n: Int) -> Int {
  with Quiet { if n == 0 { 0 } else { 1 + used(n - 1) } }
}

fn argument(n: Int) -> Int {
  with Quiet { if n == 0 { 0 } else { Int.abs(argument(n - 1)) } }
}

fn scrutinee(n: Int) -> Int {
  with Quiet { if n == 0 { 0 } else { scrutinee(n - 1) match { m -> m } } }
}

fn statement(n: Int) -> () {
  with Quiet {
    if n > 0 { statement(n - 1) }
    ()
  }
}

fn lambda(n: Int) -> fn(Int) -> Int {
  with Quiet { |m| if m == 0 { n } else { lambda(m - 1)(m) } }
}

fn in_loop(n: Int) -> Int {
  with Quiet { loop go(m: n) { if m > 9 { go(m - 1) } else { if m == 0 { 0 } else { in_loop(m - 1) } } } }
}

fn even(n: Int) -> Bool { with Quiet { if n == 0 { True } else { odd(n - 1) } } }

fn odd(n: Int) -> Bool { with Quiet { if n == 0 { False } else { even(n - 1) } } }
",
    );
    assert_eq!(pairs(&found), []);
}

/// `[effect.use]`: a call with an effect alias as an argument is in the body of a `with`, which
/// this lint shows at the argument. A call that only has one in a nested call is a tail call.
#[test]
fn a_self_call_that_takes_an_effect_alias() {
    let found = self_calls(
        "",
        "fn walk(n: Int, l: use Logger) -> Int uses { Logger } {
  log <- Logger
  if n == 0 { size(l) } else { walk(n - 1, log) }
}

fn piped(l: use Logger, n: Int) -> Int uses { Logger } {
  log <- Logger
  if n == 0 { size(l) } else { log |> piped(n - 1) }
}

fn in_with(l: use Logger, n: Int) -> Int uses { Logger } {
  log <- Logger
  with Quiet { if n == 0 { size(l) } else { in_with(log, n - 1) } }
}

fn size(l: use Logger) -> Int { 1 }

fn nested(n: Int) -> Int {
  log <- Logger
  if n == 0 { 0 } else { nested(n - size(log)) }
}
",
    );
    assert_eq!(
        pairs(&found),
        [
            ("walk(n - 1, log)", "log"),
            ("piped(n - 1)", "log"),
            ("in_with(log, n - 1)", "log"),
        ]
    );
}

/// `[fn.loop]`: a call to the name of a loop expression in the body of a `with` stays E3111.
#[test]
fn a_call_to_a_loop_in_a_with_is_an_error() {
    let fs = project(&[(
        "/app/src/main.emel",
        &format!(
            "{SCOPES}fn f(n: Int) -> Int {{\n  loop go(m: n) {{ with Quiet {{ if m == 0 {{ 0 }} else {{ go(m - 1) }} }} }}\n}}\n"
        ),
    )]);
    assert_eq!(
        linted(&fs, &input(&fs)),
        ["E3111 call to `go` is not in tail position"]
    );
    // An effect alias as an argument puts the call in the body of a `with` (`[effect.use]`).
    for call in ["go(log, m - 1)", "log |> go(m - 1)", "go(m: m - 1, log:)"] {
        let fs = project(&[(
            "/app/src/main.emel",
            &format!(
                "{SCOPES}fn f(first: use Logger) -> Int {{\n  loop go(log: first, m: 3) {{\n    log <- Logger\n    if m == 0 {{ 0 }} else {{ {call} }}\n  }}\n}}\n"
            ),
        )]);
        // The parameter of the loop is `first`, so E4405 is reported too.
        assert_eq!(
            linted(&fs, &input(&fs))[0],
            "E3111 call to `go` is not in tail position",
            "{call}"
        );
    }
}

/// `[fn.loop]`: the rest of a block after an ensure statement and the instead block hand on the
/// tail position (Experimental `ensure`).
#[test]
fn self_calls_after_an_ensure_statement() {
    let found = self_calls(
        "[experimental]\nensure = true\n",
        "fn down(n: Int) -> Int {
  with Quiet {
    ensure n < 100 instead { down(n - 10) }
    ensure n > 0 instead { 0 }
    down(n - 1)
  }
}
",
    );
    assert_eq!(
        pairs(&found),
        [
            ("down(n - 10)", "with Quiet {"),
            ("down(n - 1)", "with Quiet {"),
        ]
    );
}

/// The lints of a file are in the order of their positions, whatever their codes are.
#[test]
fn lints_are_in_the_order_of_their_positions() {
    let text = format!(
        "{SCOPES}pub fn walk(n: Int) -> Int {{ with Quiet {{ if n == 0 {{ 0 }} else {{ walk(n - 1) }} }} }}\n\npub fn one() {{ 1 }}\n"
    );
    let fs = project(&[("/app/src/main.emel", &text)]);
    let codes: Vec<_> = linted(&fs, &input(&fs))
        .iter()
        .map(|d| d[..5].to_owned())
        .collect();
    assert_eq!(codes, ["W3102", "W3003"]);
}

/// `[diag]`: lints are not reported by the check that the other commands make.
#[test]
fn the_check_has_no_lints() {
    let fs = project(&[("/app/src/main.emel", "pub fn one() { 1 }\n")]);
    let (analysis, _) = check(&fs, &input(&fs), &mut Typecheck::default());
    assert_eq!(shown(&analysis), Vec::<String>::new());
    assert_eq!(linted(&fs, &input(&fs)).len(), 1);
}

/// `[cmd.lint]`: with an error, in any file or found before the check, there are no lints.
#[test]
fn an_error_leaves_out_the_lints() {
    let fs = project(&[
        ("/app/src/main.emel", "pub fn one() { 1 }\n"),
        ("/app/src/util.emel", "fn two() -> Int { \"two\" }\n"),
    ]);
    let reported = linted(&fs, &input(&fs));
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(reported[0].starts_with("E3001"), "{reported:?}");

    let fs = project(&[("/app/src/main.emel", "pub fn one() { 1 }\n")]);
    let found = [Diagnostic::error("unknown target").with_code(code::UNKNOWN_BUILD_TARGET)];
    let (analysis, _) = lint(&fs, &input(&fs), &mut Typecheck::default(), &found);
    assert_eq!(shown(&analysis), ["E2302 unknown target"]);
    let (reported, written) = fixed(&fs, &input(&fs), &found);
    assert_eq!(reported, ["E2302 unknown target"]);
    assert_eq!(written, []);
}

/// `[cmd.lint]`: the files of the project, the test root included, are linted and rewritten, and a
/// dependency is not.
#[test]
fn dependencies_are_left_alone() {
    let fs = project(&[
        (
            "/app/src/main.emel",
            "import Quince\n\npub fn one() { Quince.two() }\n",
        ),
        ("/app/src/clean.emel", "pub fn three() -> Int { 3 }\n"),
        ("/app/test/one_test.emel", "pub fn helper() { 4 }\n"),
        ("/deps/quince/Pome.toml", ""),
        ("/deps/quince/src/lib.emel", "pub fn two() { 2 }\n"),
    ]);
    let mut input = input(&fs);
    input.dependencies = Dependencies {
        pomes: vec![DependencyPome {
            name: "github.com/acme/quince".into(),
            dir: "/deps/quince".into(),
            last_element: "quince".into(),
            module: None,
            emela: Some(env!("CARGO_PKG_VERSION").into()),
            targets: None,
            version: "v1.0.0".into(),
            dependencies: Vec::new(),
            experimental: Features::default(),
        }],
        project: vec![DependencyRef {
            pome: 0,
            module: None,
        }],
        dev: Vec::new(),
        manifest: "/app/Pome.toml".into(),
        allow_external: Vec::new(),
    };
    let mut lints = linted(&fs, &input);
    lints.sort();
    assert_eq!(
        lints,
        [
            "W3003 public function `helper` omits `-> Int`",
            "W3003 public function `one` omits `-> Int`",
        ]
    );
    let (reported, written) = fixed(&fs, &input, &[]);
    assert_eq!(reported, Vec::<String>::new());
    assert_eq!(
        written,
        [
            (
                "/app/src/main.emel".into(),
                "import Quince\n\npub fn one() -> Int { Quince.two() }\n".to_owned()
            ),
            (
                "/app/test/one_test.emel".into(),
                "pub fn helper() -> Int { 4 }\n".to_owned()
            ),
        ]
    );
}

/// `[cmd.lint]`: in single-file mode only the file given is rewritten, and the rounds end although
/// a file it imports still has an automatic quick fix.
#[test]
fn a_single_file_is_the_only_one_rewritten() {
    let fs = MemoryFiles::new([
        (
            "/tmp/alpha.emel",
            "import Beta\n\npub fn one() { Beta.two() }\n",
        ),
        ("/tmp/beta.emel", "pub fn two() { 2 }\n"),
    ]);
    let input = Input::resolve(&fs, Path::new("/tmp/alpha.emel")).unwrap();
    let (reported, written) = fixed(&fs, &input, &[]);
    assert_eq!(reported, ["W3003 public function `two` omits `-> Int`"]);
    assert_eq!(
        written,
        [(
            "/tmp/alpha.emel".into(),
            "import Beta\n\npub fn one() -> Int { Beta.two() }\n".to_owned()
        )]
    );
}

/// `[cmd.lint]`: two fixes that insert at the same position are applied in two rounds, the one
/// reported first in the first, and comments and layout stay.
#[test]
fn overlapping_fixes_wait_for_the_next_round() {
    let effects = format!("{LOGGER}effect Db {{\n  fn get(key: String) -> String\n}}\n\n");
    let (text, reported) = fixed_main(&format!(
        "{effects}pub fn both() {{   # kept
  (use Logger).info((use Db).get(\"a\"))
  (use Logger).info(\"b\")
}}
"
    ));
    assert_eq!(
        text,
        format!(
            "{effects}pub fn both() -> () uses {{ Logger, Db }} {{   # kept
  logger <- Logger
  db <- Db
  logger.info(db.get(\"a\"))
  logger <- Logger
  logger.info(\"b\")
}}
"
        )
    );
    assert_eq!(reported, Vec::<String>::new());
}

/// `[lsp.code-action]`: E4410 is fixed where an effect alias means the same, also without the
/// parentheses; an argument and a binding that an alias cannot replace remain.
#[test]
fn use_expressions_are_fixed_where_an_alias_means_the_same() {
    let head = format!("{LOGGER}fn keep(log: use Logger) -> () {{ log.info(\"kept\") }}\n\n");
    let (text, reported) = fixed_main(&format!(
        "{head}fn f() {{
  use Logger.info(\"a\")
  log = use Logger
  log.info(\"b\")
  kept = use Logger
  keep(kept)
  keep(use Logger)
}}
"
    ));
    assert_eq!(
        text,
        format!(
            "{head}fn f() {{
  logger <- Logger
  logger.info(\"a\")
  log <- Logger
  log.info(\"b\")
  kept = use Logger
  keep(kept)
  keep(use Logger)
}}
"
        )
    );
    assert_eq!(
        reported,
        ["E4410 `use Logger` cannot be written as an expression"; 2]
    );
}

/// `[lsp.code-action]`: a clause that cannot be written in the file is reported and not inserted,
/// and the manual fixes are not applied.
#[test]
fn what_has_no_automatic_fix_remains() {
    let wrap = "pub fn wrap(f: fn(Int) -> Int) { |x| f(x) }\n\nfn unused[A]() -> Int { 1 }\n";
    let (text, mut reported) = fixed_main(wrap);
    assert_eq!(text, wrap);
    reported.sort();
    assert_eq!(reported.len(), 2, "{reported:?}");
    assert!(reported[0].starts_with("W3002"), "{reported:?}");
    assert!(reported[1].starts_with("W3003"), "{reported:?}");
}

/// A type whose name means another one in the file cannot be written there: inserting it would make
/// an error of a program that has none.
#[test]
fn a_shadowed_type_is_not_inserted() {
    let text = "enum Option { Nothing }\n\npub fn first(xs: List[Int]) { List.get(xs, 0) }\n";
    let (after, reported) = fixed_main(text);
    assert_eq!(after, text);
    assert_eq!(
        reported,
        [
            "W2102 `Option` shadows the prelude's `Option`",
            "W3003 public function `first` omits `-> Option[Int]`",
        ]
    );
}

/// `[cmd.lint]`: the automatic fixes are applied to a project with errors, which is written though
/// errors remain. Once no error is left, the lints are fixed too.
#[test]
fn a_project_with_errors_is_fixed() {
    let (text, reported) =
        fixed_main("fn f() -> Int { \"one\" }\n\npub fn g() { fn(x) { x + 1 } }\n");
    assert_eq!(
        text,
        "fn f() -> Int { \"one\" }\n\npub fn g() { |x| x + 1 }\n"
    );
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(reported[0].starts_with("E3001"), "{reported:?}");

    let (text, reported) = fixed_main(
        "trait Name {\n  fn name(self) -> String\n}\n\ntype User(id: Int)\n\nimpl Name for User {\n  fn name(self) { \"user\" }\n}\n\npub fn one() { 1 }\n",
    );
    assert_eq!(
        text,
        "trait Name {\n  fn name(self) -> String\n}\n\ntype User(id: Int)\n\nimpl User: Name {\n  fn name(self) { \"user\" }\n}\n\npub fn one() -> Int { 1 }\n"
    );
    assert_eq!(reported, Vec::<String>::new());
}

/// `[cmd.lint]`: a file that cannot be written is E9003, and the others are written.
#[test]
fn a_file_that_cannot_be_written_is_reported() {
    let fs = project(&[
        ("/app/src/alpha.emel", "pub fn a() { 1 }\n"),
        ("/app/src/main.emel", "pub fn b() { 2 }\n"),
    ]);
    let mut written = Vec::new();
    let mut write = |path: &Path, _: &str| {
        if path.ends_with("alpha.emel") {
            return Err(io::Error::other("read-only"));
        }
        written.push(path.to_owned());
        Ok(())
    };
    let analysis = lint_fix(&fs, &input(&fs), Typecheck::default, &[], &mut write);
    assert_eq!(shown(&analysis), ["E9003 cannot write file: read-only"]);
    assert_eq!(written, [PathBuf::from("/app/src/main.emel")]);
}

/// A frontend whose only fix inserts `x` at the start of a file. `BREAKS` makes an error of the
/// text it leaves; otherwise the fix never takes away its diagnostic.
struct Defective<const BREAKS: bool>;

impl<const BREAKS: bool> Frontend for Defective<BREAKS> {
    type Program = ();

    fn parse(&mut self, _: ModuleId, _: FileId, _: &SourceFile, _: SyntaxFeatures) -> Parsed {
        Parsed::default()
    }

    fn check(&mut self, analysis: &Analysis, _: &[ModuleId]) -> emela_driver::Checked<()> {
        let (_, file) = analysis.sources.iter().next().unwrap();
        let diagnostic = if BREAKS && file.text().starts_with('x') {
            Diagnostic::error("broken")
        } else {
            Diagnostic::warning("fix me")
        };
        emela_driver::Checked {
            program: Some(()),
            diagnostics: vec![diagnostic],
        }
    }

    fn fix_all(_: &(), analysis: &Analysis, file: FileId) -> Option<CodeAction> {
        if BREAKS && analysis.has_errors() {
            return None;
        }
        assert_eq!(analysis.sources[file].path(), Path::new("/tmp/alpha.emel"));
        Some(CodeAction {
            title: String::new(),
            kind: CodeActionKind::FixAll,
            diagnostics: Vec::new(),
            edits: vec![(TextRange::empty(TextSize::from(0)), "x".to_owned())],
            automatic: false,
        })
    }
}

fn defective<const BREAKS: bool>() -> Analysis {
    let fs = MemoryFiles::new([("/tmp/alpha.emel", "")]);
    let input = Input::resolve(&fs, Path::new("/tmp/alpha.emel")).unwrap();
    let mut write = |path: &Path, _: &str| panic!("{} was written", path.display());
    lint_fix(&fs, &input, || Defective::<BREAKS>, &[], &mut write)
}

/// `[cmd.lint]`: when the fixes make an error in a program that had none, no file is written.
#[test]
fn fixes_that_make_an_error_are_not_written() {
    let analysis = defective::<true>();
    assert_eq!(
        shown(&analysis),
        [
            "- broken",
            "- internal error: the automatic quick fixes made an error in a program that had none"
        ]
    );
    assert_eq!(analysis.diagnostics[1].notes, ["no file was written"]);
}

/// Fixes that never take away their diagnostic end with an internal error, and no file is written.
#[test]
fn fixes_that_do_not_end_are_not_written() {
    assert_eq!(
        shown(&defective::<false>()),
        [
            "- fix me",
            "- internal error: the automatic quick fixes do not come to an end"
        ]
    );
}

/// For W3003 the diagnostic range locates the function. An earlier
/// private function that could also take an annotation must stay as written.
#[test]
fn a_signature_fix_uses_the_diagnosed_name() {
    let source = "fn helper() { 1 }\n\npub fn ready() { True }\n\npub fn count() { helper() }\n";
    let expected = "fn helper() { 1 }\n\npub fn ready() -> Bool { True }\n\npub fn count() -> Int { helper() }\n";
    let (fixed, remaining) = fixed_main(source);
    assert_eq!(fixed, expected);
    assert!(remaining.is_empty(), "{remaining:?}");
}

/// `[module.pub-signature]` (Experimental `dyn-handler`): a `pub dyn handler` that omits the E of
/// its setup is W3003, and `--fix` writes it after the effects.
#[test]
fn omitted_fails_of_dyn_handlers() {
    let text = "\
effect Reader {
  fn read() -> Int
}

error Boom

pub dyn handler Omits(n: Int) -> Reader {
  if n > 9 { fail Boom } else { provide { fn read() { n } } }
}

pub dyn handler Written(n: Int) -> Reader fails Boom {
  if n > 9 { fail Boom } else { provide { fn read() { n } } }
}

pub dyn handler Total() -> Reader {
  provide { fn read() { 1 } }
}

dyn handler Private(n: Int) -> Reader {
  if n > 9 { fail Boom } else { provide { fn read() { n } } }
}
";
    let fs = MemoryFiles::new([
        ("/app/Pome.toml", "[experimental]\ndyn-handler = true\n"),
        ("/app/src/main.emel", text),
    ]);
    assert_eq!(
        linted(&fs, &input(&fs)),
        ["W3003 public dyn handler `Omits` omits `fails Boom`"]
    );
    let (reported, written) = fixed(&fs, &input(&fs), &[]);
    assert_eq!(reported, Vec::<String>::new());
    let new = text.replace(
        "Omits(n: Int) -> Reader {",
        "Omits(n: Int) -> Reader fails Boom {",
    );
    assert_eq!(written, [(PathBuf::from("/app/src/main.emel"), new)]);
}
