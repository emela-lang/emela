//! What `SystemCommand` (`[api.std.command]`) does with the process around it: the signals that end
//! this process, its standard input, the descriptors it has and the ones it uses, and a host that
//! cannot run programs. The rest is in `crates/emela-driver/tests/stdlib/command.rs`.

use std::os::unix::process::ExitStatusExt;
use std::path::Path;

use super::*;

/// The time a test waits for something that happens at once.
const LIMIT: Duration = Duration::from_secs(60);

/// The program built for `target`, in its project.
fn built(name: &str, main: &str, target: &str) -> Project {
    let project = Project::new(name, main);
    let out = project.run(&["build", "--target", target], b"");
    assert!(out.status.success(), "{target}: {}", text(&out.stderr));
    project
}

/// `program`, started by `sh` after `before`, a command of the shell.
fn after(before: &str, program: &Command) -> Command {
    let mut command = Command::new("sh");
    command
        .args(["-c", &format!("{before}; exec \"$0\" \"$@\"")])
        .arg(program.get_program())
        .args(program.get_args());
    if let Some(dir) = program.get_current_dir() {
        command.current_dir(dir);
    }
    command
}

fn poll<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(start.elapsed() < LIMIT, "no {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Whether the process runs. One that has ended and was not collected does not.
fn runs(pid: &str) -> bool {
    let ps = Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    !matches!(text(&ps.stdout).trim().chars().next(), None | Some('Z'))
}

/// Starts `command`, waits until its program has written `pids`, and sends the signal `name`.
/// Then makes the file `sent`. Returns how the process ended and the processes of `pids`.
fn signalled(project: &Project, mut command: Command, name: &str) -> (Output, Vec<String>) {
    for file in ["pids", "went-on", "sent"] {
        let _ = std::fs::remove_file(project.dir.join(file));
    }
    let process = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut started = Started {
        process: Some(process),
        dir: &project.dir,
    };
    let process = started.process.as_mut().unwrap();
    let pids = poll("pids", || {
        std::fs::read_to_string(project.dir.join("pids"))
            .ok()
            .filter(|t| t.ends_with('\n'))
    });
    let kill = Command::new("kill")
        .args(["-s", name, &process.id().to_string()])
        .status()
        .unwrap();
    assert!(kill.success());
    std::fs::write(project.dir.join("sent"), "").unwrap();
    poll("end of the process", || process.try_wait().unwrap());
    let pids = pids.split_whitespace().map(str::to_owned).collect();
    let process = started.process.take().unwrap();
    (process.wait_with_output().unwrap(), pids)
}

/// The process of a test, which is ended with the programs that it runs when the test fails.
struct Started<'a> {
    process: Option<std::process::Child>,
    /// Where the programs write their ids, each the leader of a group.
    dir: &'a Path,
}

impl Drop for Started<'_> {
    fn drop(&mut self) {
        let Some(process) = &mut self.process else {
            return;
        };
        let _ = process.kill();
        let _ = process.wait();
        for file in ["pids.tmp", "pids"] {
            let pids = std::fs::read_to_string(self.dir.join(file)).unwrap_or_default();
            for group in pids.lines().filter_map(|l| l.split_whitespace().next()) {
                let _ = Command::new("kill")
                    .args(["-s", "KILL", "--", &format!("-{group}")])
                    .stderr(Stdio::null())
                    .status();
            }
        }
    }
}

/// Two programs at once, each with one that it has started, and what would come after them.
/// `__TRAP__` is run by the shells first.
const WAITS: &str = r#"import Std.Command.{Command}
import Std.FileSystem.{FileSystem}
import Std.Process.{Process}
import Std.Task

fn main() {
  with Process() {
    cmd <- Command
    script = "__TRAP__ sleep 100 & echo $$ $! >> pids.tmp; [ $(wc -l < pids.tmp) -lt 2 ] || mv pids.tmp pids; while :; do wait; done"
    Task.map(["a", "b"], |_| cmd.run(Command.new("sh", ["-c", script])))
    fs <- FileSystem
    fs.write_text("went-on", "")
  }
}
"#;

