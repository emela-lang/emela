//! Dynamic handlers (`[effect.dyn-handler]`): `dyn handler`s, `provide`, and the items that open
//! them.
//!
//! The setup of a `dyn handler` encloses its `provide`: the `with`s around it end only when the
//! body of the `with` that opens the handler has ended, and a group among them has that body as its
//! own. So opening one is a call that takes what comes after the item, the *rest*, as a function
//! from the handler value, and a `provide` calls it:
//!
//! ```text
//! dyn handler H(p) -> E { setup; provide { ops; release { r } } }
//!   H[Ret](p, rest) = setup; with h = E { ops } release { r } { rest(h) }
//! with H(a), I { body }
//!   H[Ret](a, fn(h) { with I { body } })
//! ```
//!
//! A value, a failure, a defect or an interruption of the rest then leaves the setup as it leaves
//! any other expression in it. The rest is called at most once.
//!
//! # Which copy
//!
//! Whether the rest may suspend or fail is not known in the `dyn handler`. A top-level one gets a
//! copy per combination ([`RestMarks`]), chosen by the item, as the functions with set parameters
//! do (`lower/suspend.rs`).
//!
//! A member is opened through the handler value, where a copy cannot be chosen by what is called.
//! Its operation takes a rest that may fail and returns `()`: the value of the rest is passed in a
//! cell of the opening `with`, since an operation has one type for all of its calls. A member that
//! is not `suspend` has two operations, for a rest that may suspend and one that does not. A
//! `suspend dyn handler` has only the first, and where nothing in the program may suspend, the
//! others have only the second.
//!
//! # `provide`
//!
//! The operations and the members of a `provide` capture the locals of the setup. They are lifted
//! to a function that takes what they capture and returns the handler value, as a local fn is
//! (`lower/local_fn.rs`), so that `self` in them is a call of that function.

use emela_resolve::hir::{DefId, ExprId, ExprKind, HandlerKind, Item, Span};
use rustc_hash::FxHashSet;

use super::suspend::Specialization;
use super::{Lowerer, TaskItem, generic_call};
use crate::intrinsics::Builtin;
use crate::ir::{
    Arm, Callee, EffectId, Expr, FnId, FnType, Lit, Local, Pat, Type, TypeId, WithBind,
};

/// What the rest of a `with` that opens a `dyn handler` may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RestMarks {
    pub(super) suspends: bool,
    pub(super) fails: bool,
}

impl RestMarks {
    /// The copy of a top-level `dyn handler` for such a rest.
    fn copy(self) -> Specialization {
        Specialization::from(self.suspends) | Specialization::from(self.fails) << 1
    }

    fn of_copy(copy: Specialization) -> Self {
        RestMarks {
            suspends: copy & 1 != 0,
            fails: copy & 2 != 0,
        }
    }
}

/// The rest that the `provide`s of the `dyn handler` being lowered call.
#[derive(Debug, Clone)]
pub(super) struct Rest {
    /// The `dyn handler`.
    pub(super) handler: DefId,
    /// The function, a parameter of the `dyn handler`.
    f: Local,
    /// The type of the handler value it takes.
    takes: TypeId,
    /// The type of its value, which is that of the whole body.
    pub(super) ret: TypeId,
    pub(super) marks: RestMarks,
    /// The `with`s in a provide position: their value is that of the rest, and what the rest may
    /// do, they may.
    withs: FxHashSet<ExprId>,
}

/// An item of a `with` that puts what comes after it in a function. Its bind is a placeholder until
/// [`Lowerer::wrap_rest_items`] does so.
pub(super) enum RestItem {
    Tasks(TaskItem),
    Dyn(DynItem),
}

impl RestItem {
    pub(super) fn at(&mut self) -> &mut usize {
        match self {
            RestItem::Tasks(item) => &mut item.at,
            RestItem::Dyn(item) => &mut item.at,
        }
    }
}

/// An item that opens a `dyn handler`.
pub(super) struct DynItem {
    /// The index of the placeholder bind.
    pub(super) at: usize,
    /// The local the handler value is bound to: the parameter of the rest.
    pub(super) local: Local,
    pub(super) opened: Opened,
    /// The arguments of its parameters.
    pub(super) args: Vec<Expr>,
    /// Whether the `with` may fail, which includes the setup and the rest.
    pub(super) fails: WithFails,
}

/// Whether a `with` that opens a `dyn handler` may fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WithFails {
    No,
    Yes,
    /// Its E has only set type parameters, so an instantiation of the enclosing definition may
    /// never fail.
    IfInstantiated,
}

