//! Diagnostics of `Io`, `uses { Async }` on external functions and `Pure` (Experimental
//! `generator`), as the user sees them, each with the note of the feature (`[diag.list]`).

use emela_driver::{Typecheck, render};

use super::check_files;

const ENABLED: &str = "[experimental]\ngenerator = true\n";

/// The diagnostics of `src` as `app/src/main.emel` of a project whose `Pome.toml` is `manifest`.
fn rendered(manifest: &str, src: &str) -> String {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[("app/Pome.toml", manifest), ("app/src/main.emel", src)],
        "app",
        &mut frontend,
    );
    render(&analysis.diagnostics, &analysis.sources, false)
}

/// W5001 at `suspend`, and E5002 for Io and for another effect, which names Async as allowed.
#[test]
fn external_functions() {
    insta::assert_snapshot!(rendered(
        ENABLED,
        r#"effect Marker {
  fn mark() -> ()
}

@external(js, "./x.mjs", "a")
suspend fn old() -> ()

@external(js, "./x.mjs", "b")
fn with_io() -> () uses { Io }

@external(js, "./x.mjs", "c")
fn with_marker() -> () uses { Marker }

fn main() { () }
"#
    ));
}

/// E4301 for Io that a uses clause, a function type or a const does not have, E4003 and E4402 for
/// Io, and E4302, E4304 and E3312 for Pure.
#[test]
fn io_and_pure() {
    insta::assert_snapshot!(rendered(
        ENABLED,
        r#"import Std.Console.{Console, SystemConsole}

fn hello() -> () uses { Console } {
  console <- Console
  console.print_line("hi")
}

fn greet() -> () uses {} { with SystemConsole { hello() } }

const GREETED: () = with SystemConsole { hello() }

handler Host: Io {
}

fn grab() {
  io <- Io
  io.write("x")
}

fn isolated[A, E, R: Pure](f: fn() -> A fails E uses { R }) -> A fails E uses { R } { f() }

fn passes[A, R](f: fn() -> A uses { R }) -> A uses { R } { isolated(f) }

fn on_type[A: Pure](a: A) -> A { a }

type Box(value: Int)

impl Box: Pure {
}

fn main() {
  isolated(|| with SystemConsole { hello() })
  with SystemConsole { isolated(hello) }
  f: fn() -> () uses {} = || with SystemConsole { hello() }
  f()
}
"#
    ));
}

/// Without the feature the program compiles as it did: Io is not tracked, and `suspend` on an
/// external function has no warning.
#[test]
fn without_the_feature() {
    assert_eq!(
        rendered(
            "",
            r#"import Std.Console.{Console, SystemConsole}

@external(js, "./x.mjs", "a")
suspend fn old() -> ()

fn greet() -> () uses {} {
  with SystemConsole {
    console <- Console
    console.print_line("hi")
  }
}

fn main() { greet() }
"#
        ),
        ""
    );
}
