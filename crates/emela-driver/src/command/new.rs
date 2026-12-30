// crates/emela-driver/src/command/new.rs
use std::path::PathBuf;

use emela_pome::SourcePath;

use crate::diagnostic::Diagnostic;

/// The Pome `emela new` creates.
pub struct NewPome {
    pub dir: String,
    pub files: Vec<NewFile>,
}

pub struct NewFile {
    pub path: PathBuf,
    pub contents: String,
}

pub fn new(name: &str, lib: bool) -> Result<NewPome, Diagnostic> {
    let source = source_path(name)?;
    let last = source.as_ref().map_or(name, SourcePath::last_element);
    check_name(last)?;

    let mut files = vec![
        NewFile {
            path: PathBuf::from("Pome.toml"),
            contents: pome_toml(source.as_ref(), last),
        },
        NewFile {
            path: PathBuf::from(".gitignore"),
            contents: "target/\n".to_owned(),
        },
    ];
    files.push(if lib {
        NewFile {
            path: PathBuf::from("src/lib.emel"),
            contents: LIB_EMEL.to_owned(),
        }
    } else {
        NewFile {
            path: PathBuf::from("src/main.emel"),
            contents: MAIN_EMEL.to_owned(),
        }
    });
    Ok(NewPome {
        dir: last.to_owned(),
        files,
    })
}

const MAIN_EMEL: &str = "\
import Std.Console.{Console, SystemConsole}

