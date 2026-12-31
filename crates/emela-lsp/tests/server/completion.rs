//! Completion and signature help.

use emela_driver::Typecheck;
use lsp_types as lsp;
use lsp_types::request::{Completion, Request as _};
use serde_json::json;

use super::{Client, MAIN, NAV_MAIN, labels, nav_files};

#[test]
fn completion_after_dot() {
    let mut client = Client::initialize(&nav_files(), Some("/app"), Typecheck::default);
    assert_eq!(
        emela_lsp::capabilities()
            .completion_provider
            .and_then(|c| c.trigger_characters),
        Some(vec![".".to_owned(), "@".to_owned(), "{".to_owned()])
    );
    // Operations of a capability. Same candidates with or without a partially typed name.
    let src = NAV_MAIN.replace("  log.info(Log.prefix(name))\n", "  log.\n  log.in\n");
    client.open(MAIN, 1, &src);
    let items = client.complete(MAIN, 13, 6).unwrap();
    assert_eq!(
        items,
        [(
            "info".to_owned(),
            lsp::CompletionItemKind::METHOD,
            Some("fn(String) -> ()".to_owned())
        )]
    );
    assert_eq!(labels(&client.complete(MAIN, 14, 8).unwrap()), ["info"]);
    // A module's pub definitions.
    client.change(MAIN, 2, &NAV_MAIN.replace("Log.prefix(name)", "Log."));
    assert_eq!(labels(&client.complete(MAIN, 13, 15).unwrap()), ["prefix"]);
    // A type's fields, with the declared type as detail, then its methods.
    client.change(MAIN, 3, &NAV_MAIN.replace("  area(s)\n", "  s.\n"));
    assert_eq!(
        labels(&client.complete(MAIN, 19, 4).unwrap()),
        ["w", "h", "area"]
    );
    // core modules usable without an import.
    client.change(MAIN, 4, &NAV_MAIN.replace("  area(s)\n", "  List.\n"));
    let items = client.complete(MAIN, 19, 7).unwrap();
    assert!(labels(&items).contains(&"map"), "{items:?}");
    // Nothing after an expression of unknown type.
    client.change(MAIN, 5, &NAV_MAIN.replace("  area(s)\n", "  1.\n"));
    assert_eq!(client.complete(MAIN, 19, 4), Some(vec![]));
    client.shutdown();
}

#[test]
fn completion_in_imports() {
    let mut client = Client::initialize(&nav_files(), Some("/app"), Typecheck::default);
    let src = format!("import \n{NAV_MAIN}");
    client.open(MAIN, 1, &src);
    // The first segment of a module path (the current module is excluded).
    let items = client.complete(MAIN, 0, 7).unwrap();
    assert!(labels(&items).contains(&"Shapes"), "{items:?}");
    assert!(labels(&items).contains(&"Util"), "{items:?}");
    assert!(!labels(&items).contains(&"Main"), "{items:?}");
    assert!(items.iter().all(|i| i.1 == lsp::CompletionItemKind::MODULE));
    // Later segments offer only module names (no function names).
    client.change(MAIN, 2, &format!("import Util.\n{NAV_MAIN}"));
    assert_eq!(
        client.complete(MAIN, 0, 12).unwrap(),
        [(
            "Log".to_owned(),
            lsp::CompletionItemKind::MODULE,
            Some("Util.Log".to_owned())
        )]
    );
    // Inside braces, the module's pub names.
    client.change(MAIN, 3, &format!("import Shapes.{{a}}\n{NAV_MAIN}"));
    assert_eq!(
        labels(&client.complete(MAIN, 0, 16).unwrap()),
        ["Shape", "area"]
    );
    // Right after `{`, which triggers completion, with and without the closing brace.
    for (version, line) in [(4, "import Shapes.{}"), (5, "import Shapes.{")] {
        client.change(MAIN, version, &format!("{line}\n{NAV_MAIN}"));
        assert_eq!(
            labels(&client.complete(MAIN, 0, 15).unwrap()),
            ["Shape", "area"],
            "{line}"
        );
    }
    // The same for a module of the bundled std.
    for (version, line) in [(6, "import Std.Command.{}"), (7, "import Std.Command.{")] {
        client.change(MAIN, version, &format!("{line}\n{NAV_MAIN}"));
        let items = client.complete(MAIN, 0, 20).unwrap();
        assert!(labels(&items).contains(&"Command"), "{line}: {items:?}");
        assert!(!labels(&items).contains(&"greet"), "{line}: {items:?}");
    }
    client.shutdown();
}

#[test]
fn completion_of_names_in_scope() {
    let mut client = Client::initialize(&nav_files(), Some("/app"), Typecheck::default);
    // The body of greet: locals (innermost first), module definitions, imported names, modules,
    // keywords.
    let src = NAV_MAIN.replace(
        "  log.info(Log.prefix(name))\n",
        "  log.info(Log.prefix(name))\n  n\n",
    );
    client.open(MAIN, 1, &src);
    let items = client.complete(MAIN, 14, 3).unwrap();
    let names = labels(&items);
    assert_eq!(names[..2], ["log", "name"]);
    // An effect alias is not a value and has no type.
    assert_eq!(items[0].2, None);
    assert_eq!(items[1].2.as_deref(), Some("String"));
    assert!(!names.contains(&"Prelude"), "{names:?}");
    for name in [
        "greet", "main", "Logger", "Quiet", "Shape", "area", "Log", "List", "Some", "match",
        "where",
    ] {
        assert!(names.contains(&name), "{name}: {names:?}");
    }
    // No locals of other functions and no names that were not imported.
    assert!(!names.contains(&"s"), "{names:?}");
    assert!(!names.contains(&"prefix"), "{names:?}");
    // A variable is not visible before its binding or inside its right-hand side.
    let items = client.complete(MAIN, 12, 2).unwrap();
    assert!(!labels(&items).contains(&"log"), "{items:?}");
    let items = client.complete(MAIN, 12, 12).unwrap();
    assert!(!labels(&items).contains(&"log"), "{items:?}");
    // After `with`, handlers, layers, and the effects that `X by S` can provide.
    let items = client.complete(MAIN, 19, 7).unwrap();
    assert_eq!(labels(&items), ["Logger", "Quiet"]);
    // Only effects right after `use`, in the type of a capability, and `uses`
    // (`[lsp.completion]`).
    let src = format!("{NAV_MAIN}\nfn later(log: use L\n");
    client.open(MAIN, 3, &src);
    let items = client.complete(MAIN, 22, 19).unwrap();
    assert!(labels(&items).contains(&"Logger"), "{items:?}");
    assert!(
        items
            .iter()
            .all(|i| i.1 == lsp::CompletionItemKind::INTERFACE),
        "{items:?}"
    );
    let src = format!("{NAV_MAIN}\nfn later() -> () uses L\n");
    client.open(MAIN, 4, &src);
    let items = client.complete(MAIN, 22, 23).unwrap();
    assert!(labels(&items).contains(&"Logger"), "{items:?}");
    assert!(
        items
            .iter()
            .all(|i| i.1 == lsp::CompletionItemKind::INTERFACE),
        "{items:?}"
    );
    // In a type, the imported modules that have a pub type (`Shapes`), not the others (`Log`).
    let src = format!("{NAV_MAIN}\nfn later(s: S) -> ()\n");
    client.change(MAIN, 3, &src);
    let items = client.complete(MAIN, 22, 12).unwrap();
    let names = labels(&items);
    assert!(names.contains(&"Shapes"), "{names:?}");
    assert!(names.contains(&"Shape"), "{names:?}");
    assert!(!names.contains(&"Log"), "{names:?}");
    client.shutdown();
}

