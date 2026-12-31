//! Code actions use the current snapshot, not client-supplied diagnostics.

use std::path::Path;

use emela_driver::{
    Analysis, CodeAction, CodeActionKind, FileId, Frontend, Input, MemoryFiles, TypedProgram,
    check_with_all_std, code,
};
use line_index::{TextRange, TextSize};

type Typecheck = emela_driver::Typecheck;

fn checked(text: &str, extra: &[(&str, &str)]) -> (Analysis, TypedProgram, FileId) {
    checked_at("/app/src/main.emel", text, extra)
}

fn checked_at(path: &str, text: &str, extra: &[(&str, &str)]) -> (Analysis, TypedProgram, FileId) {
    let mut files = vec![(path, text)];
    if extra.iter().all(|(path, _)| *path != "/app/Pome.toml") {
        files.push(("/app/Pome.toml", ""));
    }
    files.extend_from_slice(extra);
    let fs = MemoryFiles::new(files);
    let input = Input::resolve(&fs, Path::new("/app")).unwrap();
    let (mut analysis, program) = check_with_all_std(&fs, &input, &mut Typecheck::default());
    // Some programs keep the deprecated forms of a handler, which are accepted until 0.31.
    (analysis.diagnostics).retain(|d| !matches!(d.code, Some("W4003" | "W4004" | "W4005")));
    let file = analysis.sources.file_id(Path::new(path)).unwrap();
    (analysis, program.unwrap(), file)
}

fn actions(
    text: &str,
    needle: &str,
    extra: &[(&str, &str)],
    kind: CodeActionKind,
) -> Vec<CodeAction> {
    let (analysis, program, file) = checked(text, extra);
    let at = TextSize::try_from(text.find(needle).unwrap()).unwrap();
    Typecheck::code_actions(&program, &analysis, file, TextRange::empty(at))
        .into_iter()
        .filter(|a| a.kind == kind)
        .collect()
}

fn fixes(text: &str, needle: &str, extra: &[(&str, &str)]) -> Vec<CodeAction> {
    actions(text, needle, extra, CodeActionKind::QuickFix)
}

fn refactors(text: &str, needle: &str) -> Vec<CodeAction> {
    actions(text, needle, &[], CodeActionKind::RefactorRewrite)
}

fn apply(text: &str, action: &CodeAction) -> String {
    let mut edits = action.edits.clone();
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start()));
    let mut result = text.to_owned();
    for (range, inserted) in edits {
        result.replace_range(std::ops::Range::<usize>::from(range), &inserted);
    }
    result
}

fn assert_clean(text: &str, extra: &[(&str, &str)]) {
    let (analysis, _, _) = checked(text, extra);
    assert!(
        !analysis.has_errors(),
        "{}",
        emela_driver::render(&analysis.diagnostics, &analysis.sources, false)
    );
}

#[test]
fn match_arms_follow_coverage_including_guards_and_nested_patterns() {
    let text = "enum Shape { Circle(Int), Rect(Int, Int), Empty }\nfn area(s: Shape) -> Int {\n  s match {\n    Circle(_) where False -> 1\n    Rect(_, _) -> 2\n  }\n}\n";
    let actions = fixes(text, "s match", &[]);
    assert_eq!(actions.len(), 1);
    assert_eq!(
        actions[0].diagnostics[0].code,
        Some(code::NON_EXHAUSTIVE_MATCH)
    );
    assert_eq!(
        actions[0].edits[0].1,
        "\n    Circle(_) -> todo()\n    Empty -> todo()"
    );
    assert_clean(&apply(text, &actions[0]), &[]);

    let text = "fn f(x: Option[Option[Int]]) -> Int { x match { Some(Some(_)) -> 1 } }\n";
    let actions = fixes(text, "x match", &[]);
    assert_eq!(actions.len(), 1);
    assert!(actions[0].edits[0].1.contains("Some(None) -> todo()"));
    assert_clean(&apply(text, &actions[0]), &[]);
}

#[test]
fn qualified_witnesses_and_trailing_comments() {
    let extra = [("/app/src/colors.emel", "pub enum Color { Red, Blue }\n")];
    let text = "import Colors\nfn f(x: Colors.Color) -> Int {\n  x match {\n    Colors.Red -> 1 # keep this comment\n  }\n}\n";
    let actions = fixes(text, "x match", &extra);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].edits[0].1, "\n    Colors.Blue -> todo()");
    let edited = apply(text, &actions[0]);
    assert!(edited.contains("Colors.Red -> 1 # keep this comment\n    Colors.Blue"));
    assert_clean(&edited, &extra);

    let text = text.replace('\n', "\r\n");
    let actions = fixes(&text, "x match", &extra);
    assert!(actions[0].edits[0].1.starts_with("\r\n"));
    assert_clean(&apply(&text, &actions[0]), &extra);
}

/// Outside its module, the constructors of an opaque type cannot be written, so the arm inserted for
/// the missing ones has `_` in their place (`[fn.match]`).
#[test]
fn missing_arms_of_an_opaque_type_have_a_wildcard() {
    let extra = [(
        "/app/src/colors.emel",
        "pub opaque enum Color { Red, Green, Blue }\npub const RED: Color = Red\n",
    )];
    let text = "import Colors.{Color, RED}\nfn f(x: Option[Color]) -> Int {\n  x match {\n    Some(RED) -> 1\n  }\n}\n";
    let actions = fixes(text, "x match", &extra);
    assert_eq!(actions.len(), 1);
    assert_eq!(
        actions[0].edits[0].1,
        "\n    Some(_) -> todo()\n    None -> todo()"
    );
    assert_clean(&apply(text, &actions[0]), &extra);
}

/// A pattern cannot name a handler (E4015, `[effect.handler]`), so the arms inserted for a match on
/// its value have `_` in its place, also inside a tuple, a constructor or a list. They bring no
/// E4015 of their own, make the match exhaustive, and none is redundant. The constructors of other
/// types stay.
#[test]
fn missing_arms_do_not_name_a_handler() {
    // The scrutinee, the arms written, the number of handler names in them, and the arms inserted.
    let cases: [(&str, &str, usize, &[&str]); 8] = [
        ("self", "", 0, &["_"]),
        ("(self, True)", "(_, True) -> 1", 0, &["(_, False)"]),
        ("self", "Counter(1, _) -> 1", 1, &["_"]),
        ("self", "Counter(1, Some(2)) -> 1", 1, &["_"]),
        (
            "(self, True)",
            "(Counter(1, _), True) -> 1",
            1,
            &["(_, False)", "(_, _)"],
        ),
        (
            "(True, self)",
            "(True, Counter(1, _)) -> 1\n      (False, Counter(_, None)) -> 2",
            2,
            &["(False, _)", "(True, _)"],
        ),
        (
            "Some(self)",
            "Some(Counter(1, _)) -> 1",
            1,
            &["Some(_)", "None"],
        ),
        (
            "[self]",
            "[Counter(1, _)] -> 1",
            1,
            &["[_]", "[]", "[_, _, ..]"],
        ),
    ];
    for (scrutinee, written, names, inserted) in cases {
        let text = format!(
            "effect Counts {{\n  fn get() -> Int\n}}\n\nhandler Counter(n: Int, o: Option[Int]): Counts {{\n  init {{ Self(n: 0, o: None) }}\n\n  fn get() {{\n    {scrutinee} match {{\n      {written}\n    }}\n  }}\n}}\n"
        );
        let actions = fixes(&text, &format!("{scrutinee} match"), &[]);
        assert_eq!(actions.len(), 1, "{text}");
        assert_eq!(
            actions[0].edits[0]
                .1
                .trim()
                .lines()
                .map(str::trim)
                .collect::<Vec<_>>(),
            inserted
                .iter()
                .map(|p| format!("{p} -> todo()"))
                .collect::<Vec<_>>(),
            "{text}"
        );
        // What is left is reported for the names that were written.
        let (analysis, _, _) = checked(&apply(&text, &actions[0]), &[]);
        let codes: Vec<_> = analysis.diagnostics.iter().map(|d| d.code).collect();
        assert_eq!(
            codes,
            vec![Some(code::HANDLER_NAME_PATTERN); names],
            "{text}"
        );
    }
}

/// The arms inserted for a match on consts of an opaque type make it exhaustive, and none of them is
/// redundant: two constructors that cannot be written do not get an arm each, and a type with more
/// than 64 of them leaves no other arm out.
#[test]
fn inserted_arms_of_an_opaque_type_do_not_overlap() {
    let shades = (1..=64).map(|i| format!("Shade{i}")).collect::<Vec<_>>();
    let color = format!(
        "pub opaque enum Color {{ Red, Green, {} }}\npub const RED: Color = Red\npub const GREEN: Color = Green\n",
        shades.join(", ")
    );
    let extra = [("/app/src/colors.emel", color.as_str())];
    let cases = [
        (
            "Option[Color]",
            "Some(RED) -> 1",
            "\n    Some(_) -> todo()\n    None -> todo()",
        ),
        (
            "(Color, Bool)",
            "(RED, True) -> 1\n    (GREEN, False) -> 2",
            "\n    (_, False) -> todo()\n    (_, True) -> todo()",
        ),
    ];
    for (ty, arms, inserted) in cases {
        let text = format!(
            "import Colors.{{Color, GREEN, RED}}\nfn f(x: {ty}) -> Int {{\n  x match {{\n    {arms}\n  }}\n}}\nconst USED: Color = GREEN\n"
        );
        let actions = fixes(&text, "x match", &extra);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].edits[0].1, inserted);
        let (analysis, _, _) = checked(&apply(&text, &actions[0]), &extra);
        assert!(
            analysis.diagnostics.is_empty(),
            "{:?}",
            analysis.diagnostics
        );
    }
}

