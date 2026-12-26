//! Calls that may wait inside code that does not suspend (`[dyn.suspend]`).
//!
//! Such a call runs to its end in place, and nothing outside runs meanwhile. Lowering gives it to the
//! scheduler written in Emela, so that a target only runs code that suspends inside other code that
//! does:
//!
//! ```text
//! f(x) = Scheduler.in_place(fn(ev) { f(x) }) match { Success(v) -> v, Failure(c) -> raise(c) }
//! ```
//!
//! The callee and the arguments are evaluated before, outside of the call in place: one of them may
//! leave the function. They run once every body is lowered, since only then all bodies are marked.

use super::Lowerer;
use crate::Typer;
use crate::ir::{Callee, Expr, FnType, Lit, Local, TypeId};

impl Lowerer<'_> {
    /// Rewrites the functions lowered since the last call. Returns whether there is more to lower.
    pub(super) fn place_calls(&mut self) -> bool {
        if !self.scheduled {
            return false;
        }
        let ids: Vec<_> = self.module.functions.iter().map(|(id, _)| id).collect();
        let done = std::mem::replace(&mut self.placed, ids.len());
        for id in ids.into_iter().skip(done) {
            let suspends = self.module.functions[id].suspends;
            let unit = Expr::Lit(Lit::Unit);
            let mut body = std::mem::replace(&mut self.module.functions[id].body, unit);
            self.place(&mut body, suspends);
            self.module.functions[id].body = body;
        }
        !self.worklist.is_empty()
    }

    fn place(&mut self, e: &mut Expr, suspends: bool) {
        let inner = match e {
            Expr::Lambda { suspends, .. } => *suspends,
            _ => suspends,
        };
        crate::tail::for_each_child_mut(e, &mut |c| self.place(c, inner));
        if !suspends && matches!(e, Expr::Call { suspends: true, .. }) {
            self.place_call(e);
        }
    }

    /// Not part of `place`, whose frame would hold all of this for each level of a deep body.
    fn place_call(&mut self, e: &mut Expr) {
        let mut lets = Vec::new();
        let Expr::Call {
            callee,
            args,
            fails,
            ..
        } = e
        else {
            unreachable!("only a call is run in place");
        };
        let fails = *fails;
        if let Callee::Indirect(c) | Callee::Op { handler: c, .. } = callee {
            self.bind_before(c, &mut lets);
        }
        for a in args {
            self.bind_before(a, &mut lets);
        }
        let ret = self.type_of(e);
        let ev = self.ev_local();
        let ty = self.module.func(FnType {
            params: Vec::new(),
            ret,
            fails,
            suspends: true,
            ev: true,
            uses: false,
            sets: None,
        });
        let call = std::mem::replace(e, Expr::Lit(Lit::Unit));
        let run = Expr::Lambda {
            params: vec![ev],
            ty,
            body: Box::new(call),
            suspends: true,
        };
        let errors = self.errors_arg(fails);
        let exit = self.scheduler_call("in_place", vec![ret, errors], vec![run]);
        let value = self
            .raise_exit(exit, ret, errors, fails)
            .expect("Std.Exit is bundled");
        *e = lets
            .into_iter()
            .rev()
            .fold(value, |body, (var, value)| Expr::Let {
                var,
                value: Box::new(value),
                body: Box::new(body),
            });
    }

    /// Replaces `e` with a local that is bound to it before the call.
    fn bind_before(&mut self, e: &mut Expr, lets: &mut Vec<(Local, Expr)>) {
        if matches!(e, Expr::Var(_) | Expr::Lit(_) | Expr::Fn { .. }) {
            return;
        }
        let ty = self.type_of(e);
        let x = self.module.local("x", ty);
        lets.push((x, std::mem::replace(e, Expr::Var(x))));
    }

    fn type_of(&mut self, e: &Expr) -> TypeId {
        let mut typer = Typer::new(&self.module);
        let ty = typer.type_of(e);
        if let Some(types) = typer.into_types() {
            self.module.types = types;
        }
        ty
    }
}
