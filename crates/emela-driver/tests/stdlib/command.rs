//! The bundled `Std.Command` through the `emela test` path. The test sources are the `.emel` files
//! in `command/`, and every test function must pass, on JS and on C (when cc starts; the C runtime
//! with its leak check). The expected results are written in the sources, so the two targets give
//! the same ones. The programs started are those of a POSIX system.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

use emela_driver::Target;

use super::{c_backend, failures, failures_on, temp_dir};

fn system_command_on(target: Target) {
    let root = temp_dir(&format!("system-command-{target}"));
    let sub = root.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(root.join("plain"), "echo plain\n").unwrap();
    let hello = sub.join("hello");
    std::fs::write(&hello, "#!/bin/sh\necho hello\n").unwrap();
    std::fs::set_permissions(&hello, std::fs::Permissions::from_mode(0o755)).unwrap();
    // `pwd -P` prints the path without symbolic links (`/var` on macOS is one).
    let real = root.canonicalize().unwrap();
    let main = include_str!("command/system_command.emel")
        .replace("__ROOT__", real.to_str().expect("a UTF-8 path"));
    let result = failures_on("system-command", &main, target);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(result, []);
}

#[test]
fn system_command_on_js() {
    system_command_on(Target::Js);
}

#[test]
fn system_command_on_c() {
    if c_backend().is_some() {
        system_command_on(Target::Native);
    }
}

#[test]
fn test_command_follows_the_rules() {
    let main = include_str!("command/test_command.emel");
    assert_eq!(failures("test-command", main), []);
}
