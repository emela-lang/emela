//! Diagnostics of dynamic handlers (`[effect.dyn-handler]`) and of the deprecated forms of a handler
//! (`[effect.handler]`): the code, the place and the message of each, as `[diag.list]` gives them.

use emela_driver::{Typecheck, render};

use super::check_every;

/// What the programs below use.
const DECLARATIONS: &str = r#"import Std.Clock.{Clock}
error Boom derive Show
effect Logger { fn info(msg: String) -> () }
effect Reader { fn read() -> Int }
effect Files {
  handler Fixed: Reader
  dyn handler Open(path: String) -> Reader fails Boom
}
effect Plain { handler Old(n: Int): Reader }
effect Opens { dyn handler Open() -> Reader }
handler Console: Logger { fn info(_) { () } }
fn audit() -> () uses { Logger } {
  l <- Logger
  l.info("a")
}
"#;

/// The diagnostics of `src` after `declarations`, without the lines of the source: the first line
/// of each with its place in `src`, then its helps.
pub(super) fn diagnostics(manifest: &str, declarations: &str, src: &str) -> Vec<String> {
    let mut frontend = Typecheck::default();
    let whole = format!("{declarations}{src}");
    let analysis = check_every(
        &[("app/Pome.toml", manifest), ("app/src/main.emel", &whole)],
        "app",
        &mut frontend,
    );
    let before = declarations.lines().count();
    let mut out: Vec<String> = Vec::new();
    for line in render(&analysis.diagnostics, &analysis.sources, false).lines() {
        if line.starts_with("error") || line.starts_with("warning") {
            out.push(line.to_owned());
        } else if let Some((_, place)) = line.split_once("─[ ") {
            let mut parts = place.trim_end_matches(" ]").rsplit(':');
            let column = parts.next().unwrap_or_default();
            let line: usize = parts
                .next()
                .and_then(|l| l.parse().ok())
                .unwrap_or_default();
            let last = out.last_mut().expect("a diagnostic before its place");
            *last = format!("{}:{column} {last}", line.saturating_sub(before));
        } else if line.starts_with("   = help: ") {
            out.push(line.trim().to_owned());
        }
    }
    out
}

/// `src` has the diagnostics `expected`, one per line, besides W4004 and W4005
/// (`deprecated_declarations`, `deprecated_opening_in_an_init`).
#[track_caller]
fn check(src: &str, expected: &str) {
    let mut found = diagnostics("", DECLARATIONS, src);
    let mut deprecated = false;
    found.retain(|line| {
        if !line.starts_with("= help: ") {
            deprecated = line.contains("[W4004]") || line.contains("[W4005]");
        }
        !deprecated
    });
    let expected: Vec<&str> = expected
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(found, expected, "\n{}", found.join("\n"));
}

/// E4018: `provide` outside the body of a `dyn handler` and outside its provide positions.
#[test]
fn misplaced_provide() {
    check(
        r#"fn f() -> Int { provide { fn read() { 1 } } }
handler HHx: Reader {
  fn read() { provide { fn read() { 1 } } }
}
dyn handler HAx() -> Reader {
  x = provide { fn read() { 1 } }
  g = || provide { fn read() { 1 } }
  fn h() { provide { fn read() { 1 } } }
  provide { fn read() { 1 } } escape { _ -> panic("") }
}
dyn handler HBx() -> Reader {
  provide {
    fn read() { provide { fn read() { 1 } } }
    release { provide { fn read() { 1 } } }
  }
}
"#,
        r#"
1:17 error[E4018]: `provide` cannot be written here: it must be in a provide position of a `dyn handler`
3:15 error[E4018]: `provide` cannot be written here: it must be in a provide position of a `dyn handler`
6:7 error[E4018]: `provide` cannot be written here: it must be in a provide position of a `dyn handler`
7:10 error[E4018]: `provide` cannot be written here: it must be in a provide position of a `dyn handler`
8:12 error[E4018]: `provide` cannot be written here: it must be in a provide position of a `dyn handler`
9:3 error[E4018]: `provide` cannot be written here: it must be in a provide position of a `dyn handler`
13:17 error[E4018]: `provide` cannot be written here: it must be in a provide position of a `dyn handler`
14:15 error[E4018]: `provide` cannot be written here: it must be in a provide position of a `dyn handler`
9:40 warning[W3201]: no error is raised here
"#,
    );
}

/// E4019: a provide position that is neither `provide` nor of type Never.
#[test]
fn missing_provide() {
    check(
        r#"dyn handler HAx(n: Int) -> Reader {
  if n > 0 { provide { fn read() { 1 } } }
}
dyn handler HBx(n: Int) -> Reader {
  if n > 0 { provide { fn read() { 1 } } } else { 1 }
}
dyn handler HCx(n: Int) -> Reader {
  n match {
    0 -> provide { fn read() { 1 } }
    1 -> panic("one")
    2 -> fail Boom
    _ -> ()
  }
}
dyn handler HDx() -> Reader {
  loop go(i: 0) { if i > 3 { i } else { go(i + 1) } }
}
dyn handler HEx() -> Reader {
  x = 1
}
dyn handler HFx() -> Reader {}
dyn handler HGx() -> Reader {
  with Console { () }
}
"#,
        r#"
2:3 error[E4019]: this path of `dyn handler` ends without `provide`
5:51 error[E4019]: this path of `dyn handler` ends without `provide`
12:10 error[E4019]: this path of `dyn handler` ends without `provide`
16:3 error[E4019]: this path of `dyn handler` ends without `provide`
= help: bind the value of the loop, and write `provide` after it
18:29 error[E4019]: this path of `dyn handler` ends without `provide`
21:29 error[E4019]: this path of `dyn handler` ends without `provide`
23:18 error[E4019]: this path of `dyn handler` ends without `provide`
"#,
    );
}

/// E4001, E4002, E2102, E4020 and E4007 in `provide`, and the type of an operation.
#[test]
fn provide_items() {
    check(
        r#"dyn handler HAx() -> Reader + Logger {
  provide {
    fn read() { 1 }
    fn nope() { 1 }
    release { () }
    release { () }
  }
}
dyn handler HBx() -> Reader {
  provide {
    fn read() { 1 }
    fn read() { 2 }
  }
}
dyn handler HCx() -> Reader {
  provide {
    fn read() { "s" }
    release { fail Boom }
  }
}
"#,
        r#"
4:8 error[E2102]: effect `Reader + Logger` has no `nope`
6:5 error[E4020]: `release` is written more than once in `provide`
2:3 error[E4001]: handler `HAx` does not implement operation `info`
12:8 error[E4002]: operation `read` is implemented more than once
17:17 error[E3001]: type mismatch: expected `Int`, found `String`
18:15 error[E4007]: `release` of handler `HCx` cannot fail, but this may fail with error `Boom`
= help: handle it with `escape`, or turn it into a defect with `panic`
"#,
    );
}

/// E4011, E3101, E3001, E4017 and E1213 at the implementation of a member.
#[test]
fn member_implementations() {
    check(
        r#"handler HAx: Files {
  dyn handler Fixed() { provide { fn read() { 1 } } }
  handler Open { fn read() { 1 } }
}
handler HBx: Files {
  handler Fixed { fn read() { 1 } }
  dyn handler Open(a, b) { provide { fn read() { 1 } } }
}
handler HCx: Files {
  handler Fixed { fn read() { 1 } }
  dyn handler Open(a: Int) { provide { fn read() { 1 } } }
}
handler HDx: Files {
  handler Fixed { fn read() { 1 } }
  suspend dyn handler Open(a) { provide { fn read() { 1 } } }
}
handler HEx: Files {
  handler Fixed { fn read() { 1 } }
}
handler HFx: Plain {
  dyn handler Old(n) { provide { fn read() { n } } }
}
suspend dyn handler Slow() -> Reader { provide { fn read() { 1 } } }
handler HGx: Files {
  handler Fixed { fn read() { 1 } }
  dyn handler Open[T](a) { provide { fn read() { 1 } } }
}
"#,
        r#"
2:15 error[E4011]: handler member `Fixed` of `Files` is a static `handler`
= help: write `handler Fixed { ... }`
3:11 error[E4011]: handler member `Open` of `Files` is a `dyn handler`
= help: write `dyn handler Open(...) { ... }`
7:15 error[E3101]: wrong number of parameters: handler member `Open` takes 1, found 2
11:23 error[E3001]: type mismatch: expected `String`, found `Int`
15:23 error[E4017]: the implementation of `Open` cannot be written `suspend dyn handler`
= help: remove `suspend`
17:9 error[E4001]: handler `HEx` does not implement handler member `Open`
21:15 error[E4011]: handler member `Old` of `Plain` is declared with `handler` and parameters
= help: write `handler Old: ...` with an `init`
23:21 error[E4017]: `dyn handler` `Slow` cannot be written `suspend`
= help: remove `suspend`
26:20 error[E1213]: inner handler `Open` cannot have type parameters
= help: an inner handler implements a handler member declared by the effect; use the type parameters of the outer handler
"#,
    );
}