#[test]
fn signature_help_in_calls() {
    let mut client = Client::initialize(&nav_files(), Some("/app"), Typecheck::default);
    let caps = emela_lsp::capabilities();
    assert_eq!(
        caps.signature_help_provider
            .and_then(|s| s.trigger_characters),
        Some(vec!["(".to_owned(), ",".to_owned()])
    );
    let s = |label: &str, params: &[&str], active: Option<u32>| {
        Some((
            label.to_owned(),
            params.iter().map(|p| (*p).to_owned()).collect::<Vec<_>>(),
            active,
        ))
    };
    // The innermost call.
    assert_eq!(
        client.signature(MAIN, 13, 22),
        s("prefix(s: String) -> String", &["s: String"], Some(0))
    );
    // An effect operation.
    assert_eq!(
        client.signature(MAIN, 13, 11),
        s("info(msg: String) -> ()", &["msg: String"], Some(0))
    );
    // A constructor. The active parameter is decided by the number of commas.
    let shape = "Shape(w: Int, h: Int) -> Shape";
    assert_eq!(
        client.signature(MAIN, 17, 12),
        s(shape, &["w: Int", "h: Int"], Some(0))
    );
    assert_eq!(
        client.signature(MAIN, 17, 18),
        s(shape, &["w: Int", "h: Int"], Some(1))
    );
    // A partially written call, and a parameter decided by its label.
    client.open(
        MAIN,
        1,
        &NAV_MAIN.replace("Shape(w: 1, h: 2)", "Shape(h: 2, w:"),
    );
    assert_eq!(
        client.signature(MAIN, 17, 20),
        s(shape, &["w: Int", "h: Int"], Some(0))
    );
    // Outside a call.
    client.change(MAIN, 2, NAV_MAIN);
    assert_eq!(client.signature(MAIN, 12, 2), None);
    assert_eq!(client.signature(MAIN, 17, 23), None);
    client.shutdown();
}

/// The text without its `~`, which marks the cursor, and the position of the cursor.
fn cursor(text: &str) -> (String, u32, u32) {
    let (before, after) = text.split_once('~').unwrap();
    let line = before.matches('\n').count();
    let column = before.rsplit('\n').next().unwrap().encode_utf16().count();
    (format!("{before}{after}"), line as u32, column as u32)
}

/// Checks the signature help at the `~` of each program (its label and the active parameter, both
/// empty for no signature help) and the labels of arguments offered there.
fn check_calls(programs: &[(String, &str, &str, &[&str])]) {
    let mut client = Client::initialize(&nav_files(), Some("/app"), Typecheck::default);
    client.open(MAIN, 1, TWO);
    for (version, (program, label, active, offered)) in (2..).zip(programs) {
        let (text, line, column) = cursor(program);
        client.change(MAIN, version, &text);
        let help = client.signature(MAIN, line, column);
        let help = help.map(|(label, params, active)| {
            let active = active.map(|i| params[i as usize].clone());
            (label, active.unwrap_or_default())
        });
        let (found, found_active) = help.unwrap_or_default();
        assert_eq!((&*found, &*found_active), (*label, *active), "{program}");
        let items = client.complete(MAIN, line, column).unwrap();
        let mut labels = labels(&items);
        labels.retain(|label| label.ends_with(':'));
        assert_eq!(labels, *offered, "{program}");
    }
    client.shutdown();
}

const TWO: &str = "fn two(first: String, second: String) -> String { \"#{first}#{second}\" }\n";

/// The arguments before the cursor are read from the tokens, so nothing inside a string or a
/// comment is a comma, a bracket or a label (issue #1421).
#[test]
fn strings_and_comments_do_not_move_the_active_argument() {
    let mut client = Client::initialize(&nav_files(), Some("/app"), Typecheck::default);
    client.open(MAIN, 1, TWO);
    for (i, (call, active)) in [
        // A string that ends with a backslash, one with a quote in it, and a multiline one.
        ("two(\"a\\\\\", ~)", Some(1)),
        ("two(\"#{two(\"x,\", \"y\")}\", ~)", Some(1)),
        (
            "two(\"\"\"\n    say \"hi, you\", ok\n    \"\"\", ~)",
            Some(1),
        ),
        // Comments with a comma, a bracket, a quote and a label.
        ("two(\n    # one, two, three\n    ~\n  )", Some(0)),
        ("two(\n    # (\n    \"a\", ~\n  )", Some(1)),
        ("two(\n    # say \"\n    \"a\", ~\n  )", Some(1)),
        ("two(\n    # first: a\n    second: ~\n  )", Some(1)),
        // The parentheses are those of the call.
        ("two (\"a\", ~)", Some(1)),
        ("(two)(\"a\", ~)", Some(1)),
        // The position is in UTF-16.
        ("two(\"\u{3042}, \u{1f600}\", ~)", Some(1)),
        ("two(two(\"a\", \"b\")~", Some(0)),
    ]
    .into_iter()
    .enumerate()
    {
        let (text, line, column) = cursor(&format!("{TWO}fn main() {{\n  _ = {call}\n}}\n"));
        client.change(MAIN, i as i32 + 2, &text);
        let found = client.signature(MAIN, line, column).map(|s| s.2);
        assert_eq!(found, Some(active), "{call}");
    }
    // Neither the body of a loop expression nor the space before `(` is inside the parentheses.
    for (i, call) in [
        "loop go(n: 3) -> Int { if n == 0 { ~1 } else { go(n - 1) } }",
        "two ~(\"a\", \"b\")",
    ]
    .into_iter()
    .enumerate()
    {
        let (text, line, column) = cursor(&format!("{TWO}fn main() {{\n  _ = {call}\n}}\n"));
        client.change(MAIN, i as i32 + 20, &text);
        assert_eq!(client.signature(MAIN, line, column), None, "{call}");
    }
    client.shutdown();
}

const TWO_LABEL: &str = "two(first: String, second: String) -> String";

