# Refactoring notes: cli

Places in `emela/cli` where a Blood feature that Rust lacks would make the code easier to follow,
with the same output and the same tests (the oracle comparison in `emela/cli/oracle/` included),
one section per part of the port.

## Argument parsing

### A built command as its own type

`Command` carries `built` and `bin_names_built` flags (clap's `AppSettings::Built`), and the usage,
help and parser assume that positionals have their `index` and that `-h`/`--help` were added. A
`BuiltCommand` returned by `Command.build_self` (or a `requires c.is_built()` contract on
`write_usage_args`, `write_help`, `get_matches_with`) would say which functions may see an unbuilt
command, and drop the early returns.

### Refined types for positions and value counts

`Arg.index` is an `Option<u64>` that is 1 or more when set, and `ValueRange` keeps `min <= max`
only by construction. `type Position = u64 where self >= 1` and a refined `ValueRange` (or
`requires min <= max` on its constructors) would state both; `render_arg_val` and
`verify_num_args` rely on them.

### Errors as a sum type instead of a context list

`Error` keeps clap's `FlatMap<ContextKind, ContextValue>`, and `write_dynamic_context` looks the
values up and gives up (`return false`) when one is missing. An enum with one variant per kind and
its fields (`InvalidValue { arg, value, possible, suggestion }`, `ArgumentConflict { arg, prior }`,
..) would make the missing case impossible and each message a `match` arm. This is not a Blood
feature as such, but Blood's `fails { Error }` rows make the error type the one place to look.

### Pending values that must be resolved

`ArgMatcher.pending` holds values not yet given to their argument; forgetting `resolve_pending`
before validation or before an error loses them silently (clap's design). A `linear` pending value,
consumed by `resolve_pending` or `resolve_pending_for_error`, would make a forgotten one a
compile-time error.

### Styles as a service

Every formatting function calls `Styles.styled()` and the output is stripped afterwards when the
stream is not styled, as clap and anstream do. A `needs { Styles }` service (`Styles.Ansi`,
`Styles.Plain`) would let help and errors be rendered plain directly, drop `strip_ansi` from the
path, and keep user input that contains escape characters intact on a plain stream (anstream
strips those too; the port follows it only for the codes it parses).

### Laws as property tests

`did_you_mean` returns candidates sorted by similarity, `jaro(a, b) == jaro(b, a)`,
`strip_ansi(s) == s` for text without escapes, and `strip_ansi(style.paint(s)) == s`. The tests
state them by example; `verify` or property tests would state them for all inputs.

### The derived CLI, if it could take clap's format

`emela/cli/args.blood` writes out what `#[derive(Parser)]` generates (arguments, groups, display
orders, value enums and `from_arg_matches`). If Blood's `@derive(cli.Command)` could be given clap's
help and error format, `Cli`, `Command` and the value enums could be derived and the hand-written
builder and conversion would go.

## Commands

What the refactoring pass at the end of milestone 1 did in `main.blood`, `pome.blood` and
`progress.blood` (Done), and what is left.

### Done: stopping after a printed report is a failure row

The Rust `resolve_input` and `resolve_target` return `Option` after printing diagnostics, and each
of `check`, `build`, `run`, `test` and `doc` turns `None` into `ExitCode::from(DIAGNOSTIC_FAILURE)`.
They fail `emela.cli.Reported` instead, the commands propagate it with `?`, and
`emela.cli.run_command` maps it to the exit status once.

### Done: the status line and the progress are services

The Rust `StatusLine` holds a `Box<dyn Write + Send>` behind `Arc<Mutex<..>>` and a ticker
`JoinHandle`; `CommandProgress` is shared with the fetcher through an `Arc` and a forwarding
`Shared` wrapper so that the command can stop it before printing. Here `StatusLine` is a
`shareable service` whose layers (`Hidden`, `To(width)`) write through `std.sys.Stdio`, its `defer`
step erases the line when the `provide` ends (the Rust `Drop`), `Progress.Command` is a layer of
`emela.pome`'s `Progress` over it, and the tests read what was written with
`std.sys.Stdio.Capture` instead of a hand-written `Buffer`. The ticker is a linear task that must
be joined (`stop_ticker`), so it cannot outlive the line.

### Done: the network as a bundle

The four layers every fetch needs are the bundle `Network` (with `http.ClientFetch(..)` beside it,
since a bundle cannot hold a layer that takes arguments).

### Done: unported targets as layers

The Rust `match target` picks `CoreJs`, `Native(CoreC)` or `CoreWasm`. Here the backend is a layer
chosen by the `provide`: `emela.driver.Backend.Js`, or `Backend.Unported(target)` for the targets of
milestone 2, so the pipeline code is the same for every target.

### Left: a refined exit status

`u8` is used for the command's status and the program's status truncated to 8 bits alike. A type
`ExitStatus` with named constants (`DIAGNOSTIC_FAILURE`, clap's 2) would keep a program's status
from being confused with the CLI's own.

### Left: the ticker scope as one helper

`pome` and `dependencies` each write `scope { fork { tick_until(wake) } .. stop_ticker(..) }`
around their work, because a closure that uses non-`shareable` services cannot be called inside a
`scope` (see `friction/cli.md`). If Blood allowed the body of a `scope` to be a closure parameter
that never crosses to a worker, `with_ticker(work)` would hold it in one place.