/// The help of E4106 keeps the capability that the member is opened through. An item of `with`
/// takes a variable only, so another expression is bound first.
#[test]
fn opening_through_a_capability() {
    check(
        r#"type Box(files: use Files)
fn same(files: use Files) -> use Files { files }
dyn handler Reading(fs: use Files, held: Box) -> Reader {
  a = fs.Open("a")
  b = fs.Fixed
  other = fs
  c = other.Open("c")
  d = held.files.Open("d")
  e = held.files.Fixed
  f = same(fs).Open("f")
  provide { fn read() { 1 } }
}
handler Holding(files: use Files): Reader {
  init(files: use Files) { Self(files:) }
  fn read() {
    a = self.files.Fixed
    1
  }
}
"#,
        r#"
4:10 error[E4106]: handler member `Open` can only be opened in `with`
= help: open it as an item of `with`: `with x = fs.Open(...) { ... }`
5:10 error[E4106]: handler member `Fixed` can only be opened in `with`
= help: open it as an item of `with`: `with x = fs.Fixed { ... }`
7:13 error[E4106]: handler member `Open` can only be opened in `with`
= help: open it as an item of `with`: `with x = other.Open(...) { ... }`
8:18 error[E4106]: handler member `Open` can only be opened in `with`
= help: bind the capability to a variable, and open it as an item of `with`: `with x = files.Open(...) { ... }`
9:18 error[E4106]: handler member `Fixed` can only be opened in `with`
= help: bind the capability to a variable, and open it as an item of `with`: `with x = files.Fixed { ... }`
10:16 error[E4106]: handler member `Open` can only be opened in `with`
= help: bind the capability to a variable, and open it as an item of `with`: `with x = files.Open(...) { ... }`
16:20 error[E4106]: handler member `Fixed` can only be opened in `with`
= help: bind the capability to a variable, and open it as an item of `with`: `with x = files.Fixed { ... }`
"#,
    );
}

/// E4106, E4104, E4108 and E3110: a `dyn handler` and the members are opened only as an item, with
/// the parentheses that the declaration has.
#[test]
fn opening() {
    check(
        r#"dyn handler HAx(n: Int) -> Reader { provide { fn read() { n } } }
dyn handler Zero() -> Reader { provide { fn read() { 1 } } }
fn f() {
  a = HAx(1)
  b = Files.Open("a")
  c = Files.Fixed
  ()
}
fn g() uses { Files } {
  with HAx { () }
  with HAx() { () }
  with Zero { () }
  with x = Files.Fixed() { () }
  with x = Files.Open { () } escape { _ -> () }
  with x = Files.Open(paths: "a") { () } escape { _ -> () }
}
"#,
        r#"
4:7 error[E4106]: `dyn handler` `HAx` can only be opened in `with`
= help: open it as an item of `with`: `with HAx(...) { ... }`
5:7 error[E4106]: handler member `Open` can only be opened in `with`
= help: open it as an item of `with`: `with x = Files.Open(...) { ... }`
6:7 error[E4106]: handler member `Fixed` can only be opened in `with`
= help: open it as an item of `with`: `with x = Files.Fixed { ... }`
10:8 error[E4104]: handler `HAx` needs arguments for its `init`
= help: write `HAx(n: ...)`
11:11 error[E3101]: wrong number of arguments: `HAx` takes 1, found 0
12:8 error[E4108]: handler `Zero` is opened without parentheses
= help: write `Zero()`
13:23 error[E4104]: handler member `Fixed` takes no arguments
= help: write `Fixed` without parentheses
14:12 error[E4104]: handler member `Open` needs arguments
= help: write `Files.Open(path: ...)`
15:23 error[E3103]: no parameter named `paths` in `Open`
"#,
    );
}

/// E3201 and W3003: the E of the setup against `fails`, of the handler and of the member.
#[test]
fn setup_errors() {
    check(
        r#"pub dyn handler HAx(n: Int) -> Reader {
  _ = if n > 0 { fail Boom } else { () }
  provide { fn read() { 1 } }
}
dyn handler HBx(n: Int) -> Reader fails {} {
  _ = if n > 0 { fail Boom } else { () }
  provide { fn read() { 1 } }
}
handler HCx: Opens {
  dyn handler Open() {
    _ = if 1 > 0 { fail Boom } else { () }
    provide { fn read() { 1 } }
  }
}
fn f() -> Int { with HAx(1) { 1 } }
dyn handler Declared() -> Reader fails Boom { provide { fn read() { 1 } } }
fn g() -> Int { with Declared() { 1 } }
"#,
        r#"
6:18 error[E3201]: error `Boom` is not declared in `fails`
= help: add it to `fails` or handle it with `escape`
11:20 error[E3201]: unhandled error `Boom`
= help: handle it with `escape`, or declare it with `fails`
15:17 error[E3201]: unhandled error `Boom`
= help: handle it with `escape`, or declare it with `fails`
17:17 error[E3201]: unhandled error `Boom`
= help: handle it with `escape`, or declare it with `fails`
"#,
    );
}

/// E2108: `self` in a setup.
#[test]
fn self_in_setup() {
    check(
        r#"dyn handler HAx() -> Reader + Files {
  s = self
  provide {
    fn read() { 1 }
    handler Fixed { fn read() { 1 } }
    dyn handler Open(p) {
      t = self
      provide { fn read() { 1 } }
    }
  }
}
"#,
        r#"
2:7 error[E2108]: `self` can only be used in handlers, impls, and traits
7:11 error[E2108]: `self` can only be used in handlers, impls, and traits
"#,
    );
}

/// E4005: `Self` as an expression in a `dyn handler`, which has no constructor, and in a `handler`
/// without an init.
#[test]
fn self_type_as_value() {
    check(
        r#"dyn handler One() -> Reader {
  a = Self
  provide {
    release { _ = Self }
    fn read() {
      _ = Self()
      1
    }
  }
}

handler Two: Reader {
  fn read() {
    _ = Self
    1
  }
}
"#,
        r#"
2:7 error[E4005]: handler `One` can only be constructed in its own `init`
= help: a `dyn handler` makes its value with `provide { ... }`, not with `Self`
4:19 error[E4005]: handler `One` can only be constructed in its own `init`
= help: use `with One(...) { ... }`; `init` and `release` run there
6:11 error[E4005]: handler `One` can only be constructed in its own `init`
= help: use `with One(...) { ... }`; `init` and `release` run there
14:9 error[E4005]: handler `Two` can only be constructed in its own `init`
= help: use `with Two { ... }`; `init` and `release` run there
"#,
    );
}

/// The help of E4005 opens a member through its effect: its name alone is not in scope.
#[test]
fn self_type_as_value_in_a_member() {
    check(
        r#"dyn handler Disk() -> Reader + Files {
  provide {
    fn read() { 1 }
    handler Fixed {
      fn read() {
        _ = Self
        1
      }
    }
    dyn handler Open(p) {
      _ = Self
      provide {
        fn read() {
          _ = Self
          1
        }
      }
    }
    release { _ = Self }
  }
}
"#,
        r#"
6:13 error[E4005]: handler `Fixed` can only be constructed in its own `init`
= help: use `with Files.Fixed { ... }`; `init` and `release` run there
11:11 error[E4005]: handler `Open` can only be constructed in its own `init`
= help: a `dyn handler` makes its value with `provide { ... }`, not with `Self`
14:15 error[E4005]: handler `Open` can only be constructed in its own `init`
= help: use `with Files.Open(...) { ... }`; `init` and `release` run there
19:19 error[E4005]: handler `Disk` can only be constructed in its own `init`
= help: use `with Disk(...) { ... }`; `init` and `release` run there
"#,
    );
}