#[test]
fn witness_limit_and_ambiguous_constructor_names_use_a_fallback() {
    let cases = (0..70)
        .map(|i| format!("Case{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let text = format!("enum Many {{ {cases} }}\nfn f(x: Many) -> Int {{ x match {{}} }}\n");
    let actions = fixes(&text, "x match", &[]);
    assert_eq!(actions.len(), 1);
    assert!(actions[0].edits[0].1.contains("_ -> todo()"));
    assert_clean(&apply(&text, &actions[0]), &[]);

    let extra = [
        ("/app/src/colors.emel", "pub enum Color { Red, Blue }\n"),
        ("/app/src/shades.emel", "pub enum Shade { Blue, Dark }\n"),
    ];
    let text = "import Colors\nimport Shades\nfn f(x: (Colors.Color, Shades.Shade)) -> Int { x match { (Colors.Red, Shades.Dark) -> 1 } }\n";
    let actions = fixes(text, "x match", &extra);
    assert_eq!(actions.len(), 1);
    assert!(actions[0].edits[0].1.contains("_ -> todo()"));
    assert_clean(&apply(text, &actions[0]), &extra);

    // For both reasons, one is enough.
    let text = format!(
        "enum Many {{ {cases} }}\nenum Other {{ Case1, Plain }}\nfn f(x: (Many, Other)) -> Int {{ x match {{ (Case0, Plain) -> 1 }} }}\n"
    );
    let actions = fixes(&text, "x match", &[]);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].edits[0].1.matches("_ -> todo()").count(), 1);
}

#[test]
fn empty_match_and_catch_all() {
    let text = "enum Color { Red, Blue }\nfn f(x: Color) -> Int { x match {} }\n";
    let actions = fixes(text, "x match", &[]);
    assert_eq!(actions.len(), 1);
    assert_clean(&apply(text, &actions[0]), &[]);
    assert!(fixes("fn f(x: Int) -> Int { x match { _ -> 1 } }", "x match", &[]).is_empty());
}

#[test]
fn impl_stubs_omit_types_and_default_methods() {
    let text = "type User(id: Int)\ntrait Show {\n  fn show(self) -> String\n  fn merge(self, other: Self) -> Self\n  fn default(self) -> Int { 1 }\n}\nimpl User: Show {}\n";
    let (analysis, _, _) = checked(text, &[]);
    assert_eq!(analysis.error_count(), 1);
    assert_eq!(
        analysis
            .diagnostics
            .iter()
            .find(|d| d.code == Some(code::INCOMPLETE_IMPL))
            .unwrap()
            .message,
        "incomplete impl: missing methods `show`, `merge`"
    );
    assert!(refactors(text, "impl User: Show").is_empty());
    let actions = fixes(text, "impl User: Show", &[]);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].diagnostics[0].code, Some(code::INCOMPLETE_IMPL));
    let edited = apply(text, &actions[0]);
    assert!(edited.contains("fn show(self) { todo() }"));
    assert!(edited.contains("fn merge(self, other) { todo() }"));
    assert_clean(&edited, &[]);
    assert!(fixes(&edited, "impl User: Show", &[]).is_empty());

    let text = text.replace(
        "impl User: Show {}",
        "impl User: Show {\n  fn show(self) { \"user\" }\n}",
    );
    let actions = fixes(&text, "impl User: Show", &[]);
    assert_eq!(actions.len(), 1);
    assert_eq!(
        actions[0].edits[0].1,
        "\n  fn merge(self, other) { todo() }"
    );
    assert_clean(&apply(&text, &actions[0]), &[]);
}

#[test]
fn impl_quickfixes_follow_diagnostic_ranges_and_missing_non_default_methods() {
    let text = "type User(id: Int)\ntrait Show {\n  fn show(self) -> String\n  fn merge(self, other: Self) -> Self\n}\nimpl User: Show {\n  fn show(self) { \"user\" }\n}\nimpl Int: Show {}\n";
    let (analysis, program, file) = checked(text, &[]);
    assert_eq!(analysis.error_count(), 2);
    let start = text.find("impl User: Show").unwrap();
    let open = start + text[start..].find('{').unwrap();
    let close = open + text[open..].find("\n}\nimpl").unwrap() + 1;
    for at in [start, start + 5, open - 2] {
        let at = TextSize::try_from(at).unwrap();
        let actions = Typecheck::code_actions(&program, &analysis, file, TextRange::empty(at));
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].kind, CodeActionKind::QuickFix);
        assert_eq!(actions[0].diagnostics[0].code, Some(code::INCOMPLETE_IMPL));
        assert_eq!(
            actions[0].edits[0].1,
            "\n  fn merge(self, other) { todo() }"
        );
    }
    let header_range = TextRange::new(
        TextSize::try_from(start + 5).unwrap(),
        TextSize::try_from(open).unwrap(),
    );
    assert_eq!(
        Typecheck::code_actions(&program, &analysis, file, header_range).len(),
        1
    );
    for at in [
        open - 1,
        open,
        open + 1,
        text.find("fn show(self) { \"user\"").unwrap(),
        close,
    ] {
        let at = TextSize::try_from(at).unwrap();
        assert!(
            Typecheck::code_actions(&program, &analysis, file, TextRange::empty(at)).is_empty()
        );
    }
    let body_range = TextRange::new(
        TextSize::try_from(open).unwrap(),
        TextSize::try_from(close + 1).unwrap(),
    );
    assert!(Typecheck::code_actions(&program, &analysis, file, body_range).is_empty());
    let end = TextSize::try_from(close + 1).unwrap();
    assert!(Typecheck::code_actions(&program, &analysis, file, TextRange::empty(end)).is_empty());
    let all = TextRange::up_to(TextSize::try_from(text.len()).unwrap());
    let actions = Typecheck::code_actions(&program, &analysis, file, all);
    assert_eq!(actions.len(), 2);
    assert!(actions[1].edits[0].1.contains("fn show(self) { todo() }"));
    assert!(
        actions[1].edits[0]
            .1
            .contains("fn merge(self, other) { todo() }")
    );
    assert_clean(
        "trait Show { fn show(self) -> String { \"ok\" } }\nimpl Int: Show {}\n",
        &[],
    );
    assert!(
        refactors(
            "trait Show { fn show(self) -> String { \"ok\" } }\nimpl Int: Show {}\n",
            "impl Int: Show"
        )
        .is_empty()
    );
}

#[test]
fn adds_module_and_effect_imports() {
    let extra = [("/app/src/out.emel", "pub fn print(s: String) -> () {}\n")];
    let text = "fn f() -> () { Out.print(\"hi\") }\n";
    let actions = fixes(text, "Out.print", &extra);
    let action = actions.iter().find(|a| a.title == "Import `Out`").unwrap();
    assert_eq!(action.edits[0].1, "import Out\n");
    assert_clean(&apply(text, action), &extra);

    let text = "fn f() {\n  console <- Console\n  console.print_line(\"hi\")\n}\n";
    let actions = fixes(text, "Console", &[]);
    let action = actions
        .iter()
        .find(|a| a.title == "Import `Std.Console.{Console}`")
        .unwrap();
    assert_clean(&apply(text, action), &[]);

    let extra = [("/app/src/log.emel", "pub effect Log { fn log() -> () }\n")];
    let text = "fn f() -> () {\n  log <- Log\n  log.log()\n}\n";
    let actions = fixes(text, "Log", &extra);
    let action = actions
        .iter()
        .find(|a| a.title == "Import `Log.{Log}`")
        .unwrap();
    assert_clean(&apply(text, action), &extra);
}

#[test]
fn extends_written_annotations_without_losing_existing_members() {
    let text = "error Alpha\nerror Beta\nfn f() -> () fails Alpha uses {} { fail Beta }\n";
    let actions = fixes(text, "fail Beta", &[]);
    assert_eq!(actions.len(), 1);
    assert!(actions[0].edits[0].1.contains("fails Alpha | Beta"));
    assert_clean(&apply(text, &actions[0]), &[]);

    let text = "error Beta\nfn f() -> () uses {} { fail Beta }\n";
    let actions = fixes(text, "fail Beta", &[]);
    assert_eq!(actions.len(), 1);
    assert_clean(&apply(text, &actions[0]), &[]);

    let text = "effect Log { fn log() -> () }\neffect Clock { fn now() -> Int }\nfn f() -> Int uses { Log } {\n  clock <- Clock\n  clock.now()\n}\n";
    let actions = fixes(text, "clock.now()", &[]);
    assert_eq!(actions.len(), 1);
    assert!(actions[0].edits[0].1.contains("Log"));
    assert!(actions[0].edits[0].1.contains("Clock"));
    assert_clean(&apply(text, &actions[0]), &[]);
}

