//! Syntax-only structure and navigation through partial checking results.

use std::path::Path;

use emela_driver::{
    Analysis, Dependencies, DependencyPome, DependencyRef, FoldKind, Frontend, Input, MemoryFiles,
    NavTarget, TypedProgram, check_with_all_std, folding_ranges, selection_ranges,
    workspace_symbols,
};
use line_index::{TextRange, TextSize};

type Typecheck = emela_driver::Typecheck;

fn checked(files: &[(&str, &str)]) -> (Analysis, TypedProgram) {
    let fs = MemoryFiles::new(files.iter().copied());
    let input = Input::resolve(&fs, Path::new("/app")).unwrap();
    let (mut analysis, program) = check_with_all_std(&fs, &input, &mut Typecheck::default());
    // Some programs keep the deprecated forms of a handler, which are accepted until 0.31.
    (analysis.diagnostics).retain(|d| !matches!(d.code, Some("W4003" | "W4004" | "W4005")));
    (analysis, program.unwrap())
}

fn at(text: &str, needle: &str) -> TextSize {
    TextSize::try_from(text.find(needle).unwrap()).unwrap()
}

fn spelling<'a>(analysis: &'a Analysis, target: &NavTarget) -> &'a str {
    &analysis.sources[target.file].text()[std::ops::Range::<usize>::from(target.range)]
}

#[test]
fn highlights_respect_binding_identity_and_file() {
    let text = "import Data.{identity}\nfn use_it(value: Int) {\n  identity(value)\n  value = value + 1\n  value\n}\n";
    let (analysis, program) = checked(&[
        ("/app/Pome.toml", ""),
        ("/app/src/main.emel", text),
        (
            "/app/src/data.emel",
            "pub fn identity(value: Int) { value }\n",
        ),
    ]);
    let file = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    let ranges = Typecheck::document_highlights(&program, &analysis, file, at(text, "value: Int"));
    assert_eq!(ranges.len(), 3);
    assert!(
        ranges
            .iter()
            .all(|r| &text[std::ops::Range::<usize>::from(*r)] == "value")
    );
    let rebound = at(text, "value =");
    let ranges = Typecheck::document_highlights(&program, &analysis, file, rebound);
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[0].start(), rebound);
    assert_eq!(
        Typecheck::document_highlights(&program, &analysis, file, at(text, "identity(value)"))
            .len(),
        2
    );
}

/// The name of a built-in handler and its effect is the handler where an item opens it
/// (`[module.resolution]`): at an item of a `with` or a layer, and with parentheses in a named item
/// and on the right of `by`.
#[test]
fn definition_of_a_handler_with_the_name_of_its_effect() {
    let text = "\
import Std.State.{State}

effect Hits of State[Int]

layer Kept { State(0) }

fn main() {
  hits <- Hits
  with State(1) {
    with Hits by State[Int] { hits.get() }
    with same = State[Int] { same.get() }
  }
  with x = State(2) { x.get() }
  with Hits by State(3) { hits.get() }
}
";
    let (analysis, program) = checked(&[("/app/Pome.toml", ""), ("/app/src/main.emel", text)]);
    assert!(!analysis.has_errors());
    let file = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    for (needle, declared) in [
        ("State[Int]\n\nlayer", "pub effect "),
        ("State(0)", "pub dyn handler "),
        ("State(1)", "pub dyn handler "),
        ("State[Int] { hits", "pub effect "),
        ("State[Int] { same", "pub effect "),
        ("State(2)", "pub dyn handler "),
        ("State(3)", "pub dyn handler "),
    ] {
        let target = Typecheck::definition(&program, &analysis, file, at(text, needle)).unwrap();
        assert_eq!(spelling(&analysis, &target), "State");
        let source = analysis.sources[target.file].text();
        let before = &source[..usize::from(target.range.start())];
        assert!(before.ends_with(declared), "{needle}: {before}");
    }
}

#[test]
fn nominal_types_and_trait_implementations_survive_errors() {
    let text = "import Data.{Boxed, Choice, One, Speak}\nfn use_it(item: Boxed, choice: Choice) {\n  copy = item\n  copy\n  choice\n}\nfn broken() -> Int { missing }\nfn call(item: Boxed) { Speak.speak(item) }\n";
    let data = "pub type Boxed(value: Int)\npub enum Choice { One }\npub trait Speak {\n  fn speak(self) -> String\n  fn fallback(self) -> String { \"default\" }\n}\nimpl Boxed: Speak {\n  fn speak(self) { \"boxed\" }\n}\nimpl Choice: Speak {\n  fn speak(self) { \"choice\" }\n}\n";
    let (analysis, program) = checked(&[
        ("/app/Pome.toml", ""),
        ("/app/src/main.emel", text),
        ("/app/src/data.emel", data),
    ]);
    assert!(analysis.has_errors());
    let file = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    for (needle, expected) in [
        ("item: Boxed", "Boxed"),
        ("copy\n", "Boxed"),
        ("choice\n", "Choice"),
    ] {
        let target =
            Typecheck::type_definition(&program, &analysis, file, at(text, needle)).unwrap();
        assert_eq!(spelling(&analysis, &target), expected);
    }
    assert!(Typecheck::type_definition(&program, &analysis, file, at(text, "Int")).is_none());
    let targets = Typecheck::implementations(&program, &analysis, file, at(text, "Speak.speak"));
    assert_eq!(targets.len(), 2);
    assert!(
        targets
            .iter()
            .all(|t| spelling(&analysis, t).contains(": Speak"))
    );
    let targets = Typecheck::implementations(&program, &analysis, file, at(text, "speak(item)"));
    assert_eq!(targets.len(), 2);
    assert!(targets.iter().all(|t| spelling(&analysis, t) == "speak"));
    let data_file = analysis
        .sources
        .file_id(Path::new("/app/src/data.emel"))
        .unwrap();
    let self_at = at(data, "self) { \"boxed\"");
    let target = Typecheck::type_definition(&program, &analysis, data_file, self_at).unwrap();
    assert_eq!(spelling(&analysis, &target), "Boxed");
    let ranges = Typecheck::document_highlights(&program, &analysis, data_file, self_at);
    assert_eq!(ranges, [TextRange::at(self_at, TextSize::from(4))]);
    let body = at(data, "\"boxed\"");
    assert!(Typecheck::document_highlights(&program, &analysis, data_file, body).is_empty());
    assert_eq!(
        Typecheck::implementations(&program, &analysis, data_file, at(data, "fallback(self)"))
            .len(),
        2
    );
}

