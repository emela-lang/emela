//! `SystemCommand` of the bundled `Std.Command` (`[api.std.command]`) through the `emela test` path.
//! The test source is `command/system_command.emel`, and every test function must pass, on JS and on
//! C (when cc starts; the C runtime with its leak check). The expected results are written in the
//! source, so the two targets give the same ones. The programs started are those of a POSIX system.
//!
//! What needs a process around the program (signals, inherited descriptors, a host that cannot run
//! programs) is in `crates/emela-cli/tests/process/command.rs`, and `TestCommand` and the functions of
//! the module, which run on every target, in
//! `crates/emela-codegen-c/tests/programs/std_command_test.emel`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use emela_driver::Target;

use super::{c_backend, failures_on, on_targets, temp_dir};

fn write_program(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

on_targets!(system_command, js, native);

fn system_command(target: Target) {
    if target == Target::Native && c_backend().is_none() {
        return;
    }
    let root = temp_dir(&format!("system-command-{target}"));
    // On PATH, `early` comes before `sub` in the tests: neither of its entries is a program.
    let (early, sub) = (root.join("early"), root.join("sub"));
    std::fs::create_dir_all(early.join("hello")).unwrap();
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(early.join("again"), "#!/bin/sh\necho wrong\n").unwrap();
    write_program(&sub.join("hello"), "#!/bin/sh\necho hello\n");
    write_program(&sub.join("again"), "#!/bin/sh\necho again\n");
    // Files that may be executed and that the system cannot start.
    write_program(&sub.join("text"), "echo a shell ran it\n");
    write_program(&sub.join("empty"), "");
    write_program(&sub.join("lost"), "#!/no/such/interpreter\n");
    // `pwd -P` prints the path without symbolic links (`/var` on macOS is one).
    let real = root.canonicalize().unwrap();
    let main = include_str!("command/system_command.emel")
        .replace("__ROOT__", real.to_str().expect("a UTF-8 path"));
    let result = failures_on("system-command", &main, target);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(result, [], "{target}");
}
