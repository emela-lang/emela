//! The shared pipeline from lowered Core IR to the `RefCounted` Heap IR for native backends.
//!
//! This is the part of `emela-codegen-c::compile_with_values_and_lir` (and any other native
//! backend using the C ABI) that does not belong to an emitter: resolve the entry roots (`main`
//! and `@export(c, ...)` functions, or tests), monomorphise, convert to the Flow IR, run the
//! backend's Flow IR check (before the Heap IR passes, so the diagnostics are about what the
//! entry reaches), lower to the Heap IR, verify and prune. Backends own only their emitter and
//! the mapping of [`ErrorKind`] to their own diagnostic type.
//!
//! Validation is supplied as a callback [`prepare_with_check`] so that `emela-lir` does not depend
//! on the backend crates that call it.

use crate::FnId;
use emela_core::{FnId as CoreFnId, Scheduler};

/// What runs the program.
#[derive(Debug, Clone)]
pub enum Entry {
    /// The entry module's `main` (an exported fn named `main`) and exported fns (`target == "c"`).
    /// Without a `main`, the program does nothing.
    Main,
    /// Test functions (spec 13.4), called one by one in order.
    Tests(Vec<TestEntry>),
}

/// A test function of [`Entry::Tests`].
#[derive(Debug, Clone)]
pub struct TestEntry {
    /// The name shown in the results.
    pub name: String,
    /// The test function in the Core module. It takes no arguments.
    pub function: CoreFnId,
}

/// What the compiled output calls first: `main` and the exported fns (`[target.native.export]`,
/// selected from `host_exports` with `target == "c"`), or the test functions.
#[derive(Debug, Clone)]
pub enum Run {
    Main(Option<FnId>, Vec<(FnId, Vec<String>)>),
    Tests(Vec<(String, FnId)>),
}

impl Run {
    /// The functions the output calls first: `main`, then the exports, or the tests in order.
    pub fn roots(&self) -> Vec<FnId> {
        match self {
            Run::Main(main, exports) => main
                .iter()
                .copied()
                .chain(exports.iter().map(|(id, _)| *id))
                .collect(),
            Run::Tests(tests) => tests.iter().map(|&(_, id)| id).collect(),
        }
    }

    /// Replaces the roots with their indices after
    /// [`prune_functions`](crate::analysis::reach::prune_functions), in the same order as
    /// [`Run::roots`] returned them.
    pub fn set_roots(&mut self, roots: &[FnId]) {
        let mut roots = roots.iter().copied();
        match self {
            Run::Main(main, exports) => {
                if main.is_some() {
                    *main = roots.next();
                }
                for (id, _) in exports {
                    *id = roots.next().expect("an export is a root");
                }
            }
            Run::Tests(tests) => {
                for (_, id) in tests {
                    *id = roots.next().expect("a test is a root");
                }
            }
        }
    }
}

/// Options of the shared LIR pipeline.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub optimize: bool,
    pub lir_options: crate::opt::Options,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            optimize: true,
            lir_options: crate::opt::Options::default(),
        }
    }
}

/// Why the pipeline cannot produce a `RefCounted` LIR module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// A feature the target does not support yet.
    Unsupported,
    /// An external function or export takes or returns a boundary type the target rejects (E5204).
    BoundaryType,
    /// A bug in the compiler (the IR failed a verifier, ...).
    Internal,
}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Error {
            kind,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// The result of [`prepare`]: the `RefCounted` LIR and the entry descriptors.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub lir: crate::Module,
    pub entry: Run,
    pub scheduler: Vec<FnId>,
}

/// The Flow IR function of a Core function.
fn lir_id(id: CoreFnId) -> FnId {
    FnId::from_raw(la_arena::RawIdx::from(u32::from(id.into_raw())))
}

fn internal<E: std::fmt::Display>(stage: &str, errors: Vec<E>) -> Vec<Error> {
    let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
    vec![Error::new(
        ErrorKind::Internal,
        format!("internal error in {stage}:\n{}", lines.join("\n")),
    )]
}

/// Runs the shared pipeline with no backend-specific Flow IR check.
pub fn prepare(
    core: &emela_core::Module,
    entry: &Entry,
    options: Options,
) -> Result<Prepared, Vec<Error>> {
    prepare_with_check(core, entry, options, |_: &crate::Module| {
        Vec::<Error>::new()
    })
}

