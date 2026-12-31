//! The warnings about effects with type parameters used or provided by name (W4301, W4102,
//! `[effect.decl]`), and about what of std changes with them (W4103, `[effect.state]`; W5101,
//! `[lib.http-service]`), as `[diag.list]` gives them.

use emela_driver::{Severity, Typecheck, render};

use super::check_except;
use super::dyn_handler::summary;

const STATE_NOTE: &str = "= note: a State that a test handler of std requires, like `State[List[String]]` of `TestConsole`, is rewritten together with the handler, from the next minor version (W4103)";
const SPAWN_NOTE: &str = "= note: the Spawn that `Http.serve` provides to its app is rewritten together with the app, from the next minor version (W5101)";
const STATE_HELP: &str = "= help: take a capability, like `c: use State[Int]`, or declare a label, like `effect Hits of State[Int]`";

const DECLARATIONS: &str = r#"import Std.Console.{Console, TestConsole}
import Std.Http
import Std.Queue.{Queue}
import Std.State.{State}
import Std.Task.{Spawn, Task, Tasks}
effect Repo[K, V] { fn find(key: K) -> V }
effect Hits of State[Int]
effect Users of Repo[Int, String]
effect Hush { fn hush() -> () }
effect Pool[A] { handler Open(): Hush }
effect Repos { handler Fresh(): Repo[Int, String] }
handler Fixed: Repo[Int, String] { fn find(key) { "a" } }
handler Stored: Repos { handler Fresh(): Repo[Int, String] { fn find(key) { "b" } } }
handler Pooled: Pool[Int] { handler Open(): Hush { fn hush() { () } } }
type Counter(st: use State[Int])
fn bump(c: use State[Int]) -> Int { c.get() }
"#;

/// The diagnostics of `src` after [`DECLARATIONS`]: for each its place, its message, its notes and
/// its helps, one per line. The warnings of the declarations are left out.
fn found(src: &str) -> Vec<String> {
    let whole = format!("{DECLARATIONS}{src}");
    let analysis = check_except(
        &crate::HANDLER_FORMS,
        &[("app/Pome.toml", ""), ("app/src/main.emel", &whole)],
        "app",
        &mut Typecheck::default(),
    );
    let errors: Vec<_> = (analysis.diagnostics.iter())
        .filter(|d| d.severity == Severity::Error)
        .collect();
    assert!(
        errors.is_empty(),
        "{}",
        render(&analysis.diagnostics, &analysis.sources, false)
    );
    summary(&analysis, DECLARATIONS, true)
}

/// The first line of each diagnostic of `src`: its place, code and message.
fn places(src: &str) -> Vec<String> {
    let mut found = found(src);
    found.retain(|l| !l.starts_with("= "));
    found
}

#[track_caller]
fn check(src: &str, expected: &[&str]) {
    let found = places(src);
    assert_eq!(found, expected, "\n{}", found.join("\n"));
}

/// W4301 at the name of the effect, in each place that `[effect.decl]` lists.
#[test]
fn used_by_name() {
    let mut found = Vec::new();
    // The uses clause of an fn, of a local fn and of an operation's function type, and an effect
    // alias, used or not.
    found.extend(places(
        r#"fn f() -> Int uses { State[Int] } {
  s <- State[Int]
  s.get()
}
fn g(run: fn() -> Int uses { State[Int], Io }) -> () uses { State[Int], Io } {
  _s <- State[Int]
  fn local() -> Int uses { State[Int] } { f() }
  _ = local() + run()
}
"#,
    ));
    // An effect set written as a type argument.
    found.extend(places(
        r#"fn f(t: use Tasks[{}, { State[Int] }]) { _ = t }
"#,
    ));
    // A named item that binds the effect, both sides of `by`, and a handler member opened through
    // the name of its effect.
    found.extend(places(
        r#"fn f() {
  with Pooled, s = State[Int], Hits by State[Int], Users by Repo[Int, String] {
    s.set(1)
    with Pool.Open() {
      h <- Hush
      h.hush()
    }
    with h = Pool.Open() { h.hush() }
    with Hush by Pool.Open() {
      h <- Hush
      h.hush()
    }
  }
}
"#,
    ));
    // An expression in an init that opens a handler member through the name.
    found.extend(places(
        r#"handler Held(h: use Hush): Hush {
  init() { Self(h: Pool.Open()) }
  fn hush() { self.h.hush() }
}
"#,
    ));
    // A layer item.
    found.extend(places("layer Opened { Pool.Open() }\n"));
    insta::assert_snapshot!(found.join("\n"));
}