/// E3201 and E4301 in the body of a local fn or of a loop expression are about its own clauses, not
/// those of the fn around it (`[fn.local]`, `[fn.loop]`, issue #1420).
#[test]
fn extends_the_clauses_of_local_fns_and_loops() {
    let head = "import Std.Seq\n\nerror Bad\nerror Other\neffect Log { fn log() -> () }\neffect Clock { fn now() -> Int }\ntype Pt(x: Int)\n";
    for (body, needle, header, clause) in [
        // Whatever the fn around it declares.
        (
            "fn f() -> Int fails Other {\n  fn go() -> Int { fail Bad }\n  _ = go\n  fail Other\n}\n",
            "fail Bad",
            "fn go() -> Int",
            "fails Bad",
        ),
        (
            "fn f() {\n  fn go(n: Int) -> Int fails Other { if n > 0 { fail Other } else { fail Bad } }\n  _ = go\n}\n",
            "fail Bad",
            "fn go(n: Int) -> Int",
            "fails Other | Bad",
        ),
        // The function passed to `go` brings its own errors, which no clause names.
        (
            "fn f() {\n  fn go(g: fn() -> Int) -> Int { if g() == 0 { fail Bad } else { 1 } }\n  _ = go\n}\n",
            "fail Bad",
            "fn go(g: fn() -> Int) -> Int",
            "fails Bad",
        ),
        // Also where a call gives them.
        (
            "fn other() -> Int fails Other { fail Other }\nfn f() -> Int fails Other {\n  fn go(g: fn() -> Int) -> Int { if True { fail Bad } else { g() } }\n  go(other) escape { Bad -> 0 }\n}\n",
            "fail Bad",
            "fn go(g: fn() -> Int) -> Int",
            "fails Bad",
        ),
        // Between the return type and the `uses` clause.
        (
            "fn f() {\n  fn go() -> Int uses {} { fail Bad }\n  _ = go\n}\n",
            "fail Bad",
            "fn go() -> Int",
            "fails Bad",
        ),
        (
            "fn f() {\n  fn go(log: use Log) -> Int uses {} {\n    clock <- Clock\n    log.log()\n    clock.now()\n  }\n  _ = go\n}\n",
            "clock.now()",
            "fn go(log: use Log) -> Int",
            "uses { Clock }",
        ),
        // In a method, which has no clauses to write.
        (
            "impl Pt: Show {\n  fn show(self) {\n    fn go() -> Int { fail Bad }\n    _ = go\n    \"\"\n  }\n}\n",
            "fail Bad",
            "fn go() -> Int",
            "fails Bad",
        ),
        // A `break` leaves the loop expression as an error that no clause names.
        (
            "fn f() -> () fails Bad {\n  for x <- Seq.from_list([1]) {\n    loop go(n: x) -> () {\n      if n == 0 { fail Bad } else { if n == 1 { break } else { go(n - 1) } }\n    }\n  }\n}\n",
            "fail Bad }",
            "loop go(n: x) -> ()",
            "fails Bad",
        ),
        // The initial values of a loop expression are outside it.
        (
            "fn bad() -> Int fails Bad { fail Bad }\nfn f() -> Int {\n  loop go(n: bad()) -> Int { if n == 0 { 1 } else { go(n - 1) } }\n}\n",
            "bad()) ->",
            "fn f() -> Int",
            "fails Bad",
        ),
    ] {
        let text = format!("{head}{body}");
        let found = fixes(&text, needle, &[]);
        assert_eq!(found.len(), 1, "{body}");
        assert_eq!(
            found[0].title,
            format!(
                "Add missing {}: `{clause}`",
                clause.split(' ').next().unwrap()
            )
        );
        let edited = apply(&text, &found[0]);
        assert!(edited.contains(&format!("{header} {clause}")), "{edited}");
        assert_clean(&edited, &[]);
    }
}

/// What a clause says stays as it is written: the type parameters of an impl or a handler, and the
/// comments.
#[test]
fn keeps_what_the_clause_says() {
    let head =
        "effect Get[T] { fn get() -> T }\neffect Log { fn log() -> () }\ntype Box[A](value: A)\n";
    let method = "impl Box[A]: Show {
  fn show(self) {
    fn go() -> A <uses> {
      g <- Get[A]
      _ = dbg(1)
      g.get()
    }
    _ = go
    \"\"
  }
}
";
    let operation = "handler Kept[A](value: A): Get[A] {
  init(value: A) { Self(value:) }

  fn get() {
    fn go() -> A <uses> {
      g <- Get[A]
      _ = dbg(1)
      g.get()
    }
    _ = go
    self.value
  }
}
";
    let top = "fn go() -> Int <uses> { dbg(1) }\n";
    let local = "fn f() {\n  fn go() -> Int <uses> { dbg(1) }\n  _ = go\n}\n";
    for (around, clause, expected) in [
        (method, "uses { Get[A] }", "uses { Get[A], Io }"),
        (method, "uses { Io }", "uses { Io, Get[A] }"),
        (method, "uses {}", "uses { Get[A], Io }"),
        (operation, "uses { Get[A] }", "uses { Get[A], Io }"),
        (operation, "uses { Io }", "uses { Io, Get[A] }"),
        (top, "uses Log", "uses { Log, Io }"),
        (
            top,
            "uses { Log, # keep this\n}",
            "uses { Log, Io, # keep this\n}",
        ),
        (
            local,
            "uses { Log, # keep this\n  }",
            "uses { Log, Io, # keep this\n  }",
        ),
        (top, "uses {\n  # nothing\n}", "uses { Io\n  # nothing\n}"),
    ] {
        let program = |clause: &str| format!("{head}{}", around.replace("<uses>", clause));
        let text = program(clause);
        let needle = if clause.contains("Io") {
            "g.get()"
        } else {
            "dbg(1)"
        };
        let found = fixes(&text, needle, &[]);
        assert_eq!(found.len(), 1, "{text}");
        let edited = apply(&text, &found[0]);
        assert_eq!(edited, program(expected));
        assert_clean(&edited, &[]);
        // The title has the clause on one line, without its comments.
        let elements = expected.split_whitespace().take_while(|w| *w != "#");
        let title = elements.collect::<Vec<_>>().join(" ");
        let title = title.trim_end_matches(',').trim_end_matches(" }");
        assert_eq!(found[0].title, format!("Add missing uses: `{title} }}`"));
    }
}

/// The clause of a local fn cannot name a capability that the fn captures, nor what a parameter of
/// the fn around it fails with: no quick fix.
#[test]
fn no_fix_for_what_a_local_fn_cannot_declare() {
    let head = "error Bad\neffect Log { fn log() -> () }\neffect Clock { fn now() -> Int }\n";
    let text = format!(
        "{head}fn f(log: use Log) -> Int uses {{ Clock }} {{\n  fn go() -> Int uses {{}} {{\n    clock <- Clock\n    log.log()\n    clock.now()\n  }}\n  go()\n}}\n"
    );
    assert!(fixes(&text, "log.log()", &[]).is_empty());
    assert_eq!(
        fixes(&text, "clock.now()", &[])[0].title,
        "Add missing uses: `uses { Clock }`"
    );
    let text = format!(
        "{head}fn f(g: fn() -> Int) -> Int {{\n  fn go() -> Int {{ if g() == 0 {{ fail Bad }} else {{ 1 }} }}\n  go()\n}}\n"
    );
    assert!(fixes(&text, "g() ==", &[]).is_empty());
    assert_eq!(
        fixes(&text, "fail Bad", &[])[0].title,
        "Add missing fails: `fails Bad`"
    );
}

/// A function value whose E does not fit the expected function type has the code of an error not
/// declared in `fails` (E3201, `[diag.list]`), but no clause to extend: no quick fix.
#[test]
fn no_fix_for_the_error_set_of_a_function_value() {
    let text = "error Timeout\nfn run(f: fn() -> Int fails {}) -> Int { f() }\nfn g() -> Int fails Timeout { run(|| fail Timeout) }\n";
    let (analysis, _, _) = checked(text, &[]);
    assert!(
        analysis
            .diagnostics
            .iter()
            .any(|d| d.code == Some(code::UNDECLARED_ERRORS)
                && d.message.starts_with("error set mismatch")),
        "{:?}",
        analysis.diagnostics
    );
    assert!(fixes(text, "|| fail", &[]).is_empty());
}

/// The E and R of a default value are empty whatever its fn declares (Experimental
/// `default-arguments`, `[fn.args]`): no quick fix extends the clauses of the fn.
#[test]
fn no_fix_for_the_errors_and_effects_of_a_default_value() {
    let manifest = [(
        "/app/Pome.toml",
        "[experimental]\ndefault-arguments = true\n",
    )];
    let text = "error Bad\neffect Log { fn log() -> Int }\nfn f(x: Int = { fail Bad }) -> Int { x }\nfn g(x: Int = {\n  log <- Log\n  log.log()\n}) -> Int { x }\n";
    assert!(fixes(text, "fail Bad", &manifest).is_empty());
    assert!(fixes(text, "log <- Log", &manifest).is_empty());
    assert!(fixes(text, "log.log()", &manifest).is_empty());
}

#[test]
fn effect_fixes_do_not_propagate_from_main_tests_or_constants() {
    let text = "effect Log { fn log() -> () }\nfn main() -> () {\n  log <- Log\n  log.log()\n}\n";
    assert!(fixes(text, "log.log()", &[]).is_empty());
    let text = "effect Log { fn log() -> () }\n@test fn test_log() -> () {\n  log <- Log\n  log.log()\n}\n";
    assert!(fixes(text, "log.log()", &[]).is_empty());
    let text = "effect Log { fn log() -> () }\nconst X = {\n  log <- Log\n  log.log()\n}\n";
    assert!(fixes(text, "log.log()", &[]).is_empty());
}