#[test]
fn expression_type_definition_uses_the_outer_nominal_type() {
    let text = "type Boxed[A](value: A)\nfn make() { Boxed(value: 1) }\nfn use_it() { make() }\n";
    let (analysis, program) = checked(&[("/app/Pome.toml", ""), ("/app/src/main.emel", text)]);
    assert!(!analysis.has_errors());
    let file = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    let offset = at(text, "make() }") + TextSize::from(5);
    let target = Typecheck::type_definition(&program, &analysis, file, offset).unwrap();
    assert_eq!(spelling(&analysis, &target), "Boxed");
}

#[test]
fn workspace_symbols_exclude_dependencies_and_core() {
    let fs = MemoryFiles::new([
        ("/app/Pome.toml", ""),
        ("/app/src/main.emel", "fn main() { () }\n"),
        (
            "/app/src/unopened.emel",
            "type Boxed(value: Int)\nfn broken() { missing }\n",
        ),
        ("/deps/lib/src/lib.emel", "pub type Hidden(value: Int)\n"),
    ]);
    let mut input = Input::resolve(&fs, Path::new("/app")).unwrap();
    input.dependencies = Dependencies {
        pomes: vec![DependencyPome {
            name: "example.com/lib".into(),
            dir: "/deps/lib".into(),
            last_element: "lib".into(),
            module: None,
            emela: None,
            targets: None,
            version: "v1.0.0".into(),
            dependencies: Vec::new(),
            experimental: Default::default(),
        }],
        project: vec![DependencyRef {
            pome: 0,
            module: None,
        }],
        ..Dependencies::default()
    };
    let (analysis, _) = check_with_all_std(&fs, &input, &mut Typecheck::default());
    let symbols = workspace_symbols(&analysis, "");
    assert_eq!(
        symbols.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["main", "Boxed", "value", "broken"]
    );
    assert_eq!(workspace_symbols(&analysis, "oXe")[0].name, "Boxed");
    assert!(workspace_symbols(&analysis, "Hidden").is_empty());
    assert!(workspace_symbols(&analysis, "no_such_symbol").is_empty());
}

#[test]
fn folds_bodies_records_imports_and_comments_without_checking() {
    let text = "import First\nimport Second\n\n# first\n## second\ntype User(\n  id: Int,\n  name: String,\n)\nenum Choice {\n  One\n  Two\n}\nfn broken() {\n  missing match {\n    _ -> {\n      unknown\n    }\n  }\n}\nfn unfinished(\n";
    let folds = folding_ranges(Path::new("main.emel"), text);
    assert_eq!(
        folds.iter().filter(|f| f.kind == FoldKind::Imports).count(),
        1
    );
    assert_eq!(
        folds.iter().filter(|f| f.kind == FoldKind::Comment).count(),
        1
    );
    let regions: Vec<_> = folds
        .iter()
        .filter(|f| f.kind == FoldKind::Region)
        .map(|f| &text[std::ops::Range::<usize>::from(f.range)])
        .collect();
    assert_eq!(regions.len(), 5, "{regions:?}");
    assert!(regions.iter().any(|r| r.starts_with("(\n  id:")));
    assert!(folding_ranges(Path::new("main.emel"), "# one\n\n# two\nfn empty() {}\n").is_empty());
    assert!(
        folding_ranges(Path::new("main.emel"), "const TEXT = \"# not a comment\"\n").is_empty()
    );
}

/// A `.emelx` is read with markup (experimental `markup`): `#` in the text of markup is a
/// character, not a comment, so the lines below fold as the element, not as comments, and the
/// symbols after the markup are found.
#[test]
fn emelx_text_is_not_a_comment() {
    let text = "fn view() {\n  <p>\n    # one\n    # two\n  </p>\n}\n\nfn after() {}\n";
    let folds = folding_ranges(Path::new("view.emelx"), text);
    assert_eq!(
        folds.iter().filter(|f| f.kind == FoldKind::Comment).count(),
        0,
        "{folds:?}"
    );
    let plain = folding_ranges(Path::new("view.emel"), text);
    assert_eq!(
        plain.iter().filter(|f| f.kind == FoldKind::Comment).count(),
        1,
        "{plain:?}"
    );
    let symbols = emela_driver::document_symbols(Path::new("view.emelx"), text);
    assert_eq!(
        symbols.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["view", "after"]
    );
}

#[test]
fn selections_are_strictly_nested_and_handle_empty_or_broken_files() {
    let text = "fn broken() {\n  # comment\n  (unknown + 1)\n";
    let offsets = [
        at(text, "unknown"),
        TextSize::of(text),
        at(text, "# comment"),
    ];
    let chains = selection_ranges(Path::new("main.emel"), text, &offsets);
    assert_eq!(chains.len(), offsets.len());
    for (chain, offset) in chains.iter().zip(offsets) {
        assert!(!chain.is_empty());
        assert!(chain.iter().all(|r| r.contains_inclusive(offset)));
        assert!(
            chain
                .windows(2)
                .all(|w| w[0] != w[1] && w[1].contains_range(w[0]))
        );
        assert_eq!(chain.last(), Some(&TextRange::up_to(TextSize::of(text))));
    }
    assert_eq!(
        selection_ranges(Path::new("main.emel"), "", &[0.into()]),
        [vec![TextRange::empty(0.into())]]
    );
}

#[test]
fn inlay_hints_use_the_enclosing_generic_function_even_in_a_partial_range() {
    let text = "fn first[A](x: A) {
  y = x
  y
}

type Mark(value: Int)

