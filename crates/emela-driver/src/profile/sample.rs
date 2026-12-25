//! `sample` of macOS.

use std::path::Path;
use std::process::Command;

use super::{Frame, Names, Sample};

/// The longest run that is sampled whole, in seconds. `sample` has no way to say "until the
/// program ends"; it does stop then.
const MAX_SECONDS: &str = "86400";

/// `sample <pid> <seconds> <interval in ms> -mayDie -file <raw>`. With `-mayDie` it reads the
/// symbols while the program runs.
pub(super) fn attach(command: &mut Command, pid: u32, raw: &Path) {
    command
        .arg(pid.to_string())
        .arg(MAX_SECONDS)
        .arg((1000 / super::FREQUENCY).to_string())
        .arg("-mayDie")
        .arg("-file")
        .arg(raw);
}

/// Whether `sample` failed because the program had already ended.
pub(super) fn ended_before(stderr: &str) -> bool {
    stderr.contains("no longer appears to be running")
}

/// Reads the report. Now and then `sample` succeeds without writing one, or writes one without a
/// call graph, for a program that ends soon after it starts: it has then recorded nothing.
pub(super) fn read(
    raw: &Path,
    executable: &Path,
    names: &Names<'_>,
) -> Result<Vec<Sample>, String> {
    let bytes = match std::fs::read(raw) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(format!("cannot read the report: {err}")),
    };
    let image = executable
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(parse(&String::from_utf8_lossy(&bytes), &image, names))
}

/// A line of the call graph whose children are being read.
struct Node {
    column: usize,
    /// Its samples that no child read so far has.
    rest: u64,
    /// `None` for a thread.
    frame: Option<Frame>,
    /// Whether the frame is in the loader.
    loader: bool,
}

/// Reads the call graph of a report. A line is a function, indented under its caller:
///
/// ```text
///     + ! 716 Main.work$Int  (in main) + 36,44,...  [0x1048bc4f0,0x1048bc4f8,...]  main.c:4
/// ```
///
/// Its number counts the samples of the functions it calls too.
fn parse(report: &str, image: &str, names: &Names<'_>) -> Vec<Sample> {
    let mut samples = Vec::new();
    let mut open: Vec<Node> = Vec::new();
    let lines = report
        .lines()
        .skip_while(|line| line.trim_end() != "Call graph:")
        .skip(1)
        .take_while(|line| !line.trim().is_empty());
    for line in lines {
        let Some(column) = line.find(|c: char| !" +!:|".contains(c)) else {
            continue;
        };
        let Some((count, what)) = line[column..].split_once(' ') else {
            continue;
        };
        let Ok(count) = count.parse::<u64>() else {
            continue;
        };
        close(&mut open, column, &mut samples);
        if let Some(parent) = open.last_mut() {
            parent.rest = parent.rest.saturating_sub(count);
        }
        let function = what.split_once("  (in ").and_then(|(name, rest)| {
            let (library, _) = rest.split_once(')')?;
            Some((name.trim(), library))
        });
        open.push(Node {
            column,
            rest: count,
            frame: function.map(|(name, library)| {
                if library == image {
                    names.frame(name, false)
                } else {
                    Frame::Libc
                }
            }),
            loader: function.is_some_and(|(_, library)| library == "dyld"),
        });
    }
    close(&mut open, 0, &mut samples);
    samples
}

/// Closes the lines that a line at `column` is not under, innermost first.
fn close(open: &mut Vec<Node>, column: usize, samples: &mut Vec<Sample>) {
    while open.last().is_some_and(|node| node.column >= column) {
        let rest = open.last().map_or(0, |node| node.rest);
        // A stack only in the loader is from before the program starts. The system checks an
        // executable when it is first run, so these can be more than the samples of the program.
        let started = open.iter().any(|node| node.frame.is_some() && !node.loader);
        if rest > 0 && started {
            samples.push((open.iter().filter_map(|node| node.frame).collect(), rest));
        }
        open.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::symbol;
    use super::*;

    #[test]
    fn the_samples_of_a_line_are_its_own_without_those_of_its_callees() {
        let symbols = [
            symbol("Main.main", "e0_main", "Main.main", false),
            symbol("Main.work$Int", "e1_work", "Main.work", false),
        ];
        let report = "\
Analysis of sampling main (pid 1) every 1 millisecond
----

Call graph:
    234 Thread_1: Main Thread
    + 234 _dyld_start  (in dyld) + 0  [0x1]
    100 Thread_1   DispatchQueue_1: com.apple.main-thread  (serial)
    + 100 start  (in dyld) + 6992  [0x2]
    +   100 main  (in main) + 48  [0x3]  main.c:5
    +     100 Main.main  (in main) + 8  [0x4]  main.c:4
    +       ! 90 Main.work$Int  (in main) + 36,44,...  [0x5,0x6,...]  main.c:4
    +       ! : 20 _platform_memmove  (in libsystem_platform.dylib) + 4  [0x7]
    +       7 em_drop  (in main) + 4  [0x8]

Total number in stack (recursive counted multiple, when >=5):
";
        let frame = |symbol| Frame::Emela {
            symbol,
            inlined: false,
        };
        let outer = vec![Frame::Libc, Frame::Runtime, frame(0)];
        let stack = |inner: &[Frame]| [outer.as_slice(), inner].concat();
        assert_eq!(
            parse(report, "main", &Names::new(&symbols)),
            [
                (stack(&[frame(1), Frame::Libc]), 20),
                (stack(&[frame(1)]), 70),
                (stack(&[Frame::Runtime]), 7),
                (stack(&[]), 3),
            ]
        );
    }

    #[test]
    fn an_empty_call_graph_has_no_samples() {
        let report = "Call graph:\n\nTotal number in stack\n";
        assert_eq!(parse(report, "main", &Names::new(&[])), []);
    }
}