/// An import goes on a line of its own after that of the last import, past a comment there, and the
/// lines end as those of the file do (issue #1420).
#[test]
fn imports_follow_the_line_of_the_last_import() {
    let body = "\nfn f() { Duration.milliseconds(1) }\n";
    for (head, expected) in [
        ("", "import Std.Duration\n"),
        ("import Std.Set\n", "import Std.Set\nimport Std.Duration\n"),
        (
            "import Std.Set # sets\n",
            "import Std.Set # sets\nimport Std.Duration\n",
        ),
        (
            "import Std.State.{\n  State, # a cell\n} # state\n",
            "import Std.State.{\n  State, # a cell\n} # state\nimport Std.Duration\n",
        ),
    ] {
        for newline in ["\n", "\r\n"] {
            let lines = |text: &str| text.replace('\n', newline);
            let text = lines(&format!("{head}{body}"));
            let found = fixes(&text, "Duration.", &[]);
            let action = found
                .iter()
                .find(|a| a.title == "Import `Std.Duration`")
                .unwrap();
            let edited = apply(&text, action);
            assert_eq!(edited, lines(&format!("{expected}{body}")));
            assert_clean(&edited, &[]);
        }
    }
}

/// The name of an argument written without its value is its label too, which stays: the value is
/// written after it (issue #1420).
#[test]
fn misspelled_punned_arguments_keep_their_labels() {
    for (text, needle, from, to) in [
        (
            "type User(name: String)\nfn f(nme: String) { User(name:) }\n",
            "name:) }",
            "User(name:)",
            "User(name: nme)",
        ),
        (
            "type User(name: String, age: Int)\nfn f(nme: String, u: User) { User(name:, ..u) }\n",
            "name:, ..",
            "User(name:, ..u)",
            "User(name: nme, ..u)",
        ),
        (
            "fn f(num: Int) {\n  loop go(nun:) { if nun == 0 { 1 } else { go(nun - 1) } }\n}\n",
            "nun:",
            "go(nun:)",
            "go(nun: num)",
        ),
        // A label that the callee does not have is what is misspelled.
        (
            "type User(name: String)\nfn f(name: String) { User(nme:) }\n",
            "nme:",
            "User(nme:)",
            "User(name:)",
        ),
        (
            "fn plus(number: Int) -> Int { number + 1 }\nfn f(number: Int) { plus(numbr:) }\n",
            "numbr:",
            "plus(numbr:)",
            "plus(number:)",
        ),
        // With its value, the name is the value alone.
        (
            "type User(name: String)\nfn f(name: String) { User(name: nam) }\n",
            "nam)",
            "User(name: nam)",
            "User(name: name)",
        ),
    ] {
        let found = fixes(text, needle, &[]);
        assert_eq!(found.len(), 1, "{text}");
        let edited = apply(text, &found[0]);
        assert_eq!(edited, text.replace(from, to));
        assert_clean(&edited, &[]);
    }
    let text = "type User(name: String)\nfn f(nme: String) { User(name:) }\n";
    assert_eq!(
        fixes(text, "name:) }", &[])[0].title,
        "Replace with `name: nme`"
    );
}

/// In markup, the name of an attribute without a value is a label too, and the closing tag has the
/// name of the tag. The fn that markup calls for a text without writing its name is not what the
/// text says.
#[test]
fn replacement_in_markup() {
    let fns = "\
fn text(s: String) -> String { s }
fn panel(count: fn() -> Int, children: List[fn() -> String]) -> String { \"\" }
";
    let without_text = &fns[fns.find("fn panel").unwrap()..];
    for (fns, body, needle, expected) in [
        (
            fns,
            "fn f(cout: Int) { <panel count></panel> }\n",
            "count>",
            Some("fn f(cout: Int) { <panel count={cout}></panel> }\n"),
        ),
        (
            fns,
            "fn f() { <panell count={1}><panell count={2}></panell></panell> }\n",
            "panell count={1}",
            Some("fn f() { <panel count={1}><panell count={2}></panell></panel> }\n"),
        ),
        (
            without_text,
            "fn f(count: Int) { <panel count>cout</panel> }\n",
            "cout<",
            None,
        ),
    ] {
        let source = format!("{fns}{body}");
        let extra = [("/app/Pome.toml", "[experimental]\nmarkup = true\n")];
        let (analysis, program, file) = checked_at("/app/src/view.emelx", &source, &extra);
        let at = TextSize::try_from(source.find(needle).unwrap()).unwrap();
        let found: Vec<_> =
            Typecheck::code_actions(&program, &analysis, file, TextRange::empty(at))
                .into_iter()
                .filter(|a| a.title.starts_with("Replace with"))
                .collect();
        let edited: Vec<_> = found.iter().map(|a| apply(&source, a)).collect();
        let expected: Vec<_> = expected.iter().map(|e| format!("{fns}{e}")).collect();
        assert_eq!(edited, expected);
    }
}

#[test]
fn replacement_uses_edit_distance_and_lexical_scope() {
    let text = "fn f(count: Int) -> Int { cout }\nfn g() -> Int { cout }\n";
    let actions = fixes(text, "cout }", &[]);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].edits[0].1, "count");
    assert_eq!(&text[actions[0].edits[0].0], "cout");
    let (analysis, program, file) = checked(text, &[]);
    let at = TextSize::try_from(text.rfind("cout").unwrap()).unwrap();
    assert!(Typecheck::code_actions(&program, &analysis, file, TextRange::empty(at)).is_empty());
}

#[test]
fn diagnostics_from_other_files_do_not_leak_into_actions() {
    let text = "import Other\nfn f(count: Int) -> Int { cout }\n";
    let extra = [(
        "/app/src/other.emel",
        "pub fn g(total: Int) -> Int { tota }\n",
    )];
    let actions = fixes(text, "cout", &extra);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].edits[0].1, "count");
    let edited = apply(text, &actions[0]);
    assert!(fixes(&edited, "count }", &extra).is_empty());
}

#[test]
fn multiple_errors_are_filtered_by_file_range_and_code() {
    let text = "fn f(count: Int) -> Int { cout }\nfn g(total: Int) -> Int { tota }\n";
    let (mut analysis, program, file) = checked(text, &[]);
    assert_eq!(
        analysis
            .diagnostics
            .iter()
            .filter(|d| d.code == Some(code::UNDEFINED_NAME))
            .count(),
        2
    );
    let first = TextSize::try_from(text.find("cout").unwrap()).unwrap();
    let second = TextSize::try_from(text.find("tota }").unwrap()).unwrap();
    for (at, replacement) in [(first, "count"), (second, "total")] {
        let actions = Typecheck::code_actions(&program, &analysis, file, TextRange::empty(at));
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].diagnostics.len(), 1);
        assert_eq!(actions[0].edits[0].0.start(), at);
        assert_eq!(actions[0].edits[0].1, replacement);
    }
    let all = Typecheck::code_actions(
        &program,
        &analysis,
        file,
        TextRange::up_to(TextSize::try_from(text.len()).unwrap()),
    );
    assert_eq!(
        all.iter()
            .filter(|a| a.kind == CodeActionKind::QuickFix)
            .count(),
        2
    );
    for d in &mut analysis.diagnostics {
        d.code = None;
    }
    assert!(Typecheck::code_actions(&program, &analysis, file, TextRange::empty(first)).is_empty());
}

#[test]
fn old_lambdas_are_rewritten() {
    let text = "fn f(xs: List[Int]) -> List[Int] {\n  List.map(xs, fn(x) { x + 1 })\n}\n";
    let actions = fixes(text, "fn(x)", &[]);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].title, "Rewrite as `|x| ...`");
    assert_eq!(actions[0].diagnostics[0].code, Some("E1405"));
    let edited = apply(text, &actions[0]);
    assert!(edited.contains("List.map(xs, |x| x + 1)"), "{edited}");
    assert_clean(&edited, &[]);

    // A block over several lines is kept; a callee is parenthesized.
    let text = "fn f() -> Int {\n  g = fn(x) {\n    y = x\n    y\n  }\n  fn(x) { x }(g(1))\n}\n";
    let actions = fixes(text, "fn(x) {\n", &[]);
    assert_eq!(actions.len(), 1);
    let edited = apply(text, &actions[0]);
    assert!(
        edited.contains("g = |x| {\n    y = x\n    y\n  }"),
        "{edited}"
    );
    let actions = fixes(&edited, "fn(x) { x }", &[]);
    assert_eq!(actions.len(), 1);
    let edited = apply(&edited, &actions[0]);
    assert!(edited.contains("(|x| x)(g(1))"), "{edited}");
    assert_clean(&edited, &[]);
}

/// A guard written after `if` (E1406) gets a quick fix that replaces `if` with `where`
/// (`[lsp.code-action]`), in a match arm and in an escape arm.
#[test]
fn guard_after_if_is_rewritten_as_where() {
    let text = "error Boom(code: Int)\n\nfn f(o: Option[Int]) -> Int {\n  o match {\n    Some(x) if x > 0 -> x\n    _                -> 0\n  }\n}\n\nfn g() -> Int fails Boom {\n  fail Boom(code: 1)\n}\n\nfn h() -> Int {\n  g() escape {\n    Boom(code:) if code > 0 -> code\n    Boom(_)                 -> 0\n  }\n}\n\nfn main() {\n  dbg(f(Some(1)) + h())\n  ()\n}\n";
    let actions = fixes(text, "if x", &[]);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].title, "Replace `if` with `where`");
    assert_eq!(actions[0].diagnostics[0].code, Some("E1406"));
    let edited = apply(text, &actions[0]);
    assert!(edited.contains("Some(x) where x > 0 -> x"), "{edited}");
    let actions = fixes(&edited, "if code", &[]);
    assert_eq!(actions.len(), 1);
    let edited = apply(&edited, &actions[0]);
    assert!(
        edited.contains("Boom(code:) where code > 0 -> code"),
        "{edited}"
    );
    let (analysis, _, _) = checked(&edited, &[]);
    assert!(
        analysis.diagnostics.is_empty(),
        "{}",
        emela_driver::render(&analysis.diagnostics, &analysis.sources, false)
    );
}

