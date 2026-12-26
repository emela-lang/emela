//! `perf` of Linux, with `nm` and `addr2line` of the binutils for the inlined functions.

use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};

use super::{Frame, Names, Sample};

/// `perf record -F <frequency> -g -o <raw> -p <pid>`: the stacks are walked by frame pointers,
/// which a profiling build keeps.
pub(super) fn attach(command: &mut Command, pid: u32, raw: &Path) {
    command
        .args(["record", "-F", &super::FREQUENCY.to_string(), "-g", "-o"])
        .arg(raw)
        .args(["-p", &pid.to_string()]);
}

/// Whether `perf record` failed because the program had already ended.
pub(super) fn ended_before(stderr: &str) -> bool {
    stderr.contains("No such process")
}

/// Whether `perf` says that the operating system does not permit sampling.
pub(super) fn not_permitted(stderr: &str) -> bool {
    [
        "perf_event_paranoid",
        "Access to performance monitoring",
        "Permission denied",
        "Operation not permitted",
        "No permission",
    ]
    .iter()
    .any(|s| stderr.contains(s))
}

/// Reads the samples with `perf script`. Its own `--inline` asks `addr2line` too, but reports no
/// inlined function, so it is off, and the addresses are looked up here.
pub(super) fn read(
    perf: &Path,
    raw: &Path,
    executable: &Path,
    names: &Names<'_>,
) -> Result<Vec<Sample>, String> {
    let output = Command::new(perf)
        .args(["script", "--no-inline", "-F", "ip,sym,symoff,dso", "-i"])
        .arg(raw)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| err.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    // `perf` shows the path that the kernel mapped, which is the canonical one.
    let image = executable
        .canonicalize()
        .unwrap_or_else(|_| executable.to_path_buf());
    let script = String::from_utf8_lossy(&output.stdout);
    let stacks = parse(&script, &image.to_string_lossy());
    let inlined = Inlined::look_up(executable, &stacks, names);
    Ok(stacks
        .iter()
        .map(|stack| (frames(stack, names, &inlined), 1))
        .filter(|(frames, _)| !frames.is_empty())
        .collect())
}

/// A line of a stack of `perf script`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Line<'a> {
    /// A function of the executable. `offset` is from the start of the function to the
    /// instruction that was running (of the call, for a caller).
    Executable {
        symbol: &'a str,
        offset: u64,
    },
    Other,
}

/// Reads the stacks that `perf script` writes, each from the innermost frame, with an empty line
/// after it:
///
/// ```text
///         aaaad3c20754 Main.work$Int+0x10 (/tmp/main)
///         aaaad3c20a00 main+0x20 (/tmp/main)
/// ```
///
/// Frames of the kernel are left out: the time belongs to the function that called it.
fn parse<'a>(script: &'a str, image: &str) -> Vec<Vec<Line<'a>>> {
    let mut stacks = Vec::new();
    let mut stack = Vec::new();
    let mut innermost = true;
    for line in script.lines().chain([""]) {
        if line.trim().is_empty() {
            if !stack.is_empty() {
                stacks.push(std::mem::take(&mut stack));
            }
            innermost = true;
            continue;
        }
        let Some((_, rest)) = line.trim().split_once(' ') else {
            continue;
        };
        let Some((symbol, object)) = rest
            .strip_suffix(')')
            .and_then(|r| r.rsplit_once('('))
            .map(|(symbol, object)| (symbol.trim(), object))
        else {
            continue;
        };
        let leaf = std::mem::replace(&mut innermost, false);
        if object.starts_with("[kernel") || object.starts_with("[guest.kernel") {
            continue;
        }
        if object != image {
            stack.push(Line::Other);
            continue;
        }
        let (symbol, offset) = match symbol.rsplit_once("+0x") {
            Some((s, o)) => (s, u64::from_str_radix(o, 16).unwrap_or(0)),
            None => (symbol, 0),
        };
        // The address of a caller is the one it returns to, which may already be in the code of
        // another inlined function, or past the end of the function.
        let offset = if leaf {
            offset
        } else {
            offset.saturating_sub(1)
        };
        stack.push(Line::Executable { symbol, offset });
    }
    stacks
}

