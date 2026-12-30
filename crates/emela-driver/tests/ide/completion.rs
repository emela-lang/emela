//! Completion in programs that are being written.

use std::path::Path;

use emela_driver::{Completion, CompletionKind, Frontend, Input, MemoryFiles, check};
use line_index::TextSize;

type Typecheck = emela_driver::Typecheck;

/// The candidates at the `‸` in `text`.
fn complete(text: &str) -> Vec<Completion> {
    complete_with("", text)
}

/// [`complete`] in a Pome with this `Pome.toml`.
fn complete_with(manifest: &str, text: &str) -> Vec<Completion> {
    let (before, after) = text.split_once('‸').unwrap();
    let text = format!("{before}{after}");
    let fs = MemoryFiles::new([
        ("/app/Pome.toml", manifest),
        ("/app/src/main.emel", text.as_str()),
    ]);
    let input = Input::resolve(&fs, Path::new("/app")).unwrap();
    let (analysis, program) = check(&fs, &input, &mut Typecheck::default());
    let file = analysis
        .sources
        .file_id(Path::new("/app/src/main.emel"))
        .unwrap();
    Typecheck::complete(&program.unwrap(), &analysis, file, TextSize::of(before))
}

fn labels(text: &str) -> Vec<String> {
    complete(text).into_iter().map(|c| c.label).collect()
}

/// The variables among the candidates.
fn locals(text: &str) -> Vec<String> {
    complete(text)
        .into_iter()
        .filter(|c| c.kind == CompletionKind::Local)
        .map(|c| c.label)
        .collect()
}

const LOG: &str = "effect Log {\n  fn log(msg: String) -> ()\n}\n\nhandler Quiet: Log {\n  fn log(msg) { () }\n}\n\n";

#[test]
fn members_after_the_dot_of_any_expression() {
    let at = |body: &str| {
        labels(&format!(
            "const LIMITS = [1, 2]\n\ntype Pt(x: Int, y: Int)\n\nfn main() {{\n  xs = [1, 2]\n  {body}\n}}\n"
        ))
    };
    let after = |left: &str| at(&format!("{left}‸"));
    let of_list = after("xs.");
    assert!(of_list.contains(&"map".to_owned()), "{of_list:?}");
    for left in [
        "xs.fi",
        "xs .",
        "xs.map(|x| x + 1).",
        "xs.map(|x| x + 1)\n    .",
        "xs.map(|x| x + 1)\n    .fi",
        "xs.map(|x| x + 1) # and then\n    .",
        "(xs).",
        "[1, 2].",
        "LIMITS.",
    ] {
        assert_eq!(after(left), of_list, "{left}");
    }
    assert!(after("\"abc\".").contains(&"split".to_owned()));
    for left in [
        "Pt(x: 1, y: 2).",
        "(if True { Pt(x: 1, y: 2) } else { Pt(x: 2, y: 1) }).",
    ] {
        assert_eq!(after(left), ["x", "y"], "{left}");
    }
    // A decimal point.
    assert_eq!(after("1."), [""; 0]);
}

/// The `=` of the next line makes the expression the left side of a binding, and `ensure` before it
/// a pattern.
#[test]
fn members_in_a_call_that_is_not_closed_before_a_binding() {
    let at = |line: &str| -> Vec<String> {
        let text = format!(
            "type Pt(x: Int, y: Int)\n\n\
             fn main() {{\n  xs = [1, 2]\n  p = Pt(x: 1, y: 2)\n  {line}‸\n  n = 1\n}}\n"
        );
        let found = complete_with("[experimental]\nensure = true\n", &text);
        found.into_iter().map(|c| c.label).collect()
    };
    let of_list = at("dbg(\"#{xs.");
    assert!(of_list.contains(&"map".to_owned()), "{of_list:?}");
    for line in [
        "dbg(\"#{xs.map(|x| x + 1).",
        "dbg(\"#{xs.reverse().",
        "dbg(xs.",
        "dbg(xs.map(|x| x + 1).",
        "dbg((1, xs.",
        "dbg([..xs.",
        "[1, ..xs.",
        "Some([xs.",
        "Some(..xs.",
        "ensure dbg(xs.",
        "ensure dbg(\"#{xs.",
    ] {
        assert_eq!(at(line), of_list, "{line}");
    }
    let of_int = at("dbg(\"#{xs.length().");
    assert!(of_int.contains(&"checked_add".to_owned()), "{of_int:?}");
    for line in [
        "dbg(-xs.length().",
        "xs.map(|x| x.",
        "dbg(\"#{xs.map(|x| x.",
        "xs.fold(0, |sum, x| sum + x.",
        "dbg(xs.map(|x| {\n    y = x\n    dbg(y.",
    ] {
        assert_eq!(at(line), of_int, "{line}");
    }
    for line in ["dbg(p.", "Pt(x: 3, ..p.", "dbg(Pt(x: 3, ..p."] {
        assert_eq!(at(line), ["x", "y"], "{line}");
    }
}

