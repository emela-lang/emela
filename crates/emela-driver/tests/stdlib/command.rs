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

fn write_program(path: &Path, contents: impl AsRef<[u8]>) {
    std::fs::write(path, contents).unwrap();
    set_mode(path, 0o755);
}

fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// An ELF executable for `machine` with `headers` empty program headers, and with `text` after them.
fn elf(machine: u16, headers: u16, text: &str) -> Vec<u8> {
    let mut elf = vec![0; 64 + 56 * usize::from(headers)];
    elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    // e_type, e_machine, e_phoff, e_phentsize and e_phnum.
    for (at, value) in [(16, 2), (18, machine), (32, 64), (54, 56), (56, headers)] {
        elf[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }
    elf.extend_from_slice(text.as_bytes());
    elf
}

/// Files that may be executed and whose format the system does not know, in `dir`. The host of JS may
/// give such a file to a shell, which would then write `a shell ran it`.
fn write_unknown_formats(dir: &Path) {
    let runs = "echo a shell ran it\n";
    write_program(&dir.join("text"), runs);
    write_program(&dir.join("empty"), "");
    write_program(&dir.join("no-interpreter"), format!("#!\n{runs}"));
    write_program(&dir.join("blank-interpreter"), format!("#! \t\n{runs}"));
    write_program(
        &dir.join("long-interpreter"),
        format!("#!/{}\n{runs}", "a".repeat(600)),
    );
    write_program(&dir.join("text-with-zero"), format!("{runs}#\0\n"));
    write_program(
        &dir.join("bad-elf"),
        format!("\x7fELF\x02\x01\x01\0;{runs}"),
    );
    // For a machine that does not exist.
    write_program(&dir.join("other-elf"), elf(0xfff0, 1, ""));
    // For this machine, with more program headers than the system takes.
    let machine = if cfg!(target_arch = "x86_64") {
        62
    } else {
        183
    };
    let many = elf(machine, 1200, &format!("\n{runs}"));
    write_program(&dir.join("many-headers"), many);
    // The interpreter is itself such a file.
    for name in ["text", "other-elf", "many-headers"] {
        let interpreter = dir.join(name);
        write_program(
            &dir.join(format!("by-{name}")),
            format!("#!{}\n{runs}", interpreter.display()),
        );
    }
    let unreadable = dir.join("unreadable");
    write_program(&unreadable, runs);
    set_mode(&unreadable, 0o111);
    write_program(
        &dir.join("by-unreadable"),
        format!("#!{}\n{runs}", unreadable.display()),
    );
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
    write_unknown_formats(&sub);
    write_program(&sub.join("lost"), "#!/no/such/interpreter\n");
    // `env` turns into `sh`, which is not the shell of the host.
    write_program(&sub.join("by-env"), "#! /usr/bin/env sh\necho env\n");
    // An executable that cannot be read runs. (macOS may refuse a copy of a program of the system.)
    let secret = sub.join("secret");
    if cfg!(target_os = "linux") {
        std::fs::copy("/bin/true", &secret).unwrap();
        set_mode(&secret, 0o111);
    } else {
        write_program(&secret, "#!/bin/sh\n");
    }
    // Neither does an interpreter have to be readable. It gets its argument, the path of the script
    // and the arguments. (The system of macOS does not run a script by another one.)
    let shell = sub.join("shell");
    let by_secret = if cfg!(target_os = "linux") {
        std::fs::copy("/bin/sh", &shell).unwrap();
        set_mode(&shell, 0o111);
        shell.display().to_string()
    } else {
        "/bin/sh".to_owned()
    };
    write_program(
        &sub.join("by-secret"),
        format!("#! {by_secret} -e \ncase $- in *e*) echo \"$0|$*\";; esac\n"),
    );
    // `pwd -P` prints the path without symbolic links (`/var` on macOS is one).
    let real = root.canonicalize().unwrap();
    let main = include_str!("command/system_command.emel")
        .replace("__ROOT__", real.to_str().expect("a UTF-8 path"));
    let result = failures_on("system-command", &main, target);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(result, [], "{target}");
}
