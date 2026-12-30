//! Plugs hand-written JS in place of the output stage and runs the JS host through the `emela run`
//! path.

use std::path::{Path, PathBuf};

use emela_core::build::*;
use emela_core::{BinOp, Builtin, Expr, FnId, OpTy, TypeId};
use emela_driver::{
    Analysis, Backend, BuildOutput, Checked, CoreJs, DEFECT_EXIT_CODE, Diagnostic, FileId,
    Frontend, Input, LexOnly, Lower, MemoryFiles, Output, OutputFile, Parsed, RunOptions,
    RunOutput, SourceFile, build, js_host_program, run,
};
use emela_resolve::ModuleId;
use emela_syntax::SyntaxFeatures;

mod effects;
mod stdlib;

/// An output stage returning fixed JS.
struct HandWritten {
    files: Vec<OutputFile>,
}

impl HandWritten {
    fn main(js: &str) -> Self {
        HandWritten {
            files: vec![
                OutputFile::new("main.mjs", js),
                OutputFile::new("emela_runtime.mjs", emela_codegen_js::RUNTIME),
                OutputFile::new(
                    "runtime/defect.mjs",
                    "export class Defect extends Error {\n  constructor(message) { super(message); this.name = \"Defect\"; }\n}\n",
                ),
            ],
        }
    }
}

impl Backend<()> for HandWritten {
    fn emit(&mut self, _: &(), analysis: &Analysis) -> Result<BuildOutput, Vec<Diagnostic>> {
        assert!(analysis.entry.is_some());
        Ok(BuildOutput {
            files: self.files.clone(),
            entry: "main.mjs".into(),
        })
    }
}

/// A per-test output directory. Leftovers from earlier runs are removed.
fn out_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("emela-driver-run-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn run_js(
    name: &str,
    sources: &[(&str, &str)],
    js: &str,
    args: &[&str],
) -> (Analysis, Option<RunOutput>) {
    run_with(name, sources, js, args, js_host_program())
}

fn run_with(
    name: &str,
    sources: &[(&str, &str)],
    js: &str,
    args: &[&str],
    js_host: PathBuf,
) -> (Analysis, Option<RunOutput>) {
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let options = RunOptions {
        out_dir: out_dir(name),
        js_host,
        args: args.iter().map(Into::into).collect(),
        output: Output::Capture,
    };
    let mut reported = None;
    let result = run(
        &fs,
        &input,
        &mut LexOnly,
        &mut HandWritten::main(js),
        &options,
        |analysis, _| reported = Some(analysis.diagnostics.len()),
    );
    // Called once before node. A diagnostic about failing to start node is added after it.
    assert!(reported.unwrap() <= result.0.diagnostics.len());
    let _ = std::fs::remove_dir_all(&options.out_dir);
    result
}

const MAIN: &[(&str, &str)] = &[("app/Pome.toml", ""), ("app/src/main.emel", "let x = 1\n")];

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

#[test]
fn prints_stdout() {
    let (analysis, output) = run_js(
        "stdout",
        MAIN,
        "import { Defect } from \"./runtime/defect.mjs\";\nconsole.log(\"こんにちは\");\nconsole.error(\"to stderr\");\n",
        &[],
    );
    // The programs may still write `use E` as an expression (W4401, deprecated).
    assert!(
        analysis
            .diagnostics
            .iter()
            .all(|d| matches!(d.code, Some(emela_driver::code::DEPRECATED_USE))),
        "{:?}",
        analysis.diagnostics
    );
    let output = output.unwrap();
    assert_eq!(text(&output.stdout), "こんにちは\n");
    assert_eq!(text(&output.stderr), "to stderr\n");
    assert_eq!(output.code, 0);
}

#[test]
fn passes_args_and_exit_code() {
    let (_, output) = run_js(
        "exit",
        MAIN,
        "console.log(process.argv.slice(2).join(\",\"));\nprocess.exitCode = 3;\n",
        &["a", "b c"],
    );
    let output = output.unwrap();
    assert_eq!(text(&output.stdout), "a,b c\n");
    assert_eq!(output.code, 3);
}

/// A `main.mjs` that launches its `main` through the runtime, as the emitted one does
/// (`[target.js.module]`).
fn launching(main_body: &str) -> String {
    format!(
        "import {{ $launch }} from \"./emela_runtime.mjs\";\nimport {{ Defect }} from \"./runtime/defect.mjs\";\nfunction main() {{\n{main_body}}}\n$launch(import.meta.main, import.meta.url, main);\n"
    )
}

#[test]
fn defect_has_its_own_exit_code() {
    let (_, output) = run_js(
        "defect",
        MAIN,
        &launching("console.log(\"before\");\nthrow new Defect(\"整数を 0 で割った\");\n"),
        &[],
    );
    let output = output.unwrap();
    assert_eq!(text(&output.stdout), "before\n");
    assert_eq!(text(&output.stderr), "defect: 整数を 0 で割った\n");
    assert_eq!(output.code, DEFECT_EXIT_CODE);
}

#[test]
fn other_exceptions_are_left_to_node() {
    let (_, output) = run_js("throw", MAIN, "throw new TypeError(\"boom\");\n", &[]);
    let output = output.unwrap();
    assert_eq!(output.code, 1);
    assert!(text(&output.stderr).contains("TypeError: boom"));
}

#[test]
fn errors_stop_before_node() {
    let (analysis, output) = run_js(
        "errors",
        &[
            ("app/Pome.toml", ""),
            ("app/src/main.emel", "let x = $\n"),
            ("app/src/b.emel", "\""),
        ],
        "console.log(\"never\");\n",
        &[],
    );
    assert!(output.is_none());
    assert_eq!(analysis.error_count(), 2);
}

#[test]
fn missing_entry() {
    let (analysis, output) = run_js(
        "no-entry",
        &[("app/Pome.toml", ""), ("app/src/util.emel", "")],
        "console.log(\"never\");\n",
        &[],
    );
    assert!(output.is_none());
    let messages: Vec<_> = analysis
        .diagnostics
        .iter()
        .map(|d| d.message.as_str())
        .collect();
    assert_eq!(messages, ["the entry `src/main.emel` does not exist"]);
}

