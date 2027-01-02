//! Emits WebAssembly from the Heap IR (spec chapter 16, Tier 1).
//!
//! [`compile`] runs the whole pipeline from lowered Core IR: monomorphisation
//! (`emela_core::monomorphize_from`, from the entry), the Flow IR (`emela_lir::from_core`), the
//! Heap IR passes (`emela_lir::to_heap`: closure conversion, explicit defects, the suspend state
//! machines and reference counting) and then this crate's emitter, which follows the Heap IR
//! mechanically, like `emela-codegen-c` does for C.
//!
//! The WASM runtime is emitted into the same module (Perceus reference counting on linear memory,
//! strings, the numeric conversions and the runtime operations) and the host is WASI 0.3, so the
//! output is a component exporting `wasi:cli/run@0.3.0`, run with an external engine
//! (`wasmtime`). An HTTP service exports `handle` of `wasi:http/handler@0.3.0` instead
//! (`emit::runtime::wasi::http`), run with `wasmtime serve`.
//!
//! The target supports the WASI hosts the bundled `Std` handlers use (Console, Env, Random,
//! Clock.now and Clock.sleep), and suspending functions are compiled as state machines with heap
//! frames (`emit::suspend`). The scheduler is written in Emela (`Rootstock.Scheduler`); what it needs
//! of the target is in `emit::runtime::kernel`, and the launch and the waits for the host in
//! `emit::runtime::launch`. A sleep starts `wasi:clocks/monotonic-clock.wait-for` as an asynchronous
//! subtask, and the launch waits on its waitable set only when no code can go on. External functions outside the
//! bundled `Std` hosts are the unsupported part of the target (spec `[target.wasm.external]`); a
//! stalling run is unwound as interrupted (spec 14.5). The Unicode tables for grapheme clusters
//! (UAX #29, Unicode 17.0.0) are part of the runtime.

mod check;
mod component;
mod emit;
mod std_host;

pub use self::emit::layout;

use emela_core::FnId;

/// What the generated `wasi:cli/run@0.3.0` export runs.
#[derive(Debug, Clone)]
pub enum Entry {
    /// The entry module's `main` (an exported fn named `main`). Without one, the program does
    /// nothing. For an HTTP service (`emela_core::Module::http_service`), the fn that
    /// `@entry(Http.serve)` made instead, run for each request by the exported `handle` of
    /// `wasi:http/handler@0.3.0` (`[target.wasm.output]`).
    Main,
    /// Test functions (spec 13.4), called one by one in order. Each result is written to stdout
    /// as a line of [`TEST_EVENT_PREFIX`] and JSON, the protocol of the JS test runner: `{"event":
    /// "result", "name": …, "outcome": "ok" | "defect" | "error" | "interrupted", "message": …}`,
    /// then `{"event": "done"}`. `message` is the defect or the error's display (the name only
    /// when the error's type does not satisfy Show). It is left out for `ok` and `interrupted`.
    /// When showing the error raises a defect, that defect's message is reported instead and
    /// cleared, so the next test does not observe it (the C runtime's `em_test_result` does the
    /// same). The defect of a failed assert also has `"location"` (`[test.assert]`). The protocol
    /// is internal between the module and `emela test`, so the spec only fixes what `emela test`
    /// shows (`[cmd.test.output]`, `[cmd.test.outcome]`).
    Tests(Vec<TestEntry>),
}

/// A test function of [`Entry::Tests`].
#[derive(Debug, Clone)]
pub struct TestEntry {
    /// The name shown in the results.
    pub name: String,
    /// The test function in the Core module. It takes no arguments.
    pub function: FnId,
}

/// The start of a test result line (the same as the JS test runner's).
pub const TEST_EVENT_PREFIX: &str = "\u{1e}emela-test ";