fn second[B](x: B) {
  fn inner(z: B) { z }
  y = inner(x)
  y
}
";
    let (analysis, program) = checked(&[("/app/Pome.toml", ""), ("/app/src/main.emel", text)]);
    let file = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    let hints = |range| {
        Typecheck::inlay_hints(&program, &analysis, file, range)
            .into_iter()
            .map(|h| (h.offset, h.label))
            .collect::<Vec<_>>()
    };
    let start = at(text, " { z }");
    let end = at(text, " = inner(x)");
    assert_eq!(
        hints(TextRange::new(start, end)),
        [(start, "-> B".to_owned()), (end, ": B".to_owned())]
    );
    assert_eq!(
        hints(TextRange::empty(at(text, " = x"))),
        [(at(text, " = x"), ": A".to_owned())]
    );
}

/// At the end of a line, the token before the newline is selected, as before other whitespace
/// (`[lsp.structure]`, issue #1421).
#[test]
fn selections_at_the_end_of_a_line_start_from_its_last_token() {
    for newline in ["\n", "\r\n"] {
        let text = "fn f() {\n  x = foo\n  x # c\n}\n".replace('\n', newline);
        let end_of = |needle: &str| at(&text, needle) + TextSize::of(needle);
        let chains = selection_ranges(
            Path::new("main.emel"),
            &text,
            &[end_of("foo"), end_of("}"), end_of("f() {")],
        );
        let found: Vec<Vec<&str>> = chains
            .iter()
            .map(|chain| chain.iter().take(2).map(|r| &text[*r]).collect())
            .collect();
        let body = &text[usize::from(at(&text, "{"))..usize::from(end_of("}"))];
        assert_eq!(
            found,
            [vec!["foo", "x = foo"], vec!["}", body], vec!["{", body],]
        );
        // Between two of whitespace, a newline and a comment, the one on the right.
        let chains = selection_ranges(Path::new("main.emel"), &text, &[end_of("# c")]);
        assert_eq!(&text[chains[0][0]], newline);
    }
}

/// A pattern in place of a lambda parameter (spec 6.1): its names are hovered and completed like
/// bound names, the hidden parameter is not completed, and the pattern gets one type hint.
#[test]
fn lambda_parameter_patterns_in_ide_queries() {
    let text = "fn main() -> Int {\n  List.fold([(1, True)], from: 0, f: |acc, (count, _)| {\n    acc + count\n  })\n}\n";
    let (analysis, program) = checked(&[("/app/Pome.toml", ""), ("/app/src/main.emel", text)]);
    let file = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    let hover = |needle: &str| {
        Typecheck::hover(&program, &analysis, file, at(text, needle))
            .unwrap()
            .contents
    };
    assert!(
        hover("count, _").contains("count: Int"),
        "{}",
        hover("count, _")
    );
    assert!(
        hover("(count").contains("(count, _): (Int, Bool)"),
        "{}",
        hover("(count")
    );

    let labels: Vec<String> =
        Typecheck::complete(&program, &analysis, file, at(text, "acc + count"))
            .into_iter()
            .map(|c| c.label)
            .collect();
    assert!(labels.iter().any(|l| l == "count"), "{labels:?}");
    assert!(labels.iter().any(|l| l == "acc"), "{labels:?}");
    assert!(!labels.iter().any(|l| l.starts_with('(')), "{labels:?}");

    let range = TextRange::up_to(TextSize::of(text));
    let hints: Vec<(TextSize, String)> = Typecheck::inlay_hints(&program, &analysis, file, range)
        .into_iter()
        .map(|h| (h.offset, h.label))
        .collect();
    let after_acc = at(text, ", (count");
    let after_pattern = at(text, ")| {") + TextSize::from(1);
    assert_eq!(
        hints,
        [
            (after_acc, ": Int".to_owned()),
            (after_pattern, ": (Int, Bool)".to_owned())
        ]
    );
}

/// A pattern in place of a parameter of an fn of an impl or a handler (`[fn.decl]`), as one of a
/// lambda: its names are hovered and completed like bound names, the hidden parameter is not
/// completed, and the pattern gets one type hint.
#[test]
fn impl_and_handler_parameter_patterns_in_ide_queries() {
    let text = "trait Merge {\n  fn merge(self, pair: (Int, Bool)) -> Int\n}\n\ntype Box(n: Int)\n\nimpl Box: Merge {\n  fn merge(self, (count, _)) {\n    self.n + count\n  }\n}\n\neffect Kv {\n  fn put(entry: (String, Int)) -> Int\n}\n\nhandler Store: Kv {\n  fn put((key, value)) {\n    value\n  }\n}\n";
    let (analysis, program) = checked(&[("/app/Pome.toml", ""), ("/app/src/main.emel", text)]);
    let file = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    let hover = |needle: &str| {
        Typecheck::hover(&program, &analysis, file, at(text, needle))
            .unwrap()
            .contents
    };
    assert!(
        hover("count, _").contains("count: Int"),
        "{}",
        hover("count, _")
    );
    assert!(
        hover("(count").contains("(count, _): (Int, Bool)"),
        "{}",
        hover("(count")
    );
    assert!(
        hover("value))").contains("value: Int"),
        "{}",
        hover("value))")
    );

    let complete = |needle: &str| -> Vec<String> {
        Typecheck::complete(&program, &analysis, file, at(text, needle))
            .into_iter()
            .map(|c| c.label)
            .collect()
    };
    let labels = complete("count\n  }");
    assert!(labels.iter().any(|l| l == "count"), "{labels:?}");
    assert!(!labels.iter().any(|l| l.starts_with('(')), "{labels:?}");
    let labels = complete("value\n  }");
    assert!(labels.iter().any(|l| l == "key"), "{labels:?}");
    assert!(labels.iter().any(|l| l == "value"), "{labels:?}");
    assert!(!labels.iter().any(|l| l.starts_with('(')), "{labels:?}");

    // The end of a pattern: after the `)` that closes it.
    let after = |needle: &str| at(text, needle) + TextSize::from(1);
    let range = TextRange::up_to(TextSize::of(text));
    let hints: Vec<(TextSize, String)> = Typecheck::inlay_hints(&program, &analysis, file, range)
        .into_iter()
        .filter(|h| h.label.starts_with(": "))
        .map(|h| (h.offset, h.label))
        .collect();
    assert_eq!(
        hints,
        [
            (
                at(text, "self, (count") + TextSize::of("self"),
                ": Box".to_owned()
            ),
            (after(")) {\n    self"), ": (Int, Bool)".to_owned()),
            (after(")) {\n    value"), ": (String, Int)".to_owned())
        ]
    );
}