#[test]
fn missing_node_is_a_diagnostic() {
    let (analysis, output) = run_with("no-node", MAIN, "", &[], PathBuf::from("/nonexistent/node"));
    assert!(output.is_none());
    let messages: Vec<_> = analysis
        .diagnostics
        .iter()
        .map(|d| d.message.as_str())
        .collect();
    assert_eq!(messages, ["`/nonexistent/node` not found"]);
}

/// A frontend that returns hand-built Core IR in place of the type checking results. Like
/// `emela_core::lower`, it hands the IR on loopified.
struct HandBuiltIr(emela_core::Module);

impl Frontend for HandBuiltIr {
    type Program = emela_core::Module;

    fn parse(&mut self, _: ModuleId, _: FileId, _: &SourceFile, _: SyntaxFeatures) -> Parsed {
        Parsed::default()
    }

    fn check(&mut self, _: &Analysis, _: &[ModuleId]) -> Checked<emela_core::Module> {
        let mut module = self.0.clone();
        emela_core::tail::loopify(&mut module);
        Checked {
            program: Some(module),
            diagnostics: Vec::new(),
        }
    }
}

/// `fn fact(n, acc) = if n == 0 then acc else fact(n - 1, acc * n)` and a `main` whose body is
/// `body`, of type `ret`.
fn fact_module(ret: TypeId, body: impl FnOnce(FnId) -> Expr) -> emela_core::Module {
    let mut m = emela_core::Module::new();
    let fact = m.declare("fact", false);
    let n = m.local("n", TypeId::INT);
    let acc = m.local("acc", TypeId::INT);
    m.define(
        fact,
        vec![n, acc],
        TypeId::INT,
        if_(
            bin(BinOp::Eq, OpTy::Int, var(n), int(0)),
            var(acc),
            call(
                fact,
                vec![
                    bin(BinOp::Sub, OpTy::Int, var(n), int(1)),
                    bin(BinOp::Mul, OpTy::Int, var(acc), var(n)),
                ],
            ),
        ),
    );
    let main = m.declare("main", true);
    m.define(main, vec![], ret, body(fact));
    m
}

fn run_ir(name: &str, module: emela_core::Module) -> RunOutput {
    let fs = MemoryFiles::new(MAIN.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let options = RunOptions {
        out_dir: out_dir(name),
        js_host: js_host_program(),
        args: Vec::new(),
        output: Output::Capture,
    };
    let (analysis, output) = run(
        &fs,
        &input,
        &mut HandBuiltIr(module),
        &mut CoreJs,
        &options,
        |_, _| {},
    );
    let _ = std::fs::remove_dir_all(&options.out_dir);
    // The programs may still write `use E` as an expression (W4401, deprecated).
    assert!(
        analysis
            .diagnostics
            .iter()
            .all(|d| matches!(d.code, Some(emela_driver::code::DEPRECATED_USE))),
        "{:?}",
        analysis.diagnostics
    );
    output.unwrap()
}

#[test]
fn core_ir_runs_through_codegen_js() {
    // Run the tail recursion 100,000 times, then pass the result out through a panic message.
    let output = run_ir(
        "ir-panic",
        fact_module(TypeId::NEVER, |fact| {
            let big = call(fact, vec![int(100000), int(1)]);
            let small = call(fact, vec![int(5), int(1)]);
            builtin(
                Builtin::Panic,
                vec![Expr::Concat(vec![
                    lit_part("fact(5) = "),
                    value_part(small, TypeId::INT),
                    lit_part(", fact(100000) = "),
                    value_part(big, TypeId::INT),
                ])],
            )
        }),
    );
    assert_eq!(text(&output.stdout), "");
    assert_eq!(
        text(&output.stderr),
        "defect: fact(5) = 120, fact(100000) = 0\n"
    );
    assert_eq!(output.code, DEFECT_EXIT_CODE);

    // A runtime defect (division by zero) is handled the same way.
    let output = run_ir(
        "ir-div",
        fact_module(TypeId::INT, |_| bin(BinOp::Div, OpTy::Int, int(1), int(0))),
    );
    assert_eq!(text(&output.stderr), "defect: division by zero\n");
    assert_eq!(output.code, DEFECT_EXIT_CODE);

    // Without a defect, the exit code is 0.
    let output = run_ir(
        "ir-ok",
        fact_module(TypeId::INT, |fact| call(fact, vec![int(10), int(1)])),
    );
    assert_eq!(
        (output.code, text(&output.stdout), text(&output.stderr)),
        (0, "", "")
    );
}

/// Bundled host files (`Module::bundled_files`) are written under `emela_core/` in the output
/// directory and imported relative to the entry output. Relative imports between bundled files
/// work too.
#[test]
fn bundled_files_are_written_next_to_the_output() {
    let mut m = emela_core::Module::new();
    let now = m.declare("HostTest.now", false);
    m.define_external(
        now,
        vec![],
        TypeId::INT,
        emela_core::External {
            bindings: vec![emela_core::ExternalBinding {
                target: "js".into(),
                host: emela_core::HostRef::Import {
                    module: emela_core::HostModule::Bundled("host/now.mjs".into()),
                    name: "now".into(),
                },
            }],
            pure: false,
        },
    );
    let main = m.declare("main", true);
    m.define(
        main,
        vec![],
        TypeId::NEVER,
        builtin(
            Builtin::Panic,
            vec![Expr::Concat(vec![
                lit_part("now = "),
                value_part(call(now, vec![]), TypeId::INT),
            ])],
        ),
    );
    m.bundled_files = vec![
        emela_core::BundledFile {
            path: "host/now.mjs".into(),
            contents: "import { base } from \"../base.mjs\";\nexport const now = () => base + 1;\n"
                .into(),
        },
        emela_core::BundledFile {
            path: "base.mjs".into(),
            contents: "export const base = 41;\n".into(),
        },
    ];
    let output = run_ir("core-js-files", m);
    assert_eq!(text(&output.stderr), "defect: now = 42\n");
    assert_eq!(output.code, DEFECT_EXIT_CODE);
}

/// Runs source through `Lower` (name resolution, type checking, lowering) and `CoreJs` on the
/// `emela run` path.
fn run_source(name: &str, main: &str) -> RunOutput {
    run_source_with(name, main, &mut Lower::default())
}

fn run_source_with(name: &str, main: &str, frontend: &mut Lower) -> RunOutput {
    run_source_in(name, main, frontend, js_host_program())
}

/// Like `run_source_with`, with a given JS host.
fn run_source_in(name: &str, main: &str, frontend: &mut Lower, js_host: PathBuf) -> RunOutput {
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", main)];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let options = RunOptions {
        out_dir: out_dir(name),
        js_host,
        args: Vec::new(),
        output: Output::Capture,
    };
    let (analysis, output) = run(&fs, &input, frontend, &mut CoreJs, &options, |_, _| {});
    let _ = std::fs::remove_dir_all(&options.out_dir);
    // The programs may still write `use E` as an expression (W4401, deprecated).
    assert!(
        analysis
            .diagnostics
            .iter()
            .all(|d| matches!(d.code, Some(emela_driver::code::DEPRECATED_USE))),
        "{:?}",
        analysis.diagnostics
    );
    output.unwrap()
}

