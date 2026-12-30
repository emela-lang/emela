//! Sequences of thousands of elements. `pretty` walks and drops a document recursively, so a
//! document as deep as a sequence is long overflows the stack.

use emela_fmt::{FormatError, format, format_markup};

/// Enough to overflow the stack of a thread (2 MiB) when each element nests the document once more.
const COUNT: usize = 8_000;

fn repeat(piece: impl Fn(usize) -> String) -> String {
    (0..COUNT).map(piece).collect()
}

fn in_main(body: &str) -> String {
    format!("fn main() {{\n{body}}}\n")
}

/// Formats every source on a thread named after its sequence, which the message of an overflow
/// names. The output must be what the formatter gives for itself.
fn check(sources: Vec<(&'static str, String)>, format: fn(&str) -> Result<String, FormatError>) {
    let threads: Vec<_> = sources
        .into_iter()
        .map(|(name, src)| {
            let run = move || {
                let out = format(&src).unwrap_or_else(|e| panic!("cannot format: {e:?}"));
                assert!(format(&out).unwrap() == out, "not idempotent");
            };
            let thread = std::thread::Builder::new().name(name.into());
            thread.spawn(run).unwrap()
        })
        .collect();
    let failed = threads.into_iter().filter_map(|t| t.join().err()).count();
    assert_eq!(failed, 0, "sequences that could not be formatted");
}

#[test]
fn long_sequences_do_not_overflow_the_stack() {
    let comments = repeat(|i| format!("    # {i}\n"));
    let items = repeat(|i| format!("Item{i},\n"));
    let statements = repeat(|i| format!("  x{i} = {i}\n"));
    let sources = vec![
        ("declarations", repeat(|i| format!("fn f{i}() {{ 1 }}\n"))),
        ("statements", in_main(&statements)),
        (
            "items of a declaration",
            format!(
                "effect Many {{\n{}}}\n",
                repeat(|i| format!("  fn f{i}() -> Int\n"))
            ),
        ),
        (
            "attributes of a variant",
            format!(
                "enum Many {{\n{}  One\n}}\n",
                repeat(|i| format!("  @tag({i})\n"))
            ),
        ),
        (
            "attributes of a declaration",
            format!("{}fn main() {{ 1 }}\n", repeat(|i| format!("@tag({i})\n"))),
        ),
        ("list elements", in_main(&format!("  [\n{items}  ]\n"))),
        (
            "arguments before a function",
            in_main(&format!("  f(\n{items}    |x| {{\n      x\n    }})\n")),
        ),
        (
            "parameters of a function",
            in_main(&format!("  |{}y| 1\n", repeat(|i| format!("x{i}, ")))),
        ),
        (
            "arms",
            in_main(&format!(
                "  1 match {{\n{}  }}\n",
                repeat(|i| format!("    {i} -> 1\n"))
            )),
        ),
        (
            "with items",
            in_main(&format!("  with (\n{items}  ) {{ 1 }}\n")),
        ),
        (
            "error set",
            format!(
                "fn f() -> Int fails {}Last {{ 1 }}\n",
                repeat(|i| format!("Item{i} | "))
            ),
        ),
        (
            "comments before a declaration",
            format!("{comments}fn main() {{ 1 }}\n"),
        ),
        (
            "comments after the last declaration",
            format!("fn main() {{ 1 }}\n{comments}"),
        ),
        (
            "comments in an expression",
            in_main(&format!("  f(1)\n{comments}    |> g()\n")),
        ),
        (
            "comments in empty parameters",
            in_main(&format!("  f(|\n{comments}  | 1)\n")),
        ),
        (
            "comments in the parameters of an old function",
            in_main(&format!("  f(fn(n,\n{comments}    m) {{ n }})\n")),
        ),
        (
            "lines of a string",
            in_main(&format!("  \"\"\"\n{comments}  \"\"\"\n")),
        ),
        (
            "interpolations",
            in_main(&format!("  \"{}\"\n", repeat(|_| "#{x}".into()))),
        ),
        (
            "lines in an interpolation",
            in_main(&format!("  \"#{{f({{\n{statements}  }})}}\"\n")),
        ),
    ];
    check(sources, format);
}

#[test]
fn long_sequences_of_markup_do_not_overflow_the_stack() {
    let children = repeat(|_| "    <b/>\n".into());
    let comments = repeat(|i| format!("    # {i}\n"));
    let sources = vec![
        (
            "attributes",
            in_main(&format!("  <a{}/>\n", repeat(|i| format!(" b{i}={{1}}")))),
        ),
        (
            "children on a line",
            in_main(&format!("  <a>{}</a>\n", children.replace("\n", ""))),
        ),
        (
            "interpolations in text",
            in_main(&format!("  <a>t{}</a>\n", repeat(|_| "#{x}".into()))),
        ),
        (
            "children on lines of their own",
            in_main(&format!("  <a>\n{children}  </a>\n")),
        ),
        (
            "text and elements on a line",
            in_main(&format!(
                "  <a>\n    {}\n  </a>\n",
                children.replace("\n", "")
            )),
        ),
        (
            "comments in a hole",
            in_main(&format!("  <a>{{\n{comments}  }}</a>\n")),
        ),
        (
            "lines printed as written",
            in_main(&format!("  <a b={{1 # c\n  }}>\n{children}  </a>\n")),
        ),
    ];
    check(sources, format_markup);
}
