//! The profile file and the summary. Their formats are unspecified (`[cmd.profile]`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use emela_codegen_c::Symbol;

use super::{FREQUENCY, Frame, Sample};

/// The most functions that the summary lists.
const MAX_FUNCTIONS: usize = 20;
/// With fewer samples, the summary says that the shares do not mean much: at 100 samples, the
/// standard error of a share of 50% is 5 points.
const FEW_SAMPLES: u64 = 100;

const RUNTIME: &str = "<runtime>";
const LIBC: &str = "<libc>";

/// How long a test of `emela test` took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TestTime {
    pub name: String,
    pub elapsed: Duration,
}

pub(super) struct Report<'a> {
    symbols: &'a [Symbol],
    samples: Vec<Sample>,
}

/// What the summary counts for a function.
#[derive(Default)]
struct SelfTime {
    samples: u64,
    /// Those in an inlined copy of it.
    inlined: u64,
}

impl<'a> Report<'a> {
    pub(super) fn new(symbols: &'a [Symbol], samples: Vec<Sample>) -> Report<'a> {
        let samples = samples
            .into_iter()
            .map(|(stack, count)| (calls(symbols, &stack), count))
            .collect();
        Report { symbols, samples }
    }

    /// The text of [`super::PROFILE_FILE`]. A frame is `<path>@<location>`, with `_[i]` at the end
    /// if the function was inlined, the mark that flame graph tools use.
    pub(super) fn folded(&self) -> String {
        let mut stacks: BTreeMap<String, u64> = BTreeMap::new();
        for (stack, count) in &self.samples {
            let frames: Vec<String> = stack
                .iter()
                .map(|frame| match *frame {
                    Frame::Runtime => RUNTIME.to_owned(),
                    Frame::Libc => LIBC.to_owned(),
                    Frame::Emela { symbol, inlined } => {
                        let s = &self.symbols[symbol];
                        let mut frame = s.path.clone();
                        if let Some(location) = &s.location {
                            // `;` separates the frames.
                            let _ = write!(frame, "@{}", location.replace(';', "_"));
                        }
                        if inlined {
                            frame.push_str("_[i]");
                        }
                        frame
                    }
                })
                .collect();
            *stacks.entry(frames.join(";")).or_default() += count;
        }
        stacks
            .into_iter()
            .map(|(stack, count)| format!("{stack} {count}\n"))
            .collect()
    }

    /// The summary: the functions by self time, and the tests by elapsed time.
    pub(super) fn summary(&self, profile: &Path, tests: Option<&[TestTime]>) -> String {
        let total: u64 = self.samples.iter().map(|(_, count)| count).sum();
        let share = |n: u64| format!("{:.1}%", n as f64 * 100.0 / total.max(1) as f64);
        // By name and location: the copies of a function are one function.
        let mut functions: BTreeMap<(&str, &str), SelfTime> = BTreeMap::new();
        let (mut runtime, mut libc) = (0, 0);
        for (stack, count) in &self.samples {
            match stack.last() {
                Some(Frame::Runtime) => runtime += count,
                Some(Frame::Libc) => libc += count,
                _ => {}
            }
            let innermost = stack.iter().rev().find_map(|frame| match *frame {
                Frame::Emela { symbol, inlined } => Some((&self.symbols[symbol], inlined)),
                _ => None,
            });
            let (key, inlined) = match (innermost, stack.last()) {
                (Some((s, inlined)), _) => (
                    (s.path.as_str(), s.location.as_deref().unwrap_or_default()),
                    inlined,
                ),
                // No Emela function was running.
                (None, Some(Frame::Libc)) => ((LIBC, ""), false),
                (None, _) => ((RUNTIME, ""), false),
            };
            let entry = functions.entry(key).or_default();
            entry.samples += count;
            if inlined {
                entry.inlined += count;
            }
        }
        let mut functions: Vec<_> = functions.into_iter().collect();
        functions.sort_by_key(|(_, time)| std::cmp::Reverse(time.samples));

        let mut out = format!(
            "\nprofile: {total} samples at {FREQUENCY} per second, written to `{}`\n",
            profile.display()
        );
        if total == 0 {
            let _ = writeln!(
                out,
                "the profiler recorded nothing: the program may have ended too early; run it again, or \
                 longer"
            );
        } else if total < FEW_SAMPLES {
            let _ = writeln!(
                out,
                "too few samples for the shares to mean much; profile a longer run"
            );
        }
        if !functions.is_empty() {
            let _ = writeln!(out, "{:>9} {:>7}  function", "samples", "share");
        }
        for ((name, location), time) in functions.iter().take(MAX_FUNCTIONS) {
            let _ = write!(
                out,
                "{:>9} {:>7}  {name}",
                time.samples,
                share(time.samples)
            );
            if !location.is_empty() {
                let _ = write!(out, "  {location}");
            }
            if time.inlined == time.samples {
                out.push_str("  (inlined)");
            } else if time.inlined > 0 {
                out.push_str("  (partly inlined)");
            }
            out.push('\n');
        }
        if functions.len() > MAX_FUNCTIONS {
            let rest = &functions[MAX_FUNCTIONS..];
            let samples = rest.iter().map(|(_, time)| time.samples).sum();
            let _ = writeln!(
                out,
                "{samples:>9} {:>7}  {} more functions",
                share(samples),
                rest.len()
            );
        }
        if runtime + libc > 0 {
            let _ = writeln!(
                out,
                "including the time in what they call: {RUNTIME} {} and {LIBC} {}",
                share(runtime),
                share(libc)
            );
        }
        if let Some(tests) = tests.filter(|tests| !tests.is_empty()) {
            let mut tests: Vec<&TestTime> = tests.iter().collect();
            tests.sort_by_key(|test| std::cmp::Reverse(test.elapsed));
            let _ = writeln!(out, "{:>12}  test", "elapsed");
            for test in tests {
                let ms = test.elapsed.as_secs_f64() * 1000.0;
                let _ = writeln!(out, "{ms:>9.1} ms  {}", test.name);
            }
        }
        out
    }
}

/// The frames that are calls in the program: without the wrappers of the function they enter
/// ([`Symbol::wrapper`]), and with the frames next to each other in one group as one.
fn calls(symbols: &[Symbol], stack: &[Frame]) -> Vec<Frame> {
    let mut out: Vec<Frame> = Vec::with_capacity(stack.len());
    for &frame in stack {
        match (out.last().copied(), frame) {
            (Some(last @ (Frame::Runtime | Frame::Libc)), _) if last == frame => continue,
            (
                Some(Frame::Emela {
                    symbol: outer,
                    inlined: outer_inlined,
                }),
                Frame::Emela { symbol, inlined },
            ) if symbols[outer].wrapper && symbols[outer].path == symbols[symbol].path => {
                out.pop();
                // Inlined into its own wrapper only, it is still a function of its own.
                out.push(Frame::Emela {
                    symbol,
                    inlined: inlined && outer_inlined,
                });
                continue;
            }
            _ => {}
        }
        out.push(frame);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::tests::symbol;
    use super::*;

    fn emela(symbol: usize, inlined: bool) -> Frame {
        Frame::Emela { symbol, inlined }
    }

    fn symbols() -> [Symbol; 4] {
        [
            symbol("Main.main$entry", "e0_main_entry", "Main.main", true),
            symbol("Main.main", "e0_main", "Main.main", false),
            symbol("Main.f$Int", "e1_f", "Main.f", false),
            symbol("Main.f$Float", "e2_f", "Main.f", false),
        ]
    }

    #[test]
    fn stacks_are_folded() {
        let symbols = symbols();
        let main = [Frame::Libc, Frame::Runtime, Frame::Runtime, emela(0, false)];
        let stack = |inner: &[Frame]| [&main[..], inner].concat();
        let report = Report::new(
            &symbols,
            vec![
                (stack(&[emela(1, true), emela(2, true)]), 3),
                (stack(&[emela(1, false), emela(3, true)]), 4),
                (
                    stack(&[emela(1, false), emela(2, false), emela(2, false)]),
                    5,
                ),
            ],
        );
        assert_eq!(
            report.folded(),
            "\
<libc>;<runtime>;Main.main@src/main.emel:1;Main.f@src/main.emel:1;Main.f@src/main.emel:1 5
<libc>;<runtime>;Main.main@src/main.emel:1;Main.f@src/main.emel:1_[i] 7
"
        );
    }

    #[test]
    fn the_summary_counts_the_innermost_emela_function() {
        let symbols = symbols();
        let report = Report::new(
            &symbols,
            vec![
                (vec![Frame::Runtime, emela(1, false)], 100),
                (vec![emela(1, false), emela(2, true)], 100),
                (vec![emela(1, false), emela(3, false), Frame::Runtime], 150),
                (vec![emela(1, false), Frame::Runtime, Frame::Libc], 40),
                (vec![Frame::Runtime, Frame::Libc], 10),
            ],
        );
        let tests = [("a", 1500), ("b", 2500)].map(|(name, us)| TestTime {
            name: name.into(),
            elapsed: Duration::from_micros(us),
        });
        assert_eq!(
            report.summary(Path::new("out/profile.folded"), Some(&tests)),
            "
profile: 400 samples at 1000 per second, written to `out/profile.folded`
  samples   share  function
      250   62.5%  Main.f  src/main.emel:1  (partly inlined)
      140   35.0%  Main.main  src/main.emel:1
       10    2.5%  <libc>
including the time in what they call: <runtime> 37.5% and <libc> 12.5%
     elapsed  test
      2.5 ms  b
      1.5 ms  a
"
        );
    }

    #[test]
    fn too_few_samples_are_said_in_one_line() {
        let summary = |samples| Report::new(&[], samples).summary(Path::new("p"), None);
        assert!(summary(Vec::new()).contains("\nthe profiler recorded nothing: "));
        let few = "\ntoo few samples for the shares to mean much; profile a longer run\n";
        assert!(summary(vec![(vec![Frame::Runtime], 99)]).contains(few));
        assert!(!summary(vec![(vec![Frame::Runtime], 100)]).contains(few));
    }
}