fn a_signal_stops(target: &str, name: &str, trap: &str) {
    let project = built(name, &WAITS.replace("__TRAP__", trap), target);
    for (signal, number) in [("INT", 2), ("TERM", 15), ("HUP", 1)] {
        let command = project.built_command(target, &[]);
        let (out, pids) = signalled(&project, command, signal);
        assert_eq!(
            out.status.signal(),
            Some(number),
            "{target}, {signal}: {}",
            text(&out.stderr)
        );
        assert_eq!(pids.len(), 4, "{pids:?}");
        let left: Vec<_> = pids.iter().filter(|pid| runs(pid)).collect();
        assert!(left.is_empty(), "{target}: {signal} left {left:?}");
        assert!(
            !project.dir.join("went-on").exists(),
            "{target}: the program went on after {signal}"
        );
    }
}

on_targets!(a_signal_stops_the_programs_first, js, native);

fn a_signal_stops_the_programs_first(target: &str) {
    a_signal_stops(target, "command-signal", "");
}

on_targets!(a_signal_kills_what_ignores_sigterm, js, native);

fn a_signal_kills_what_ignores_sigterm(target: &str) {
    a_signal_stops(target, "command-signal-trap", "trap '' TERM;");
}

on_targets!(a_signal_that_is_ignored_stops_nothing, native);

/// As under nohup. Not on JS: Node.js gives every signal its default action when it starts.
fn a_signal_that_is_ignored_stops_nothing(target: &str) {
    let main = r#"import Std.Command.{Command}
import Std.Process.{Process, Stdout}

fn main() {
  with Process() {
    cmd <- Command
    stdout <- Stdout
    script = "echo $$ > pids.tmp; mv pids.tmp pids; while ! [ -e sent ]; do sleep 0.01; done; echo whole"
    stdout.print(inspect(cmd.run(Command.new("sh", ["-c", script])).success()))
  }
}
"#;
    let project = built("command-ignored", main, target);
    let command = after("trap '' HUP", &project.built_command(target, &[]));
    let (out, _) = signalled(&project, command, "HUP");
    assert_eq!(
        (out.status.code(), text(&out.stdout)),
        (Some(0), "True".to_owned())
    );
}

on_targets!(the_standard_input_is_not_given_to_the_program, js, native);

fn the_standard_input_is_not_given_to_the_program(target: &str) {
    let main = r#"import Std.Command.{Command}
import Std.Process.{Process, Stdin, Stdout}

fn main() {
  with Process() {
    cmd <- Command
    stdin <- Stdin
    stdout <- Stdout
    stdout.print_line(inspect(cmd.run(Command.new("cat", [])).stdout))
    stdout.print_line(inspect(stdin.read_line()))
  }
}
"#;
    let project = Project::new("command-stdin", main);
    let out = project.run(&["run", "--target", target], b"mine\n");
    assert_eq!(
        text(&out.stdout),
        "Bytes.hex(\"\")\nSome(\"mine\")\n",
        "{target}: {}",
        text(&out.stderr)
    );
}

on_targets!(
    a_descriptor_of_the_parent_does_not_reach_the_program,
    js,
    native
);

/// This process gets the descriptor 7 without close-on-exec, and does not hand it on.
fn a_descriptor_of_the_parent_does_not_reach_the_program(target: &str) {
    let main = r#"import Std.Bytes
import Std.Command.{Command}
import Std.Process.{Process, Stdout}

fn main() {
  with Process() {
    cmd <- Command
    stdout <- Stdout
    script = "if [ -e /dev/fd/7 ]; then echo open; else echo closed; fi"
    stdout.print(inspect(cmd.run(Command.new("sh", ["-c", script])).stdout |> Bytes.decode_utf8))
  }
}
"#;
    let project = built("command-descriptor", main, target);
    let out = after("exec 7< /dev/null", &project.built_command(target, &[]))
        .output()
        .unwrap();
    assert_eq!(
        text(&out.stdout),
        "Some(\"closed\\n\")",
        "{target}: {}",
        text(&out.stderr)
    );
}

on_targets!(it_works_with_closed_standard_streams, native);

