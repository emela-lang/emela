//! Core and std read from a directory (`[cmd.lib-dir]`).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use emela_driver::{
    Analysis, Backend, CoreC, CoreJs, Diagnostic, Input, Library, Lower, LowerTests, MemoryFiles,
    OsFs, Target, TestBackend, Typecheck, check, code, lib_dir, render,
};

const MAIN: &str = "import Std.Console.{Console, SystemConsole}

fn main() {
  with SystemConsole {
    console <- Console
    console.print_line(\"hi\")
  }
}

@test
fn t() { with SystemConsole { console <- Console\n console.print_line(\"t\") } }
";

/// The sources and host files of the compiler, by path in the directory, for a test to change.
struct Lib(BTreeMap<String, String>);

impl Lib {
    fn new() -> Lib {
        let sources = emela_core::core_sources().iter().map(|(module, text)| {
            let path = emela_driver::bundled_path(module);
            (path.to_str().unwrap().replace('\\', "/"), *text)
        });
        let host = emela_core::bundled_files()
            .iter()
            .map(|(path, text)| ((*path).to_owned(), *text));
        Lib(sources
            .chain(host)
            .map(|(path, text)| (path, text.to_owned()))
            .collect())
    }

    fn append(mut self, path: &str, text: &str) -> Lib {
        self.0.get_mut(path).unwrap().push_str(text);
        self
    }

    fn replace(mut self, path: &str, from: &str, to: &str) -> Lib {
        let text = self.0.get_mut(path).unwrap();
        assert!(text.contains(from), "{path} has no `{from}`");
        *text = text.replace(from, to);
        self
    }

    fn set(mut self, path: &str, text: &str) -> Lib {
        self.0.insert(path.to_owned(), text.to_owned());
        self
    }

    fn remove(mut self, path: &str) -> Lib {
        self.0.remove(path).unwrap();
        self
    }

    /// Loads the directory, placed at `/lib`.
    fn load(&self) -> Result<Library, Vec<Diagnostic>> {
        let fs = MemoryFiles::new(self.0.iter().map(|(p, t)| (format!("/lib/{p}"), t.clone())));
        Library::load(&fs, Some(Path::new("/lib")))
    }

    /// Writes the directory to disk.
    fn write(&self) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in &self.0 {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }
}

fn project(main: &str) -> (MemoryFiles, Input) {
    let fs = MemoryFiles::new([("/app/Pome.toml", ""), ("/app/src/main.emel", main)]);
    let input = Input::resolve(&fs, Path::new("/app")).unwrap();
    (fs, input)
}

fn checked(library: &Library, main: &str) -> Analysis {
    let (fs, input) = project(main);
    check(&fs, &input, &mut Typecheck::default().with_library(library)).0
}

fn rendered(analysis: &Analysis) -> String {
    render(&analysis.diagnostics, &analysis.sources, false)
}

/// The host files under `emela_core/` in what `emela build` writes, by path under it.
fn built(library: &Library, target: Target, main: &str) -> BTreeMap<String, String> {
    let (fs, input) = project(main);
    let mut frontend = Lower::default().with_library(library).with_target(target);
    let (analysis, program) = check(&fs, &input, &mut frontend);
    assert!(!analysis.has_errors(), "{}", rendered(&analysis));
    let output = match target {
        Target::Js => CoreJs.emit(&program.unwrap(), &analysis),
        _ => CoreC::default().emit(&program.unwrap(), &analysis),
    };
    host_files(&output.unwrap())
}

fn host_files(output: &emela_driver::BuildOutput) -> BTreeMap<String, String> {
    output
        .files
        .iter()
        .filter_map(|file| {
            let path = file.path.strip_prefix("emela_core").ok()?;
            let path = path.to_str().unwrap().replace('\\', "/");
            Some((path, file.text().to_owned()))
        })
        .collect()
}

/// (code, message) of each diagnostic.
fn messages(diagnostics: &[Diagnostic]) -> Vec<(Option<&str>, String)> {
    diagnostics
        .iter()
        .map(|d| (d.code, d.message.clone()))
        .collect()
}

/// The path of a file of the directory `/lib` as messages show it.
fn shown(path: &str) -> String {
    let lib = std::path::absolute("/lib").unwrap();
    path.split('/')
        .filter(|part| !part.is_empty())
        .fold(lib, |dir, part| dir.join(part))
        .display()
        .to_string()
}

/// The variable counts when it is set and not empty.
#[test]
fn the_variable_is_set_and_not_empty() {
    let env = |value: Option<&str>| {
        let value = value.map(OsString::from);
        lib_dir(move |name| value.clone().filter(|_| name == "EMELA_LIB_DIR"))
    };
    assert_eq!(env(None), None);
    assert_eq!(env(Some("")), None);
    assert_eq!(env(Some("lib")), Some(PathBuf::from("lib")));
}

/// The directory has the layout of the bundled sources: from a copy of them, every module and
/// every host file is read, and nothing changes. A host file that no `@external` names would be
/// missing here.
#[test]
fn a_copy_of_the_bundled_sources_is_the_same_library() {
    let library = Lib::new().load().unwrap();
    let bundled = Library::default();
    let texts = |library: &Library| -> Vec<(String, String)> {
        let sources = library.sources();
        sources.into_iter().map(|s| (s.module, s.text)).collect()
    };
    assert_eq!(texts(&library), texts(&bundled));
    assert_eq!(library.host_files(), bundled.host_files());
    // `@intrinsic` and the imports of `Rootstock` are allowed: the sources check as they are.
    let analysis = checked(&library, MAIN);
    assert_eq!(rendered(&analysis), "");
}

/// A change to core, std or a module under `Rootstock` takes effect.
#[test]
fn the_sources_are_read_from_the_directory() {
    let library = Lib::new()
        .append(
            "core/option.emel",
            "\npub fn answer() -> Int { Repr.answer() }\n",
        )
        .append("rootstock/repr.emel", "\npub fn answer() -> Int { 42 }\n")
        .append("std/clock.emel", "\npub fn answer() -> Int { 42 }\n")
        .load()
        .unwrap();
    let main = "import Std.Clock\n\nfn main() {\n  Option.answer() + Clock.answer()\n  ()\n}\n";
    let analysis = checked(&library, main);
    assert!(!analysis.has_errors(), "{}", rendered(&analysis));
    assert!(checked(&Library::default(), main).has_errors());
    // The modules under `Rootstock` are still only for the bundled sources.
    let main = "import Rootstock.Repr\n\nfn main() { Repr.answer()\n () }\n";
    assert!(checked(&library, main).has_errors());
}

/// The set of bundled modules does not change: another file in the directory is no module.
#[test]
fn other_files_are_not_read() {
    let library = Lib::new()
        .set("std/extra.emel", "fn broken( {")
        .set("core/extra.emel", "fn broken( {")
        .set("std/extra.mjs", "")
        .load()
        .unwrap();
    assert_eq!(library.sources().len(), emela_core::core_sources().len());
    assert_eq!(
        library.host_files().len(),
        emela_core::bundled_files().len()
    );
    let analysis = checked(&library, "import Std.Extra\n\nfn main() {}\n");
    let text = rendered(&analysis);
    assert!(text.contains("Std.Extra"), "{text}");
    assert_eq!(analysis.error_count(), 1, "{text}");
}

/// The host files come from the directory too, on JS and C, in a build and in the tests.
#[test]
fn the_host_files_are_read_from_the_directory() {
    let library = Lib::new()
        .append("std/console.mjs", "// changed\n")
        .append("std/console.c", "/* changed */\n")
        .load()
        .unwrap();
    let js = built(&library, Target::Js, MAIN);
    assert!(js["std/console.mjs"].ends_with("// changed\n"));
    let c = built(&library, Target::Native, MAIN);
    assert!(c["std/console.c"].ends_with("/* changed */\n"));

    let (fs, input) = project(MAIN);
    let mut frontend = LowerTests::default().with_library(&library);
    let (analysis, program) = check(&fs, &input, &mut frontend);
    assert!(!analysis.has_errors(), "{}", rendered(&analysis));
    let output = CoreJs.emit_tests(&program.unwrap(), &[0], &analysis);
    assert!(host_files(&output.unwrap())["std/console.mjs"].ends_with("// changed\n"));
}

/// The host files are the ones that the `@external`s of the directory name, not those that the
/// sources built into the compiler name.
#[test]
fn the_host_files_are_those_that_the_sources_name() {
    let library = Lib::new()
        .replace("std/console.emel", "./console.mjs", "./terminal.mjs")
        .remove("std/console.mjs")
        .set(
            "std/terminal.mjs",
            "export const printLine = () => {};\nexport const printErrorLine = printLine;\n",
        )
        .load()
        .unwrap();
    let js = built(&library, Target::Js, MAIN);
    assert!(js.contains_key("std/terminal.mjs"));
    assert!(!js.contains_key("std/console.mjs"));
}

/// Each missing file is E9001: there is no fall back to the copies built into the compiler.
#[test]
fn a_missing_file_is_an_error() {
    let diagnostics = Lib::new()
        .remove("core/list.emel")
        .remove("rootstock/repr.emel")
        .remove("std/clock.c")
        .load()
        .unwrap_err();
    let missing = |path: &str| {
        let message = format!("path `{}` not found", shown(path));
        (Some(code::PATH_NOT_FOUND), message)
    };
    assert_eq!(
        messages(&diagnostics),
        [
            missing("core/list.emel"),
            missing("rootstock/repr.emel"),
            missing("std/clock.c"),
        ]
    );
}

/// A directory that is missing is one error, not one for each file.
#[test]
fn a_missing_directory_is_an_error() {
    let fs = MemoryFiles::default();
    let diagnostics = Library::load(&fs, Some(Path::new("/lib"))).unwrap_err();
    assert_eq!(
        messages(&diagnostics),
        [(
            Some(code::PATH_NOT_FOUND),
            format!("path `{}` not found", shown(""))
        )]
    );
    // So is one under a file.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("file"), "").unwrap();
    let diagnostics = Library::load(&OsFs, Some(&dir.path().join("file/lib"))).unwrap_err();
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0].code, Some(code::PATH_NOT_FOUND));
}

/// A directory that cannot be looked at is one E9002, not a missing one: a symbolic link to itself,
/// and a directory whose parent cannot be searched.
#[cfg(unix)]
#[test]
fn a_directory_that_cannot_be_looked_at_is_an_error() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let assert_cannot_read = |dir: &Path, result: Result<Library, Vec<Diagnostic>>| {
        let diagnostics = result.unwrap_err();
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0].code, Some(code::CANNOT_READ));
        let start = format!("cannot read `{}`: ", dir.display());
        let message = &diagnostics[0].message;
        assert!(message.starts_with(&start), "{message}");
    };
    let temp = tempfile::tempdir().unwrap();

    // This one fails for every user, root included.
    let link = temp.path().join("link");
    symlink(&link, &link).unwrap();
    assert_cannot_read(&link, Library::load(&OsFs, Some(&link)));

    let parent = temp.path().join("parent");
    let lib = parent.join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    let set_mode = |mode| {
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    set_mode(0o000);
    let searchable = std::fs::metadata(&lib).is_ok();
    let result = Library::load(&OsFs, Some(&lib));
    // The temporary directory is removed at the end.
    set_mode(0o755);
    if searchable {
        eprintln!("skipping the parent: permissions do not apply to this user");
        return;
    }
    assert_cannot_read(&lib, result);
}

