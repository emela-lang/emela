//! Items `X by S` of a `with` (`[effect.label]`): X, an effect or a label, provided with the source
//! S.

use super::{render_effects, render_handlers};

const DECLS: &str = r#"
import Std.State.{State}
import Std.Task.{Spawn, Task, Tasks}

effect Logger {
  fn info(msg: String) -> ()
}

effect Clock {
  fn now() -> Int
}

effect Audit of Logger

effect Trace of Logger

effect Hits of State[Int]

effect Files {
  handler Open(path: String): Logger + Clock
}

error Failed

error Missing

type Pair(n: Int, log: use Logger, both: use Clock + Logger)

handler Quiet: Logger {
  fn info(msg) { () }
}

handler Loud(tag: String): Logger {
  init(tag: String) {
    if tag == "" { fail Missing } else { Self(tag:) }
  }
  fn info(msg) { () }
}

handler Fixed: Clock {
  fn now() { 0 }
}

handler Stamped: Logger + Clock {
  fn info(msg) {
    clock <- Clock
    _ = clock.now()
  }
  fn now() { 0 }
}

handler Disk: Files {
  handler Open(path: String): Logger + Clock {
    init(path: String) { Self(path:) }
    fn info(msg) { () }
    fn now() { 0 }
  }
}

fn log() -> () uses { Logger } {
  l <- Logger
  l.info("a")
}

fn audit() -> () uses { Audit } {
  l <- Audit
  l.info("a")
}

fn now() -> Int uses { Clock } {
  clock <- Clock
  clock.now()
}
"#;

fn is_diagnostic(l: &str) -> bool {
    l.starts_with('`') || l.starts_with("resolve:")
}