/// Until a call is closed, all that is before the cursor and after its last argument is inside its
/// parentheses: space, line breaks and comments.
#[test]
fn signature_help_in_a_call_that_is_not_closed() {
    let body = |body: &str| format!("{TWO}fn main() {{\n  {body}\n}}\n");
    let (first, second) = ("first: String", "second: String");
    let both = &["first:", "second:"][..];
    check_calls(&[
        (body("two( ~"), TWO_LABEL, first, both),
        (body("two(\n    ~"), TWO_LABEL, first, both),
        (body("two(\n    # one, two\n    ~"), TWO_LABEL, first, both),
        (body("two(\"a\", ~"), TWO_LABEL, second, &["second:"]),
        (body("two(\"a\",\n    ~"), TWO_LABEL, second, &["second:"]),
        // The inner call is closed, so the outer one is the innermost.
        (body("two(two(\"a\", \"b\") ~"), TWO_LABEL, first, &[]),
        (
            body("two(two(\"a\", \"b\"), two( ~"),
            TWO_LABEL,
            first,
            both,
        ),
        (body("\"#{two(\"a\", ~"), TWO_LABEL, second, &["second:"]),
        // At the end of the file.
        (
            format!("{TWO}fn main() {{\n  two(\"a\", ~"),
            TWO_LABEL,
            second,
            &["second:"],
        ),
        // After a closed call, and where the text of the call has ended.
        (body("two(\"a\", \"b\") ~"), "", "", &[]),
        (body("two(\"a\"\n}\n\nfn other() {\n  ~"), "", "", &[]),
    ]);
}

/// The commas between the parameters of a lambda do not separate the arguments of the call.
#[test]
fn a_lambda_with_parameters_is_one_argument() {
    let decl = "fn apply(op: fn(Int, Int) -> Int, value: Int) { op(value, 1) }\n";
    let body = |body: &str| format!("{decl}fn main() {{\n  _ = {body}\n}}\n");
    let op = "op: fn(Int, Int) -> Int fails E(op) uses { R(op) }";
    let label = &*format!("apply({op}, value: Int) -> Int fails E(op) uses {{ R(op) }}");
    let value = "value: Int";
    let offered = &["value:"][..];
    check_calls(&[
        (body("apply(|x, y| ~x + y, 1)"), label, op, &[]),
        (body("apply(|x, ~y| x + y, 1)"), label, op, &[]),
        (body("apply(|x, ~"), label, op, &[]),
        (body("apply(op: |x, y| ~x + y, value: 1)"), label, op, &[]),
        (body("apply(|x, y| x + y, ~)"), label, value, offered),
        (body("apply(op: |x, y| x + y, ~)"), label, value, offered),
        (body("apply(|_, _| 1, value: ~1)"), label, value, &[]),
        // A lambda that returns a lambda, one with a function type in its parameters, and one
        // without parameters.
        (body("apply(|x, y| |z, w| x, ~)"), label, value, offered),
        (
            body("apply(|f: fn(Int, Int) -> Int, y| f(y, y), ~)"),
            label,
            value,
            offered,
        ),
        (body("apply(|| 1, ~)"), label, value, offered),
    ]);
}

/// A method, a local fn, the name of a loop expression and the update of a record have the name
/// and the labels of what they call (`[type.rules]`, `[fn.args]`, `[data.type]`). The receiver of a
/// method is not an argument in the parentheses.
#[test]
fn signature_help_and_labels_of_other_calls() {
    let decl = "type Box[A](size: Int, value: A)\n\nfn add[A](box: Box[A], left: Int, right: Int) -> \
                Int { box.size + left + right }\n\n";
    let body = |body: &str| {
        format!("{decl}fn main() {{\n  box = Box(size: 1, value: \"a\")\n  {body}\n}}\n")
    };
    let add = "add(left: Int, right: Int) -> Int";
    let pair = |call: &str| body(&format!("fn pair(a: Int, b: Bool) {{ a }}\n  {call}"));
    let pair_label = "pair(a: Int, b: Bool) -> Int";
    let new = "Box(size: Int, value: A) -> Box[A]";
    let (left, right) = ("left: Int", "right: Int");
    check_calls(&[
        (body("box.add(~)"), add, left, &["left:", "right:"]),
        (body("box.add(1, ~)"), add, right, &["right:"]),
        (body("box.add(right: ~2, left: 1)"), add, right, &[]),
        (body("box.add(1, ~"), add, right, &["right:"]),
        // The left side of a pipe comes after the receiver.
        (
            body("1 |> box.add(~)"),
            "add(right: Int) -> Int",
            right,
            &["right:"],
        ),
        (pair("pair(~)"), pair_label, "a: Int", &["a:", "b:"]),
        (pair("pair(b: ~True, a: 1)"), pair_label, "b: Bool", &[]),
        // The value of a variable has no labels, and neither has the function that it is.
        (
            pair("f = pair\n  f(1, ~)"),
            "f(Int, Bool) -> Int",
            "Bool",
            &[],
        ),
        (
            body("loop go(i: 0, last: 3) { if i == last { i } else { go(i + 1, ~) } }"),
            "go(i: Int, last: Int) -> Int",
            "last: Int",
            &["last:"],
        ),
        // The head of a loop expression declares the names.
        (
            body("loop go(i: 0, ~last: 3) { if i == last { i } else { go(i + 1, last) } }"),
            "go(i: Int, last: Int) -> Int",
            "last: Int",
            &[],
        ),
        (
            body("Box(~, ..box)"),
            new,
            "size: Int",
            &["size:", "value:"],
        ),
        (
            body("Box(size: 2, va~, ..box)"),
            new,
            "value: A",
            &["value:"],
        ),
        (body("Box(size: 2, ..~box)"), new, "", &[]),
    ]);
}

/// The labels offered are those of the parameters that no argument before the cursor gives, by its
/// position or by its label. An argument with the label of a given one is no parameter (E3104).
#[test]
fn labels_of_given_parameters() {
    let body = |body: &str| format!("{TWO}fn main() {{\n  _ = {body}\n}}\n");
    let (first, second) = ("first: String", "second: String");
    let both = &["first:", "second:"][..];
    check_calls(&[
        (body("two(~)"), TWO_LABEL, first, both),
        (body("two(\"a\", ~)"), TWO_LABEL, second, &["second:"]),
        (
            body("two(first: \"a\", ~)"),
            TWO_LABEL,
            second,
            &["second:"],
        ),
        (
            body("two(second: \"b\", ~)"),
            TWO_LABEL,
            second,
            &["first:"],
        ),
        (body("two(\"a\", first: ~\"b\")"), TWO_LABEL, "", &[]),
        (
            body("two(first: \"a\", second: \"b\", first: ~\"c\")"),
            TWO_LABEL,
            "",
            &[],
        ),
    ]);
}

