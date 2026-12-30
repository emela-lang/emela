//! Parser tests. Snapshots the tree and diagnostics for `test_data/parser/{ok,err}/*.emel`, and
//! checks that the ok inputs have no diagnostics.

use emela_syntax::{DiagnosticCode, Parse, SyntaxFeatures, SyntaxKind, parse, parse_with};

/// Parses an input, which enables experimental features with lines `# experimental: <name>`
/// (`[intro.experimental]`).
fn parse_input(src: &str) -> Parse {
    let enabled: Vec<_> = src
        .lines()
        .filter_map(|line| line.strip_prefix("# experimental: "))
        .collect();
    parse_with(src, SyntaxFeatures::new(|name| enabled.contains(&name)))
}

#[test]
fn ok_snapshots() {
    insta::glob!("../test_data/parser/ok", "*.emel", |path| {
        let src = std::fs::read_to_string(path).unwrap();
        let parse = parse_input(&src);
        assert!(parse.diagnostics().is_empty(), "{}", parse.debug_dump());
        insta::assert_snapshot!(parse.debug_dump());
    });
}

#[test]
fn err_snapshots() {
    insta::glob!("../test_data/parser/err", "*.emel", |path| {
        let src = std::fs::read_to_string(path).unwrap();
        insta::assert_snapshot!(parse_input(&src).debug_dump());
    });
}
use proptest::prelude::*;

proptest! {
    #[test]
    fn 任意の文字列で無損失(src in any::<String>()) {
        let parse = parse(&src);
        prop_assert_eq!(parse.syntax().text().to_string(), src);
    }

    /// Input biased toward characters that tend to form tokens.
    #[test]
    fn コードらしい文字列で無損失(src in r##"[a-zA-Z_0-9 \t\n(){}\[\],.:=|>+\-*/%!<&"#\\]{0,64}"##) {
        let parse = parse(&src);
        prop_assert_eq!(parse.syntax().text().to_string(), src);
    }

    /// Input rich in declaration keywords and separators, to exercise declarations and recovery.
    #[test]
    fn 宣言らしい文字列で無損失(
        src in r##"(fn |pub |opaque |suspend |type |enum |error |const |effect |handler |layer |trait |impl |import |derive |init |release |@external|@test|## d\n|[A-Z][a-z]+|[a-z]+|[A-Z]|[(){}\[\],.:=|+\->]| |\n){0,40}"##
    ) {
        let parse = parse(&src);
        prop_assert_eq!(parse.syntax().text().to_string(), src);
    }

    /// Input biased toward pieces of multiline strings, interpolations and escapes.
    #[test]
    fn 文字列らしい文字列で無損失(
        src in r##"("""|"|#\{|\}|\\|u\{|0x|0b|\n|  |=|\(|\)|fn |[a-z0-9]){0,40}"##
    ) {
        let parse = parse(&src);
        prop_assert_eq!(parse.syntax().text().to_string(), src);
    }
}

/// The lexer's diagnostics come before the parser's, even when the parser's is earlier in the
/// source.
#[test]
fn 字句の診断を構文の診断より先に並べる() {
    let parse = parse("fn (\nü");
    let diagnostics = parse.diagnostics();
    let dump = parse.debug_dump();
    assert_eq!(
        diagnostics[0].code,
        DiagnosticCode::UnrecognizedCharacter,
        "{dump}"
    );
    assert!(diagnostics.len() > 1, "{dump}");
    assert!(
        diagnostics[1..]
            .iter()
            .any(|d| d.range.start() < diagnostics[0].range.start()),
        "{dump}"
    );
}

/// Telling an annotated variant from the next declaration looks over the whole argument list of
/// the attribute, which may be longer than the parser's fuel.
#[test]
fn 長い属性の引数を先読みしても止まらない() {
    let args = vec!["1"; 300].join(", ");
    for src in [
        format!("enum Status {{\n  @deprecated({args})\n  Open\n}}\n"),
        format!("enum Status {{\n  @deprecated({args}"),
    ] {
        let parse = parse(&src);
        assert!(
            parse.debug_dump().contains("VARIANT"),
            "{}",
            parse.debug_dump()
        );
    }
}

