//! What `Std.Command` leaves behind when a signal ends the process: nothing (`SystemCommand` stops
//! the programs first). On macOS and Linux, with the JS host and as an executable.
#![cfg(unix)]

use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Runs a program that leaves another one in its group, then would write `went-on`.
const MAIN: &str = r#"import Std.Command.{Command}
import Std.FileSystem.{FileSystem}
import Std.Process.{Process}

fn main() {
  with Process {
    cmd <- Command
    fs <- FileSystem
    _ = cmd.run(Command.new("sh", ["-c", "sleep 60 & echo $$ $! > pids; wait"]))
    fs.write_text("went-on", "")
  }
}
"#;

fn wait_for<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "no {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Whether the process runs. One that has ended and was not collected does not.
fn runs(pid: &str) -> bool {
    let ps = Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    let stat = String::from_utf8(ps.stdout).unwrap();
    !matches!(stat.trim().chars().next(), None | Some('Z'))
}

fn ended_by(signal: (&str, i32), dir: &Path, mut start: Command) {
    let (name, number) = signal;
    for file in ["pids", "went-on"] {
        let _ = std::fs::remove_file(dir.join(file));
    }
    let mut process: Child = start
        .current_dir(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let pids = wait_for("pids", || {
        let text = std::fs::read_to_string(dir.join("pids")).ok()?;
        text.ends_with('\n').then_some(text)
    });
    let kill = Command::new("kill")
        .args(["-s", name, &process.id().to_string()])
        .status()
        .unwrap();
    assert!(kill.success());
    let status = wait_for("end of the process", || process.try_wait().unwrap());
    assert_eq!(status.signal(), Some(number), "{name}");
    let left: Vec<&str> = pids.split_whitespace().filter(|pid| runs(pid)).collect();
    assert!(left.is_empty(), "{name} left {left:?}");
    assert!(!dir.join("went-on").exists(), "{name}: the program went on");
}

#[test]
fn a_signal_stops_the_programs_first() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("main.emel");
    std::fs::write(&source, MAIN).unwrap();
    for target in ["js", "native"] {
        let built = Command::new(env!("CARGO_BIN_EXE_emela"))
            .args([
                "build",
                "main.emel",
                "--target",
                target,
                "--out-dir",
                target,
            ])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        for signal in [("INT", 2), ("TERM", 15), ("HUP", 1)] {
            let mut start = if target == "js" {
                let mut node = Command::new("node");
                node.arg(dir.path().join("js/main.mjs"));
                node
            } else {
                Command::new(dir.path().join("native/main"))
            };
            start.stdin(Stdio::null());
            ended_by(signal, dir.path(), start);
        }
    }
}
