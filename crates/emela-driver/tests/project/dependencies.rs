//! Dependencies (spec 4.7): modules of the Pomes a project depends on, under root names.

use std::path::Path;

use emela_driver::{
    Dependencies, DependencyPome, DependencyRef, Features, Frontend, Input, MemoryFiles, Target,
    Typecheck, check, check_dependency_targets,
};

// The project depends on quince (github.com/acme/quince); quince depends on http-kit, which it
// calls `Web`. Both the project and quince have a module `Util`.
const APP: &str = "import Quince\nimport Quince.Router\nimport Util\n\nfn main() {\n  Quince.answer() + Router.route() + Util.one()\n  ()\n}\n";

fn files(app: &str, router: &str) -> MemoryFiles {
    MemoryFiles::new([
        ("app/Pome.toml", ""),
        ("app/src/main.emel", app),
        ("app/src/util.emel", "pub fn one() -> Int { 1 }\n"),
        ("deps/quince/Pome.toml", ""),
        (
            "deps/quince/src/lib.emel",
            "import Router\n\npub fn answer() -> Int { Router.route() }\n",
        ),
        ("deps/quince/src/main.emel", "this is not used\n"),
        ("deps/quince/src/router.emel", router),
        ("deps/quince/src/util.emel", "pub fn two() -> Int { 2 }\n"),
        ("deps/http-kit/Pome.toml", ""),
        ("deps/http-kit/src/lib.emel", "pub fn get() -> Int { 3 }\n"),
        (
            "deps/http-kit/src/client.emel",
            "pub fn send() -> Int { 4 }\n",
        ),
    ])
}

const ROUTER: &str = "import Util\nimport Web\nimport Web.Client\n\npub fn route() -> Int { Util.two() + Web.get() + Client.send() }\n";

/// The compiler's own version: a dependency written for it gets no W2301, whatever the
/// workspace version is.
const COMPILER: &str = env!("CARGO_PKG_VERSION");

fn pome(
    name: &str,
    dir: &str,
    module: Option<&str>,
    emela: &str,
    dependencies: Vec<DependencyRef>,
) -> DependencyPome {
    DependencyPome {
        name: name.into(),
        dir: dir.into(),
        last_element: name.rsplit('/').next().unwrap().into(),
        module: module.map(Into::into),
        emela: Some(emela.into()),
        targets: None,
        version: "v1.0.0".into(),
        dependencies,
        experimental: Features::default(),
    }
}

fn dependencies(project_module: Option<&str>, quince_emela: &str) -> Dependencies {
    Dependencies {
        pomes: vec![
            pome(
                "github.com/acme/quince",
                "/deps/quince",
                None,
                quince_emela,
                vec![DependencyRef {
                    pome: 1,
                    module: Some("Web".into()),
                }],
            ),
            pome(
                "github.com/acme/http-kit",
                "/deps/http-kit",
                None,
                COMPILER,
                vec![],
            ),
        ],
        project: vec![DependencyRef {
            pome: 0,
            module: project_module.map(Into::into),
        }],
        dev: Vec::new(),
        manifest: "/app/Pome.toml".into(),
        allow_external: Vec::new(),
    }
}

fn diagnostics(fs: &MemoryFiles, deps: Dependencies) -> Vec<String> {
    let mut input = Input::resolve(fs, Path::new("app")).unwrap();
    input.dependencies = deps;
    let (analysis, _) = check(fs, &input, &mut Typecheck::default());
    analysis
        .diagnostics
        .iter()
        .map(|d| format!("{} {}", d.code.unwrap_or("-"), d.message))
        .collect()
}

#[test]
fn imports_dependencies_by_their_root_names() {
    assert_eq!(
        diagnostics(&files(APP, ROUTER), dependencies(None, COMPILER)),
        Vec::<String>::new()
    );
}

#[test]
fn hides_dependencies_of_dependencies() {
    let app = "import Web\nimport HttpKit\n\nfn main() { () }\n";
    let found = diagnostics(&files(app, ROUTER), dependencies(None, COMPILER));
    assert_eq!(
        found,
        [
            "E2004 undefined module `Web`",
            "E2004 undefined module `HttpKit`"
        ]
    );
}

#[test]
fn renames_a_dependency_on_the_depending_side() {
    let app = "import Quin\nimport Quin.Router\n\nfn main() {\n  Quin.answer() + Router.route()\n  ()\n}\n";
    assert_eq!(
        diagnostics(&files(app, ROUTER), dependencies(Some("Quin"), COMPILER)),
        Vec::<String>::new()
    );
}

