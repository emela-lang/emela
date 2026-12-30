//! `with` (`[effect.with]`, `[dyn.with]`): providing handlers, their init and release, and the
//! evidence table of the body.

use emela_resolve::hir::{DefId, ExprId, Item, Res, Span, WithItem};
use emela_types::{ArgsSource, Row, Supplier, Tag, Ty};
use la_arena::ArenaMap;
use rustc_hash::FxHashMap;

use super::dynamic::{Opened, WithFails};
use crate::ir::{Callee, EffectId, Expr, FnId, Lit, Local, Type, TypeId, WITH_END, WithBind};

use super::{
    DynItem, EffectKey, Lowerer, OnFailure, RestItem, TaskItem, direct, direct_marked,
    generic_call, is_stateful, mentions,
};

type LayerKey = (usize, Vec<(DefId, usize)>);
type TupleEntry = ((DefId, usize, ArgsSource), Local, Vec<Local>);

impl<'a> Lowerer<'a> {
    /// `with H1, ..., Hn { body }`（8.3，14.2）．
    ///
    /// Builds the handlers in the initialization order chosen by the type checker
    /// (`ProgramTypes::with_handlers`; layers expanded, handlers overridden by later ones removed)
    /// and evaluates the body with the current evidence table extended by the provided effects. A
    /// handler's dependencies are satisfied by handlers in the same `with` providing other effects;
    /// the rest, and dependencies on its own effect, by the outer table. Dependency cycles have been
    /// reported by the type checker (E4101).
    ///
    /// For a stateful handler, init's value (the state) becomes a binding without release, and the
    /// handler value built from the state a binding with release (`WithBind::managed`). Without a
    /// release function, release is `()`.
    ///
    /// The arguments of init (`H(url: ...)`) and the capabilities that serve an effect
    /// (`Console by c`) come first, as bindings without release, in the order the items are
    /// written and with the outer table (`[dyn.with]`, `[effect.label]`). A failure there ends
    /// the `with` before any init runs, so nothing is released. The arguments of a handler a
    /// later item overrides are not evaluated.
    pub(super) fn with(
        &mut self,
        id: ExprId,
        items: &[WithItem],
        body: ExprId,
        span: Span,
    ) -> Expr {
        let hir = self.hir;
        let Some(info) = self.types.with_handlers.get(id) else {
            return self.unsupported("with without handlers", span);
        };
        // (supplier, key of the provided effect).
        let mut hs: Vec<(Supplier, EffectKey)> = Vec::new();
        for bind in &info.binds {
            let own = self.key_here(&bind.effect);
            match &bind.supplier {
                Supplier::Handler(def) => {
                    // Errors go at the handler as written; for handlers expanded from a layer, at
                    // the `with`.
                    let span = items
                        .iter()
                        .find_map(|item| match item.by {
                            Some((res, s)) if res == Res::Def(*def) => Some(s),
                            None if item.res == Res::Def(*def) => Some(item.span),
                            _ => None,
                        })
                        .unwrap_or(span);
                    if !matches!(hir.item(*def), Some(Item::Handler(_))) {
                        return self.unsupported("this kind of handler", span);
                    }
                }
                Supplier::Effect(_) | Supplier::Cap(_) | Supplier::Member { .. } => {}
            }
            hs.push((bind.supplier.clone(), own));
        }
        // Whether each provider provides its effect by name; a bound item is reached only through
        // its name (`[effect.with]`).
        let named: Vec<bool> = info.binds.iter().map(|b| b.named).collect();
        let outer = self.ev;
        let mut locals: Vec<Local> = Vec::with_capacity(hs.len());
        let mut binds = Vec::new();
        // What the built-in handlers of this with make belongs to it (`Scheduler.with_begin`),
        // except a state, which no task waits for (`lower/state.rs`).
        if hs
            .iter()
            .any(|(s, _)| {
                matches!(s, Supplier::Handler(h) if self.is_builtin_handler(*h) && !self.is_state(*h))
            })
        {
            let begin = self.scheduler_call("with_begin", Vec::new(), Vec::new());
            let ty = self.scheduler_ty("With");
            let with = self.module.local("with", ty);
            let end = vec![Expr::Var(with)];
            let end = self.scheduler_call("with_end", Vec::new(), end);
            binds.push(WithBind::cleanup(with, begin, WITH_END, end));
        }
        let mut written_args: FxHashMap<ExprId, Local> = FxHashMap::default();
        for (i, item) in items.iter().enumerate() {
            if !info.initialized.get(i).copied().unwrap_or(false) {
                continue;
            }
            let (_, args) = item.supplier();
            let args = args.iter().flat_map(|a| &a.args).map(|a| a.value);
            for arg in args.chain(item.by_value) {
                let ty = self.value_ty(arg);
                let l = self.module.local("arg", ty);
                let value = self.expr(arg);
                binds.push(WithBind::new(l, value));
                written_args.insert(arg, l);
            }
        }
        // Step 1 of `[dyn.with]` for items expanded from layers: evaluate nested layer arguments
        // and each non-overridden expanded item's pure argument expressions with the layer's
        // parameter values, before any `init` runs.
        let mut layer_param_env: FxHashMap<LayerKey, Vec<Local>> = FxHashMap::default();
        let mut layer_item_args: FxHashMap<LayerKey, Vec<Local>> = FxHashMap::default();
        let mut layer_cap_receiver: FxHashMap<LayerKey, Local> = FxHashMap::default();
        for bind in &info.binds {
            if bind.layer_path.is_empty() {
                continue;
            }
            let origin = bind.origin;
            let root_key: LayerKey = (origin, Vec::new());
            let mut cur_params = layer_param_env
                .entry(root_key)
                .or_insert_with(|| {
                    self.types
                        .with_args
                        .get(id)
                        .and_then(|v| v.get(origin))
                        .into_iter()
                        .flatten()
                        .flatten()
                        .map(|arg| written_args[arg])
                        .collect()
                })
                .clone();
            for step in 0..bind.layer_path.len() - 1 {
                let (parent_layer, member_idx) = bind.layer_path[step];
                let next_key: LayerKey = (origin, bind.layer_path[..=step].to_vec());
                if let Some(existing) = layer_param_env.get(&next_key) {
                    cur_params = existing.clone();
                    continue;
                }
                let args: Vec<ExprId> = self
                    .types
                    .layer_args
                    .get(parent_layer)
                    .and_then(|ms| ms.get(member_idx))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .copied()
                    .collect();
                let mut next_params = Vec::with_capacity(args.len());
                for arg in args {
                    let f = self.layer_arg(parent_layer, arg);
                    let call_args: Vec<Expr> = cur_params.iter().map(|&l| Expr::Var(l)).collect();
                    let ty = self.value_ty(arg);
                    let l = self.module.local("larg", ty);
                    binds.push(WithBind::new(l, direct(f, call_args, false)));
                    next_params.push(l);
                }
                layer_param_env.insert(next_key, next_params.clone());
                cur_params = next_params;
            }
            let leaf_key: LayerKey = (origin, bind.layer_path.clone());
            if !layer_item_args.contains_key(&leaf_key) {
                let (leaf_layer, leaf_member) = *bind.layer_path.last().unwrap();
                let args: Vec<ExprId> = self
                    .types
                    .layer_args
                    .get(leaf_layer)
                    .and_then(|ms| ms.get(leaf_member))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .copied()
                    .collect();
                let mut eval_args = Vec::with_capacity(args.len());
                for arg in args {
                    let f = self.layer_arg(leaf_layer, arg);
                    let call_args: Vec<Expr> = cur_params.iter().map(|&l| Expr::Var(l)).collect();
                    let ty = self.value_ty(arg);
                    let l = self.module.local("larg", ty);
                    binds.push(WithBind::new(l, direct(f, call_args, false)));
                    eval_args.push(l);
                }
                layer_item_args.insert(leaf_key.clone(), eval_args);
            }
            if let Supplier::Member {
                provider: emela_types::MemberProvider::Cap(cap_expr),
                ..
            } = &bind.supplier
                && !layer_cap_receiver.contains_key(&leaf_key)
                && let (leaf_layer, _) = *bind.layer_path.last().unwrap()
                && let emela_resolve::hir::ExprKind::Path(Res::Local(param_local)) =
                    hir.exprs[*cap_expr].kind
                && let Some(Item::Layer(l_item)) = hir.item(leaf_layer)
                && let Some(idx) = l_item.params.iter().position(|p| p.local == param_local)
                && let Some(&cap_local) = cur_params.get(idx)
            {
                layer_cap_receiver.insert(leaf_key, cap_local);
            }
        }
        // A handler of several effects has a bind for each effect it provides. It is initialized
        // once, at its first bind (`[effect.with]`): the tuple of its handlers is bound with its
        // release as a cleanup, then each handler is taken from the tuple and bound so that it
        // is marked released when the `with` ends. Each bind of the handler refers to its own.
        // (handler, origin, where its arguments are) → the tuple and its handlers.
        let mut tuples: Vec<TupleEntry> = Vec::new();
        // An item that opens a handler member of several effects has a bind for each of them,
        // and opens it once, at its first bind, as a handler of several effects is initialized
        // (`[effect.with]`): (origin, where its arguments are) → the tuple it opened and the
        // handlers in it.
        let mut opened_parts: Vec<((usize, ArgsSource), Local, Vec<Local>)> = Vec::new();
        // The items of groups and backgrounds (`lower/fiber.rs`), and those that open a
        // `dyn handler` (`lower/dynamic.rs`).
        let mut rests: Vec<RestItem> = Vec::new();
        // The value and the marks of a `with` around a `provide` are those of the rest it calls
        // (`lower/dynamic.rs`).
        let around = self.rest_of_with(id).map(|r| (r.ret, r.marks));
        let with_fails = around.is_some_and(|(_, marks)| marks.fails)
            || self.types.errors.get(id).is_some_and(|r| !r.is_empty());
        let dyn_fails = match (around, self.types.errors.get(id)) {
            _ if !with_fails => WithFails::No,
            // The copy of the `dyn handler` for a rest that may fail is marked as failing itself.
            (Some((_, marks)), _) if marks.fails => WithFails::Yes,
            (_, Some(errors)) if self.only_set_params(errors) => WithFails::IfInstantiated,
            _ => WithFails::Yes,
        };
        for (i, (supplier, own)) in hs.iter().enumerate() {
            let own_id = self.effect_id(own);
            let handler_ty = self.module.handler_effect(own_id);
            let handler_ty = self.module.handler(handler_ty);
            if let Supplier::Handler(h) = supplier
                && let Some((_, _, parts)) = tuples
                    .iter()
                    .find(|(k, _, _)| *k == (*h, info.binds[i].origin, info.binds[i].args))
            {
                let bind = &info.binds[i];
                let part = parts[self.tuple_index(*h, &bind.ty_args, &bind.effect)];
                let l = self.module.local("h", handler_ty);
                locals.push(l);
                binds.push(WithBind::new(l, Expr::Var(part)));
                continue;
            }
            let h = match supplier {
                Supplier::Handler(h) => *h,
                // Opening a handler member (`lower/member.rs`): the pair of the handler value and
                // its release, then the handler value bound with that release.
                Supplier::Member {
                    member,
                    provider,
                    item: _,
                } => {
                    let open_key = (info.binds[i].origin, info.binds[i].args);
                    if let Some((_, _, parts)) =
                        opened_parts.iter().find(|(k, _, _)| *k == open_key)
                    {
                        let part = parts[self.member_part(*member, &info.binds[i].effect)];
                        let l = self.module.local("h", handler_ty);
                        locals.push(l);
                        binds.push(WithBind::new(l, Expr::Var(part)));
                        continue;
                    }
                    let earlier: Vec<(EffectKey, Local)> = hs[..i]
                        .iter()
                        .zip(&locals)
                        .zip(&named)
                        .filter(|(_, n)| **n)
                        .map(|(((_, k), &l), _)| (k.clone(), l))
                        .collect();
                    let cap_override = if info.binds[i].layer_path.is_empty() {
                        None
                    } else {
                        layer_cap_receiver
                            .get(&(info.binds[i].origin, info.binds[i].layer_path.clone()))
                            .copied()
                    };
                    let Some((value, effect, index)) =
                        self.member_provider(*member, provider, &earlier, cap_override)
                    else {
                        return self.unsupported("handler member without a provider", span);
                    };
                    let op = self.module.effects[effect].ops[index].clone();
                    let args =
                        self.bind_init_args(id, &info.binds[i], &written_args, &layer_item_args);
                    if self.is_dyn_member(*member) {
                        let rest = op.params.last().expect("the rest of the with");
                        let h_ty = match self.module.ty(*rest) {
                            Type::Fn(f) => f.params[0],
                            _ => unreachable!("the rest of the with is a function"),
                        };
                        let l = self.module.local("h", h_ty);
                        rests.push(RestItem::Dyn(DynItem {
                            at: binds.len(),
                            local: l,
                            opened: Opened::Member {
                                member: *member,
                                provider: value,
                                effect,
                                op: index,
                            },
                            args,
                            fails: dyn_fails,
                        }));
                        binds.push(WithBind::new(l, Expr::Lit(Lit::Unit)));
                        if let Type::Tuple(tys) = self.module.ty(h_ty).clone() {
                            let parts = self.member_parts(l, tys, &op.name, &mut binds);
                            let k = self.member_part(*member, &info.binds[i].effect);
                            let own = self.module.local("h", handler_ty);
                            binds.push(WithBind::new(own, Expr::Var(parts[k])));
                            locals.push(own);
                            opened_parts.push((open_key, l, parts));
                        } else {
                            locals.push(l);
                        }
                        continue;
                    }
                    let pair = self.module.local("opened", op.ret);
                    let open = Expr::Call {
                        callee: Callee::Op {
                            handler: Box::new(value),
                            effect,
                            op: index,
                            ty_args: Vec::new(),
                        },
                        args,
                        fails: op.fails,
                        suspends: op.suspend,
                    };
                    let open = self.builtin_direct(open);
                    binds.push(WithBind::new(pair, open));
                    let (h_ty, release_ty) = match self.module.ty(op.ret) {
                        Type::Tuple(elems) => (elems[0], elems[1]),
                        _ => unreachable!("a member's operation returns a pair"),
                    };
                    let l = self.module.local("h", h_ty);
                    let release = Expr::Call {
                        callee: Callee::Indirect(Box::new(super::member::tuple_get(
                            pair,
                            1,
                            2,
                            release_ty,
                            &mut self.module,
                        ))),
                        args: Vec::new(),
                        fails: false,
                        suspends: op.suspend,
                    };
                    let value = super::member::tuple_get(pair, 0, 2, h_ty, &mut self.module);
                    // A handler member of several effects opens the tuple of their handlers
                    // (`[effect.handler]`): the tuple gets the release, and each handler in it is
                    // marked released, as at an item of a handler of several effects. Each bind
                    // refers to the handler of its effect; a name bound to the item is the tuple.
                    if let Type::Tuple(tys) = self.module.ty(h_ty).clone() {
                        binds.push(WithBind::cleanup(l, value, &op.name, release));
                        let parts = self.member_parts(l, tys, &op.name, &mut binds);
                        let k = self.member_part(*member, &info.binds[i].effect);
                        let own = self.module.local("h", handler_ty);
                        binds.push(WithBind::new(own, Expr::Var(parts[k])));
                        locals.push(own);
                        opened_parts.push((open_key, l, parts));
                        continue;
                    }
                    locals.push(l);
                    binds.push(WithBind::managed(l, value, &op.name, release));
                    continue;
                }
                // The handler of a capability, evaluated above: nothing is made or released
                // (`[effect.label]`).
                Supplier::Cap(cap) => {
                    let Some(&value) = written_args.get(cap) else {
                        return self.unsupported("capability that was not evaluated", span);
                    };
                    let l = self.module.local("h", handler_ty);
                    locals.push(l);
                    binds.push(WithBind::new(l, Expr::Var(value)));
                    continue;
                }
                // The provider of an effect already in scope: a handler in the same `with`
                // initialized earlier, or the one the outer table holds (issue #255). An item
                // `x = E` is bound to it, and makes no handler and no release (`[effect.with]`).
                Supplier::Effect(tag) => {
                    let key = self.key_here(tag);
                    let found = (0..i).find(|&j| named[j] && hs[j].1 == key);
                    let value = match found {
                        Some(j) => Expr::Var(locals[j]),
                        None => match self.lookup_effect(&key) {
                            Some(e) => e,
                            None => return self.unsupported("label without a provider", span),
                        },
                    };
                    let l = self.module.local("h", handler_ty);
                    locals.push(l);
                    binds.push(WithBind::new(l, value));
                    continue;
                }
            };
            // A built-in handler: its value binds the runtime object it makes, and its release
            // does nothing (`lower/builtin_handler.rs`).
            if self.is_builtin_handler(h) {
                let args = self.bind_init_args(id, &info.binds[i], &written_args, &layer_item_args);
                // A group or a background: the rest of the with runs in its run-time scope
                // (`lower/fiber.rs`).
                let generator = self.is_generator(own_id);
                let background = self.task_handler(own_id);
                if generator || background.is_some() {
                    let l = self.module.local("h", handler_ty);
                    let earlier: Vec<(EffectId, Expr)> = hs[..i]
                        .iter()
                        .zip(&locals)
                        .zip(&named)
                        .filter(|(_, n)| **n)
                        .map(|(((_, k), &l), _)| (self.effect_id(k), Expr::Var(l)))
                        .collect();
                    let ev = if earlier.is_empty() {
                        self.ev_arg()
                    } else {
                        Expr::Provide {
                            base: outer.map(|l| Box::new(Expr::Var(l))),
                            bindings: earlier,
                        }
                    };
                    locals.push(l);
                    let Some(background) = background else {
                        let body = args.into_iter().next();
                        let ty = self.on_failure_ty(id, info.binds[i].args);
                        let shown = self.item_shown(items, &info.binds[i]);
                        let value = body.zip(ty).and_then(|(body, ty)| {
                            let ty_args = &info.binds[i].ty_args;
                            let driver = self.generator_driver(own_id, ty_args, body, &ty, ev)?;
                            self.builtin_handler(h, own_id, vec![driver], &shown)
                        });
                        let (Some(value), Some(release)) = (value, self.generator_close(l, own_id))
                        else {
                            return self.unsupported("Generator", span);
                        };
                        binds.push(WithBind::managed(l, value, "Generator", release));
                        continue;
                    };
                    let fails =
                        with_fails || self.tasks_fail(id, &info.binds[i].ty_args, background);
                    let background = match (background, args.into_iter().next()) {
                        (true, Some(value)) => {
                            let Some(f_ty) = self.on_failure_ty(id, info.binds[i].args) else {
                                return self.unsupported("Task.Background", span);
                            };
                            let ty = self.ty(&f_ty);
                            Some(OnFailure {
                                value,
                                ty,
                                takes_ev: self.ty_takes_ev(&f_ty),
                                suspends: self.ty_suspends(&f_ty),
                            })
                        }
                        (false, _) => None,
                        (true, None) => return self.unsupported("Task.Background", span),
                    };
                    rests.push(RestItem::Tasks(TaskItem {
                        at: binds.len(),
                        local: l,
                        effect: own_id,
                        background,
                        ev,
                        fails,
                    }));
                    binds.push(WithBind::new(l, Expr::Lit(Lit::Unit)));
                    continue;
                }
                let shown = self.item_shown(items, &info.binds[i]);
                let Some(value) = self.builtin_handler(h, own_id, args, &shown) else {
                    return self.unsupported("this built-in handler", span);
                };
                let l = self.module.local("h", handler_ty);
                locals.push(l);
                binds.push(WithBind::new(l, value));
                continue;
            }
            // The type arguments of a handler with type parameters (`[effect.with]`): its
            // functions are generic, and its effects and requirements are instantiated.
            let bind = &info.binds[i];
            let ty_args = self.bind_ty_args(bind);
            let ctx = if self
                .types
                .handler_uses
                .get(h)
                .is_some_and(|r| self.row_needs_ev(r))
            {
                // Dependencies satisfied by handlers of other effects initialized earlier in the
                // same `with`. Those on any of the handler's own effects are met from outside
                // (`[effect.handler]`). A handler that is the source of an item (`X by H`)
                // provides only X, so its dependencies on the other effects it implements, and on
                // the underlying effect of a label X, are met in the same `with` too
                // (`[effect.label]`), as `layer::with_entries` orders it.
                let row = self.types.handler_uses.get(h).cloned().unwrap_or_default();
                let row = row.map_tys(|t| emela_types::substitute_bound(t, &bind.ty_args));
                let source = bind.layer_path.is_empty()
                    && items.get(bind.origin).is_some_and(|item| item.by.is_some());
                let owns: Vec<EffectKey> = if source {
                    Vec::new()
                } else {
                    let effects = self.handler_tags(h, &bind.ty_args);
                    effects.iter().map(|t| self.key_here(t)).collect()
                };
                let keys: Vec<EffectKey> = row
                    .tags()
                    .map(|t| self.key_here(t))
                    .filter(|y| y != own && !owns.contains(y))
                    .collect();
                let bindings: Vec<(EffectId, Expr)> = keys
                    .into_iter()
                    .filter_map(|y| {
                        let j = (0..i).find(|&j| named[j] && hs[j].1 == y)?;
                        Some((self.effect_id(&y), Expr::Var(locals[j])))
                    })
                    .collect();
                Some(if bindings.is_empty() {
                    self.ev_arg()
                } else {
                    Expr::Provide {
                        base: outer.map(|l| Box::new(Expr::Var(l))),
                        bindings,
                    }
                })
            } else {
                None
            };
            let l = self.module.local("h", handler_ty);
            locals.push(l);
            let Some(Item::Handler(item)) = hir.item(h) else {
                unreachable!("a handler definition");
            };
            // For a handler of several effects, the value is bound to the tuple, and `l` takes its
            // own handler from it after.
            let several = self.types.sigs.handler_effects(h).len() > 1;
            let target = if several {
                let ty = Ty::cap(self.handler_tags(h, &bind.ty_args), Row::empty());
                let ty = self.ty(&ty);
                self.module.local("hs", ty)
            } else {
                l
            };
            if item.is_dyn() {
                let args = self.bind_init_args(id, &info.binds[i], &written_args, &layer_item_args);
                rests.push(RestItem::Dyn(DynItem {
                    at: binds.len(),
                    local: target,
                    opened: Opened::Handler {
                        def: h,
                        ty_args,
                        ev: ctx,
                    },
                    args,
                    fails: dyn_fails,
                }));
                binds.push(WithBind::new(target, Expr::Lit(Lit::Unit)));
                if several {
                    let name = hir.defs[h].name.as_str();
                    let parts =
                        self.bind_tuple_parts(h, &bind.ty_args, target, Some(name), &mut binds);
                    let part = parts[self.tuple_index(h, &bind.ty_args, &bind.effect)];
                    binds.push(WithBind::new(l, Expr::Var(part)));
                    tuples.push(((h, info.binds[i].origin, info.binds[i].args), target, parts));
                }
                continue;
            }
            let f = self.fn_id(h, 0);
            if !is_stateful(item) {
                binds.push(WithBind::new(
                    target,
                    generic_call(direct(f, ctx.into_iter().collect(), false), &ty_args),
                ));
                if several {
                    let parts = self.bind_tuple_parts(h, &bind.ty_args, target, None, &mut binds);
                    let part = parts[self.tuple_index(h, &bind.ty_args, &bind.effect)];
                    binds.push(WithBind::new(l, Expr::Var(part)));
                    tuples.push(((h, info.binds[i].origin, info.binds[i].args), target, parts));
                }
                continue;
            }
            // A stateful handler uses the table three times, so bind it to a variable.
            let ctx = ctx.map(|c| match c {
                Expr::Var(_) | Expr::Lit(_) => c,
                c => {
                    let v = self.ev_local();
                    binds.push(WithBind::new(v, c));
                    Expr::Var(v)
                }
            });
            let (init, release) = self.handler_fns(h);
            let state_ty = self.handler_state_ty(h, item);
            let state_ty = self.module.types.subst(state_ty, &ty_args);
            let state = self.module.local("self", state_ty);
            let init_fails = self
                .types
                .handler_fails
                .get(h)
                .is_some_and(|r| !r.is_empty());
            let mut init_args =
                self.bind_init_args(id, &info.binds[i], &written_args, &layer_item_args);
            // An init that opens handler members keeps their release in a cell; they are released
            // after the handler's release (`lower/member.rs`).
            let cell = self.init_opens(h).map(|s| {
                let ty = self.opened_cell_ty(s);
                (self.module.local("opened", ty), s)
            });
            if let Some((c, s)) = cell {
                let value = self.new_opened_cell(s);
                binds.push(WithBind::new(c, value));
                init_args.push(Expr::Var(c));
            }
            init_args.extend(ctx.clone());
            binds.push(WithBind::new(
                state,
                generic_call(
                    direct_marked(&self.module, init, init_args, init_fails),
                    &ty_args,
                ),
            ));
            let with_state = |ctx: &Option<Expr>| {
                std::iter::once(Expr::Var(state))
                    .chain(ctx.clone())
                    .collect::<Vec<_>>()
            };
            let mut release = match release {
                Some(r) => generic_call(
                    direct_marked(&self.module, r, with_state(&ctx), false),
                    &ty_args,
                ),
                None => Expr::Lit(Lit::Unit),
            };
            if let Some((c, s)) = cell {
                let name = hir.defs[h].name.to_string();
                release = self.then_release_opened(release, c, s, &name);
            }
            if several {
                let name = hir.defs[h].name.as_str();
                binds.push(WithBind::cleanup(
                    target,
                    generic_call(direct(f, with_state(&ctx), false), &ty_args),
                    name,
                    release,
                ));
                let parts = self.bind_tuple_parts(h, &bind.ty_args, target, Some(name), &mut binds);
                let part = parts[self.tuple_index(h, &bind.ty_args, &bind.effect)];
                binds.push(WithBind::new(l, Expr::Var(part)));
                tuples.push(((h, info.binds[i].origin, info.binds[i].args), target, parts));
                continue;
            }
            binds.push(WithBind::managed(
                target,
                generic_call(direct(f, with_state(&ctx), false), &ty_args),
                &hir.defs[h].name,
                release,
            ));
        }
        // A name bound to an item is the handler value of that item (`[effect.with]`): the tuple
        // of a handler of several effects.
        for (b, &l) in info.binds.iter().zip(&locals) {
            if let ArgsSource::Item(origin) = b.args
                && let Some(item) = items.get(origin)
                && let Some(local) = item.bind
            {
                let value = match &b.supplier {
                    Supplier::Handler(h) => tuples
                        .iter()
                        .find(|(k, _, _)| *k == (*h, b.origin, b.args))
                        .map_or(l, |(_, all, _)| *all),
                    Supplier::Member { .. } => opened_parts
                        .iter()
                        .find(|(k, _, _)| *k == (b.origin, b.args))
                        .map_or(l, |(_, all, _)| *all),
                    Supplier::Effect(_) | Supplier::Cap(_) => l,
                };
                self.locals.insert(local, value);
            }
        }
        // Handler members that the init around opens through this `with`'s handlers are released
        // at its end, before its handlers (`[effect.handler]`, `lower/member.rs`).
        let opens: Vec<DefId> = self
            .types
            .member_open_withs
            .iter()
            .filter(|(_, w)| **w == id)
            .filter_map(|(callee, _)| self.types.members.get(callee).copied())
            .collect();
        let with_cell = (!opens.is_empty()).then(|| {
            let s = opens
                .iter()
                .any(|&m| super::member::member_suspends(hir, m));
            let ty = self.opened_cell_ty(s);
            let c = self.module.local("opened", ty);
            let value = self.new_opened_cell(s);
            let release = self.release_opened(c, s);
            binds.push(WithBind::cleanup(c, value, "opened", release));
            (c, s)
        });
        if let Some(cell) = with_cell {
            self.with_cells.push((id, cell));
        }
        let ctx = self.ev_local();
        let depth = self.bound.len();
        for (((_, effect), &l), _) in hs.iter().zip(&locals).zip(&named).filter(|(_, n)| **n) {
            self.bound.push((effect.clone(), l));
        }
        self.ev = Some(ctx);
        let body = self.expr(body);
        self.ev = outer;
        self.bound.truncate(depth);
        if with_cell.is_some() {
            self.with_cells.pop();
        }
        // Not built if the body does not use the table (when `use` only refers to this `with`'s
        // handlers directly).
        if mentions(&body, ctx) {
            let bindings = hs
                .iter()
                .zip(&locals)
                .zip(&named)
                .filter(|(_, n)| **n)
                .map(|(((_, effect), &l), _)| (effect, l))
                .map(|(effect, l)| (self.effect_id(effect), Expr::Var(l)))
                .collect();
            binds.push(WithBind::new(
                ctx,
                Expr::Provide {
                    base: outer.map(|l| Box::new(Expr::Var(l))),
                    bindings,
                },
            ));
        }
        let ret = match around {
            Some((ret, _)) => ret,
            None => self.ty(self.expr_ty(id)),
        };
        let immediate = !around.is_some_and(|(_, marks)| marks.suspends)
            && (self.types.effects.get(id)).is_some_and(|r| !self.row_suspends(r));
        let with = self.wrap_rest_items(binds, body, ret, rests);
        if !immediate {
            return with;
        }
        let value = self.module.local("value", ret);
        self.immediate_withs.insert(value, with_fails);
        Expr::Let {
            var: value,
            value: Box::new(with),
            body: Box::new(Expr::Var(value)),
        }
    }