#[test]
fn a_value_that_shares_its_parts_is_compared_part_by_part() {
    // Each tree has 1,001 objects, and 2^1000 paths lead to its leaf.
    let output = run_source(
        "shared-parts",
        r#"
enum Tree {
  Leaf(Float)
  Node(Tree, Tree)
} derive Eq

fn doubled(depth: Int, x: Float) -> Tree {
  if depth == 0 {
    Leaf(x)
  } else {
    tree = doubled(depth - 1, x)
    Node(tree, tree)
  }
}

fn compare(text: String) -> () {
  x = Float.parse(text) escape { ParseError(_) -> 0.0 }
  tree = doubled(1000, x)
  dbg((tree == tree, tree != tree, tree == Leaf(x)))
  other = doubled(1000, x)
  dbg((tree == other, (tree, 0) == (other, 1), tree == doubled(1000, x + 1.0)))
  ()
}

fn main() {
  compare("1.5")
  compare("NaN")
}
"#,
    );
    assert_eq!(
        text(&output.stderr),
        "(True, False, False)\n(True, False, False)\n(False, True, False)\n(False, False, False)\n"
    );
    assert_eq!(output.code, 0);
}

#[test]
fn equality_opens_an_object_only_when_it_has_to() {
    // `tree(d, x)` has 2^d paths to its leaf, and `opened` counts how often one of its nodes is read.
    let (_, output) = run_js(
        "equality-walk",
        MAIN,
        r#"
import { $eq } from "./emela_runtime.mjs";
let opened = 0;
const pair = (left, right) => ({ get left() { opened++; return left; }, right });
const deep = (depth, t) => depth === 0 ? t : ((t) => pair(t, t))(deep(depth - 1, t));
const tree = (depth, x) => deep(depth, { x });
const list = (head, tail) => ({ h: head, t: tail });
const rows = (n, t) => { let all = null; for (; n > 0; n--) all = list(t, all); return all; };
const show = (what, equal, most) => {
  console.log(what, equal, opened <= most ? "few" : opened);
  opened = 0;
};
const one = tree(20, 1.5);
show("itself", $eq(one, one, true), 2000);
show("itself, no Float", $eq(one, one), 0);
show("a copy", $eq(one, tree(20, 1.5), true), 2000);
show("a copy, no Float", $eq(one, tree(20, 1.5)), 2000);
show("another leaf", $eq(one, tree(20, 2.5), true), 50);
show("another second", $eq([one, 0], [tree(20, 1.5), 1], true), 2000);
show("another head", $eq(list(0, one), list(1, one), true), 0);
show("another head and tail", $eq(list(0, one), list(1, tree(20, 1.5)), true), 0);
// One has 2^10 objects at the top and shares those below, the other the other way round.
const wide = (depth, t) => depth === 0 ? t() : pair(wide(depth - 1, t), wide(depth - 1, t));
const top = wide(10, () => tree(10, 1.5));
const bottom = deep(10, wide(10, () => ({ x: 1.5 })));
show("shared at other depths", $eq(top, bottom, true), 1_000_000);
// What is known of the shared leaf on one side says nothing of the two on the other, however many
// objects are opened before it.
const wrap = (n, t) => n === 0 ? t : { t: wrap(n - 1, t) };
const [a, b, c] = [{ x: 1.5 }, { x: 1.5 }, { x: 2.5 }];
let wrong = 0;
for (let n = 0; n < 200; n++) {
  if ($eq(wrap(n, pair(a, a)), wrap(n, pair(b, c)), true)) wrong++;
  if ($eq(wrap(n, pair(a, c)), wrap(n, pair(b, b)), true)) wrong++;
}
// `a` and `b` are known to be equal, and so are `c` and `d`: that says nothing of `a` and `d`.
const d = { x: 2.5 };
if ($eq([rows(999, a), rows(999, c), a], [rows(999, b), rows(999, d), d], true)) wrong++;
console.log("wrong", wrong);
// Each row has one object of its own and shares a chain of n. If one object in n + 1 were remembered, it
// would always be one that no other row has.
const chain = (n) => n === 0 ? null : pair(chain(n - 1), 1.5);
opened = 0;
let most = 0;
for (let n = 0; n < 200; n++) {
  const [one, other] = [0, 1].map(() => wrap(n, rows(999, chain(n))));
  for (const right of [one, other]) {
    if (!$eq(one, right, true)) wrong++;
    most = Math.max(most, opened);
    opened = 0;
  }
}
show("rows that share a chain", wrong === 0, 0);
console.log(most < 5_000 ? "few" : most);
"#,
        &[],
    );
    let output = output.unwrap();
    assert_eq!(text(&output.stderr), "");
    assert_eq!(
        text(&output.stdout),
        "\
itself true few
itself, no Float true few
a copy true few
a copy, no Float true few
another leaf false few
another second false few
another head false few
another head and tail false few
shared at other depths true few
wrong 0
rows that share a chain true few
few
"
    );
}

