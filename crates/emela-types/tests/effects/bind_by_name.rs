//! Items `x = E` and `x = L` of a `with` (`[effect.with]`): they bind the capability that provides
//! an effect or a label by name, under an identity of their own.

use super::{render_effects, render_handlers};

const DECLS: &str = r#"
import Std.Queue.{Queue}
import Std.State.{State}
import Std.Task.{Spawn, Tasks}

effect Logger {
  fn info(msg: String) -> ()
}

effect Clock {
  fn now() -> Int
}

effect Cell[S] {
  fn get() -> S
}

effect Audit of Logger

effect Files {
  handler Open(path: String): Logger
}

handler Quiet: Logger {
  fn info(msg) { () }
}

handler Fixed: Clock {
  fn now() { 0 }
}

handler Empty[S]: Cell[S] {
  fn get() { panic("none") }
}

handler Kept(log: use Logger): Clock {
  init(log: use Logger) { Self(log:) }
  fn now() { 0 }
}

handler Stamped: Logger {
  fn info(msg) {
    clock <- Clock
    _ = clock.now()
    ()
  }
}

handler Disk: Files {
  handler Open(path: String): Logger {
    init(path: String) { Self(path:) }
    fn info(msg) { () }
  }
}

layer App {
  Quiet
}

fn audit(log: use Logger) { log.info("a") }

fn by_name() uses { Logger } {
  log <- Logger
  log.info("a")
}
"#;

fn lines(out: String, keep: impl Fn(&str) -> bool) -> Vec<String> {
    out.lines().filter(|l| keep(l)).map(str::to_owned).collect()
}

fn is_diagnostic(l: &str) -> bool {
    l.starts_with('`') || l.starts_with("resolve:")
}

fn diagnostics(src: &str) -> Vec<String> {
    lines(render_effects(&format!("{DECLS}{src}")), is_diagnostic)
}

/// The initialization order of the `with`s of `src`, which has no mistake.
fn order(src: &str) -> Vec<String> {
    let out = render_handlers(&format!("{DECLS}{src}"));
    assert_eq!(
        lines(out.clone(), is_diagnostic),
        Vec::<String>::new(),
        "{src}"
    );
    lines(out, |l| l.starts_with("with ") && l.contains(": init ["))
}

/// The diagnostics of `src`, each of which has to contain the text of the same place in `expected`.
#[track_caller]
fn reports(src: &str, expected: &[&str]) {
    let found = diagnostics(src);
    assert_eq!(found.len(), expected.len(), "{src}\n{found:#?}");
    for (f, e) in found.iter().zip(expected) {
        assert!(f.contains(e), "{src}\n{found:#?}");
    }
}

/// The declared type of `name` in `src`, which has no mistake.
#[track_caller]
fn type_of(name: &str, src: &str) -> String {
    let out = render_effects(&format!("{DECLS}{src}"));
    assert_eq!(
        lines(out.clone(), is_diagnostic),
        Vec::<String>::new(),
        "{src}"
    );
    let head = format!("{name}: ");
    out.lines()
        .find_map(|l| l.strip_prefix(&head))
        .unwrap_or_else(|| panic!("{out}"))
        .to_owned()
}

/// `[type.rules]`: x has the type `use E`, the with removes x from the R of the body and requires
/// E. For a label it is `use E` of the underlying effect, and the with requires the label.
#[test]
fn the_item_requires_the_effect() {
    let ty = |body: &str| type_of("f", &format!("fn f() {{\n  {body}\n}}\n"));
    assert_eq!(
        ty("with log = Logger { audit(log) }"),
        "fn() -> () uses { Logger }"
    );
    assert_eq!(
        ty("with log = Logger { log.info(\"a\") }"),
        "fn() -> () uses { Logger }"
    );
    assert_eq!(ty("with log = Logger { () }"), "fn() -> () uses { Logger }");
    assert_eq!(
        ty("with a = Audit { audit(a) }"),
        "fn() -> () uses { Audit }"
    );
    assert_eq!(
        ty("with c = Cell[Int] { c.get() }"),
        "fn() -> Int uses { Cell[Int] }"
    );
    // What the body uses by name is not provided by the item.
    assert_eq!(
        ty("with log = Logger { by_name() }"),
        "fn() -> () uses { Logger }"
    );
}