#[test]
fn checks_root_names() {
    let check = |module: &str| {
        diagnostics(
            &files("fn main() { () }\n", ROUTER),
            dependencies(Some(module), COMPILER),
        )
    };
    assert!(
        check("Util")[0].starts_with("E2003 the root name `Util`"),
        "{:?}",
        check("Util")
    );
    assert!(check("Std")[0].starts_with("E2002"), "{:?}", check("Std"));
    assert!(check("List")[0].starts_with("E2002"), "{:?}", check("List"));
    assert!(
        check("lower")[0].starts_with("E2305"),
        "{:?}",
        check("lower")
    );
}

#[test]
fn allows_external_only_when_the_project_says_so() {
    let router = "@external(js, \"./x.mjs\", \"f\")\nfn f() -> Int uses {}\n\npub fn route() -> Int { f() }\n";
    let app = "import Quince\n\nfn main() {\n  Quince.answer()\n  ()\n}\n";
    let found = diagnostics(&files(app, router), dependencies(None, COMPILER));
    assert!(
        found.iter().any(|d| d
            .starts_with("E2303 `github.com/acme/quince` uses `@external`, but it is not allowed")),
        "{found:?}"
    );

    let mut allowed = dependencies(None, COMPILER);
    allowed.allow_external = vec!["github.com/acme/quince".into()];
    assert_eq!(
        diagnostics(&files(app, router), allowed.clone()),
        Vec::<String>::new()
    );

    // A `pub` external fn MAY be in a dependency (`[ext.decl]`). One declared
    // with `uses {}` is called from the depending side as any pub fn.
    let public = "@external(js, \"./x.mjs\", \"f\")\npub fn f() -> Int uses {}\n\npub fn route() -> Int { f() }\n";
    let app_calls = "import Quince.Router\n\nfn main() {\n  Router.f()\n  ()\n}\n";
    assert_eq!(
        diagnostics(&files(app_calls, public), allowed.clone()),
        Vec::<String>::new()
    );

    // An allowed Pome that is not depended on.
    allowed.allow_external.push("github.com/acme/old".into());
    let found = diagnostics(&files(app, router), allowed);
    assert_eq!(
        found,
        ["W2302 `github.com/acme/old` is allowed in [external] but not depended on"]
    );
}

/// `[effect.external]`: a pub `@external` fn of a dependency that adds External keeps the External
/// of its module, so the handlers of the depending side cannot call it (E4301), and can only refer
/// to it and pass it to a handler of that module. An effect and a handler of that module reach the
/// host for them.
#[test]
fn external_functions_of_a_dependency_keep_their_external() {
    let router = "@external(js, \"./x.mjs\", \"f\")\npub fn f() -> Int\n\npub fn route() -> Int { 1 }\n\npub effect Raw {\n  fn read() -> Int\n}\n\npub handler RawHost: Raw {\n  fn read() { f() }\n}\n\npub effect Run {\n  fn run(g: fn() -> Int uses { External }) -> Int\n}\n\npub handler Runner: Run {\n  fn run(g) { g() }\n}\n";
    let mut allowed = dependencies(None, COMPILER);
    allowed.allow_external = vec!["github.com/acme/quince".into()];

    let direct = "import Quince.Router\n\neffect Mine {\n  fn get() -> Int\n}\n\nhandler MyHost: Mine {\n  fn get() { Router.f() }\n}\n\nfn main() {\n  with MyHost {\n    m <- Mine\n    m.get()\n  }\n  ()\n}\n";
    let found = diagnostics(&files(direct, router), allowed.clone());
    assert!(
        found
            .iter()
            .any(|d| d
                .starts_with("E4301 effect `Quince.Router.External` is not provided in `main`")),
        "{found:?}"
    );

    let through = "import Quince.Router\nimport Quince.Router.{Raw, RawHost, Run, Runner}\n\nfn main() {\n  with RawHost, Runner {\n    raw <- Raw\n    run <- Run\n    raw.read() + run.run(Router.f)\n  }\n  ()\n}\n";
    assert_eq!(
        diagnostics(&files(through, router), allowed),
        Vec::<String>::new()
    );
}