/// [`prepare`] with a check on the Flow IR, run before the Heap IR passes.
///
/// A native backend passes its own Flow IR check here, so the check runs on the Flow IR
/// before the Heap IR passes and its diagnostics stay with the backend that owns them.
pub fn prepare_with_check<E: Into<Error>>(
    core: &emela_core::Module,
    entry: &Entry,
    options: Options,
    check: impl Fn(&crate::Module) -> Vec<E>,
) -> Result<Prepared, Vec<Error>> {
    // With `Entry::Main`, main (if any) comes first, then the exported fns (`[target.native.export]`).
    let mains: Vec<CoreFnId> = match entry {
        Entry::Main => core
            .functions
            .iter()
            .filter(|(_, f)| f.exported && f.name == "main" && f.host_exports.is_empty())
            .map(|(id, _)| id)
            .collect(),
        Entry::Tests(tests) => tests.iter().map(|t| t.function).collect(),
    };
    let exports: Vec<(CoreFnId, Vec<String>)> = match entry {
        Entry::Main => core
            .functions
            .iter()
            .filter_map(|(id, f)| {
                let names: Vec<String> = f
                    .host_exports
                    .iter()
                    .filter(|x| x.target == "c")
                    .map(|x| x.name.clone())
                    .collect();
                (f.exported && !names.is_empty()).then_some((id, names))
            })
            .collect(),
        Entry::Tests(_) => Vec::new(),
    };
    let roots: Vec<CoreFnId> = mains
        .iter()
        .copied()
        .chain(exports.iter().map(|(id, _)| *id))
        .collect();
    // A generic root (a test whose inferred type has type parameters) is instantiated too. One
    // that cannot be (it takes arguments) is reported rather than skipped. `main` is taken from
    // the copies, not looked up by name: the copy of a generic `main` is not exported and its name
    // carries the type arguments.
    let (mono, copies) = emela_core::monomorphize_from(core, &roots);
    let mut copied = Vec::with_capacity(roots.len());
    for (&root, copy) in roots.iter().zip(copies) {
        match copy {
            // The Flow IR functions are the Core functions in the same order, so a root keeps the
            // index of its copy.
            Some(copy) => copied.push(lir_id(copy)),
            None => {
                return Err(vec![Error::new(
                    ErrorKind::Internal,
                    format!(
                        "internal error in monomorphisation: the entry `{}` is generic and takes \
                         arguments, so it has no instantiation",
                        core.functions[root].name
                    ),
                )]);
            }
        }
    }
    let exported = copied[mains.len()..]
        .iter()
        .zip(exports)
        .map(|(&copy, (_, names))| (copy, names))
        .collect();
    let mut entry = match entry {
        Entry::Main => Run::Main(copied[..mains.len()].first().copied(), exported),
        Entry::Tests(tests) => Run::Tests(
            tests
                .iter()
                .zip(copied)
                .map(|(t, copy)| (t.name.clone(), copy))
                .collect(),
        ),
    };
    if let Err(errors) = emela_core::verify_monomorphic(&mono) {
        return Err(internal("monomorphisation", errors));
    }
    let mut scheduler: Vec<crate::FnId> = (mono.scheduler.iter())
        .flat_map(Scheduler::functions)
        .map(lir_id)
        .collect();
    let mut lir = crate::from_core(mono).map_err(|errors| internal("from_core", errors))?;
    // The output calls a test or a copy of `main` as a host calls an exported function.
    for root in entry.roots() {
        lir.functions[root].exported = true;
    }
    let errors = check(&lir).into_iter().map(Into::into).collect::<Vec<_>>();
    if !errors.is_empty() {
        return Err(errors);
    }
    crate::to_heap_with_options(&mut lir, options.optimize, options.lir_options);
    if cfg!(debug_assertions)
        && let Err(errors) = crate::verify(&lir)
    {
        return Err(internal("the Heap IR verifier", errors));
    }
    // Reachability pruning (off by default): remove the functions no reachable code can name and
    // replace the entry roots with their new indices.
    if options.lir_options.rules.prune {
        let mut roots = entry.roots();
        let own = roots.len();
        roots.extend(&scheduler);
        let reach = crate::analysis::reach::Reachability::walk(&lir, &roots);
        let pruned = crate::analysis::reach::prune_functions(&mut lir, &roots, &reach);
        entry.set_roots(&pruned.roots[..own]);
        scheduler = pruned.roots[own..].to_vec();
        if cfg!(debug_assertions)
            && let Err(errors) = crate::verify(&lir)
        {
            return Err(internal("the Heap IR verifier", errors));
        }
    }
    Ok(Prepared {
        lir,
        entry,
        scheduler,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Stage;
    use emela_core::HostExport;

    fn fid(i: u32) -> FnId {
        FnId::from_raw(la_arena::RawIdx::from(i))
    }

    #[test]
    fn run_roots_and_set_roots_preserve_order() {
        let mut main = Run::Main(
            Some(fid(1)),
            vec![(fid(3), vec!["a".into()]), (fid(5), vec!["b".into()])],
        );
        assert_eq!(main.roots(), [fid(1), fid(3), fid(5)]);
        main.set_roots(&[fid(0), fid(1), fid(2)]);
        assert_eq!(main.roots(), [fid(0), fid(1), fid(2)]);

        let mut tests = Run::Tests(vec![("t1".into(), fid(2)), ("t2".into(), fid(4))]);
        assert_eq!(tests.roots(), [fid(2), fid(4)]);
        tests.set_roots(&[fid(0), fid(1)]);
        assert_eq!(tests.roots(), [fid(0), fid(1)]);
    }

    #[test]
    fn prepare_selects_main_and_c_exports_only() {
        let mut core = emela_core::Module::new();
        core.declare("main", true);
        let api_c = core.declare("api_c", true);
        core.functions[api_c].host_exports.push(HostExport {
            target: "c".into(),
            interface: None,
            name: "em_api".into(),
        });
        let api_wasm = core.declare("api_wasm", true);
        core.functions[api_wasm].host_exports.push(HostExport {
            target: "wasm".into(),
            interface: None,
            name: "wasm_api".into(),
        });
        let prepared = prepare(&core, &Entry::Main, Options::default()).unwrap();
        assert_eq!(prepared.lir.stage, Stage::RefCounted);
        match &prepared.entry {
            Run::Main(main, exports) => {
                assert!(main.is_some());
                assert_eq!(exports.len(), 1);
                assert_eq!(exports[0].1, ["em_api"]);
            }
            Run::Tests(_) => panic!("expected Run::Main"),
        }
    }

    #[test]
    fn prepare_with_check_returns_flow_ir_errors() {
        let mut core = emela_core::Module::new();
        core.declare("main", true);
        let err = prepare_with_check(&core, &Entry::Main, Options::default(), |m| {
            assert_eq!(m.stage, Stage::Flow);
            vec![Error::new(ErrorKind::Unsupported, "blocked")]
        })
        .unwrap_err();
        assert_eq!(err, vec![Error::new(ErrorKind::Unsupported, "blocked")]);
    }
}