/// `[lsp.hover]`: a name bound by a pattern parameter of an operation shows its type with the
/// type parameters of the handler by name, as the parameter itself does.
#[test]
fn pattern_parameter_names_of_a_generic_handler_show_its_type_parameters() {
    let text = "effect PairState[S] {\n  fn set(pair: (S, Int)) -> ()\n}\n\nhandler Memory[S](value: S): PairState[S] {\n  init(value: S) { Self(value:) }\n  fn set((next, count)) { () }\n}\n";
    let (analysis, program) = checked(&[("/app/Pome.toml", ""), ("/app/src/main.emel", text)]);
    let file = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    let hover = |needle: &str| {
        Typecheck::hover(&program, &analysis, file, at(text, needle))
            .unwrap()
            .contents
    };
    assert!(
        hover("(next").contains("(next, count): (S, Int)"),
        "{}",
        hover("(next")
    );
    assert!(
        hover("next, count").contains("next: S"),
        "{}",
        hover("next, count")
    );
    assert!(
        hover("count))").contains("count: Int"),
        "{}",
        hover("count))")
    );
}

/// `[effect.handler]`: the parameters of init are completed in the body of init, and only there.
#[test]
fn init_parameters_are_completed_in_init() {
    let text = "effect Kv {\n  fn get(key: String) -> String\n}\n\nhandler WorkerKv(name: String): Kv {\n  init(binding: String) { Self(name: binding) }\n  fn get(key) { key }\n}\n\nfn main() {}\n";
    let (analysis, program) = checked(&[("/app/Pome.toml", ""), ("/app/src/main.emel", text)]);
    let file = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    let labels = |needle: &str| -> Vec<String> {
        Typecheck::complete(&program, &analysis, file, at(text, needle))
            .into_iter()
            .map(|c| c.label)
            .collect()
    };
    let in_init = labels("binding) }");
    assert!(in_init.iter().any(|l| l == "binding"), "{in_init:?}");
    let in_op = labels("key }");
    assert!(!in_op.iter().any(|l| l == "binding"), "{in_op:?}");
    assert!(in_op.iter().any(|l| l == "key"), "{in_op:?}");
}

/// `[lsp.completion]`: `@intrinsic` is offered only in the bundled core sources, where it can be
/// written (E2201).
#[test]
fn core_only_attributes_are_completed_in_core() {
    let text = "@\nfn main() {}\n";
    let (analysis, program) = checked(&[("/app/Pome.toml", ""), ("/app/src/main.emel", text)]);
    let labels = |file, offset| -> Vec<String> {
        Typecheck::complete(&program, &analysis, file, offset)
            .into_iter()
            .map(|c| c.label)
            .collect()
    };
    let main = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    let user = labels(main, TextSize::from(1));
    assert_eq!(
        user,
        [
            "external",
            "export",
            "entry",
            "test",
            "deprecated",
            "key",
            "tag"
        ]
    );
    let (core, offset) = analysis
        .files
        .iter()
        .filter(|&(m, _)| analysis.modules.is_core(m))
        .find_map(|(_, &file)| {
            let at = analysis.sources[file].text().find("@intrinsic")?;
            Some((file, TextSize::try_from(at + 1).unwrap()))
        })
        .expect("a core source with @intrinsic");
    let core = labels(core, offset);
    for name in ["external", "intrinsic"] {
        assert!(core.iter().any(|l| l == name), "{name}: {core:?}");
    }
    assert!(!core.iter().any(|l| l == "internal"), "{core:?}");
}

/// `[fn.local]`: hover shows a local fn's type and doc comment, document symbols list it under
/// the enclosing function, completion offers its name from the declaration on and inside its
/// body, rename stays in its block, and its omitted signature is shown as a hint.
#[test]
fn local_fns_in_ide_queries() {
    let text = "fn main() -> Int {\n  before = 1\n  ## Counts up.\n  fn go(n: Int) {\n    if n == 0 { n } else { go(n - 1) }\n  }\n  go(3)\n}\n\nfn other() -> Int {\n  fn go(m: Int) -> Int { m }\n  go(1)\n}\n";
    let (analysis, program) = checked(&[("/app/Pome.toml", ""), ("/app/src/main.emel", text)]);
    let file = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    let hover = |needle: &str| {
        Typecheck::hover(&program, &analysis, file, at(text, needle))
            .unwrap()
            .contents
    };
    for needle in ["go(n: Int)", "go(3)"] {
        let shown = hover(needle);
        assert!(shown.contains("go: fn(Int) -> Int"), "{shown}");
        assert!(shown.contains("Counts up."), "{shown}");
    }

    let symbols = emela_driver::document_symbols(Path::new("main.emel"), text);
    let main = &symbols[0];
    assert_eq!(main.name, "main");
    let children: Vec<&str> = main.children.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(children, ["go"]);

    let labels = |needle: &str| -> Vec<String> {
        Typecheck::complete(&program, &analysis, file, at(text, needle))
            .into_iter()
            .map(|c| c.label)
            .collect()
    };
    let before = labels("1\n  ##");
    assert!(!before.iter().any(|l| l == "go"), "{before:?}");
    let in_body = labels("n == 0");
    assert!(in_body.iter().any(|l| l == "go"), "{in_body:?}");
    assert!(in_body.iter().any(|l| l == "n"), "{in_body:?}");
    let after = labels("go(3)");
    assert!(after.iter().any(|l| l == "go"), "{after:?}");
    assert!(!after.iter().any(|l| l == "n"), "{after:?}");

    let ranges = Typecheck::document_highlights(&program, &analysis, file, at(text, "go(3)"));
    let starts: Vec<TextSize> = ranges.iter().map(|r| r.start()).collect();
    assert_eq!(
        starts,
        [
            at(text, "go(n: Int)"),
            at(text, "go(n - 1)"),
            at(text, "go(3)")
        ]
    );

    let range = TextRange::up_to(TextSize::of(text));
    let hints: Vec<(TextSize, String)> = Typecheck::inlay_hints(&program, &analysis, file, range)
        .into_iter()
        .map(|h| (h.offset, h.label))
        .collect();
    let after_params = at(text, " {\n    if n");
    assert!(
        hints.contains(&(after_params, "-> Int".to_owned())),
        "{hints:?}"
    );
}