/// E4301: what a `provide` implements, and a `dyn handler` member of a `handler`, use an effect by
/// name. The setup and the `release` of a top-level `dyn handler` may.
#[test]
fn effects_by_name() {
    check(
        r#"dyn handler Repo() -> Reader + Files {
  audit()
  with Console {
    provide {
      fn read() {
        l <- Logger
        l.info("x")
        audit()
        with Console { audit() }
        1
      }
      handler Fixed {
        fn read() {
          audit()
          1
        }
      }
      dyn handler Open(p) {
        with log = Logger {
          audit()
          provide {
            fn read() { 1 }
            release { audit() }
          }
        }
      }
      release { audit() }
    }
  }
}
"#,
        r#"
7:9 error[E4301]: operation `read` uses `Logger` by name
= help: bind it in `Repo` before its `provide`: `with x = Logger { provide { ... } }`
8:9 error[E4301]: operation `read` uses `Logger` by name
= help: bind it in `Repo` before its `provide`: `with x = Logger { provide { ... } }`
= help: then provide it by name where it is needed: `with Logger by x { ... }`
14:11 error[E4301]: operation `read` uses `Logger` by name
= help: bind it in `Repo` before its `provide`: `with x = Logger { provide { ... } }`
= help: then provide it by name where it is needed: `with Logger by x { ... }`
19:9 error[E4301]: the setup of `Open` uses `Logger` by name
= help: bind it in `Repo` before its `provide`: `with x = Logger { provide { ... } }`
20:11 error[E4301]: the setup of `Open` uses `Logger` by name
= help: bind it in `Repo` before its `provide`: `with x = Logger { provide { ... } }`
= help: then provide it by name where it is needed: `with Logger by x { ... }`
23:23 error[E4301]: the `release` of `Open` uses `Logger` by name
= help: bind it in `Repo` before its `provide`: `with x = Logger { provide { ... } }`
= help: then provide it by name where it is needed: `with Logger by x { ... }`
"#,
    );
    check(
        r#"handler Old: Files {
  handler Fixed {
    fn read() {
      audit()
      1
    }
  }
  dyn handler Open(p) {
    audit()
    provide { fn read() { 1 } }
  }
}
handler Old2: Reader {
  fn read() {
    audit()
    1
  }
}
"#,
        r#"
4:7 warning[W4003]: operation `read` uses `Logger` by name
= help: make `Old` a `dyn handler` and bind it before its `provide`: `with x = Logger { provide { ... } }`
= help: then provide it by name where it is needed: `with Logger by x { ... }`
9:5 error[E4301]: the setup of `Open` uses `Logger` by name
= help: make `Old` a `dyn handler` and bind it before its `provide`: `with x = Logger { provide { ... } }`
= help: then provide it by name where it is needed: `with Logger by x { ... }`
15:5 warning[W4003]: operation `read` uses `Logger` by name
= help: make `Old2` a `dyn handler` and bind it before its `provide`: `with x = Logger { provide { ... } }`
= help: then provide it by name where it is needed: `with Logger by x { ... }`
"#,
    );
}

/// A handler member opened by an expression names its effect, as an item of a with does, so the
/// help does not say to provide the effect by name. The arguments are looked at apart.
#[test]
fn member_expressions_by_name() {
    check(
        r#"fn path() -> Int uses { Logger } {
  audit()
  1
}
handler Outer: Plain {
  handler Old(r: use Reader): Reader {
    init(n: Int) {
      _ = n
      Self(r: Plain.Old(path()))
    }
    fn read by self.r.read
  }
}
handler Item: Reader {
  fn read() {
    with r = Plain.Old(1) { r.read() }
  }
}
"#,
        r#"
9:15 warning[W4003]: the `init` of `Old` uses `Plain` by name
= help: make `Outer` a `dyn handler` and bind it before its `provide`: `with x = Plain { provide { ... } }`
9:25 warning[W4003]: the `init` of `Old` uses `Logger` by name
= help: make `Outer` a `dyn handler` and bind it before its `provide`: `with x = Logger { provide { ... } }`
= help: then provide it by name where it is needed: `with Logger by x { ... }`
16:5 warning[W4003]: operation `read` uses `Plain` by name
= help: make `Item` a `dyn handler` and bind it before its `provide`: `with x = Plain { provide { ... } }`
"#,
    );
}

/// `join` requires the name `Tasks` without its type arguments, which a value of type Task does
/// not have, and `with Tasks by x` is E4008. The help writes those of the other use in the body,
/// or `...` when the body has more than one.
#[test]
fn type_arguments_in_the_help() {
    let declarations = r#"import Std.Task.{Task, Tasks}
error Boom derive Show
effect Slow { suspend fn run() -> Int }
fn spawn() -> Task[Int] uses { Tasks[{}, {}] } {
  ts <- Tasks[{}, {}]
  ts.start(|| 3)
}
fn risky() -> Task[Int] uses { Tasks[Boom, {}] } {
  ts <- Tasks[Boom, {}]
  ts.start(|| fail Boom)
}
"#;
    let src = r#"handler Old: Slow {
  fn run() {
    t = spawn()
    t.join()
  }
}
dyn handler Job() -> Slow {
  provide {
    fn run() {
      t = spawn()
      t.join()
    }
  }
}
handler Two: Slow {
  fn run() {
    t = spawn()
    u = risky()
    t.join() + u.join()
  }
}
dyn handler Fixed() -> Slow {
  with x = Tasks[{}, {}] {
    provide {
      fn run() {
        with Tasks[{}, {}] by x {
          t = spawn()
          t.join()
        }
      }
    }
  }
}
"#;
    let found = diagnostics("", declarations, src);
    let expected = r#"3:9 warning[W4003]: operation `run` uses `Tasks[{}, {}]` by name
= help: make `Old` a `dyn handler` and bind it before its `provide`: `with x = Tasks[{}, {}] { provide { ... } }`
= help: then provide it by name where it is needed: `with Tasks[{}, {}] by x { ... }`
4:5 warning[W4003]: operation `run` uses `Tasks` by name
= help: make `Old` a `dyn handler` and bind it before its `provide`: `with x = Tasks[{}, {}] { provide { ... } }`
= help: then provide it by name where it is needed: `with Tasks[{}, {}] by x { ... }`
10:11 error[E4301]: operation `run` uses `Tasks[{}, {}]` by name
= help: bind it in `Job` before its `provide`: `with x = Tasks[{}, {}] { provide { ... } }`
= help: then provide it by name where it is needed: `with Tasks[{}, {}] by x { ... }`
11:7 error[E4301]: operation `run` uses `Tasks` by name
= help: bind it in `Job` before its `provide`: `with x = Tasks[{}, {}] { provide { ... } }`
= help: then provide it by name where it is needed: `with Tasks[{}, {}] by x { ... }`
17:9 warning[W4003]: operation `run` uses `Tasks[{}, {}]` by name
= help: make `Two` a `dyn handler` and bind it before its `provide`: `with x = Tasks[{}, {}] { provide { ... } }`
= help: then provide it by name where it is needed: `with Tasks[{}, {}] by x { ... }`
18:9 warning[W4003]: operation `run` uses `Tasks[Boom, {}]` by name
= help: make `Two` a `dyn handler` and bind it before its `provide`: `with x = Tasks[Boom, {}] { provide { ... } }`
= help: then provide it by name where it is needed: `with Tasks[Boom, {}] by x { ... }`
19:5 warning[W4003]: operation `run` uses `Tasks` by name
= help: make `Two` a `dyn handler` and bind it before its `provide`: `with x = Tasks[..., ...] { provide { ... } }`
= help: then provide it by name where it is needed: `with Tasks[..., ...] by x { ... }`
19:16 warning[W4003]: operation `run` uses `Tasks` by name
= help: make `Two` a `dyn handler` and bind it before its `provide`: `with x = Tasks[..., ...] { provide { ... } }`
= help: then provide it by name where it is needed: `with Tasks[..., ...] by x { ... }`"#;
    assert_eq!(found.join("\n"), expected);
}