/// A file that is there and cannot be read is E9002: a directory in its place, and contents that
/// are not UTF-8. So is a file in the place of the directory.
#[test]
fn an_unreadable_file_is_an_error() {
    let dir = Lib::new().remove("core/list.emel").write();
    std::fs::create_dir(dir.path().join("core/list.emel")).unwrap();
    std::fs::write(dir.path().join("std/clock.mjs"), [0xff]).unwrap();
    let load = |dir: &Path| Library::load(&OsFs, Some(dir)).unwrap_err();
    let codes = |diagnostics: &[Diagnostic]| -> Vec<_> {
        diagnostics.iter().map(|d| d.code.unwrap()).collect()
    };
    let diagnostics = load(dir.path());
    assert_eq!(codes(&diagnostics), [code::CANNOT_READ; 2]);
    assert!(diagnostics[0].message.contains("list.emel"));
    assert!(diagnostics[1].message.contains("clock.mjs"));
    assert_eq!(
        codes(&load(&dir.path().join("core/option.emel"))),
        [code::CANNOT_READ]
    );
}

/// An error in the sources of the directory is shown in its file, also in a module of std that no
/// source imports.
#[test]
fn a_diagnostic_points_into_the_file() {
    for file in ["core/option.emel", "std/clock.emel"] {
        let library = Lib::new()
            .append(file, "\nfn broken() -> Int { \"x\" }\n")
            .load()
            .unwrap();
        let analysis = checked(&library, "fn main() {}\n");
        let text = rendered(&analysis);
        assert_eq!(analysis.error_count(), 1, "{text}");
        assert!(text.contains(&shown(file)), "{text}");
    }
}