/// `[module.pome]`: `@export` counts as `@external` for `[external] allow`, so `@entry` can name
/// an entry adapter of a dependency only when it is allowed. The adapter is `pub`.
#[test]
fn allows_entry_adapters_only_when_the_project_says_so() {
    let router = "@export(js, \"default\", \"fetch\")\npub fn serve(app: fn(Int) -> Int fails {} uses {}, x: Int) -> Int { app(x) }\n\npub fn route() -> Int { 1 }\n";
    let app = "import Quince.Router\n\n@entry(Router.serve)\nfn app(x: Int) -> Int { x }\n\nfn main() { () }\n";
    let found = diagnostics(&files(app, router), dependencies(None, COMPILER));
    assert!(
        found.iter().any(|d| d
            .starts_with("E2303 `github.com/acme/quince` uses `@export`, but it is not allowed")),
        "{found:?}"
    );
    let mut allowed = dependencies(None, COMPILER);
    allowed.allow_external = vec!["github.com/acme/quince".into()];
    assert_eq!(
        diagnostics(&files(app, router), allowed),
        Vec::<String>::new()
    );
}

#[test]
fn checks_the_targets_of_dependencies() {
    let mut deps = dependencies(None, COMPILER);
    deps.pomes[1].targets = Some(vec!["js".into()]);
    assert!(check_dependency_targets(&deps, Target::Js).is_empty());
    let found = check_dependency_targets(&deps, Target::Wasm);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].code, Some("E2307"));
    assert_eq!(
        found[0].message,
        "`github.com/acme/http-kit` supports only js, not wasm"
    );
    assert_eq!(found[0].notes[0], "required by `github.com/acme/quince`");
}

#[test]
fn compares_the_compiler_version() {
    let found = diagnostics(&files(APP, ROUTER), dependencies(None, "99.0.0"));
    assert!(
        found[0].starts_with("E2304 `github.com/acme/quince` needs emela 99.0.0"),
        "{found:?}"
    );
    let found = diagnostics(&files(APP, ROUTER), dependencies(None, "0.1.0"));
    assert!(found[0].starts_with("W2301"), "{found:?}");
}

// The project has a test root with a helper module; brix is a `[dev-dependencies]` Pome.
fn with_test_root(main: &str, extra: &[(&str, &str)]) -> (MemoryFiles, Dependencies) {
    let mut files = vec![
        ("app/Pome.toml", ""),
        ("app/src/main.emel", main),
        (
            "app/src/sort.emel",
            "pub fn sort(xs: List[Int]) -> List[Int] { xs }\n",
        ),
        (
            "app/test/support.emel",
            "import Brix\n\npub fn sample() -> List[Int] { Brix.sample() }\n",
        ),
        (
            "app/test/sort_test.emel",
            "import Sort\nimport Support\n\n@test\nfn keeps_the_length() {\n  assert List.length(Sort.sort(Support.sample())) == 3\n}\n",
        ),
        ("deps/brix/Pome.toml", ""),
        (
            "deps/brix/src/lib.emel",
            "pub fn sample() -> List[Int] { [3, 1, 2] }\n",
        ),
    ];
    files.extend_from_slice(extra);
    let fs = MemoryFiles::new(files);
    let deps = Dependencies {
        pomes: vec![pome(
            "github.com/emela-lang/brix",
            "/deps/brix",
            None,
            COMPILER,
            vec![],
        )],
        dev: vec![DependencyRef {
            pome: 0,
            module: None,
        }],
        manifest: "/app/Pome.toml".into(),
        ..Dependencies::default()
    };
    (fs, deps)
}

fn test_diagnostics(fs: &MemoryFiles, deps: Dependencies, tests: bool) -> Vec<String> {
    let mut input = Input::resolve(fs, Path::new("app")).unwrap();
    if tests {
        input = input.with_tests(fs);
    }
    input.dependencies = deps;
    let (analysis, _) = check(fs, &input, &mut Typecheck::default());
    analysis
        .diagnostics
        .iter()
        .map(|d| format!("{} {}", d.code.unwrap_or("-"), d.message))
        .collect()
}

#[test]
fn the_test_root_sees_the_dev_dependencies() {
    let (fs, deps) = with_test_root(
        "import Sort\n\nfn main() {\n  List.length(Sort.sort([1]))\n  ()\n}\n",
        &[],
    );
    assert_eq!(
        test_diagnostics(&fs, deps.clone(), true),
        Vec::<String>::new()
    );
    // Without the tests (build and run), the test root is not read at all.
    assert_eq!(test_diagnostics(&fs, deps, false), Vec::<String>::new());
}