#[test]
fn const_self_reference_in_if_match_and_through_function_is_a_defect() {
    let cases = [
        (
            "const-self-if",
            "const A: Int = if True { A } else { 0 }\nfn main() {\n  dbg(A)\n  ()\n}\n",
        ),
        (
            "const-self-match",
            "const A: Int = True match {\n  True -> A\n  False -> 0\n}\nfn main() {\n  dbg(A)\n  ()\n}\n",
        ),
        (
            "const-self-indirect",
            "const A: Int = if True { value() } else { 0 }\nfn value() -> Int { A }\nfn main() {\n  dbg(A)\n  ()\n}\n",
        ),
    ];
    for (name, source) in cases {
        let output = run_source(name, source);
        assert_eq!(
            text(&output.stderr),
            "defect: const A refers to itself while being evaluated\n"
        );
        assert_eq!(output.code, DEFECT_EXIT_CODE);
    }
}

#[test]
fn run_without_main_stops_before_node() {
    // Without main in the entry, run stops with E2009 and does not start node (spec 8.3). Starting
    // it would add a "node not found" diagnostic, so a missing node is passed to check that.
    let sources = [
        ("app/Pome.toml", ""),
        ("app/src/main.emel", "fn helper() { 1 }\n"),
    ];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let options = RunOptions {
        out_dir: out_dir("no-main"),
        js_host: PathBuf::from("/nonexistent/node"),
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
    assert!(output.is_none());
    assert!(!options.out_dir.exists());
    let diagnostics: Vec<_> = analysis
        .diagnostics
        .iter()
        .map(|d| (d.code, d.message.as_str()))
        .collect();
    assert_eq!(
        diagnostics,
        [(
            Some("E2009"),
            "entry `src/main.emel` has no `main` function"
        )]
    );

    // build emits output even without main.
    let (analysis, entry) = build(
        &fs,
        &input,
        &mut Lower::default(),
        &mut CoreJs,
        &options.out_dir,
    );
    // The programs may still write `use E` as an expression (W4401, deprecated).
    assert!(
        analysis
            .diagnostics
            .iter()
            .all(|d| matches!(d.code, Some(emela_driver::code::DEPRECATED_USE))),
        "{:?}",
        analysis.diagnostics
    );
    assert!(entry.is_some_and(|entry| entry.exists()));
    let _ = std::fs::remove_dir_all(&options.out_dir);
}

#[test]
fn run_stops_at_syntax_error_like_check() {
    // A syntax error stops run before lowering, as it stops check: lowering assumes an error-free
    // program, so a recovered tree would add errors without a code (#682).
    let main = "fn main() {\n  d = 1 +\n    2\n  ()\n}\n";
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", main)];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let options = RunOptions {
        out_dir: out_dir("syntax-error"),
        js_host: PathBuf::from("/nonexistent/node"),
        args: Vec::new(),
        output: Output::Capture,
    };
    let (ran, output) = run(
        &fs,
        &input,
        &mut Lower::default(),
        &mut CoreJs,
        &options,
        |_, _| {},
    );
    assert!(output.is_none());
    assert!(!options.out_dir.exists());
    let (checked, _) = emela_driver::check(&fs, &input, &mut emela_driver::Typecheck::default());
    let codes = |analysis: &Analysis| -> Vec<_> {
        analysis
            .diagnostics
            .iter()
            .map(|d| (d.code, d.message.clone()))
            .collect()
    };
    assert_eq!(codes(&ran), codes(&checked));
    assert!(
        ran.diagnostics.iter().all(|d| d.code == Some("E1102")),
        "{:?}",
        ran.diagnostics
    );
}

/// `[target.js.module]`: `@export(js, "name")` is a named export of main.mjs and
/// `@export(js, "default", "name")` a property of the default export; `@entry` exports the fn
/// through the adapter (`[ext.entry]`). A pub fn without `@export` is not exported. A fn that does
/// not suspend returns its value and throws a defect; one that may suspend returns a Promise.
/// Arguments and return values cross as boundary values (`[target.js.value]`), callbacks too.
#[test]
fn js_exports_are_called_by_the_host() {
    let main = r##"import Std.Clock.{Clock, SystemClock}

@export(js, "add")
@export(js, "default", "add")
pub fn add(a: Int, b: Int) -> Int { a + b }

@export(js, "greet")
fn greet(name: String, suffix: fn(String) -> String fails {} uses {}) -> String {
  "hello, #{suffix(name)}"
}

@export(js, "half")
fn half(n: Int) -> Int { 10 / n }

@export(js, "late")
fn late(ms: Int) -> Int {
  with SystemClock { (use Clock).sleep(ms) }
  ms * 2
}

@export(js, "late_boom")
fn late_boom(n: Int) -> Int {
  with SystemClock { (use Clock).sleep(1) }
  10 / n
}

@export(js, "default", "run")
fn run(app: fn(Int) -> Int fails {} uses {}, x: Int) -> Int { app(x) + 1 }

@entry(run)
fn twice(x: Int) -> Int { x * 2 }

pub fn hidden() -> Int { 1 }

fn main() {
  dbg(twice(1))
  ()
}
"##;
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", main)];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let dir = out_dir("js-exports");
    let (analysis, entry) = build(&fs, &input, &mut Lower::default(), &mut CoreJs, &dir);
    // The programs may still write `use E` as an expression (W4401, deprecated).
    assert!(
        analysis
            .diagnostics
            .iter()
            .all(|d| matches!(d.code, Some(emela_driver::code::DEPRECATED_USE))),
        "{:?}",
        analysis.diagnostics
    );
    assert!(entry.is_some());
    let harness = r#"import host, * as m from "./main.mjs";
console.log(m.add(2, 3), host.add(4, 5), host.run(10), Object.keys(host).join(","));
console.log(m.greet("ann", (s) => s + "!"));
console.log(typeof m.hidden, typeof m.twice, typeof m.run);
try { m.half(0); } catch (e) { console.log(e.name, e.message); }
const p = m.late(5);
console.log(p instanceof Promise, await p);
await m.late_boom(0).catch((e) => console.log(e.name, e.message));
"#;
    std::fs::write(dir.join("harness.mjs"), harness).unwrap();
    let out = std::process::Command::new(js_host_program())
        .arg("harness.mjs")
        .current_dir(&dir)
        .output()
        .expect("cannot start the JS host");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        (text(&out.stdout), text(&out.stderr)),
        (
            "5 9 21 add,run\nhello, ann!\nundefined undefined undefined\n\
             Defect division by zero\ntrue 10\nDefect division by zero\n",
            ""
        )
    );
}

