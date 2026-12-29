//! What the output declares: the functions the host and the runtime may call, and what they reach.
//!
//! The optimiser puts the body of a function in the place of a call and leaves the function in the
//! module, so a module holds functions that nothing calls and constructors that only those
//! functions build. The host reads every declaration of the output, so the emitter writes only the
//! ones in [`Reached`].

use std::collections::HashSet;

use emela_core::{Callee, EnumId, ErrorDisplay, Expr, FnId, Module, Pat};

/// What the bodies of the reached functions mention.
#[derive(Default)]
pub(super) struct Reached {
    functions: HashSet<FnId>,
    /// The constructors a body builds. One that only a pattern names is not here: a pattern reads
    /// the index of the variant.
    ctors: HashSet<(EnumId, usize)>,
    /// The errors whose descriptor a body reads: to build a value, or to compare the `$tag` of a
    /// failure in an `escape`.
    errors: HashSet<EnumId>,
}

impl Reached {
    pub(super) fn from(m: &Module, roots: impl IntoIterator<Item = FnId>) -> Self {
        let mut walk = Walk {
            m,
            reached: Reached::default(),
            work: Vec::new(),
        };
        for f in roots {
            walk.function(f);
        }
        while let Some(f) = walk.work.pop() {
            walk.expr(&m.functions[f].body);
        }
        walk.reached
    }

    pub(super) fn function(&self, f: FnId) -> bool {
        self.functions.contains(&f)
    }

    pub(super) fn ctor(&self, id: EnumId, variant: usize) -> bool {
        self.ctors.contains(&(id, variant))
    }

    pub(super) fn error(&self, id: EnumId) -> bool {
        self.errors.contains(&id)
    }
}

struct Walk<'m> {
    m: &'m Module,
    reached: Reached,
    /// Reached functions whose bodies have not been walked.
    work: Vec<FnId>,
}

impl Walk<'_> {
    fn function(&mut self, f: FnId) {
        if self.reached.functions.insert(f) {
            self.work.push(f);
        }
    }

    fn error(&mut self, id: EnumId) {
        self.reached.errors.insert(id);
        // The descriptor calls the function that shows the error.
        if let Some(&ErrorDisplay::Impl(f)) = self.m.error_display.get(&id) {
            self.function(f);
        }
    }

    fn expr(&mut self, e: &Expr) {
        match e {
            Expr::Fn { f, .. }
            | Expr::Call {
                callee: Callee::Direct { f, .. },
                ..
            } => self.function(*f),
            Expr::Ctor { ctor, .. } => {
                self.reached.ctors.insert((ctor.enum_id, ctor.variant));
                if self.m.enums[ctor.enum_id].error {
                    self.error(ctor.enum_id);
                }
            }
            Expr::Escape { arms, .. } => {
                for arm in arms {
                    if let Pat::Ctor { ctor, .. } = &arm.pat {
                        self.error(ctor.enum_id);
                    }
                }
            }
            _ => {}
        }
        e.for_each_child(&mut |child| self.expr(child));
    }
}