/// W4301 at the result type, when a capability set in it is the name of the effect as no parameter
/// has a capability of it (`[type.rules]`): written, nested, and hidden in a declaration.
#[test]
fn result_types() {
    let found = places(
        r#"fn written() -> Option[use State[Int]] { None }
fn hidden() -> Option[Counter] { None }
fn task() -> Option[Task[Int]] { None }
fn given(c: use State[Int]) -> use State[Int] { c }
fn held(c: use State[Int]) -> Counter { Counter(st: c) }
"#,
    );
    insta::assert_snapshot!(found.join("\n"));
}

/// The helps and the notes of W4301. A label is only of an effect without type parameters of the
/// fn, a built-in effect has no label, and a named item without parentheses of an effect with a
/// built-in handler may have meant to open it.
#[test]
fn helps_of_a_use() {
    let helps = |src: &str| -> Vec<String> {
        let mut found = found(src);
        found.retain(|l| l.starts_with("= "));
        found
    };
    let uses = |effect: &str| helps(&format!("fn f() uses {{ {effect} }} {{ () }}\n"));
    assert_eq!(uses("State[Int]"), [STATE_NOTE, STATE_HELP]);
    assert_eq!(
        uses("State[List[Option[Int]]]")[1],
        "= help: take a capability, like `c: use State[List[Option[Int]]]`, or declare a label, like `effect Hits of State[List[Option[Int]]]`"
    );
    assert_eq!(
        helps("fn f[S](x: S) -> S uses { State[S] } { x }\n")[1],
        "= help: take a capability, like `c: use State[S]`, or declare a label, like `effect Hits of State[Int]`"
    );
    assert_eq!(
        uses("Repo[Int, String]"),
        [
            "= help: take a capability, like `c: use Repo[Int, String]`, or declare a label, like `effect Hits of Repo[Int, String]`"
        ]
    );
    assert_eq!(
        uses("Tasks[{}, { State[Int], Hush }]")[0],
        "= help: take a capability, like `tasks: use Tasks[{}, { State[Int], Hush }]`"
    );
    assert_eq!(
        uses("Spawn[{}, {}]"),
        [
            SPAWN_NOTE,
            "= help: take a capability, like `spawn: use Spawn[{}, {}]`"
        ]
    );
    assert_eq!(
        helps("fn f() { with q = Queue[Int] { q.close() } }\n"),
        [
            "= help: take a capability, like `queue: use Queue[Int]`, or open a new one: `Queue(capacity: ...)`"
        ]
    );
    assert_eq!(
        helps("fn f() { with s = State[Int] { s.set(1) } }\n"),
        [
            STATE_NOTE,
            &format!("{STATE_HELP}, or open a new one: `State(initial: ...)`")
        ]
    );
}

/// Neither W4301 nor W4102: the uses that remain (`[effect.decl]`). A declaration may name the
/// effect in the head of a handler, in the base of a label, in the uses clause of a type and in
/// the type of a capability; a capability is used by itself; a label is used by name.
#[test]
fn accepted() {
    check(
        r#"effect Total of State[Int]
fn total(c: use State[Int]) -> Int uses { Total } {
  t <- Total
  t.set(c.get())
  t.get() + bump(c)
}
fn repo(r: use Repo[Int, String]) -> String { r.find(1) }
fn f() -> Int {
  with c = State(1), Total by State(0), r = Fixed, t = Tasks() {
    task = t.start(|| 1)
    _ = repo(r)
    n = with Hits by c {
      hits <- Hits
      hits.get()
    }
    _ = with Users by r {
      users <- Users
      users.find(n)
    }
    total(c) + task.join()
  }
}
"#,
        &[],
    );
}

/// W4102 at an item without a name. The helps depend on what the item is.
#[test]
fn provided_by_name() {
    let src = r#"fn f(c: use State[Int], q: use Queue[Int], r: use Repo[Int, String]) {
  with State(0) { () }
  with Fixed { () }
  with Tasks() { () }
  with Queue[Int](capacity: 1) { () }
  with Stored { with Repos.Fresh() { () } }
  with State[Int] by c { () }
  with Repo[Int, String] by r { () }
  with Queue[Int] by q { () }
}
layer App { Fixed, State(0) }
"#;
    let found = found(src);
    insta::assert_snapshot!(found.join("\n"));
}

