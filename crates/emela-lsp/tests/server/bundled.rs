//! Go to the definitions in the bundled core and std (`[lsp.navigation]`,
//! `[lsp.bundled-source]`).

use std::path::{Path, PathBuf};

use emela_driver::{Library, MemoryFiles, OsFs, Typecheck};
use lsp_types::notification::{Notification as _, PublishDiagnostics};
use lsp_types::request::{GotoTypeDefinition, Request as _};
use lsp_types::{self as lsp, Uri};

use super::Client;

/// The version the tests give the server, as `emela --version` would print it.
const VERSION: &str = "0.0.0+test";

const MAIN: &str = "/app/main.emel";

const SRC: &str = "import Std.Console.{Console, SystemConsole}

fn main() {
  with SystemConsole {
    console <- Console
    console.print_line(\"hi\")
    List.map([1], |x| x)
  }
}
";

/// The sources under `crates/emela-core/lib/`, as (path relative to it, text): what the server
/// is to write.
fn lib_sources() -> Vec<(String, String)> {
    let lib = Path::new(env!("CARGO_MANIFEST_DIR")).join("../emela-core/lib");
    let mut out = tree(&lib)
        .into_iter()
        .filter(|(path, _)| path.ends_with(".emel"))
        .collect::<Vec<_>>();
    out.sort();
    out
}

/// Every file under `dir`, as (`/`-separated path relative to it, text), sorted.
fn tree(dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let rel = path.strip_prefix(dir).unwrap().to_string_lossy();
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                out.push((rel.replace('\\', "/"), text));
            }
        }
    }
    out.sort();
    out
}

/// A temporary directory standing for `~/.emela/bundled/`. Its contents are made writable
/// again before it is removed.
struct Root(tempfile::TempDir);

impl Root {
    fn new() -> Root {
        Root(tempfile::tempdir().unwrap())
    }

    fn path(&self) -> PathBuf {
        self.0.path().join("bundled")
    }

    fn copies(&self) -> PathBuf {
        self.path().join(VERSION)
    }

    fn copy(&self, rel: &str) -> String {
        uri_path(&self.copies().join(rel))
    }
}

/// The URI path component (after `file://`) of an OS path, as `super::uri` expects.
fn uri_path(path: &Path) -> String {
    emela_lsp::path_to_uri(path)
        .unwrap()
        .as_str()
        .strip_prefix("file://")
        .unwrap()
        .to_owned()
}

impl Drop for Root {
    fn drop(&mut self) {
        make_writable(self.0.path());
    }
}

fn make_writable(path: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_symlink() {
        return;
    }
    let mut perms = meta.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(if meta.is_dir() { 0o755 } else { 0o644 });
    }
    #[cfg(not(unix))]
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    let _ = std::fs::set_permissions(path, perms);
    if meta.is_dir()
        && let Ok(entries) = std::fs::read_dir(path)
    {
        for entry in entries.flatten() {
            make_writable(&entry.path());
        }
    }
}

fn start(root: &Root, files: &[(&str, &str)]) -> Client {
    Client::initialize_bundled(
        files,
        None,
        Some(emela_lsp::Bundled::new(root.path(), VERSION)),
        Typecheck::default,
    )
}

/// The (line, column) of the first occurrence of `needle` in `text`, plus `skip` columns.
fn find(text: &str, needle: &str, skip: u32) -> (u32, u32) {
    let at = text.find(needle).unwrap_or_else(|| panic!("no `{needle}`"));
    let line = text[..at].matches('\n').count() as u32;
    let column = (at - text[..at].rfind('\n').map_or(0, |i| i + 1)) as u32;
    (line, column + skip)
}