/// `uses` and `fails` start a clause only in a signature or a function type (`[kw.contextual]`).
/// After a variable of that name, all names are offered, also when a comment or a line break is
/// between.
#[test]
fn variables_named_as_a_clause_do_not_change_the_candidates() {
    let mut client = Client::initialize(&nav_files(), Some("/app"), Typecheck::default);
    client.open(MAIN, 1, TWO);
    let body = |body: &str| format!("{TWO}fn main() {{\n  {body}\n}}\n");
    let mut version = 1;
    let mut offers_fn = |text: String| {
        let (text, line, column) = cursor(&text);
        version += 1;
        client.change(MAIN, version, &text);
        let items = client.complete(MAIN, line, column).unwrap();
        labels(&items).contains(&"two")
    };
    for word in ["uses", "fails"] {
        for line in [
            "_ = NAME",
            "_ = 1 + NAME # keep",
            "two(\"a\", \"b\")\n  NAME",
        ] {
            let line = line.replace("NAME", word);
            assert!(
                offers_fn(body(&format!("{word} = 1\n  {line}\n  tw~"))),
                "{line}"
            );
        }
    }
    for clause in [
        "fn f() uses ~",
        "fn f() -> Int\n  uses ~",
        "fn f() -> List[Int] uses ~",
        "fn f(g: fn() -> Int uses ~",
        "fn f() -> Int fails ~",
        "fn f() -> Int\n  fails ~",
    ] {
        assert!(!offers_fn(format!("{TWO}{clause}")), "{clause}");
    }
    client.shutdown();
}

/// The labels offered in a call, and the kind of names offered after `use` and `with`, do not
/// depend on the comments before the cursor.
#[test]
fn comments_do_not_change_the_candidates() {
    let mut client = Client::initialize(&nav_files(), Some("/app"), Typecheck::default);
    client.open(MAIN, 1, TWO);
    for (i, (body, expected)) in [
        (
            "two(\n    # the first\n    ~\n  )",
            &["first:", "second:"][..],
        ),
        (
            "two(\n    # the first\n    fi~\n  )",
            &["first:", "second:"],
        ),
        (
            "two(\n    # a\n    first: \"a\\\\\", # x: y, z\n    ~\n  )",
            &["second:"],
        ),
        (
            "two(\n    # what to use\n    ~\n  )",
            &["first:", "second:"],
        ),
        ("two (~)", &["first:", "second:"]),
        ("two(first: ~)", &[]),
    ]
    .into_iter()
    .enumerate()
    {
        let (text, line, column) = cursor(&format!("{TWO}fn main() {{\n  {body}\n}}\n"));
        client.change(MAIN, i as i32 + 2, &text);
        let items = client.complete(MAIN, line, column).unwrap();
        let found: Vec<&str> = labels(&items)
            .into_iter()
            .filter(|label| label.ends_with(':'))
            .collect();
        assert_eq!(found, expected, "{body}");
        assert!(labels(&items).contains(&"two"), "{body}: {items:?}");
    }
    for (i, comment) in ["# what to use", "# what it uses", "# what to start with"]
        .into_iter()
        .enumerate()
    {
        let (text, line, column) = cursor(&format!("{TWO}fn main() {{\n  {comment}\n  ~\n}}\n"));
        client.change(MAIN, i as i32 + 20, &text);
        let items = client.complete(MAIN, line, column).unwrap();
        assert!(labels(&items).contains(&"two"), "{comment}: {items:?}");
    }
    client.shutdown();
}

const PIPE_MAIN: &str = "effect Logger {
  fn info(msg: String) -> ()
}

handler Quiet: Logger {
  fn info(msg) { () }
}

fn add(a: Int, b: Int) -> Int { a + b }

fn greet(s: String) {
  log <- Logger
  s |> log.info
  s |> log.info()
}

fn main() {
  xs = [1, 2, 3]
  ys = xs |> List.map(|x| x |> add(1))
  n = xs |> List.fold(from: 0, f: add)
  m = 1 |> add(2) |> add(3)
  k = add(1, 2) |> add(3)
  with Quiet { greet(\"a\") }
}
";

#[test]
fn signature_help_on_the_right_of_a_pipe() {
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", PIPE_MAIN)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let s = |label: &str, params: &[&str], active: Option<u32>| {
        Some((
            label.to_owned(),
            params.iter().map(|p| (*p).to_owned()).collect::<Vec<_>>(),
            active,
        ))
    };
    // The left side fills the first parameter, so it is left out.
    let add_b = s("add(b: Int) -> Int", &["b: Int"], Some(0));
    let f = "f: fn(A) -> B fails E(f) uses { R(f) }";
    assert_eq!(
        client.signature(MAIN, 18, 22),
        s(
            &format!("map({f}) -> List[B] fails E(f) uses {{ R(f) }}"),
            &[f],
            Some(0)
        )
    );
    // Nested in a lambda on the right of another pipe.
    assert_eq!(client.signature(MAIN, 18, 35), add_b);
    // The other parameters given by name.
    let f = "f: fn(B, A) -> B fails E(f) uses { R(f) }";
    let fold = format!("fold(from: B, {f}) -> B fails E(f) uses {{ R(f) }}");
    for (col, active) in [(22, 0), (32, 1), (34, 1)] {
        assert_eq!(
            client.signature(MAIN, 19, col),
            s(&fold, &["from: B", f], Some(active))
        );
    }
    // A chain of pipes.
    assert_eq!(client.signature(MAIN, 20, 15), add_b);
    assert_eq!(client.signature(MAIN, 20, 25), add_b);
    // A call on the left of a pipe keeps all its parameters.
    assert_eq!(
        client.signature(MAIN, 21, 10),
        s("add(a: Int, b: Int) -> Int", &["a: Int", "b: Int"], Some(0))
    );
    assert_eq!(client.signature(MAIN, 21, 23), add_b);
    // An operation of a capability value.
    assert_eq!(client.signature(MAIN, 13, 16), s("info() -> ()", &[], None));
    // The first parameter's label is not offered.
    let items = client.complete(MAIN, 19, 22).unwrap();
    let labels: Vec<&str> = labels(&items)
        .into_iter()
        .filter(|l| l.ends_with(':'))
        .collect();
    assert_eq!(labels, ["from:", "f:"]);
    // Naming the first parameter is an error, so no parameter is active.
    client.open(
        MAIN,
        1,
        &PIPE_MAIN.replace("List.fold(from: 0, f: add)", "List.fold(xs: "),
    );
    assert_eq!(
        client.signature(MAIN, 19, 26),
        s(&fold, &["from: B", f], None)
    );
    client.shutdown();
}

const MEMBER_MAIN: &str = "effect ReadFile {
  fn read() -> Int
}

effect Files {
  handler Open(path: String, max: Int): ReadFile
}

handler Wrap(inner: use ReadFile): ReadFile {
  init(fs: use Files) {
    Self(inner: fs.Open())
  }

  fn read() { self.inner.read() }
}

handler ByName(inner: use ReadFile): ReadFile {
  init {
    Self(inner: Files.Open())
  }

  fn read() { self.inner.read() }
}
";