    /// The handlers in `all`, the tuple that the handler member `name` of several effects opens,
    /// each bound so that it is marked released when the `with` ends.
    fn member_parts(
        &mut self,
        all: Local,
        tys: Vec<TypeId>,
        name: &str,
        binds: &mut Vec<WithBind>,
    ) -> Vec<Local> {
        let n = tys.len();
        tys.into_iter()
            .enumerate()
            .map(|(k, ty)| {
                let part = self.module.local("h", ty);
                let value = super::member::tuple_get(all, k, n, ty, &mut self.module);
                binds.push(WithBind::managed(part, value, name, Expr::Lit(Lit::Unit)));
                part
            })
            .collect()
    }

    /// What the notes of an exhaustion call the capability of `bind`: the
    /// name of its with item, or its effect as written in a type when it has none (an item of a
    /// layer never has one). A type parameter in the effect is shown by its name in the source.
    fn item_shown(&self, items: &[WithItem], bind: &emela_types::WithBind) -> String {
        if bind.layer_path.is_empty()
            && let Some(local) = items.get(bind.origin).and_then(|item| item.bind)
        {
            return self.hir.locals[local].name.to_string();
        }
        let params = self
            .current_def
            .and_then(|def| self.types.sigs.get(def))
            .map_or(&[][..], |sig| &sig.scheme.params);
        let cap = Ty::cap(vec![bind.effect.clone()], Row::empty());
        let shown = cap
            .display_with(&self.types.ty_table.cons, params)
            .to_string();
        shown.strip_prefix("use ").unwrap_or(&shown).to_owned()
    }