/// Which representation choices the emitter makes.
///
/// By default the emitter holds eligible records and tuples by value (`values`), and stores array
/// elements boxed (`aggregate_arrays` off). [`WasmOptions::boxed`] returns the representation used
/// before E1 step 6: both options off, every record and tuple in a heap box.
#[derive(Debug, Clone, Copy)]
pub struct WasmOptions {
    /// E1 steps 2–6: hold eligible records and tuples by value (a span of WASM locals or
    /// parameters, one per scalar leaf) instead of allocating a heap object per value, and flatten
    /// the signature of every call of a function type whose parameters or result are held by
    /// value: a direct call, `call_indirect`, a closure's non-environment parameters, a
    /// non-suspending effect operation, and a suspending function or operation implementation.
    ///
    /// On by default since E1 step 6. The measurement behind the default: the WASM size is
    /// neutral and the allocations and the memory high-water mark fall. Use [`WasmOptions::boxed`]
    /// for the representation from before step 6,
    /// or set this field to `false` in a struct update
    /// (`WasmOptions { values: false, ..Default::default() }`).
    ///
    /// A value held in locals is boxed at a boundary that stores a reference and unboxed when it
    /// is read back: a list head, an enum payload field, a closure capture and environment slot,
    /// `Any`, and an array element. A variable live across a suspension is saved as one frame slot
    /// per scalar leaf, and the restore path reads the leaves back in order.
    ///
    /// Two results stay boxed: a result of more than one leaf of a suspending function or
    /// operation, or of a call that may suspend (the runtime's resume channel carries one word),
    /// and a function value passed to a fiber operation together with its parameters and result
    /// (the runtime carries one word). The entry thunk, exports, externals, constants and error
    /// shows keep the boxed form, so a type used in one of those places stays boxed everywhere.
    pub values: bool,
    /// E2 step 2: store an array element that is an all-scalar record or tuple inline (one
    /// 8-byte slot per scalar leaf) instead of a reference to a separately allocated box.
    ///
    /// Off by default. The eligibility and flattened element layout come from the shared
    /// `emela_lir::ArrayElementForm`; the descriptor's stride and element box descriptor use the
    /// same layout as the C runtime contract. Nested all-scalar records expand in place when
    /// `values` is on (the by-value boxed form is the flat leaf span); with `values` off they stay
    /// boxed because the boxed form stores nested fields as references. Construction (`from_list`,
    /// `fill`, `map_range`), `Array.set`, `slice`, `concat` and `copy` copy the element's slots and
    /// never allocate one box per element. Elements that contain a reference are rejected (there is
    /// no per-field drop map).
    ///
    /// With `values` also on, `ArrayGetOr` and `ArrayLoadUnchecked` whose destination is held by
    /// value read the element directly: the bounds test is the same as the boxed lowering's (none
    /// for the unchecked form), each scalar leaf is loaded from
    /// `array + HDR + 8 + index * stride`, and no box is allocated and no reference is duped.
    /// `Array.get` still boxes the element because its `Option` payload is one reference, and
    /// `Array.to_list` still boxes each element because a list head is a reference.
    pub aggregate_arrays: bool,
}

impl Default for WasmOptions {
    /// The representation Emela builds by default since E1 step 6: records and tuples that the
    /// emitter can hold in locals are held by value, and array elements stay boxed.
    fn default() -> Self {
        WasmOptions {
            values: true,
            aggregate_arrays: false,
        }
    }
}

impl WasmOptions {
    /// The boxed representation from before E1 step 6: no record or tuple is held by value and
    /// every array element is a reference to a heap box.
    ///
    /// For a test that compares the default build with the old representation, and for a tool
    /// that needs the old emitted bytes.
    pub const fn boxed() -> Self {
        WasmOptions {
            values: false,
            aggregate_arrays: false,
        }
    }
}

/// The output of [`compile`].
#[derive(Debug, Clone)]
pub struct WasmOutput {
    /// The encoded component (`main.wasm`), exporting `wasi:cli/run@0.3.0`.
    pub module: Vec<u8>,
    /// 線形メモリの確定した配置（`emit/layout.rs`）．出力と同じモジュールから
    /// `wasmparser` で読み取った値と突き合わせられる。
    pub layout: layout::Layout,
}

/// Why a program cannot be compiled to WASM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WasmError {
    pub kind: WasmErrorKind,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WasmErrorKind {
    /// A construct the WASM target cannot emit yet (an external without a bundled host,
    /// spec `[target.wasm.external]`).
    Unsupported,
    /// A `suspend fn` external function with `@external(wasm, ...)`. WASM reports it
    /// without a code (`[target.wasm.external]`).
    SuspendExternal,
    /// A bug in the compiler (the IR failed a verifier, ...).
    Internal,
}