/// A type parameter of the handler in an effect used by name has its name, also in an inner
/// handler and in the type arguments found for `join`.
#[test]
fn type_parameters_in_effects_by_name() {
    let declarations = r#"import Std.State.{State}
import Std.Task.{Task, Tasks}
effect Cell[S] { suspend fn run(value: S) -> Int }
effect Cells[S] { suspend dyn handler Open(value: S) -> Cell[S] }
fn keep[A](value: A) -> () uses { State[A] } {
  s <- State[A]
  s.set(value)
}
fn spawn[A](value: A) -> Task[Int] uses { Tasks[{}, { State[A] }] } {
  ts <- Tasks[{}, { State[A] }]
  ts.start(|| {
    keep(value)
    3
  })
}
"#;
    let src = r#"handler Old[B]: Cell[B] {
  fn run(value) {
    keep(value)
    t = spawn(value)
    t.join()
  }
}
dyn handler Outer[C]() -> Cells[C] {
  provide {
    dyn handler Open(value) {
      keep(value)
      provide {
        fn run(value) {
          keep(value)
          1
        }
      }
    }
  }
}
dyn handler Fixed[B]() -> Cell[B] {
  with x = State[B], y = Tasks[{}, { State[B] }] {
    provide {
      fn run(value) {
        with State[B] by x { keep(value) }
        with Tasks[{}, { State[B] }] by y {
          t = spawn(value)
          t.join()
        }
      }
    }
  }
}
"#;
    let found = diagnostics("", declarations, src);
    let expected = r#"3:5 warning[W4003]: operation `run` uses `State[B]` by name
= help: make `Old` a `dyn handler` and bind it before its `provide`: `with x = State[B] { provide { ... } }`
= help: then provide it by name where it is needed: `with State[B] by x { ... }`
4:9 warning[W4003]: operation `run` uses `Tasks[{}, State[B]]` by name
= help: make `Old` a `dyn handler` and bind it before its `provide`: `with x = Tasks[{}, State[B]] { provide { ... } }`
= help: then provide it by name where it is needed: `with Tasks[{}, State[B]] by x { ... }`
5:5 warning[W4003]: operation `run` uses `Tasks` by name
= help: make `Old` a `dyn handler` and bind it before its `provide`: `with x = Tasks[{}, State[B]] { provide { ... } }`
= help: then provide it by name where it is needed: `with Tasks[{}, State[B]] by x { ... }`
11:7 error[E4301]: the setup of `Open` uses `State[C]` by name
= help: bind it in `Outer` before its `provide`: `with x = State[C] { provide { ... } }`
= help: then provide it by name where it is needed: `with State[C] by x { ... }`
14:11 error[E4301]: operation `run` uses `State[C]` by name
= help: bind it in `Outer` before its `provide`: `with x = State[C] { provide { ... } }`
= help: then provide it by name where it is needed: `with State[C] by x { ... }`"#;
    assert_eq!(found.join("\n"), expected);
}

/// An effect alias written as an argument of a call uses its effect by name, at the call
/// (`[effect.use]`). A setup may do so.
#[test]
fn effect_aliases_as_arguments() {
    check(
        r#"fn send(l: use Logger) { l.info("a") }
dyn handler Repo() -> Reader {
  l <- Logger
  send(l)
  provide {
    fn read() {
      send(l)
      1
    }
  }
}
handler Old: Reader {
  fn read() {
    l <- Logger
    send(l)
    1
  }
}
"#,
        r#"
7:7 error[E4301]: operation `read` uses `Logger` by name
= help: bind it in `Repo` before its `provide`: `with x = Logger { provide { ... } }`
15:5 warning[W4003]: operation `read` uses `Logger` by name
= help: make `Old` a `dyn handler` and bind it before its `provide`: `with x = Logger { provide { ... } }`
"#,
    );
}

/// The head of a top-level `dyn handler`: E4013, E1101 and names.
#[test]
fn heads() {
    check(
        r#"dyn handler HAx[S]() -> Reader { provide { fn read() { 1 } } }
dyn handler HDx() -> Nope { provide { fn read() { 1 } } }
dyn handler HEx() -> Clock { provide { fn now() { 1 } } }
"#,
        r#"
2:22 error[E2101]: cannot find effect `Nope` in this scope
1:17 error[E4013]: type parameter `S` of handler `HAx` does not appear in its effects, fields or init parameters
3:30 error[E4001]: handler `HEx` does not implement operation `sleep`
3:51 error[E3001]: type mismatch: expected `Instant`, found `Int`
"#,
    );
    check(
        "dyn handler HBx() -> Reader\n",
        r#"
1:28 error[E1101]: expected `{`
"#,
    );
    check(
        "dyn handler HCx -> Reader { provide { fn read() { 1 } } }\n",
        r#"
1:17 error[E1101]: expected `(`
"#,
    );
}

/// `:`, which a `handler` has before its effects, in place of the `->` of a `dyn handler` is
/// one E1101 with a help. The rest of the declaration is still read, so neither its body nor the
/// opening of the handler has an error of its own.
#[test]
fn colon_before_the_effects() {
    check(
        r#"dyn handler HAx(): Reader { provide { fn read() { 1 } } }
dyn handler HBx(n: Int): Reader + Logger fails Boom {
  if n == 0 { fail Boom }
  provide {
    fn read() { n }
    fn info(_) { () }
  }
}
effect HCx {
  dyn handler Open(path: String): Reader
  suspend dyn handler Wait(): Reader fails Boom
  handler Same: Reader
}
fn f() -> Int { with r = HAx() { r.read() } }
fn g() -> Int fails Boom { with r = HBx(1) { r.read() } }
"#,
        r#"
1:18 error[E1101]: expected `->`
= help: write `->` instead of `:` in a `dyn handler`
2:24 error[E1101]: expected `->`
= help: write `->` instead of `:` in a `dyn handler`
10:33 error[E1101]: expected `->`
= help: write `->` instead of `:` in a `dyn handler`
11:29 error[E1101]: expected `->`
= help: write `->` instead of `:` in a `dyn handler`
"#,
    );
}

/// The reverse of [`colon_before_the_effects`]: `->` in place of the `:` of a `handler`.
#[test]
fn arrow_before_the_effects() {
    check(
        r#"handler HAx -> Reader { fn read() { 1 } }
handler HBx(n: Int) -> Reader + Logger {
  init(n: Int) { Self(n: n) }
  fn read() { self.n }
  fn info(_) { () }
}
effect HCx {
  handler Same -> Reader
  suspend handler Wait(path: String) -> Reader fails Boom
}
fn f() -> Int { with r = HAx { r.read() } }
fn g() -> Int { with r = HBx(1) { r.read() } }
"#,
        r#"
1:13 error[E1101]: expected `:`
= help: write `:` instead of `->`; only a `dyn handler` is written with `->`
2:21 error[E1101]: expected `:`
= help: write `:` instead of `->`; only a `dyn handler` is written with `->`
8:16 error[E1101]: expected `:`
= help: write `:` instead of `->`; only a `dyn handler` is written with `->`
9:38 error[E1101]: expected `:`
= help: write `:` instead of `->`; only a `dyn handler` is written with `->`
"#,
    );
}

/// A `handler` with `->` and a `provide` or `fails` lacks its `dyn`: one E1101, and it is read and
/// opened as a `dyn handler`. With neither, the `->` stands in place of `:`.
#[test]
fn handler_without_dyn() {
    check(
        r#"handler HAx() -> Reader { provide { fn read() { 1 } } }
pub handler HBx[A](value: A, f: fn(A) -> Int) -> Reader fails Boom {
  n = f(value)
  if n == 0 { fail Boom }
  with log = Logger { provide { fn read() { n } } }
}
handler HCx() -> Reader fails Boom { fail Boom }
handler HDx() -> Files {
  dyn handler Open(path) { provide { fn read() { 1 } } }
  handler Fixed { fn read() { 1 } }
}
fn f() -> Int { with r = HAx() { r.read() } }
fn g() -> Int fails Boom uses { Logger } { with r = HBx(1, |n| n) { r.read() } }
"#,
        r#"
1:1 error[E1101]: expected `dyn` before `handler`
= help: write `dyn handler`, which has `->` before its effects
2:5 error[E1101]: expected `dyn` before `handler`
= help: write `dyn handler`, which has `->` before its effects
7:1 error[E1101]: expected `dyn` before `handler`
= help: write `dyn handler`, which has `->` before its effects
8:15 error[E1101]: expected `:`
= help: write `:` instead of `->`; only a `dyn handler` is written with `->`
"#,
    );
}

