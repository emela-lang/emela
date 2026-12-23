# Blood friction: emela/codegen_js

What got in the way while porting `crates/emela-codegen-js` to Blood v0.0.19. Newest last. The
notes from the groups that ported `tests/run.rs`, `tests/task.rs` and `tests/suspend.rs` /
`tests/release.rs` in parallel are folded in.

## No `include_str!`

The crate embeds `runtime.mjs`, `serve.mjs` and `test_runner.mjs` with `include_str!`. Blood has
no way to embed a file. Workaround: `tools/embed.sh` writes each file as a raw string constant
(`pub const RUNTIME: str = r##"..."##`; raw strings take any number of `#`, and the runtime
contains `"#`), and `embed_tests.blood` checks that the constants still equal the files.

## Every `$` of the generated JS must be doubled

The output is full of `$` (`$tag`, `$Fail`, `$t0`, `x$3`). In a Blood string `$name` interpolates,
and when a local of that name is in scope it compiles silently:

```blood
let tag = e.tag(m, id, k)
e.line("const $name = Object.freeze({ $tag: $tag });")   // `{ <tag>: <tag> }`, no error
```

Workaround: every literal dollar is written `$$` (`"{ $$tag: $tag }"`, `"$$t${e.next_tmp}"`), and
the snapshots catch a missed one. Raw strings (`r#"..."#`) hold the JS harnesses verbatim.

## `test` is a keyword

`let test = e.binary_js(..)` (Rust's `assert.rs`) is a syntax error. Workaround: `check` / `cond`.

## No views in a `Vec`

`values_in_order(&[&Expr])` evaluates a sequence that is not one slice (a callee and its
arguments, a list's elements and tail, a provide's base and bindings). Workaround:
`last_complex(simple: [bool])` finds the last expression that needs statements, and
`Emitter.ordered(m, x, i, last)` emits one expression of the sequence; a caller with one slice
uses `values_in_order(m, es: [Expr])`.

## A struct cannot borrow the module

The Rust `Emitter<'m>` holds `m: &'m Module`. Workaround: every method takes the module next to
the emitter (`e.value(m, x)`); this also avoids `aliased_call_arguments` when a method reads the
module and changes the emitter.

## `match try f() {` does not parse

```blood
match try name.find("[") { .Ok(at) => .., .Err(_) => .. }   // syntax_error
```

Workaround: `match (try name.find("[")) { .. }`.

## Returning a slice of a read parameter

`fn source_name(name: str) -> str { match .. { .Ok(at) => name[0..at] .. } }` is refused
(unsupported ownership), and `name[0..at].to_owned()` is `dot_call` (no `to_owned` on `str`):
without an annotation the slice is an owned `str` in one place and a view in another.
Workaround: `let base: view str = name[0..at]` then `base.to_owned()`.

## Small gaps in `Vec` and arrays

- `Vec.pop` fails `NotFound` where the Rust code drops the popped value: `v.truncate(v.len() - 1)`.
- No `reversed`: `while (try v.pop()).ok() is .Some(x) { .. }` takes the items from the end.
- A `const` array states its length (`[str; 60]`) and has no `.contains`: a `for` loop.
- `let binds = [a, b, c]` is a fixed array; passing it to a `move binds: Vec<WithBind>` parameter
  is `type_mismatch`, although the same literal written at the argument works. Workaround:
  `let binds: Vec<emela.core.WithBind> = [..]`.

## Companions live in the type's namespace

`impl Emitter` blocks spread over `emit/effects.rs`, `emit/errors.rs` and so on. A Blood
companion is bound in the namespace of its type, so each of those files declares its free
functions in `namespace emela.codegen_js.emit.effects` (and so on) and then switches to
`namespace emela.codegen_js.emit` for its `Emitter.*` methods.

## Running node from a test

`std.sys.Process.run` fails `Nonzero` on an exit status other than 0, which loses the
distinction the Rust tests make between "node failed" and "node printed to stderr".
Workaround: `run_status` answers the `Output` whatever the status; `cmd.timeout_ns` replaces the
Rust polling loop with a deadline, and `Output.elapsed_ms` replaces `Instant` for the timed tests.
Node needs real files, so the tests write under `target/` with `std.sys.Fs` (`std.sys.MemFs` would
not reach node).

## A trap test needs only the five symbols of `TrapChild`

Rust's `#[should_panic]` becomes `std.test.expect_trap_kind(.AssertionFailed) { => .. }`, which
needs `provide { std.test.TrapChild }`. `friction/lir.md` skips such a test because the service
is an `extern service`. Declaring its libc calls in the manifest is enough:

```blood
ffi: Ffi { symbols: ["fork", "waitpid", "pipe", "dup2", "alarm"] }
```

The cost is that the package manifest says it uses C although only a test does; there is no
`test_ffi`.

## Closures that take the module

Rust test helpers take `impl FnOnce(&mut Module, Local) -> Expr` to build a body inside a helper
that allocates around it (`clock_handler`, `suspend_main`). A closure literal passed to a
`(mut Module) -> Expr` parameter works when the helper calls it once (`assert_tests.blood`), but
not when the body needs locals the helper allocated before it. Workaround: two-step helpers
(`declare_clock_handler` allocates and returns the locals, the caller builds the body,
`define_clock_handler` defines it).

## Lints that read names or shapes

- `sleep_in_test` warns on a call of any function named `sleep`, even one that only builds IR
  (`sleep(h, clock, ms) -> Expr`). Workaround: `call_sleep`.
- `large_copy_struct` refuses `@derive(Copy)` on a test `Kit` of fourteen IDs (80 bytes).
  Workaround: no `Copy`; parameters borrow anyway.
- `shadowed_param` refuses `let m = m.clone()`. Workaround: another name (`looped`).
- `conditional_assert` refuses a data-driven test whose every `assert` sits in a branch.
  Workaround: collect the failing cases, then `assert failing == none`.
- `moved_read_param` on `Options { runtime }` with a read parameter `runtime`: `runtime.clone()`.

## No imports in tests

Every IR constructor is `emela.core.build.int(..)`, `emela.core.TypeId.INT`. Each test file has
a few `priv fn` wrappers (`int`, `var`, `call`, `bin`) and `priv const` types instead.

## `assert` is an exit path for a live `linear` value

Found in the refactoring pass (the linear `emit.Block`). An `assert` in a function that holds a
`linear` value refuses the function, as a `return` would:

```blood
let body = e.open("function f() {")
assert variant.tys.len() == variant.fields.len()   // linear_not_consumed: `body`
e.close(move body, "}")
```

Workaround: the checks of an invalid IR move to the entry as `requires` (`variants_typed`,
`escape_arms_valid`), before any block is open.

## `requires` cannot read a `move` linear parameter

```blood
pub fn Emitter.dedent(mut e: Emitter, move b: Block) requires e.indent == b.depth + 1 { .. }
// linear_not_consumed: `b`
```

The same clause on a borrowed `b: Block` (`Emitter.middle`) is accepted. Workaround: `dedent`
destructures the block first and checks the depth with `assert`.