/// A handler member opened inside an init through a capability (`fs.Open(`) has the signature
/// help and the argument labels of the member, as when it is opened through the name of its
/// effect (`Files.Open(`) (`[lsp.completion]`, issue #1069). Through the capability, it requires
/// the capability, not the effect by name (`[effect.with]`), and the capability is named by the
/// parameter of the init (`uses { fs }`), as hover names it (`[lsp.hover]`).
#[test]
fn signature_help_and_labels_of_handler_members() {
    let files = [("/app/Pome.toml", ""), (MAIN, MEMBER_MAIN)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    // Through a capability, and through the name of the effect.
    for (line, character, uses) in [(10, 24, "fs"), (18, 27, "Files")] {
        let (label, params, active) = client.signature(MAIN, line, character).unwrap();
        assert_eq!(
            label,
            format!("Open(path: String, max: Int) -> use ReadFile uses {{ {uses} }}"),
            "{line}"
        );
        assert_eq!(params, ["path: String", "max: Int"], "{line}");
        assert_eq!(active, Some(0), "{line}");
        let items = client.complete(MAIN, line, character).unwrap();
        assert_eq!(labels(&items)[..2], ["path:", "max:"], "{line}");
    }
    client.shutdown();
}

const GENERIC_MEMBER_MAIN: &str = "effect ReadFile {
  fn read() -> Int
}

effect Store[A] {
  handler Open(key: A): ReadFile
}

handler Wrap[A](inner: use ReadFile): ReadFile {
  init(s: use Store[A], key: A) {
    Self(inner: s.Open(key))
  }

  fn read() { self.inner.read() }
}

handler MemStore[A]: Store[A] {
  handler Open(n: Int): ReadFile {
    init(key: A) { Self(n: 1) }

    fn read() { self.n }
  }
}

effect Maker[A] {
  handler Make(key: A): ReadFile
}

handler Gen[A]: Maker[A] {
  handler Make(n: Int): ReadFile {
    init(key: A) {
      with s = MemStore[A] {
        file = s.Open(key)
        Self(n: file.read())
      }
    }

    fn read() { self.n }
  }
}
";