/// The implementation of a handler member has no effects and no `fails` (`[effect.dyn-handler]`):
/// repeating those of the declaration is one E1101, and the implementation is still read.
#[test]
fn effects_of_a_member_implementation() {
    let body = "{ provide { fn read() { 1 } } }";
    for (written, column) in [
        ("-> Reader", 28),
        (": Reader", 27),
        ("-> Reader fails Boom", 28),
        ("fails Boom", 28),
    ] {
        let space = if written.starts_with(':') { "" } else { " " };
        check(
            &format!(
                "dyn handler HAx() -> Files {{\n  provide {{\n    handler Fixed {{ fn read() {{ 1 }} }}\n    dyn handler Open(path){space}{written} {body}\n  }}\n}}\n"
            ),
            &format!(
                "4:{column} error[E1101]: expected `{{`\n= help: leave out the effects and `fails` here; the declaration of the member has them"
            ),
        );
    }
    for written in [": Reader", " -> Reader", " fails Boom"] {
        check(
            &format!(
                "dyn handler HAx() -> Files {{\n  provide {{\n    dyn handler Open(path) {body}\n    handler Fixed{written} {{ fn read() {{ 1 }} }}\n  }}\n}}\n"
            ),
            "4:5 error[E1101]: write `handler M { ... }` or `dyn handler M(...) { ... }` here",
        );
    }
}

/// E4303: a member that is not `suspend` cannot wait in its setup or its `release`.
#[test]
fn waiting_members() {
    check(
        r#"dyn handler HAx(c: use Clock) -> Opens {
  provide {
    dyn handler Open() {
      c.sleep(1)
      provide {
        fn read() {
          c.sleep(1)
          1
        }
        release { c.sleep(1) }
      }
    }
  }
}
"#,
        r#"
4:7 error[E4303]: operation `sleep` of `Clock` is a `suspend fn` and may suspend, but handler member `Open` of `Opens` is not a `suspend dyn handler`
= help: declare `Open` as a `suspend dyn handler` in the effect
7:11 error[E4303]: operation `sleep` of `Clock` is a `suspend fn` and may suspend, but operation `read` is not a `suspend fn`
= help: declare `read` as a `suspend fn` in the effect
10:19 error[E4303]: operation `sleep` of `Clock` is a `suspend fn` and may suspend, but handler member `Open` of `Opens` is not a `suspend dyn handler`
= help: declare `Open` as a `suspend dyn handler` in the effect
"#,
    );
}

/// E4303: opening a `dyn handler` names its setup or its `release`, and opening a member the form
/// that declares it.
#[test]
fn opening_that_waits() {
    let declarations = "effect Clock { suspend fn sleep(n: Int) -> () }
effect Reader { fn read() -> Int }
effect Opens { suspend dyn handler Slow() -> Reader }
";
    let src = "dyn handler Waits(c: use Clock) -> Reader {
  c.sleep(1)
  provide { fn read() { 1 } }
}
dyn handler Ends(c: use Clock) -> Reader {
  provide {
    fn read() { 1 }
    release { c.sleep(1) }
  }
}
dyn handler Uses(c: use Clock, o: use Opens) -> Reader {
  provide {
    fn read() {
      with Waits(c) { () }
      with Ends(c) { () }
      with r = o.Slow() { r.read() }
    }
  }
}
";
    let found = diagnostics("", declarations, src);
    let help = "= help: declare `read` as a `suspend fn` in the effect";
    let expected = [
        "14:12 error[E4303]: the setup of handler `Waits` may suspend, but operation `read` is not a `suspend fn`",
        help,
        "15:12 error[E4303]: the release of handler `Ends` may suspend, but operation `read` is not a `suspend fn`",
        help,
        "16:16 error[E4303]: handler member `Slow` of `Opens` is a `suspend dyn handler` and may suspend, but operation `read` is not a `suspend fn`",
        help,
    ];
    assert_eq!(found, expected, "\n{}", found.join("\n"));
}

/// W4004 (`[effect.handler]`): the deprecated forms of a declaration, once for each. The inner
/// handler that implements a member declared with parentheses is not reported.
#[test]
fn deprecated_declarations() {
    let src = "effect Reader { fn read() -> Int }
error Gone
effect Files {
  suspend handler Open(path: String): Reader fails Gone
  handler Fixed: Reader
}
handler Conn[S](n: S): Reader {
  init(n: S) { Self(n:) }
  release { () }
  fn read() { 1 }
}
handler Made: Reader {
  init { Self }
  fn read() { 1 }
}
handler Ends: Reader {
  release { () }
  fn read() { 1 }
}
handler Empty(): Reader { fn read() { 1 } }
handler Static: Reader { fn read() { 1 } }
handler Disk: Files {
  handler Open(path: String): Reader {
    init(path: String) { Self(path:) }
    fn read() { 1 }
  }
  handler Fixed { fn read() { 1 } }
}
";
    let found = diagnostics("", "", src);
    let expected = [
        "4:19 warning[W4004]: handler member `Open` with parentheses is deprecated",
        "= help: write `suspend dyn handler Open(path: String) -> Reader fails Gone`",
        "7:9 warning[W4004]: handler `Conn` with an `init` is deprecated",
        "= help: write `dyn handler Conn[S](...) -> Reader`, with the operations and the `release` in its `provide`",
        "12:9 warning[W4004]: handler `Made` with an `init` is deprecated",
        "= help: write `dyn handler Made() -> Reader`, with the operations in its `provide`",
        "16:9 warning[W4004]: handler `Ends` with a `release` is deprecated",
        "= help: write `dyn handler Ends() -> Reader`, with the operations and the `release` in its `provide`",
        "20:9 warning[W4004]: handler `Empty` with empty parentheses is deprecated",
        "= help: write `handler Empty: Reader`",
    ];
    assert_eq!(found, expected, "\n{}", found.join("\n"));
}

/// The help of W4004 is on one line, without the comments of the declaration.
#[test]
fn deprecated_member_on_several_lines() {
    let src = "effect Reader { fn read() -> Int }
effect Files {
  handler Open(
    # where it is
    path: String, # absolute
    size: Int,
  ): Reader
}
";
    let expected = [
        "3:11 warning[W4004]: handler member `Open` with parentheses is deprecated",
        "= help: write `dyn handler Open(path: String, size: Int) -> Reader`",
    ];
    assert_eq!(diagnostics("", "", src), expected);
}

/// The helps of W4005 and E4106 keep the label that a handler member is opened through
/// (`[effect.label]`).
#[test]
fn deprecated_opening_through_a_label() {
    let declarations = "effect Reader { fn read() -> Int }
effect Files {
  handler Plain(): Reader
}
effect Audit of Files
";
    let src = "handler One(r: use Reader): Reader {
  init { Self(r: Audit.Plain()) }
  fn read() { self.r.read() }
}
fn f() uses { Audit } {
  r = Audit.Plain()
  ()
}
";
    let found = diagnostics("", declarations, src);
    let found: Vec<_> = found.iter().filter(|l| l.contains("with x =")).collect();
    let expected = [
        "= help: open it in a `dyn handler`, around its `provide`: `with x = Audit.Plain(...) { provide { ... } }`",
        "= help: open it as an item of `with`: `with x = Audit.Plain(...) { ... }`",
    ];
    assert_eq!(found, expected);
}