/// `for` in the old impl head `impl Show for User` is E1402 and nothing else (`[trait.impl]`,
/// `[diag.list]`).
#[test]
fn 古い_impl_の頭の_for_は_e1402_だけになる() {
    let parse = parse("impl Show for User {\n  fn show() {\n    \"\"\n  }\n}\n");
    let dump = parse.debug_dump();
    let errors: Vec<_> = parse.diagnostics().iter().map(|d| d.code).collect();
    assert_eq!(errors, [DiagnosticCode::OldImplHead], "{dump}");
}

/// `type_params` has at least one type parameter (`[grammar.decl]`), wherever the parser reads one:
/// an empty `[]` is E1101 at `]`, and nothing else.
#[test]
fn 仮引数の属性は_e1101_だけになる() {
    // `param` has no attribute (`[grammar.decl]`). It is reported once, and the parameter is read.
    for (src, name) in [
        ("fn f(@borrowed x: Int) -> Int { x }\n", "x"),
        ("fn f(@borrowed g: fn() -> ()) -> () { g() }\n", "g"),
        ("fn f(@a @b(js, \"n\") x: Int, y: Int) -> Int { x }\n", "x"),
        ("trait Sized {\n  fn f(@a self) -> Int\n}\n", "self"),
        ("@external(js, \"n\")\nfn f(@borrowed x: Int) -> Int\n", "x"),
    ] {
        let parse = parse_input(src);
        let [error] = parse.diagnostics() else {
            panic!("{src}\n{}", parse.debug_dump());
        };
        assert_eq!(error.code, DiagnosticCode::ExpectedToken, "{src}");
        assert_eq!(error.message, "expected parameter name", "{src}");
        let list = &src[src.find("f(").unwrap() + 1..];
        let at = src.len() - list.len() + list.find('@').unwrap();
        assert_eq!(usize::from(error.range.start()), at, "{src}");
        assert!(parse.debug_dump().contains(&format!("{name:?}")), "{src}");
    }
}

#[test]
fn 空の型パラメータは_e1101_だけになる() {
    for src in [
        "fn emp[]() -> Int { 1 }\n",
        "fn emp[\n  # none\n]() -> Int { 1 }\n",
        "type Pair[](a: Int)\n",
        "enum Side[] { Left, Right }\n",
        "effect Clock[] {\n  fn now() -> Int\n}\n",
        "effect Clock {\n  fn now[]() -> Int\n}\n",
        "handler Fixed[]: Clock {\n  fn now() { 1 }\n}\n",
        "handler Fixed: Clock {\n  fn now[]() { 1 }\n}\n",
        "trait Sized {\n  fn size[](self) -> Int\n}\n",
        "impl Pair[]: Sized {\n  fn size(self) { 1 }\n}\n",
        "impl Pair: Sized {\n  fn size[](self) { 1 }\n}\n",
        "# experimental: dyn-handler\ndyn handler One[]() -> Clock {\n  Fixed\n}\n",
    ] {
        let parse = parse_input(src);
        let [error] = parse.diagnostics() else {
            panic!("{src}\n{}", parse.debug_dump());
        };
        assert_eq!(error.code, DiagnosticCode::ExpectedToken, "{src}");
        assert_eq!(error.message, "expected type parameter name", "{src}");
        assert_eq!(usize::from(error.range.start()), src.find(']').unwrap());
        assert_eq!(&src[error.range], "]");
    }
}