/// W4103 for each test handler of std, wherever an item opens it, with its form from the next
/// minor version.
#[test]
fn test_handlers() {
    let imports = r#"import Std.Clock.{TestClock}
import Std.Command.{TestCommand}
import Std.FileSystem.{TestFileSystem}
import Std.Http.{TestHttp}
import Std.Process.{TestStderr, TestStdin, TestStdout}
"#;
    let whole = format!(
        "{imports}{}",
        "import Std.Console.{TestConsole}\nlayer La { TestConsole }\nlayer Lb { TestClock }\nlayer Lc { TestStdin }\nlayer Ld { TestStdout }\nlayer Le { TestStderr }\nlayer Lf { TestFileSystem }\nlayer Lg { TestHttp }\nlayer Lh { TestCommand }\n"
    );
    let analysis = check_except(
        &crate::HANDLER_FORMS,
        &[("app/Pome.toml", ""), ("app/src/main.emel", &whole)],
        "app",
        &mut Typecheck::default(),
    );
    let found = summary(&analysis, imports, true);
    insta::assert_snapshot!(found.join("\n"));
}

/// W5101 at the fn, with its own names in the help. The R of the fn decides whether the help
/// starts tasks.
#[test]
fn serve_without_a_background() {
    let imports = "import Std.Http\nimport Std.Http.Request.{Request}\nimport Std.Http.Response.{Response}\nimport Std.Task.{Spawn}\nerror Boom derive Show\n";
    let run = |app: &str| {
        let whole = format!("{imports}{app}");
        let analysis = check_except(
            &crate::HANDLER_FORMS,
            &[("app/Pome.toml", ""), ("app/src/main.emel", &whole)],
            "app",
            &mut Typecheck::default(),
        );
        summary(&analysis, imports, true).join("\n")
    };
    let mut found = Vec::new();
    for app in [
        "@entry(Http.serve)\npub fn app(req: Request) -> Response { Response.new(200, req.url) }\n",
        "@entry(Http.serve)\npub fn serve(request: Request) -> Response {\n  spawn <- Spawn[{}, {}]\n  spawn.start(|| ())\n  Response.new(200, request.url)\n}\n",
        "@entry(Http.serve)\npub fn app(request: Request) -> Response {\n  spawn <- Spawn[Boom, {}]\n  spawn.start(|| fail Boom)\n  Response.new(200, request.url)\n}\n",
    ] {
        found.push(run(app));
    }
    insta::assert_snapshot!(found.join("\n\n"));
}

/// E4410 for an effect with type parameters: the help does not use it by name, and the type
/// arguments left out are not E4008 in addition.
#[test]
fn use_expressions() {
    for (written, help) in [
        ("State[Int]", STATE_HELP),
        ("State", STATE_HELP),
        (
            "Repo",
            "= help: take a capability, like `c: use Repo[..., ...]`, or declare a label, like `effect Hits of Repo[..., ...]`",
        ),
        (
            "Tasks",
            "= help: take a capability, like `tasks: use Tasks[E, R]`",
        ),
    ] {
        let whole = format!("{DECLARATIONS}fn f() {{\n  x = use {written}\n  x\n}}\n");
        let analysis = check_except(
            &crate::HANDLER_FORMS,
            &[("app/Pome.toml", ""), ("app/src/main.emel", &whole)],
            "app",
            &mut Typecheck::default(),
        );
        let found = summary(&analysis, DECLARATIONS, true);
        assert_eq!(
            found[..2],
            [
                format!("2:7 error[E4410]: `use {written}` cannot be written as an expression"),
                help.to_owned()
            ],
            "{found:?}"
        );
        assert!(!found.iter().any(|l| l.contains("E4008")), "{found:?}");
    }
}

/// E4301 of an effect that a named item could have provided (`[effect.with]`): without the name
/// the item would be W4102, except for State, which a test handler of std finds only by name.
#[test]
fn help_of_a_named_item() {
    for (item, name, body, help) in [
        (
            "r = Fixed",
            "Repo[Int, String]",
            "x <- Repo[Int, String]\n  _ = x.find(1)",
            "= help: call through `r`",
        ),
        (
            "c = State(0)",
            "State[Int]",
            "x <- State[Int]\n  x.set(1)",
            "= help: remove `c =` to provide it by name, or call through `c`",
        ),
    ] {
        let whole = format!(
            "{DECLARATIONS}fn by() uses {{ {name} }} {{\n  {body}\n}}\nfn f() uses {{}} {{ with {item} {{ by() }} }}\n"
        );
        let analysis = check_except(
            &crate::HANDLER_FORMS,
            &[("app/Pome.toml", ""), ("app/src/main.emel", &whole)],
            "app",
            &mut Typecheck::default(),
        );
        let found = summary(&analysis, DECLARATIONS, true);
        let at = found.iter().position(|l| l.contains("error[E4301]"));
        let at = at.unwrap_or_else(|| panic!("{found:?}"));
        assert_eq!(found.last().unwrap(), help, "{found:?} {at}");
    }
}