#[test]
fn old_impl_and_handler_heads_are_rewritten() {
    let text = "type User(id: Int)\ntrait Label {\n  fn label(self) -> String\n}\nimpl Label for User {\n  fn label(self) { \"user\" }\n}\n";
    let actions = fixes(text, "for User", &[]);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].title, "Rewrite as `impl User: Label`");
    assert_eq!(actions[0].diagnostics[0].code, Some("E1402"));
    assert_clean(&apply(text, &actions[0]), &[]);

    let text = "type Box[A](value: A)\ntrait Label {\n  fn label(self) -> String\n}\nimpl[A: Label] Box[A]: Label {\n  fn label(self) { \"box\" }\n}\n";
    let actions = fixes(text, "impl[", &[]);
    assert_eq!(actions.len(), 1);
    let edited = apply(text, &actions[0]);
    assert!(edited.contains("impl Box[A: Label]: Label {"));
    assert_clean(&edited, &[]);

    let text = "effect Logger {\n  fn info(msg: String) -> ()\n}\nhandler Quiet(level: Int) implements Logger {\n  init { Self(level: 0) }\n  fn info(msg) { () }\n}\n";
    let actions = fixes(text, "implements", &[]);
    assert_eq!(actions.len(), 1);
    assert_eq!(
        actions[0].title,
        "Rewrite as `handler Quiet(level: Int): Logger`"
    );
    assert_eq!(actions[0].diagnostics[0].code, Some("E1403"));
    let edited = apply(text, &actions[0]);
    assert!(edited.contains("handler Quiet(level: Int): Logger {"));
    assert_clean(&edited, &[]);
}

/// E1404: the old clause is replaced with its canonical form (`[lsp.code-action]`), in a
/// signature, in a function type, and on a line of its own.
#[test]
fn old_use_clause_is_rewritten() {
    let effect = "effect Db {\n  fn get() -> Int\n}\neffect Log {\n  fn info() -> ()\n}\n";
    for (text, at, title, expected) in [
        (
            format!("{effect}fn f() -> Int use Db {{\n  db <- Db\n  db.get()\n}}\n"),
            "use Db {",
            "Rewrite as `uses { Db }`",
            "fn f() -> Int uses { Db } {",
        ),
        (
            format!("{effect}fn f() -> () use {{ Db, Log }} {{\n  log <- Log\n  log.info()\n}}\n"),
            "use {",
            "Rewrite as `uses { Db, Log }`",
            "fn f() -> () uses { Db, Log } {",
        ),
        (
            format!("{effect}fn f(g: fn() -> () use {{}}) {{\n  g()\n}}\n"),
            "use {}",
            "Rewrite as `uses {}`",
            "fn f(g: fn() -> () uses {}) {",
        ),
        (
            format!("{effect}fn f() -> Int\n  use Db {{\n  db <- Db\n  db.get()\n}}\n"),
            "use Db {",
            "Rewrite as `uses { Db }`",
            "fn f() -> Int\n  uses { Db } {",
        ),
    ] {
        let actions = fixes(&text, at, &[]);
        assert_eq!(actions.len(), 1, "{text}");
        assert_eq!(actions[0].title, title);
        assert_eq!(actions[0].diagnostics[0].code, Some("E1404"));
        let edited = apply(&text, &actions[0]);
        assert!(edited.contains(expected), "{edited}");
        assert_clean(&edited, &[]);
    }
}

/// E4410 (`[effect.use]`, `[lsp.code-action]`): `(use E).op(...)`, `use E.op(...)` and `x = use E`
/// used only as a receiver are rewritten to effect aliases, with an automatic fix. A binding used
/// otherwise is not, since an alias would not mean the same. The rewritten program has no E4410
/// left.
#[test]
fn use_expressions_are_rewritten_to_effect_aliases() {
    let prelude = "effect Logger {\n  fn info(msg: String) -> ()\n}\n\nhandler Quiet: Logger {\n  fn info(msg) { () }\n}\n\n";
    let errors = |text: &str| {
        let (analysis, _, _) = checked(text, &[]);
        analysis
            .diagnostics
            .iter()
            .filter(|d| d.code == Some(code::USE_EXPRESSION))
            .count()
    };

    // In place, as a statement of its own and inside a lambda: the alias goes before the
    // statement of the block.
    let text = format!(
        "{prelude}fn f() {{\n  (use Logger).info(\"a\")\n  List.each([1], |n| (use Logger).info(\"#{{n}}\"))\n}}\n"
    );
    let actions = fixes(&text, "use Logger).info(\"a\")", &[]);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].title, "Rewrite as `logger <- Logger`");
    let edited = apply(&text, &actions[0]);
    assert!(
        edited.contains("  logger <- Logger\n  logger.info(\"a\")\n"),
        "{edited}"
    );
    let actions = fixes(&edited, "use Logger).info(\"#", &[]);
    assert_eq!(actions.len(), 1);
    // `logger` is taken in the function now.
    let edited = apply(&edited, &actions[0]);
    assert!(
        edited.contains("  logger2 <- Logger\n  List.each([1], |n| logger2.info(\"#{n}\"))\n"),
        "{edited}"
    );
    assert_clean(&edited, &[]);
    assert_eq!(errors(&edited), 0);

    // Without parentheses, in place and inside another expression.
    let text = format!(
        "{prelude}fn f() {{\n  use Logger.info(\"a\")\n  _ = [use Logger.info(\"b\")]\n}}\n"
    );
    let actions = fixes(&text, "use Logger.info(\"a", &[]);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].title, "Rewrite as `logger <- Logger`");
    assert!(actions[0].automatic);
    let edited = apply(&text, &actions[0]);
    let edited = apply(&edited, &fixes(&edited, "use Logger.info(\"b", &[])[0]);
    assert!(
        edited.ends_with("fn f() {\n  logger <- Logger\n  logger.info(\"a\")\n  logger2 <- Logger\n  _ = [logger2.info(\"b\")]\n}\n"),
        "{edited}"
    );
    assert_eq!(errors(&edited), 0);

    // The new line ends as those of the file do.
    let text =
        format!("{prelude}fn f() {{\n  (use Logger).info(\"a\")\n}}\n").replace('\n', "\r\n");
    let edited = apply(&text, &fixes(&text, "use Logger", &[])[0]);
    assert!(
        edited.contains("  logger <- Logger\r\n  logger.info(\"a\")\r\n"),
        "{edited}"
    );

    // A statement that does not start its line.
    let text = format!("{prelude}fn f() {{\n  with Quiet {{ (use Logger).info(\"a\") }}\n}}\n");
    let actions = fixes(&text, "use Logger", &[]);
    let edited = apply(&text, &actions[0]);
    assert!(
        edited.contains("with Quiet { logger <- Logger\n    logger.info(\"a\") }"),
        "{edited}"
    );
    assert_clean(&edited, &[]);

    // A binding used only as a receiver.
    let text = format!("{prelude}fn f() {{\n  log = use Logger\n  log.info(\"a\")\n}}\n");
    let actions = fixes(&text, "use Logger", &[]);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].title, "Rewrite as `log <- Logger`");
    let edited = apply(&text, &actions[0]);
    assert!(
        edited.contains("  log <- Logger\n  log.info(\"a\")\n"),
        "{edited}"
    );
    assert_clean(&edited, &[]);
    assert_eq!(errors(&edited), 0);

    // Inside a later `with`, an alias could reach another handler: it is bound instead.
    let text =
        format!("{prelude}fn f() {{\n  log = use Logger\n  with Quiet {{ log.info(\"a\") }}\n}}\n");
    let actions = fixes(&text, "use Logger", &[]);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].title, "Bind `log` with `with log = Logger`");
    assert!(!actions[0].automatic);

    // No fix for an argument, whose help does name an effect alias, for a member of the effect, or
    // for an effect that only the host provides (E4402).
    for (body, at) in [
        ("  keep(use Logger)\n", "use Logger)"),
        ("  (use Files).Open()\n", "use Files)"),
        ("  (use Io).read()\n", "use Io)"),
    ] {
        let text = format!(
            "{prelude}effect Files {{\n  handler Open(): Logger\n}}\n\nfn keep(log: use Logger) {{ () }}\n\nfn f() {{\n{body}}}\n"
        );
        assert!(fixes(&text, at, &[]).is_empty(), "{text}");
    }
}