/// Inside the init of a handler with type parameters, and of an inner handler of one, the
/// signature help and the argument labels of a handler member opened through a capability name
/// the handler's type parameters as declared (`[lsp.completion]`). The set of the capability is
/// not named after them: a capability parameter of the init is named by the parameter.
#[test]
fn signature_help_and_labels_in_inits_of_generic_handlers() {
    let files = [("/app/Pome.toml", ""), (MAIN, GENERIC_MEMBER_MAIN)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    // In `Wrap[A]`, through a capability parameter of its init, and in the inner handler `Make`
    // of `Gen[A]`, through a capability that a with inside its init binds.
    for (line, character, uses) in [(10, 23, "s"), (32, 22, "s")] {
        let (label, params, _) = client.signature(MAIN, line, character).unwrap();
        assert_eq!(
            label,
            format!("Open(key: A) -> use ReadFile uses {{ {uses} }}"),
            "{line}"
        );
        assert_eq!(params, ["key: A"], "{line}");
        let items = client.complete(MAIN, line, character).unwrap();
        assert_eq!(
            items[0],
            (
                "key:".to_owned(),
                lsp::CompletionItemKind::PROPERTY,
                Some("A".to_owned())
            ),
            "{line}"
        );
    }
    client.shutdown();
}

const CHAIN_MAIN: &str = "type Point(x: Int, y: Int)
type Line(from: Point, to: Point)
type Box[A](value: A)

effect Clock {
  fn now() -> Point
}

fn main() {
  l = Line(from: Point(x: 1, y: 2), to: Point(x: 3, y: 4))
  b = Box(value: l)
  c <- Clock
  0
}
";

/// `a.b.` chains. The left of a nameless `.` never reaches type inference, so its type is found
/// by walking from the left.
#[test]
fn completion_after_dot_chains() {
    let files = [("/app/Pome.toml", ""), (MAIN, CHAIN_MAIN)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let with = |line: &str| CHAIN_MAIN.replace("  0\n", &format!("  {line}\n"));
    // A field of a field.
    client.open(MAIN, 1, &with("l.from."));
    let items = client.complete(MAIN, 12, 9).unwrap();
    assert_eq!(labels(&items), ["x", "y"]);
    // Fields of a generic type substitute the type arguments (`value` of `Box[Line]` is `Line`).
    client.change(MAIN, 2, &with("b.value.to."));
    assert_eq!(labels(&client.complete(MAIN, 12, 13).unwrap()), ["x", "y"]);
    // The return value of a capability's operation.
    client.change(MAIN, 3, &with("c.now()."));
    assert_eq!(labels(&client.complete(MAIN, 12, 10).unwrap()), ["x", "y"]);
    // Same with a partially typed name.
    client.change(MAIN, 4, &with("l.to.x"));
    assert_eq!(labels(&client.complete(MAIN, 12, 8).unwrap()), ["x", "y"]);
    client.shutdown();
}

/// After a handler value (`self.`), its fields are offered (spec 8.4).
#[test]
fn completion_of_handler_fields() {
    let src = "effect Users {\n  fn find(id: Int) -> String\n}\n\nhandler DbUsers(url: String, port: Int): Users {\n  init { Self(url: \"x\", port: 1) }\n  fn find(id) { self.url }\n}\n";
    let files = [("/app/Pome.toml", ""), (MAIN, src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let items = client.complete(MAIN, 6, 21).unwrap();
    assert_eq!(labels(&items), ["url", "port"]);
    client.shutdown();
}

/// At the start of a call argument, labels not yet written come first.
#[test]
fn completion_of_argument_labels() {
    let files = [("/app/Pome.toml", ""), (MAIN, CHAIN_MAIN)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let with = |line: &str| CHAIN_MAIN.replace("  0\n", &format!("  {line}\n"));
    let raw = |client: &mut Client, line: u32, character: u32| -> Vec<lsp::CompletionItem> {
        let id = client.request(Completion::METHOD, Client::position(MAIN, line, character));
        let result: Option<lsp::CompletionResponse> =
            serde_json::from_value(client.response(&id).response_result.unwrap()).unwrap();
        let Some(lsp::CompletionResponse::Array(mut items)) = result else {
            panic!("not an array");
        };
        items.sort_by(|a, b| a.sort_text.cmp(&b.sort_text));
        items
    };
    client.open(MAIN, 1, &with("Point("));
    let items = raw(&mut client, 12, 8);
    let first: Vec<_> = items[..2]
        .iter()
        .map(|i| {
            (
                i.label.as_str(),
                i.kind,
                i.detail.as_deref(),
                i.insert_text.as_deref(),
            )
        })
        .collect();
    let property = Some(lsp::CompletionItemKind::PROPERTY);
    assert_eq!(
        first,
        [
            ("x:", property, Some("Int"), Some("x: ")),
            ("y:", property, Some("Int"), Some("y: ")),
        ]
    );
    // Value candidates follow.
    assert!(items.iter().any(|i| i.label == "l"));
    // Written labels are not offered; still offered with a partially typed name.
    client.change(MAIN, 2, &with("Line(from: Point(x: 1, y: 2), t"));
    let items = client.complete(MAIN, 12, 33).unwrap();
    assert_eq!(
        items[0],
        (
            "to:".to_owned(),
            lsp::CompletionItemKind::PROPERTY,
            Some("Point".to_owned())
        )
    );
    assert!(!labels(&items).contains(&"from:"));
    // Not offered after a label (in value position).
    client.change(MAIN, 3, &with("Point(x: "));
    let items = client.complete(MAIN, 12, 11).unwrap();
    assert!(
        !labels(&items).iter().any(|l| l.ends_with(':')),
        "{items:?}"
    );
    // A nested call offers the inner call's labels.
    client.change(MAIN, 4, &with("Line(from: Point("));
    let items = client.complete(MAIN, 12, 19).unwrap();
    assert_eq!(labels(&items)[..2], ["x:", "y:"]);
    client.shutdown();
}

/// After `@`, the attributes a user can write; in the first argument of `@external` and
/// `@export`, the target names (`[lsp.completion]`).
#[test]
fn completion_of_attributes_and_targets() {
    let files = [("/app/Pome.toml", ""), (MAIN, "fn main() { () }\n")];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let attributes = [
        "external",
        "export",
        "entry",
        "test",
        "deprecated",
        "key",
        "tag",
    ];
    client.open(MAIN, 1, "@\nfn main() { () }\n");
    let items = client.complete(MAIN, 0, 1).unwrap();
    assert_eq!(labels(&items), attributes);
    assert!(
        items
            .iter()
            .all(|i| i.1 == lsp::CompletionItemKind::KEYWORD),
        "{items:?}"
    );
    // The same with a partially typed name; `intrinsic` and `internal` only in core.
    client.change(MAIN, 2, "@te\nfn main() { () }\n");
    assert_eq!(labels(&client.complete(MAIN, 0, 3).unwrap()), attributes);
    let targets = ["js", "wasm", "c"];
    client.change(MAIN, 3, "@external(\nfn f() -> ()\nfn main() { () }\n");
    let items = client.complete(MAIN, 0, 10).unwrap();
    assert_eq!(labels(&items), targets);
    assert!(
        items
            .iter()
            .all(|i| i.1 == lsp::CompletionItemKind::KEYWORD),
        "{items:?}"
    );
    client.change(
        MAIN,
        4,
        "@export( w, \"a\")\npub fn f() -> () { () }\nfn main() { () }\n",
    );
    assert_eq!(labels(&client.complete(MAIN, 0, 10).unwrap()), targets);
    // Not in the later arguments, nor in the argument of `@entry`.
    client.change(MAIN, 5, "@external(js, \nfn f() -> ()\nfn main() { () }\n");
    let items = client.complete(MAIN, 0, 14).unwrap();
    assert!(!labels(&items).contains(&"wasm"), "{items:?}");
    client.change(MAIN, 6, "@entry(\nfn main() { () }\n");
    let items = client.complete(MAIN, 0, 7).unwrap();
    assert!(!labels(&items).contains(&"wasm"), "{items:?}");
    client.shutdown();
}

/// Nothing inside a comment or a string; the inside of an interpolation is code.
#[test]
fn completion_not_in_comments_or_strings() {
    let src = "## doc nam @\nfn main() {\n  name = \"a\"\n  # nam @\n  s = \"nam #{nam} @\"\n  t = \"abc\n  ()\n}\n";
    let files = [("/app/Pome.toml", ""), (MAIN, src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    client.open(MAIN, 1, src);
    for (line, character) in [(0, 10), (0, 12), (3, 7), (3, 9), (4, 10), (4, 19), (5, 10)] {
        assert_eq!(
            client.complete(MAIN, line, character),
            Some(vec![]),
            "{line}:{character}"
        );
    }
    // Before the `#` of a comment, completion is as usual.
    let items = client.complete(MAIN, 3, 2).unwrap();
    assert!(labels(&items).contains(&"name"), "{items:?}");
    // Inside `#{ }`.
    let items = client.complete(MAIN, 4, 16).unwrap();
    assert!(labels(&items).contains(&"name"), "{items:?}");
    // After the closing quote.
    let items = client.complete(MAIN, 4, 20).unwrap();
    assert!(labels(&items).contains(&"name"), "{items:?}");
    client.shutdown();
}

const CLAUSE_MAIN: &str = "type Point(x: Int, y: Int)
enum Color { Red, Green }
error NotFound
error Timeout
trait Named {
  fn name(self) -> String
}
effect Db {
  fn get() -> Int
}
effect Log {
  fn info(msg: String) -> ()
}

fn main() {
  p = Point(x: 1, y: 2)
  0
}
";

/// A typed `{` asks for completion. It is answered where the brace opens names, and with nothing
/// where it opens a block; a request made by hand is answered in both (`[lsp.capabilities]`).
#[test]
fn completion_triggered_by_a_brace() {
    let files = [("/app/Pome.toml", ""), (MAIN, CLAUSE_MAIN)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    client.open(MAIN, 1, CLAUSE_MAIN);
    let typed = json!({ "triggerKind": 2, "triggerCharacter": "{" });
    for (version, (line, expected)) in (2..).zip([
        ("import Std.Command.{$}", Some("Command")),
        ("import Std.Command.{$", Some("Command")),
        ("fn f() -> () uses {$}", Some("Log")),
        ("fn f() -> () uses {$", Some("Log")),
        ("fn f(t: Tasks[Never, {$}]) -> ()", Some("Log")),
        ("fn f(t: Tasks[Never, {$", Some("Log")),
        ("fn f(p: Point) -> String { \"#{$}\" }", Some("p")),
        ("fn f() uses {$}", Some("Log")),
        ("fn f() -> Int fails E uses {$}", Some("Log")),
        ("fn f() -> List[Int] uses {$}", Some("Log")),
        ("fn f(g: fn() -> Int uses {$}) -> ()", Some("Log")),
        // A variable named `uses` before a block.
        ("fn f(uses: Bool) { if uses {$", None),
        ("fn f(uses: Bool) { if uses {$} }", None),
        ("fn f(uses: Bool) { if !uses {$} }", None),
        ("fn f(uses: Bool) { if True && uses {$} }", None),
        ("fn f(uses: Bool) { match uses {$} }", None),
        ("fn f() -> Int {$}", None),
        ("fn f() -> Int {$", None),
        ("fn f() -> () uses { Log } {$}", None),
        ("fn f(x: Bool) -> Int { if x {$} }", None),
        ("fn f(x: Bool) -> Int { match x {$} }", None),
        ("enum E {$}", None),
        ("effect E {$}", None),
        ("handler H: Log {$}", None),
        ("fn f() -> String { \"{$\" }", None),
        ("# a {$", None),
    ]) {
        let src = format!("{}\n{CLAUSE_MAIN}", line.replacen('$', "", 1));
        let column = u32::try_from(line.find('$').unwrap()).unwrap();
        client.change(MAIN, version, &src);
        let items = client.complete_with(MAIN, 0, column, &typed).unwrap();
        match expected {
            Some(name) => assert!(labels(&items).contains(&name), "{line}: {items:?}"),
            None => assert!(items.is_empty(), "{line}: {items:?}"),
        }
    }
    let src = format!("fn f() -> Int {{}}\n{CLAUSE_MAIN}");
    client.change(MAIN, 100, &src);
    let items = client.complete(MAIN, 0, 15).unwrap();
    assert!(labels(&items).contains(&"match"), "{items:?}");
    client.shutdown();
}

/// In clauses and types, only the names of one kind (`[lsp.completion]`). `$` in a line marks
/// the cursor; an indented line goes before the last expression of main, and any other line is
/// appended after the program.
#[test]
fn completion_in_clauses_and_types() {
    let files = [("/app/Pome.toml", ""), (MAIN, CLAUSE_MAIN)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    client.open(MAIN, 1, CLAUSE_MAIN);
    let mut version = 1;
    let mut at = |line: &str| {
        let src = if line.starts_with(' ') {
            CLAUSE_MAIN.replace("  0\n", &format!("{line}\n  0\n"))
        } else {
            format!("{CLAUSE_MAIN}\n{line}\n")
        };
        let cursor = src.find('$').unwrap();
        let before = &src[..cursor];
        let row = u32::try_from(before.matches('\n').count()).unwrap();
        let column = u32::try_from(cursor - before.rfind('\n').map_or(0, |i| i + 1)).unwrap();
        version += 1;
        client.change(MAIN, version, &src.replacen('$', "", 1));
        (line.to_owned(), client.complete(MAIN, row, column).unwrap())
    };
    type Items = (
        String,
        Vec<(String, lsp::CompletionItemKind, Option<String>)>,
    );
    let check = |(line, items): Items,
                 kinds: &[lsp::CompletionItemKind],
                 present: &[&str],
                 absent: &[&str]| {
        let names = labels(&items);
        for name in present {
            assert!(names.contains(name), "{line}: {name}: {names:?}");
        }
        for name in absent {
            assert!(!names.contains(name), "{line}: {name}: {names:?}");
        }
        assert!(
            items.iter().all(|i| kinds.contains(&i.1)),
            "{line}: {items:?}"
        );
    };
    let effects = ["Db", "Log"];
    let errors = ["NotFound", "Timeout"];
    let traits = ["Named", "Show"];
    let types = ["Point", "Color", "NotFound", "Int", "String", "List"];
    let general = ["main", "match", "p"];
    let interface = [lsp::CompletionItemKind::INTERFACE];
    let structs = [lsp::CompletionItemKind::STRUCT];
    let type_kinds = [
        lsp::CompletionItemKind::STRUCT,
        lsp::CompletionItemKind::ENUM,
        lsp::CompletionItemKind::MODULE,
    ];
    let not_effects: Vec<&str> = [&general[..], &errors, &["Named"]].concat();
    let not_errors: Vec<&str> = [&general[..], &effects, &["Point", "Color", "Named"]].concat();
    let not_traits: Vec<&str> = [&general[..], &effects, &["Point"]].concat();
    let not_types: Vec<&str> = [&general[..], &effects, &["Named", "Red"]].concat();
    // Inside the braces of `uses`, at any item.
    for line in [
        "fn f() -> Int uses { $",
        "fn f() -> Int uses { $ }",
        "fn f() -> Int uses { Db, $ }",
        "fn f() -> Int uses {\n  Db,\n  $\n}",
        "fn f(g: fn() -> Int uses { Db, $ }) -> Int",
    ] {
        check(at(line), &interface, &effects, &not_effects);
    }
    // An effect set as a type argument, and the effect of a handler.
    check(
        at("fn f(x: Tasks[E, { $"),
        &interface,
        &effects,
        &not_effects,
    );
    check(at("handler Quiet: $"), &interface, &effects, &not_effects);
    check(
        at("handler Quiet(n: Int): $"),
        &interface,
        &effects,
        &not_effects,
    );
    // The effect of a handler with type parameters (`[effect.handler]`).
    check(
        at("handler Quiet[A]: $"),
        &interface,
        &effects,
        &not_effects,
    );
    check(
        at("handler Quiet[A](n: A): $"),
        &interface,
        &effects,
        &not_effects,
    );
    // A bound of a type parameter of a handler.
    check(at("handler Quiet[A: $"), &interface, &traits, &not_traits);
    // After `fails`, and after `|` in its error set.
    for line in [
        "fn f() -> Int fails $",
        "fn f() -> Int fails NotFound | $",
        "fn f() -> Int fails NotFound | $ uses { Db }",
        "fn f() -> Int fails NotFound\n  | $",
        "fn f(g: fn() -> Int fails $) -> Int",
    ] {
        check(at(line), &structs, &errors, &not_errors);
    }
    // The trait of an impl, supertraits, bounds and derive.
    for line in [
        "impl Point: $",
        "impl Point: $ {\n}",
        "trait Tagged: $",
        "trait Tagged: Named + $",
        "fn f[A: $](a: A) -> Int",
        "fn f[A: Named + $](a: A) -> Int",
        "type Tag(a: Int) derive $",
        "type Tag(a: Int) derive Eq, $",
    ] {
        check(at(line), &interface, &traits, &not_traits);
    }
    // Types: parameters, fields, return types, bindings, consts and type arguments.
    for line in [
        "fn f(a: $",
        "fn f(a: Int, b: $) -> Int",
        "fn f[A](a: $",
        "fn f() -> $",
        "fn f(a: Int) -> $ {\n}",
        "fn f(g: fn($",
        "fn f(g: fn(Int) -> $",
        "fn f(a: List[$",
        "fn f(a: Map[Int, $",
        "type Tag(a: $",
        "error Bad(a: Int, b: $",
        "enum Shape { Dot(a: $",
        "enum Shape { Dot($",
        "const C: $",
        "  q: $",
        // The type arguments of an item of `with` and of the right of `by` (`[effect.with]`).
        "  with Quiet[$",
        "  with Quiet[Int, $",
        "  with Audit by Quiet[$",
    ] {
        check(at(line), &type_kinds, &types, &not_types);
    }
    // Value positions stay unrestricted: a named argument, a match arm, a list, a call argument.
    for line in [
        "  Point(x: $",
        "  match p { Point(x:, y:) -> $ }",
        "  [$",
        "  other($",
    ] {
        let (_, items) = at(line);
        let names = labels(&items);
        for name in ["p", "main", "match"] {
            assert!(names.contains(&name), "{line}: {name}: {names:?}");
        }
    }
    client.shutdown();
}

/// After `derive`, the derivable traits of std are offered once they are imported
/// (`[trait.derive]`, `[lsp.completion]`).
#[test]
fn completion_of_derive_offers_the_imported_traits_of_std() {
    let imported = "import Std.Dynamic.{Decode, Encode, ObjectKey}\nimport Std.Shape.{Shaped}\n\ntype Tag(a: Int) derive Eq, \n";
    let files = [("/app/Pome.toml", ""), (MAIN, imported)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    client.open(MAIN, 1, imported);
    let items = client.complete(MAIN, 3, 28).unwrap();
    let names = labels(&items);
    for name in ["Encode", "Decode", "ObjectKey", "Shaped", "Show"] {
        assert!(names.contains(&name), "{name}: {names:?}");
    }
    let plain = "type Tag(a: Int) derive Eq, \n";
    client.change(MAIN, 2, plain);
    let items = client.complete(MAIN, 0, 28).unwrap();
    let names = labels(&items);
    assert!(!names.contains(&"Encode"), "{names:?}");
    assert!(names.contains(&"Show"), "{names:?}");
    client.shutdown();
}

/// After `E.`, the variants of the enum E: one of the module, one imported by name, one of the
/// Prelude, and one qualified by its module (`Lexer.Token.`). Hover and go to definition work on
/// both parts of `E.V` (`[data.enum]`).
#[test]
fn variants_qualified_by_enum() {
    let main = "import Lexer\nimport Lexer.{Kind}\n\nenum Shape {\n  Circle(radius: Float)\n  Empty\n}\n\nfn main() {\n  s = Shape.Empty\n  ()\n}\n";
    let files = [
        ("/app/Pome.toml", ""),
        ("/app/src/main.emel", main),
        (
            "/app/src/lexer.emel",
            "pub enum Token {\n  Word\n  Space\n}\n\npub enum Kind {\n  Word\n  Number\n}\n",
        ),
    ];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    client.open(MAIN, 1, main);
    // Hover on the variant shows its type; definition goes to the variant and to the enum.
    let text = match client.hover(MAIN, 9, 13).map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    assert!(text.contains("Shape"), "{text}");
    assert_eq!(
        client.definition(MAIN, 9, 13),
        super::location(MAIN, (5, 2), (5, 7))
    );
    assert_eq!(
        client.definition(MAIN, 9, 7),
        super::location(MAIN, (3, 5), (3, 10))
    );
    let after = |client: &mut Client, version: i32, left: &str| {
        let src = main.replace("  s = Shape.Empty\n", &format!("  s = {left}.\n"));
        client.change(MAIN, version, &src);
        let column = 6 + left.len() as u32 + 1;
        labels(&client.complete(MAIN, 9, column).unwrap())
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(after(&mut client, 2, "Shape"), ["Circle", "Empty"]);
    assert_eq!(after(&mut client, 3, "Kind"), ["Word", "Number"]);
    assert_eq!(
        after(&mut client, 4, "Ordering"),
        ["Less", "Equal", "Greater"]
    );
    assert_eq!(after(&mut client, 5, "Lexer.Token"), ["Word", "Space"]);
    client.shutdown();
}

/// `[lsp.completion]`, `[data.basic]`: what an experimental feature declares in the core is
/// offered only when the project enables the feature, after a module and in scope.
#[test]
fn completion_hides_the_names_of_disabled_features() {
    let src = |line: &str| format!("fn f() {{\n  {line}\n}}\n");
    for (manifest, enabled) in [
        ("", false),
        ("[experimental]\noption-error-operators = true\n", true),
    ] {
        let main = src("()");
        let files = [("/app/Pome.toml", manifest), (MAIN, main.as_str())];
        let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
        client.open(MAIN, 1, &main);
        for (version, (line, shown, experimental)) in
            [("Option.", "map", "Missing"), ("O", "Some", "Ok")]
                .into_iter()
                .enumerate()
        {
            client.change(MAIN, version as i32 + 2, &src(line));
            let items = client.complete(MAIN, 1, 2 + line.len() as u32).unwrap();
            let names = labels(&items);
            assert!(names.contains(&shown), "{line}: {names:?}");
            assert_eq!(names.contains(&experimental), enabled, "{line}: {names:?}");
        }
        client.shutdown();
    }
}

/// `[lsp.completion]` (experimental `markup`): `#` in the text is not a comment, so the interpolation
/// after it is completed, and an opening tag offers the attributes that it does not have yet.
#[test]
fn completion_in_markup() {
    const PATH: &str = "/app/src/main.emelx";
    let src = "\
effect Count {
  fn get() -> Int
}

fn text(s: String) -> String { s }
fn button(on_click: fn() -> Int, title: fn() -> String, children: List[fn() -> String]) -> String {
  \"\"
}

fn f(count: use Count) -> String {
  <button title=\"t\" >#{count.}</button>
}
fn g(name: String) -> String {
  <>uses {nam}</>
}
fn fragment(children: List[fn() -> String]) -> String { \"\" }
fn main() {}
";
    let enabled = "[experimental]\nmarkup = true\n";
    let files = [("/app/Pome.toml", enabled), (PATH, src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    client.open(PATH, 1, src);
    let line = |text: &str| src.lines().position(|l| l.contains(text)).unwrap() as u32;
    let row = line("<button title");
    let col = |text: &str| {
        let l = src.lines().nth(row as usize).unwrap();
        (l.find(text).unwrap() + text.len()) as u32
    };
    let items = client.complete(PATH, row, col("count.")).unwrap();
    assert_eq!(labels(&items), ["get"]);
    let items = client.complete(PATH, row, col("\"t\" ")).unwrap();
    assert_eq!(labels(&items), ["on_click"]);
    // The text before a hole is not code.
    let items = client.complete(PATH, line("uses {nam}"), 13).unwrap();
    assert!(labels(&items).contains(&"name"));
    client.shutdown();
}

/// `[lsp.completion]` (experimental `markup`): in a tag that has no end yet, the names in the code
/// after it are not attributes that are written.
#[test]
fn completion_in_an_unfinished_tag() {
    const PATH: &str = "/app/src/main.emelx";
    let complete = |tag: &str, column: u32| {
        let src = format!(
            "fn b(size: fn() -> Int, title: fn() -> Int) -> Int {{ size() + title() }}\nfn f() -> Int {{\n  {tag}\n}}\nfn title() -> Int {{ 1 }}\nfn main() {{}}\n"
        );
        let enabled = "[experimental]\nmarkup = true\n";
        let files = [("/app/Pome.toml", enabled), (PATH, src.as_str())];
        let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
        client.open(PATH, 1, &src);
        let items = client.complete(PATH, 2, column).unwrap();
        let found: Vec<String> = labels(&items).iter().map(|l| l.to_string()).collect();
        client.shutdown();
        found
    };
    assert_eq!(complete("<b ", 5), ["size", "title"]);
    assert_eq!(complete("<b ti", 7), ["size", "title"]);
    assert_eq!(complete("<b size={1} ti", 16), ["title"]);
    // The attributes after the cursor in the tag count.
    assert_eq!(complete("<b  size={1}", 5), ["title"]);
    assert_eq!(complete("<b  size={1} />", 5), ["title"]);
}