/// The frames of a stack, from the outermost, with the inlined functions.
fn frames(stack: &[Line<'_>], names: &Names<'_>, inlined: &Inlined) -> Vec<Frame> {
    let mut out = Vec::new();
    for line in stack.iter().rev() {
        match *line {
            Line::Other => out.push(Frame::Libc),
            Line::Executable { symbol, offset } => {
                out.push(names.frame(symbol, false));
                if let Some(inner) = inlined.at(symbol, offset) {
                    out.extend(inner);
                }
            }
        }
    }
    out
}

/// The functions inlined at the sampled addresses. It is empty when the binutils are missing or
/// fail: an inlined function is then counted in the one it was inlined into, which `[cmd.profile]`
/// allows.
#[derive(Default)]
struct Inlined {
    /// The addresses of the symbols of the executable.
    symbols: HashMap<String, u64>,
    /// By address, from the outermost, without the function they were inlined into.
    frames: HashMap<u64, Vec<Frame>>,
}

impl Inlined {
    fn look_up(executable: &Path, stacks: &[Vec<Line<'_>>], names: &Names<'_>) -> Inlined {
        let Some(symbols) = output(Command::new("nm").arg(executable)) else {
            return Inlined::default();
        };
        let mut found = Inlined {
            symbols: parse_symbols(&symbols),
            frames: HashMap::default(),
        };
        // Only in Emela functions: the runtime is one group, whatever is inlined in it.
        let mut addresses: Vec<u64> = stacks
            .iter()
            .flatten()
            .filter_map(|line| match *line {
                Line::Executable { symbol, offset } if names.get(symbol).is_some() => {
                    Some(found.symbols.get(symbol)? + offset)
                }
                _ => None,
            })
            .collect();
        addresses.sort_unstable();
        addresses.dedup();
        // In parts, to stay below the longest command line.
        for part in addresses.chunks(1000) {
            let args = part.iter().map(|a| format!("{a:#x}"));
            let mut command = Command::new("addr2line");
            command.args(["-a", "-f", "-i", "-e"]).arg(executable);
            if let Some(text) = output(command.args(args)) {
                found.frames.extend(parse_inlined(&text, names));
            }
        }
        found
    }

    fn at(&self, symbol: &str, offset: u64) -> Option<&[Frame]> {
        let address = self.symbols.get(symbol)? + offset;
        self.frames.get(&address).map(Vec::as_slice)
    }
}

/// The standard output of `command`, if it succeeds.
fn output(command: &mut Command) -> Option<String> {
    let output = command.stdin(Stdio::null()).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Reads the lines `<address> <type> <symbol>` of `nm`.
fn parse_symbols(nm: &str) -> HashMap<String, u64> {
    nm.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let address = u64::from_str_radix(words.next()?, 16).ok()?;
            let _type = words.next()?;
            Some((words.next()?.to_owned(), address))
        })
        .collect()
}

/// Reads the output of `addr2line -a -f -i`: for each address a line with it, then for each
/// function at it, from the innermost, a line with the name and one with the file and the line.
/// The last function is the one that the others were inlined into. GCC records the names of the
/// emitted C, and Clang the symbols.
fn parse_inlined(text: &str, names: &Names<'_>) -> Vec<(u64, Vec<Frame>)> {
    let mut out: Vec<(u64, Vec<Frame>)> = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if let Some(address) = line
            .strip_prefix("0x")
            .and_then(|a| u64::from_str_radix(a, 16).ok())
        {
            out.push((address, Vec::new()));
        } else if let Some((_, functions)) = out.last_mut() {
            functions.push(names.frame(line, true));
            let _location = lines.next();
        }
    }
    for (_, functions) in &mut out {
        functions.pop();
        functions.reverse();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::tests::symbol;
    use super::*;

    const SCRIPT: &str = "\
        ffffffc0 do_syscall+0x4 ([kernel.kallsyms])
        aaaad3c20754 Main.work$Int+0x10 (/tmp/a b/main)
        aaaad3c20a00 Main.main+0x20 (/tmp/a b/main)
        ffff9d3c2000 __libc_start_call_main+0x7c (/usr/lib/libc.so.6)

        aaaad3c20754 Main.work$Int+0x10 (/tmp/a b/main)

        ffffffc0 [unknown] ([kernel.kallsyms])

";

    #[test]
    fn stacks_leave_out_the_kernel_and_point_callers_at_their_calls() {
        let work = |offset| Line::Executable {
            symbol: "Main.work$Int",
            offset,
        };
        let main = Line::Executable {
            symbol: "Main.main",
            offset: 0x1f,
        };
        assert_eq!(
            parse(SCRIPT, "/tmp/a b/main"),
            [vec![work(0xf), main, Line::Other], vec![work(0x10)]]
        );
    }

    #[test]
    fn inlined_functions_are_found_by_symbol_and_by_c_name() {
        let symbols = [
            symbol("Main.main", "e0_main", "Main.main", false),
            symbol("Main.work$Int", "e1_work", "Main.work", false),
            symbol("Main.square", "e2_square", "Main.square", false),
        ];
        let names = Names::new(&symbols);
        // GCC, then Clang; the runtime helper `em_dup` is inlined into `square`.
        let text = "\
0x0000000000000764
em_dup
/tmp/emela_runtime.h:10
e2_square
/tmp/main.c:10
e1_work
/tmp/main.c:20
0x0000000000000770
Main.square
/tmp/main.c:10
Main.work$Int
/tmp/main.c:20
";
        let square = Frame::Emela {
            symbol: 2,
            inlined: true,
        };
        let inlined = Inlined {
            symbols: parse_symbols("0000000000000760 t Main.work$Int\n                 U puts\n"),
            frames: parse_inlined(text, &names).into_iter().collect(),
        };
        assert_eq!(
            inlined.at("Main.work$Int", 4),
            Some(&[square, Frame::Runtime][..])
        );
        let work = Line::Executable {
            symbol: "Main.work$Int",
            offset: 0x10,
        };
        assert_eq!(
            frames(&[work, Line::Other], &names, &inlined),
            [
                Frame::Libc,
                Frame::Emela {
                    symbol: 1,
                    inlined: false
                },
                square
            ]
        );
    }

    #[test]
    fn errors_of_perf_are_told_apart() {
        assert!(not_permitted(
            "Access to performance monitoring and observability operations is limited."
        ));
        assert!(!not_permitted("unknown option"));
        assert!(ended_before(
            "Couldn't create thread/CPU maps: No such process"
        ));
    }
}
