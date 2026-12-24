//! Generators (`[api.std.generator]`, Experimental `generator`): the built-in handler `Generator`
//! and the effect `Yield` its body uses.
//!
//! ```text
//! with g = Generator(body) { … }
//! ⇒ let c = fiber#generator(fn(y, input) {
//!     body(input, ev + Yield { yield_: fn(v) { fiber#yield(y, v) } })
//!   })
//!   with g = Generator { next: … } release { fiber#generator_close(c) } { … }
//!
//! g.next(input)
//! ⇒ match fiber#generator_next(c, input) {
//!     Some(v) -> Yielded(v)
//!     _       -> Done(fiber#generator_result(c))
//!   }
//! ```
//!
//! The runtime object of `Yield` is the generator itself, under a type that leaves out what the
//! body ends with, which `Yield` does not know. `next` and `yield` wait in place in the caller
//! (`Lowerer::builtin_op_call`): the body runs on the fiber that calls `next`, and a `yield` stops
//! exactly the part of that fiber from the `next` on. The runtimes know neither `Step` nor the
//! error the body fails with; the call site builds both.

use emela_resolve::hir::DefKind;
use emela_types::{Tag, Ty};

use super::Lowerer;
use crate::ir::{Arm, Callee, EffectId, Expr, FiberOp, FnType, Lit, Local, OpDef, Pat, Type};

/// The bundled module of the effects and the handler.
pub(super) const GENERATOR: &str = "Std.Generator";

impl Lowerer<'_> {
    /// Whether `effect` is the effect of the built-in handler `Generator`.
    pub(super) fn is_generator(&self, effect: EffectId) -> bool {
        self.module.effects[effect].display == Some("<generator>")
    }

    /// The function that runs the body `body` (of the type `body_ty`) of a Generator of `effect`,
    /// the argument of `FiberOp::Generator`. `ty_args` are the type arguments of the handler and
    /// `ev` is the evidence table of what the body uses besides `Yield`.
    pub(super) fn generator_driver(
        &mut self,
        effect: EffectId,
        ty_args: &[Ty],
        body: Expr,
        body_ty: &Ty,
        ev: Expr,
    ) -> Option<Expr> {
        let yield_ = self.std_def(GENERATOR, "Yield", DefKind::Effect)?;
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
            args: vec![
                Expr::Var(input),
                Expr::Provide {
                    base: outer.as_ref().map(|(l, _)| Box::new(Expr::Var(*l))),
                    bindings: vec![(yield_, handler)],
                },
            ],
            fails: next.fails,
            suspends,
        };
        let ty = self.module.func(FnType {
            params: vec![y_ty, next.params[0]],
            ret,
            fails: next.fails,
            suspends,
            ev: false,
            uses: false,
            sets: None,
        });
        let mut driver = Expr::Lambda {
            params: vec![y, input],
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
    pub(super) fn generator_close(&self, handler: Local, effect: EffectId) -> Option<Expr> {
        Some(Expr::Fiber {
            op: FiberOp::GeneratorClose,
            args: vec![self.take_cell(Expr::Var(handler), effect)?],
        })
    }

    /// The value of `next`, the operation `op`, of the Generator whose runtime object is `cell`.
    pub(super) fn next_value(&mut self, op: &OpDef, cell: Local, input: Local) -> Option<Expr> {
        let yielded = self.std_error(GENERATOR, "Yielded")?;
        let done = self.std_error(GENERATOR, "Done")?;
        let Type::Enum(_, step_args) = self.module.ty(op.ret).clone() else {
            return None;
        };
        let some = self.module.some_ctor();
        let v = self.module.local("v", *step_args.first()?);
        let step = |ctor, arg: Expr| Expr::Ctor {
            ctor,
            ty_args: step_args.clone(),
            args: vec![arg],
        };
        Some(Expr::Match {
            scrutinee: Box::new(Expr::Fiber {
                op: FiberOp::GeneratorNext,
                args: vec![Expr::Var(cell), Expr::Var(input)],
            }),
            arms: vec![
                Arm {
                    pat: Pat::Ctor {
                        ctor: some,
                        fields: vec![Pat::Bind(v)],
                    },
                    guard: None,
                    body: step(yielded, Expr::Var(v)),
                },
                Arm {
                    pat: Pat::Wild,
                    guard: None,
                    body: step(
                        done,
                        Expr::Fiber {
                            op: FiberOp::GeneratorResult { fails: op.fails },
                            args: vec![Expr::Var(cell)],
                        },
                    ),
                },
            ],
        })
    }
}