/// `[fn.loop]`: hover shows the type of a loop expression's name, highlights find its calls in
/// the body, completion offers the name only inside the body and the parameters there, and the
/// `loop` keyword is offered.
#[test]
fn loop_exprs_in_ide_queries() {
    let text = "fn main() -> Int {\n  before = 1\n  loop go(n: before) {\n    if n == 0 { n } else { go(n - 1) }\n  }\n}\n";
    let (analysis, program) = checked(&[("/app/Pome.toml", ""), ("/app/src/main.emel", text)]);
    let file = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    for needle in ["go(n: before)", "go(n - 1)"] {
        let shown = Typecheck::hover(&program, &analysis, file, at(text, needle))
            .unwrap()
            .contents;
        assert!(shown.contains("fn(Int) -> Int"), "{shown}");
    }

    let ranges = Typecheck::document_highlights(&program, &analysis, file, at(text, "go(n - 1)"));
    let starts: Vec<TextSize> = ranges.iter().map(|r| r.start()).collect();
    assert_eq!(starts, [at(text, "go(n: before)"), at(text, "go(n - 1)")]);

    let labels = |needle: &str| -> Vec<String> {
        Typecheck::complete(&program, &analysis, file, at(text, needle))
            .into_iter()
            .map(|c| c.label)
            .collect()
    };
    let in_head = labels("before) {");
    assert!(!in_head.iter().any(|l| l == "go"), "{in_head:?}");
    assert!(in_head.iter().any(|l| l == "loop"), "{in_head:?}");
    let in_body = labels("n == 0");
    assert!(in_body.iter().any(|l| l == "go"), "{in_body:?}");
    assert!(in_body.iter().any(|l| l == "n"), "{in_body:?}");
}

/// An ensure statement (Experimental `ensure`, `[fn.ensure]`): hover shows the types of the names of
/// its pattern and highlights find their uses. Completion offers them in the guard and in the
/// rest, up to the end of the block, and not in the value nor in the instead block; it offers
/// `ensure` and `instead` only where they are reserved words (`[kw.reserved]`), and a name is
/// renamed to one of them only where they are not.
#[test]
fn ensure_in_ide_queries() {
    let enabled = "[experimental]\nensure = true\n";
    let text = "fn main() -> Int {\n  o = Some(1)\n  ensure Some(got) = { o } where got > 0 instead { 7 }\n  # Here.\n  got + 1\n\n}\n";
    let main = "/app/src/main.emel";
    let (analysis, program) = checked(&[("/app/Pome.toml", enabled), (main, text)]);
    let file = analysis.sources.file_id(Path::new(main)).unwrap();
    let shown = Typecheck::hover(&program, &analysis, file, at(text, "got)"))
        .unwrap()
        .contents;
    assert!(shown.contains("got: Int"), "{shown}");
    let ranges = Typecheck::document_highlights(&program, &analysis, file, at(text, "got > 0"));
    let starts: Vec<TextSize> = ranges.iter().map(|r| r.start()).collect();
    assert_eq!(
        starts,
        [at(text, "got)"), at(text, "got > 0"), at(text, "got + 1")]
    );

    let offers = |needle: &str, name: &str| {
        Typecheck::complete(&program, &analysis, file, at(text, needle))
            .iter()
            .any(|c| c.label == name)
    };
    for needle in ["o } where", "7 }"] {
        assert!(!offers(needle, "got"), "{needle}");
        assert!(offers(needle, "o"), "{needle}");
    }
    for needle in ["got > 0", "got + 1", "\n}"] {
        assert!(offers(needle, "got"), "{needle}");
    }
    assert!(offers("got + 1", "ensure") && offers("got + 1", "instead"));

    // Before the rest is written (E1116), the names are offered where it will be.
    let without_rest =
        "fn main() -> Int {\n  o = Some(1)\n  ensure Some(got) = o instead { 7 }\n  \n}\n";
    let (analysis, program) = checked(&[("/app/Pome.toml", enabled), (main, without_rest)]);
    let file = analysis.sources.file_id(Path::new(main)).unwrap();
    let items = Typecheck::complete(&program, &analysis, file, at(without_rest, "\n}"));
    assert!(items.iter().any(|c| c.label == "got"), "{items:?}");

    // Without the feature they have no syntax, so they are not offered, and they are not names
    // either.
    let names = "fn main() -> Int {\n  o = 1\n  o + 1\n}\n";
    for (manifest, offered) in [("", false), (enabled, true)] {
        let (analysis, program) = checked(&[("/app/Pome.toml", manifest), (main, names)]);
        let file = analysis.sources.file_id(Path::new(main)).unwrap();
        let o = at(names, "o + 1");
        let items = Typecheck::complete(&program, &analysis, file, o);
        assert_eq!(items.iter().any(|c| c.label == "instead"), offered);
        let renamed = Typecheck::rename(&program, &analysis, file, o, "instead");
        assert!(renamed.is_err(), "{renamed:?}");
    }
}