fn main() {
  with SystemConsole {
    console <- Console
    console.print_line(\"Hello, world!\")
  }
}
";

const LIB_EMEL: &str = "\
## Adds two numbers.
pub fn add(a: Int, b: Int) -> Int {
  a + b
}

@test
fn add_works() {
  assert add(1, 2) == 3
}
";

/// `Pome.toml` with `name`, `version` and `emela` (spec 4.7). A bare name gets a placeholder
/// source path and a comment asking to replace it. The version of a path that ends in `/vN` has
/// the major N, as only such versions are of that Pome.
fn pome_toml(source: Option<&SourcePath>, last: &str) -> String {
    let name = match source {
        Some(path) => format!("name = \"{path}\"\n"),
        None => format!(
            "# Replace with the source path of your repository (e.g. github.com/alice/{last}).\n\
             name = \"github.com/your-name/{last}\"\n"
        ),
    };
    let version = match source.and_then(SourcePath::major) {
        Some(major) => format!("{major}.0.0"),
        None => "0.1.0".to_owned(),
    };
    format!(
        "[pome]\n{name}version = \"{version}\"\nemela = \"{}\"\n",
        env!("CARGO_PKG_VERSION")
    )
}

/// The checks only `emela new` makes on the last segment; a hand-written `Pome.toml` may still
/// use any name.
fn check_name(last: &str) -> Result<(), Diagnostic> {
    let snake = last.replace('-', "_");
    let root = emela_resolve::to_type_name(&snake).map_err(|error| {
        Diagnostic::error(format!("`{last}` cannot be a Pome name: {error}")).with_help(match error {
            emela_resolve::NameError::NotSnakeCase => {
                "use lowercase letters and digits with single `_` or `-` separators, starting with a letter"
                    .to_owned()
            }
            emela_resolve::NameError::NotTypeName { converted }
                if converted.bytes().any(|b| b.is_ascii_lowercase()) =>
            {
                "the converted name must start with an uppercase letter and contain a lowercase letter, as in `river` becoming `River`"
                    .to_owned()
            }
            // No lowercase letter survives conversion (`r` -> `R`): a module name is a
            // type name, which requires a lowercase letter, and a single uppercase
            // letter is a type parameter name instead (`[lex.name]`, #1091).
            emela_resolve::NameError::NotTypeName { converted } => {
                format!(
                    "the converted name `{converted}` has no lowercase letter: a module name is a type name, and a single uppercase letter is a type parameter name; use a longer name such as `river`, which becomes `River`"
                )
            }
        })
    })?;
    let mut core = emela_core::core_sources()
        .iter()
        .map(|(module, _)| *module)
        .filter(|module| !module.contains('.'));
    if [emela_core::STD, emela_core::ROOTSTOCK].contains(&root.as_str())
        || core.any(|module| root == module)
    {
        return Err(Diagnostic::error(format!(
            "`{last}` cannot be a Pome name: its root `{root}` is a core or std module"
        )));
    }
    if snake.starts_with("emela_") {
        return Err(Diagnostic::error(format!(
            "`{last}` cannot be a Pome name: names starting with `emela-` or `emela_` are reserved"
        )));
    }
    Ok(())
}

/// The source path the input names (spec 4.7), or `None` for a bare name.
///
/// - `hello` (neither `/` nor `:`) is a bare name. The source path is not guessed.
/// - Anything else is what the other commands take for a source path. It is checked as the `name`
///   of a `Pome.toml` is, so that `./hello` does not become one that no command reads.
fn source_path(name: &str) -> Result<Option<SourcePath>, Diagnostic> {
    if !name.contains(['/', ':']) {
        return Ok(None);
    }
    SourcePath::from_input(name).map(Some).map_err(|error| {
        Diagnostic::error(error.to_string()).with_help(
            "use a name such as `hello`, which makes the directory `hello` in the current \
             directory, or a source path such as `github.com/alice/hello`",
        )
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn created(name: &str, lib: bool) -> NewPome {
        new(name, lib)
            .ok()
            .unwrap_or_else(|| panic!("`{name}` should be accepted"))
    }

    fn contents<'a>(pome: &'a NewPome, path: &str) -> Option<&'a str> {
        pome.files
            .iter()
            .find(|file| file.path == Path::new(path))
            .map(|file| file.contents.as_str())
    }

    #[test]
    fn inputs_become_name_and_directory() {
        let cases = [
            ("hello", "github.com/your-name/hello", "hello"),
            (
                "github.com/alice/json-codec",
                "github.com/alice/json-codec",
                "json-codec",
            ),
            (
                "github:alice/json-codec",
                "github.com/alice/json-codec",
                "json-codec",
            ),
            (
                "https://github.com/alice/json-codec.git",
                "github.com/alice/json-codec",
                "json-codec",
            ),
            (
                "github.com/alice/json-codec/v2",
                "github.com/alice/json-codec/v2",
                "json-codec",
            ),
        ];
        for (input, name, dir) in cases {
            let pome = created(input, false);
            assert_eq!(pome.dir, dir, "{input}");
            let toml = contents(&pome, "Pome.toml").unwrap();
            let manifest = emela_pome::Manifest::parse(toml).unwrap();
            assert_eq!(manifest.name.as_str(), name, "{input}: {toml}");
        }
    }

    #[test]
    fn only_a_bare_name_gets_the_placeholder_comment() {
        let bare = created("hello", false);
        assert!(
            contents(&bare, "Pome.toml")
                .unwrap()
                .contains("# Replace with")
        );
        let path = created("github:alice/hello", false);
        assert!(!contents(&path, "Pome.toml").unwrap().contains('#'));
    }

    #[test]
    fn name_help_explains_what_the_converted_name_needs() {
        for input in ["r", "x_y", "1abc"] {
            let error = check_name(input).unwrap_err();
            let help = &error.notes[0];
            assert!(help.contains("uppercase letter"), "{help}");
            assert!(help.contains("lowercase letter"), "{help}");
            assert!(help.contains("`river`"), "{help}");
        }
        // #1091: a name whose conversion has no lowercase letter says why (a single
        // uppercase letter is a type parameter name), not only what a type name needs.
        for input in ["r", "x_y"] {
            let error = check_name(input).unwrap_err();
            let help = &error.notes[0];
            assert!(help.contains("has no lowercase letter"), "{help}");
            assert!(help.contains("type parameter"), "{help}");
            assert!(help.contains("`river`"), "{help}");
        }
        assert!(check_name("river").is_ok());
    }

    #[test]
    fn rejects_names() {
        for input in [
            "Hello",
            "a",
            "x_y",
            "日本語",
            "1abc",
            "std",
            "rootstock",
            "prelude",
            "list",
            "string",
            "int64",
            "emela-json",
            "emela_json",
            "github.com//x",
            "github:alice/",
            "github:alice",
            "github.com/alice",
            "GitHub.com/alice/json-codec",
            "./hello",
            "../hello",
            "path/to/hello",
            "/tmp/hello",
            "hello/",
        ] {
            assert!(new(input, false).is_err(), "`{input}` should be rejected");
        }
    }

    #[test]
    fn accepts_digits_after_separators() {
        assert_eq!(created("json-codec", false).dir, "json-codec");
        assert_eq!(created("http_2", false).dir, "http_2");
    }

    #[test]
    fn application_and_library_files() {
        let paths = |pome: &NewPome| {
            let mut paths: Vec<_> = pome.files.iter().map(|file| file.path.clone()).collect();
            paths.sort();
            paths
        };
        assert_eq!(
            paths(&created("hello", false)),
            [".gitignore", "Pome.toml", "src/main.emel"].map(PathBuf::from)
        );
        assert_eq!(
            paths(&created("hello", true)),
            [".gitignore", "Pome.toml", "src/lib.emel"].map(PathBuf::from)
        );
        assert_eq!(
            contents(&created("hello", false), ".gitignore"),
            Some("target/\n")
        );
    }

    #[test]
    fn emela_version_is_the_compiler_version() {
        let toml = contents(&created("hello", false), "Pome.toml")
            .unwrap()
            .to_owned();
        let expected = format!("emela = \"{}\"\n", env!("CARGO_PKG_VERSION"));
        assert!(toml.contains(&expected), "{toml}");
    }
}
