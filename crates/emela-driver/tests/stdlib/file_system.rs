//! The bundled `Std.FileSystem` and `Std.Path` (spec 15.2) through the `emela test` path. The test
//! sources are the `.emel` files in `file_system/`, and every test function must pass.
//!
//! Each check is a test per target, declared with [`on_targets`]: `::js` and `::native`. JS always
//! runs; native runs when cc starts (the C runtime with its leak check). The run on Bun in
//! `.github/workflows/ci-rust.yml` leaves out `stdlib::file_system::.*::native$`, which start no
//! JS host.

use emela_driver::Target;

use super::{c_backend, failures, failures_on, on_targets, temp_dir};

on_targets!(test_file_system_follows_the_rules, js, native);

fn test_file_system_follows_the_rules(target: Target) {
    let main = include_str!("file_system/test_file_system.emel");
    if let Some(found) = failures("test-fs", main, target) {
        assert_eq!(found, [], "{target}");
    }
}

on_targets!(system_file_system_on_a_temporary_directory, js, native);

fn system_file_system_on_a_temporary_directory(target: Target) {
    if target == Target::Native && c_backend().is_none() {
        return;
    }
    // A fresh directory per target: the tests write into it.
    let root = temp_dir(&format!("system-fs-{target}"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("invalid.bin"), [0x66, 0xff, 0x6f]).unwrap();
    std::fs::write(root.join("bom.txt"), "\u{feff}x").unwrap();
    // Use `/` separators (Std.Path only handles `/`).
    let root_str = root.to_string_lossy().replace('\\', "/");
    let main = include_str!("file_system/system_file_system.emel").replace("__ROOT__", &root_str);
    let result = failures_on("system-fs", &main, target);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(result, [], "{target}");
}

/// `create_directory` on a link is NotADirectory on every host (#1412): a dangling or
/// looping link does not report EEXIST to a recursive `mkdir`.
#[cfg(unix)]
#[test]
fn create_directory_on_links_is_not_a_directory() {
    use std::os::unix::fs::symlink;

    for target in [Target::Js, Target::Native] {
        if target == Target::Native && c_backend().is_none() {
            continue;
        }
        let root = temp_dir(&format!("system-fs-links-{target}"));
        std::fs::create_dir_all(&root).unwrap();
        symlink("nowhere", root.join("dangling")).unwrap();
        symlink("loop", root.join("loop")).unwrap();
        let root_str = root.to_string_lossy().replace('\\', "/");
        let main = r#"
import Std.FileSystem.{FileSystem, SystemFileSystem, NotADirectory, FileNotFound}
import Std.Path

const ROOT: String = "__ROOT__"

fn at(name: String) -> String {
  Path.join(ROOT, name)
}

fn outcome[E](body: fn() -> () fails E uses { FileSystem }) -> String fails E uses { FileSystem } {
  {
    body()
    "ok"
  } escape {
    NotADirectory(..) -> "NotADirectory"
    FileNotFound(..)  -> "FileNotFound"
  }
}

@test
fn links() {
  with SystemFileSystem {
    fs <- FileSystem
    assert outcome(|| fs.create_directory(at("dangling"))) == "NotADirectory"
    assert outcome(|| fs.create_directory(at("loop"))) == "NotADirectory"
  }
}

fn main() {}
"#
        .replace("__ROOT__", &root_str);
        let result = failures_on("system-fs-links", &main, target);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(result, [], "{target}");
    }
}

on_targets!(path_functions, js, native);

fn path_functions(target: Target) {
    let main = include_str!("file_system/path.emel");
    if let Some(found) = failures("path", main, target) {
        assert_eq!(found, [], "{target}");
    }
}