/// W4005 (`[effect.handler]`): a handler member opened as an expression in an init. A `dyn handler`
/// member there is E4106, which does not offer the init.
#[test]
fn deprecated_opening_in_an_init() {
    let declarations = "effect Reader { fn read() -> Int }
effect Files {
  handler Plain(): Reader
  dyn handler Open() -> Reader
}
";
    let src = "handler One(r: use Reader): Reader {
  init(fs: use Files) { Self(r: fs.Plain()) }
  fn read() { self.r.read() }
}
handler Two(r: use Reader): Reader {
  init(fs: use Files) { Self(r: fs.Open()) }
  fn read() { self.r.read() }
}
";
    let found = diagnostics("", declarations, src);
    let found: Vec<_> = (found.iter())
        .filter(|l| l.contains("W4005") || l.contains("E4106") || l.contains("with x ="))
        .collect();
    let expected = [
        "2:33 warning[W4005]: opening handler member `Plain` in an `init` is deprecated",
        "= help: open it in a `dyn handler`, around its `provide`: `with x = fs.Plain(...) { provide { ... } }`",
        "6:36 error[E4106]: handler member `Open` can only be opened in `with`",
        "= help: open it as an item of `with`: `with x = fs.Open(...) { ... }`",
    ];
    assert_eq!(found, expected);
}

/// `[error.fails]`: `Option.Missing` in the inferred E of a `pub dyn handler` is W3203.
#[test]
fn missing_in_a_public_signature() {
    let manifest = "[experimental]\noption-error-operators = true\n";
    let src = "pub dyn handler First(xs: List[Int]) -> Reader {
  x = xs.get(0)!
  provide { fn read() { x } }
}
";
    let found = diagnostics(manifest, DECLARATIONS, src);
    let expected = "warning[W3203]: error `Option.Missing` is in the public signature of `First`";
    assert!(found.iter().any(|d| d.ends_with(expected)), "{found:#?}");
}

/// E4016: a release cannot yield through a capability that it captures, by itself or through a
/// function that it calls.
#[test]
fn release_that_yields() {
    let declarations = "import Std.Generator.{Yield}
effect Reader { fn read() -> Int }
fn helper(out: use Yield[Int, ()]) { out.yield(2) }
";
    let src = "dyn handler HAx(out: use Yield[Int, ()]) -> Reader {
  provide {
    fn read() { 1 }
    release { out.yield(1) }
  }
}
dyn handler HBx(out: use Yield[Int, ()]) -> Reader {
  provide {
    fn read() { 1 }
    release { helper(out) }
  }
}
";
    let help = "= help: yield the value at the end of the code inside the `with` instead";
    assert_eq!(
        diagnostics("", declarations, src),
        [
            "4:15 error[E4016]: a release cannot `yield`, but `release` of handler `HAx` may",
            help,
            "10:15 error[E4016]: a release cannot `yield`, but `release` of handler `HBx` may",
            help,
        ]
    );
}

