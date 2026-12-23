# Blood friction: emela/fmt

What got in the way while porting `crates/emela-fmt` to Blood v0.0.19. Newest last.

## Closures cannot be passed on to a stored printer step

The Rust printer hands closures to `seq` (`|prev, cur| cur != COLON`), to `list`/`list_parts`
(`|p, n| p.node(n)`, and the hugging variant that also writes to a captured `hugged`) and to
`RcDoc::column`/`RcDoc::nesting`. Workaround: `Space` (an enum with `between`) for the
predicates, a `hug_last` flag with `ListParts.hugged` for the element printer, and `Lay` (a
`bpretty.Thunk` enum, one variant per closure, holding what it captured) for the documents that
depend on their position.

## A property test cannot read files

```blood
test "p" (seed: u64, mut random: std.Tape) {
    provide { std.sys.Host } { let s = std.sys.Fs.read_text("x.emel")? }
}
```

is refused with "host effects require native execution", and `--engine native` refuses it with
"tape, search and trace require VM execution". Workaround: `tools/gen_test_data.py` writes the
inputs as Blood literals (`tests/test_data.blood`), and a plain test keeps the copy equal to the
files.

## The VM's byte cap is spent by allocation within a case

A tape test runs in the VM, whose 64 MiB byte cap counts what a case allocates, not what it
holds. Parsing a 2 KB Emela file spends about 8 MiB of it, so a case that parses such a file eight
times stops with "VM byte cap spent (67108864)", although formatting all 44 inputs natively takes
a fraction of a second. The Rust properties format every input in each case (and `check` parses
six times per input and width). Workaround: each tape case draws one input (and, for the comments
property, one width), and `_全入力` tests seeded with `(seed: u64)` only, which run natively, check
every input at every width for seeds derived from the case's seed.

## `try` in a `match` head needs parentheses

```blood
match try emela.fmt.format(src) { .Ok(out) => out, .Err(e) => "" }   // syntax_error
match (try emela.fmt.format(src)) { .Ok(out) => out, .Err(e) => "" } // accepted
```

The error ("expected a newline or ';'") does not point at the cause.

## A free function is shadowed by a companion of the same name

```blood
pub fn paren_or_chain(t: bcst.Tree, node: SyntaxNode) -> Option<SyntaxNode> { .. }
pub fn Printer.paren_or_chain(mut p: Printer, t: bcst.Tree, node: SyntaxNode) -> Doc {
    let chain = paren_or_chain(t, node)   // argument_arity_mismatch: expected 3 arguments
}
```

The Rust module has a free `paren_or_chain` and a method `Printer::paren_or_chain`. Inside the
companion, the bare name resolves to the companion itself. Workaround: the free function is
`paren_or_chain_node`.

## A leading-dot variant has no expected type in an index assignment

`commas[i] = .Some(k)` is refused ("the leading-dot call .Some has no expected type here"), and
so is `.Some(k)` as an arm value of a `match` bound by an unannotated `let`. Workaround:
`Option.Some(k)`, or annotate the binding.