    /// Whether the tasks of a group or a background at an item of the with `id` may fail, and with
    /// them the run-time scope. For a group, the E of the with, which includes that of its tasks
    /// (`[task.group]`); for a background, the E of its tasks, its first type argument
    /// (`[task.background]`).
    pub(super) fn tasks_fail(&self, id: ExprId, ty_args: &[Ty], background: bool) -> bool {
        let with = self.types.errors.get(id).is_some_and(|r| !r.is_empty());
        match ty_args.first() {
            Some(Ty::Set(_, row)) if background => with || !row.is_empty(),
            _ => with,
        }
    }

    /// The type of the first argument of a built-in handler (`on_failure` of `Task.Background`,
    /// `body` of `Generator`) at an item of the with `id`.
    pub(super) fn on_failure_ty(&self, id: ExprId, source: ArgsSource) -> Option<Ty> {
        let arg = match source {
            ArgsSource::Item(i) => self
                .types
                .with_args
                .get(id)?
                .get(i)?
                .first()?
                .as_ref()
                .copied()?,
            ArgsSource::Layer { layer, member } => self
                .types
                .layer_args
                .get(layer)?
                .get(member)?
                .first()?
                .as_ref()
                .copied()?,
        };
        Some(self.expr_ty(arg).clone())
    }