impl WasmError {
    fn new(kind: WasmErrorKind, message: impl Into<String>) -> Self {
        WasmError {
            kind,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for WasmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// Compiles lowered Core IR (self tail calls loopified, as `emela_core::lower` leaves it) to WASM.
pub fn compile(core: &emela_core::Module, entry: &Entry) -> Result<WasmOutput, Vec<WasmError>> {
    compile_with(core, entry, true)
}

/// [`compile`] with the LIR optimisation passes (`emela_lir::to_heap_with`) switched on or off.
///
/// Optimisation never changes what the program prints, its exit status or the order of effects,
/// failures and releases; a build uses this to compile the same program both ways.
pub fn compile_with(
    core: &emela_core::Module,
    entry: &Entry,
    optimize: bool,
) -> Result<WasmOutput, Vec<WasmError>> {
    compile_with_lir(core, entry, optimize, emela_lir::opt::Options::default())
}

/// [`compile_with`] with the LIR pass flags chosen by `lir_options`.
///
/// This is the entry point a test uses to compile a program with the LIR passes it chooses, rather
/// than the defaults. Optimisation never changes what the program prints, its exit status or the
/// order of effects, failures and releases, whichever LIR passes run.
pub fn compile_with_lir(
    core: &emela_core::Module,
    entry: &Entry,
    optimize: bool,
    lir_options: emela_lir::opt::Options,
) -> Result<WasmOutput, Vec<WasmError>> {
    compile_with_wasm_options(core, entry, optimize, lir_options, WasmOptions::default())
}

/// [`compile_with_lir`] with the emitter's representation choices (see [`WasmOptions`]).
///
/// The default [`WasmOptions`] holds eligible records and tuples by value (E1 step 6). This entry
/// point is for tests that compile the same program both ways and compare what it prints; pass
/// [`WasmOptions::boxed`] for the representation from before step 6.
pub fn compile_with_wasm_options(
    core: &emela_core::Module,
    entry: &Entry,
    optimize: bool,
    lir_options: emela_lir::opt::Options,
    options: WasmOptions,
) -> Result<WasmOutput, Vec<WasmError>> {
    // WASM keeps its own preparation instead of `emela_lir::prepare::prepare_with_check` because
    // an HTTP service selects the `wasi:http` export root and `Run::Service`/`WasmOptions` are
    // WASM-specific. The shared pieces (`emela_lir::from_core`, `to_heap_with_options`,
    // `analysis::reach`) stay in `emela_lir`.
    let service = matches!(entry, Entry::Main) && core.http_service;
    let roots: Vec<FnId> = match entry {
        // An HTTP service starts from the fn `@entry(Http.serve)` made: its `wasm` export is
        // `handle` of `wasi:http/handler@0.3.0` (`[lib.http-service]`).
        Entry::Main if service => core
            .functions
            .iter()
            .filter(|(_, f)| f.host_exports.iter().any(|e| e.target == "wasm"))
            .map(|(id, _)| id)
            .collect(),
        Entry::Main => core
            .functions
            .iter()
            .filter(|(_, f)| f.exported && f.name == "main")
            .map(|(id, _)| id)
            .collect(),
        Entry::Tests(tests) => tests.iter().map(|t| t.function).collect(),
    };
    let (mono, copies) = emela_core::monomorphize_from(core, &roots);
    // The Flow IR functions are the Core functions in the same order, so a test keeps the index
    // of its copy.
    let mut entry = match entry {
        // Call the monomorphized copy itself: its name and `exported` flag can differ from the
        // input's (`main[Never]` is not exported), so looking the entry up by name is fragile.
        Entry::Main if service => emit::Run::Service(copies.iter().flatten().next().map(|copy| {
            emela_lir::FnId::from_raw(la_arena::RawIdx::from(u32::from(copy.into_raw())))
        })),
        Entry::Main => emit::Run::Main(copies.iter().flatten().next().map(|copy| {
            emela_lir::FnId::from_raw(la_arena::RawIdx::from(u32::from(copy.into_raw())))
        })),
        Entry::Tests(tests) => emit::Run::Tests(
            tests
                .iter()
                .zip(copies)
                .filter_map(|(t, copy)| {
                    let index = u32::from(copy?.into_raw());
                    Some((
                        t.name.clone(),
                        emela_lir::FnId::from_raw(la_arena::RawIdx::from(index)),
                    ))
                })
                .collect(),
        ),
    };
    if let Err(errors) = emela_core::verify_monomorphic(&mono) {
        return Err(internal("monomorphisation", errors));
    }
    let mut scheduler: Vec<emela_lir::FnId> = (mono.scheduler.iter())
        .flat_map(emela_core::Scheduler::functions)
        .map(|id| emela_lir::FnId::from_raw(la_arena::RawIdx::from(u32::from(id.into_raw()))))
        .collect();
    let mut lir = emela_lir::from_core(mono).map_err(|errors| internal("from_core", errors))?;
    // The output calls a test or a copy of `main` as a host calls an exported function.
    for root in entry.roots() {
        lir.functions[root].exported = true;
    }
    // Reachability is target-independent (emela-lir), computed on the Flow IR here for the
    // diagnostics: the `suspend fn` check reports a construct the target cannot emit before the
    // Heap IR passes run. The emitter walks the Heap IR again with the same analysis, so body
    // pruning and host imports come from one set.
    let reach = emela_lir::analysis::reach::Reachability::walk(&lir, &entry.roots());
    let errors = check::unsupported(&lir, &reach);
    if !errors.is_empty() {
        return Err(errors);
    }
    emela_lir::to_heap_with_options(&mut lir, optimize, lir_options);
    if cfg!(debug_assertions)
        && let Err(errors) = emela_lir::verify(&lir)
    {
        return Err(internal("the Heap IR verifier", errors));
    }
    // Reachability pruning (off by default): remove the functions no reachable code can name and
    // replace the entry roots with their new indices. The emitter walks the pruned module.
    if lir_options.rules.prune {
        let mut roots = entry.roots();
        let own = roots.len();
        roots.extend(&scheduler);
        let reach = emela_lir::analysis::reach::Reachability::walk(&lir, &roots);
        let pruned = emela_lir::analysis::reach::prune_functions(&mut lir, &roots, &reach);
        entry.set_roots(&pruned.roots[..own]);
        scheduler = pruned.roots[own..].to_vec();
        if cfg!(debug_assertions)
            && let Err(errors) = emela_lir::verify(&lir)
        {
            return Err(internal("the Heap IR verifier", errors));
        }
    }
    emit::emit(&lir, &entry, &scheduler, options)
}

fn internal<E: std::fmt::Display>(stage: &str, errors: Vec<E>) -> Vec<WasmError> {
    let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
    vec![WasmError::new(
        WasmErrorKind::Internal,
        format!("internal error in {stage}:\n{}", lines.join("\n")),
    )]
}