/// Type arguments in brackets are at least one (`[grammar.type]`, `[grammar.decl]`,
/// `[grammar.expr]`): each empty `[]` is E1102 at `]`, and nothing else.
#[test]
fn 空の型引数は_e1102_だけになる() {
    for src in [
        "fn size(xs: List[]) -> Int { 1 }\n",
        "fn size(xs: List[\n]) -> Int { 1 }\n",
        "fn size() -> List[List[]] { [] }\n",
        "fn size() -> Int uses State[] { 1 }\n",
        "fn size() -> Int uses { State[], Log } { 1 }\n",
        "fn size(state: use State[]) -> Int { 1 }\n",
        "effect Hits of State[]\n",
        "handler Fixed: State[] {\n  fn get() { 1 }\n}\n",
        "layer App {\n  Memory[](initial: 0)\n}\n",
        "fn main() {\n  s <- State[]\n  s.get()\n}\n",
        "fn main() {\n  xs: List[] = []\n  xs\n}\n",
        "fn main() {\n  with Memory[](initial: 0) { 1 }\n}\n",
        "fn main() {\n  with State[] by Memory(initial: 0) { 1 }\n}\n",
        "fn main() {\n  with Hits by State[] { 1 }\n}\n",
    ] {
        let parse = parse(src);
        let [error] = parse.diagnostics() else {
            panic!("{src}\n{}", parse.debug_dump());
        };
        assert_eq!(error.code, DiagnosticCode::ExpectedNode, "{src}");
        assert_eq!(error.message, "expected type", "{src}");
        assert_eq!(&src[error.range], "]");
    }
}

/// Where brackets cannot be written at all, the diagnostic that says so is the only one: type
/// parameters of a local fn (E1213, `[fn.local]`) and a type as an initial value of a loop
/// expression (E1101 at `[`, `[grammar.expr]`). Nor is a comma without an element (`[,]`), which is
/// reported at the comma, reported again at `]`.
#[test]
fn ほかの診断がある空の角括弧は二重に報告しない() {
    for (src, code) in [
        (
            "fn main() {\n  fn one[]() -> Int { 1 }\n  one()\n}\n",
            DiagnosticCode::MisplacedTypeParams,
        ),
        (
            "fn main() {\n  loop go(xs: List[]) { 1 }\n}\n",
            DiagnosticCode::ExpectedToken,
        ),
        ("fn size[,]() -> Int { 1 }\n", DiagnosticCode::ExpectedToken),
        (
            "fn size(xs: List[,]) -> Int { 1 }\n",
            DiagnosticCode::ExpectedNode,
        ),
    ] {
        let parse = parse(src);
        let [error] = parse.diagnostics() else {
            panic!("{src}\n{}", parse.debug_dump());
        };
        assert_eq!(error.code, code, "{src}");
        assert!(src[error.range].starts_with(['[', ',']), "{src}");
    }
}

/// An empty `[]` ends at its `]`: a mistake in a later declaration is still reported.
#[test]
fn 空の角括弧の後も構文解析が続く() {
    let parse = parse("fn emp[](xs: List[]) -> Int { 1 }\n\nfn later( -> Int { 1 }\n");
    let codes: Vec<_> = parse
        .diagnostics()
        .iter()
        .map(|d| d.code.as_str())
        .collect();
    assert_eq!(&codes[..2], ["E1101", "E1102"], "{}", parse.debug_dump());
    assert!(codes.len() > 2, "{}", parse.debug_dump());
}

/// A guard written after `if` is E1406 at `if` and nothing else, and its tree is that of a guard
/// written after `where` but for the keyword (`[grammar.expr]`, `[diag.list]`).
#[test]
fn if_の後ろのガードは_e1406_で_where_として読む() {
    let source = |keyword: &str| {
        format!("fn f(o: Option[Int]) {{\n  o match {{ Some(x) {keyword} x > 0 -> x }}\n}}\n")
    };
    let old = source("if");
    let parse_old = parse(&old);
    let dump = parse_old.debug_dump();
    let [error] = parse_old.diagnostics() else {
        panic!("{dump}");
    };
    assert_eq!(error.code, DiagnosticCode::GuardAfterIf);
    assert_eq!(error.code.as_str(), "E1406");
    assert_eq!(&old[error.range], "if");
    assert_eq!(error.message, "write `where` before a guard, not `if`");
    assert_eq!(error.help.as_deref(), Some("write `where` instead of `if`"));
    let kinds = |parse: &Parse| -> Vec<SyntaxKind> {
        let nodes = parse.syntax().descendants();
        nodes.map(|n| n.kind()).collect()
    };
    let new = parse(&source("where"));
    assert!(new.diagnostics().is_empty(), "{}", new.debug_dump());
    assert_eq!(kinds(&parse_old), kinds(&new));
}

