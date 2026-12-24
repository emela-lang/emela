# Porting `crates/emela-codegen-wasm`

The state of the port of the Wasm backend, the map from the Rust modules to the files here, and
the rules for filling in what is pending. Read `bloody/AGENTS.md` first; this file adds what is
specific to this package.

## Status

| Part | Rust | State |
|---|---|---|
| Pipeline (`compile*`, `Entry`, `WasmOptions`, errors) | `lib.rs` | ported (`lib.blood`) |
| Target checks | `check/` | ported |
| `Std` host table | `std_host.rs` | ported |
| Component wrapper | `component.rs` | ported (`component.blood`, `wit.blood`), byte-identical |
| Builder state, index space, gates | `emit/mod.rs` (first half) | ported (`emit.blood`) |
| Imports, statics, layout, externals | `emit/{imports,statics,layout,external}.rs` | ported |
| Module assembly and bodies | `emit/bodies.rs` | ported |
| Suspend plan and state machines | `emit/suspend.rs` | ported |
| Runtime registration | `emit/runtime/mod.rs` | ported (`emit/runtime.blood`) |
| Runtime tables and gates | every `FUNCS`, `used`, `implemented`, the `Plan`s | ported in each runtime file |
| Runtime bodies | `emit/runtime/**` | `defect`, `notes`, `constant`, `alloc`, `array`, `protocol`, `number/`, `fiber/`, `text/` ported (bodies checked against the oracle by `tests/port_*_tests.blood`); `wasi/` pending |
| IR lowering | `emit/{mod.rs second half,lower,builtins,runtimeop,values}.rs`, `FnCtx` | ported (phase 2; IR bodies checked against the oracle by `tests/{lower,builtins,suspend}_port_tests.blood`) |

What "ported" means is checked against the oracle: for programs that need nothing pending, the
type, import, function, table, export and element sections of the core module are the oracle's
(`tests/port_tests.blood`), and `component.wrap` of the oracle's core module gives the oracle's
component (`component_tests.blood`).

## Module map

