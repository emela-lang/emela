//! Formatter tests. Snapshots the output for `test_data/*.emel` and checks, for every input:
//!
//! - idempotence: `format(format(x)) == format(x)`
//! - meaning is preserved: the tokens match, ignoring trivia, trailing commas and newlines at
//!   block edges
//! - no comment is dropped: the comment texts match
//!
//! Line breaking depends on the width, so the properties are checked at several widths.

use std::path::Path;
use std::sync::LazyLock;

use emela_fmt::{FormatError, comment_texts, format, format_with_width, normalized_tokens};
use emela_syntax::{Parse, SyntaxFeatures, parse, parse_with};
use proptest::prelude::*;

const WIDTHS: &[usize] = &[100, 80, 60, 40, 30, 20, 10, 1];

mod boundaries;

fn inputs() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("test_data");
    let mut inputs: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "emel"))
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read_to_string(&p).unwrap())
        })
        .collect();
    inputs.sort();
    assert!(!inputs.is_empty());
    inputs
}

fn check(name: &str, src: &str, width: usize) -> String {
    let out = format_with_width(src, width)
        .unwrap_or_else(|e| panic!("cannot format {name} (width {width}): {e}"));
    let again = format_with_width(&out, width).unwrap();
    assert_eq!(again, out, "{name} (width {width}) is not idempotent");
    let before = parse(src).syntax();
    let after = parse(&out).syntax();
    assert_eq!(
        normalized_tokens(&before),
        normalized_tokens(&after),
        "{name} (width {width}) changed the tokens"
    );
    assert_eq!(
        comment_texts(&before),
        comment_texts(&after),
        "{name} (width {width}) changed the comments"
    );
    out
}

#[test]
fn snapshots() {
    insta::glob!("../test_data", "*.emel", |path| {
        let src = std::fs::read_to_string(path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy();
        insta::assert_snapshot!(check(&name, &src, 100));
    });
}

#[test]
fn narrow_snapshots() {
    for name in [
        "long.emel",
        "comments.emel",
        "decls.emel",
        "postfix_match.emel",
        "handler_init_args.emel",
    ] {
        let (_, src) = inputs().into_iter().find(|(n, _)| n == name).unwrap();
        insta::assert_snapshot!(format!("{name}_40"), check(name, &src, 40));
    }
}

#[test]
fn すべての幅で冪等で意味を変えない() {
    for (name, src) in inputs() {
        for &width in WIDTHS {
            check(&name, &src, width);
        }
    }
}

/// A guard written after `if` (E1406) is rewritten as `where`, the `->` of the arms are aligned
/// after the rewrite, and the output has no error (`[fmt.block]`, `[fmt.io]`).
#[test]
fn guard_after_if_is_rewritten_as_where() {
    let src = "fn f(o: Option[Int]) -> Int {\n  o match {\n    Some(x) if x > 0 -> x\n    _                -> 0\n  }\n}\n";
    let out = format(src).unwrap();
    assert_eq!(
        out,
        "fn f(o: Option[Int]) -> Int {\n  o match {\n    Some(x) where x > 0 -> x\n    _                   -> 0\n  }\n}\n"
    );
    assert_eq!(parse(src).diagnostics().len(), 1);
    assert!(parse(&out).diagnostics().is_empty());
}

#[test]
fn 構文エラーがあれば整形しない() {
    let err = format("fn f( {\n").unwrap_err();
    assert!(
        matches!(err, FormatError::Syntax(ref d) if !d.is_empty()),
        "{err:?}"
    );
    assert!(matches!(
        format("fn f(x: Int) -> Int\n"),
        Err(FormatError::Syntax(_))
    ));
    // An empty `[]` is a syntax error (`[grammar.decl]`, `[grammar.type]`).
    for src in ["fn f[]() {}\n", "fn f(xs: List[]) {}\n"] {
        assert!(matches!(format(src), Err(FormatError::Syntax(_))), "{src}");
    }
}

/// The formatter is not told whether the feature `ensure` is enabled (`[fmt.io]`,
/// `[intro.experimental]`), and reads an ensure statement in every file. A file with a syntax
/// error is refused with the errors of that reading.
#[test]
fn ensure_文の構文エラーは機能があるときの読み方で出す() {
    let errors = |body: &str| match format(&format!("fn f(a: Bool) {{\n{body}\n}}\n")) {
        Err(FormatError::Syntax(diagnostics)) => diagnostics
            .iter()
            .map(|d| (d.code.as_str(), d.message.clone()))
            .collect::<Vec<_>>(),
        other => panic!("{body}: {other:?}"),
    };
    let one = |code, message: &str| vec![(code, message.to_owned())];
    assert_eq!(
        errors("  ensure a instead\n  1"),
        one("E1101", "expected `{`")
    );
    assert_eq!(
        errors("  ensure a instead { 0 }"),
        one("E1116", "this `ensure` has nothing after it")
    );
    let codes: Vec<_> = (errors("  ensure a + 1 = 1 instead { 0 }").iter())
        .map(|(code, _)| *code)
        .collect();
    assert_eq!(codes, ["E1116", "E1111"]);
    // `ensure` and `instead` are not names (`[kw.future]`).
    assert_eq!(
        errors("  x = ensure\n  x"),
        one("E1102", "expected expression")
    );
}

/// So is a `scoped with` (Experimental `scoped-with`): it is formatted in every file, and refused
/// where it has nothing after it.
#[test]
fn scoped_with_は機能を知らずに読む() {
    let src = "fn f() {\n  scoped with Quiet\n  1\n}\n";
    assert_eq!(format(src).unwrap(), src);
    let Err(FormatError::Syntax(errors)) = format("fn f() {\n  scoped with Quiet\n}\n") else {
        panic!("a `scoped with` without a rest is formatted");
    };
    let codes: Vec<_> = errors.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["E1117"]);
}