/// `Cause.raise` throws a copy, which keeps the stack of what was thrown first: of a defect of the
/// program, and of an exception of JS code that is not one.
#[test]
fn a_raised_cause_keeps_its_first_stack() {
    let main = r#"import Std.Cause
import Std.Exit.{Success, Failure}

fn again(f: fn() -> Int fails {} uses {}) -> Int {
  Exit.attempt(f) match {
    Success(n) -> n
    Failure(cause) -> Cause.raise(cause)
  }
}

@export(js, "ask")
fn ask(n: Int, f: fn(Int) -> Int fails {} uses {}) -> Int { again(|| f(n)) }

@export(js, "half")
fn half(n: Int) -> Int { again(|| 10 / n) }

fn main() { () }
"#;
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", main)];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let dir = out_dir("js-first-stack");
    let (analysis, entry) = build(&fs, &input, &mut Lower::default(), &mut CoreJs, &dir);
    assert!(entry.is_some(), "{:?}", analysis.diagnostics);
    let harness = r#"import * as m from "./main.mjs";
function origin() { return null.length; }
const caught = (f) => { try { f(); } catch (e) { return e; } };
const foreign = caught(() => m.ask(1, () => origin()));
console.log(foreign.name, foreign.stack.includes("origin"), foreign.stack.includes("copyCause"));
const defect = caught(() => m.half(0));
console.log(defect.name, defect.message, defect.stack.includes("copyCause"));
"#;
    std::fs::write(dir.join("harness.mjs"), harness).unwrap();
    let out = std::process::Command::new(js_host_program())
        .arg("harness.mjs")
        .current_dir(&dir)
        .output()
        .expect("cannot start the JS host");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        (text(&out.stdout), text(&out.stderr)),
        ("Defect true false\nDefect division by zero false\n", "")
    );
}

/// `dbg` of a value of the runtime shows nothing of what it is made of.
#[test]
fn dbg_hides_the_values_of_the_runtime() {
    let main = r#"import Std.Queue.{Queue}
import Std.Semaphore.{Semaphore}
import Std.Task.{Tasks}

fn main() {
  with tasks = Tasks(), queue = Queue[Int](1), permits = Semaphore(1) {
    task = tasks.start(|| 1)
    dbg(task)
    dbg(Some([task]))
    dbg(queue)
    dbg(permits)
    ()
  }
}
"#;
    let output = run_source("dbg-runtime-values", main);
    assert_eq!(
        (output.code, text(&output.stderr)),
        (0, "undefined\nSome([])\n<queue>\n<semaphore>\n")
    );
}

/// Every call of an exported fn is a launch with a state of its own: the tasks, the waits and the
/// exhaustion of one call do not touch another that is waiting for the host.
#[test]
fn js_exports_run_side_by_side() {
    let main = r##"import Std.Exit.{Exit, Failure, Success}
import Std.Cause
import Std.Queue.{Queue}
import Std.Task.{Tasks}

@external(js, "console.log")
pure fn print(s: String) -> ()

@external(js, "globalThis.answer")
suspend fn answer(name: String) -> Int

effect Host {
  suspend fn ask(name: String) -> Int
}

handler JsHost: Host {
  fn ask(name) { answer(name) }
}

@export(js, "twice")
fn twice(name: String) -> Int {
  with JsHost, tasks = Tasks() {
    answered = tasks.start(|| {
      n = (use Host).ask(name)
      print("#{name} answered")
      n
    })
    answered.join() * 2
  }
}

@export(js, "stuck")
fn stuck(name: String) -> String {
  with queue = Queue[Int](1) {
    Exit.attempt(|| {
      with inner = Queue[Int](1) { inner.take() escape { _ -> 0 } }
    }) match {
      Success(_) -> "took"
      Failure(c) -> {
        queue.try_offer(1) escape { _ -> False }
        "#{name}: #{Cause.to_string(c)}"
      }
    }
  }
}

fn main() { () }
"##;
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", main)];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let dir = out_dir("js-exports-side-by-side");
    let (analysis, entry) = build(&fs, &input, &mut Lower::default(), &mut CoreJs, &dir);
    assert!(entry.is_some(), "{:?}", analysis.diagnostics);
    // `stuck` is exhausted while `a` and `b` wait for the host, which answers `b` and `d` before `a`.
    let harness = r#"import * as m from "./main.mjs";
const answers = {};
globalThis.answer = (name) => new Promise((resolve) => { answers[name] = resolve; });
const a = m.twice("a");
const b = m.twice("b");
console.log(await m.stuck("c"));
answers.b(5);
console.log(await b);
const d = m.twice("d");
answers.d(5);
console.log(await d);
answers.a(40);
console.log(await a);
"#;
    std::fs::write(dir.join("harness.mjs"), harness).unwrap();
    let out = std::process::Command::new("node")
        .arg("harness.mjs")
        .current_dir(&dir)
        .output()
        .expect("cannot start node");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        (text(&out.stdout), text(&out.stderr)),
        (
            "c: defect: deadlock\nnote: the body waits in `take` of `inner`\nb answered\n10\nd answered\n10\na answered\n80\n",
            ""
        )
    );
}

