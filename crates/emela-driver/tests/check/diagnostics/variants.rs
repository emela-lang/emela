//! Diagnostics of variants qualified by their enum (`[data.enum]`, `[module.resolution]`): E2114
//! for a variant of two enums of one module, and the help of E2102 when a module on the left of
//! `.` hides an enum that has the variant.

use emela_driver::{Typecheck, render};

use super::check_files;

fn diagnostics(files: &[(&str, &str)]) -> String {
    let analysis = check_files(files, "home/main.emel", &mut Typecheck::default());
    render(&analysis.diagnostics, &analysis.sources, false)
}

/// The unqualified variant and the variant qualified by its module are ambiguous where two enums
/// of the module have it (E2114); the help lists the forms qualified by each enum. `E.V` is not
/// ambiguous, and `import M.{V}` of such a name is E2103.
#[test]
fn ambiguous_variant() {
    insta::assert_snapshot!(diagnostics(&[
        (
            "home/mail.emel",
            "pub enum Email {\n  Plain\n  Html\n}\n\npub enum Attachment {\n  Plain\n  Binary\n}\n",
        ),
        (
            "home/main.emel",
            r#"import Mail
import Mail.{Email, Attachment, Plain}

enum Shape {
  Empty
  Full
}

enum Mark {
  Empty
}

fn main() {
  a = Empty
  b = Mail.Plain
  c = Email.Plain
  d = Attachment.Plain
  e = Shape.Empty
  ()
}
"#,
        ),
    ]));
}

/// `X.Y` where the module X has no Y and an enum X in scope has a variant Y: the module comes
/// first (E2102), and the help names the form to write.
#[test]
fn variant_of_an_enum_hidden_by_a_module() {
    insta::assert_snapshot!(diagnostics(&[
        ("home/lexer.emel", "pub enum Token {\n  Word\n  Space\n}\n"),
        ("home/token.emel", "pub fn new() -> Int { 1 }\n"),
        (
            "home/main.emel",
            r#"import Lexer.{Token}
import Token

fn main() {
  t = Token.Word
  o = Option.Some(1)
  b = Bool.True
  ()
}
"#,
        ),
    ]));
}
