//! What the native target does not support yet, found on the Flow IR before the Heap IR passes.
//!
//! The check runs after monomorphisation from the entry, so it only sees what the entry reaches
//! (`[target.native.unsupported]`).

use emela_core::{FiberOp, Type};
use emela_lir::{Function, Module, Stmt, Value};

use crate::{CError, CErrorKind};

/// Every construct reachable from the entry (the module holds only reachable functions after
/// monomorphisation) that the native target cannot compile yet.
pub(crate) fn unsupported(m: &Module) -> Vec<CError> {
    let mut found = Found::default();
    for (_, f) in m.functions.iter() {
        if let Some(ext) = &f.external {
            if ext.binding("c").is_some() {
                external(m, f, &mut found);
            }
            continue;
        }
        if makes_generator(f) {
            found.report(
                CErrorKind::Unsupported,
                "`Std.Generator` is not supported on target `native` yet".to_owned(),
            );
        }
    }
    found.errors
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
    errors: Vec<CError>,
}

impl Found {
    fn report(&mut self, kind: CErrorKind, message: String) {
        if !self.errors.iter().any(|e| e.message == message) {
            self.errors.push(CError::new(kind, message));
        }
    }
}

/// An external function with `@external(c, ...)`: E5201 for callbacks and E5204 for Arrays,
/// whose C form is not decided yet (`[ext.boundary]`). A `suspend fn` external function completes
/// its task later (spec 12.6).
fn external(m: &Module, f: &Function, found: &mut Found) {
    let name = display_name(&f.name);
    let params = f.params.iter().map(|&p| (f.vars[p].ty, "takes"));
    for (ty, verb) in params.chain([(f.ret, "returns")]) {
        match m.core.ty(ty) {
            Type::Fn(_) => found.report(
                CErrorKind::Callback,
                format!(
                    "external function `{name}` {verb} a callback, which target `native` does not support yet"
                ),
            ),
            Type::Array(_) => {
                let ty = emela_lir::core_ty(&m.core, ty);
                found.report(
                    CErrorKind::BoundaryType,
                    format!(
                        "external function `{name}` {verb} `{ty}`, which target `native` does not support yet"
                    ),
                );
            }
            _ => {}
        }
    }
}

/// The source name of an IR function: without the suffixes of generated functions (`$closure0`)
/// and monomorphized copies (`[Int]`).
pub(crate) fn display_name(name: &str) -> &str {
    name.split(['$', '[']).next().unwrap_or(name)
}