/// E4410 (`[lsp.code-action]`): the statements after `x = use E`, up to the end of its block, are
/// enclosed in `with x = E { ... }`, with the type arguments as written. The lines of a string
/// stay as they are, and comments stay with the statements.
#[test]
fn a_use_expression_is_bound_by_a_named_item() {
    let prelude = "import Std.State.{State}\nimport Std.Task.{Tasks}\n\neffect Logger {\n  fn info(msg: String) -> ()\n}\n\nfn keep(log: use Logger) -> Int {\n  log.info(\"kept\")\n  1\n}\n\nfn read(s: use State[Int]) -> Int { s.get() }\n\n";
    for (body, title, fixed) in [
        (
            "  log = use Logger\n\n  # Keeps it.\n  n = keep(log)\n  n + 1 # the value\n",
            "Bind `log` with `with log = Logger`",
            "  with log = Logger {\n\n    # Keeps it.\n    n = keep(log)\n    n + 1 # the value\n  }\n",
        ),
        (
            "  s = use State[Int]\n  read(s)\n",
            "Bind `s` with `with s = State[Int]`",
            "  with s = State[Int] {\n    read(s)\n  }\n",
        ),
        (
            "  log = use Logger\n  _ = \"\"\"\n    a\n      b\n    \"\"\"\n  keep(log)\n",
            "Bind `log` with `with log = Logger`",
            "  with log = Logger {\n    _ = \"\"\"\n    a\n      b\n    \"\"\"\n    keep(log)\n  }\n",
        ),
        (
            "  if True {\n    log = use Logger\n    keep(log)\n  } else {\n    0\n  }\n",
            "Bind `log` with `with log = Logger`",
            "  if True {\n    with log = Logger {\n      keep(log)\n    }\n  } else {\n    0\n  }\n",
        ),
    ] {
        let text = format!("{prelude}fn f() {{\n{body}}}\n");
        let written = title.split_once(" = ").unwrap().1.trim_end_matches('`');
        let actions = fixes(&text, &format!("use {written}\n"), &[]);
        assert_eq!(actions.len(), 1, "{text}");
        assert_eq!(actions[0].title, title);
        let edited = apply(&text, &actions[0]);
        assert!(
            edited.ends_with(&format!("fn f() {{\n{fixed}}}\n")),
            "{edited}"
        );
        assert_clean(&edited, &[]);
        let (analysis, _, _) = checked(&edited, &[]);
        assert!(analysis.diagnostics.is_empty(), "{edited}");
    }

    // The new lines end as those of the file do.
    let text =
        format!("{prelude}fn f() {{\n  log = use Logger\n  keep(log)\n}}\n").replace('\n', "\r\n");
    let edited = apply(&text, &fixes(&text, "use Logger\r", &[])[0]);
    assert!(
        edited.ends_with("  with log = Logger {\r\n    keep(log)\r\n  }\r\n}\r\n"),
        "{edited}"
    );

    // No statement follows, the type arguments are missing, there is an annotation, or `use E` is
    // not bound to a name.
    for (body, at) in [
        ("  log = use Logger\n", "use Logger\n"),
        ("  s = use State\n  read(s)\n", "use State\n"),
        (
            "  log: use Logger = use Logger\n  keep(log)\n",
            "use Logger\n",
        ),
        ("  keep(use Logger)\n", "use Logger)\n"),
    ] {
        let text = format!("{prelude}fn f() {{\n{body}}}\n");
        assert!(
            !fixes(&text, at, &[])
                .iter()
                .any(|a| a.title.starts_with("Bind ")),
            "{text}"
        );
    }
}

/// E4108 (`[lsp.code-action]`): `()` is added after the name of the item, and after its type
/// arguments. The rewritten program has no E4108 left.
#[test]
fn items_without_parentheses_get_them() {
    let prelude = "import Std.Task\n\neffect Cell[A] {\n  fn get() -> Option[A]\n}\n\neffect IntCell of Cell[Int]\n\neffect Files {\n  handler Scratch(): Cell[Int]\n}\n\nhandler Blank[A]: Cell[A] {\n  init { Self }\n\n  fn get() { None }\n}\n\nhandler Disk: Files {\n  handler Scratch(): Cell[Int] {\n    fn get() { None }\n  }\n}\n\nlayer App {\n  Blank[Int]()\n}\n\nfn int_cell() {\n  cell <- IntCell\n  cell.get()\n}\n\n";
    for (item, written, fixed) in [
        ("App", "fn f() {\n  with App { () }\n}\n", "with App() {"),
        (
            "Blank[Int]",
            "fn f() {\n  with Blank[Int] { () }\n}\n",
            "with Blank[Int]() {",
        ),
        (
            "Task.Tasks",
            "fn f() {\n  with Task.Tasks { () }\n}\n",
            "with Task.Tasks() {",
        ),
        (
            "Files.Scratch",
            "fn f() {\n  with Disk, Files.Scratch { () }\n}\n",
            "with Disk, Files.Scratch() {",
        ),
        (
            "Blank",
            "fn f() {\n  with IntCell by Blank { int_cell() }\n}\n",
            "with IntCell by Blank() {",
        ),
        (
            "App",
            "layer Outer {\n  App\n}\n",
            "layer Outer {\n  App()\n}",
        ),
    ] {
        let text = format!("{prelude}{written}");
        let at = prelude.len() + written.find(item).unwrap();
        let (analysis, program, file) = checked(&text, &[]);
        let at = TextRange::empty(TextSize::try_from(at).unwrap());
        let actions: Vec<_> = Typecheck::code_actions(&program, &analysis, file, at)
            .into_iter()
            .filter(|a| a.kind == CodeActionKind::QuickFix)
            .collect();
        assert_eq!(actions.len(), 1, "{written}");
        assert_eq!(actions[0].title, format!("Write `{item}()`"));
        assert_eq!(
            actions[0].diagnostics[0].code,
            Some(code::ITEM_WITHOUT_PARENS)
        );
        let edited = apply(&text, &actions[0]);
        assert!(edited.contains(fixed), "{edited}");
        assert_clean(&edited, &[]);
        let (analysis, _, _) = checked(&edited, &[]);
        assert!(analysis.diagnostics.is_empty(), "{edited}");
    }
}

/// E4014 (`[lsp.code-action]`): the name of a handler written for its value inside its
/// init becomes `Self`, and the `..x` of a record update becomes the fields not written, each read
/// from x. No fix for a record update whose expression after `..` is not a name, nor for E4015.
/// The rewritten program has no E4014 left.
#[test]
fn handler_names_are_rewritten_to_self() {
    let prelude = "effect Counts {\n  fn get() -> Int\n}\n\n";
    let by_name = |text: &str| {
        let (analysis, _, _) = checked(text, &[]);
        analysis
            .diagnostics
            .iter()
            .filter(|d| d.code == Some(code::HANDLER_NAME_AS_VALUE))
            .count()
    };

    // A constructor.
    let text = format!(
        "{prelude}handler Counter(n: Int, m: Int): Counts {{\n  init {{ Counter(n: 1, m: 2) }}\n\n  fn get() {{ self.n }}\n}}\n"
    );
    let actions = fixes(&text, "Counter(n: 1", &[]);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].title, "Write `Self` in place of `Counter`");
    assert_eq!(
        actions[0].diagnostics[0].code,
        Some(code::HANDLER_NAME_AS_VALUE)
    );
    let edited = apply(&text, &actions[0]);
    assert!(edited.contains("init { Self(n: 1, m: 2) }"), "{edited}");
    assert_clean(&edited, &[]);
    assert_eq!(by_name(&edited), 0);

    // A handler without parentheses.
    let text = format!(
        "{prelude}handler Plain: Counts {{\n  init {{ Plain }}\n\n  fn get() {{ 0 }}\n}}\n"
    );
    let actions = fixes(&text, "Plain }", &[]);
    assert_eq!(actions.len(), 1);
    let edited = apply(&text, &actions[0]);
    assert!(edited.contains("init { Self }"), "{edited}");
    assert_clean(&edited, &[]);

    // A record update: the fields not written are read from the name after `..`.
    let text = format!(
        "{prelude}handler Counter(n: Int, m: Int, k: Int): Counts {{\n  init {{\n    a = Self(n: 1, m: 2, k: 3)\n    Counter(m: 4, ..a)\n  }}\n\n  fn get() {{ self.n }}\n}}\n"
    );
    let actions = fixes(&text, "Counter(m: 4", &[]);
    assert_eq!(actions.len(), 1);
    let edited = apply(&text, &actions[0]);
    assert!(
        edited.contains("    Self(m: 4, n: a.n, k: a.k)\n"),
        "{edited}"
    );
    assert_clean(&edited, &[]);
    assert_eq!(by_name(&edited), 0);

    // A record update that writes every field: `..a` goes.
    let text = format!(
        "{prelude}handler Counter(n: Int): Counts {{\n  init {{\n    a = Self(n: 1)\n    Counter(n: 2, ..a)\n  }}\n\n  fn get() {{ self.n }}\n}}\n"
    );
    let actions = fixes(&text, "Counter(n: 2", &[]);
    assert_eq!(actions.len(), 1);
    let edited = apply(&text, &actions[0]);
    assert!(edited.contains("    Self(n: 2)\n"), "{edited}");
    assert_clean(&edited, &[]);

    // The expression after `..` is not a name: it would be evaluated more than once.
    let text = format!(
        "{prelude}handler Counter(n: Int, m: Int): Counts {{\n  init {{ Counter(n: 2, ..Self(n: 1, m: 2)) }}\n\n  fn get() {{ self.n }}\n}}\n"
    );
    assert!(fixes(&text, "Counter(n: 2", &[]).is_empty());

    // An inner handler.
    let text = "effect Files {\n  handler Open(path: String): Reader\n}\n\neffect Reader {\n  fn read() -> String\n}\n\nhandler Fs: Files {\n  handler Open(p: String): Reader {\n    init(path: String) { Open(p: path) }\n\n    fn read() { self.p }\n  }\n}\n".to_owned();
    let actions = fixes(&text, "Open(p: path)", &[]);
    assert_eq!(actions.len(), 1);
    assert_eq!(
        actions[0].diagnostics[0].code,
        Some(code::HANDLER_NAME_AS_VALUE)
    );
    let edited = apply(&text, &actions[0]);
    assert!(
        edited.contains("init(path: String) { Self(p: path) }"),
        "{edited}"
    );
    assert_clean(&edited, &[]);

    // A pattern (E4015): no fix.
    let text = format!(
        "{prelude}handler Counter(n: Int): Counts {{\n  init {{ Self(n: 1) }}\n\n  fn get() {{\n    self match {{\n      Counter(n:) -> n\n    }}\n  }}\n}}\n"
    );
    assert!(fixes(&text, "Counter(n:)", &[]).is_empty());
}