/// The location of the name `name`, found as `before` followed by it, in the copy `rel`.
fn name_in(root: &Root, rel: &str, before: &str, name: &str) -> Option<lsp::Location> {
    let text = std::fs::read_to_string(root.copies().join(rel))
        .or_else(|_| std::fs::read_to_string(lib_path(rel)))
        .unwrap();
    let (line, column) = find(&text, &format!("{before}{name}"), before.len() as u32);
    copy_location(
        root,
        rel,
        (line, column),
        (line, column + name.len() as u32),
    )
}

/// A location in a copy, with its URI spelled as the server spells it (`+` escaped).
fn copy_location(
    root: &Root,
    rel: &str,
    start: (u32, u32),
    end: (u32, u32),
) -> Option<lsp::Location> {
    Some(lsp::Location {
        uri: emela_lsp::path_to_uri(&root.copies().join(rel)).unwrap(),
        range: super::range(start, end),
    })
}

fn lib_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../emela-core/lib")
        .join(rel)
}

fn lib_text(rel: &str) -> String {
    std::fs::read_to_string(lib_path(rel)).unwrap()
}

fn type_definition(
    client: &mut Client,
    path: &str,
    line: u32,
    character: u32,
) -> Option<lsp::Location> {
    let id = client.request(
        GotoTypeDefinition::METHOD,
        Client::position(path, line, character),
    );
    serde_json::from_value(client.response(&id).response_result.unwrap()).unwrap()
}

fn is_under(uri: &Uri, dir: &Path) -> bool {
    emela_lsp::uri_to_path(uri).is_some_and(|path| path.starts_with(dir))
}

/// `[lsp.navigation]`: a definition in the bundled std or core is a location in its copy, under
/// `<root>/<version>/` at the path of its module (`[lsp.bundled-source]`).
#[test]
fn definition_goes_to_the_copy_of_the_bundled_source() {
    let root = Root::new();
    let mut client = start(&root, &[(MAIN, SRC)]);
    let console = "std/console.emel";
    let (line, column) = find(SRC, "SystemConsole {", 0);
    assert_eq!(
        client.definition(MAIN, line, column + 2),
        name_in(&root, console, "pub handler ", "SystemConsole")
    );
    let (line, column) = find(SRC, "<- Console", 3);
    assert_eq!(
        client.definition(MAIN, line, column + 2),
        name_in(&root, console, "pub effect ", "Console")
    );
    let (line, column) = find(SRC, "print_line", 0);
    assert_eq!(
        client.definition(MAIN, line, column + 2),
        name_in(&root, console, "  fn ", "print_line")
    );
    // Core modules are under `core/`.
    let (line, column) = find(SRC, "map(", 0);
    assert_eq!(
        client.definition(MAIN, line, column + 1),
        name_in(&root, "core/list.emel", "pub fn ", "map")
    );
    // A module is the start of its file.
    let (line, column) = find(SRC, "Console.{", 0);
    assert_eq!(
        client.definition(MAIN, line, column + 1),
        copy_location(&root, console, (0, 0), (0, 0))
    );
    client.shutdown();
}

