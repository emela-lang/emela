//! Inlay hints and semantic tokens.

use emela_driver::{ParseOnly, Typecheck};
use lsp_types as lsp;

use super::{Client, Disk, MAIN, Token, assert_no_errors, codes, range};

#[test]
fn scrolling_and_switching_files_show_only_current_inlay_hints() {
    let util = "/app/src/util.emel";
    let disk = Disk::new(&[
        ("/app/Pome.toml", ""),
        (MAIN, "import Util\n\nfn main() {\n  v = Util.u()\n  v\n}\n"),
        (util, "pub fn u() -> Int { 1 }\n"),
    ]);
    let mut client = Client::initialize_on(
        disk.clone(),
        Some("/app"),
        serde_json::json!({}),
        Typecheck::default,
    );
    let binding = range((3, 3), (3, 3));
    assert_eq!(
        client.inlay_hints_in(MAIN, binding),
        Some(vec![(3, 3, ": Int".into(), false)])
    );
    assert_eq!(
        client.inlay_hints_in(MAIN, range((0, 0), (2, 9))),
        Some(vec![(2, 9, "-> Int".into(), true)])
    );
    assert_eq!(client.inlay_hints(util), Some(vec![]));
    assert_eq!(client.inlay_hints(MAIN).unwrap().len(), 2);

    // The source of main did not change. Its inferred types depend on the file on disk.
    disk.write(util, "pub fn u() -> String { \"\" }\n");
    assert_eq!(
        client.inlay_hints_in(MAIN, binding),
        Some(vec![(3, 3, ": String".into(), false)])
    );
    client.shutdown();
}

/// Shows the unwritten types, E and R inline (spec 9.3).
#[test]
fn inlay_hints_show_types_errors_and_effects() {
    let src = "error NotFound(id: Int)

fn find(id: Int) -> Int fails NotFound {
  if id > 0 { id } else { fail NotFound(id:) }
}

effect Logger {
  fn info(msg: String) -> ()
}

handler Quiet: Logger {
  fn info(msg) { () }
}

fn greet() {
  log <- Logger
  log.info(\"hi\")
  n = find(1)
  List.map([n], |x| x)
}

fn main() {
  with Quiet { greet() }
}
";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    assert_eq!(
        emela_lsp::capabilities().inlay_hint_provider,
        Some(lsp::OneOf::Left(true))
    );
    let hint = |line, col, label: &str, padding| (line, col, label.to_owned(), padding);
    assert_eq!(
        client.inlay_hints(MAIN).unwrap(),
        [
            // Parameter types of a handler operation.
            hint(11, 13, ": String", false),
            // An omitted annotation, including invisible sets.
            hint(14, 10, "-> List[Int] fails NotFound uses { Logger }", true),
            // E and R of a call in statement position.
            hint(16, 16, "uses { Logger }", true),
            // The type of a binding (not shown for the capability `log`).
            hint(17, 3, ": Int", false),
            hint(17, 13, "fails NotFound", true),
            // Lambda parameters, after the name inside the bars (`|x: Int|`). Calls with neither
            // E nor R get no hint.
            hint(18, 18, ": Int", false),
            hint(21, 9, "-> List[Int] fails NotFound", true),
            // A call inside `with` shows R.
            hint(22, 22, "fails NotFound uses { Logger }", true),
        ]
    );
    // Written annotations get no hints. Frontends without types give none.
    client.shutdown();
    let mut client = Client::initialize(&files, Some("/app"), ParseOnly::new);
    assert_eq!(client.inlay_hints(MAIN), Some(vec![]));
    client.shutdown();
}

/// The type arguments of an item follow the name of its handler, also after the name of a module,
/// and the type parameters in a hint are named as in the definition around it
/// (`[lsp.inlay-hint]`, `[type.inference]`).
#[test]
fn inlay_hints_name_type_parameters() {
    let lib = "\
pub effect Cell[S] {
  fn get() -> S
}

pub handler Memory[S](value: S): Cell[S] {
  init(value: S) { Self(value:) }
  fn get() { self.value }
}
";
    let src = "\
import Lib
import Std.State

