//! Calls that may wait inside code that does not suspend, or inside a with whose R is Immediate
//! (`[dyn.suspend]`).
//!
//! Such a call or with runs to its end in place, and nothing outside runs meanwhile. Lowering gives it to the
//! scheduler written in Emela, so that a target only runs code that suspends inside other code that
//! does:
//!
//! ```text
//! f(x) = Scheduler.in_place(fn(ev) { f(x) }) match { Success(v) -> v, Failure(c) -> raise(c) }
//! ```
//!
//! The callee and the arguments are evaluated before, outside of the call in place: one of them may
//! leave the function. A with is one call in place, not one for each call inside it, since its tasks
//! go on between them, and what it waits for is decided for all of it (`[dyn.suspend]`). They run once every body is lowered, since only then all bodies are marked.

use super::Lowerer;
use crate::Typer;
use crate::ir::{Callee, Expr, FnType, Lit, Local, TypeId};

impl Lowerer<'_> {
    /// Rewrites the functions lowered since the last call. Returns whether there is more to lower.
    pub(super) fn place_calls(&mut self) -> bool {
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
        if let Some(fails) = self.immediate_with(e) {
            self.place(e, true);
            if waits(e) {
                self.run_in_place(e, fails);
            }
            return;
        }
        let inner = match e {
            Expr::Lambda { suspends, .. } => *suspends,
            _ => suspends,
        };
        crate::tail::for_each_child_mut(e, &mut |c| self.place(c, inner));
        if !suspends && matches!(e, Expr::Call { suspends: true, .. }) {
            self.place_call(e);
        }
    }

    /// If `e` is the binding of a with whose R is Immediate, makes it the with. Returns whether the
    /// with may fail.
    fn immediate_with(&self, e: &mut Expr) -> Option<bool> {
        let Expr::Let { var, value, .. } = e else {
            return None;
        };
        let fails = *self.immediate_withs.get(var)?;
        *e = std::mem::replace(value, Expr::Lit(Lit::Unit));
        Some(fails)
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
        self.run_in_place(e, fails);
        let run = std::mem::replace(e, Expr::Lit(Lit::Unit));
        *e = lets
            .into_iter()
            .rev()
            .fold(run, |body, (var, value)| Expr::Let {
                var,
                value: Box::new(value),
                body: Box::new(body),
            });
    }

    /// Makes `e` a call in place of it. Nothing in it leaves it but a failure.
    fn run_in_place(&mut self, e: &mut Expr, fails: bool) {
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
        *e = self
            .raise_exit(exit, ret, errors, fails)
            .expect("Std.Exit is bundled");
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

/// Whether `e` has a call that may wait, outside of its lambdas.
fn waits(e: &Expr) -> bool {
    if matches!(e, Expr::Call { suspends: true, .. }) {
        return true;
    }
    if matches!(e, Expr::Lambda { .. }) {
        return false;
    }
    let mut found = false;
    e.for_each_child(&mut |c| found = found || waits(c));
    found
}