/// `[lsp.bundled-source]`: the first jump writes the whole of core and std, each file as it is
/// bundled, and nothing else: no `.mjs` or `.c`, no temporary directory left beside it.
#[test]
fn the_whole_of_core_and_std_is_written() {
    let root = Root::new();
    let mut client = start(&root, &[(MAIN, SRC)]);
    assert!(!root.path().exists(), "written before any jump");
    let (line, column) = find(SRC, "map(", 0);
    assert!(client.definition(MAIN, line, column + 1).is_some());
    assert_eq!(tree(&root.copies()), lib_sources());
    let entries: Vec<_> = std::fs::read_dir(root.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(entries, [VERSION]);
    client.shutdown();
}

/// `[lsp.bundled-source]`: files 0444, directories 0555.
#[cfg(unix)]
#[test]
fn the_copies_are_read_only() {
    use std::os::unix::fs::PermissionsExt;
    let root = Root::new();
    let mut client = start(&root, &[(MAIN, SRC)]);
    let (line, column) = find(SRC, "map(", 0);
    assert!(client.definition(MAIN, line, column + 1).is_some());
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    for dir in [
        root.copies(),
        root.copies().join("std"),
        root.copies().join("std/http"),
    ] {
        assert_eq!(mode(&dir), 0o555, "{}", dir.display());
    }
    for (rel, _) in lib_sources() {
        assert_eq!(mode(&root.copies().join(&rel)), 0o444, "{rel}");
    }
    client.shutdown();
}

/// `[lsp.bundled-source]`: a directory that differs from the bundled sources (a changed file, a
/// file too many) is replaced as a whole. Directories of other versions are not removed.
#[test]
fn a_directory_that_differs_is_written_again() {
    let root = Root::new();
    // The directory of an older version is left as it is.
    let old = root.path().join("0.0.0+old");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("stale.emel"), "").unwrap();
    std::fs::create_dir_all(root.copies().join("std")).unwrap();
    std::fs::write(root.copies().join("std/console.emel"), "# stale\n").unwrap();
    std::fs::write(root.copies().join("extra.emel"), "").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in [
            root.copies().join("std/console.emel"),
            root.copies().join("extra.emel"),
        ] {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
        }
        for dir in [root.copies().join("std"), root.copies()] {
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        }
    }
    let mut client = start(&root, &[(MAIN, SRC)]);
    let (line, column) = find(SRC, "SystemConsole {", 0);
    assert_eq!(
        client.definition(MAIN, line, column + 2),
        name_in(&root, "std/console.emel", "pub handler ", "SystemConsole")
    );
    assert_eq!(tree(&root.copies()), lib_sources());
    let mut entries: Vec<_> = std::fs::read_dir(root.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    entries.sort();
    assert_eq!(entries, ["0.0.0+old", VERSION]);
    assert_eq!(tree(&old), [("stale.emel".to_owned(), String::new())]);
    client.shutdown();
}

/// `[lsp.bundled-source]`: a symlink in the place of the directory, or in it, is replaced by the
/// copies. What it points to is not of the server, and stays as it is.
#[cfg(unix)]
#[test]
fn what_a_symlink_points_to_is_not_removed() {
    for link in [VERSION.to_owned(), format!("{VERSION}/std")] {
        let root = Root::new();
        let mine = root.0.path().join("mine");
        std::fs::create_dir_all(mine.join("std")).unwrap();
        std::fs::write(mine.join("std/console.emel"), "# mine\n").unwrap();
        let link = root.path().join(link);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&mine, &link).unwrap();
        let mut client = start(&root, &[(MAIN, SRC)]);
        let (line, column) = find(SRC, "map(", 0);
        assert!(client.definition(MAIN, line, column + 1).is_some());
        assert_eq!(tree(&root.copies()), lib_sources());
        assert_eq!(
            tree(&mine),
            [("std/console.emel".to_owned(), "# mine\n".to_owned())],
            "{}",
            link.display()
        );
        client.shutdown();
    }
}

/// `[lsp.bundled-source]`: when the directory cannot be written, the request returns `null`, and
/// the next request that needs the copies tries again.
#[test]
fn a_directory_that_cannot_be_written_is_tried_again() {
    let root = Root::new();
    // A file where the directory of copies would go.
    std::fs::write(root.path(), "").unwrap();
    let mut client = start(&root, &[(MAIN, SRC)]);
    let (line, column) = find(SRC, "map(", 0);
    assert_eq!(client.definition(MAIN, line, column + 1), None);
    assert_eq!(client.definition(MAIN, line, column + 1), None);
    // A definition in the program itself does not need the copies.
    let (local, at) = find(SRC, "|x| x", 5);
    assert_eq!(
        client.definition(MAIN, local, at),
        super::location(MAIN, (local, at - 4), (local, at - 3))
    );
    std::fs::remove_file(root.path()).unwrap();
    assert_eq!(
        client.definition(MAIN, line, column + 1),
        name_in(&root, "core/list.emel", "pub fn ", "map")
    );
    client.shutdown();
}

