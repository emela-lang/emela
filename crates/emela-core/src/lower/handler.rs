//! Handlers (`[effect.handler]`): the functions a handler definition becomes.

use emela_resolve::hir::{DefId, HandlerKind, Item, Res};
use emela_types::{Row, Tag, Ty};

use crate::ir::{Callee, EffectId, Expr, FnType, Lit, Local, TypeId};

use super::{Lowerer, is_stateful};

impl<'a> Lowerer<'a> {
    /// Lowers a handler to IR functions (called from `define_fn`). Returns the parameters and body
    /// of the function that returns the handler value.
    ///
    /// A stateless handler is a function returning the handler value (operations as lambdas in
    /// declaration order). If it has dependencies (the R of operation bodies, spec 8.4), it takes
    /// the evidence table at the `with` as its last argument.
    ///
    /// A stateful handler (with fields, init or release, spec 8.4) becomes three functions. The init
    /// function (`name$init`) returns the state (self); the function returning the handler value
    /// takes the state as its first argument for the operation lambdas to capture; and the release
    /// function (`name$release`) takes the state and evaluates the release body. All three take the
    /// same evidence table as their last argument (dependencies(H) is the union of the R of init,
    /// release and operation bodies).
    pub(super) fn handler(&mut self, def: DefId) -> (Vec<Local>, TypeId, Expr) {
        let hir = self.hir;
        let Some(Item::Handler(h)) = hir.item(def) else {
            unreachable!("a handler definition");
        };
        let span = hir.defs[def].span;
        let Some((tables, ret)) = self.handler_tables(def) else {
            return (
                Vec::new(),
                TypeId::UNIT,
                self.unsupported_at("handler of an unknown effect", span),
            );
        };
        let takes_ev = self
            .types
            .handler_uses
            .get(def)
            .is_some_and(|r| self.row_needs_ev(r));
        let stateful = is_stateful(h);
        if stateful {
            self.handler_parts(def, h, takes_ev);
        }

        let mut params = Vec::new();
        if stateful {
            // Every operation's implicit self refers to this parameter.
            let state_ty = self.handler_state_ty(def, h);
            let state = self.module.local("self", state_ty);
            for op in &h.ops {
                self.locals.insert(op.self_local, state);
            }
            params.push(state);
        }
        self.ev = None;
        if takes_ev {
            let ev = self.ev_local();
            params.push(ev);
            self.ev = Some(ev);
        }
        let value = Expr::Call {
            callee: Callee::Direct {
                f: self.fn_id(def, 0),
                ty_args: Vec::new(),
            },
            args: params.iter().copied().map(Expr::Var).collect(),
            fails: false,
            suspends: false,
        };
        self.self_cap = Some((def, value));
        let value = self.handler_value(def, &tables);
        self.self_cap = None;
        // Missing operations have already been reported by the type checker (E4001).
        let value =
            value.unwrap_or_else(|| self.unsupported_at("handler with missing operations", span));
        (params, ret, value)
    }

    /// The effects of `def`, in the order of `Ty::Cap`, which is the order of the operation tables
    /// of a handler of several effects (`[effect.handler]`), and the type of its value. `None` if
    /// its effects are not known.
    pub(super) fn handler_tables(&mut self, def: DefId) -> Option<(Vec<(Tag, EffectId)>, TypeId)> {
        let effects = self.types.sigs.handler_effects(def).iter().cloned();
        let tags = match Ty::cap(effects, Row::empty()) {
            Ty::Cap(tags, _) if !tags.is_empty() => tags,
            _ => return None,
        };
        let tables: Vec<(Tag, EffectId)> = tags
            .into_iter()
            .map(|t| {
                let id = self.effect_id(&self.key_here(&t));
                (t, id)
            })
            .collect();
        let ret = match tables.as_slice() {
            [(_, one)] => self.module.handler(*one),
            many => {
                let elems = many.iter().map(|(_, e)| self.module.handler(*e)).collect();
                self.module.tuple(elems)
            }
        };
        Some((tables, ret))
    }