fn diagnostics(src: &str) -> Vec<String> {
    render_effects(&format!("{DECLS}{src}"))
        .lines()
        .filter(|l| is_diagnostic(l))
        .map(str::to_owned)
        .collect()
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

/// `[type.rules]`: `X by S` takes only X from the R of the body, and adds what S requires: the uses
/// of a handler, the effect or the label S, or the capabilities of the type of a capability. The E
/// of the init of a handler is that of the with, and a capability has none.
#[test]
fn what_an_item_provides_and_requires() {
    insta::assert_snapshot!(render_handlers(&format!(
        "{DECLS}{}",
        r#"
fn by_handler() { with Logger by Quiet { log() } }

fn by_init(tag: String) { with Logger by Loud(tag:) { log() } }

fn by_label() { with Logger by Audit { log() } }

fn label_by_label() { with Audit by Trace { audit() } }

fn by_member(path: String) { with Logger by Files.Open(path:) { log() } }

fn by_member_of_a_capability(files: use Files) { with Audit by files.Open("a") { audit() } }

fn by_capability(l: use Logger) { with Logger by l { log() } }

fn label_by_capability(l: use Logger) { with Audit by l { audit() } }

fn by_field(p: Pair) {
  with Logger by p.log, Clock by p.both {
    log()
    now()
  }
}

fn not_the_other_label(l: use Logger) {
  with Audit by l {
    audit()
    log()
  }
}

fn only_one_of_two() {
  with Logger by Stamped {
    log()
    now()
  }
}

fn both_of_a_capability(b: use Logger + Clock) {
  with Logger by b, Clock by b {
    log()
    now()
  }
}

handler Wrapped(inner: use Logger): Logger {
  init(inner: use Logger) { Self(inner:) }
  fn info(msg) {
    with Audit by self.inner { audit() }
  }
}

effect Twice {
  fn twice() -> ()
  fn once() -> ()
}

fn once() -> () uses { Twice } {
  t <- Twice
  t.once()
}

handler Doubled: Twice {
  fn twice() {
    with Twice by self { once() }
  }
  fn once() { () }
}
"#
    )));
}

/// `[effect.with]`, `[dyn.with]`: the other items of the same with meet what S requires, whatever
/// their order, but for X itself, which the outer side provides. An item without a name that
/// provides X after `X by S` overrides it, and `X by S` overrides one before it: the init, the
/// requirements and the arguments of an overridden item are not those of the with. Items that
/// require each other are E4101.
#[test]
fn precedence_and_requirements() {
    insta::assert_snapshot!(render_handlers(&format!(
        "{DECLS}{}",
        r##"
fn tag() -> String uses { Clock } { "#{now()}" }

fn met_after() { with Logger by Stamped, Fixed { log() } }

fn met_before() { with Fixed, Logger by Stamped { log() } }

fn label_met() { with Audit by Logger, Quiet { audit() } }

fn cycle() { with Audit by Logger, Logger by Audit { audit() } }

fn overridden() { with Logger by Loud(tag: tag()), Quiet { log() } }

fn overriding() { with Loud(tag: tag()), Logger by Quiet { log() } }

fn capability_overridden(l: use Logger) { with Logger by l, Quiet { log() } }

fn capability_overriding(l: use Logger) { with Loud(tag: tag()), Logger by l { log() } }

fn one_effect_overridden(l: use Logger) {
  with Stamped, Logger by l {
    log()
    now()
  }
}

fn bound_does_not_meet() { with clock = Fixed, Logger by Stamped { log() } }
"##
    )));
}

/// E4203: S does not serve X (`[effect.label]`): a source of another effect, with other type
/// arguments, a value that is not a capability, and X itself.
#[test]
fn sources_that_do_not_serve() {
    insta::assert_snapshot!(render_effects(&format!(
        "{DECLS}{}",
        r#"
fn f(n: Int, clock: use Clock, p: Pair, s: use State[String]) {
  with Logger by Fixed { log() }
  with Audit by Fixed { audit() }
  with Logger by Clock { log() }
  with Logger by clock { log() }
  with Audit by clock { audit() }
  with Logger by n { log() }
  with Audit by p.n { audit() }
  with Logger by Logger { log() }
  with Audit by Audit { audit() }
  with State[Int] by s { () }
  with State[Int] by State[String] { () }
  with Hits by s { () }
  with Hits by State("a") { () }
}

fn g[S](s: use State[S]) {
  with State[Int] by s { () }
}
"#
    )));
}

/// `[task.group]`: the sets of a group that serves `Tasks[E, R]` or `Spawn[E, R]` include E and R.
#[test]
fn sources_of_groups() {
    for ok in [
        "fn f(t: use Tasks[Failed, { Logger }]) { with Tasks[{}, {}] by t { group() } }",
        "fn f(t: use Tasks[{}, {}]) { with Tasks[{}, {}] by t { group() } }",
        "fn f() { with t = Tasks() { with Tasks[{}, {}] by t { group() } } }",
        "fn f() { with Tasks[{}, {}] by Tasks() { group() } }",
        "fn f[E, R](t: use Tasks[E | Failed, { R, Logger }]) { with Tasks[{}, {}] by t { group() } }",
        "fn f(s: use Spawn[Failed, {}]) { with Spawn[{}, {}] by s { spawn() } }",
    ] {
        reports(&format!("{GROUPS}{ok}\n"), &[]);
    }
    for (wrong, provided) in [
        (
            "fn f(t: use Tasks[{}, {}]) { with Tasks[Failed, {}] by t { failing() } }",
            "Tasks[{}, {}]",
        ),
        (
            "fn f(t: use Tasks[Failed, {}]) { with Tasks[Failed, { Logger }] by t { () } }",
            "Tasks[Failed, {}]",
        ),
        (
            "fn f[E](t: use Tasks[E, {}]) { with Tasks[Failed, {}] by t { failing() } }",
            "Tasks[E, {}]",
        ),
        (
            "fn f(s: use Spawn[{}, {}]) { with Spawn[Failed, {}] by s { () } }",
            "Spawn[{}, {}]",
        ),
    ] {
        reports(
            &format!("{GROUPS}{wrong}\n"),
            &[&format!("Provides(\"{provided}\")")],
        );
    }
}

const GROUPS: &str = "
fn group() -> () uses { Tasks[{}, {}] } {
  tasks <- Tasks[{}, {}]
  tasks.start(|| ()).join()
}

fn failing() -> () uses { Tasks[Failed, {}] } {
  tasks <- Tasks[Failed, {}]
  _ = tasks.start(|| fail Failed)
}

fn spawn() -> () uses { Spawn[{}, {}] } {
  spawn <- Spawn[{}, {}]
  spawn.start(|| ())
}

";

/// E4008 (`[effect.label]`): the type arguments of an effect with type parameters are written, as X
/// and as S. E3101 for the wrong number. E4204 for X written twice with `by`, which differs by its
/// type arguments.
#[test]
fn forms_of_x() {
    reports(
        "fn f(s: use State[Int]) { with State by s { () } }\n",
        &["MissingEffectTypeArgs"],
    );
    reports(
        "fn f() { with Hits by State { () } }\n",
        &["MissingEffectTypeArgs"],
    );
    reports(
        "fn f(l: use Logger) { with Audit[Int] by l { audit() } }\n",
        &["WrongTypeArgCount"],
    );
    reports(
        "fn f(l: use Logger) { with Logger by l, Logger by Quiet { log() } }\n",
        &["ProvidedTwice { effect: \"Logger\", is_label: false }"],
    );
    reports(
        "fn f(l: use Logger) { with Audit by l, Audit by Logger { audit() } }\n",
        &["ProvidedTwice { effect: \"Audit\", is_label: true }"],
    );
    reports(
        "fn get[S]() -> S uses { State[S] } {\n  s <- State[S]\n  s.get()\n}\n\nfn f(a: use State[Int], b: use State[String]) {\n  with State[Int] by a, State[String] by b {\n    n: Int = get()\n    s: String = get()\n    (n, s)\n  }\n}\n",
        &[],
    );
    reports(
        "fn f(l: use Logger) { with Logger by l, Audit by l, Trace by Quiet { log() } }\n",
        &[
            "UnusedProvider { effect: \"Audit\", is_label: true }",
            "UnusedProvider { effect: \"Trace\", is_label: true }",
        ],
    );
}

/// `[effect.escape]`: the capability of X is that of the with even when S is a capability that
/// lives longer. E4405 in the value of the with, in a closure, in a task of an outer group, and in
/// the value that an init makes. The source itself is not the capability of the with, and neither is
/// a handler that an init opens through it.
#[test]
fn the_capability_of_x_ends_with_the_with() {
    for body in [
        "with Logger by c, x = Logger { x }",
        "with Logger by c, x = Logger { || x.info(\"late\") }",
        "with Audit by c, x = Audit { [x] }",
        "with t = Tasks() { with Logger by c, x = Logger { t.start(|| x.info(\"a\")) }.join() }",
        "with fs = Disk { with Files by fs, f = Files.Open(\"a\") { f } }",
    ] {
        reports(
            &format!("fn f(c: use Logger) {{\n  {body}\n}}\n"),
            &["CapabilityLeak"],
        );
    }
    reports(
        "handler Kept(log: use Logger): Clock {\n  init(c: use Logger) {\n    with Logger by c, x = Logger { Self(log: x) }\n  }\n  fn now() { 0 }\n}\n",
        &["CapabilityLeak"],
    );
    for body in [
        "with Logger by c {\n    log()\n    c\n  }",
        "with Logger by c {\n    log()\n    || c.info(\"late\")\n  }",
        "with t = Tasks() { with Logger by c {\n    log()\n    t.start(|| c.info(\"a\"))\n  }.join() }",
    ] {
        reports(&format!("fn f(c: use Logger) {{\n  {body}\n}}\n"), &[]);
    }
    // The item opens no handler and makes no identity, and nothing is released at the end of its
    // with (`[effect.label]`). What the init opens through it lives as long as the handler of the
    // init (`[effect.handler]`), as what `files.Open("a")` opens does.
    reports(
        "handler Kept(log: use Logger): Clock {\n  init(files: use Files) {\n    with Files by files { Self(log: Files.Open(\"a\")) }\n  }\n  fn now() { 0 }\n}\n",
        &[],
    );
}

/// An S that is wrong is reported once: the body is checked as if X were provided.
#[test]
fn a_wrong_source_is_reported_once() {
    for item in ["Logger by Fixed", "Logger by nothing", "Logger by n"] {
        let found = diagnostics(&format!("fn f(n: Int) {{\n  with {item} {{ log() }}\n}}\n"));
        assert_eq!(found.len(), 1, "{item}\n{found:#?}");
    }
}