/// `[fmt]`: a default value is on the line of its parameter, with a space on each side of `=`. The
/// formatter reads it without knowing the feature (`[intro.experimental]`).
#[test]
fn default_values_of_parameters() {
    let src = "fn f(a: Int=1, b:Int  =  2) -> Int { a + b }\n";
    let out = "fn f(a: Int = 1, b: Int = 2) -> Int { a + b }\n";
    assert_eq!(format(src).unwrap(), out);
    assert_eq!(format(out).unwrap(), out);
}

#[test]
fn 空のファイルとコメントだけのファイル() {
    assert_eq!(format("").unwrap(), "");
    assert_eq!(format("\n\n  \n").unwrap(), "");
    assert_eq!(format("\n# a\n\n\n# b\n").unwrap(), "# a\n\n# b\n");
}

#[test]
fn layer_params_and_member_items() {
    let src = "layer AppBase() { EnvConfig }\n\nlayer AppLive(db_url: String, kv: String) {\n  AppBase\n  PostgresUsers(url: db_url)\n  WorkerKv(binding: kv)\n}\n\nlayer AppFiles(conf: String, fs: use Files) {\n  MemFiles\n  Files.Open(path: conf)\n  fs.Scratch()\n}\n";
    let out = check("layer_params", src, 100);
    assert_eq!(out, src);
    // Narrow width breaks the parameter list with the same header rules as `fn`.
    let narrow = check("layer_params_narrow", src, 30);
    assert!(
        narrow.contains("layer AppLive(\n  db_url: String,\n  kv: String,\n) {"),
        "unexpected narrow output:\n{narrow}"
    );
}

#[test]
fn 改行は_lf_にそろえる() {
    assert_eq!(
        format("fn f() {\r\n  a\r\n}\r\n").unwrap(),
        "fn f() {\n  a\n}\n"
    );
    // `\r\n` and `\n` count as the same newline even where statement separators are compared.
    assert_eq!(
        format("fn a() {\r\n  x = 1\r\n  y = 2\r\n}\r\n\r\nfn b() {}\r\n").unwrap(),
        "fn a() {\n  x = 1\n  y = 2\n}\n\nfn b() {}\n"
    );
}

#[test]
fn 複数行の文字列の中身は変えない() {
    // Indentation and trailing whitespace are part of the value; they stay put even when the
    // enclosing block's indentation changes.
    let src = "fn a() {\r\n      s = \"\"\"\r\n  x  \r\n\r\n    y\r\n  \"\"\"\r\n}\r\n";
    let expected = "fn a() {\n  s = \"\"\"\n  x  \n\n    y\n  \"\"\"\n}\n";
    for width in [100, 10] {
        assert_eq!(
            format_with_width(src, width).unwrap(),
            expected,
            "width {width}"
        );
    }
}

/// In a multiline string, only a CR LF is a line break. A CR before it, or before `#{`, is part of
/// the value.
#[test]
fn a_cr_in_a_multiline_string_is_kept() {
    let src = "fn a() {\r\n  s = \"\"\"\r\n    x\r\r\n    y\r#{1}\r\n    z\r\n    \"\"\"\r\n}\r\n";
    let expected = "fn a() {\n  s = \"\"\"\n    x\r\r\n    y\r#{1}\n    z\n    \"\"\"\n}\n";
    for width in [100, 10] {
        assert_eq!(check("cr", src, width), expected, "width {width}");
    }
}

/// Whether the pipe on the left of the arms breaks is asked once per position. Asked again for every
/// level around it, these 40 levels would take 2^40 times as long as one.
#[test]
fn arms_after_nested_pipes_are_formatted_in_time() {
    let mut expr = "1".to_owned();
    for _ in 0..40 {
        expr = format!("({expr} |> f match {{ y -> y }})");
    }
    check("nested", &format!("fn g() {{\n  {expr}\n}}\n"), 100);
}

#[test]
fn 中身のないブロックの行末のコメントの後に空行を入れない() {
    assert_eq!(format("fn a() { # c\n}\n").unwrap(), "fn a() { # c\n}\n");
    assert_eq!(
        format("fn a() {\n  f(|y| { # d\n  })\n}\n").unwrap(),
        "fn a() {\n  f(|y| { # d\n  })\n}\n"
    );
    assert_eq!(
        format("fn a() {\n  x match { # e\n  }\n}\n").unwrap(),
        "fn a() {\n  x match { # e\n  }\n}\n"
    );
    assert_eq!(
        format("fn a() {\n  x escape { # e\n  }\n}\n").unwrap(),
        "fn a() {\n  x escape { # e\n  }\n}\n"
    );
}

/// An escape arm `_` (`[error.escape]`) is formatted as any other arm, on one line or in a block.
#[test]
fn escape_の_wildcard_arm() {
    let src = "fn or_else[A](f: fn() -> A, default: A) -> A {\n  f() escape { _ -> default }\n}\n\nfn a() {\n  config = load_config(path) escape {\n    NotFound(_) -> default_config()\n    _           -> panic(\"the bundled config must load\")\n  }\n}\n";
    assert_eq!(format(src).unwrap(), src);
}