    /// The handler value of `def`, whose effects are `effects` ([`Self::handler_tables`]): the
    /// operations and members as lambdas over the locals in scope. `None` if one is missing.
    pub(super) fn handler_value(
        &mut self,
        def: DefId,
        effects: &[(Tag, EffectId)],
    ) -> Option<Expr> {
        let hir = self.hir;
        let Some(Item::Handler(h)) = hir.item(def) else {
            unreachable!("a handler definition");
        };
        // One table per effect; an operation goes into the table of the effect that declares it.
        let mut tables: Vec<Vec<Option<Expr>>> = effects
            .iter()
            .map(|(_, e)| vec![None; self.module.effects[*e].ops.len()])
            .collect();
        let table_of = |o: DefId| {
            let parent = hir.defs[o].parent?;
            effects.iter().position(|(t, _)| t.def == parent)
        };
        for op in &h.ops {
            let place = match op.op {
                Res::Def(o) => {
                    table_of(o).and_then(|k| Some((k, self.op_index(effects[k].0.def, o)?)))
                }
                _ => None,
            };
            let (Some((k, index)), Some(body)) = (place, op.body) else {
                continue;
            };
            // The implementation returns the result of the operation, also of a suspend fn
            // (`[effect.handler]`).
            let ps: Vec<Local> = op.params.iter().map(|p| self.local(p.local)).collect();
            let lowered = self.expr(body);
            let ret = self.ty(self.expr_ty(body));
            // If the body may suspend (awaiting an `@external suspend fn`, say), the implementation
            // is a generator too.
            let row_suspends = self
                .types
                .effects
                .get(body)
                .is_some_and(|r| self.row_suspends(r));
            // As in the type checker (E4303), an implementation is not a generator unless its
            // body's R is not Immediate and it contains a suspending call. With Clock in the body's
            // R, calling only `clock.now()` does not suspend. When R is Immediate but a true call
            // occurs (inside a `with` of a handler that does not wait), the backend runs it on the
            // spot, as in non-suspending function bodies. The `sleep` of TestClock waits for the
            // scheduler, which its R does not show (`[effect.state]`).
            let suspends = (row_suspends && super::suspend::has_suspending_call(&lowered))
                || self.sleeps(&lowered);
            // A failure in an operation body returns to the operation's caller (as with lambdas).
            let ty = self.module.func(FnType {
                params: ps.iter().map(|&l| self.module.locals[l].ty).collect(),
                ret,
                fails: self.types.errors.get(body).is_some_and(|r| !r.is_empty()),
                suspends,
                ev: false,
                uses: false,
                sets: None,
            });
            tables[k][index] = Some(Expr::Lambda {
                params: ps,
                ty,
                body: Box::new(lowered),
                suspends,
            });
        }
        // Handler members are implemented by the inner handlers (`lower/member.rs`).
        for &inner in &h.inner {
            let Some(Res::Def(member)) = hir.item(inner).and_then(|i| match i {
                Item::Handler(i) => i.member,
                _ => None,
            }) else {
                continue;
            };
            let Some(k) = table_of(member) else {
                continue;
            };
            for (index, op) in self.member_ops(&effects[k].0, effects[k].1, member) {
                tables[k][index] = Some(self.member_impl(inner, &op));
            }
        }
        if tables.iter().flatten().any(Option::is_none) {
            return None;
        }
        let name = match h.kind {
            // The handler that a `provide` makes is that of the `dyn handler` around it.
            HandlerKind::Provide => hir.defs[def].parent.unwrap_or(def),
            _ => def,
        };
        let name = hir.defs[name].name.to_string();
        let mut values: Vec<Expr> = tables
            .into_iter()
            .zip(effects)
            .map(|(ops, &(_, effect))| Expr::Handler {
                name: name.clone(),
                effect,
                ops: ops.into_iter().flatten().collect(),
            })
            .collect();
        // A handler of several effects returns the tuple of its tables, which share `self`.
        Some(if values.len() == 1 {
            values.pop().expect("one table")
        } else {
            Expr::Tuple(values)
        })
    }