/// A file in the directory that is checked by itself gets the diagnostics it gets without the
/// variable. The other files beside it are not reached, though the bundled modules read from them
/// have the same paths, and the bundled module of its own path is not the entry. Only the order
/// may differ: diagnostics in one file are sorted together.
#[test]
fn a_file_of_the_directory_checked_by_itself() {
    let lib = Lib::new().set("core/scratch.emel", "pub fn f(x: Int) -> Int { x }\n");
    let library = lib.load().unwrap();
    let files = lib.0.iter().map(|(p, t)| (format!("/lib/{p}"), t.clone()));
    let fs = MemoryFiles::new(files);
    // The library's paths are absolute, with a drive on Windows, and so is the entry here.
    let dir = library.dir().unwrap();
    let single = |library: &Library, file: &str| {
        let input = Input {
            root: dir.join("core"),
            entry: Some(dir.join("core").join(file)),
            base: dir.join("core"),
            ..Input::resolve(&fs, Path::new("/lib/core/scratch.emel")).unwrap()
        };
        assert!(input.single_file);
        let mut frontend = Typecheck::default().with_library(library);
        let (analysis, _) = check(&fs, &input, &mut frontend);
        let mut found: Vec<_> = messages(&analysis.diagnostics)
            .into_iter()
            .map(|(code, message)| (code.map(str::to_owned), message))
            .collect();
        found.sort();
        found
    };
    assert_eq!(single(&library, "scratch.emel"), []);
    for file in ["option.emel", "prelude.emel"] {
        let bundled = single(&Library::default(), file);
        assert!(!bundled.is_empty(), "{file}");
        assert_eq!(single(&library, file), bundled, "{file}");
    }
}