/// `for` and `break` are reserved words (`[kw.reserved]`) with syntax of their own, and not names.
/// `yield` is a name.
#[test]
fn for_と_break_の構文木() {
    let ok = parse(
        "fn f() {\n  for (i, Some(x)) <- g(a, b) { out.yield(x + 1) }\n  for _ <- g() { break }\n}\n",
    );
    let dump = ok.debug_dump();
    assert!(ok.diagnostics().is_empty(), "{dump}");
    for kind in ["FOR_EXPR", "BREAK_EXPR"] {
        assert!(dump.contains(kind), "{dump}");
    }
    for word in ["for", "break"] {
        let parse = parse(&format!("fn f({word}: Int) -> Int {{\n  1\n}}\n"));
        assert!(!parse.diagnostics().is_empty(), "{word}");
    }
}

/// `pure` is a keyword only before a top-level `fn` or `suspend fn` (`[kw.contextual]`): the name
/// of the declaration is still the name after `fn`, and `pure` stays a name elsewhere. On a fn that
/// is not external, or is a `suspend fn`, it is E5005 (`[ext.decl]`).
#[test]
fn pure_fn() {
    use emela_syntax::ast::AstNode;
    let ok = "@external(js, \"a\")\npub pure fn sin(x: Float) -> Float\n\n@external(js, \"b\")\npure fn cos(x: Float) -> Float\n\nfn pure(pure: Int) -> Int {\n  y = pure\n  pure\n}\n\nfn f() -> Int { pure(1) }\n";
    let parsed = parse(ok);
    assert!(
        parsed.diagnostics().is_empty(),
        "{:?}",
        parsed.diagnostics()
    );
    let found: Vec<_> = parsed
        .syntax()
        .descendants()
        .filter_map(emela_syntax::ast::FnDecl::cast)
        .map(|f| (f.name().unwrap().text().to_owned(), f.is_pure()))
        .collect();
    let expected = [("sin", true), ("cos", true), ("pure", false), ("f", false)];
    assert_eq!(found, expected.map(|(n, p)| (n.to_owned(), p)));

    for (src, message) in [
        (
            "pure fn f() -> Int { 1 }\n",
            "`pure` can only be written on an external function",
        ),
        (
            "@external(js, \"a\")\npure fn f() -> Int { 1 }\n",
            "`pure` can only be written on an external function",
        ),
        (
            "@external(js, \"a\")\npure suspend fn f() -> Int\n",
            "an external `suspend fn` cannot be `pure`",
        ),
    ] {
        let parsed = parse(src);
        let d = parsed
            .diagnostics()
            .iter()
            .find(|d| d.code == DiagnosticCode::MisplacedPure)
            .unwrap_or_else(|| panic!("{src}: {:?}", parsed.diagnostics()));
        assert_eq!(d.message, message);
        assert_eq!(&src[std::ops::Range::<usize>::from(d.range)], "pure");
        assert_eq!(d.help.as_deref(), Some("remove `pure`"));
    }

    // In a block, an impl and a handler it is not a keyword.
    for src in [
        "fn f() {\n  pure fn g() { 1 }\n}\n",
        "handler Host: Dice {\n  pure fn g() { 1 }\n}\n",
    ] {
        assert!(!parse(src).diagnostics().is_empty(), "{src}");
    }
}

const ENSURE: SyntaxFeatures = SyntaxFeatures {
    ensure: true,
    dyn_handler: false,
    scoped_with: false,
    default_arguments: false,
    markup: false,
};

/// The tree of a source without its tokens' kinds, which differ for `ensure` and `instead`.
fn nodes(parse: &Parse) -> Vec<(SyntaxKind, rowan::TextRange)> {
    parse
        .syntax()
        .descendants()
        .map(|n| (n.kind(), n.text_range()))
        .collect()
}