/// Type inference does not reach an argument of a call with an error.
#[test]
fn members_of_a_variable_without_a_typed_expression() {
    let at = |body: &str| labels(&format!("fn main() {{\n  xs = [1, 2]\n  {body}\n}}\n"));
    let of_list = at("xs.‸");
    assert!(of_list.contains(&"map".to_owned()), "{of_list:?}");
    for body in [
        "loop go(xs.‸) { () }",
        "dbg(xs.‸, ..xs)",
        "dbg([..xs.‸, ..xs])",
    ] {
        assert_eq!(at(body), of_list, "{body}");
    }
}

#[test]
fn operations_after_the_dot_of_an_effect_alias() {
    for left in ["log.", "(use Log)."] {
        let text =
            format!("{LOG}fn main() {{\n  with Quiet {{\n    log <- Log\n    {left}‸\n  }}\n}}\n");
        assert_eq!(labels(&text), ["log"], "{left}");
    }
}

/// The types of the variables name the type parameters of the definition around: in the default
/// function of a trait, a function of an impl, and an init, whose capabilities are numbered apart.
#[test]
fn types_of_variables_name_the_type_parameters_around() {
    let detail = |text: &str, name: &str| {
        let found = complete(text).into_iter().find(|c| c.label == name);
        found.unwrap().detail.unwrap()
    };
    let shows = "trait Shows {\n  fn shows(self) -> String\n}\n\n";
    let texts = [
        (
            "trait Twice {\n  fn twice(self) -> (Self, Self) {\n    it = (self, self)\n    ‸\n    it\n  }\n}\n",
            "(Self, Self)",
        ),
        (
            "type Box[A](val: A)\n\nimpl Box[A: Shows]: Shows {\n  fn shows(self) {\n    it = [self.val]\n    ‸\n    self.val.shows()\n  }\n}\n",
            "List[A]",
        ),
        (
            "effect Cell[S] {\n  fn get() -> S\n}\n\neffect Db {\n  fn query() -> Int\n}\n\nhandler Kept[S](val: S, db: use Db): Cell[S] {\n  init(val: S, db: use Db) {\n    it = [val]\n    ‸\n    Self(val:, db:)\n  }\n  fn get() { self.val }\n}\n",
            "List[S]",
        ),
        (
            "effect Cell[S] {\n  fn get() -> S\n}\n\nhandler Kept[S](val: S): Cell[S] {\n  init(val: S) { Self(val:) }\n  fn get() {\n    it = [self.val]\n    ‸\n    self.val\n  }\n}\n",
            "List[S]",
        ),
    ];
    for (text, expected) in texts {
        assert_eq!(detail(&format!("{shows}{text}"), "it"), expected, "{text}");
    }
}

#[test]
fn functions_after_the_dot_of_an_imported_trait() {
    assert_eq!(
        labels("import Std.Shape.{Shaped}\n\nfn main() {\n  Shaped.‸\n}\n"),
        ["shape_in", "shape"]
    );
}

/// `..` is followed by a value, not by a member.
#[test]
fn values_after_a_spread() {
    for value in ["[1, ..‸]", "[1, ..r‸]", "Pt(x: 1, ..‸)", "Pt(x: 1, ..r‸)"] {
        assert_eq!(
            locals(&format!(
                "type Pt(x: Int, y: Int)\n\nfn main() {{\n  rest = [2]\n  _ = {value}\n}}\n"
            )),
            ["rest"],
            "{value}"
        );
    }
}

#[test]
fn names_of_with_items_and_effect_aliases() {
    let at = |body: &str| locals(&format!("{LOG}fn main() {{\n  {body}\n}}\n"));
    assert_eq!(
        at("with quiet = Quiet {\n    log <- Log\n    ‸\n  }"),
        ["log", "quiet"]
    );
    assert_eq!(
        at("with quiet = Quiet {\n    ‸\n    log <- Log\n  }"),
        ["quiet"]
    );
    assert_eq!(at("with quiet = Quiet {\n    log <- L‸\n  }"), ["quiet"]);
    assert_eq!(
        at("with quiet = Quiet {\n    log <- Log\n    log.log(\"a\")\n  }\n  ‸"),
        [""; 0]
    );
    // Around the arguments of a call that takes an alias (`[effect.use]`).
    for call in ["f(log, ‸)", "f(log, _ = ‸)", "log |> f(‸)"] {
        assert_eq!(at(&format!("log <- Log\n  {call}")), ["log"], "{call}");
    }
}