/// A `scoped with` (`[fn.block]`): hover shows the type of a name that it
/// binds and highlights find its uses. Completion offers the name from after the statement to the end
/// of the block, also before the rest is written (E1117), and not in the items nor after the block.
#[test]
fn scoped_with_in_ide_queries() {
    let enabled = "";
    let main = "/app/src/main.emel";
    let text = "import Std.State.{State}\n\nfn main() -> Int {\n  n = {\n    scoped with hits = State(0)\n    # Here.\n    hits.get()\n\n  }\n  n + 1\n}\n";
    let (analysis, program) = checked(&[("/app/Pome.toml", enabled), (main, text)]);
    let file = analysis.sources.file_id(Path::new(main)).unwrap();
    let shown = Typecheck::hover(&program, &analysis, file, at(text, "hits ="))
        .unwrap()
        .contents;
    assert!(shown.contains("hits: use State[Int]"), "{shown}");
    let ranges = Typecheck::document_highlights(&program, &analysis, file, at(text, "hits.get"));
    let starts: Vec<TextSize> = ranges.iter().map(|r| r.start()).collect();
    assert_eq!(starts, [at(text, "hits ="), at(text, "hits.get")]);
    let offers = |needle: &str| {
        Typecheck::complete(&program, &analysis, file, at(text, needle))
            .iter()
            .any(|c| c.label == "hits")
    };
    for needle in ["    # Here", "hits.get", "\n  }"] {
        assert!(offers(needle), "{needle}");
    }
    for needle in ["0)", "n + 1"] {
        assert!(!offers(needle), "{needle}");
    }

    let without_rest =
        "import Std.State.{State}\n\nfn main() -> Int {\n  scoped with hits = State(0)\n  \n}\n";
    let (analysis, program) = checked(&[("/app/Pome.toml", enabled), (main, without_rest)]);
    let file = analysis.sources.file_id(Path::new(main)).unwrap();
    let items = Typecheck::complete(&program, &analysis, file, at(without_rest, "\n}"));
    assert!(items.iter().any(|c| c.label == "hits"), "{items:?}");
}

