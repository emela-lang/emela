//! Generators (`[api.std.generator]`): the built-in handler `Generator`
//! and the effect `Yield`, whose capability its body takes.
//!
//! ```text
//! with g = Generator(body) { … }
//! ⇒ let c = Rootstock.Runtime.generator(Rootstock.Scheduler.owner("g", false), fn(y, input) {
//!     body(Yield { yield: fn(v) { Rootstock.Runtime.yield_value(y, v) } }, input)
//!   })
//!   with g = Generator { next: … } release { Rootstock.Runtime.close_generator(c) } { … }
//! ```
//!
//! The runtime object of `Yield` is a part of the generator that leaves out what the body ends
//! with, which `Yield` does not know. `next` and `yield` wait in place in the caller
//! (`Lowerer::builtin_op_call`).

use emela_resolve::hir::DefKind;
use emela_types::{Tag, Ty};

use super::Lowerer;
use crate::ir::{Callee, EffectId, Expr, FnType, Lit, Local, Type};

/// The bundled module of the effects and the handler.
pub(super) const GENERATOR: &str = "Std.Generator";

impl Lowerer<'_> {
    /// Whether `effect` is the effect of the built-in handler `Generator`.
    pub(super) fn is_generator(&self, effect: EffectId) -> bool {
        self.module.effects[effect].display == Some("<generator>")
    }

    /// The function that runs the body `body` (of the type `body_ty`) of a Generator of `effect`,
    /// the argument of `Runtime.generator`. `ty_args` are the type arguments of the handler and
    /// `ev` is the evidence table of what the body uses besides `Yield`.
    pub(super) fn generator_driver(
        &mut self,
        effect: EffectId,
        ty_args: &[Ty],
        body: Expr,
        body_ty: &Ty,
        ev: Expr,
    ) -> Option<Expr> {
        let yield_ = self.bundled_def(GENERATOR, "Yield", DefKind::Effect)?;
        let tag = Tag {
            def: yield_,
            args: ty_args.get(..2)?.to_vec(),
        };
        let key = self.key_here(&tag);
        let yield_ = self.effect_id(&key);
        let next = self.module.effects[effect].ops.first()?.clone();
        let cell_ty = self.cell_ty(effect)?;
        let Type::Enum(_, cell_args) = self.module.ty(cell_ty) else {
            return None;
        };
        let ret = *cell_args.get(2)?;

        let ir_ty = self.ty(body_ty);
        let suspends = self.ty_suspends(body_ty);
        let f = self.module.local("body", ir_ty);
        let outer = match ev {
            Expr::Lit(Lit::Unit) => None,
            ev => Some((self.ev_local(), ev)),
        };
        let y_ty = self.cell_ty(yield_)?;
        let y = self.module.local("yield", y_ty);
        let input = self.module.local("input", next.params[0]);
        let handler = self.cell_handler("Yield".to_owned(), yield_, y)?;
        let call = Expr::Call {
            callee: Callee::Indirect(Box::new(Expr::Var(f))),
            args: {
                let mut args = vec![handler, Expr::Var(input)];
                if self.ty_takes_ev(body_ty) {
                    args.push(match &outer {
                        Some((l, _)) => Expr::Var(*l),
                        None => Expr::Lit(Lit::Unit),
                    });
                }
                args
            },
            fails: next.fails,
            suspends,
        };
        let ty = self.module.func(FnType {
            params: vec![y_ty, next.params[0]],
            ret,
            fails: next.fails,
            suspends,
            // The type of a function value of the language, as which `Runtime.generator` takes it.
            ev: true,
            uses: false,
            sets: None,
        });
        // The body gets the table of the with instead.
        let caller_ev = self.ev_local();
        let mut driver = Expr::Lambda {
            params: vec![y, input, caller_ev],
            ty,
            body: Box::new(call),
            suspends,
        };
        if let Some((l, ev)) = outer {
            driver = Expr::Let {
                var: l,
                value: Box::new(ev),
                body: Box::new(driver),
            };
        }
        Some(Expr::Let {
            var: f,
            value: Box::new(body),
            body: Box::new(driver),
        })
    }

    /// The release of the Generator `handler`.
    pub(super) fn generator_close(&mut self, handler: Local, effect: EffectId) -> Option<Expr> {
        let cell = self.take_cell(Expr::Var(handler), effect)?;
        let cell_ty = self.cell_ty(effect)?;
        Some(self.runtime_call("close_generator", cell_ty, vec![cell]))
    }
}