/// `[target.js.value]`, `[ext.boundary]`: a Bytes crosses as a `Uint8Array`. One from JS (a return
/// value, a value a suspend fn resolves to, an argument of a callback or of an exported fn) is
/// copied, only the bytes its view shows; a subclass (`Buffer`) is accepted, and any other value,
/// including a `Uint8Array` of another realm, is a defect.
#[test]
fn js_bytes_cross_as_uint8_array() {
    let main = r##"import Std.Bytes.{Bytes}

@external(js, "globalThis.hostBytes")
pure fn host_bytes() -> Bytes

@external(js, "globalThis.laterBytes")
suspend fn later_bytes() -> Bytes

@external(js, "globalThis.mutate")
pure fn mutate() -> ()

@external(js, "globalThis.apply")
pure fn apply(f: fn(Bytes) -> Int) -> Int

effect Source {
  suspend fn next() -> Bytes
}

handler HostSource: Source {
  fn next() { later_bytes() }
}

@export(js, "size")
fn size(b: Bytes) -> Int { Bytes.size(b) }

@export(js, "echo")
fn echo(b: Bytes) -> Bytes { Bytes.append(b, Bytes.hex("ff")) }

@export(js, "fromHost")
fn from_host() -> String { Bytes.to_hex(host_bytes()) }

@export(js, "copied")
fn copied() -> String {
  b = host_bytes()
  mutate()
  Bytes.to_hex(b)
}

@export(js, "later")
fn later() -> String { with HostSource { Bytes.to_hex((use Source).next()) } }

@export(js, "applied")
fn applied() -> Int { apply(Bytes.size) }

fn main() {
  dbg(size(Bytes.empty()))
  ()
}
"##;
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", main)];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let dir = out_dir("js-bytes");
    let (analysis, entry) = build(&fs, &input, &mut Lower::default(), &mut CoreJs, &dir);
    // The programs may still write `use E` as an expression (W4401, deprecated).
    assert!(
        analysis
            .diagnostics
            .iter()
            .all(|d| matches!(d.code, Some(emela_driver::code::DEPRECATED_USE))),
        "{:?}",
        analysis.diagnostics
    );
    assert!(entry.is_some());
    let harness = r#"import vm from "node:vm";
import * as m from "./main.mjs";
const show = (f) => { try { console.log(f()); } catch (e) { console.log(e.name, e.message); } };
const buf = new Uint8Array([0, 1, 2, 3, 4, 5]);
globalThis.hostBytes = () => buf.subarray(2, 4);
globalThis.mutate = () => { buf[2] = 99; };
show(() => m.fromHost());
show(() => m.copied());
globalThis.hostBytes = () => Buffer.from([0xab]);
show(() => m.fromHost());
const out = m.echo(new Uint8Array([1, 2]));
console.log(out instanceof Uint8Array, Array.from(out).join(","));
show(() => m.size(Buffer.from("abc")));
show(() => m.size(new ArrayBuffer(2)));
show(() => m.size([1, 2]));
show(() => m.size(new Int8Array(2)));
show(() => m.size(vm.runInNewContext("new Uint8Array(2)")));
globalThis.hostBytes = () => "0203";
show(() => m.fromHost());
globalThis.apply = (f) => f(new Uint8Array(3));
show(() => m.applied());
globalThis.apply = (f) => f(new DataView(new ArrayBuffer(3)));
show(() => m.applied());
globalThis.laterBytes = async () => new Uint8Array([7]);
console.log(await m.later());
globalThis.laterBytes = async () => 7;
await m.later().catch((e) => console.log(e.name, e.message));
"#;
    std::fs::write(dir.join("harness.mjs"), harness).unwrap();
    let out = std::process::Command::new(js_host_program())
        .arg("harness.mjs")
        .current_dir(&dir)
        .output()
        .expect("cannot start the JS host");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        (text(&out.stdout), text(&out.stderr)),
        (
            "0203\n0203\nab\ntrue 1,2,255\n3\n\
             Defect argument `b` of `size` is not a `Uint8Array`\n\
             Defect argument `b` of `size` is not a `Uint8Array`\n\
             Defect argument `b` of `size` is not a `Uint8Array`\n\
             Defect argument `b` of `size` is not a `Uint8Array`\n\
             Defect external function `host_bytes` returned a value that is not a `Uint8Array`\n\
             3\n\
             Defect argument `1` of `apply` is not a `Uint8Array`\n\
             07\n\
             Defect external function `later_bytes` returned a value that is not a `Uint8Array`\n",
            ""
        )
    );
}

/// `[target.js.value]`: a UInt8 or a UInt crosses as a number and a UInt64 as a bigint. One from JS
/// (a return value, an element of an Array, an argument of an exported fn or of a callback) that
/// is not an integer in the range of the type (NaN and the infinities included), or not of the
/// right JS type, is a defect that names the expected type. `-0` is read as 0.
#[test]
fn js_unsigned_values_are_checked_from_the_host() {
    let main = r##"import Std.Array.{Array}

@external(js, "globalThis.hostByte")
pure fn host_byte() -> UInt8

@external(js, "globalThis.hostLevels")
pure fn host_levels() -> Array[UInt8]

@external(js, "globalThis.hostWord")
pure fn host_word() -> UInt

@external(js, "globalThis.hostLong")
pure fn host_long() -> UInt64

@external(js, "globalThis.apply")
pure fn apply(f: fn(UInt) -> UInt) -> UInt

@export(js, "byte")
fn byte() -> UInt8 { host_byte() }

@export(js, "word")
fn word() -> UInt { host_word() }

@export(js, "long")
fn long() -> UInt64 { host_long() }

@export(js, "next")
fn next(n: UInt64) -> UInt64 { n + 1 }

@export(js, "applied")
fn applied() -> UInt { apply(|n| n + 1) }

@export(js, "levels")
fn levels() -> Int { Array.size(host_levels()) }

fn main() {
  ()
}
"##;
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", main)];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let dir = out_dir("js-unsigned");
    let (analysis, entry) = build(&fs, &input, &mut Lower::default(), &mut CoreJs, &dir);
    assert!(
        analysis.diagnostics.is_empty(),
        "{:?}",
        analysis.diagnostics
    );
    assert!(entry.is_some());
    let harness = r#"import * as m from "./main.mjs";
const show = (f) => { try { console.log(f()); } catch (e) { console.log(e.name, e.message); } };
globalThis.hostByte = () => 255;
show(() => m.byte());
globalThis.hostByte = () => 256;
show(() => m.byte());
globalThis.hostByte = () => -1;
show(() => m.byte());
globalThis.hostWord = () => 4294967295;
show(() => m.word());
globalThis.hostWord = () => 1.5;
show(() => m.word());
globalThis.hostWord = () => 4294967296;
show(() => m.word());
globalThis.hostWord = () => 1n;
show(() => m.word());
globalThis.hostLong = () => 18446744073709551615n;
show(() => m.long());
globalThis.hostLong = () => 18446744073709551616n;
show(() => m.long());
globalThis.hostLong = () => 1;
show(() => m.long());
show(() => m.next(18446744073709551614n));
show(() => m.next(-1n));
globalThis.apply = (f) => f(4294967294);
show(() => m.applied());
globalThis.apply = (f) => f(-1);
show(() => m.applied());
globalThis.hostByte = () => -0;
show(() => Object.is(m.byte(), 0));
globalThis.hostByte = () => NaN;
show(() => m.byte());
globalThis.hostWord = () => Infinity;
show(() => m.word());
globalThis.hostLevels = () => [0, 255];
show(() => m.levels());
globalThis.hostLevels = () => [0, 256];
show(() => m.levels());
"#;
    std::fs::write(dir.join("harness.mjs"), harness).unwrap();
    let out = std::process::Command::new(js_host_program())
        .arg("harness.mjs")
        .current_dir(&dir)
        .output()
        .expect("cannot start the JS host");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        (text(&out.stdout), text(&out.stderr)),
        (
            "255\n\
             Defect external function `host_byte` returned a value outside the range of `UInt8`\n\
             Defect external function `host_byte` returned a value outside the range of `UInt8`\n\
             4294967295\n\
             Defect external function `host_word` returned a value outside the range of `UInt`\n\
             Defect external function `host_word` returned a value outside the range of `UInt`\n\
             Defect external function `host_word` returned a value outside the range of `UInt`\n\
             18446744073709551615n\n\
             Defect external function `host_long` returned a value outside the range of `UInt64`\n\
             Defect external function `host_long` returned a value outside the range of `UInt64`\n\
             18446744073709551615n\n\
             Defect argument `n` of `next` is outside the range of `UInt64`\n\
             4294967295\n\
             Defect argument `1` of `apply` is outside the range of `UInt`\n\
             true\n\
             Defect external function `host_byte` returned a value outside the range of `UInt8`\n\
             Defect external function `host_word` returned a value outside the range of `UInt`\n\
             2\n\
             Defect external function `host_levels` returned a value outside the range of `UInt8`\n",
            ""
        )
    );
}