/// W3002 (`[lsp.code-action]`): the type parameter is removed with its bound and the `,` next to
/// it, and the brackets with it when the list becomes empty. Not offered when the type parameter
/// appears in a type annotation in the body.
#[test]
fn unused_type_parameter_is_removed() {
    for (text, at, title, expected) in [
        (
            "fn f[A]() -> Int { 1 }\n",
            "A]",
            "Remove type parameter `A`",
            "fn f() -> Int { 1 }\n",
        ),
        (
            "fn f[A, B](x: A) -> A { x }\n",
            "B]",
            "Remove type parameter `B`",
            "fn f[A](x: A) -> A { x }\n",
        ),
        (
            "fn f[A: Show + Eq, B](x: B) -> B { x }\n",
            "A:",
            "Remove type parameter `A`",
            "fn f[B](x: B) -> B { x }\n",
        ),
        (
            "fn f[A, R: Immediate, B](x: A, y: B) -> A { x }\n",
            "R:",
            "Remove type parameter `R`",
            "fn f[A, B](x: A, y: B) -> A { x }\n",
        ),
        (
            "trait Describe {\n  fn describe[A](self) -> String\n}\n",
            "A]",
            "Remove type parameter `A`",
            "trait Describe {\n  fn describe(self) -> String\n}\n",
        ),
    ] {
        let actions = fixes(text, at, &[]);
        assert_eq!(actions.len(), 1, "{text}");
        assert_eq!(actions[0].title, title);
        assert_eq!(actions[0].diagnostics[0].code, Some("W3002"));
        let edited = apply(text, &actions[0]);
        assert_eq!(edited, expected);
        let (analysis, _, _) = checked(&edited, &[]);
        assert!(analysis.diagnostics.is_empty(), "{edited}");
    }
}

/// W3002 has no quick fix when the type parameter appears in the body: removing it would make the
/// annotation E2101 (`[lsp.code-action]`).
#[test]
fn unused_type_parameter_in_the_body_is_not_removed() {
    let text = "fn g[A](x: Int) -> Int {\n  y: Option[A] = None\n  x\n}\n";
    let (analysis, _, _) = checked(text, &[]);
    assert!(analysis.diagnostics.iter().any(|d| d.code == Some("W3002")));
    assert!(fixes(text, "A]", &[]).is_empty());
}

/// The only quick fix of `code` at `at`, applied.
fn fixed(text: &str, at: &str, code: &str, title: &str) -> String {
    let actions: Vec<_> = fixes(text, at, &[])
        .into_iter()
        .filter(|a| a.diagnostics[0].code == Some(code))
        .collect();
    assert_eq!(actions.len(), 1, "{text}: {actions:?}");
    assert_eq!(actions[0].title, title);
    apply(text, &actions[0])
}

/// E4001 (`[lsp.code-action]`): the missing operations are added at the end of the handler body
/// with the parameter names of the effect and `todo()` as the body, for a suspend fn too.
#[test]
fn missing_handler_operations_are_stubbed() {
    let effect = "effect Clock {\n  suspend fn sleep(ms: Int) -> ()\n  fn now() -> Int\n}\neffect Log {\n  fn info(msg: String, level: Int) -> ()\n}\n";
    for (handler, expected) in [
        (
            "handler Sys: Clock {}\n",
            "handler Sys: Clock {\n  fn sleep(ms) { todo() }\n  fn now() { todo() }\n}\n",
        ),
        (
            "handler Sys: Clock {\n  fn now() { 1 } # kept\n}\n",
            "handler Sys: Clock {\n  fn now() { 1 } # kept\n  fn sleep(ms) { todo() }\n}\n",
        ),
        (
            "handler Both(n: Int): Clock + Log {\n  init { Self(n: 0) }\n\n  release { () }\n}\n",
            "handler Both(n: Int): Clock + Log {\n  init { Self(n: 0) }\n\n  release { () }\n  fn sleep(ms) { todo() }\n  fn now() { todo() }\n  fn info(msg, level) { todo() }\n}\n",
        ),
    ] {
        let text = format!("{effect}{handler}");
        let name = handler["handler ".len()..]
            .split([':', '('])
            .next()
            .unwrap();
        let edited = fixed(&text, name, "E4001", "Implement missing operations");
        assert_eq!(edited, format!("{effect}{expected}"));
        assert_clean(&edited, &[]);
    }
}

/// E4001 in the `provide` of a `dyn handler`: the operations are added
/// to the `provide`.
#[test]
fn missing_operations_of_provide_are_stubbed() {
    let text = "effect Reader {\n  fn read(max: Int) -> Int\n}\n\ndyn handler One() -> Reader {\n  provide {}\n}\n";
    let manifest = [("/app/Pome.toml", "")];
    let actions = fixes(text, "provide", &manifest);
    assert_eq!(actions.len(), 1, "{actions:?}");
    assert_eq!(actions[0].title, "Implement missing operations");
    let edited = apply(text, &actions[0]);
    assert!(edited.contains("fn read(max) { todo() }"), "{edited}");
    assert_clean(&edited, &manifest);
}

/// E4001 has no quick fix when only handler members are missing: they are not stubbed.
#[test]
fn missing_handler_members_are_not_stubbed() {
    let text = "effect Files {\n  handler Open(path: String): Read\n}\neffect Read {\n  fn read() -> String\n}\nhandler Disk: Files {}\n";
    let (analysis, _, _) = checked(text, &[]);
    assert!(analysis.diagnostics.iter().any(|d| d.code == Some("E4001")));
    assert!(fixes(text, "Disk", &[]).is_empty());
}

/// E4006 (`[lsp.code-action]`): an init that makes `Self` with `todo()` for each field is added
/// at the start of the handler body.
#[test]
fn missing_init_is_added() {
    let effect = "effect Log {\n  fn info(msg: String) -> ()\n}\n";
    for (handler, expected) in [
        (
            "handler Count(n: Int, m: String): Log {\n  fn info(msg) { () }\n}\n",
            "handler Count(n: Int, m: String): Log {\n  init { Self(n: todo(), m: todo()) }\n  fn info(msg) { () }\n}\n",
        ),
        (
            "handler Count(n: Int): Log {}\n",
            "handler Count(n: Int): Log {\n  init { Self(n: todo()) }\n}\n",
        ),
        (
            "handler Count(n: Int): Log { fn info(msg) { () } }\n",
            "handler Count(n: Int): Log {\n  init { Self(n: todo()) }\n  fn info(msg) { () } }\n",
        ),
        (
            "handler Memory[S](value: S): Log {\n  fn info(msg) { () }\n}\n",
            "handler Memory[S](value: S): Log {\n  init { Self(value: todo()) }\n  fn info(msg) { () }\n}\n",
        ),
    ] {
        let text = format!("{effect}{handler}");
        let at = if handler.contains("Count") {
            "Count"
        } else {
            "Memory"
        };
        let edited = fixed(&text, at, "E4006", "Add `init`");
        assert_eq!(edited, format!("{effect}{expected}"));
    }
}

/// E3105 (`[lsp.code-action]`): `..` is added, or the missing fields are written as fields that
/// bind their names.
#[test]
fn missing_pattern_fields_are_ignored_or_written() {
    let decl = "type User(id: Int, name: String, age: Int)\n";
    let text = format!("{decl}fn f(u: User) -> Int {{ u match {{ User(id:) -> id }} }}\n");
    let actions: Vec<_> = fixes(&text, "User(id:)", &[])
        .into_iter()
        .filter(|a| a.diagnostics[0].code == Some("E3105"))
        .collect();
    let titles: Vec<_> = actions.iter().map(|a| a.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Ignore the remaining fields with `..`",
            "Add missing fields `name:`, `age:`"
        ]
    );
    let rest = apply(&text, &actions[0]);
    assert!(rest.contains("User(id:, ..) -> id"), "{rest}");
    assert_clean(&rest, &[]);
    let all = apply(&text, &actions[1]);
    assert!(all.contains("User(id:, name:, age:) -> id"), "{all}");
    assert_clean(&all, &[]);
}

/// W3101 (`[lsp.code-action]`): an unreachable arm is removed with its line.
#[test]
fn unreachable_arms_are_removed() {
    let text =
        "fn f(x: Int) -> Int {\n  x match {\n    _ -> 1\n    1 -> {\n      2\n    }\n  }\n}\n";
    let edited = fixed(text, "1 -> {", "W3101", "Remove unreachable arm");
    assert_eq!(
        edited,
        "fn f(x: Int) -> Int {\n  x match {\n    _ -> 1\n  }\n}\n"
    );
    assert_clean(&edited, &[]);
    let text = "error Timeout\nfn g() -> Int fails Timeout { fail Timeout }\nfn f() -> Int {\n  g() escape {\n    _ -> 0\n    Timeout -> 1\n  }\n}\n";
    let edited = fixed(text, "Timeout -> 1", "W3101", "Remove unreachable arm");
    assert!(!edited.contains("Timeout -> 1"), "{edited}");
    assert!(edited.contains("    _ -> 0\n  }"), "{edited}");
}