Rust `src/X/mod.rs` is `X.blood` and `src/X/y.rs` is `X/y.blood`; the namespace follows the path
(`emela.codegen_wasm.emit.runtime.fiber.sched`). The Rust `impl Builder` files (`imports`,
`statics`, `external`, `bodies`, `lower`, `builtins`, `runtimeop`) are companion
functions of `Builder` and so use the namespace `emela.codegen_wasm.emit`.
The fiber runtime is the exception to "the namespace follows the path": every file of
`emit/runtime/fiber/` puts its bodies, layouts and helpers in `emela.codegen_wasm.emit.runtime.fiber`
(Rust's `use super::*` across the submodules), and only the registration hooks of `sched`, `line`,
`attempt` and `async_bridge` stay in the namespace of their file.

```text
lib.blood                    lib.rs
check.blood, check/          check/
std_host.blood               std_host.rs
component.blood, wit.blood   component.rs (+ wit/*, embedded by tools/embed_wit.sh)
emit.blood                   emit/mod.rs
emit/layout.blood            emit/layout.rs
emit/imports.blood           emit/imports.rs
emit/statics.blood           emit/statics.rs
emit/external.blood          emit/external.rs
emit/bodies.blood            emit/bodies.rs
emit/suspend.blood           emit/suspend.rs
emit/values.blood            emit/values.rs
emit/runtime.blood           emit/runtime/mod.rs
emit/runtime/<path>.blood    emit/runtime/<path>.rs
```

`emit/lower.blood`, `emit/builtins.blood` and `emit/runtimeop.blood` port the files of the same
name; the second half of `emit/mod.rs` (`assign`, `operand`, `value`, `FnCtx`) is at the end of
`emit.blood`.

## Runtime subtrees

Each subtree is one person's work: its owner edits only the files listed, and nothing else needs
to change when it is done.

| Subtree | Files (`emit/runtime/`) | Rust lines |
|---|---|---|
| core | `alloc`, `array`, `protocol` (`defect`, `notes`, `constant` are done) | 2,386 |
| text | `text`, `text/{ascii,bytes,show,string,unicode,unicode_tables}` | 4,300 |
| number | `number`, `number/{numeric,option,unsigned}`, `number/float`, `number/float/{display,limbs,parse}` | 3,071 |
| wasi | `wasi`, `wasi/{args,canon,clock,console,env,host,http,random,tcp}`, `wasi/fs`, `wasi/fs/{dir,ops,stream}` | 5,259 |
| fiber | `fiber`, `fiber/{async_bridge,attempt,deferred,interrupt,line,note,queue,run,sched,scope,sleep,strand,wait}` | 8,275 |

The unit tests of `src/emit/runtime/text/unicode.rs` (4 tests) belong to the text subtree
(`emit/runtime/text/unicode_tests.blood`); those of `src/emit/values.rs` (33) to phase 2.

### What each file already has

- `funcs()` (and `drop_block_funcs()` in `alloc`): the Rust `FUNCS` table, entry for entry. It
  decides the function indices of the whole module, so it must not change.
- `used(b, m)`, `implemented(op)`: the gates, ported.
- `locals(name)`: returns `[]` (pending).
- `emit(b, m, name, ins)`: calls `runtime.pending_body`, which emits `unreachable` and records
  `pending: port emit/runtime/<file>` in `Builder.pending`.
- `setup` (`alloc`, `text/unicode`) and `prepare` (`fiber`, `fiber/line`, `wasi/fs`, `wasi/http`)
  and `imports` (`wasi/fs`, `wasi/http`): record the pending entry and do nothing.
- The `Plan` structs, complete: `fiber.Plan`, `fiber.line.Plan`, `wasi.fs.Plan`,
  `wasi.http.Plan`. `number/float.prepare` is ported.
- The items other subtrees or the compiler call (next section), with their final signatures.

Porting a file means: replace the pending bodies with the port of the Rust file (helpers as `pub`
or `priv fn` in the file's namespace), remove the `FILE` constant and the call of
`pending_body`, and add the file's tests. Keep the signatures of the items below.

## Cross-subtree API

Runtime bodies call one another by name (`rt(b, "str_new")`, `b.rt("drop")`): the indices are
assigned centrally by `runtime.register`, so a body may name a function of any module whether it
is ported or not. Besides names, these items cross files:

| Item | Defined in | Used by |
|---|---|---|
| `alloc.out_of_memory_loud(mut b, mut ins)` | core | core (`array`), text (`string`) |
| `text.show.int64_digits(mut b, mut ins, signed)` | text | number (`unsigned`) |
| `fiber.F_NEXTF` | fiber | wasi (`console`) |
| `fiber.Plan` (`b.fiber_plan`), fields `fhead`, `cur_fiber`, `notes`, `run_over`, `call_table`, `call1_table` | fiber | core (`defect`, `protocol`), wasi (`console`), compiler (`lower`) |
| `fiber.prepare(mut b, m)` | fiber | compiler (`Builder.build`) |
| `fiber.attempt.success_desc(mut b, repr)`, `frame_desc(mut b)`, `CAUSE_FAIL`, `CAUSE_DIE` | fiber | compiler (`lower`) |
| `array.elem_at(mut ins, a, i)`, `elems_are_refs`, `stride_of`, `refs_of_desc` (ported) | core | compiler (`builtins`) |
| `wasi.fs.imports(mut b)`, `wasi.http.imports(mut b)`, `wasi.http.task_return(mut b)` | wasi | compiler (`Builder.build`, `bodies`) |
| `wasi.fs.Plan` (`b.fs_plan`), `wasi.http.Plan` (`b.http_plan`) | wasi | wasi (`canon`) |
| `suspend.Plan` (`b.sus`) | compiler (ported) | core, fiber, wasi |
| `Builder` methods: `rt`, `string_literal`, `alloc_static`, `write_u32`, `desc`, `nullary`, `option_consts`, `call_ty`, `host_import`, the WASI imports, the `uses_*` gates | compiler (ported) | every subtree |
| `emit.G_*`, `HDR`, `DESC_*`, `CONST_*`, `mem`, `val`, `repr_code`, `layout.*` | compiler (ported) | every subtree |

Within a subtree, items cross files freely (`text.string.append_cell`, `fiber.sched.cell`, the
record layouts of `fiber/mod.rs`); the owner makes them `pub`.

## Conventions

- The module is not part of the builder. The Rust `Builder<'m>` borrows `m: &'m Module`; a Blood
  struct holds no view, so every function that reads the module takes it as a parameter right
  after the builder: `emit(mut b, m, name, mut ins)`, `b.uses_arrays(m)`, `b.signature(m, f)`,
  `b.repr(m, ty)`. This is the convention of `emela.codegen_js.emit`. A runtime hook gets `m`
  whether it reads it or not, so that the dispatch is uniform.
- The function being emitted is not part of `FnCtx`. The Rust `FnCtx<'a>` borrows `f: &'a
  Function` (and the state machines' `Mcx` borrows the builder, the function and the context);
  here `f` is a parameter next to the context: `b.value(m, f, mut cx, mut ins, dst, value)`. The
  Rust field `FnCtx::local` is `FnCtx.locals` (the method `local(v)` keeps the name).
- `ins: &mut InstructionSink` is `mut ins: bwasm.Sink`; a body is `bwasm.Function.new(locals)`
  and its sink is `f.sink`. `bwasm` writes the same bytes as `wasm-encoder` 0.261.
- A runtime module is a variant of `runtime.RuntimeModule`, in the Rust `MODULES` order, and each
  hook (`funcs`, `locals`, `setup`, `emit`, `used`, `trimmable`) is a `match` that calls the
  module's function of the same name (Blood keeps no function pointer in a field or a `const`).
  A new runtime module appends a variant and an arm in each hook.
- Two ways to name a runtime function, as in Rust: `b.rt(name)` records a root (the IR bodies, and
  the runtime bodies that Rust writes with `b.rt`), `runtime.rt(mut b, name)` records an edge of
  the runtime call graph (`rt_calls`, a `RefCell` in Rust). Keep whichever the Rust code uses: the
  trimming of `Float`, `Bytes`, `Array`, `Unicode` and `ASCII` depends on it.
- Maps keyed by `&'static str` are `Map<str, _>`/`Set<str>`. No output depends on their
  iteration order. `Builder.type_map` is keyed by `emit.type_key(params, results)` and
  `import_map` by `emit.import_key(module, name)`, because `bwasm.ValType` has no `Hash`.
- IDs are the `emela.lir` ones (`FnId.from_index(i)`, `id.index()`); a Core `FnId` becomes a LIR
  one by its index, as in Rust.
- `Builder.fn_index(id)` is `Builder.fn_index_of(id)` (a method cannot share the field's name).
  `suspend.Plan.resume_table(r)` is `resume_table_of(r)` for the same reason.
- Port only: `Builder.pending(what)` and `CoreOutput.pending`. A pending part emits a trapping
  body or does nothing, and says so there. Remove each use with the part it marks; the field goes
  when the list is empty.
- Rust `debug_assert!`/`expect` become `assert`, and `unreachable!` becomes `assert false`.

## Testing

From `bloody/`: `blood test emela/codegen_wasm`. `wasmtime` 50 is on `PATH` (override with
`EMELA_WASMTIME`); the run tests run it with `-S p3=y`, as `tests/common/mod.rs` does.

- The Rust tests are in `tests/<dir>/<file>_tests.blood`. Those that cannot pass yet are
  `@skip("pending: <what>")`, with `<what>` naming what they wait for (`runtime <subtree>`, or a
  limit outside this package). When a subtree is done, remove its name from the reasons, and the
  `@skip` when nothing is left. The phase 2 parts (IR lowering, values, state machines) are done.
- `tests/corpus_port_tests.blood` compares the core module of every program of the native
  target's corpus (`crates/emela-codegen-c/tests/programs`) that the oracle builds for Wasm with
  the oracle's, byte for byte.
- Byte parity with the oracle without running anything: `tests.common.build_core(src)` lowers
  `src` as `emela build --target wasm` does and returns the core module with `pending` and the
  runtime names; `tests.common.oracle_core(name, src)` builds `src` with the oracle and takes the
  first module of its component (the component keeps it byte for byte); `tests.common.core_diff`
  lists the sections and the bodies (named by runtime function) that differ. `to_core(src)` is the
  same with the lowering the Rust tests use.
- Static data is allocated in emission order: the `prepare`s, then the IR bodies, then each runtime
  module's `setup` and bodies in `MODULES` order. A body that holds a static address matches the
  oracle only when everything emitted before it matches, so compare a subtree's bodies on programs
  whose earlier parts are ported, or compare the instructions other than the `i32.const` of a
  static address. The function indices and types do not move: they come from the registration.
- The oracle is `~/.cache/bloody-emela/emela-oracle-cc709495` (override with `EMELA_ORACLE`).

## Ordering between subtrees

- No subtree waits for another to compile or to be tested by `core_diff`.
- A program that prints needs core and text (`alloc`, `str_*`, `debug_print`) to run; every run
  test needs those. Fiber needs core's `defect` and `protocol` to run
  a suspending program, and wasi's `console` reads `fiber.Plan`.
- Byte parity of a later module's bodies needs the earlier modules' static data (see Testing):
  core's `alloc.setup` comes first, then text, number, wasi's `host`, core's `defect`/`protocol`.