/// A signature that does not fit moves its `fails` and `uses` clauses to their own lines first
/// (rule 4 of spec 2.5); the parameter list breaks only if the first line is still too long.
#[test]
fn 長い宣言は_fails_と_uses_から折る() {
    let src = "fn longsig(aaaa: Int, bbbb: String) -> Result[Int, String] fails NotFound | DbError uses { Io, Clock, Random, Http } {\n  x\n}\n";
    let expected = "fn longsig(aaaa: Int, bbbb: String) -> Result[Int, String]\n  fails NotFound | DbError\n  uses { Io, Clock, Random, Http } {\n  x\n}\n";
    assert_eq!(format(src).unwrap(), expected);
    // Narrower than the first line: the parameter list breaks too.
    let narrow = format_with_width(src, 40).unwrap();
    assert_eq!(
        narrow,
        "fn longsig(\n  aaaa: Int,\n  bbbb: String,\n) -> Result[Int, String]\n  fails NotFound | DbError\n  uses { Io, Clock, Random, Http } {\n  x\n}\n"
    );
    // A parameter list that breaks keeps the clauses on its last line while they fit.
    let params = "fn f(aaaaaaaa: Int, bbbbbbbb: Int, cccccccc: Int) -> Int fails Boom {\n  a\n}\n";
    assert_eq!(
        format_with_width(params, 40).unwrap(),
        "fn f(\n  aaaaaaaa: Int,\n  bbbbbbbb: Int,\n  cccccccc: Int,\n) -> Int fails Boom {\n  a\n}\n"
    );
    // One that fits stays on one line; a clause the source put on its own line stays there.
    assert_eq!(
        format("fn f() -> Int fails Boom uses { Log } { 1 }\n").unwrap(),
        "fn f() -> Int fails Boom uses { Log } { 1 }\n"
    );
    assert_eq!(
        format("fn f() -> Int\n  uses { Log } { 1 }\n").unwrap(),
        "fn f() -> Int\n  uses { Log } { 1 }\n"
    );
}

/// `[fmt.signature]`: a uses clause always has braces, and the old clause (E1404) becomes one.
#[test]
fn uses_節は波括弧で書き前の形の_use_は書き換える() {
    let cases = [
        // Braces around a bare name: an effect and a set type parameter alike.
        (
            "fn f() -> Int uses Db { 1 }\n",
            "fn f() -> Int uses { Db } { 1 }\n",
        ),
        (
            "fn f[R](g: fn() -> () uses R) uses R { g() }\n",
            "fn f[R](g: fn() -> () uses { R }) uses { R } { g() }\n",
        ),
        (
            "fn f() -> Int uses State[Int] { 1 }\n",
            "fn f() -> Int uses { State[Int] } { 1 }\n",
        ),
        // The old clause, with and without braces, in a signature and in a function type.
        (
            "fn f() -> Int use Db { 1 }\n",
            "fn f() -> Int uses { Db } { 1 }\n",
        ),
        (
            "fn f() -> Int fails E use { Db, Log } { 1 }\n",
            "fn f() -> Int fails E uses { Db, Log } { 1 }\n",
        ),
        (
            "fn f(g: fn() -> () fails {} use {}) { g() }\n",
            "fn f(g: fn() -> () fails {} uses {}) { g() }\n",
        ),
        (
            "trait Go {\n  fn go(self) -> () use Db\n}\n",
            "trait Go {\n  fn go(self) -> () uses { Db }\n}\n",
        ),
        // The old clause on its own line, which rule 4 no longer continues, stays there.
        (
            "fn f() -> Int\n  use Db {\n  1\n}\n",
            "fn f() -> Int\n  uses { Db } {\n  1\n}\n",
        ),
        (
            "@external(js, \"./x.mjs\", \"now\")\nfn now() -> Int\n  use {}\nfn g() { 1 }\n",
            "@external(js, \"./x.mjs\", \"now\")\npure fn now() -> Int\nfn g() { 1 }\n",
        ),
        // Already canonical.
        (
            "fn f() -> Int\n  fails Boom\n  uses { Db } {\n  1\n}\n",
            "fn f() -> Int\n  fails Boom\n  uses { Db } {\n  1\n}\n",
        ),
        // `use` as an expression and set type arguments of named types are not touched.
        (
            "fn f(h: Handler[E, Db]) {\n  log <- Log\n  db <- Db\n  db.get()\n}\n",
            "fn f(h: Handler[E, Db]) {\n  log <- Log\n  db <- Db\n  db.get()\n}\n",
        ),
        // `uses` as a name.
        (
            "fn f(uses: Int) -> Int {\n  uses + 1\n}\n",
            "fn f(uses: Int) -> Int {\n  uses + 1\n}\n",
        ),
    ];
    for (src, expected) in cases {
        let out = format(src).unwrap_or_else(|e| panic!("{src}: {e:?}"));
        assert_eq!(out, expected, "{src}");
        check("uses", src, 100);
    }
}