    /// The effects of `handler`, a handler of several effects, in the order of its tuple of
    /// handlers (`Ty::Cap`), instantiated with `ty_args` (`[effect.with]`).
    pub(super) fn tuple_tags(&self, handler: DefId, ty_args: &[Ty]) -> Vec<Tag> {
        match Ty::cap(self.handler_tags(handler, ty_args), Row::empty()) {
            Ty::Cap(tags, _) => tags,
            _ => unreachable!("a capability type"),
        }
    }

    /// The position of the handler of `effect` in the tuple of the handlers that the handler
    /// member `member` of several effects opens: the order of effects(M) in `Ty::Cap`. For a
    /// label (`L by F.M(a)`), that of its underlying effect (`[effect.label]`).
    pub(super) fn member_part(&self, member: DefId, effect: &Tag) -> usize {
        let base = self.types.sigs.base_of(effect).def;
        let tags = match self.types.sigs.get(member).map(|s| &s.scheme.ty) {
            Some(Ty::Fn(f)) => match &f.ret {
                Ty::Cap(tags, _) => tags.clone(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        tags.iter()
            .position(|t| t.def == effect.def || t.def == base)
            .expect("the bind's effect is one of the member's")
    }

    /// The position of the handler of `effect` in the tuple of the handlers of `handler`. For a
    /// label (`L by H`), that of its underlying effect (`[effect.label]`).
    pub(super) fn tuple_index(&self, handler: DefId, ty_args: &[Ty], effect: &Tag) -> usize {
        let base = self.types.sigs.base_of(effect);
        self.tuple_tags(handler, ty_args)
            .iter()
            .position(|t| t == effect || t == base)
            .expect("the bind's effect is one of the handler's")
    }

    /// Binds each handler in the tuple `all` of the handlers of `handler`, in order. With
    /// `release` (the handler's name), each is marked released when the `with` ends, as the value
    /// of a handler with release is (`WithBind::managed`); the tuple itself is not a handler.
    pub(super) fn bind_tuple_parts(
        &mut self,
        handler: DefId,
        ty_args: &[Ty],
        all: Local,
        release: Option<&str>,
        binds: &mut Vec<WithBind>,
    ) -> Vec<Local> {
        let tags = self.tuple_tags(handler, ty_args);
        let n = tags.len();
        tags.iter()
            .enumerate()
            .map(|(k, tag)| {
                let id = self.effect_id(&self.key_here(tag));
                let id = self.module.handler_effect(id);
                let ty = self.module.handler(id);
                let part = self.module.local("h", ty);
                let value = super::member::tuple_get(all, k, n, ty, &mut self.module);
                binds.push(match release {
                    Some(name) => WithBind::managed(part, value, name, Expr::Lit(Lit::Unit)),
                    None => WithBind::new(part, value),
                });
                part
            })
            .collect()
    }

    /// The arguments of a handler's init or handler member at the `with` `id`, in parameter
    /// order. Those written in the `with` are the locals they were bound to; those written in a
    /// layer were pre-evaluated in step 1 of `[dyn.with]` into `layer_item_args`.
    fn bind_init_args(
        &mut self,
        id: ExprId,
        bind: &emela_types::WithBind,
        written: &FxHashMap<ExprId, Local>,
        layer_item_args: &FxHashMap<LayerKey, Vec<Local>>,
    ) -> Vec<Expr> {
        if !bind.layer_path.is_empty() {
            return layer_item_args
                .get(&(bind.origin, bind.layer_path.clone()))
                .into_iter()
                .flatten()
                .map(|&l| Expr::Var(l))
                .collect();
        }
        self.init_args(id, bind.args, written)
    }

    /// The arguments of a handler's init at the `with` `id`, in parameter order. Those written in
    /// the `with` are the locals they were bound to; those written in a layer are computed by
    /// their own functions ([`Self::layer_arg`]).
    pub(super) fn init_args(
        &mut self,
        id: ExprId,
        source: ArgsSource,
        written: &FxHashMap<ExprId, Local>,
    ) -> Vec<Expr> {
        let types = self.types;
        // Lowering runs only without type errors, so every parameter has its argument.
        match source {
            ArgsSource::Item(i) => types
                .with_args
                .get(id)
                .and_then(|items| items.get(i))
                .into_iter()
                .flatten()
                .flatten()
                .map(|arg| Expr::Var(written[arg]))
                .collect(),
            ArgsSource::Layer { layer, member } => types
                .layer_args
                .get(layer)
                .and_then(|members| members.get(member))
                .into_iter()
                .flatten()
                .flatten()
                .map(|&arg| direct(self.layer_arg(layer, arg), Vec::new(), false))
                .collect(),
        }
    }

    /// The IR function computing the argument `arg` of an item of `layer`. The arguments in a
    /// layer are pure (`[effect.layer]`). For a layer without parameters, each argument becomes a
    /// const (spec 5.6); for a parameterized layer, it becomes a pure function taking the layer's
    /// parameters, called in step 1 of `[dyn.with]` with the parameter values bound once.
    pub(super) fn layer_arg(&mut self, layer: DefId, arg: ExprId) -> FnId {
        if let Some(&f) = self.layer_args.get(&arg) {
            return f;
        }
        let name = format!("{}$arg{}", self.ir_name(layer), self.layer_args.len());
        let f = self.module.declare(&name, false);
        self.module.functions[f].origin = Some(self.origin(layer));
        let is_const = matches!(self.hir.item(layer), Some(Item::Layer(l)) if l.params.is_empty());
        self.module.functions[f].constant = is_const;
        self.layer_args.insert(arg, f);
        self.layer_arg_work.push((layer, arg));
        f
    }

    /// Lowers the body of a function made by [`Self::layer_arg`], with fresh state as in
    /// `define_fn`.
    pub(super) fn define_layer_arg(&mut self, layer: DefId, arg: ExprId) {
        let f = self.layer_args[&arg];
        self.ev = None;
        self.bound.clear();
        self.locals = ArenaMap::default();
        self.local_fns = ArenaMap::default();
        self.fn_name = self.module.functions[f].name.clone();
        self.fn_origin = self.module.functions[f].origin.clone();
        self.current_def = Some(layer);
        self.spec = 0;
        let mut params = Vec::new();
        if let Some(Item::Layer(l)) = self.hir.item(layer) {
            for p in &l.params {
                let ty = self.ty(self.types.locals.get(p.local).unwrap_or(&Ty::Error));
                let local = self.module.local(&self.hir.locals[p.local].name, ty);
                self.locals.insert(p.local, local);
                params.push(local);
            }
        }
        let ret = self.value_ty(arg);
        let body = self.expr(arg);
        self.module.define(f, params, ret, body);
    }
}