/// W3301 (`[lsp.code-action]`): the trait is removed from `derive`, with the `,` next to it, and
/// the clause with it when it is the only one.
#[test]
fn unused_derives_are_removed() {
    for (text, at, title, expected) in [
        (
            "type User(id: Int) derive Show\n",
            "Show",
            "Remove `Show` from `derive`",
            "type User(id: Int)\n",
        ),
        (
            "type User(id: Int) derive Show, Eq\n",
            "Show",
            "Remove `Show` from `derive`",
            "type User(id: Int) derive Eq\n",
        ),
        (
            "type User(id: Int) derive Show, Eq\n",
            "Eq",
            "Remove `Eq` from `derive`",
            "type User(id: Int) derive Show\n",
        ),
    ] {
        assert_eq!(fixed(text, at, "W3301", title), expected);
    }
}

/// The old names of `Tasks` (E2115) are rewritten everywhere in the file
/// at once, and an import does not list the new name twice. `poll` of a Queue becomes `try_take`.
/// Deferred is replaced by operations of Queue, so it has an error and no edit.
#[test]
fn old_names_of_std_are_rewritten() {
    let checked = |text: &str| {
        let fs = MemoryFiles::new([("/app/Pome.toml", ""), ("/app/src/main.emel", text)]);
        let input = Input::resolve(&fs, Path::new("/app")).unwrap();
        let (analysis, program) = check_with_all_std(&fs, &input, &mut Typecheck::default());
        let file = analysis
            .sources
            .file_id(Path::new("/app/src/main.emel"))
            .unwrap();
        (analysis, program.unwrap(), file)
    };
    let text = "import Std.Deferred.{Deferred}\nimport Std.Queue.{Queue}\nimport Std.Task\nimport Std.Task.{Group, TaskGroup}\n\nfn one(tasks: use TaskGroup[{}, {}]) -> Int { tasks.start(|| 1).join() }\n\nfn main() {\n  with q = Queue(capacity: 1), tasks = Task.Group() {\n    q.try_offer(one(tasks))\n    dbg(q.poll())\n  }\n  with tasks = Group() { dbg(one(tasks)) }\n  with d = Deferred { dbg(d.complete(1)) }\n  ()\n}\n";
    let fix = |text: &str, needle: &str| {
        let (analysis, program, file) = checked(text);
        let at = TextSize::try_from(text.find(needle).unwrap()).unwrap();
        Typecheck::code_actions(&program, &analysis, file, TextRange::empty(at))
            .into_iter()
            .filter(|a| a.kind == CodeActionKind::QuickFix)
            .collect::<Vec<_>>()
    };
    let actions = fix(text, "Group() {\n    q");
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].title, "Write `Tasks`");
    let edited = apply(text, &actions[0]);
    let actions = fix(&edited, "poll()");
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].title, "Write `try_take`");
    let edited = apply(&edited, &actions[0]);
    assert_eq!(
        edited,
        text.replace("{Group, TaskGroup}", "{Tasks}")
            .replace("use TaskGroup", "use Tasks")
            .replace("Task.Group", "Task.Tasks")
            .replace("= Group", "= Tasks")
            .replace("poll()", "try_take()")
    );
    assert!(fix(&edited, "Deferred {").is_empty());
    let (analysis, _, _) = checked(&edited);
    assert!(
        analysis
            .diagnostics
            .iter()
            .all(|d| d.message.contains("Deferred")),
        "{}",
        emela_driver::render(&analysis.diagnostics, &analysis.sources, false)
    );
}

/// E2115 (#1297): an import that already lists the new name takes both old names out with
/// edits that do not overlap, and the title is `Write \`...\`` (`[lsp.code-action]`).
#[test]
fn old_names_of_std_import_that_already_lists_the_new_name() {
    let text = "import Std.Task.{Tasks, Group, TaskGroup}\n\nfn one(tasks: use TaskGroup[{}, {}]) -> Int { tasks.start(|| 1).join() }\n\nfn main() {\n  with tasks = Group() { dbg(one(tasks)) }\n  ()\n}\n";
    let fs = MemoryFiles::new([("/app/Pome.toml", ""), ("/app/src/main.emel", text)]);
    let input = Input::resolve(&fs, Path::new("/app")).unwrap();
    let (analysis, program) = check_with_all_std(&fs, &input, &mut Typecheck::default());
    let program = program.unwrap();
    let file = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    let at = TextSize::try_from(text.find("Group() {").unwrap()).unwrap();
    let actions: Vec<_> = Typecheck::code_actions(&program, &analysis, file, TextRange::empty(at))
        .into_iter()
        .filter(|a| a.kind == CodeActionKind::QuickFix)
        .collect();
    assert_eq!(actions.len(), 1, "{actions:?}");
    assert_eq!(actions[0].title, "Write `Tasks`");
    let edited = apply(text, &actions[0]);
    assert_eq!(
        edited,
        text.replace("{Tasks, Group, TaskGroup}", "{Tasks}")
            .replace("use TaskGroup", "use Tasks")
            .replace("= Group", "= Tasks")
    );
}

/// E4017 (`[effect.handler]`): an implementation that calls `resume` directly once at the end
/// is rewritten to return the value, one written `suspend fn` without `resume` loses the keyword
/// (also with `by`), and any other use of `resume` has no quick fix.
#[test]
fn suspend_implementations_are_rewritten_to_return() {
    let program = |op: &str| {
        format!(
            "effect Wait {{\n  suspend fn wait(ms: Int) -> Int\n  suspend fn all() -> ()\n}}\n\nhandler Own: Wait {{\n{op}}}\n\nfn main() {{ () }}\n"
        )
    };
    let fixed = |op: &str, needle: &str| {
        let text = program(op);
        let actions: Vec<_> = fixes(&text, needle, &[])
            .into_iter()
            .filter(|a| a.diagnostics[0].code == Some(code::SUSPEND_IMPL))
            .collect();
        assert!(actions.len() <= 1);
        actions.first().map(|a| apply(&text, a))
    };
    let all = "  fn all() { () }\n";
    let old =
        format!("  suspend fn wait(ms, resume) {{\n    n = ms + 1\n    resume(n * 2)\n  }}\n{all}");
    let new = program(&format!(
        "  fn wait(ms) {{\n    n = ms + 1\n    n * 2\n  }}\n{all}"
    ));
    assert_eq!(
        fixed(&old, "wait(ms, resume)").as_deref(),
        Some(new.as_str())
    );
    assert_clean(&new, &[]);

    let wait = "  fn wait(ms) { ms }\n";
    // A trailing comma after the sole parameter is taken out with it (#1297).
    let old = format!("{wait}  suspend fn all(k,) {{ k(()) }}\n");
    let new = program(&format!("{wait}  fn all() {{ () }}\n"));
    assert_eq!(fixed(&old, "all(k,").as_deref(), Some(new.as_str()));

    let old = format!("{wait}  suspend fn all(k) {{ k(()) }}\n");
    let new = program(&format!("{wait}  fn all() {{ () }}\n"));
    assert_eq!(fixed(&old, "all(k)").as_deref(), Some(new.as_str()));

    let old = format!("{wait}  suspend fn all(k: fn(()) -> ()) {{ k(()) }}\n");
    assert_eq!(fixed(&old, "all(k").as_deref(), Some(new.as_str()));

    let old = format!("  suspend fn wait(ms) {{ ms }}\n{all}");
    let new = program(&format!("{wait}{all}"));
    assert_eq!(fixed(&old, "wait(ms) {").as_deref(), Some(new.as_str()));

    let old = format!("  suspend fn wait by |ms| ms + 1\n{all}");
    let new = program(&format!("  fn wait by |ms| ms + 1\n{all}"));
    assert_eq!(fixed(&old, "wait by").as_deref(), Some(new.as_str()));
    assert_clean(&new, &[]);

    let later = format!(
        "  suspend fn wait(ms, resume) {{ if ms > 0 {{ resume(1) }} else {{ resume(2) }} }}\n{all}"
    );
    assert_eq!(fixed(&later, "wait(ms, resume)"), None);
}

/// W5001 (`[ext.decl]`, `[lsp.code-action]`): `uses {}` on an external function is removed and
/// `pure` written before `fn`, as the formatter does. Not offered when the clause has a comment.
#[test]
fn uses_nothing_external_becomes_pure_fn() {
    let head = "@external(js, \"./x.mjs\", \"f\")\n";
    let text = format!("{head}pub fn f(s: String) -> Int uses {{}}\n");
    let found = fixes(&text, "uses", &[]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].title, "Write `pure fn`");
    assert_eq!(found[0].diagnostics[0].code, Some("W5001"));
    let edited = apply(&text, &found[0]);
    assert_eq!(edited, format!("{head}pub pure fn f(s: String) -> Int\n"));
    let (analysis, _, _) = checked(&edited, &[]);
    assert!(analysis.diagnostics.is_empty());

    let text = format!("{head}fn f() -> Int # why\n  uses {{}}\n");
    let edited = apply(&text, &fixes(&text, "uses", &[])[0]);
    assert_eq!(edited, format!("{head}pure fn f() -> Int # why\n"));

    let text = format!("{head}fn f() -> Int uses {{\n  # why\n}}\n");
    assert!(fixes(&text, "uses", &[]).is_empty());
}

/// E4301 for Io (`[effect.host-access]`): the fix adds it to the clause.
#[test]
fn missing_io_is_added_to_the_clause() {
    let text = "fn hi() -> Int uses {} { dbg(1) }\n";
    let found = fixes(text, "dbg", &[]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].title, "Add missing uses: `uses { Io }`");
    assert_eq!(
        apply(text, &found[0]),
        text.replace("uses {}", "uses { Io }")
    );
}