/// `use E` written as an expression (E4410, `[effect.use]`) is not a syntax error: the file is
/// formatted and the expression kept, in every form.
#[test]
fn use_expressions_are_kept() {
    let src = "fn f() {
  log   =   use Logger
  s: use State[Int]=use   State[ Int ]
  (use   Logger).info( \"a\" )
  use Logger.info( \"b\" )
  keep( use Logger,[use Logger] )
  use   Logger
}
";
    let formatted = "fn f() {
  log = use Logger
  s: use State[Int] = use State[Int]
  (use Logger).info(\"a\")
  use Logger.info(\"b\")
  keep(use Logger, [use Logger])
  use Logger
}
";
    assert_eq!(format(src).unwrap(), formatted);
    assert_eq!(format(formatted).unwrap(), formatted);
}

/// E1211 (a uses clause on an effect operation) is a syntax error for the formatter, also when
/// the clause is written in the old form.
#[test]
fn effect_operation_の_uses_節は整形しない() {
    for src in [
        "effect Store {\n  fn get() -> Int uses { Db }\n}\n",
        "effect Store {\n  fn get() -> Int use Db\n}\n",
    ] {
        let Err(FormatError::Syntax(diagnostics)) = format(src) else {
            panic!("{src} was formatted");
        };
        let codes: Vec<_> = diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["E1211"], "{src}");
    }
}

/// Wraps `stmts` (lines indented by two) in a function, as the formatter prints it.
fn in_fn(stmts: &str) -> String {
    format!("fn a() {{\n{stmts}}}\n")
}

/// The item list of a with whose header up to `{` fits is put on one line without parentheses
/// and without a trailing comma, however it was written (`[fmt.wrap]`).
#[test]
fn with_の項目は収まれば括弧と末尾のカンマなしで_1_行に置く() {
    for (srcs, expected) in [
        (
            &[
                "  with (Db, Kv) { run() }\n",
                "  with (\n    Db,\n    Kv,\n  ) { run() }\n",
                "  with (\n    Db,\n    Kv\n  ) { run() }\n",
                "  with Db, Kv, { run() }\n",
                "  with (Db, Kv,) { run() }\n",
            ][..],
            "  with Db, Kv { run() }\n",
        ),
        (
            &[
                "  with (Db) { run() }\n",
                "  with Db, { run() }\n",
                "  with (Db,) { run() }\n",
                "  with (\n    Db,\n  ) { run() }\n",
            ][..],
            "  with Db { run() }\n",
        ),
    ] {
        for src in srcs {
            assert_eq!(format(&in_fn(src)).unwrap(), in_fn(expected), "{src}");
        }
    }
}

/// A with of two or more items whose header up to `{` does not fit is put in parentheses, one
/// item per line with a trailing comma, closed with `) {` (`[fmt.wrap]`). The width counts the
/// `{`.
#[test]
fn with_の項目は収まらなければ括弧に入れて_1_行に_1_つ置く() {
    let wrapped = "  with (\n    Users(url: db_url),\n    log = Console,\n    Audit by Console,\n  ) {\n    run()\n  }\n";
    for src in [
        "  with Users(url: db_url), log = Console, Audit by Console {\n    run()\n  }\n",
        "  with (Users(url: db_url), log = Console, Audit by Console) {\n    run()\n  }\n",
        wrapped,
    ] {
        assert_eq!(
            format_with_width(&in_fn(src), 40).unwrap(),
            in_fn(wrapped),
            "{src}"
        );
    }
    // `  with Db, Kv {` is 15 columns.
    let src = in_fn("  with Db, Kv {\n    run()\n  }\n");
    assert_eq!(format_with_width(&src, 15).unwrap(), src);
    // When the header fits but the line with the body does not, only the body breaks.
    let one_line = in_fn("  with Db, Kv { run() }\n");
    for width in [15, 20] {
        assert_eq!(
            format_with_width(&one_line, width).unwrap(),
            src,
            "width {width}"
        );
    }
    assert_eq!(
        format_with_width(&src, 14).unwrap(),
        in_fn("  with (\n    Db,\n    Kv,\n  ) {\n    run()\n  }\n")
    );
}

/// A with of a single item whose arguments do not fit breaks the argument list of the item,
/// without parentheses around the item list (`[fmt.wrap]`).
#[test]
fn 項目が_1_つの_with_は引数を折り括弧を足さない() {
    let expected =
        in_fn("  with Users(\n    url: db_url,\n    pool_size: 16,\n  ) {\n    run()\n  }\n");
    for src in [
        "  with Users(url: db_url, pool_size: 16) {\n    run()\n  }\n",
        "  with (Users(url: db_url, pool_size: 16)) {\n    run()\n  }\n",
        "  with (\n    Users(url: db_url, pool_size: 16),\n  ) {\n    run()\n  }\n",
    ] {
        assert_eq!(
            format_with_width(&in_fn(src), 30).unwrap(),
            expected,
            "{src}"
        );
    }
}

/// A comment inside `with (...)` breaks the list in parentheses, also for a single item. No
/// comma is added after a trailing comment when the source has none (`[fmt.wrap]`). A comment
/// inside the arguments of a single item breaks only those arguments.
#[test]
fn with_の括弧の中のコメントは括弧を残して折る() {
    for src in [
        "  with (\n    # the store\n    Db,\n  ) {\n    run()\n  }\n",
        "  with (\n    Db, # the store\n  ) {\n    run()\n  }\n",
        "  with (\n    Db # the store\n  ) {\n    run()\n  }\n",
        "  with (\n    Db,\n    Kv # the last\n  ) {\n    run()\n  }\n",
        "  with (\n    Db,\n    Kv,\n    # after the items\n  ) {\n    run()\n  }\n",
    ] {
        assert_eq!(format(&in_fn(src)).unwrap(), in_fn(src), "{src}");
    }
    assert_eq!(
        format(&in_fn("  with ( # the stores\n    Db, Kv) { run() }\n")).unwrap(),
        in_fn("  with ( # the stores\n    Db,\n    Kv,\n  ) { run() }\n")
    );
    assert_eq!(
        format(&in_fn(
            "  with (Users(\n    url: db_url, # primary\n  )) { run() }\n"
        ))
        .unwrap(),
        in_fn("  with Users(\n    url: db_url, # primary\n  ) { run() }\n")
    );
    // A comment between the parts of an item, outside its own brackets, keeps the parentheses:
    // without them the line break after it would end the statement (`[lex.continuation]`).
    let src = in_fn("  with (\n    log = # the console\n      Console,\n  ) {\n    run()\n  }\n");
    let out = format(&src).unwrap();
    assert!(out.contains("with (\n"), "{out}");
}

/// `[fmt.closure]` removes the braces of a body that is one expression on one line. A comment after
/// the braces removed stays, also when that expression is a block that keeps its own.
#[test]
fn 外した波括弧のコメントを残す() {
    for (body, expected) in [
        ("{ x } # c", "x # c"),
        ("{ { x } } # c", "x # c"),
        ("{ { y = x } } # c", "{ y = x } # c"),
        ("{ { { y = x } } } # c", "{ y = x } # c"),
        ("{ { } } # c", "{} # c"),
        ("{ {\n    y = x\n  } } # c", "{\n    y = x\n  } # c"),
    ] {
        let src = in_fn(&format!("  h = |x| {body}\n  h(1)\n"));
        let expected = in_fn(&format!("  h = |x| {expected}\n  h(1)\n"));
        let out = format(&src).unwrap();
        assert_eq!(out, expected);
        assert_eq!(format(&out).unwrap(), expected);
    }
    let expected = in_fn("  f(\n    1,\n    |x| { y = x } # c\n  )\n");
    for body in ["{ y = x }", "{ { y = x } }"] {
        let out = format(&in_fn(&format!("  f(1, |x| {body} # c\n  )\n"))).unwrap();
        assert_eq!(out, expected);
        assert_eq!(format(&out).unwrap(), expected);
    }
}

#[test]
fn 補間の中は幅で折らない() {
    let src = "fn a() {\n  s = \"#{ f(|x| {\n    x\n  }) }\"\n}\n";
    let expected = "fn a() {\n  s = \"#{f(|x| {\n    x\n  })}\"\n}\n";
    for width in [100, 10] {
        assert_eq!(
            format_with_width(src, width).unwrap(),
            expected,
            "width {width}"
        );
    }
}

/// An empty sequence has no element to put on its own line (`[fmt.wrap]`), so `()` is never
/// broken, even when the line it is on does not fit. The sequence that does not fit breaks instead.
#[test]
fn 空の引数列は割らない() {
    let expected = "fn main() {\n  chars = [\n    List.range(0x20, 0x7F),\n    [0xE9, 0x3042, 0x1F600],\n    List.range(0x00, 0x20),\n    [0x7F],\n  ].flatten().map(|c| c + 1)\n  dbg(chars)\n}\n";
    let one_line = "fn main() {\n  chars = [List.range(0x20, 0x7F), [0xE9, 0x3042, 0x1F600], List.range(0x00, 0x20), [0x7F]].flatten().map(|c| c + 1)\n  dbg(chars)\n}\n";
    assert_eq!(format(one_line).unwrap(), expected);
    // A line starting with `.` continues the previous one (`[lex.continuation]`).
    let before_dot = "fn main() {\n  chars = [List.range(0x20, 0x7F), [0xE9, 0x3042, 0x1F600], List.range(0x00, 0x20), [0x7F]]\n    .flatten()\n    .map(|c| c + 1)\n  dbg(chars)\n}\n";
    assert_eq!(format(before_dot).unwrap(), expected);
    // With nothing else to break, the line is left over the width.
    let long = format!("fn main() {{\n  x = {}.f()\n}}\n", "a".repeat(100));
    assert_eq!(format(&long).unwrap(), long);
    for width in WIDTHS {
        let out = format_with_width("fn main() {\n  aaaa.f().g()\n}\n", *width).unwrap();
        assert!(!out.contains("(\n"), "width {width}:\n{out}");
    }
}

/// Changes indentation and the amount of whitespace between tokens, but not where newlines are.
fn reshuffle(src: &str, seeds: &[u8]) -> String {
    let tokens = emela_syntax::lex(src).tokens;
    let mut out = String::new();
    let mut seed = seeds.iter().cycle();
    let mut line_start = true;
    for t in tokens {
        let text = &src[t.range];
        match t.kind {
            emela_syntax::SyntaxKind::WHITESPACE => {
                let n = *seed.next().unwrap_or(&0) as usize % 4;
                // Indentation may be empty, but tokens need at least one space between them.
                let n = if line_start { n } else { n + 1 };
                out.push_str(&" ".repeat(n));
            }
            _ => out.push_str(text),
        }
        line_start = matches!(
            t.kind,
            emela_syntax::SyntaxKind::NEWLINE | emela_syntax::SyntaxKind::NEWLINE_CONT
        );
    }
    out
}

/// Adds or removes newlines between tokens right inside parentheses and brackets. Newlines
/// there are continuations (spec 2.5), so the reading does not change.
///
/// Newlines before a pipe (the hint for keeping the source's breaks), right after a comment,
/// and before a line comment are left alone.
fn rebreak(src: &str, seeds: &[u8]) -> String {
    use emela_syntax::SyntaxKind::*;
    let tokens = emela_syntax::lex(src).tokens;
    let mut out = String::new();
    let mut seed = seeds.iter().cycle();
    let mut stack = Vec::new();
    let mut prev = None;
    for (i, t) in tokens.iter().enumerate() {
        let text = &src[t.range];
        let in_parens = matches!(stack.last(), Some(L_PAREN | L_BRACK));
        let next = tokens[i + 1..]
            .iter()
            .map(|t| t.kind)
            .find(|k| !matches!(k, WHITESPACE | NEWLINE | NEWLINE_CONT));
        let choice = *seed.next().unwrap() % 4;
        match t.kind {
            NEWLINE_CONT
                if in_parens
                    && choice == 0
                    && !matches!(prev, Some(COMMENT | DOC_COMMENT))
                    && !matches!(next, Some(PIPE_GT | COMMENT | DOC_COMMENT) | None) =>
            {
                out.push(' ');
            }
            k if in_parens
                && choice == 1
                && !k.is_trivia()
                && k != NEWLINE
                && !matches!(
                    k,
                    PIPE_GT | STRING_QUOTE | TRIPLE_QUOTE | STRING_TEXT | INTERP_START
                )
                // A line break never precedes postfix `?` and `!`, nor the name or the closing
                // `?` of `?T?` (`[fn.operator]`): one there changes the reading.
                && !(k == QUESTION
                    || (k == BANG
                        && matches!(
                            prev,
                            Some(
                                R_PAREN | R_BRACK | R_BRACE | LOWER_NAME | UPPER_NAME
                                    | TYPE_NAME | INT | FLOAT | STRING_QUOTE | BANG | QUESTION
                            )
                        ))
                    || (prev == Some(QUESTION) && matches!(k, TYPE_NAME | UPPER_NAME))) =>
            {
                out.push('\n');
                out.push_str(text);
            }
            _ => out.push_str(text),
        }
        match t.kind {
            L_PAREN | L_BRACK | L_BRACE | INTERP_START => stack.push(t.kind),
            R_PAREN | R_BRACK | R_BRACE | INTERP_END => {
                stack.pop();
            }
            STRING_QUOTE if stack.last() == Some(&STRING_QUOTE) => {
                stack.pop();
            }
            STRING_QUOTE => stack.push(STRING_QUOTE),
            _ => {}
        }
        if !matches!(t.kind, WHITESPACE) {
            prev = Some(t.kind);
        }
    }
    out
}

/// Inserts a trailing comment before a newline and a line comment right after one. Comments are
/// skipped when deciding continuation, so the reading does not change.
fn add_comments(src: &str, seeds: &[u8]) -> String {
    use emela_syntax::SyntaxKind::*;
    let tokens = emela_syntax::lex(src).tokens;
    let mut out = String::new();
    let mut seed = seeds.iter().cycle();
    let mut prev = None;
    for (i, t) in tokens.iter().enumerate() {
        let text = &src[t.range];
        if matches!(t.kind, NEWLINE | NEWLINE_CONT) {
            let choice = *seed.next().unwrap() % 4;
            if choice == 0 && !matches!(prev, Some(COMMENT | DOC_COMMENT)) {
                out.push_str(&format!(" # t{i}"));
            }
            out.push_str(text);
            // A comment-only line before a `derive` on the next line makes the parser fail
            // (an emela-syntax issue; per spec 2.5 comment-only lines should be skipped).
            let next_is_derive = tokens[i + 1..]
                .iter()
                .find(|t| !t.kind.is_trivia() && t.kind != NEWLINE)
                .is_some_and(|t| &src[t.range] == "derive");
            if choice == 1 && !next_is_derive {
                out.push_str(&format!("# o{i}\n"));
            }
        } else {
            out.push_str(text);
        }
        if t.kind != WHITESPACE {
            prev = Some(t.kind);
        }
    }
    out
}

/// The name, the text and the formatted text of every input, which every case below starts from.
static FORMATTED: LazyLock<Vec<(String, String, String)>> = LazyLock::new(|| {
    let formatted = |(name, src): (String, String)| {
        let out = format(&src).unwrap_or_else(|e| panic!("cannot format {name}: {e}"));
        (name, src, out)
    };
    inputs().into_iter().map(formatted).collect()
});

proptest! {
    // Each case formats every input, so keep the number of cases small.
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn 空白の量によらず同じ結果(seeds in proptest::collection::vec(any::<u8>(), 1..32)) {
        for (name, src, expected) in FORMATTED.iter() {
            let shuffled = reshuffle(src, &seeds);
            let got = format(&shuffled).unwrap_or_else(|e| panic!("{name}: {e}\n{shuffled}"));
            prop_assert_eq!(&got, expected, "{}", name);
        }
    }

    /// The output is not compared with the original input, so `decls.emel` is included too
    /// (comments are also added on the line before `derive`).
    #[test]
    fn コメントを足しても壊れない(seeds in proptest::collection::vec(any::<u8>(), 1..64)) {
        for (name, src, _) in FORMATTED.iter() {
            let commented = add_comments(src, &seeds);
            for width in [100, 30] {
                check(&format!("{name}\n{commented}"), &commented, width);
            }
        }
    }

    #[test]
    fn 括弧の中の改行によらず同じ結果(seeds in proptest::collection::vec(any::<u8>(), 1..64)) {
        for (name, src, expected) in FORMATTED.iter() {
            let rebroken = rebreak(src, &seeds);
            let got = format(&rebroken).unwrap_or_else(|e| panic!("{name}: {e}\n{rebroken}"));
            prop_assert_eq!(&got, expected, "{}\n{}", name, rebroken);
        }
    }
}

/// `uses {}` on an external function that is not a `suspend fn` is rewritten as `pure fn`, together
/// with `use {}` (E1404), and the output has nothing left to rewrite (`[fmt.signature]`,
/// `[fmt.io]`). A clause with a comment inside is not rewritten.
#[test]
fn uses_nothing_external_is_rewritten_as_pure_fn() {
    let src = "@external(js, \"a\")\nfn a(x: Int) -> Int uses {}\n\n@external(js, \"b\")\npub fn b(f: Int) -> Int use {}\n\n@external(js, \"c\")\nfn c(x: Int) -> Int # why\n  uses {}\n";
    let out = check("uses_nothing", src, 100);
    assert_eq!(
        out,
        "@external(js, \"a\")\npure fn a(x: Int) -> Int\n\n@external(js, \"b\")\npub pure fn b(f: Int) -> Int\n\n@external(js, \"c\")\npure fn c(x: Int) -> Int # why\n"
    );
    // The comments around the clause stay.
    let src =
        "@external(js, \"a\")\n# a\nfn a() -> Int # b\n  # c\n  uses {} # d\n\nfn b() { 1 }\n";
    let out = check("comments_around", src, 100);
    assert_eq!(
        out,
        "@external(js, \"a\")\n# a\npure fn a() -> Int # b\n# c\n# d\n\nfn b() { 1 }\n"
    );
    for kept in [
        "@external(js, \"a\")\nsuspend fn a() -> Int uses {}\n",
        "@external(js, \"a\")\nfn a() -> Int uses { ProcessHost }\n",
        "@external(js, \"a\")\npure fn a() -> Int uses {}\n",
        "fn a() -> Int uses {} { 1 }\n",
    ] {
        assert_eq!(check("kept", kept, 100), kept);
    }
    let comment = "@external(js, \"a\")\nfn a() -> Int uses {\n  # why\n}\n";
    let out = check("comment", comment, 100);
    assert!(out.contains("# why") && !out.contains("pure"), "{out}");
}

/// [fmt.block], [lex.continuation]: a trailing comment prevents joining
/// else to the preceding brace, even inside a string interpolation.
#[test]
fn else_after_comment_in_interpolation() {
    for (gap, expected_gap) in [("\n", " "), ("  # why\n", " # why\n  ")] {
        let src = format!("fn f() {{\n  \"#{{if ok {{ 1 }}{gap}else {{ 2 }}}}\"\n}}\n");
        let out = check("interpolated if", &src, 100);
        assert!(out.contains(&format!("}}{expected_gap}else {{")), "{out}");
    }
}

fn parse_markup(src: &str) -> Parse {
    let features = SyntaxFeatures {
        markup: true,
        ..Default::default()
    };
    parse_with(src, features)
}

/// Markup in a `.emelx` (experimental `markup`, `[fmt.markup]`), with the same properties at every width:
/// idempotence, the tokens (markup text compared by its value) and the comments.
fn check_markup(name: &str, src: &str, width: usize) -> String {
    let out = emela_fmt::format_markup_with_width(src, width)
        .unwrap_or_else(|e| panic!("cannot format {name} (width {width}): {e}"));
    let again = emela_fmt::format_markup_with_width(&out, width).unwrap();
    assert_eq!(again, out, "{name} (width {width}) is not idempotent");
    let before = parse_markup(src).syntax();
    let after = parse_markup(&out).syntax();
    assert_eq!(
        normalized_tokens(&before),
        normalized_tokens(&after),
        "{name} (width {width}) changed the tokens"
    );
    assert_eq!(
        comment_texts(&before),
        comment_texts(&after),
        "{name} (width {width}) changed the comments"
    );
    out
}

#[test]
fn markup_snapshots() {
    insta::glob!("../test_data", "*.emelx", |path| {
        let src = std::fs::read_to_string(path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy();
        for &width in WIDTHS {
            check_markup(&name, &src, width);
        }
        insta::assert_snapshot!(check_markup(&name, &src, 100));
    });
}

/// Only the line breaks the source has inside markup text are moved: none is added next to text,
/// because whitespace without a line break is part of the text's value.
#[test]
fn markup_text_keeps_its_value() {
    let src = "fn f() {\n  <p>  a <b>x</b> c  </p>\n}\n";
    assert_eq!(emela_fmt::format_markup_with_width(src, 10).unwrap(), src);
}

/// `[fmt.markup]`: a hole with only comments stays where it is, also in an element that is kept as
/// written because of another comment.
#[test]
fn markup_holes_with_only_comments() {
    let src = "fn f() {\n  <ul>\n      {   # the newest first\n   # and then\n # the rest\n      }\n    a {# b\n } c {each(xs, |x| <li>{# d\n    }#{x}</li>)}\n  </ul>\n}\n";
    for &width in WIDTHS {
        check_markup("comments", src, width);
    }
    let out = "fn f() {\n  <ul>\n    {# the newest first\n      # and then\n      # the rest\n    }\n    a {# b\n    } c {each(\n      xs,\n      |x| <li>{# d\n      }#{x}</li>,\n    )}\n  </ul>\n}\n";
    assert_eq!(check_markup("comments", src, 100), out);
    let inline = "fn f() {\n  <p>a{# b\n  }c</p>\n}\n";
    assert_eq!(check_markup("inline", inline, 100), inline);
    let in_code = "fn f() {\n  <p a={\n    # why\n    x\n  }>\n      a  {# b\n  }\n  </p>\n}\n";
    assert_eq!(check_markup("in_code", in_code, 100), in_code);
}

/// Comments around an element, a multiline string in one that is kept as written, and a `\r` that is
/// no line break.
#[test]
fn markup_comments_strings_and_returns() {
    let around = "fn f() {\n  # before\n  <p /> # after\n  g(\n    # first\n    <p>x</p>, # x\n    <p a={\n      # why\n      y\n    } />, # y\n  )\n}\n";
    let string =
        "fn f() {\n  <p a={\n    # comment\n    \"\"\"\n      a\n\n    b\n    \"\"\"\n  } />\n}\n";
    for &width in WIDTHS {
        check_markup("around", around, width);
        check_markup("string", string, width);
        check_markup("moved", &string.replace("\n  <p", "\n<p"), width);
        check_markup("return", "fn f() {\n  <p>a\r<b />\nc</p>\n}\n", width);
        // A CR of the value before a line break, in an element that is kept as written.
        check_markup("cr", &string.replace("      a\n", "      a\r\r\n"), width);
    }
    assert_eq!(check_markup("around", around, 100), around);
    assert_eq!(check_markup("string", string, 100), string);
}

/// White space that is not that of the language is text, also before a line break.
#[test]
fn markup_text_with_other_white_space() {
    let src = "fn f() {\n  <p>\n    あ\u{3000}\n    い  \t\n  </p>\n}\n";
    let out = "fn f() {\n  <p>\n    あ\u{3000}\n    い\n  </p>\n}\n";
    assert_eq!(check_markup("other_space", src, 100), out);
}

/// Pieces of markup put together at random are formatted without a change of their meaning, at every
/// width.
#[test]
fn markup_of_any_shape() {
    const PIECES: &[&str] = &[
        "a",
        " ",
        "\n",
        "  b c",
        "\n    ",
        "#{n}",
        "{n}",
        "{g(n, n)}",
        "{# c\n}",
        "{\n# d\n  # e\n}",
        "<b />",
        "<b>",
        "</b>",
        "<b x=\"s\" y={n}>",
        "<b long_attribute_name={|| g(n)} z />",
        "<>",
        "</>",
        "{each(ns, |m| <b>#{m}</b>)}",
        "{each(ns, |m| {\n<b>\n#{m}</b>\n})}",
        "{n # f\n}",
        "\r",
        "<b y={# g\n\"\"\"\n    h\n  \"\"\"} />",
        "\u{3000}",
    ];
    let mut formatted = 0;
    let mut state = 7u64;
    for _ in 0..1_000 {
        let mut src = String::from("fn f() {\n  <p>");
        let mut open = vec!["</p>"];
        for _ in 0..8 {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let piece = PIECES[(state >> 33) as usize % PIECES.len()];
            // Only the closing tag of what is open.
            match piece {
                "</b>" | "</>" if open.last() != Some(&piece) => continue,
                "</b>" | "</>" => {
                    open.pop();
                }
                "<>" => open.push("</>"),
                _ if piece.starts_with("<b") && !piece.ends_with("/>") => open.push("</b>"),
                _ => {}
            }
            src.push_str(piece);
        }
        src.extend(open.iter().rev().copied());
        src.push_str("\n}\n");
        assert_eq!(parse_markup(&src).diagnostics(), [], "{src}");
        for width in [100, 24] {
            check_markup(&src, &src, width);
        }
        formatted += 1;
    }
    assert_eq!(formatted, 1_000);
}

/// Experimental `dyn-handler` (`[fmt.block]`, `[fmt.decl]`): one space around `dyn` and before
/// `->`, the parameters broken when the head does not fit, and the items of `provide` one per line
/// unless they were on one.
#[test]
fn dyn_handler_を整形する() {
    let src = r##"effect   Files {
  handler   Fixed :Reader
  suspend   dyn   handler Open( path:String )->Reader+Writer fails   IoError
  dyn handler Scratch()->Reader
}
pub dyn   handler  LoggedFiles[S]( a:Int,b : S )->Files+Logger   fails   Boom|Other{
  with log=Logger{
    provide{
      # comment
      dyn handler Open( path ){
        log.info("open")
        provide{
          fn read(max){sys_read(fd, max)}

          release{ sys_close(fd) escape { _ -> () } }
        }
      }
      handler Fixed{ fn read(){1} }
    }
  }
}
dyn handler VeryLongNameOfAHandler(first_parameter: String, second_parameter: Int) -> FirstEffect + SecondEffect fails FirstError { provide { fn read() { 1 } } }
dyn handler One() -> Reader { provide { fn read() { 1 } } }
dyn handler Two(n: Int) -> Reader { if n > 0 { provide { fn read() { 1 } } } else { provide { fn read() { 2 }
 fn write() { 2 } } } }
"##;
    let formatted = r##"effect Files {
  handler Fixed: Reader
  suspend dyn handler Open(path: String) -> Reader + Writer fails IoError
  dyn handler Scratch() -> Reader
}
pub dyn handler LoggedFiles[S](a: Int, b: S) -> Files + Logger fails Boom | Other {
  with log = Logger {
    provide {
      # comment
      dyn handler Open(path) {
        log.info("open")
        provide {
          fn read(max) { sys_read(fd, max) }

          release { sys_close(fd) escape { _ -> () } }
        }
      }
      handler Fixed { fn read() { 1 } }
    }
  }
}
dyn handler VeryLongNameOfAHandler(
  first_parameter: String,
  second_parameter: Int,
) -> FirstEffect + SecondEffect fails FirstError { provide { fn read() { 1 } } }
dyn handler One() -> Reader { provide { fn read() { 1 } } }
dyn handler Two(n: Int) -> Reader {
  if n > 0 {
    provide { fn read() { 1 } }
  } else {
    provide {
      fn read() { 2 }
      fn write() { 2 }
    }
  }
}
"##;
    assert_eq!(format(src).unwrap(), formatted);
    assert_eq!(format(formatted).unwrap(), formatted);
}