/// `[fmt]`: the formatter and the parts of the language server that read a file alone do not know
/// which features its Pome enables. A file without syntax errors has the same nodes either way,
/// and what the feature adds is reported only as E1109 at each `ensure`.
#[test]
fn 機能がなくても_ensure_文の木は同じ() {
    let src = std::fs::read_to_string("test_data/parser/ok/ensure.emel").unwrap();
    let with = parse_with(&src, ENSURE);
    let without = parse(&src);
    assert!(with.diagnostics().is_empty(), "{}", with.debug_dump());
    assert_eq!(nodes(&with), nodes(&without));
    let reported: Vec<_> = without
        .diagnostics()
        .iter()
        .map(|d| (d.code, d.range))
        .collect();
    let ensures: Vec<_> = with
        .syntax()
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::ENSURE_STMT)
        .map(|n| {
            (
                DiagnosticCode::DisabledEnsure,
                n.first_token().unwrap().text_range(),
            )
        })
        .collect();
    assert_eq!(reported, ensures);
}

/// Statements in the form of an ensure statement inside one another are read once each, however
/// deep they are: the lookahead that tells one from a name does not read its inside again for
/// every level.
#[test]
fn 入れ子の_ensure_を読むのに時間がかからない() {
    let depth = 60;
    for (open, close) in [
        // Ensure statements, and names that no `instead {` follows.
        ("ensure f(|x| {\n", "\nx }) instead { 0 }\n1"),
        ("ensure(|x| {\n", "\nx })\n1"),
        // An `instead {` that belongs to an if, so that the statement is not an ensure statement.
        (
            "ensure (f(|x| {\n",
            "\nx })) == if instead { 1 } else { 2 }\n1",
        ),
    ] {
        let src = format!(
            "fn f() {{\n{}0{}\n}}\n",
            open.repeat(depth),
            close.repeat(depth)
        );
        for features in [SyntaxFeatures::default(), ENSURE] {
            assert_eq!(parse_with(&src, features).syntax().text().to_string(), src);
        }
    }
}

proptest! {
    /// Input rich in the pieces of ensure statements, with and without the feature.
    #[test]
    fn ensure_文らしい文字列で無損失(
        src in r##"(ensure |ensure|instead |instead|instead \{ |if |else |where |\{ |\}|\(|\)|\[|\]|= |== |: |a |Some\(x\) |\|x\| |match |\n|# c\n|, ){0,40}"##
    ) {
        for features in [SyntaxFeatures::default(), ENSURE] {
            let parse = parse_with(&format!("fn f() {{\n{src}"), features);
            prop_assert_eq!(parse.syntax().text().to_string(), format!("fn f() {{\n{src}"));
        }
    }

    /// Without the feature, `ensure` and `instead` are reserved words without syntax
    /// (`[kw.future]`): a source that has one of them has a syntax error.
    #[test]
    fn 機能がなければ_ensure_と_instead_のある入力は構文エラー(
        src in r##"(ensure |ensure|instead |instead|instead \{ |if |else |\{ |\}|\(|\)|= |== |a |\|x\| |\n|\n|1){0,16}"##
    ) {
        let src = format!("fn f() {{\n{src}\n}}\n");
        let parse = parse(&src);
        let reserved = parse
            .syntax()
            .descendants_with_tokens()
            .filter_map(|e| e.into_token())
            .any(|t| t.kind() == SyntaxKind::RESERVED_KW);
        if reserved {
            prop_assert!(!parse.diagnostics().is_empty(), "{}", parse.debug_dump());
        }
    }
}

/// A continued expression can cross a newline inside parentheses, but its
/// postfix operator has to stay on the same line as the operand (`[fn.operator]`).
#[test]
fn postfix_rejoin_cannot_start_a_line() {
    for (gap, valid) in [(" ", true), ("\n", false)] {
        let parsed = parse(&format!("fn f(x) {{ (x{gap}?) }}\n"));
        assert_eq!(
            parsed.diagnostics().is_empty(),
            valid,
            "{}",
            parsed.debug_dump()
        );
        assert_eq!(
            parsed
                .syntax()
                .descendants()
                .any(|n| n.kind() == SyntaxKind::REJOIN_EXPR),
            valid
        );
    }
}