/// The entry's `main` is exported for the launcher even when it also has a host export, so
/// `emela run` still calls it.
#[test]
fn main_with_a_host_export_runs() {
    let output = run_source(
        "main-host-export",
        "@export(js, \"run\")\nfn main() -> () {\n  dbg(41)\n  ()\n}\n",
    );
    assert_eq!(text(&output.stdout), "");
    assert_eq!(text(&output.stderr), "41\n");
    assert_eq!(output.code, 0);
}

/// `[target.js.value]`, `[ext.boundary]`: an Array crosses as a JS `Array` whose elements are
/// represented by the same table. One from JS (a return value, a value a suspend fn resolves to, an
/// argument of a callback or of an exported fn) must satisfy `Array.isArray`; it is copied, each
/// element converted as a single value would be (a String normalized, a nested Array and a Bytes
/// checked and copied), and a hole read as `undefined`. An Array passed to JS is a JS `Array`.
#[test]
fn js_arrays_cross_as_js_arrays() {
    let main = r##"import Std.Array.{Array}
import Std.Bytes.{Bytes}

@external(js, "globalThis.hostRows")
pure fn host_rows() -> Array[String]

@external(js, "globalThis.hostGrid")
pure fn host_grid() -> Array[Array[Int]]

@external(js, "globalThis.hostChunks")
pure fn host_chunks() -> Array[Bytes]

@external(js, "globalThis.hostUnits")
pure fn host_units() -> Array[()]

@external(js, "globalThis.laterRows")
suspend fn later_rows() -> Array[String]

@external(js, "globalThis.mutate")
pure fn mutate() -> ()

@external(js, "globalThis.sum")
pure fn sum(xs: Array[Int]) -> Int

@external(js, "globalThis.apply")
pure fn apply(f: fn(Array[Int]) -> Int) -> Int

effect Source {
  suspend fn next() -> Array[String]
}

handler HostSource: Source {
  fn next() { later_rows() }
}

@export(js, "size")
fn size(a: Array[Int]) -> Int { Array.size(a) }

@export(js, "echo")
fn echo(a: Array[Array[String]]) -> Array[Array[String]] {
  Array.append(a, Array.from_list([Array.from_list(["end"])]))
}

@export(js, "rows")
fn rows() -> String { "#{host_rows()}" }

@export(js, "copied")
fn copied() -> String {
  a = host_rows()
  mutate()
  "#{a}"
}

@export(js, "grid")
fn grid() -> String { "#{host_grid()}" }

@export(js, "chunks")
fn chunks() -> Int { Array.size(host_chunks()) }

@export(js, "units")
fn units() -> Int { Array.size(host_units()) }

@export(js, "summed")
fn summed() -> Int { sum(Array.from_list([1, 2, 3])) }

@export(js, "later")
fn later() -> String { with HostSource { "#{(use Source).next()}" } }

@export(js, "applied")
fn applied() -> Int { apply(Array.size) }

fn main() {
  dbg(size(Array.empty()))
  ()
}
"##;
    let sources = [("app/Pome.toml", ""), ("app/src/main.emel", main)];
    let fs = MemoryFiles::new(sources.iter().copied());
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let dir = out_dir("js-array");
    let (analysis, entry) = build(&fs, &input, &mut Lower::default(), &mut CoreJs, &dir);
    // The programs may still write `use E` as an expression (W4401, deprecated).
    assert!(
        analysis
            .diagnostics
            .iter()
            .all(|d| matches!(d.code, Some(emela_driver::code::DEPRECATED_USE))),
        "{:?}",
        analysis.diagnostics
    );
    assert!(entry.is_some());
    let harness = r#"import * as m from "./main.mjs";
const show = (f) => { try { console.log(f()); } catch (e) { console.log(e.name, e.message); } };
const rows = ["a", "b\uD800"];
globalThis.hostRows = () => rows;
globalThis.mutate = () => { rows[0] = "changed"; rows.push("more"); };
show(() => m.rows());
show(() => m.copied());
globalThis.hostRows = () => new Int32Array(2);
show(() => m.rows());
globalThis.hostRows = () => ({ length: 1, 0: "a" });
show(() => m.rows());
globalThis.hostRows = () => "ab";
show(() => m.rows());
globalThis.hostGrid = () => [[1, 2], [], [3]];
show(() => m.grid());
globalThis.hostGrid = () => [[1], 2];
show(() => m.grid());
globalThis.hostGrid = () => [[1], , [2]];
show(() => m.grid());
globalThis.hostChunks = () => [new Uint8Array(1), Buffer.from("ab")];
show(() => m.chunks());
globalThis.hostChunks = () => [new Uint8Array(1), [1]];
show(() => m.chunks());
globalThis.hostUnits = () => new Array(3);
show(() => m.units());
show(() => m.size([1, 2, 3]));
show(() => m.size([]));
show(() => m.size(new Int32Array(2)));
show(() => m.size("abc"));
const out = m.echo([["x"], ["y", "z"]]);
console.log(Array.isArray(out), Array.isArray(out[0]), JSON.stringify(out));
show(() => m.echo([["x"], "y"]));
globalThis.sum = (xs) => { console.log(Array.isArray(xs)); return xs.reduce((a, b) => a + b, 0); };
show(() => m.summed());
globalThis.apply = (f) => f([4, 5]);
show(() => m.applied());
globalThis.apply = (f) => f(new Set([1]));
show(() => m.applied());
globalThis.laterRows = async () => ["later"];
console.log(await m.later());
globalThis.laterRows = async () => "later";
await m.later().catch((e) => console.log(e.name, e.message));
"#;
    std::fs::write(dir.join("harness.mjs"), harness).unwrap();
    let out = std::process::Command::new(js_host_program())
        .arg("harness.mjs")
        .current_dir(&dir)
        .output()
        .expect("cannot start the JS host");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        (text(&out.stdout), text(&out.stderr)),
        (
            "Array.from_list([\"a\", \"b\u{FFFD}\"])\n\
             Array.from_list([\"a\", \"b\u{FFFD}\"])\n\
             Defect external function `host_rows` returned a value that is not an array\n\
             Defect external function `host_rows` returned a value that is not an array\n\
             Defect external function `host_rows` returned a value that is not an array\n\
             Array.from_list([Array.from_list([1, 2]), Array.from_list([]), Array.from_list([3])])\n\
             Defect external function `host_grid` returned a value that is not an array\n\
             Defect external function `host_grid` returned a value that is not an array\n\
             2\n\
             Defect external function `host_chunks` returned a value that is not a `Uint8Array`\n\
             3\n\
             3\n\
             0\n\
             Defect argument `a` of `size` is not an array\n\
             Defect argument `a` of `size` is not an array\n\
             true true [[\"x\"],[\"y\",\"z\"],[\"end\"]]\n\
             Defect argument `a` of `echo` is not an array\n\
             true\n\
             6\n\
             2\n\
             Defect argument `1` of `apply` is not an array\n\
             Array.from_list([\"later\"])\n\
             Defect external function `later_rows` returned a value that is not an array\n",
            ""
        )
    );
}