/// `[lsp.bundled-source]`: without a directory for the copies (the compiler for the browser),
/// a definition in the bundled core is `null`.
#[test]
fn without_a_directory_the_bundled_definitions_are_null() {
    let mut client = Client::initialize(&[(MAIN, SRC)], None, Typecheck::default);
    let (line, column) = find(SRC, "map(", 0);
    assert_eq!(client.definition(MAIN, line, column + 1), None);
    client.shutdown();
}

/// `[lsp.navigation]`: typeDefinition of a capability value goes to its effect, and of a value
/// of a bundled type to the type, in the copies.
#[test]
fn type_definition_goes_to_the_copy() {
    let root = Root::new();
    let src = "import Std.Console.{Console, SystemConsole}

fn main() {
  with SystemConsole {
    console <- Console
    console.print_line(\"hi\")
  }
  found = Some(1)
  found
}
";
    let mut client = start(&root, &[(MAIN, src)]);
    let (line, column) = find(src, "console.print_line", 2);
    assert_eq!(
        type_definition(&mut client, MAIN, line, column),
        name_in(&root, "std/console.emel", "pub effect ", "Console")
    );
    let (line, column) = find(src, "  found\n", 4);
    assert_eq!(
        type_definition(&mut client, MAIN, line, column),
        name_in(&root, "core/prelude.emel", "pub enum ", "Option")
    );
    client.shutdown();
}

/// `[lsp.bundled-source]`: an opened copy is the bundled module its path names. Its contents
/// are not read, it is not checked and gets no diagnostics, and definition, typeDefinition and
/// hover answer from the bundled module, so a jump goes on into the other copies. `didChange`
/// is ignored.
#[test]
fn an_opened_copy_answers_from_the_bundled_module() {
    let root = Root::new();
    let mut client = start(&root, &[(MAIN, SRC)]);
    let (line, column) = find(SRC, "SystemConsole {", 0);
    let handler = client.definition(MAIN, line, column + 2).unwrap();
    let console = root.copy("std/console.emel");
    assert_eq!(
        emela_lsp::uri_to_path(&handler.uri),
        Some(root.copies().join("std/console.emel"))
    );
    // The editor's buffer is not read: the server answers from the module in the binary.
    client.open(&console, 1, "");
    let text = lib_text("std/console.emel");
    // From the handler to the effect it implements.
    let (line, column) = find(&text, "SystemConsole: Console", 15);
    assert_eq!(
        client.definition(&console, line, column + 1),
        name_in(&root, "std/console.emel", "pub effect ", "Console")
    );
    // Into another copy.
    let (line, column) = find(&text, "Std.State.{State}", 11);
    assert_eq!(
        client.definition(&console, line, column + 1),
        name_in(&root, "std/state.emel", "pub effect ", "State")
    );
    let (line, column) = find(&text, "st.update", 0);
    assert_eq!(
        type_definition(&mut client, &console, line, column + 1),
        name_in(&root, "std/state.emel", "pub effect ", "State")
    );
    let (line, column) = find(&text, "pub effect Console", 11);
    let hover = client.hover(&console, line, column + 1).expect("hover");
    let lsp::HoverContents::Markup(markup) = hover.contents else {
        panic!("not markup: {hover:?}");
    };
    assert!(markup.value.contains("Console"), "{}", markup.value);
    // A change in the editor changes nothing.
    client.change(&console, 2, "fn broken( {\n");
    let (line, column) = find(&text, "SystemConsole: Console", 15);
    assert_eq!(
        client.definition(&console, line, column + 1),
        name_in(&root, "std/console.emel", "pub effect ", "Console")
    );
    // The copies are not in references, and references are not answered in a copy.
    let (line, column) = find(SRC, "map(", 0);
    let references = client.references(MAIN, line, column + 1, true).unwrap();
    assert!(
        references.iter().all(|(path, _)| path == MAIN),
        "{references:?}"
    );
    let (line, column) = find(&text, "fn print_line(text) {", 3);
    assert_eq!(client.references(&console, line, column, true), None);
    client.close(&console);
    let copies = root.copies();
    client.shutdown_with(|n| {
        assert_eq!(n.method, PublishDiagnostics::METHOD);
        let params: lsp::PublishDiagnosticsParams = serde_json::from_value(n.params).unwrap();
        assert!(!is_under(&params.uri, &copies), "{params:?}");
    });
}

/// `[lsp.bundled-source]`, `[lib.layers]`: the modules under `Rootstock` have their copies under
/// `rootstock/`, and a jump from a module of core that imports one goes there.
#[test]
fn definition_goes_into_the_copy_of_a_module_under_rootstock() {
    let root = Root::new();
    let mut client = start(&root, &[(MAIN, SRC)]);
    let (line, column) = find(SRC, "map(", 0);
    assert!(client.definition(MAIN, line, column + 1).is_some());
    let list = root.copy("core/list.emel");
    client.open(&list, 1, "");
    let text = lib_text("core/list.emel");
    let repr = "rootstock/repr.emel";
    let (line, column) = find(&text, "Repr.show_nested", 5);
    assert_eq!(
        client.definition(&list, line, column + 1),
        name_in(&root, repr, "pub fn ", "show_nested")
    );
    let (line, column) = find(&text, "import Rootstock.Repr", 17);
    assert_eq!(
        client.definition(&list, line, column + 1),
        copy_location(&root, repr, (0, 0), (0, 0))
    );
    // The opened copy of that module answers too.
    let copy = root.copy(repr);
    client.open(&copy, 1, "");
    let text = lib_text(repr);
    let (line, column) = find(&text, "show_nested[A", 0);
    let hover = client.hover(&copy, line, column + 1).expect("hover");
    let lsp::HoverContents::Markup(markup) = hover.contents else {
        panic!("not markup: {hover:?}");
    };
    assert!(markup.value.contains("show_nested"), "{}", markup.value);
    client.shutdown();
}

/// `[lsp.bundled-source]`: a document under the directory of another version gets no checks
/// and no answers.
#[test]
fn a_copy_of_another_version_gets_no_answers() {
    let root = Root::new();
    let other = root.path().join("0.0.1+other").join("std/console.emel");
    std::fs::create_dir_all(other.parent().unwrap()).unwrap();
    let text = lib_text("std/console.emel");
    std::fs::write(&other, &text).unwrap();
    let other = uri_path(&other);
    let mut client = start(&root, &[(MAIN, SRC)]);
    client.open(&other, 1, &text);
    let (line, column) = find(&text, "SystemConsole: Console", 15);
    assert_eq!(client.definition(&other, line, column + 1), None);
    assert_eq!(client.hover(&other, line, column + 1), None);
    let bundled = root.path();
    client.shutdown_with(|n| {
        let params: lsp::PublishDiagnosticsParams = serde_json::from_value(n.params).unwrap();
        assert!(!is_under(&params.uri, &bundled), "{params:?}");
    });
}

/// A server that reads core and std from `dir` (`[cmd.lib-dir]`), as `emela lsp` starts it.
fn start_in(dir: &Path, files: &[(&str, &str)]) -> Client {
    let library = Library::load(&OsFs, Some(dir)).unwrap();
    Client::initialize_with(
        MemoryFiles::new(files.iter().copied()),
        None,
        serde_json::json!({}),
        emela_lsp::Bundled::in_directory(&library),
        move || Typecheck::default().with_library(&library),
    )
}

/// A copy of the sources and host files of core and std, where `std/console.emel` starts with one
/// more line and `core/int.emel` has a type error.
fn changed_lib() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (rel, text) in tree(&lib_path("")) {
        let text = match rel.as_str() {
            "std/console.emel" => format!("# One more line.\n{text}"),
            "core/int.emel" => format!("{text}\nfn broken() -> Int {{ \"x\" }}\n"),
            _ => text,
        };
        let path = dir.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

/// The location of `name` after `before` in the file `rel` of `dir`.
fn name_in_dir(dir: &Path, rel: &str, before: &str, name: &str) -> Option<lsp::Location> {
    let text = std::fs::read_to_string(dir.join(rel)).unwrap();
    let (line, column) = find(&text, &format!("{before}{name}"), before.len() as u32);
    Some(lsp::Location {
        uri: emela_lsp::path_to_uri(&dir.join(rel)).unwrap(),
        range: super::range((line, column), (line, column + name.len() as u32)),
    })
}

/// `[lsp.bundled-source]`: with `EMELA_LIB_DIR`, the locations in core and std are the files of
/// the directory. An opened one is the bundled module: it answers as a copy does, `didChange` is
/// ignored, and no diagnostics are published for it, though it has an error. The files are read
/// when the server starts, and the directory is not written.
#[test]
fn definitions_go_to_the_directory_of_core_and_std() {
    let lib = changed_lib();
    let dir = lib.path().to_path_buf();
    let before = tree(&dir);
    let mut client = start_in(&dir, &[(MAIN, SRC)]);
    let (line, column) = find(SRC, "SystemConsole {", 0);
    let console_rel = "std/console.emel";
    assert_eq!(
        client.definition(MAIN, line, column + 2),
        name_in_dir(&dir, console_rel, "pub handler ", "SystemConsole")
    );
    let (line, column) = find(SRC, "map(", 0);
    assert_eq!(
        client.definition(MAIN, line, column + 1),
        name_in_dir(&dir, "core/list.emel", "pub fn ", "map")
    );
    assert_eq!(tree(&dir), before);

    let console = uri_path(&dir.join(console_rel));
    let text = std::fs::read_to_string(dir.join(console_rel)).unwrap();
    client.open(&console, 1, "");
    client.change(&console, 2, "fn broken( {\n");
    let effect = name_in_dir(&dir, console_rel, "pub effect ", "Console");
    let (line, column) = find(&text, "SystemConsole: Console", 15);
    assert_eq!(client.definition(&console, line, column + 1), effect);
    assert!(client.hover(&console, line, column + 1).is_some());
    // A change on disk waits for the next start.
    std::fs::write(dir.join(console_rel), "").unwrap();
    client.save(&console);
    assert_eq!(client.definition(&console, line, column + 1), effect);
    // The warning in `MAIN` (the unused value of `List.map`) shows that the analysis, which also
    // finds the error in `core/int.emel`, was published. Without waiting for it, `shutdown` can
    // come before the analysis. One analysis publishes all its files before the server answers.
    client.open(MAIN, 1, SRC);
    let published = client.diagnostics();
    assert_eq!(published.uri, super::uri(MAIN), "{published:?}");
    assert_eq!(super::codes(&published), ["W3001"], "{published:?}");
    client.shutdown_with(|n| {
        let params: lsp::PublishDiagnosticsParams = serde_json::from_value(n.params).unwrap();
        assert!(!is_under(&params.uri, &dir), "{params:?}");
    });
}

/// `[cmd.lib-dir]`: another file in the directory is no bundled module, so it is checked as any
/// other document.
#[test]
fn another_file_in_the_directory_is_a_document() {
    let lib = changed_lib();
    let client = start_in(lib.path(), &[(MAIN, SRC)]);
    let path = uri_path(&lib.path().join("std/scratch.emel"));
    client.open(&path, 1, "fn broken() -> Int { \"x\" }\n");
    let published = client.diagnostics();
    // `core/int.emel` has an error with the same code.
    assert_eq!(published.uri, super::uri(&path), "{published:?}");
    assert_eq!(super::codes(&published), ["E3001"], "{published:?}");
    client.shutdown();
}