/// [kw.contextual], [grammar.decl], [grammar.expr]: the same name in a field,
/// parameter, shorthand argument and field selection.
#[test]
fn contextual_names_in_records() {
    for word in [
        "fails", "uses", "derive", "init", "release", "of", "by", "pure", "scoped",
    ] {
        let src =
            format!("type Box({word}: Int)\nfn {word}({word}: Int) {{ Box({word}:).{word} }}\n");
        let parsed = parse(&src);
        assert!(parsed.diagnostics().is_empty(), "{}", parsed.debug_dump());
    }
}

/// [lex.continuation], [grammar.expr]: a match opens a block inside the interpolation.
/// The newline after its closing brace belongs to the interpolation again.
#[test]
fn match_inside_interpolation() {
    let src = r##"fn show(x: Int) {
  "#{x
    match # choose
    {
      0 -> "zero"
      n -> "#{n}"
    }
    # the outer interpolation
  }"
}
"##;
    for src in [src.to_owned(), src.replace('\n', "\r\n")] {
        let parsed = parse(&src);
        assert!(parsed.diagnostics().is_empty(), "{}", parsed.debug_dump());
        assert_eq!(parsed.syntax().text().to_string(), src);
    }
}

/// [kw.reserved], [kw.future]: the whole word is reserved, not its prefixes.
#[test]
fn reserved_field_names() {
    let words = "fn type enum error const trait impl effect handler layer import \
                 pub opaque suspend if else match where fail escape use with assert \
                 loop for break self as var return while let mut in do try catch \
                 throw async defer macro mod finally continue null nil typeof ensure instead";
    for word in words.split_whitespace() {
        let bad = parse(&format!("type Box({word}: Int)\n"));
        assert!(!bad.diagnostics().is_empty(), "{word}");
        let good = parse(&format!("type Box({word}_id: Int)\n"));
        assert!(good.diagnostics().is_empty(), "{}", good.debug_dump());
    }
    assert!(!parse("type Self(x: Int)\n").diagnostics().is_empty());
    assert!(parse("type SelfBox(x: Int)\n").diagnostics().is_empty());
}

const DYN_HANDLER: SyntaxFeatures = SyntaxFeatures {
    ensure: false,
    dyn_handler: true,
    scoped_with: false,
    default_arguments: false,
    markup: false,
};

/// Experimental `dyn-handler` (`[effect.dyn-handler]`): `dyn handler` at the top level, as a member
/// and as its implementation, static `handler` members, and `provide { ... }`. The tree is the same
/// without the feature, where each is E1109.
#[test]
fn dyn_handler_の構文木() {
    let src = "\
effect Files {
  handler Fixed: Reader
  suspend dyn handler Open(path: String) -> Reader + Writer
    fails NotFound | Denied
}

pub dyn handler Logged[S](name: S) -> Files fails Boom {
  with log = Logger {
    if ready() {
      provide {
        handler Fixed { fn read() { 1 } }
        dyn handler Open(path) {
          provide {
            fn read() { 2 }
            fn write by log.info
            release { close(path) }
          }
        }
      }
    } else { fail Boom }
  }
}
";
    let with = parse_with(src, DYN_HANDLER);
    let without = parse(src);
    let dump = with.debug_dump();
    assert!(with.diagnostics().is_empty(), "{dump}");
    let count = |kind| {
        let nodes = with.syntax().descendants();
        nodes.filter(|n| n.kind() == kind).count()
    };
    assert_eq!(count(SyntaxKind::MEMBER_SIG), 2, "{dump}");
    assert_eq!(count(SyntaxKind::HANDLER_DECL), 3, "{dump}");
    assert_eq!(count(SyntaxKind::DYN_MARK), 3, "{dump}");
    assert_eq!(count(SyntaxKind::PROVIDE_EXPR), 2, "{dump}");
    assert_eq!(count(SyntaxKind::HANDLER_RELEASE), 1, "{dump}");

    assert_eq!(nodes(&with), nodes(&without));
    let reported: Vec<_> = without
        .diagnostics()
        .iter()
        .map(|d| {
            (
                d.code.as_str(),
                &src[std::ops::Range::<usize>::from(d.range)],
            )
        })
        .collect();
    let experimental = ["Fixed", "dyn", "dyn", "provide", "Fixed", "dyn", "provide"];
    assert_eq!(reported, experimental.map(|text| ("E1109", text)));

    // In parentheses, which are no provide position of their own.
    let src = "dyn handler One() -> Reader {\n  (provide { fn read() { 1 } })\n}\n";
    let (with, without) = (parse_with(src, DYN_HANDLER), parse(src));
    assert!(with.diagnostics().is_empty(), "{}", with.debug_dump());
    assert_eq!(nodes(&with), nodes(&without));
    let codes = without.diagnostics().iter().map(|d| d.code.as_str());
    assert_eq!(codes.collect::<Vec<_>>(), ["E1109", "E1109"]);
}

