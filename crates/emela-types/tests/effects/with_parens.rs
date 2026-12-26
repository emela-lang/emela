//! The item list of a `with` in parentheses (`[effect.with]`, `[grammar.expr]`).

use super::render_handlers;

/// The cases of [`parenthesized_items_have_the_same_meaning`]: the items of a `with` written
/// without parentheses, and the body.
const CASES: &[(&str, &str)] = &[
    // A later item without a name takes precedence for the same effect.
    ("Loud, Quiet", "say()"),
    // An item meets the requirement of another item of the same with, which is initialized
    // after it.
    (
        r#"Counter(start: count("c")), Tagged(tag: name("t"))"#,
        "next()",
    ),
    // The arguments of an overridden handler are not evaluated: Config is not in the R.
    ("RemoteKv(url: config_url()), FakeKv", "get()"),
    // A named item provides nothing by name.
    (
        r#"log = Tagged(tag: "n"), Quiet"#,
        r#"log.log("a")
    say()"#,
    ),
    // A label item, and a layer overridden by a later item.
    (
        r#"Audit by Tagged(tag: "a")"#,
        r#"audit <- Audit
    audit.log("a")"#,
    ),
    ("AppLive(), Quiet", "next()"),
    // A layer cannot be bound: the diagnostic is the same.
    ("app = AppLive()", "()"),
];

const DECLS: &str = r#"
effect Log {
  fn log(msg: String) -> ()
}

effect Count {
  fn next() -> Int
}

effect Config {
  fn url() -> String
}

effect Kv {
  fn get(key: String) -> String
}

effect Audit of Log

handler Tagged(tag: String): Log {
  init(tag: String) { Self(tag:) }
  fn log(msg) { () }
}

handler Quiet: Log {
  fn log(msg) { () }
}

handler Loud: Log {
  fn log(msg) { () }
}

handler Counter(start: Int): Count {
  init(start: Int) {
    log <- Log
    log.log("counter")
    Self(start:)
  }
  fn next() { self.start + 1 }
}

handler RemoteKv(url: String): Kv {
  init(url: String) { Self(url:) }
  fn get(key) { self.url }
}

handler FakeKv: Kv {
  fn get(key) { "" }
}

layer AppLive {
  Tagged(tag: "app")
  Counter(start: 0)
}

fn name(s: String) -> String { s }

fn config_url() -> String uses { Config } {
  config <- Config
  config.url()
}

fn say() uses { Log } {
  log <- Log
  log.log("a")
}

fn next() -> Int uses { Count } {
  count <- Count
  count.next()
}

fn get() -> String uses { Kv } {
  kv <- Kv
  kv.get("k")
}

fn count(s: String) -> Int { 1 }
"#;

/// The program of [`CASES`], each `with` written by `head` from its items.
fn program(head: impl Fn(&str) -> String) -> String {
    let mut src = DECLS.to_owned();
    for (i, (items, body)) in CASES.iter().enumerate() {
        src.push_str(&format!(
            "\nfn case{i}() {{\n  {} {{\n    {body}\n  }}\n}}\n",
            head(items)
        ));
    }
    src
}

/// Writes the header of a `with` (up to `{`) from its items.
type Head = fn(&str) -> String;

/// The forms of a `with` header other than the bare list: in parentheses on one line, with a
/// trailing comma, across lines (one item per line, with and without a trailing comma), and a
/// trailing comma without parentheses.
fn variants() -> Vec<(&'static str, Head)> {
    vec![
        ("one line", |items| format!("with ({items})")),
        ("trailing comma", |items| format!("with ({items},)")),
        ("across lines", |items| {
            format!("with (\n    {},\n  )", items.replace(", ", ",\n    "))
        }),
        ("across lines, no trailing comma", |items| {
            format!("with (\n    {}\n  )", items.replace(", ", ",\n    "))
        }),
        ("trailing comma without parentheses", |items| {
            format!("with {items},")
        }),
    ]
}

/// Runs of whitespace as one space: the renderer quotes the source of a `with`, and quotes a
/// line break in it as a line break in one place and as a space in another.
fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Enclosing the item list in parentheses, on one line or across lines, with or without a
/// trailing comma, changes nothing: the type and the R of each function, the handlers each
/// `with` provides in their order of initialization, and the diagnostics are those of the bare
/// list (`[effect.with]`). The output differs only in the text of the `with` it quotes. A
/// trailing comma without parentheses is the same (`[grammar.expr]`).
#[test]
fn parenthesized_items_have_the_same_meaning() {
    let bare = render_handlers(&program(|items| format!("with {items}")));
    insta::assert_snapshot!(bare);
    for (variant, head) in variants() {
        let got = render_handlers(&program(head));
        let mut expected = bare.clone();
        for (items, _) in CASES {
            expected = expected.replace(&format!("with {items}"), &head(items));
        }
        assert_eq!(squeeze(&got), squeeze(&expected), "{variant}");
    }
}