#[test]
fn the_source_root_cannot_import_test_modules_or_dev_dependencies() {
    let main = "import Brix\nimport Support\n\nfn main() { () }\n";
    let (fs, deps) = with_test_root(main, &[]);
    assert_eq!(
        test_diagnostics(&fs, deps, true),
        [
            "E2010 `Brix` can only be imported under `test/`",
            "E2010 `Support` can only be imported under `test/`",
        ]
    );
}

#[test]
fn a_test_module_shares_the_names_of_the_source_root() {
    let (fs, deps) = with_test_root(
        "fn main() { () }\n",
        &[
            ("app/test/sort.emel", "pub fn other() -> Int { 1 }\n"),
            ("app/test/lib.emel", ""),
        ],
    );
    let found = test_diagnostics(&fs, deps, true);
    assert!(
        found
            .iter()
            .any(|d| d.starts_with("E2003 duplicate module `Sort`"))
            && found.contains(&"E2002 module name `Lib` is reserved".to_string()),
        "{found:?}"
    );
}

/// `[pome.manifest]`: a `[pome].license` that is not an SPDX license expression is not reported
/// in the `Pome.toml` of a dependency (a published version cannot be changed).
#[test]
fn does_not_report_the_license_of_a_dependency() {
    let bad = "[pome]\nname = \"github.com/acme/quince\"\nversion = \"0.1.0\"\nemela = \"0.27.0\"\nlicense = \"MIT/Apache-2.0\"\n";
    let fs = MemoryFiles::new([
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            "import Quince\n\nfn main() {\n  Quince.answer()\n  ()\n}\n",
        ),
        ("deps/quince/Pome.toml", bad),
        ("deps/quince/src/lib.emel", "pub fn answer() -> Int { 1 }\n"),
        ("deps/http-kit/Pome.toml", "[pome]\nlicense = 1\n"),
        ("deps/http-kit/src/lib.emel", "pub fn get() -> Int { 3 }\n"),
    ]);
    assert_eq!(
        diagnostics(&fs, dependencies(None, COMPILER)),
        Vec::<String>::new()
    );
}

/// `[module.pome]`: the `[experimental]` of a dependency is not reported when building the Pome
/// that depends on it (W2304 and W2305 are reported only for the Pome being built).
#[test]
fn does_not_report_the_experimental_settings_of_a_dependency() {
    let bad = "[pome]\nname = \"github.com/acme/quince\"\nversion = \"0.1.0\"\nemela = \"0.29.0\"\n\n[experimental]\nfrom-the-future = true\nother = 1\n";
    let fs = MemoryFiles::new([
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            "import Quince\n\nfn main() {\n  Quince.answer()\n  ()\n}\n",
        ),
        ("deps/quince/Pome.toml", bad),
        ("deps/quince/src/lib.emel", "pub fn answer() -> Int { 1 }\n"),
        ("deps/http-kit/Pome.toml", "[experimental]\nx = \"y\"\n"),
        ("deps/http-kit/src/lib.emel", "pub fn get() -> Int { 3 }\n"),
    ]);
    assert_eq!(
        diagnostics(&fs, dependencies(None, COMPILER)),
        Vec::<String>::new()
    );
}

/// `[module.pome]`: each Pome in the dependency graph is checked with its own `[experimental]`,
/// and the flags apply only to the Pome being built. Core modules belong to no Pome.
#[test]
fn each_pome_has_its_own_experimental_features() {
    let fs = MemoryFiles::new([
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            "import Quince\n\nfn main() {\n  Quince.answer()\n  ()\n}\n",
        ),
        ("deps/quince/Pome.toml", ""),
        ("deps/quince/src/lib.emel", "pub fn answer() -> Int { 1 }\n"),
        ("deps/http-kit/Pome.toml", ""),
        ("deps/http-kit/src/lib.emel", "pub fn get() -> Int { 3 }\n"),
    ]);
    let mut deps = dependencies(None, COMPILER);
    deps.pomes[0].experimental = Features::new(["in-quince"]);
    let mut input = Input::resolve(&fs, Path::new("app")).unwrap();
    input.dependencies = deps;
    let (analysis, _) = check(&fs, &input, &mut Typecheck::default());
    let module = |name: &str| {
        analysis
            .modules
            .iter()
            .find(|(_, m)| m.name.to_string() == name)
            .map(|(id, _)| id)
            .unwrap_or_else(|| panic!("no module {name}"))
    };
    let enabled = |name: &str| -> Vec<String> {
        analysis
            .experimental(module(name))
            .iter()
            .map(str::to_string)
            .collect()
    };
    assert_eq!(enabled("Quince"), ["in-quince"]);
    assert!(enabled("HttpKit").is_empty());
    assert!(enabled("Main").is_empty());
    assert!(enabled("List").is_empty());
}