layer Kept { Lib.Memory(value: \"a\") }

fn copy[A](a: A) -> A {
  with m = Lib.Memory(value: [a]) { a }
}

effect Db {
  fn query(q: String) -> Int
}

handler Asks[S](val: S, db: use Db): Lib.Cell[S] {
  init(val: S, db: use Db) {
    saved = val
    ask = || db.query(\"a\")
    ask()
    Self(val: saved, db:)
  }
  fn get() {
    saved = [self.val]
    self.val
  }
}

trait Shows {
  fn shows(self) -> String
  fn both(self) -> (Self, String) {
    same = self
    (same, self.shows())
  }
}

type Box[A](val: A)

impl Box[A: Shows]: Shows {
  fn shows(self) {
    inner = self.val
    inner.shows()
  }
}

fn main() {
  with s = State.State(1) { s.get() }
}
";
    let files = [
        ("/app/Pome.toml", ""),
        ("/app/src/main.emel", src),
        ("/app/src/lib.emel", lib),
    ];
    assert_no_errors(&files);
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    assert_eq!(
        shown_in(src, client.inlay_hints(MAIN).unwrap()),
        [
            "layer Kept { Lib.Memory‹[String]›(value: \"a\") }",
            "with m = Lib.Memory‹[List[A]]›(value: [a]) { a }",
            "saved‹: S› = val",
            "ask‹: fn() -> Int uses { db }› = || db.query(\"a\")",
            "ask()‹uses { db }›",
            "saved‹: List[S]› = [self.val]",
            "same‹: Self› = self",
            "fn shows(self‹: Box[A]›) {",
            "inner‹: A› = self.val",
            "fn main()‹-> Int› {",
            "with s = State.State‹[Int]›(1) { s.get()‹uses { s }› }",
        ]
    );
    client.shutdown();
}

/// What a `for` is lowered to is not written (`[fn.loop]`), nor is the block that binds the pattern
/// of a parameter (`[fn.decl]`): neither gets a hint. The generator of a `for` is no capability
/// value to mark either.
#[test]
fn hints_and_tokens_only_of_what_is_written() {
    let src = "\
import Std.Generator.{Yield}

fn numbers(out: use Yield[Int, ()]) -> () { out.yield(1) }

fn sums(pairs: List[(Int, Int)], out: use Yield[Int, ()]) -> () {
  pairs.each(|(a, b)| out.yield(a + b))
  pairs.each(|(a, b)| { out.yield(a + b) })
}

fn main() {
  for n <- numbers { if n > 3 { break } }
  for n <- |to| to.yield(1) { _ = dbg(n) }
}
";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    assert_no_errors(&files);
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    assert_eq!(
        shown_in(src, client.inlay_hints(MAIN).unwrap()),
        [
            "fn numbers(out: use Yield[Int, ()]) -> ()‹uses { out }› { out.yield(1)‹uses { out }› }",
            "fn sums(pairs: List[(Int, Int)], out: use Yield[Int, ()]) -> ()‹uses { out }› {",
            "pairs.each(|(a, b)‹: (Int, Int)›| out.yield(a + b))‹uses { out }›",
            "pairs.each(|(a, b)‹: (Int, Int)›| { out.yield(a + b)‹uses { out }› })‹uses { out }›",
            "fn main()‹-> () uses { Io }› {",
            "for n‹: Int› <- numbers { if n > 3 { break } }",
            "for n‹: Int› <- |to| to.yield(1) { _ = dbg(n)‹uses { Io }› }",
        ]
    );
    let marked: Vec<(u32, &str)> = client
        .semantic_tokens(MAIN, None)
        .unwrap()
        .into_iter()
        .map(|(line, start, len, ..)| {
            let text = src.lines().nth(line as usize).unwrap();
            (line, &text[start as usize..(start + len) as usize])
        })
        .collect();
    assert_eq!(
        marked,
        [
            (2, "out"),
            (2, "out"),
            (4, "out"),
            (5, "out"),
            (6, "out"),
            (11, "to"),
            (11, "to"),
        ]
    );
    client.shutdown();
}

/// The lines of `src` that have hints, with the hints between `‹` and `›`.
fn shown_in(src: &str, hints: Vec<(u32, u32, String, bool)>) -> Vec<String> {
    let mut lines: Vec<String> = src.lines().map(str::to_owned).collect();
    // From the last hint of a line, so that the columns of the others stay.
    for (line, column, label, _) in hints.iter().rev() {
        lines[*line as usize].insert_str(*column as usize, &format!("‹{label}›"));
    }
    lines
        .into_iter()
        .filter(|line| line.contains('‹'))
        .map(|line| line.trim_start().to_owned())
        .collect()
}

const CAPABILITY_MAIN: &str = "effect Logger {
  fn info(msg: String) -> ()
}

handler Quiet: Logger {
  fn info(msg) { () }
}

handler Loud: Logger {
  fn info(msg) { () }
}

fn greet(names: List[String]) {
  with log = Logger {
    List.map(names, |n| log.info(\"hi #{n}\"))
    logger <- Logger
    logger.info(\"bye\")
  }
}

fn main() {
  with Quiet {
    with outer = Logger {
      with Loud {
        inner <- Logger
        inner.info(\"a\")
        outer.info(\"b\")
      }
      greet([\"x\"])
    }
  }
}
";

/// The variable type with the `capability` modifier (bit 0).
fn cap(line: u32, col: u32, len: u32) -> Token {
    (line, col, len, 0, 1)
}

/// Capability values (spec 8.2) are marked where bound and where used, including inside closures
/// and nested `with`. Nothing else is marked.
#[test]
fn semantic_tokens_mark_capability_values() {
    let files = [
        ("/app/Pome.toml", ""),
        ("/app/src/main.emel", CAPABILITY_MAIN),
    ];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let Some(lsp::SemanticTokensServerCapabilities::SemanticTokensOptions(options)) =
        emela_lsp::capabilities().semantic_tokens_provider
    else {
        panic!("no semantic tokens options");
    };
    assert_eq!(
        options.legend.token_types,
        [lsp::SemanticTokenType::VARIABLE]
    );
    assert_eq!(
        options.legend.token_modifiers,
        [lsp::SemanticTokenModifier::new("capability")]
    );
    assert_eq!(options.range, Some(true));
    assert_eq!(
        client.semantic_tokens(MAIN, None).unwrap(),
        [
            // The binding and its use in a closure.
            cap(13, 7, 3),
            cap(14, 24, 3),
            cap(15, 4, 6),
            cap(16, 4, 6),
            // Nested `with`: both the outer value and the inner alias.
            cap(22, 9, 5),
            cap(24, 8, 5),
            cap(25, 8, 5),
            cap(26, 8, 5),
        ]
    );
    // A range gets only the tokens inside it.
    assert_eq!(
        client
            .semantic_tokens(MAIN, Some(range((24, 0), (26, 0))))
            .unwrap(),
        [cap(24, 8, 5), cap(25, 8, 5)]
    );
    client.shutdown();
    // Frontends without types give none.
    let mut client = Client::initialize(&files, Some("/app"), ParseOnly::new);
    assert_eq!(client.semantic_tokens(MAIN, None), Some(vec![]));
    client.shutdown();
}

/// Errors elsewhere in the file do not hide the capability values that can still be told.
#[test]
fn semantic_tokens_survive_errors() {
    let src = "effect Logger {
  fn info(msg: String) -> ()
}

fn greet() {
  log = use Logger
  n: Int = \"not an int\"
  log.info(missing)
  bad = use Nope
  bad.info(\"x\")
}

fn broken( {
";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    // Syntax, name and type errors.
    let published = codes(&client.diagnostics());
    for code in ["E1101", "E2101", "E3001", "E4410"] {
        assert!(published.iter().any(|c| c == code), "{published:?}");
    }
    assert_eq!(
        client.semantic_tokens(MAIN, None).unwrap(),
        [
            cap(5, 2, 3),
            cap(7, 2, 3),
            // `use E` is not an expression (E4410), but its variable is still a capability value,
            // also when the effect is unknown.
            cap(8, 2, 3),
            cap(9, 2, 3),
        ]
    );
    client.shutdown();
}

/// An effect alias (`[effect.use]`) is marked as a capability where it is declared and where it
/// is the receiver of an operation, inside closures too.
#[test]
fn semantic_tokens_mark_effect_aliases() {
    let src = "effect Logger {
  fn info(msg: String) -> ()
}

fn greet() {
  log <- Logger
  log.info(\"a\")
  List.each([1], |n| log.info(\"#{n}\"))
}
";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    assert_eq!(
        client.semantic_tokens(MAIN, None).unwrap(),
        [cap(5, 2, 3), cap(6, 2, 3), cap(7, 21, 3)]
    );
    client.shutdown();
}

/// An effect alias written as an argument (`[effect.use]`) has the hover, the definition and the
/// rename of the alias, and the call has the hints that its type gives it. Nothing shows the
/// capability that is made for the call, whose R would be a name that is not in the program.
#[test]
fn effect_aliases_as_arguments() {
    let src = "effect Logger {
  fn info(msg: String) -> ()
}

effect Audit of Logger

fn size(log: use Logger) -> Int { 1 }

fn greet() {
  log <- Logger
  audit <- Audit
  log.info(\"a\")
  x = size(log)
  audit |> size
  size(log:)
}
";
    let files = [("/app/Pome.toml", ""), (MAIN, src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    // As the receiver of an operation, by position, with the label alone.
    for (line, col) in [(11, 2), (12, 11), (14, 7)] {
        let hover = client.hover(MAIN, line, col).unwrap();
        assert_eq!(hover.range, Some(range((line, col), (line, col + 3))));
        assert_eq!(
            text(Some(hover)),
            "```emela\nuse Logger\ncapabilities: Logger\nuses { Logger }\n```"
        );
        let definition = client.definition(MAIN, line, col).unwrap();
        assert_eq!(definition.range, range((9, 2), (9, 5)));
        let edit = |s, e, text: &str| (MAIN.to_owned(), range(s, e), text.to_owned());
        assert_eq!(
            client.rename(MAIN, line, col, "l"),
            Ok(vec![
                edit((9, 2), (9, 5), "l"),
                edit((11, 2), (11, 5), "l"),
                edit((12, 11), (12, 14), "l"),
                edit((14, 7), (14, 10), "log: l"),
            ])
        );
    }
    // On the left of a pipe, for a label.
    assert_eq!(
        text(client.hover(MAIN, 13, 2)),
        "```emela\nuse Audit\ncapabilities: Audit\nuses { Audit }\n```"
    );
    // The function and the call.
    assert_eq!(
        text(client.hover(MAIN, 12, 7)),
        "```emela\nsize: fn(use Logger) -> Int\n```"
    );
    assert_eq!(
        text(client.hover(MAIN, 14, 6)),
        "```emela\nInt\nuses { Logger }\n```"
    );
    let hint = |line, col, label: &str, padding| (line, col, label.to_owned(), padding);
    assert_eq!(
        client.inlay_hints(MAIN).unwrap(),
        [
            hint(8, 10, "-> Int uses { Logger, Audit }", true),
            hint(11, 15, "uses { Logger }", true),
            hint(12, 3, ": Int", false),
            hint(12, 15, "uses { Logger }", true),
            hint(13, 15, "uses { Audit }", true),
            hint(14, 12, "uses { Logger }", true),
        ]
    );
    assert_eq!(
        client.semantic_tokens(MAIN, None).unwrap(),
        [
            cap(6, 8, 3),
            cap(9, 2, 3),
            cap(10, 2, 5),
            cap(11, 2, 3),
            cap(12, 11, 3),
            cap(13, 2, 5),
            cap(14, 7, 3),
        ]
    );
    client.shutdown();
}