    /// Lowers the bodies of a stateful handler's init and release functions.
    pub(super) fn handler_parts(
        &mut self,
        def: DefId,
        h: &emela_resolve::hir::HandlerItem,
        takes_ev: bool,
    ) {
        let (init, release) = self.handler_fns(def);
        let ev_param = |cx: &mut Self| {
            cx.ev = None;
            takes_ev.then(|| {
                let ev = cx.ev_local();
                cx.ev = Some(ev);
                ev
            })
        };
        let state_ty = self.handler_state_ty(def, h);

        // init's value is the handler's state. For a handler without init (no fields), the state
        // is its constructor's value if it has one (`ConsoleLogger`), otherwise `()`. init takes
        // its own parameters (`[effect.handler]`) before the table.
        let mut params: Vec<Local> = h.init_params.iter().map(|p| self.local(p.local)).collect();
        // An init that opens handler members takes the cell that keeps their release
        // (`lower/member.rs`).
        let opens = self.init_opens(def);
        let cell = opens.map(|s| {
            let ty = self.opened_cell_ty(s);
            (self.module.local("opened", ty), s)
        });
        params.extend(cell.map(|(c, _)| c));
        params.extend(ev_param(self));
        self.opened_cell = cell;
        let body = match (h.init, h.ctor.and_then(|c| self.ctors.get(c).copied())) {
            (Some(body), _) => {
                let body = self.expr(body);
                match cell {
                    Some((c, s)) => {
                        let name = self.hir.defs[def].name.to_string();
                        self.guard_init(body, state_ty, c, s, &name)
                    }
                    None => body,
                }
            }
            (None, Some(ctor)) => Expr::Ctor {
                ctor,
                ty_args: Vec::new(),
                args: Vec::new(),
            },
            (None, None) => Expr::Lit(Lit::Unit),
        };
        self.opened_cell = None;
        self.module.define(init, params, state_ty, body);
        self.module.functions[init].type_params = self.handler_type_params(def);

        if let (Some(f), Some((self_local, body))) = (release, h.release) {
            // The state's type, which the type checker gives as the handler's type even when the
            // state is `()` (no fields and no init).
            let state = self.local(self_local);
            self.module.locals[state].ty = state_ty;
            let mut params = vec![state];
            params.extend(ev_param(self));
            let value = Expr::Call {
                callee: Callee::Direct {
                    f: self.fn_id(def, 0),
                    ty_args: Vec::new(),
                },
                args: params.iter().copied().map(Expr::Var).collect(),
                fails: false,
                suspends: false,
            };
            self.self_cap = Some((def, value));
            // The release block's value is discarded (spec 8.4), but the function returns it as is.
            let ret = self.ty(self.expr_ty(body));
            let body = self.expr(body);
            self.self_cap = None;
            self.module.define(f, params, ret, body);
            self.module.functions[f].type_params = self.handler_type_params(def);
        }
    }

    /// The type arguments of a provider of a `with` (`[effect.with]`), as IR types.
    pub(super) fn bind_ty_args(&mut self, bind: &emela_types::WithBind) -> Vec<TypeId> {
        bind.ty_args.iter().map(|t| self.ty(t)).collect()
    }

    /// The effects of `handler` instantiated with the type arguments of an item, in the order
    /// written (provides(H), `[type.rules]`).
    pub(super) fn handler_tags(&self, handler: DefId, ty_args: &[Ty]) -> Vec<Tag> {
        let own = self.types.sigs.handler_effects(handler);
        if ty_args.is_empty() {
            return own.to_vec();
        }
        own.iter()
            .map(|t| t.map_args(|a| emela_types::substitute_bound(a, ty_args)))
            .collect()
    }
}