/// E4404 (`[diag.list]`): the help for a handler member opened through an effect alias names a
/// form that can be written there. Each case is the program with the alias, the help, and the
/// program that follows the help, which has no error.
#[test]
fn members_through_effect_aliases() {
    let declarations = "effect Reader { fn read() -> Int }
effect Files { dyn handler Open(path: String) -> Reader }
effect Store[A] { dyn handler Open(a: A) -> Reader }
effect Folder {
  handler Fixed: Reader
  dyn handler Sub(path: String) -> Reader
}
effect Nested { dyn handler Deep(path: String) -> Folder }
";
    let through_effect = "open it through the effect: `x = Files.Open(...)`";
    let bind_in_outer =
        "bind it in `Outer` before its `provide`: `with files = Files { provide { ... } }`";
    let make_dyn = "make `Outer` a `dyn handler` and bind it before its `provide`: `with files = Files { provide { ... } }`";
    let cases = [
        // An operation in the `provide` of a top-level `dyn handler`.
        (
            "dyn handler Outer() -> Reader {
  files <- Files
  provide { fn read() { with r = files.Open(\"a\") { r.read() } } }
}
",
            bind_in_outer,
            "dyn handler Outer() -> Reader {
  with files = Files {
    provide { fn read() { with r = files.Open(\"a\") { r.read() } } }
  }
}
",
        ),
        // The effect has its type arguments as written.
        (
            "dyn handler Outer() -> Reader {
  store <- Store[Int]
  provide { fn read() { with r = store.Open(1) { r.read() } } }
}
",
            "bind it in `Outer` before its `provide`: `with store = Store[Int] { provide { ... } }`",
            "dyn handler Outer() -> Reader {
  with store = Store[Int] {
    provide { fn read() { with r = store.Open(1) { r.read() } } }
  }
}
",
        ),
        // The `release` of a top-level `dyn handler`, which may use effects by name.
        (
            "dyn handler Outer() -> Reader {
  files <- Files
  provide {
    fn read() { 1 }
    release { with r = files.Open(\"a\") { _ = r.read() } }
  }
}
",
            through_effect,
            "dyn handler Outer() -> Reader {
  provide {
    fn read() { 1 }
    release { with r = Files.Open(\"a\") { _ = r.read() } }
  }
}
",
        ),
        // The setup of a top-level `dyn handler`.
        (
            "dyn handler Outer() -> Reader {
  files <- Files
  with r = files.Open(\"a\") { provide { fn read() { r.read() } } }
}
",
            through_effect,
            "dyn handler Outer() -> Reader {
  with r = Files.Open(\"a\") { provide { fn read() { r.read() } } }
}
",
        ),
        // A static member, and the setup of a `dyn handler` member.
        (
            "dyn handler Outer() -> Folder {
  files <- Files
  provide {
    handler Fixed { fn read() { with r = files.Open(\"a\") { r.read() } } }
    dyn handler Sub(p) { provide { fn read() { 1 } } }
  }
}
",
            bind_in_outer,
            "dyn handler Outer() -> Folder {
  with files = Files {
    provide {
      handler Fixed { fn read() { with r = files.Open(\"a\") { r.read() } } }
      dyn handler Sub(p) { provide { fn read() { 1 } } }
    }
  }
}
",
        ),
        (
            "dyn handler Outer() -> Folder {
  files <- Files
  provide {
    handler Fixed { fn read() { 1 } }
    dyn handler Sub(p) { with r = files.Open(p) { provide { fn read() { r.read() } } } }
  }
}
",
            bind_in_outer,
            "dyn handler Outer() -> Folder {
  with files = Files {
    provide {
      handler Fixed { fn read() { 1 } }
      dyn handler Sub(p) { with r = files.Open(p) { provide { fn read() { r.read() } } } }
    }
  }
}
",
        ),
        // Two levels of members: the help names the outermost `dyn handler`.
        (
            "dyn handler Outer() -> Nested {
  provide {
    dyn handler Deep(_) {
      files <- Files
      provide {
        handler Fixed { fn read() { 1 } }
        dyn handler Sub(p) { provide { fn read() { with r = files.Open(p) { r.read() } } } }
      }
    }
  }
}
",
            bind_in_outer,
            "dyn handler Outer() -> Nested {
  with files = Files {
    provide {
      dyn handler Deep(_) {
        provide {
          handler Fixed { fn read() { 1 } }
          dyn handler Sub(p) { provide { fn read() { with r = files.Open(p) { r.read() } } } }
        }
      }
    }
  }
}
",
        ),
        // A `dyn handler` member of a top-level `handler`: in its `provide`, and in its setup.
        (
            "handler Outer: Folder {
  handler Fixed { fn read() { 1 } }
  dyn handler Sub(p) {
    files <- Files
    provide { fn read() { with r = files.Open(p) { r.read() } } }
  }
}
",
            make_dyn,
            "dyn handler Outer() -> Folder {
  with files = Files {
    provide {
      handler Fixed { fn read() { 1 } }
      dyn handler Sub(p) { provide { fn read() { with r = files.Open(p) { r.read() } } } }
    }
  }
}
",
        ),
        (
            "handler Outer: Folder {
  handler Fixed { fn read() { 1 } }
  dyn handler Sub(p) {
    files <- Files
    with r = files.Open(p) { provide { fn read() { r.read() } } }
  }
}
",
            make_dyn,
            "dyn handler Outer() -> Folder {
  with files = Files {
    provide {
      handler Fixed { fn read() { 1 } }
      dyn handler Sub(p) { with r = files.Open(p) { provide { fn read() { r.read() } } } }
    }
  }
}
",
        ),
        // A static member of a top-level `handler`, after its `dyn handler` member.
        (
            "handler Outer: Folder {
  dyn handler Sub(p) { provide { fn read() { 1 } } }
  handler Fixed {
    fn read() {
      files <- Files
      with r = files.Open(\"a\") { r.read() }
    }
  }
}
",
            through_effect,
            "handler Outer: Folder {
  dyn handler Sub(p) { provide { fn read() { 1 } } }
  handler Fixed { fn read() { with r = Files.Open(\"a\") { r.read() } } }
}
",
        ),
        // An operation of a `handler`, and a function.
        (
            "handler Outer: Reader {
  fn read() {
    files <- Files
    with r = files.Open(\"a\") { r.read() }
  }
}
",
            through_effect,
            "handler Outer: Reader {
  fn read() { with r = Files.Open(\"a\") { r.read() } }
}
",
        ),
        (
            "fn read() -> Int uses { Files } {
  files <- Files
  with r = files.Open(\"a\") { r.read() }
}
",
            through_effect,
            "fn read() -> Int uses { Files } {
  with r = Files.Open(\"a\") { r.read() }
}
",
        ),
    ];
    let run = |src| diagnostics("", declarations, src);
    // `3:5 error[E4404]: ...`; an error may have no code (`error: ...`) or no place.
    let is_error = |l: &String| l.split(' ').take(2).any(|word| word.starts_with("error"));
    for (src, help, followed) in cases {
        let found = run(src);
        let at = found.iter().position(|l| l.contains("error[E4404]"));
        let at = at.unwrap_or_else(|| panic!("no E4404 in\n{src}{found:#?}"));
        assert_eq!(found[at + 1], format!("= help: {help}"), "{src}");
        let errors = found.iter().filter(|l| is_error(l)).count();
        assert_eq!(errors, 1, "{src}{found:#?}");
        let found = run(followed);
        assert!(!found.iter().any(is_error), "{followed}{found:#?}");
    }
}

/// What the programs of [`check_open`] use.
const PROVIDERS: &str = r#"effect Reader { fn read() -> Int }
effect Files { dyn handler Open(path: String) -> Reader }
effect Alt of Files
effect Store[A] { dyn handler At(a: A) -> Reader }
effect Folder { dyn handler Sub(path: String) -> Reader }
effect Makes { dyn handler Make() -> Files }
effect Other { dyn handler Make() -> Reader }
dyn handler Mem() -> Files {
  provide { dyn handler Open(_) { provide { fn read() { 1 } } } }
}
dyn handler Keep[A](first: A) -> Store[A] {
  provide { dyn handler At(_) { provide { fn read() { 1 } } } }
}
dyn handler One() -> Reader { provide { fn read() { 1 } } }
layer Base { Mem() }
fn audit() -> Int uses { Files } {
  with r = Files.Open("a") { r.read() }
}
fn within(f: fn() -> Int uses { Files }) -> Int {
  with Mem() { f() }
}
fn within_and[R](f: fn() -> Int uses { Files, R }) -> Int uses { R } {
  with Mem() { f() }
}
fn needs(f: fn() -> Int uses { Files }) -> Int uses { Files } { f() }
fn call[R](f: fn() -> Int uses { R }) -> Int uses { R } { f() }
"#;

/// An effect alias, the effect as it is written to open a member, and the member.
type Alias = (&'static str, &'static str, &'static str);

const FILES: Alias = ("files <- Files", "Files", "Open(\"a\")");
const STORE: Alias = ("files <- Store[Int]", "Store", "At(1)");
const ALT: Alias = ("files <- Alt", "Alt", "Open(\"a\")");

/// The program whose operation has the body `body`.
fn operation(body: &str) -> String {
    format!(
        "dyn handler Outer(makes: use Makes, other: use Other) -> Reader {{
  provide {{
    fn read() {{
{body}
    }}
  }}
}}
"
    )
}

/// E4404 (`[diag.list]`): each program opens a member as `OPEN`. Through the alias, the help opens
/// it through the effect if `provided`, and binds the effect otherwise. Through the effect, it is
/// E4301 exactly where the help does not say so, and has no error where it does.
#[track_caller]
fn check_open(cases: Vec<(Alias, bool, String)>) {
    let run = |src: &str| diagnostics("", PROVIDERS, src);
    let mut wrong = Vec::new();
    for ((alias, effect, member), provided, program) in cases {
        // The alias is declared before the item that it is written in, in the same body.
        let at = program.find("OPEN").expect("a member to open");
        let line = program[..at].rfind('\n').map_or(0, |i| i + 1);
        let mut aliased = program.clone();
        aliased.insert_str(line, &format!("{alias}\n"));
        let aliased = aliased.replace("OPEN", &format!("files.{member}"));
        let written = alias.trim_start_matches("files <- ");
        let found = run(&aliased);
        let help = if provided {
            let (name, _) = member.split_once('(').expect("arguments");
            format!("= help: open it through the effect: `x = {effect}.{name}(...)`")
        } else {
            let how = if program.starts_with("handler") {
                "make `Outer` a `dyn handler` and bind it"
            } else {
                "bind it in `Outer`"
            };
            format!(
                "= help: {how} before its `provide`: `with files = {written} {{ provide {{ ... }} }}`"
            )
        };
        let at = found.iter().position(|l| l.contains("error[E4404]"));
        if at.and_then(|i| found.get(i + 1)) != Some(&help) {
            wrong.push(format!("expected {help}\n{aliased}{found:#?}"));
        }
        let through = program.replace("OPEN", &format!("{effect}.{member}"));
        let found = run(&through);
        let by_name = found.iter().any(|l| l.contains("error[E4301]"));
        let errors = found.iter().filter(|l| l.contains(" error")).count();
        if by_name == provided || (provided && errors > 0) {
            wrong.push(format!("provided: {provided}\n{through}{found:#?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// The items of a `with` that provide an effect by name to a member opened inside it, and those
/// that do not.
#[test]
fn aliased_members_and_items() {
    let mut cases = Vec::new();
    let mut add = |alias, provided, body: &str| cases.push((alias, provided, operation(body)));
    // The kinds of items.
    add(FILES, true, "with Mem() { with r = OPEN { r.read() } }");
    add(FILES, true, "with Base() { with r = OPEN { r.read() } }");
    add(
        FILES,
        true,
        "with Files by Mem() { with r = OPEN { r.read() } }",
    );
    add(
        FILES,
        true,
        "with makes.Make() { with r = OPEN { r.read() } }",
    );
    add(
        FILES,
        false,
        "with other.Make() { with r = OPEN { r.read() } }",
    );
    add(
        FILES,
        false,
        "with m = Mem() { with r = OPEN { r.read() } }",
    );
    add(FILES, false, "with One() { with r = OPEN { r.read() } }");
    add(
        FILES,
        true,
        "with Mem() { with One() { with r = OPEN { r.read() } } }",
    );
    // Labels.
    add(
        ALT,
        true,
        "with Alt by Mem() { with r = OPEN { r.read() } }",
    );
    add(ALT, false, "with Mem() { with r = OPEN { r.read() } }");
    add(
        FILES,
        false,
        "with Alt by Mem() { with r = OPEN { r.read() } }",
    );
    // Type arguments, also those that only type inference finds.
    add(STORE, true, "with Keep(1) { with r = OPEN { r.read() } }");
    add(
        STORE,
        false,
        "with Keep(\"a\") { with r = OPEN { r.read() } }",
    );
    add(
        STORE,
        true,
        "n = 1\nwith Keep(n) { with r = OPEN { r.read() } }",
    );
    add(
        STORE,
        false,
        "s = \"a\"\nwith Keep(s) { with r = OPEN { r.read() } }",
    );
    // The items of the same `with`, and the arguments of an item, which are outside it.
    add(FILES, true, "with Mem(), r = OPEN { r.read() }");
    add(FILES, true, "with r = OPEN, Mem() { r.read() }");
    add(FILES, false, "with m = Mem(), r = OPEN { r.read() }");
    add(
        FILES,
        false,
        "with Mem(), Keep(with r = OPEN { r.read() }) { with r = Store.At(1) { r.read() } }",
    );
    // An item that a later one overrides is not opened.
    add(FILES, true, "x <- Reader\nwith OPEN, One() { x.read() }");
    // An item without a name, and the right of `by`.
    add(
        FILES,
        true,
        "x <- Reader\nwith Mem() { with OPEN { x.read() } }",
    );
    add(FILES, false, "x <- Reader\nwith OPEN { x.read() }");
    add(
        FILES,
        true,
        "x <- Reader\nwith Mem() { with Reader by OPEN { x.read() } }",
    );
    add(
        FILES,
        false,
        "x <- Reader\nwith Reader by OPEN { x.read() }",
    );
    // A `with` around the `provide`.
    let around = "dyn handler Outer() -> Reader {
  with Mem() { provide { fn read() {
with r = OPEN { r.read() }
  } } }
}
";
    cases.push((FILES, false, around.to_owned()));
    check_open(cases);
}

/// An anonymous function or a local fn has the effects of where it is called (`[effect.with]`).
#[test]
fn aliased_members_in_functions() {
    let mut cases = Vec::new();
    let mut add = |alias, provided, body: &str| cases.push((alias, provided, operation(body)));
    add(
        FILES,
        true,
        "with Mem() {\nf = || { with r = OPEN { r.read() } }\nf()\n}",
    );
    add(
        FILES,
        true,
        "f = || { with r = OPEN { r.read() } }\nwith Mem() { f() }",
    );
    add(
        FILES,
        false,
        "f = with Mem() { || { with r = OPEN { r.read() } } }\nf()",
    );
    add(
        FILES,
        false,
        "f = || { with r = OPEN { r.read() } }\n_ = with Mem() { f() }\nf()",
    );
    add(
        FILES,
        true,
        "f = || { with Mem() { with r = OPEN { r.read() } } }\nf()",
    );
    add(
        FILES,
        true,
        "with Mem() {\nfn f() -> Int { with r = OPEN { r.read() } }\nf()\n}",
    );
    add(
        FILES,
        true,
        "fn f() -> Int { with r = OPEN { r.read() } }\nwith Mem() { f() }",
    );
    add(
        FILES,
        false,
        "fn f() -> Int { with r = OPEN { r.read() } }\n_ = with Mem() { f() }\nf()",
    );
    add(FILES, true, "within(|| { with r = OPEN { r.read() } })");
    add(FILES, true, "within_and(|| { with r = OPEN { r.read() } })");
    add(FILES, false, "call(|| { with r = OPEN { r.read() } })");
    add(
        FILES,
        true,
        "with Mem() { call(|| { with r = OPEN { r.read() } }) }",
    );
    check_open(cases);
}

/// The setup, the operations and the `release` of a `dyn handler` member, in a `dyn handler` and in
/// a `handler`.
#[test]
fn aliased_members_in_members() {
    let mut cases = Vec::new();
    for (head, close) in [
        ("dyn handler Outer() -> Folder {\nprovide {", "}\n}\n"),
        ("handler Outer: Folder {", "}\n"),
    ] {
        for (provided, body) in [
            (
                true,
                "with Mem() { with r = OPEN { provide { fn read() { r.read() } } } }",
            ),
            (
                false,
                "with m = Mem() { with r = OPEN { provide { fn read() { r.read() } } } }",
            ),
            (
                false,
                "with Mem() { provide { fn read() { with r = OPEN { r.read() } } } }",
            ),
            (
                true,
                "provide {\nfn read() {\nwith Mem() { with r = OPEN { r.read() } } }\n}",
            ),
            (
                true,
                "provide {\nfn read() { 1 }\nrelease {\nwith Mem() { with r = OPEN { _ = r.read() } } }\n}",
            ),
            (
                false,
                "provide {\nfn read() { 1 }\nrelease {\nwith r = OPEN { _ = r.read() } }\n}",
            ),
            // An unnamed `with` in the setup provides its effects to the `release` too.
            (
                true,
                "with Mem() {\nprovide {\nfn read() { 1 }\nrelease {\nwith r = OPEN { _ = r.read() } }\n}\n}",
            ),
            (
                false,
                "with m = Mem() {\nprovide {\nfn read() { 1 }\nrelease {\nwith r = OPEN { _ = r.read() } }\n}\n}",
            ),
        ] {
            let program = format!("{head}\ndyn handler Sub(_) {{\n{body}\n}}\n{close}");
            cases.push((FILES, provided, program));
        }
    }
    check_open(cases);
}

/// An unnamed `with` in the setup of a `dyn handler` member provides its effects to the `release`,
/// and not to the operations (`[effect.dyn-handler]`). What it does not provide is E4301 at its use
/// in the `release`.
#[test]
fn releases_in_the_withs_of_a_setup() {
    check(
        r#"dyn handler Repo() -> Opens {
  provide {
    dyn handler Open() {
      with Console {
        provide {
          fn read() {
            audit()
            1
          }
          release {
            audit()
            l <- Logger
            l.info("x")
          }
        }
      }
    }
  }
}
dyn handler Some(quiet: Bool) -> Opens {
  provide {
    dyn handler Open() {
      if quiet {
        provide {
          fn read() { 1 }
          release { audit() }
        }
      } else {
        with Console {
          provide {
            fn read() { 1 }
            release { audit() }
          }
        }
      }
    }
  }
}
"#,
        r#"
7:13 error[E4301]: operation `read` uses `Logger` by name
= help: bind it in `Repo` before its `provide`: `with x = Logger { provide { ... } }`
= help: then provide it by name where it is needed: `with Logger by x { ... }`
26:21 error[E4301]: the `release` of `Open` uses `Logger` by name
= help: bind it in `Some` before its `provide`: `with x = Logger { provide { ... } }`
= help: then provide it by name where it is needed: `with Logger by x { ... }`
"#,
    );
}

/// Where the sets of a function type are written, a call has the effects written, also of a member
/// that the function opens through an alias.
#[test]
fn aliased_members_in_functions_with_written_uses() {
    let local = "fn f() -> Int uses { Files } { with r = OPEN { r.read() } }";
    let typed = "f: fn() -> Int uses { Files } = || { with r = OPEN { r.read() } }";
    let nested = "fn f() -> Int uses { Files } {
fn g() -> Int uses { Files } { with r = OPEN { r.read() } }
g()
}";
    let mut cases = Vec::new();
    for f in [local, typed, nested] {
        for (provided, call) in [
            (true, "with Mem() { f() }"),
            (true, "with Mem() { needs(f) }"),
            (false, "f()"),
            (false, "call(f)"),
            (false, "needs(f)"),
            (false, "_ = with Mem() { f() }\nf()"),
        ] {
            cases.push((FILES, provided, operation(&format!("{f}\n{call}"))));
        }
    }
    let mut add = |provided, body: &str| cases.push((FILES, provided, operation(body)));
    let open = "|| { with r = OPEN { r.read() } }";
    add(true, &format!("with Mem() {{ needs({open}) }}"));
    add(false, &format!("needs({open})"));
    check_open(cases);
}

/// What a `with` provides inside the function, and an alias in a function without written sets, do
/// not depend on another use of the effect by name in the same body.
#[test]
fn aliased_members_beside_uses_by_name() {
    for body in [
        "fn f() -> Int uses { Files } {\nfiles <- Files\nwith Mem() { with r = files.Open(\"a\") { r.read() } }\n}\nf()",
        "files <- Files\nf = || { with r = files.Open(\"a\") { r.read() } }\n_ = with Mem() { f() }\naudit()",
        "files <- Files\n_ = with Mem() { with r = files.Open(\"a\") { r.read() } }\naudit()",
    ] {
        let found = diagnostics("", PROVIDERS, &operation(body));
        let at = found.iter().position(|l| l.contains("error[E4404]"));
        assert_eq!(
            at.and_then(|i| found.get(i + 1)).map(String::as_str),
            Some("= help: open it through the effect: `x = Files.Open(...)`"),
            "{body}\n{found:#?}"
        );
        assert!(
            found.iter().any(|l| l.contains("error[E4301]")),
            "{found:#?}"
        );
    }
}