/// `[lsp.navigation]`: a position finds the name that is written there. The pattern in place of a
/// parameter and the operation that a `for` calls are not names, and the label of an argument
/// is the name of the parameter.
#[test]
fn navigation_finds_the_name_at_the_position() {
    let text = "import Std.Generator.{Yield}

effect Files {
  handler Open(path: String): Reader
}

effect Reader {
  fn read() -> String
}

fn first(files: use Files) -> String {
  with reader = files.Open(path: \"a\") { reader.read() }
}

fn upto(out: use Yield[Int, ()], last: Int) -> () {
  out.yield(last)
}

fn main() {
  for x <- |to| upto(to, last: 3) { _ = dbg(x) }
  _ = dbg([(1, 2)].fold(0, |acc, (_, n)| acc + n))
}
";
    let main = "/app/src/main.emel";
    let (analysis, program) = checked(&[("/app/Pome.toml", ""), (main, text)]);
    assert!(!analysis.has_errors(), "{:?}", analysis.diagnostics);
    let file = analysis.sources.file_id(Path::new(main)).unwrap();
    let definition = |needle: &str| {
        Typecheck::definition(&program, &analysis, file, at(text, needle)).map(|t| {
            assert_eq!(t.file, file);
            t.range.start()
        })
    };
    let references = |needle: &str| -> Vec<TextSize> {
        Typecheck::references(&program, &analysis, file, at(text, needle), false)
            .iter()
            .map(|t| t.range.start())
            .collect()
    };

    assert_eq!(definition("to| upto"), Some(at(text, "to| upto")));
    assert_eq!(references("to| upto"), [at(text, "to, last")]);
    for needle in ["for x", "_, n)"] {
        assert_eq!(definition(needle), None, "{needle}");
        assert_eq!(references(needle), [], "{needle}");
    }

    assert_eq!(definition("last: 3"), Some(at(text, "last: Int")));
    assert_eq!(
        references("last: Int"),
        [at(text, "last)"), at(text, "last: 3")]
    );

    assert_eq!(
        definition("Open(path: \"a\")"),
        Some(at(text, "Open(path: String)"))
    );
    assert_eq!(
        references("Open(path: String)"),
        [at(text, "Open(path: \"a\")")]
    );
    assert_eq!(definition("path: \"a\""), Some(at(text, "path: String")));
}

/// The `self` of a handler has no place where it is written first, and the label of an argument
/// has the type of the parameter that it names.
#[test]
fn navigation_of_self_and_labels_in_handlers() {
    let text = "type Request(value: Int)

type Reply(n: Int)

effect Api {
  fn send(req: Request) -> Reply
}

handler Local(base: Int): Api {
  init(base: Int) { Self(base:) }
  fn send(input) { Reply(self.base + input.value + self.base) }
}

fn main() {
  with api = Local(base: 1) { _ = dbg(api.send(req: Request(1)).n) }
}
";
    let main = "/app/src/main.emel";
    let (analysis, program) = checked(&[("/app/Pome.toml", ""), (main, text)]);
    assert!(!analysis.has_errors(), "{:?}", analysis.diagnostics);
    let file = analysis.sources.file_id(Path::new(main)).unwrap();
    let highlights = |needle: &str| -> Vec<TextSize> {
        Typecheck::document_highlights(&program, &analysis, file, at(text, needle))
            .iter()
            .map(|range| range.start())
            .collect()
    };
    assert_eq!(
        highlights("self.base +"),
        [at(text, "self.base +"), at(text, "self.base)")]
    );
    assert_eq!(
        highlights("Local(base: Int)"),
        [
            at(text, "Local(base: Int)"),
            at(text, "Self(base:)"),
            at(text, "Local(base: 1)")
        ]
    );
    let type_definition = |needle: &str| {
        Typecheck::type_definition(&program, &analysis, file, at(text, needle))
            .map(|target| spelling(&analysis, &target).to_owned())
    };
    assert_eq!(type_definition("req: Request(1)"), Some("Request".into()));
    assert_eq!(type_definition("req: Request)"), Some("Request".into()));
    assert_eq!(type_definition("base: 1"), None);
}

/// The right of `by` (`[trait.impl]`, `[effect.handler]`) has hover, go-to-definition and
/// completion as any expression. The parameters that such an fn takes from the declaration are not
/// written: they get no inlay hint, no completion, and are not found at the start of the expression.
#[test]
fn delegations_in_ide_queries() {
    let text = "trait Service {\n  fn run(self, times: Int) -> Int\n}\n\ntype Inner(n: Int)\n\nfn repeat(inner: Inner, times: Int) -> Int { inner.n * times }\n\ntype Wrapper(inner: Inner)\n\nimpl Wrapper: Service {\n  fn run by self.inner.repeat\n}\n\neffect Repo {\n  fn query(sql: String) -> Int\n}\n\nfn length(sql: String) -> Int { String.length(sql) }\n\nhandler Memory: Repo {\n  fn query by length\n}\n\nhandler Through(inner: use Repo): Repo {\n  init(inner: use Repo) { Self(inner:) }\n  fn query by self.inner.query\n}\n\nhandler Written(inner: use Repo): Repo {\n  init(inner: use Repo) { Self(inner:) }\n  fn query(sql) { self.inner.query(sql) }\n}\n\nfn written(w: Wrapper) -> Int { w.inner.repeat(2) + length(\"a\") }\n";
    let (analysis, program) = checked(&[("/app/Pome.toml", ""), ("/app/src/main.emel", text)]);
    assert!(
        analysis.diagnostics.is_empty(),
        "{}",
        emela_driver::render(&analysis.diagnostics, &analysis.sources, false)
    );
    let file = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    let in_by = |needle: &str, name: &str| at(text, needle) + at(needle, name);
    let hover = |offset: TextSize| {
        Typecheck::hover(&program, &analysis, file, offset)
            .unwrap()
            .contents
    };
    let shown = hover(in_by("by self.inner.repeat", "self"));
    assert!(shown.contains("self: Wrapper"), "{shown}");
    // The same as at a call that is written out.
    for (by, call, name) in [
        ("by self.inner.repeat", "w.inner.repeat(2)", "repeat"),
        ("by length", "length(\"a\")", "length"),
        ("by self.inner.query", "self.inner.query(sql)", "query"),
    ] {
        assert_eq!(hover(in_by(by, name)), hover(in_by(call, name)), "{by}");
    }
    // The capability is named by the field that holds it (`[lsp.hover]`).
    assert_eq!(
        hover(in_by("by self.inner.query", "query")),
        "```emela\nfn(String) -> Int uses { inner }\n```"
    );

    let goes_to = |offset: TextSize, declaration: &str| {
        let target = Typecheck::definition(&program, &analysis, file, offset).unwrap();
        assert_eq!(
            target.range.start(),
            at(text, declaration) + TextSize::of("fn "),
            "{declaration}"
        );
    };
    goes_to(in_by("by self.inner.repeat", "repeat"), "fn repeat(");
    goes_to(in_by("by length", "length"), "fn length(");
    goes_to(in_by("by self.inner.query", "query"), "fn query(sql");

    let labels: Vec<String> =
        Typecheck::complete(&program, &analysis, file, in_by("by length", "length"))
            .into_iter()
            .map(|c| c.label)
            .collect();
    assert!(labels.iter().any(|l| l == "length"), "{labels:?}");
    assert!(!labels.iter().any(|l| l == "sql"), "{labels:?}");

    // The only parameter without a type that is written: that of the handler without `by`.
    let range = TextRange::up_to(TextSize::of(text));
    let hints: Vec<(TextSize, String)> = Typecheck::inlay_hints(&program, &analysis, file, range)
        .into_iter()
        .filter(|h| h.label.starts_with(": "))
        .map(|h| (h.offset, h.label))
        .collect();
    let written = at(text, "query(sql) {") + TextSize::of("query(sql");
    assert_eq!(hints, [(written, ": String".to_owned())]);
}

/// At a handler item the inferred type argument can carry a capability
/// inside a tuple. Hover uses the init label even when the field has a
/// different name (`[lsp.hover]`).
#[test]
fn generic_handler_hover_uses_the_init_label() {
    let text = r#"effect Store {
  fn size() -> Int
}

effect Read[A] {
  fn get() -> A
}

handler Memo[A](payload: A): Read[A] {
  init(seed: A) { Self(payload: seed) }
  fn get() { self.payload }
}

fn f(db: use Store) {
  with first = Memo(seed: (1, db)) { 0 }
  with second = Memo(seed: (1, 2)) { 0 }
}
"#;
    let path = "/app/src/main.emel";
    let (analysis, program) = checked(&[("/app/Pome.toml", ""), (path, text)]);
    assert!(
        !analysis.has_errors(),
        "{}",
        emela_driver::render(&analysis.diagnostics, &analysis.sources, false)
    );
    let file = analysis.sources.file_id(Path::new(path)).unwrap();
    for (needle, expected) in [
        ("Memo(seed: (1, db)", Some("uses { seed }")),
        ("Memo(seed: (1, 2)", None),
    ] {
        let hover = Typecheck::hover(&program, &analysis, file, at(text, needle)).unwrap();
        let uses = hover
            .contents
            .lines()
            .find(|line| line.starts_with("uses "));
        assert_eq!(uses, expected, "{}", hover.contents);
    }
}

/// In the bodies of a handler, the hover names a capability of a field by the field, after the type
/// parameters of the handler, also in `release` and in an inner handler (`[lsp.hover]`).
#[test]
fn capabilities_of_fields_are_named_in_handler_bodies() {
    let text = "effect Repo[K, V] {\n  fn query(key: K) -> V\n  handler Cursor(rows: use Rows[V]): Rows[V]\n}\n\neffect Rows[V] {\n  fn next(n: Int) -> V\n}\n\neffect Sink {\n  fn put(n: Int) -> ()\n}\n\nhandler Both[K, V](first: use Repo[K, V], sink: use Sink): Repo[K, V] {\n  init(given: use Repo[K, V], sink: use Sink) { Self(first: given, sink:) }\n  release { self.sink.put(1) }\n  fn query(key) { self.first.query(key) }\n\n  handler Cursor(rows: use Rows[V]): Rows[V] {\n    init(rows: use Rows[V]) { Self(rows:) }\n    fn next by self.rows.next\n  }\n}\n";
    let (analysis, program) = checked(&[("/app/Pome.toml", ""), ("/app/src/main.emel", text)]);
    assert!(
        analysis.diagnostics.is_empty(),
        "{}",
        emela_driver::render(&analysis.diagnostics, &analysis.sources, false)
    );
    let file = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    for (needle, name, shown) in [
        ("self.first.query", "query", "fn(K) -> V uses { first }"),
        ("self.sink.put", "put", "fn(Int) -> () uses { sink }"),
        ("self.rows.next", "next", "fn(Int) -> V uses { rows }"),
    ] {
        let offset = at(text, needle) + at(needle, name);
        assert_eq!(
            Typecheck::hover(&program, &analysis, file, offset)
                .unwrap()
                .contents,
            format!("```emela\n{shown}\n```")
        );
    }
}