#[test]
fn source_runs_through_lowering() {
    let output = run_source("lower-dbg", "fn main() {\n  dbg(1 + 2)\n  ()\n}\n");
    assert_eq!(
        (output.code, text(&output.stdout), text(&output.stderr)),
        (0, "", "3\n")
    );
}

#[test]
fn postfix_match_runs_after_pipes_and_before_escape() {
    // Spec 6.5: `x match { ... }` binds weaker than `|>` and chains left to right with escape.
    let output = run_source(
        "postfix-match",
        r#"error Boom(n: Int)

fn load(n: Int) -> Option[Int] fails Boom {
  if n < 0 { fail Boom(n:) } else { Some(n) }
}

fn describe(n: Int) -> String {
  load(n) match {
    Some(0) -> "zero"
    Some(_) -> "some"
    None -> "none"
  } escape {
    Boom(_) -> "boom"
  }
}

fn main() {
  first = [3, 1, 2] |> List.reverse |> List.head match {
    Some(x) -> x
    None -> 0
  }
  dbg(first)
  dbg(describe(0))
  dbg(describe(-1))
  dbg(Some(Some(5)) match {
    Some(inner) -> inner match {
      Some(x) -> x * 2
      None -> 0
    }
    None -> -1
  })
  ()
}
"#,
    );
    assert_eq!(
        (output.code, text(&output.stdout), text(&output.stderr)),
        (0, "", "2\n\"zero\"\n\"boom\"\n10\n")
    );
}

#[test]
fn lowered_calls_reorder_named_args_and_reach_core() {
    // Named arguments are reordered by position, and core's `List.range` is followed and lowered.
    let output = run_source(
        "lower-calls",
        "\
fn main() {
  dbg(List.range(0, 3))
  dbg(scale(by: 3, n: String.length(\"emela\")))
  ()
}

fn scale(n: Int, by: Int) -> Int {
  n * by
}
",
    );
    assert_eq!(
        (output.code, text(&output.stdout), text(&output.stderr)),
        (0, "", "[0, 1, 2]\n15\n")
    );
}

#[test]
fn lowered_int_arithmetic_wraps() {
    // Int overflow wraps at 32 bits (spec 16.1).
    let output = run_source(
        "lower-wrap",
        "fn main() {\n  dbg(2147483647 + 1)\n  ()\n}\n",
    );
    assert_eq!(
        (output.code, text(&output.stdout), text(&output.stderr)),
        (0, "", "-2147483648\n")
    );
}

/// The formatter makes the line breaks LF (`[fmt.io]`), also in a multiline string, whose value stays
/// the same (`[fmt.literal]`): there a CR LF is one line break (`[lex.source]`), and any other CR is
/// part of the value.
#[test]
fn formatting_crlf_keeps_the_value_of_a_multiline_string() {
    let written = "fn main() {\r\n  dbg(\"\"\"\r\n    x\r\r\n    y\r#{1}\r\n    z\r\n    \"\"\")\r\n  ()\r\n}\r\n";
    let formatted = emela_driver::format_source(Path::new("main.emel"), written)
        .unwrap()
        .unwrap();
    assert!(formatted.contains("    z\n"), "{formatted:?}");
    for (name, source) in [("crlf", written), ("crlf-formatted", &formatted)] {
        let output = run_source(name, source);
        assert_eq!(
            (output.code, text(&output.stdout), text(&output.stderr)),
            (0, "", "\"x\\r\\ny\\r1\\nz\"\n"),
            "{name}"
        );
    }
}