/// What a [`DynItem`] opens.
pub(super) enum Opened {
    Handler {
        def: DefId,
        ty_args: Vec<TypeId>,
        /// The evidence table, if it takes one.
        ev: Option<Expr>,
    },
    Member {
        member: DefId,
        /// The value of the handler that implements it, and the effect of that value.
        provider: Expr,
        effect: EffectId,
        /// The index of its operation ([`Lowerer::member_index`]).
        op: usize,
    },
}

impl Lowerer<'_> {
    fn handler_suspends(&self, def: DefId) -> bool {
        [false, true]
            .into_iter()
            .any(|release| self.types.waiting_parts.contains(&(def, release)))
    }

    /// Declares the copy `copy` of the top-level `dyn handler` `def` ([`Lowerer::fn_id`]).
    pub(super) fn declare_dyn_handler(&mut self, def: DefId, copy: Specialization) -> FnId {
        let marks = RestMarks::of_copy(copy);
        let mut name = self.ir_name(def);
        if copy != 0 {
            name = format!("{name}$rest{copy}");
        }
        let id = self.module.declare(&name, false);
        let origin = self.origin(def);
        let setup_fails = (self.types.handler_fails.get(def)).is_some_and(|r| !r.is_empty());
        let suspends = marks.suspends || self.handler_suspends(def);
        let f = &mut self.module.functions[id];
        f.origin = Some(origin);
        f.suspends = suspends;
        f.fails = marks.fails || setup_fails;
        self.fns.insert((def, copy), id);
        self.worklist.push((def, copy));
        id
    }

    /// Lowers the copy `copy` of a top-level `dyn handler`: its parameters, the rest, and the
    /// evidence table if it takes one. The type of the value of the rest follows its own type
    /// parameters.
    pub(super) fn dyn_handler(&mut self, id: FnId, def: DefId, copy: Specialization) {
        let hir = self.hir;
        let Some(Item::Handler(h)) = hir.item(def) else {
            unreachable!("a handler definition");
        };
        // No set type parameter of its own tells what may suspend.
        self.spec = 0;
        let own = self.handler_type_params(def);
        let ret = self.module.type_param(own);
        let span = hir.defs[def].span;
        let (Some(body), Some((_, takes))) = (h.init, self.handler_tables(def)) else {
            let body = self.unsupported_at("`dyn handler` without a body", span);
            self.module.define(id, Vec::new(), TypeId::UNIT, body);
            return;
        };
        let mut params: Vec<Local> = h.init_params.iter().map(|p| self.local(p.local)).collect();
        let rest = self.rest(def, body, takes, ret, RestMarks::of_copy(copy));
        params.push(rest.f);
        let takes_ev = (self.types.handler_uses.get(def)).is_some_and(|r| self.row_needs_ev(r));
        if takes_ev {
            let ev = self.ev_local();
            params.push(ev);
            self.ev = Some(ev);
        }
        self.rest = Some(rest);
        let body = self.expr(body);
        self.rest = None;
        self.module.define(id, params, ret, body);
        self.module.functions[id].type_params = own + 1;
    }

    /// The rest that `body`, the body of the `dyn handler` `handler`, takes.
    fn rest(
        &mut self,
        handler: DefId,
        body: ExprId,
        takes: TypeId,
        ret: TypeId,
        marks: RestMarks,
    ) -> Rest {
        let ty = self.rest_ty(takes, ret, marks);
        let mut withs = FxHashSet::default();
        self.withs_in_position(body, &mut withs);
        Rest {
            handler,
            f: self.module.local("rest", ty),
            takes,
            ret,
            marks,
            withs,
        }
    }

    /// The type of a rest that takes a handler value of type `takes`.
    pub(super) fn rest_ty(&mut self, takes: TypeId, ret: TypeId, marks: RestMarks) -> TypeId {
        self.module.func(FnType {
            params: vec![takes],
            ret,
            fails: marks.fails,
            suspends: marks.suspends,
            ev: false,
            uses: false,
            sets: None,
        })
    }

    /// Adds the `with`s in a provide position of `expr`, itself in one.
    fn withs_in_position(&self, expr: ExprId, out: &mut FxHashSet<ExprId>) {
        match &self.hir.exprs[expr].kind {
            ExprKind::With { body, .. } => {
                out.insert(expr);
                self.withs_in_position(*body, out);
            }
            ExprKind::Block(block) => {
                if let Some(tail) = block.tail {
                    self.withs_in_position(tail, out);
                }
            }
            ExprKind::If {
                then_branch,
                else_branch,
                ..
            } => {
                self.withs_in_position(*then_branch, out);
                if let Some(e) = else_branch {
                    self.withs_in_position(*e, out);
                }
            }
            ExprKind::Match { arms, .. } => {
                for arm in arms {
                    self.withs_in_position(arm.body, out);
                }
            }
            _ => {}
        }
    }

    /// The rest whose value is that of the `with` `id`, if it is in a provide position.
    pub(super) fn rest_of_with(&self, id: ExprId) -> Option<&Rest> {
        self.rest.as_ref().filter(|r| r.withs.contains(&id))
    }

    /// `provide { ... }`: the handler value, bound with its release around the call of the rest.
    pub(super) fn provide(&mut self, def: DefId, span: Span) -> Expr {
        let hir = self.hir;
        let (Some(rest), Some(Item::Handler(h))) = (self.rest.clone(), hir.item(def)) else {
            return self.unsupported("`provide` outside a `dyn handler`", span);
        };
        let Some(value) = self.captured_handler(def) else {
            return self.unsupported("`provide` with missing operations", span);
        };
        let l = self.module.local("h", rest.takes);
        let bind = match h.release {
            None => WithBind::new(l, value),
            Some((_, body)) => {
                let release = self.captured_release(def, body, value.clone());
                let name = hir.defs[rest.handler].name.as_str();
                self.release_bind(l, value, name, release)
            }
        };
        Expr::With {
            binds: vec![bind],
            body: Box::new(Expr::Call {
                callee: Callee::Indirect(Box::new(Expr::Var(rest.f))),
                args: vec![Expr::Var(l)],
                fails: rest.marks.fails,
                suspends: rest.marks.suspends,
            }),
        }
    }

    /// `l` bound to `value`, the handler value or the tuple of handler values of a handler, with
    /// its release. Each handler of a tuple is marked released where it is taken from the tuple.
    fn release_bind(&self, l: Local, value: Expr, name: &str, release: Expr) -> WithBind {
        match self.module.ty(self.module.locals[l].ty) {
            Type::Tuple(_) => WithBind::cleanup(l, value, name, release),
            _ => WithBind::managed(l, value, name, release),
        }
    }

    /// The release `body` of the handler `def`, in the scope its captures are in. `value` is its
    /// handler value, for `self`.
    fn captured_release(&mut self, def: DefId, body: ExprId, value: Expr) -> Expr {
        let outer = self.self_cap.replace((def, value));
        let release = self.expr(body);
        self.self_cap = outer;
        release
    }

    /// The handler value of `def`, a `provide` or a handler in one, whose operations and members
    /// capture the locals in scope: a call of the function it is lifted to. `None` if an operation
    /// is missing.
    fn captured_handler(&mut self, def: DefId) -> Option<Expr> {
        let hir = self.hir;
        let Some(Item::Handler(h)) = hir.item(def) else {
            unreachable!("a handler definition");
        };
        let (effects, ret) = self.handler_tables(def)?;
        let mut captures = Vec::new();
        let mut seen = FxHashSet::default();
        for body in h.ops.iter().filter_map(|op| op.body) {
            self.captures(body, &mut captures, &mut seen);
        }
        for &inner in &h.inner {
            self.handler_captures(inner, &mut captures, &mut seen);
        }
        let (type_params, set_params) = self.enclosing_type_params();
        let ty_args = self.enclosing_ty_args(type_params, &set_params);
        let name = self.lifted_name(match h.kind {
            HandlerKind::Provide => "provide",
            _ => hir.defs[def].name.as_str(),
        });
        let id = self.module.declare(&name, false);
        self.module.functions[id].origin.clone_from(&self.fn_origin);

        let mut args = Vec::new();
        let mut params = Vec::new();
        for &l in &captures {
            let outer = self.locals[l];
            let data = &self.module.locals[outer];
            let (hint, ty) = (data.hint.clone(), data.ty);
            let p = self.module.local(&hint, ty);
            params.push(p);
            args.push(Expr::Var(outer));
            self.locals.insert(l, p);
        }
        let outer_ev = self.ev;
        if let Some(ev) = outer_ev {
            let p = self.ev_local();
            params.push(p);
            args.push(Expr::Var(ev));
            self.ev = Some(p);
        }
        let call = |args| generic_call(super::direct(id, args, false), &ty_args);
        let own = call(params.iter().copied().map(Expr::Var).collect());
        let outer_self = self.self_cap.replace((def, own));
        let outer_bound = std::mem::take(&mut self.bound);
        let outer_rest = self.rest.take();
        let outer_name = std::mem::replace(&mut self.fn_name, name);
        let value = self.handler_value(def, &effects);
        self.fn_name = outer_name;
        self.rest = outer_rest;
        self.bound = outer_bound;
        self.self_cap = outer_self;
        self.ev = outer_ev;
        for (&l, arg) in captures.iter().zip(&args) {
            if let Expr::Var(outer) = arg {
                self.locals.insert(l, *outer);
            }
        }
        self.module.define(id, params, ret, value?);
        self.module.functions[id].type_params = type_params;
        self.module.functions[id].set_params = set_params;
        Some(call(args))
    }

    /// The implementation of the operation `op` that opens a `dyn handler` member
    /// ([`Lowerer::member_def`]) by `inner`: a lambda that takes its arguments and the rest.
    pub(super) fn dyn_member_impl(&mut self, inner: DefId, op: &crate::ir::OpDef) -> Expr {
        let hir = self.hir;
        let Some(Item::Handler(h)) = hir.item(inner) else {
            unreachable!("an inner handler");
        };
        let span = hir.defs[inner].span;
        let (Some(body), Some((_, takes))) = (h.init, self.handler_tables(inner)) else {
            return self.unsupported_at("`dyn handler` without a body", span);
        };
        // The body is lowered once per operation of the member, each with locals of its own.
        let outer_locals = self.locals.clone();
        let outer_fns = self.local_fns.clone();
        let mut params: Vec<Local> = h.init_params.iter().map(|p| self.local(p.local)).collect();
        let marks = RestMarks {
            suspends: op.suspend,
            fails: true,
        };
        let rest = self.rest(inner, body, takes, TypeId::UNIT, marks);
        params.push(rest.f);
        let outer_rest = self.rest.replace(rest);
        let outer_self = self.self_cap.take();
        let body = self.expr(body);
        self.self_cap = outer_self;
        self.rest = outer_rest;
        self.locals = outer_locals;
        self.local_fns = outer_fns;
        let ty = self.module.func(FnType {
            params: op.params.clone(),
            ret: op.ret,
            fails: true,
            suspends: op.suspend,
            ev: false,
            uses: false,
            sets: None,
        });
        Expr::Lambda {
            params,
            ty,
            body: Box::new(body),
            suspends: op.suspend,
        }
    }

    /// Opens `inner`, a `handler` in a `provide`, in the lambda whose parameters `args` are: the
    /// pair of its handler value and the function that releases it (`lower/member.rs`), and whether
    /// opening may suspend. Its functions are not of the module, since they use the locals of the
    /// setup.
    pub(super) fn open_captured(&mut self, inner: DefId, args: &[Local]) -> (Expr, bool) {
        let hir = self.hir;
        let Some(Item::Handler(h)) = hir.item(inner) else {
            unreachable!("an inner handler");
        };
        let waits = |cx: &Self, release| cx.types.waiting_parts.contains(&(inner, release));
        let (init_suspends, release_suspends) = (waits(self, false), waits(self, true));
        let may_suspend = match h.member {
            Some(emela_resolve::hir::Res::Def(m)) => super::member::member_suspends(hir, m),
            _ => false,
        };
        let release_ty = self.release_fn_ty(may_suspend);
        for (p, &arg) in h.init_params.iter().zip(args) {
            self.locals.insert(p.local, arg);
        }
        let state_ty = self.handler_state_ty(inner, h);
        let state = self.module.local("self", state_ty);
        let stateful = super::is_stateful(h);
        let name = hir.defs[inner].name.to_string();
        let cell = self.init_opens(inner).map(|s| {
            let ty = self.opened_cell_ty(s);
            (self.module.local("opened", ty), s)
        });
        let outer_cell = std::mem::replace(&mut self.opened_cell, cell);
        let outer_self = self.self_cap.take();
        let init = h.init.map(|body| {
            let body = self.expr(body);
            match cell {
                Some((c, s)) => self.guard_init(body, state_ty, c, s, &name),
                None => body,
            }
        });
        self.opened_cell = outer_cell;
        if stateful {
            for op in &h.ops {
                self.locals.insert(op.self_local, state);
            }
        }
        let Some(value) = self.captured_handler(inner) else {
            let span = hir.defs[inner].span;
            return (
                self.unsupported_at("handler with missing operations", span),
                false,
            );
        };
        let mut release = Expr::Lit(Lit::Unit);
        if let Some((self_local, body)) = h.release {
            self.locals.insert(self_local, state);
            let ty = self.ty(self.expr_ty(body));
            release = Expr::Let {
                var: self.module.local("_", ty),
                value: Box::new(self.captured_release(inner, body, value.clone())),
                body: Box::new(release),
            };
        }
        self.self_cap = outer_self;
        if let Some((c, s)) = cell {
            release = self.then_release_opened(release, c, s, &name);
        }
        let release = Expr::Lambda {
            params: Vec::new(),
            ty: release_ty,
            body: Box::new(release),
            suspends: release_suspends || cell.is_some_and(|(_, s)| s),
        };
        let mut body = Expr::Tuple(vec![value, release]);
        if stateful {
            body = Expr::Let {
                var: state,
                value: Box::new(init.unwrap_or(Expr::Lit(Lit::Unit))),
                body: Box::new(body),
            };
        }
        if let Some((c, s)) = cell {
            body = Expr::Let {
                var: c,
                value: Box::new(self.new_opened_cell(s)),
                body: Box::new(body),
            };
        }
        (body, init_suspends)
    }

    /// `with` binds and body, with the rest of the with after each of `items` put inside the
    /// function that it runs in.
    pub(super) fn wrap_rest_items(
        &mut self,
        mut binds: Vec<WithBind>,
        body: Expr,
        ret: TypeId,
        mut items: Vec<RestItem>,
    ) -> Expr {
        if items.is_empty() {
            return Expr::With {
                binds,
                body: Box::new(body),
            };
        }
        let mut item = items.remove(0);
        let at = *item.at();
        let mut after = binds.split_off(at + 1);
        binds.pop();
        let run = match item {
            RestItem::Tasks(item) => {
                // The handler value of the group is bound first in its scope.
                for other in &mut items {
                    *other.at() -= at;
                }
                self.run_scope(&item, after, body, ret, items)
            }
            RestItem::Dyn(item) => {
                for other in &mut items {
                    *other.at() -= at + 1;
                }
                let rest = if after.is_empty() {
                    body
                } else {
                    self.wrap_rest_items(std::mem::take(&mut after), body, ret, items)
                };
                self.open_dyn(item, rest, ret)
            }
        };
        if binds.is_empty() {
            return run;
        }
        Expr::With {
            binds,
            body: Box::new(run),
        }
    }

    /// Opens a `dyn handler` with `rest`, of type `ret`, as what comes after the item.
    fn open_dyn(&mut self, item: DynItem, rest: Expr, ret: TypeId) -> Expr {
        let takes = self.module.locals[item.local].ty;
        let mut marks = RestMarks {
            suspends: self.rest_suspends(&rest),
            fails: item.fails != WithFails::No,
        };
        let mut args = item.args;
        let (member, provider, effect, op) = match item.opened {
            Opened::Handler { def, ty_args, ev } => {
                let f = self.fn_id(def, marks.copy());
                args.push(self.rest_lambda(item.local, takes, rest, ret, marks));
                args.extend(ev);
                let mut ty_args = ty_args;
                ty_args.push(ret);
                let call = super::direct_marked(&self.module, f, args, marks.fails);
                let call = generic_call(call, &ty_args);
                // The copy for a rest that does not fail is not marked as failing by the rest.
                return match item.fails {
                    WithFails::No => call,
                    fails => self.caught(call, fails),
                };
            }
            Opened::Member {
                member,
                provider,
                effect,
                op,
            } => (member, provider, effect, op),
        };
        let op = if marks.suspends {
            self.waiting_variant(member, op)
        } else {
            op
        };
        let def = &self.module.effects[effect].ops[op];
        let op_suspends = def.suspend;
        let open = |rest| {
            args.push(rest);
            Expr::Call {
                callee: Callee::Op {
                    handler: Box::new(provider),
                    effect,
                    op,
                    ty_args: Vec::new(),
                },
                args,
                fails: true,
                suspends: op_suspends,
            }
        };
        // What the operation takes: a rest that may fail, and that may suspend if it does.
        marks = RestMarks {
            suspends: op_suspends,
            fails: true,
        };
        let has_value = ret != TypeId::UNIT && ret != TypeId::NEVER;
        if !has_value {
            let rest = self.rest_lambda(item.local, takes, rest, TypeId::UNIT, marks);
            let call = self.caught(open(rest), item.fails);
            if ret == TypeId::UNIT {
                return call;
            }
            return Expr::Let {
                var: self.module.local("_", TypeId::UNIT),
                value: Box::new(call),
                body: Box::new(no_value()),
            };
        }
        let option = self.module.option_enum();
        let content = self.module.enum_type(option, vec![ret]);
        let (some, none) = (self.module.some_ctor(), self.module.none_ctor());
        let cell_ty = self.module.cell(content);
        let cell = self.module.local("value", cell_ty);
        let value = self.module.local("v", ret);
        let set = Expr::Let {
            var: value,
            value: Box::new(rest),
            body: Box::new(Expr::Builtin {
                op: Builtin::CellSet,
                ty_args: vec![content],
                args: vec![
                    Expr::Var(cell),
                    Expr::Ctor {
                        ctor: some,
                        ty_args: vec![ret],
                        args: vec![Expr::Var(value)],
                    },
                ],
            }),
        };
        let rest = self.rest_lambda(item.local, takes, set, TypeId::UNIT, marks);
        let call = self.caught(open(rest), item.fails);
        let got = self.module.local("v", ret);
        Expr::Let {
            var: cell,
            value: Box::new(Expr::Builtin {
                op: Builtin::CellNew,
                ty_args: vec![content],
                args: vec![Expr::Ctor {
                    ctor: none,
                    ty_args: vec![ret],
                    args: Vec::new(),
                }],
            }),
            body: Box::new(Expr::Let {
                var: self.module.local("_", TypeId::UNIT),
                value: Box::new(call),
                body: Box::new(Expr::Match {
                    scrutinee: Box::new(Expr::Builtin {
                        op: Builtin::CellGet,
                        ty_args: vec![content],
                        args: vec![Expr::Var(cell)],
                    }),
                    arms: vec![
                        Arm {
                            pat: Pat::Ctor {
                                ctor: some,
                                fields: vec![Pat::Bind(got)],
                            },
                            guard: None,
                            body: Expr::Var(got),
                        },
                        Arm {
                            pat: Pat::Wild,
                            guard: None,
                            body: no_value(),
                        },
                    ],
                }),
            }),
        }
    }

    fn rest_lambda(
        &mut self,
        param: Local,
        takes: TypeId,
        body: Expr,
        ret: TypeId,
        marks: RestMarks,
    ) -> Expr {
        Expr::Lambda {
            params: vec![param],
            ty: self.rest_ty(takes, ret, marks),
            body: Box::new(body),
            suspends: marks.suspends,
        }
    }

    /// `open`, a call that opens a `dyn handler` and may fail by its type. If the `with` cannot
    /// fail, no failure comes out of it, which the IR has to be told.
    ///
    /// Whether it can is not known when its E is a set type parameter: the copy of the `dyn
    /// handler` and the operation of a member are marked as failing in every instantiation, while
    /// the enclosing function is not in one with an empty E. An `Escape` without arms passes a
    /// failure on where the instantiation can fail, and says that none arrives where it cannot.
    fn caught(&self, open: Expr, fails: WithFails) -> Expr {
        let arms = match fails {
            WithFails::Yes => return open,
            WithFails::IfInstantiated => Vec::new(),
            WithFails::No => vec![Arm {
                pat: Pat::Wild,
                guard: None,
                body: no_value(),
            }],
        };
        Expr::Escape {
            body: Box::new(open),
            arms,
        }
    }

    /// Whether `e` may suspend, outside of its lambdas and of the `with`s that run in place
    /// (`lower/place.rs`).
    fn rest_suspends(&self, e: &Expr) -> bool {
        fn find(cx: &Lowerer<'_>, e: &Expr) -> bool {
            match e {
                Expr::Lambda { .. } => false,
                Expr::Call { suspends: true, .. } => true,
                Expr::Fiber { op, .. } if op.suspends() => true,
                Expr::Let { var, .. } if cx.immediate_withs.contains_key(var) => false,
                _ => {
                    let mut found = false;
                    e.for_each_child(&mut |c| found = found || find(cx, c));
                    found
                }
            }
        }
        find(self, e) || self.sleeps(e)
    }
}

/// Where a `dyn handler` ended without calling its rest and without a failure or a defect, which it
/// cannot (E4019).
fn no_value() -> Expr {
    Expr::Builtin {
        op: Builtin::Panic,
        ty_args: Vec::new(),
        args: vec![Expr::Lit(Lit::String(
            "a `dyn handler` ended without a `provide`".to_owned(),
        ))],
    }
}