/// `[intro.experimental]`, `[module.pome]`: what `option-error-operators` declares in the core is
/// seen only by the Pomes that enable it. quince enables it and diverts into its own error; the
/// project does not, so its postfix `?` is E1109 and `Result` is not found.
#[test]
fn option_error_operators_follow_each_pome() {
    let fs = MemoryFiles::new([
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            "import Quince\n\nfn main() {\n  r: Result[Int, Quince.NoFirst] = Quince.first([1])?Quince.NoFirst?\n  ()\n}\n",
        ),
        ("deps/quince/Pome.toml", ""),
        (
            "deps/quince/src/lib.emel",
            "pub error NoFirst\n\npub fn first(xs: List[Int]) -> Int fails NoFirst {\n  xs.get(0)! escape { Option.Missing -> fail NoFirst }\n}\n",
        ),
        ("deps/http-kit/Pome.toml", ""),
        ("deps/http-kit/src/lib.emel", "pub fn get() -> Int { 3 }\n"),
    ]);
    let mut deps = dependencies(None, COMPILER);
    deps.pomes[0].experimental = Features::new([emela_resolve::OPTION_ERROR_OPERATORS]);
    assert_eq!(
        diagnostics(&fs, deps),
        [
            "E2101 cannot find type `Result` in this scope",
            "E1109 postfix `?` is an experimental operator",
        ]
    );
}

/// `[intro.experimental]`, `[module.pome]`: each Pome is read with its own features. quince enables
/// `ensure` and writes an ensure statement; in the project, which does not, one is E1109, and
/// `ensure` and `instead` are names (W1001, `[kw.future]`).
#[test]
fn ensure_follows_each_pome() {
    let main = "import Quince\n\nfn main() {\n  instead = Quince.first([1])\n  ensure instead > 0 instead { () }\n  ()\n}\n";
    let fs = MemoryFiles::new([
        ("app/Pome.toml", ""),
        ("app/src/main.emel", main),
        ("deps/quince/Pome.toml", ""),
        (
            "deps/quince/src/lib.emel",
            "pub fn first(xs: List[Int]) -> Int {\n  ensure [x, ..] = xs instead { 0 }\n  x\n}\n",
        ),
        ("deps/http-kit/Pome.toml", ""),
        ("deps/http-kit/src/lib.emel", "pub fn get() -> Int { 3 }\n"),
    ]);
    let mut deps = dependencies(None, COMPILER);
    deps.pomes[0].experimental = Features::new(["ensure"]);
    assert_eq!(
        diagnostics(&fs, deps),
        [
            "E1109 `ensure` is an experimental statement",
            "W1001 `instead` will be a reserved word",
            "W1001 `instead` will be a reserved word",
        ]
    );
}

/// Renaming writes the new name in every Pome that uses it, so a word that the feature `ensure`
/// reserves in one of them is refused, wherever the renaming starts (`[kw.reserved]`).
#[test]
fn renaming_follows_the_reserved_words_of_each_pome() {
    let main = "import Quince\n\nfn main() {\n  one = Quince.first()\n  dbg(one)\n  ()\n}\n";
    let quince = "pub fn first() -> Int { 1 }\n";
    let fs = MemoryFiles::new([
        ("app/Pome.toml", ""),
        ("app/src/main.emel", main),
        ("deps/quince/Pome.toml", ""),
        ("deps/quince/src/lib.emel", quince),
        ("deps/http-kit/Pome.toml", ""),
        ("deps/http-kit/src/lib.emel", "pub fn get() -> Int { 3 }\n"),
    ]);
    let renames = |app: &[&str], dependency: &[&str], path: &str, text: &str, name: &str| {
        let mut input = Input::resolve(&fs, Path::new("app")).unwrap();
        input.dependencies = dependencies(None, COMPILER);
        input.dependencies.pomes[0].experimental = Features::new(dependency.iter().copied());
        input.experimental = app.iter().map(|name| (*name).to_owned()).collect();
        let (analysis, program) = check(&fs, &input, &mut Typecheck::default());
        let file = analysis.sources.file_id(Path::new(path)).unwrap();
        let at = u32::try_from(text.find(name).unwrap()).unwrap().into();
        <Typecheck>::rename(&program.unwrap(), &analysis, file, at, "instead").is_ok()
    };
    let from_main = ("/app/src/main.emel", main);
    let from_quince = ("/deps/quince/src/lib.emel", quince);
    for (path, text) in [from_main, from_quince] {
        assert!(renames(&[], &[], path, text, "first"), "{path}");
        assert!(!renames(&["ensure"], &[], path, text, "first"), "{path}");
        assert!(!renames(&[], &["ensure"], path, text, "first"), "{path}");
    }
    // A name that only a Pome without the feature uses.
    let (path, text) = from_main;
    assert!(renames(&[], &["ensure"], path, text, "one"));
    assert!(!renames(&["ensure"], &[], path, text, "one"));
}