/// `[lsp.navigation]`: the tags of an element are references of the fn, and the name of an attribute
/// is one of the parameter. What markup implies (`text`, `children`) is no reference. An attribute
/// without a value names a variable too, and is written out when one of the two is renamed.
#[test]
fn markup_in_ide_queries() {
    let html = "\
pub fn text(s: String) -> String { s }

pub fn box(size: fn() -> Int, children: List[fn() -> String]) -> String { \"#{size()}\" }
";
    let main = "\
import Html.{box, text}

fn page(size: Int) -> String {
  <box size>
    in #{size}
    <box size={size + 1}></box>
  </box>
}

fn main() {}
";
    let (analysis, program) = checked(&[
        ("/app/Pome.toml", "[experimental]\nmarkup = true\n"),
        ("/app/src/html.emel", html),
        ("/app/src/main.emelx", main),
    ]);
    let file = |name: &str| {
        let (_, data) = (analysis.modules.iter())
            .find(|(_, m)| m.file.ends_with(name))
            .unwrap();
        analysis.sources.file_id(&data.file).unwrap()
    };
    let (html_file, main_file) = (file("html.emel"), file("main.emelx"));
    // (needle, how far into it) in `main`.
    let place = |needle: &str, skip: u32| at(main, needle) + TextSize::new(skip);
    let define = |offset| {
        let to = Typecheck::definition(&program, &analysis, main_file, offset).unwrap();
        (to.file, to.range.start())
    };
    let fn_box = (html_file, at(html, "box"));
    let param_size = (html_file, at(html, "size"));
    assert_eq!(define(place("<box size>", 1)), fn_box);
    assert_eq!(define(place("</box>\n}", 2)), fn_box);
    assert_eq!(define(place("size={", 0)), param_size);
    assert_eq!(define(place("<box size>", 5)), param_size);
    assert_eq!(
        define(place("size + 1", 0)),
        (main_file, at(main, "size: Int"))
    );

    let references = |file, offset| {
        let found = Typecheck::references(&program, &analysis, file, offset, false);
        let in_main = |t: &NavTarget| {
            assert_eq!(
                t.file,
                if t.file == html_file {
                    html_file
                } else {
                    main_file
                }
            );
            (t.file == main_file).then(|| u32::from(t.range.start()))
        };
        found.iter().filter_map(in_main).collect::<Vec<_>>()
    };
    let start = |needle: &str, skip: u32| u32::from(place(needle, skip));
    assert_eq!(
        references(html_file, at(html, "box")),
        [
            start("{box, text}", 1),
            start("<box size>", 1),
            start("<box size={", 1),
            start("</box>", 2),
            start("</box>\n}", 2),
        ]
    );
    assert_eq!(
        references(html_file, at(html, "size")),
        [start("<box size>", 5), start("size={", 0)]
    );
    assert_eq!(references(html_file, at(html, "text")), [start("text}", 0)]);

    let renamed = |file, offset, to: &str| {
        let edits = Typecheck::rename(&program, &analysis, file, offset, to).unwrap();
        let mut out = main.to_owned();
        for (target, text) in edits.iter().rev().filter(|(t, _)| t.file == main_file) {
            out.replace_range(std::ops::Range::<usize>::from(target.range), text);
        }
        out
    };
    assert_eq!(
        renamed(html_file, at(html, "size"), "width"),
        main.replace("<box size>", "<box width={size}>")
            .replace("size={", "width={")
    );
    assert_eq!(
        renamed(main_file, at(main, "size: Int"), "n"),
        main.replace("size: Int", "n: Int")
            .replace("<box size>", "<box size={n}>")
            .replace("#{size}", "#{n}")
            .replace("size + 1", "n + 1")
    );
    let tags = renamed(main_file, place("</box>\n}", 2), "frame");
    assert_eq!(tags, main.replace("box", "frame"));
}

/// The same for a tag that names a local fn, and hover on the name of an attribute.
#[test]
fn a_local_fn_as_a_tag() {
    let main = "\
fn page() -> Int {
  fn box(size: fn() -> Int) -> Int { size() }
  size = 1
  <box size />
}

fn main() {}
";
    let (analysis, program) = checked(&[
        ("/app/Pome.toml", "[experimental]\nmarkup = true\n"),
        ("/app/src/main.emelx", main),
    ]);
    let (_, data) = analysis
        .modules
        .iter()
        .find(|(_, m)| m.file.ends_with("main.emelx"))
        .unwrap();
    let file = analysis.sources.file_id(&data.file).unwrap();
    let renamed = |needle: &str, to: &str| {
        let edits = Typecheck::rename(&program, &analysis, file, at(main, needle), to).unwrap();
        let mut out = main.to_owned();
        for (target, text) in edits.iter().rev() {
            out.replace_range(std::ops::Range::<usize>::from(target.range), text);
        }
        out
    };
    assert_eq!(
        renamed("size = 1", "n"),
        main.replace("size = 1", "n = 1")
            .replace("<box size", "<box size={n}")
    );
    assert_eq!(
        renamed("size: fn", "width"),
        main.replace("size: fn", "width: fn")
            .replace("size()", "width()")
            .replace("<box size", "<box width={size}")
    );
    for skip in [0, 2] {
        let offset = at(main, "size />") + TextSize::new(skip);
        let hover = Typecheck::hover(&program, &analysis, file, offset).unwrap();
        assert_eq!(hover.contents, "```emela\nsize: fn() -> Int\n```");
    }
}