/// The pipes of the program would get the numbers 0 to 2, which the program's own streams have.
fn it_works_with_closed_standard_streams(target: &str) {
    let main = r#"import Std.Bytes
import Std.Command.{Command}
import Std.FileSystem.{FileSystem}
import Std.Process.{Process}

fn main() {
  with Process() {
    cmd <- Command
    fs <- FileSystem
    request = Command.new("sh", ["-c", "cat; echo err >&2"]).with_stdin(Bytes.encode_utf8("in"))
    fs.write_text("result", inspect(cmd.run(request)))
  }
}
"#;
    let project = built("command-closed", main, target);
    let status = after("exec <&- >&- 2>&-", &project.built_command(target, &[]))
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
    assert_eq!(
        std::fs::read_to_string(project.dir.join("result")).unwrap(),
        "Output(status: Exited(code: 0), stdout: Bytes.hex(\"696e\"), stderr: Bytes.hex(\"6572720a\"))"
    );
}

on_targets!(no_descriptor_is_left_open, js, native);

/// With few descriptors, each end of `run` 60 times: a program that ends, one that is missing, one
/// that cannot be started, one that writes too much and one that is interrupted.
fn no_descriptor_is_left_open(target: &str) {
    let main = r#"import Std.Command.{Command, CommandFailure, OutputTooLarge, ProgramNotFound, Request}
import Std.Process.{Process, Stdout}
import Std.Task

fn ends(request: Request) -> String uses { Command } {
  cmd <- Command
  {
    inspect(cmd.run(request).success())
  } escape {
    ProgramNotFound(..)          -> "missing"
    OutputTooLarge(..)           -> "large"
    CommandFailure(message:, ..) -> message
  }
}

fn main() {
  with Process() {
    stdout <- Stdout
    List.range(0, 60).each(|_| {
      assert ends(Command.new("true", [])) == "True"
      assert ends(Command.new("emela-no-such-program", [])) == "missing"
      assert ends(Command.new("/", [])) != "True"
      assert ends(Command.new("yes", []).with_max_output(10)) == "large"
      assert Task.timeout(1, || ends(Command.new("sleep", ["100"]))) == None
    })
    stdout.print("done")
  }
}
"#;
    let project = built("command-leak", main, target);
    let out = after("ulimit -n 100", &project.built_command(target, &[]))
        .output()
        .unwrap();
    assert_eq!(
        (out.status.code(), text(&out.stdout)),
        (Some(0), "done".to_owned()),
        "{target}: {}",
        text(&out.stderr)
    );
}

on_targets!(a_host_that_cannot_run_programs, js);

/// Windows, and a JS host without `node:child_process`: `run` fails without starting anything, and
/// the rest of `Process()` works. The hosts are made from the one that runs the tests, by changing
/// what the module asks before it is loaded.
fn a_host_that_cannot_run_programs(target: &str) {
    let main = r#"import Std.Command.{Command, CommandFailure, Request}
import Std.Process.{Process, Stdout}

fn ends(request: Request) -> String uses { Command } {
  cmd <- Command
  {
    cmd.run(request)
    "ran"
  } escape {
    CommandFailure(message:, ..) -> message
    _                            -> "another failure"
  }
}

fn main() {
  with Process() {
    stdout <- Stdout
    stdout.print_line(ends(Command.new("sh", ["-c", "touch ran"])))
    stdout.print_line(ends(Command.new("no-such-program", []).in_dir("/no/such/dir")))
    stdout.print_line(ends(Command.new("", [])))
  }
}
"#;
    let project = built("command-host", main, target);
    let out_dir = project.dir.join("target/emela/js");
    for (name, change) in [
        (
            "windows",
            "Object.defineProperty(process, \"platform\", { value: \"win32\" });",
        ),
        (
            "without",
            "const real = process.getBuiltinModule;\n\
             process.getBuiltinModule = (name) =>\n\
             name === \"node:child_process\" ? {} : real.call(process, name);",
        ),
    ] {
        std::fs::write(out_dir.join(format!("{name}.mjs")), format!("{change}\n")).unwrap();
        let host = emela_driver::js_host_program();
        let bun = Path::new(&host).file_stem().is_some_and(|n| n == "bun");
        let out = Command::new(&host)
            .arg(if bun { "--preload" } else { "--import" })
            .arg(out_dir.join(format!("{name}.mjs")))
            .arg(out_dir.join("main.mjs"))
            .current_dir(&project.dir)
            .output()
            .unwrap();
        let message = "running a program is not supported on this platform";
        assert_eq!(
            text(&out.stdout),
            format!("{message}\n{message}\nthe program is empty\n"),
            "{name}: {}",
            text(&out.stderr)
        );
        assert!(!project.dir.join("ran").exists(), "{name}");
    }
}
