# Blood friction: cli

What got in the way while porting `crates/emela-cli` to `emela/cli` on Blood v0.0.19. Each entry has
a minimal example and the workaround used, one section per part of the port.

## Argument parsing

### The derived CLI cannot reproduce clap's output, so clap is ported by hand

`@derive(cli.Command)` parses a command line, but its help, usage lines, errors, suggestions and
exit statuses are its own. The Rust binary's are clap 4.6's, byte for byte (and the help text of
`--help` is part of the observable output). Workaround: `emela/cli/clap/` is a small port of
clap_builder (builder, parser, matcher, validator, usage, help template, error formatter, Jaro
suggestions, anstream's colour choice), and `emela/cli/args.blood` builds what the derive builds.

### Two private functions of the same name in two files of one namespace collide

```blood
// usage.blood
priv fn write_args(cmd: Command, incls: Vec<str>, force_optional: bool, required: Vec<str>) -> str { .. }
// help_template.blood
priv fn write_args(args: Vec<Arg>, positional: bool, use_long: bool) -> str { .. }
```

is `duplicate_definition`, although each is used only in its own file. clap has
`Usage::write_args` and `HelpTemplate::write_args`. Workaround: `write_usage_args` and
`write_help_args`.

### A test title that is a name in the namespace collides with it

```blood
pub fn jaro(a: str, b: str) -> f64 { .. }
test "jaro" { .. }           // duplicate_definition: `emela.cli.clap.jaro`
```

Workaround: titles that are sentences (`test "jaro matches strsim"`). The ported Rust tests keep
their function names as titles; none of them is also a name in `emela.cli`.

### `Vec.insert` at a valid index still has to handle `NotFound`

Sorted insertion (clap's `BTreeMap` of arguments by display order, and `did_you_mean`'s
`binary_search_by` + `insert`) needs `v.insert(at, x) catch { NotFound { .. } => {} }`, which
`blood lint` reports as `empty_catch_swallow`. Workaround: push everything and use the stable
`Vec.sort_by`, which states the order more directly anyway.

### Popping from a call result needs a local

```blood
let best = (try did_you_mean(arg, longs).pop()).ok()   // invalid_inout_argument
```

`pop` takes `mut v`, and a call result is not a place. Workaround: `let found = did_you_mean(..)`
then `(try found.pop()).ok()`.

### Dropping a failure on purpose

clap's `let _ = self.resolve_pending(matcher);` before building an error: `let _ = try f()` is
`silent_try_discard` (also noted in `friction/driver.md`). Workaround: one helper,
`resolve_pending_for_error`, with `let _resolved: bool = (try resolve_pending(..)).is_ok()`.

### A catch arm cannot name the type of its binder

```blood
let matches = command.try_get_matches_from(rest) catch {
    e: emela.cli.clap.Error => return .Exit(e.exit(colors))   // syntax_error: expected `=>`
}
```

Workaround: `e => ..`; the one failure type is inferred.

### A `.None` arm needs the type from outside

```blood
let reporter = match m.get_one("reporter") {
    .Some(r) => ReporterArg.from_name(r)
    .None => .None          // unsupported_type: .None has no expected type here
}
```

The first arm's type does not flow to the second. Workaround: annotate the binding
(`let reporter: Option<ReporterArg> = ..`).

### A `get_view` binding passed to a function returning `str` is a view that escapes

```blood
if args.get_view(0) is .Some(argv0) && cmd.bin_name.is_none() {
    let name = file_name(argv0)      // view_escapes: `argv0` borrows `args`
    cmd.bin_name = .Some(name)
}
```

`file_name` returns an owned `str` (built from `split` and `.clone()`). Workaround:
`let argv0: str = args[0].clone()` after checking `args` is not empty.

### A borrowed loop element in an array literal

```blood
for command in EXPERIMENTAL_COMMANDS {
    assert take(["emela", command, "--experimental-a"]).1 == ["a"]   // view_escapes
}
```

Workaround: `command.clone()` in the literal.

### Wrapping one op of `std.sys.Stdio` in a helper needs `needs { std.sys.Stdio }`

A test layer that makes only stdout a terminal (`layer StdoutTerminal: std.sys.Stdio needs {
std.sys.Stdio } { fn is_tty(fd: i32) -> bool { fd == 1 } .. }`) cannot be provided in a helper
that does not itself need `std.sys.Stdio` (`service_wiring`). Workaround: the helper declares
`needs { std.sys.Stdio }` and each test provides `std.sys.Stdio.Null` around it. The forwarding
layer with `..` itself worked well.