/// `[effect.with]`: an item without a name of the same with that provides E satisfies the
/// requirement, wherever it is written, and the item follows it (`[dyn.with]`). The item satisfies
/// no requirement itself.
#[test]
fn the_same_with_provides_the_effect() {
    let one = |items: &str| {
        let src = format!("fn main() {{\n  with {items} {{ () }}\n}}\n");
        let found = order(&src);
        assert_eq!(found.len(), 1, "{found:?}");
        found[0].split_once(": init ").unwrap().1.to_owned()
    };
    assert_eq!(one("Quiet, log = Logger"), "[Quiet, Logger <- Logger]");
    assert_eq!(one("log = Logger, Quiet"), "[Quiet, Logger <- Logger]");
    assert_eq!(one("log = Logger, App()"), "[Quiet, Logger <- Logger]");
    assert_eq!(
        one("log = Logger, Disk, Files.Open(\"a\")"),
        "[Disk, open Open, Logger <- Logger]"
    );
    // The label is used by the item: no W4201.
    assert_eq!(
        one("Audit by Quiet, a = Audit"),
        "[Audit by Quiet, Logger <- Audit]"
    );
    assert_eq!(
        one("a = Audit, Audit by Quiet"),
        "[Audit by Quiet, Logger <- Audit]"
    );
    // So is one listed alone, which provides its underlying effect.
    assert_eq!(
        one("Audit by Quiet, Audit, log = Logger"),
        "[Audit by Quiet, Logger <- Audit, Logger <- Logger]"
    );
    // The type arguments of a handler are inferred from the requirement.
    assert_eq!(one("Empty, c = Cell[Int]"), "[Empty, Cell <- Cell]");
    // A later item without a name still takes precedence, and the item never does.
    assert_eq!(
        one("log = Logger, Stamped, Quiet"),
        "[Quiet, Logger <- Logger]"
    );
    // An item that requires Logger does not get it from `log = Logger`.
    reports(
        "fn main() {\n  with log = Logger { by_name() }\n}\n",
        &["unhandled effects Logger"],
    );
}

/// `[effect.escape]`: the identity ends with the with that makes it (E4405), in the value, in a
/// closure, and in the R of a task of an outer group. The capability itself lives longer.
#[test]
fn the_identity_ends_with_the_with() {
    for body in [
        "with log = Logger { log }",
        "with log = Logger { || log.info(\"late\") }",
        "with log = Logger { [log] }",
        "with a = Audit { a }",
        "with Quiet, log = Logger { log }",
    ] {
        reports(&format!("fn f() {{\n  {body}\n}}\n"), &["CapabilityLeak"]);
    }
    // A task of an outer group outlives the with.
    reports(
        "fn f() {\n  with tasks = Tasks() { with log = Logger { tasks.start(|| log.info(\"a\")).join() } }\n}\n",
        &["CapabilityLeak"],
    );
    // Passed down, stored, and called in a closure that stays inside.
    reports(
        r#"
fn f(names: List[String]) uses { Logger } {
  with log = Logger {
    audit(log)
    all = [log, log]
    List.each(all, |l| l.info("a"))
    List.each(names, |n| log.info(n))
    with k = Kept(log:) { _ = k.now() }
  }
}
"#,
        &[],
    );
}

/// `[effect.handler]`: a field cannot record an identity that a with inside the init makes, nor a
/// handler opened through it (E4405). A parameter of init can.
#[test]
fn an_init_cannot_store_the_identity() {
    reports(
        r#"
handler Holds(log: use Logger): Clock {
  init {
    with log = Logger { Self(log:) }
  }
  fn now() { 0 }
}
"#,
        &["CapabilityLeak"],
    );
    reports(
        r#"
handler Holds(log: use Logger): Clock {
  init {
    with fs = Files { Self(log: fs.Open("a")) }
  }
  fn now() { 0 }
}
"#,
        &["CapabilityLeak"],
    );
    // An operation body needs no field.
    reports(
        r#"
handler Loud: Logger {
  fn info(msg) {
    with log = Logger { audit(log) }
  }
}
"#,
        &[],
    );
}

