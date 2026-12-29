//! Completion in programs that are being written.

use std::path::Path;

use emela_driver::{Completion, CompletionKind, Frontend, Input, MemoryFiles, check};
use line_index::TextSize;

type Typecheck = emela_driver::Typecheck;

/// The candidates at the `‸` in `text`.
fn complete(text: &str) -> Vec<Completion> {
    let (before, after) = text.split_once('‸').unwrap();
    let text = format!("{before}{after}");
    let fs = MemoryFiles::new([
        ("/app/Pome.toml", ""),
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
    // The next line makes the string a part of a pattern.
    assert_eq!(at("dbg(\"#{xs.‸\n  n = 1"), of_list);
}

#[test]
fn operations_after_the_dot_of_an_effect_alias() {
    for left in ["log.", "(use Log)."] {
        let text =
            format!("{LOG}fn main() {{\n  with Quiet {{\n    log <- Log\n    {left}‸\n  }}\n}}\n");
        assert_eq!(labels(&text), ["log"], "{left}");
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
