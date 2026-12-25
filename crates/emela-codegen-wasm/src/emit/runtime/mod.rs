//! The WASM runtime, emitted into the same module as the program.
//!
//! It holds the Perceus allocator (`alloc`, `dup`, `drop` with the iterative free list), the
//! string and integer conversions, the evidence tables and the WASI 0.3 host calls
//! (`write-via-stream` for `dbg` and the test output, `exit-with-code`, plus the Console, Env,
//! Random and Clock.now wrappers). It is written with
//! `wasm-encoder` like the rest of the module, so the backend has no external toolchain.
//!
//! Memory layout (see `crate::emit::layout`): a 16-byte object header (rc, aux, descriptor,
//! padding) then 8-byte slots. Static data (descriptors, string literals, nullary constructors,
//! capture-less closures) has `rc == 0` and is never counted.
//!
//! The runtime is split by feature. Each module owns its entries of `FUNCS`, its locals, its
//! static data and its lowering; `MODULES` is the whole registration list, in definition order.

use super::layout::{CPBUF, DIGITS, DIGITS64, FUTUREBUF, HOSTBUF, JSONBUF, NEWLINE, PAGE, WAITBUF};
use super::*;
use wasm_encoder::{InstructionSink, ValType};

/// A runtime function: its name and wasm signature.
pub(super) type Sig = (&'static str, &'static [ValType], &'static [ValType]);

/// One runtime module: its functions, the locals of each, its static data and its lowering.
pub(super) struct RuntimeModule {
    funcs: &'static [Sig],
    locals: fn(&str) -> Vec<(u32, ValType)>,
    /// Writes the module's static data before any runtime body is emitted, and records the
    /// offsets in `Builder::rt_data` for the lowering to read.
    setup: fn(&mut Builder),
    emit: fn(&mut Builder, &str, &mut InstructionSink) -> bool,
    /// Whether the module is part of the output at all. The Float runtime is heavy (the exact
    /// decimal of `to_string`), so it is only added when the program uses a Float builtin; a
    /// module without Float keeps the same bytes.
    used: fn(&Builder) -> bool,
}

fn always(_: &Builder) -> bool {
    true
}

mod alloc;
pub(crate) mod array;
mod constant;
mod defect;
pub(super) mod fiber;
mod notes;
pub(super) mod number;
mod protocol;
pub(super) mod text;
pub(super) mod wasi;

/// Every runtime module, in definition order.
///
/// A new feature (Float, the file system, scheduling, ...) adds its own module with `FUNCS`,
/// `locals`, `setup` and `emit`, and appends one entry here. The order of the existing
/// entries must not change, so function indices and the emitted bytes stay stable.
const MODULES: &[RuntimeModule] = &[
    RuntimeModule {
        funcs: alloc::FUNCS,
        locals: alloc::locals,
        setup: alloc::setup,
        emit: alloc::emit,
        used: always,
    },
    RuntimeModule {
        funcs: text::string::FUNCS,
        locals: text::string::locals,
        setup: no_setup,
        emit: text::string::emit,
        used: always,
    },
    RuntimeModule {
        funcs: number::option::FUNCS,
        locals: number::option::locals,
        setup: no_setup,
        emit: number::option::emit,
        used: always,
    },
    RuntimeModule {
        funcs: text::show::FUNCS,
        locals: text::show::locals,
        setup: no_setup,
        emit: text::show::emit,
        used: always,
    },
    RuntimeModule {
        funcs: wasi::host::FUNCS,
        locals: wasi::host::locals,
        setup: no_setup,
        emit: wasi::host::emit,
        used: always,
    },
    RuntimeModule {
        funcs: defect::FUNCS,
        locals: defect::locals,
        setup: no_setup,
        emit: defect::emit,
        used: always,
    },
    RuntimeModule {
        funcs: protocol::FUNCS,
        locals: protocol::locals,
        setup: no_setup,
        emit: protocol::emit,
        used: always,
    },
    RuntimeModule {
        funcs: number::numeric::FUNCS,
        locals: number::numeric::locals,
        setup: no_setup,
        emit: number::numeric::emit,
        used: always,
    },
    RuntimeModule {
        funcs: number::float::FUNCS,
        locals: number::float::locals,
        setup: no_setup,
        emit: number::float::emit,
        used: number::float::used,
    },
    RuntimeModule {
        funcs: text::unicode::FUNCS,
        locals: text::unicode::locals,
        setup: text::unicode::setup,
        emit: text::unicode::emit,
        used: always,
    },
    RuntimeModule {
        funcs: constant::FUNCS,
        locals: constant::locals,
        setup: no_setup,
        emit: constant::emit,
        used: always,
    },
    RuntimeModule {
        funcs: notes::FUNCS,
        locals: notes::locals,
        setup: no_setup,
        emit: notes::emit,
        used: always,
    },
    RuntimeModule {
        funcs: wasi::console::FUNCS,
        locals: wasi::console::locals,
        setup: no_setup,
        emit: wasi::console::emit,
        used: wasi::console::used,
    },
    RuntimeModule {
        funcs: wasi::env::FUNCS,
        locals: wasi::env::locals,
        setup: no_setup,
        emit: wasi::env::emit,
        used: wasi::env::used,
    },
    RuntimeModule {
        funcs: wasi::args::FUNCS,
        locals: wasi::args::locals,
        setup: no_setup,
        emit: wasi::args::emit,
        used: wasi::args::used,
    },
    RuntimeModule {
        funcs: wasi::canon::FUNCS,
        locals: wasi::canon::locals,
        setup: no_setup,
        emit: wasi::canon::emit,
        used: wasi::canon::used,
    },
    RuntimeModule {
        funcs: wasi::random::FUNCS,
        locals: wasi::random::locals,
        setup: no_setup,
        emit: wasi::random::emit,
        used: wasi::random::used,
    },
    RuntimeModule {
        funcs: wasi::clock::FUNCS,
        locals: wasi::clock::locals,
        setup: no_setup,
        emit: wasi::clock::emit,
        used: wasi::clock::used,
    },
    RuntimeModule {
        funcs: fiber::sched::FUNCS,
        locals: fiber::sched::locals,
        // The scheduler's cells are allocated by `emit::suspend::prepare`.
        setup: no_setup,
        emit: fiber::sched::emit,
        used: super::suspend::used,
    },
    RuntimeModule {
        funcs: fiber::async_bridge::FUNCS,
        locals: fiber::async_bridge::locals,
        setup: no_setup,
        emit: fiber::async_bridge::emit,
        used: fiber::async_bridge::used,
    },
    RuntimeModule {
        funcs: wasi::fs::FUNCS,
        locals: wasi::fs::locals,
        // The plan's cells are allocated by `wasi::fs::prepare`, before the index space is assigned.
        setup: no_setup,
        emit: wasi::fs::emit,
        used: wasi::fs::used,
    },
    RuntimeModule {
        funcs: wasi::tcp::FUNCS,
        locals: wasi::tcp::locals,
        setup: no_setup,
        emit: wasi::tcp::emit,
        used: wasi::tcp::used,
    },
    RuntimeModule {
        funcs: fiber::attempt::FUNCS,
        locals: fiber::attempt::locals,
        setup: no_setup,
        emit: fiber::attempt::emit,
        used: |b| b.uses_attempt(),
    },
    RuntimeModule {
        funcs: wasi::http::FUNCS,
        locals: wasi::http::locals,
        // The plan's cells are allocated by `wasi::http::prepare`, before the index space is assigned.
        setup: no_setup,
        emit: wasi::http::emit,
        used: wasi::http::used,
    },
    RuntimeModule {
        funcs: text::bytes::FUNCS,
        locals: text::bytes::locals,
        setup: no_setup,
        emit: text::bytes::emit,
        used: text::bytes::used,
    },
    RuntimeModule {
        funcs: fiber::FUNCS,
        locals: fiber::locals,
        // The fiber runtime's statics belong to `emit::suspend::prepare`, like the scheduler's.
        setup: no_setup,
        emit: fiber::emit,
        used: super::suspend::used,
    },
    RuntimeModule {
        funcs: array::FUNCS,
        locals: array::locals,
        setup: no_setup,
        emit: array::emit,
        used: |b| b.uses_arrays(),
    },
    RuntimeModule {
        funcs: fiber::line::FUNCS,
        locals: fiber::line::locals,
        setup: no_setup,
        emit: fiber::line::emit,
        used: fiber::line::used,
    },
    RuntimeModule {
        funcs: fiber::kernel::FUNCS,
        locals: fiber::kernel::locals,
        setup: no_setup,
        emit: fiber::kernel::emit,
        used: fiber::kernel::used,
    },
    // Appended last, so a program that does not change ASCII case keeps every function index (and
    // the bytes) of the modules before this one.
    RuntimeModule {
        funcs: text::ascii::FUNCS,
        locals: text::ascii::locals,
        setup: no_setup,
        emit: text::ascii::emit,
        used: text::ascii::used,
    },
    // Drop specialisation's block drop (C3/PR-027), also appended last: a program without a
    // specialised drop keeps every function index (and the bytes) of the modules before this one.
    RuntimeModule {
        funcs: alloc::DROP_BLOCK_FUNCS,
        locals: alloc::drop_block_locals,
        setup: no_setup,
        emit: alloc::emit,
        used: alloc::drop_block_used,
    },
    // The unsigned integer types, appended last for the same reason: a program that does not use
    // them keeps every function index (and the bytes) of the modules before this one.
    RuntimeModule {
        funcs: number::unsigned::FUNCS,
        locals: number::unsigned::locals,
        setup: no_setup,
        emit: number::unsigned::emit,
        used: number::unsigned::used,
    },
];

/// Reserves the runtime functions in the function index space.
pub(crate) fn register(b: &mut Builder) {
    if number::float::used(b) {
        number::float::prepare(b);
    }
    fiber::async_bridge::prepare(b);
    wasi::fs::prepare(b);
    wasi::http::prepare(b);
    for module in MODULES {
        if !(module.used)(b) {
            continue;
        }
        for (name, params, results) in module.funcs {
            let ty = b.ty(params.to_vec(), results.to_vec());
            let index = b.imports.len() as u32 + b.defs.len() as u32;
            b.defs.push(ty);
            b.rt.insert(name, index);
        }
    }
}

/// The `setup` of a module without static data.
fn no_setup(_: &mut Builder) {}

/// `n` i32 locals. Their indices start after the parameters; each `locals` arm names them in a
/// comment, in index order.
pub(super) fn i32s(n: u32) -> Vec<(u32, ValType)> {
    vec![(n, ValType::I32)]
}

fn rt(b: &Builder, name: &'static str) -> u32 {
    b.rt_calls.borrow_mut().insert(name);
    b.rt[name]
}

/// Writes the static data of every module, then emits every runtime function body, in `MODULES`
/// order.
///
/// The Float, Bytes, Array, Unicode and ASCII runtimes are a set of independent entry points, so a
/// program that calls one does not pay for the others: only the functions the emitted bodies
/// reach from [`Builder::rt_used`] keep their body, and every other one becomes a trap. The
/// function index does not move (the frame of a runtime call is decided in `register`), and the
/// trapped ones are only named by bodies the program cannot run, so the calls validate.
pub(crate) fn emit(b: &mut Builder) {
    for module in MODULES {
        (module.setup)(b);
    }
    // The runtime functions already emitted bodies name (the IR, the state machines and the
    // runtime modules before this one). A trimmable module keeps the closure of these roots over
    // the calls its own bodies make.
    let mut roots: FxHashSet<&'static str> = b.rt_used.clone();
    for module in MODULES {
        if !(module.used)(b) {
            continue;
        }
        let mut bodies = Vec::with_capacity(module.funcs.len());
        let mut module_calls: FxHashMap<&'static str, FxHashSet<&'static str>> =
            FxHashMap::default();
        for (name, ..) in module.funcs {
            // The calls a body makes are the body's edges in the runtime call graph. Clearing the
            // set first keeps the calls of the bodies emitted before this one out of them.
            b.rt_calls.borrow_mut().clear();
            let mut f = WasmFunction::new((module.locals)(name));
            {
                let mut ins = f.instructions();
                let handled = (module.emit)(b, name, &mut ins);
                if !handled {
                    b.internal(format!("no lowering for runtime function `{name}`"));
                }
                ins.end();
            }
            module_calls.insert(name, std::mem::take(&mut *b.rt_calls.borrow_mut()));
            bodies.push((name, f));
        }
        let needed = reachable_runtime(&roots, &module_calls);
        if trimmable(module) {
            for (name, f) in bodies {
                b.bodies
                    .push(if needed.contains(name) { f } else { stub() });
            }
        } else {
            b.bodies.extend(bodies.into_iter().map(|(_, f)| f));
        }
        // The calls of the bodies the roots reach are the roots of the modules after this one (a
        // body may name a function of a later module: the string runtime's `str_split` names the
        // grapheme functions). A call of a body the roots do not reach stays out: the body is
        // emitted but no reachable code runs it.
        for name in &needed {
            if let Some(calls) = module_calls.get(name) {
                roots.extend(calls.iter().copied());
            }
        }
    }
}

/// Whether a module's bodies are gated by their call graph. These runtimes are independent entry
/// points (a program that shows a Float does not parse one), so trimming them cannot leave a
/// reachable call to a trap. The other modules keep every body: they share helpers, host imports
/// or an exported function (`cabi_realloc`).
fn trimmable(module: &RuntimeModule) -> bool {
    [
        number::float::FUNCS,
        text::bytes::FUNCS,
        array::FUNCS,
        text::unicode::FUNCS,
        text::ascii::FUNCS,
    ]
    .iter()
    .any(|funcs| std::ptr::eq(*funcs, module.funcs))
}

/// The functions reachable from `roots` through the call graph `calls` of one module.
fn reachable_runtime(
    roots: &FxHashSet<&'static str>,
    calls: &FxHashMap<&'static str, FxHashSet<&'static str>>,
) -> FxHashSet<&'static str> {
    let mut needed = FxHashSet::default();
    let mut work: Vec<&'static str> = roots.iter().copied().collect();
    while let Some(name) = work.pop() {
        if !needed.insert(name) {
            continue;
        }
        if let Some(next) = calls.get(name) {
            work.extend(next.iter().copied());
        }
    }
    needed
}

/// The body of a runtime function the program cannot reach: it keeps the function's index for
/// the calls that name it, and traps if one ever runs.
pub(crate) fn stub() -> WasmFunction {
    let mut f = WasmFunction::new(Vec::<(u32, ValType)>::new());
    {
        let mut ins = f.instructions();
        ins.unreachable();
        ins.end();
    }
    f
}