/// `[dyn.with]`: a group whose tasks use x is initialized after `x = E`, and so released before the
/// handler that x refers to.
#[test]
fn a_group_follows_the_identities_its_tasks_use() {
    let found = order(
        r#"
fn main() {
  with log = Logger, Quiet, tasks = Tasks() {
    tasks.start(|| log.info("a")).join()
  }
}
"#,
    );
    assert_eq!(found.len(), 1);
    assert!(
        found[0].ends_with(": init [Quiet, Logger <- Logger, Tasks]"),
        "{found:?}"
    );
}

/// E4101: cycles through the requirement of an item `x = E` and through the tasks that use x.
#[test]
fn cycles_through_the_item() {
    // `Relay` provides Logger with the tasks of the group, and a task uses that Logger.
    reports(
        r#"
effect Later {
  fn run() -> ()
}

handler Relay: Later {
  fn run() {
    tasks <- Tasks[{}, {}]
    _ = tasks.start(|| ())
    ()
  }
}

fn main() {
  with later = Later, Relay, Tasks() {
    tasks <- Tasks
    tasks.start(|| later.run()).join()
  }
}
"#,
        &["HandlerCycle { cycle: [\"Later\", \"Relay\", \"Tasks\", \"Later\"] }"],
    );
}

/// `[task.group]`, `[task.background]`: only Tasks and Spawn may omit their type arguments. The
/// others are E4008, and for a built-in handler with the name of its effect the help names it.
#[test]
fn type_arguments() {
    let named = |item: &str| format!("fn f() {{\n  with x = {item} {{ () }}\n}}\n");
    reports(&named("Tasks"), &[]);
    reports(&named("Tasks[{}, { Logger }]"), &[]);
    reports(&named("Spawn"), &[]);
    reports(&named("Queue[Int]"), &[]);
    reports(&named("State[Int]"), &[]);
    reports(&named("Cell[Int]"), &[]);
    reports(&named("Queue"), &["open: Some(\"Queue(capacity: ...)\")"]);
    // The requirement of an effect whose type arguments are missing is not reported as well.
    reports(
        "fn main() {\n  with q = Queue { () }\n}\n",
        &["MissingEffectTypeArgs"],
    );
    reports(&named("State"), &["open: Some(\"State(initial: ...)\")"]);
    reports(&named("Cell"), &["MissingEffectTypeArgs"]);
    reports(&named("Cell[Int, Int]"), &["WrongTypeArgCount"]);
    reports(&named("Logger[Int]"), &["WrongTypeArgCount"]);
    reports(&named("Audit[Int]"), &["WrongTypeArgCount"]);
    // The type arguments of the group are those of the outer one.
    reports(
        r#"
fn f() {
  with Tasks() {
    with tasks = Tasks { tasks.start(|| 1).join() }
  }
}
"#,
        &[],
    );
}

/// `[module.resolution]`: with parentheses the name of a built-in handler opens it; an effect or a
/// label takes none (E4104). A layer cannot be bound (E4105), nor an effect that only the host
/// provides (E4402).
#[test]
fn what_is_bound() {
    let named = |item: &str| format!("fn f() {{\n  with x = {item} {{ () }}\n}}\n");
    reports(&named("Tasks()"), &[]);
    reports(&named("Queue[Int](capacity: 1)"), &[]);
    reports(
        &named("Logger()"),
        &["UnexpectedInitArgs { name: \"Logger\", kind: \"effect\", parens: false }"],
    );
    reports(
        &named("Audit()"),
        &["UnexpectedInitArgs { name: \"Audit\", kind: \"label\", parens: false }"],
    );
    reports(&named("App()"), &["BoundLayer"]);
    reports(
        &named("Async"),
        &["UseHostEffect { effect: \"Async\", bound: true, host_kind: false, external: false }"],
    );
    reports(
        &named("Io"),
        &["UseHostEffect { effect: \"Io\", bound: true, host_kind: false, external: false }"],
    );
    reports(
        &named("External"),
        &["UseHostEffect { effect: \"External\", bound: true, host_kind: false, external: true }"],
    );
}