/// `[intro.experimental]`, `[module.pome]`: `unsigned-int` hides only names. quince enables it
/// and returns and takes a UInt; the project does not, so it cannot write `UInt` or `UInt.to_int`,
/// but a UInt from quince is typed as usual and passed back to quince. Its match on `Shape`
/// without the unsigned variants is exhaustive.
#[test]
fn unsigned_int_values_cross_pomes() {
    let fs = MemoryFiles::new([
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            r#"import Quince
import Std.Shape.{Shape}

fn kind(s: Shape) -> String {
  s match {
    Shape.Bool -> "Bool"
    Shape.Int -> "Int"
    Shape.Int64 -> "Int64"
    Shape.Float -> "Float"
    Shape.String -> "String"
    Shape.Bytes -> "Bytes"
    Shape.Any -> "Dynamic"
    Shape.List(_) -> "List"
    Shape.Option(_) -> "Option"
    Shape.Map(key: _, value: _) -> "Map"
    Shape.Record(name:, fields: _) -> name
    Shape.Variants(name:, variants: _) -> name
    Shape.Ref(name) -> name
    Shape.Named(name:, shape: _) -> name
    Shape.Annotated(shape: _, notes: _) -> "annotated"
  }
}

fn main() {
  n = Quince.seconds()
  m = Quince.twice(n)
  dbg(m)
  a: UInt = n
  b = UInt.to_int(m)
  ()
}
"#,
        ),
        ("deps/quince/Pome.toml", ""),
        (
            "deps/quince/src/lib.emel",
            "pub fn seconds() -> UInt { 3 }\n\npub fn twice(n: UInt) -> UInt { n * 2 }\n",
        ),
        ("deps/http-kit/Pome.toml", ""),
        ("deps/http-kit/src/lib.emel", "pub fn get() -> Int { 3 }\n"),
    ]);
    let mut deps = dependencies(None, COMPILER);
    deps.pomes[0].experimental = Features::new([emela_resolve::UNSIGNED_INT]);
    assert_eq!(
        diagnostics(&fs, deps),
        [
            "E2101 cannot find type `UInt` in this scope",
            "E2101 cannot find module or trait `UInt` in this scope",
        ]
    );
}

/// `[data.basic]`: a module that does not enable `unsigned-int` does not find the functions of
/// the core module `UInt` by a method call either, on a UInt from a Pome that enables it. The
/// functions of traits are found as for any other type.
#[test]
fn methods_of_unsigned_int_values_are_hidden() {
    let fs = MemoryFiles::new([
        ("app/Pome.toml", ""),
        (
            "app/src/main.emel",
            "import Quince\n\nfn main() {\n  n = Quince.seconds()\n  dbg(n.show())\n  dbg(n.to_int64())\n  ()\n}\n",
        ),
        ("deps/quince/Pome.toml", ""),
        (
            "deps/quince/src/lib.emel",
            "pub fn seconds() -> UInt { 3 }\n\npub fn wide() -> Int64 { seconds().to_int64() }\n",
        ),
        ("deps/http-kit/Pome.toml", ""),
        ("deps/http-kit/src/lib.emel", "pub fn get() -> Int { 3 }\n"),
    ]);
    let mut deps = dependencies(None, COMPILER);
    deps.pomes[0].experimental = Features::new([emela_resolve::UNSIGNED_INT]);
    assert_eq!(
        diagnostics(&fs, deps),
        ["E3107 type `UInt` has no field or function `to_int64`"]
    );
}