/// `[lsp.completion]`: right after `with`, the handlers, the layers, and the effects and labels that
/// `X by S` can provide, which are not those of the host.
#[test]
fn what_an_item_of_a_with_starts_with() {
    let decls = format!("{LOG}effect Audit of Log\n\nlayer App {{\n  Quiet\n}}\n\n");
    for line in ["with ‸", "with Qu‸"] {
        let found = labels(&format!("{decls}fn main() {{\n  xs = 1\n  {line}\n}}\n"));
        for name in ["Log", "Audit", "Quiet", "App"] {
            assert!(found.contains(&name.to_owned()), "{name} in {found:?}");
        }
        for name in ["xs", "main", "Async", "Io", "Int", "if"] {
            assert!(!found.contains(&name.to_owned()), "{name} in {found:?}");
        }
    }
}

/// `[lsp.completion]`: right after `X by`, what can serve X: the handlers of its effect, the
/// effect and its other labels, and the capabilities in scope.
#[test]
fn sources_after_by() {
    let decls = format!(
        "{LOG}effect Audit of Log\n\neffect Trace of Log\n\neffect Store {{\n  fn get() -> Int\n}}\n\nhandler Zero: Store {{\n  fn get() {{ 0 }}\n}}\n\nhandler Both: Log + Store {{\n  fn log(msg) {{ () }}\n  fn get() {{ 0 }}\n}}\n\nlayer App {{\n  Quiet\n}}\n\n"
    );
    let at = |line: &str| {
        let mut found = labels(&format!(
            "{decls}fn f(log: use Log, store: use Store, both: use Log + Store, n: Int) {{\n  {line}\n}}\n"
        ));
        found.sort();
        found
    };
    let of_log = ["Both", "Quiet", "Trace", "both", "log"];
    for line in [
        "with Audit by ‸",
        "with Audit by Qu‸",
        "with (Zero, Audit by ‸",
        "with Zero, Audit by ‸",
        "with Audit by ‸ { () }",
    ] {
        let mut expected = vec!["Log"];
        expected.extend(of_log);
        expected.sort_unstable();
        assert_eq!(at(line), expected, "{line}");
    }
    let mut expected = vec!["Audit"];
    expected.extend(of_log);
    expected.sort_unstable();
    assert_eq!(at("with Log by ‸"), expected);
    assert_eq!(at("with Store by ‸"), ["Both", "Zero", "both", "store"]);
}

/// The names of an anonymous function, an arm and a `for`, before their body is written.
#[test]
fn names_in_a_body_that_is_not_written() {
    let at = |body: &str| locals(&format!("fn main() {{\n  xs = [1, 2]\n  {body}\n}}\n"));
    for body in [
        "_ = xs.map(|item| ‸)",
        "_ = xs.map(|item| item + ‸)",
        "_ = xs.map(|item|\n    ‸\n  )",
        "_ = Some(1) match {\n    Some(item) -> ‸\n    None -> 0\n  }",
        "_ = Some(1) match {\n    Some(item) ->\n      ‸\n    None -> 0\n  }",
        "_ = Some(1) match {\n    None -> 0\n    Some(item) -> ‸\n  }",
        "for item <- |out| { out.yield(1) } { ‸ }",
    ] {
        assert_eq!(at(body), ["item", "xs"], "{body}");
    }
    assert_eq!(at("_ = [(1, 2)].map(|(a, b)| ‸)"), ["b", "a", "xs"]);
    // The next arm, and after the function.
    for body in [
        "_ = Some(1) match {\n    Some(item) ->\n    ‸None -> 0\n  }",
        "_ = Some(1) match {\n    Some(item) -> item\n    ‸\n  }",
        "_ = xs.map(|item| )‸",
    ] {
        assert_eq!(at(body), ["xs"], "{body}");
    }
}

/// A binding is visible after its right-hand side.
#[test]
fn a_binding_is_not_visible_in_its_right_hand_side() {
    let at = |body: &str| locals(&format!("fn main() {{\n  xs = [1, 2]\n  {body}\n}}\n"));
    for body in ["n = ‸", "n = x‸", "n = 1 + ‸", "n = 1 +\n    ‸"] {
        assert_eq!(at(body), ["xs"], "{body}");
    }
    for body in [
        "n = 1\n  ‸",
        "n = List.length(xs) # all\n  ‸",
        "n = Some(1)!\n  ‸",
    ] {
        assert_eq!(at(body), ["n", "xs"], "{body}");
    }
}