/// Looking for the `dyn` that a `handler` lacks stops at the next declaration. An unclosed `(` makes
/// every newline after it a continuation, so reading on to the end of the input for each `handler`
/// took a time quadratic in their number.
#[test]
fn unclosed_handler_heads_are_read_in_linear_time() {
    let src = "handler Broken(\n".repeat(40_000);
    let start = std::time::Instant::now();
    let parsed = parse(&src);
    assert!(!parsed.diagnostics().is_empty());
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
}

/// `[fmt]`, `[intro.experimental]`: a default value has the same nodes without the feature, and each
/// one is only E1101 at its `=`.
#[test]
fn default_values_have_the_same_tree_without_the_feature() {
    let src = "# experimental: default-arguments\nfn f(a: Int = 1, b: List[Int] = [1, 2], c: Int) -> Int { a }\n";
    let (with, without) = (parse_input(src), parse(src));
    assert!(with.diagnostics().is_empty(), "{}", with.debug_dump());
    assert_eq!(nodes(&with), nodes(&without));
    let reported: Vec<_> = (without.diagnostics().iter())
        .map(|d| (d.code, usize::from(d.range.start())))
        .collect();
    let written: Vec<_> = src
        .match_indices('=')
        .map(|(at, _)| (DiagnosticCode::DisabledDefaultValue, at))
        .collect();
    assert_eq!(reported, written);
}

/// `[fmt]`, `[intro.experimental]`: a file with `scoped with` has the same nodes without the feature,
/// and each one is only E1109 at `scoped`.
#[test]
fn 機能がなくても_scoped_with_の木は同じ() {
    let src = std::fs::read_to_string("test_data/parser/ok/scoped_with.emel").unwrap();
    let with = parse_input(&src);
    let without = parse(&src);
    assert!(with.diagnostics().is_empty(), "{}", with.debug_dump());
    assert_eq!(nodes(&with), nodes(&without));
    let reported: Vec<_> = (without.diagnostics().iter())
        .map(|d| (d.code, d.range))
        .collect();
    let root = with.syntax();
    let written: Vec<_> = root
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::SCOPED_WITH)
        .map(|n| {
            let scoped = n.first_token().unwrap();
            assert_eq!(scoped.text(), "scoped");
            (DiagnosticCode::DisabledScopedWith, scoped.text_range())
        })
        .collect();
    assert!(!written.is_empty());
    assert_eq!(reported, written);
}

/// `provide` is a reserved word only with the feature `dyn-handler` (`[kw.reserved]`), and `dyn` is
/// a name everywhere but before `handler` (`[kw.contextual]`).
#[test]
fn provide_と_dyn_を名前に使う() {
    let provide = "fn provide(provide: Int) -> Int { if provide > 0 { provide } else { 0 } }\n";
    let parsed = parse(provide);
    assert!(parsed.diagnostics().is_empty(), "{}", parsed.debug_dump());
    assert!(!parse_with(provide, DYN_HANDLER).diagnostics().is_empty());
    let dynamic = "fn dyn(dyn: Int) -> Int { dyn + 1 }\n";
    let parsed = parse_with(dynamic, DYN_HANDLER);
    assert!(parsed.diagnostics().is_empty(), "{}", parsed.debug_dump());
}
