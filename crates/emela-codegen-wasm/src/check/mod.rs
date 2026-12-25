//! What the WASM target does not support yet, found on the Flow IR before the Heap IR passes.
//!
//! The checks are split by what they inspect: the whole module and the collected diagnostics
//! here, and external functions in `external`. Reachability itself is target-independent and
//! lives in `emela_lir::analysis::reach`; this module filters its external functions by the
//! `wasm` binding. Suspending functions, `suspend fn` operations, fibers and the scopes and
//! Deferred values of chapter 11 are supported; `suspend fn` external functions are not (they
//! need a host callback), so a reachable call to one without a `wasm` binding is unsupported.

mod external;

use emela_core::FiberOp;
use emela_lir::analysis::reach::Reachability;
use emela_lir::{Function, Module, Stmt, Value};

use crate::{WasmError, WasmErrorKind};

use self::external::external;

/// Every construct reachable from the entry (the module holds only reachable functions after
/// monomorphisation) that the WASM target cannot compile yet. Calls to `suspend fn` external
/// functions are reported once each, naming where they are reached.
pub(crate) fn unsupported(m: &Module, reach: &Reachability) -> Vec<WasmError> {
    let mut found = Found::default();
    for (_, f) in m.functions.iter() {
        if let Some(ext) = &f.external {
            if ext.binding("wasm").is_some() {
                external(f, &mut found);
            }
            continue;
        }
        if uses_kernel(f) {
            found.report(
                WasmErrorKind::Unsupported,
                "`Std.Kernel` is not supported on target `wasm` yet".to_owned(),
            );
        }
        if makes_generator(f) {
            found.report(
                WasmErrorKind::Unsupported,
                "`Std.Generator` is not supported on target `wasm` yet".to_owned(),
            );
        }
    }
    for &callee in reach.externals() {
        let f = &m.functions[callee];
        // An external with a `wasm` binding is already reported once by `check/external.rs`, so it
        // is not named here again. The policy is the target's: the LIR analysis names every
        // reachable external and this filter keeps the unsupported ones.
        if f.suspends
            && f.external
                .as_ref()
                .is_some_and(|e| e.binding("wasm").is_none())
        {
            found.suspending(format!(
                "a call to `{}`, a `suspend fn` external",
                display_name(&f.name)
            ));
        }
    }
    found.finish()
}

/// Whether `f` uses `Std.Kernel` (experiment, `docs/runtime-in-emela.md`).
fn uses_kernel(f: &Function) -> bool {
    f.stmts.iter().any(|(_, s)| {
        matches!(
            s,
            Stmt::Let {
                value: Value::Fiber {
                    op: FiberOp::Kernel(_),
                    ..
                },
                ..
            }
        )
    })
}

/// Whether `f` makes a generator (`[api.std.generator]`). Every other operation of generators needs
/// one, so this finds every program that uses them.
fn makes_generator(f: &Function) -> bool {
    f.stmts.iter().any(|(_, s)| {
        matches!(
            s,
            Stmt::Let {
                value: Value::Fiber {
                    op: FiberOp::Generator,
                    ..
                },
                ..
            }
        )
    })
}

#[derive(Default)]
struct Found {
    errors: Vec<WasmError>,
    /// Where a `suspend fn` external function is called.
    suspending: Vec<String>,
}

impl Found {
    fn report(&mut self, kind: WasmErrorKind, message: String) {
        if !self.errors.iter().any(|e| e.message == message) {
            self.errors.push(WasmError::new(kind, message));
        }
    }

    fn suspending(&mut self, what: String) {
        if !self.suspending.contains(&what) {
            self.suspending.push(what);
        }
    }

    fn finish(mut self) -> Vec<WasmError> {
        if !self.suspending.is_empty() {
            let message = format!(
                "the entry calls a `suspend fn` external function, which target `wasm` does not \
                 support yet: {}",
                list(&self.suspending)
            );
            self.errors
                .insert(0, WasmError::new(WasmErrorKind::Unsupported, message));
        }
        self.errors
    }
}

/// `a, b, c` with at most 5 items, then the count of the rest.
fn list(items: &[String]) -> String {
    const MAX: usize = 5;
    let mut out = items[..items.len().min(MAX)].join(", ");
    if items.len() > MAX {
        out.push_str(&format!(" and {} more", items.len() - MAX));
    }
    out
}

/// The source name of an IR function: without the suffixes of generated functions (`$closure0`)
/// and monomorphized copies (`[Int]`).
pub(crate) fn display_name(name: &str) -> &str {
    name.split(['$', '[']).next().unwrap_or(name)
}
