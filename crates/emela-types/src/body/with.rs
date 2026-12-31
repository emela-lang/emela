//! The items of a `with` and of a layer: handlers, handler members and bound items, and the
//! arguments of their init (`[effect.with]`, `[effect.layer]`).

use emela_resolve::hir::{
    DefId, DefKind, ExprId, ExprKind, Item, LayerMember, MemberKind, Program, Res, Span,
    SupplyArgs, ThroughAlias, WithItem,
};
use smol_str::SmolStr;

use super::{BodyInfer, cap_effects_name, items, through_label};
use crate::decl::layer::{
    LayerMemberOpened, MemberProvider, OpenedMember, Served, Supplier, cap_as_written,
    handler_has_parens, handler_tags, member_as_written,
};
use crate::diagnostic::{Diagnostic, DiagnosticKind, SourceMismatchReason};
use crate::infer::{Origin, SetKind};
use crate::ty::{CapElem, CapId, Row, RowElem, Tag, Ty, substitute, substitute_bound};

impl BodyInfer<'_> {
    /// The arguments of init written on the items of a `with` (`[effect.with]`). Every item's
    /// arguments are checked, including those of a handler a later item overrides.
    ///
    /// An item that opens a handler member (`Files.Open(p)`, `x = fs.Open(p)`, and the right of
    /// `by` in `Source by Files.Open(p)`) takes the arguments of the member's init, and is
    /// recorded with effects(M) ([`crate::decl::layer::OpenedMember`]), so that it provides them
    /// as the other items do (`[effect.with]`, `[effect.label]`). Bound to x, it binds x to the
    /// capability of effects(M). An item `x = E` binds x to the
    /// capability that provides E by name, under an identity of its own
    /// ([`Self::bound_provider_inst`]). Another bound item binds x to the capability of the effect
    /// it provides.
    ///
    /// The handler with type parameters that supplies an item is instantiated first
    /// (`body/items.rs`), so that the effects the item provides, the type of a name bound to it
    /// and the parameters of its init have the same type variables.
    pub(super) fn infer_with_args(&mut self, expr: ExprId, items: &[WithItem]) {
        let program = self.program;
        let insts: Vec<items::ItemInst> = items
            .iter()
            .map(|item| {
                if let Some((source, span)) = item.by {
                    return self.served_inst(item, source, span);
                }
                if crate::decl::layer::is_member_item(program, item) {
                    return items::ItemInst::default();
                }
                if let Some(effect) = item.bound_effect(program) {
                    return self.bound_provider_inst(item, effect);
                }
                let mut inst = self.instantiate_item(item.res, &item.ty_args, item.span, false);
                self.freeze(&mut inst);
                inst.of_for = item.of_for;
                inst
            })
            .collect();
        self.item_insts.insert(expr, insts.clone());
        for (i, inst) in insts.iter().enumerate() {
            for arg in &inst.args {
                if let Ty::Set(_, row) = arg
                    && let [RowElem::Var(v)] = row.elems()
                {
                    self.item_set_vars.insert(*v, (expr, i as u32));
                }
            }
        }
        let insts_now = self.item_insts(expr, items);
        let entries =
            crate::decl::layer::with_entries(program, self.sigs, self.ty_table, items, &insts_now);
        let mut opened = Vec::new();
        let mut cap_rows = Vec::with_capacity(items.len());
        let args = items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                cap_rows.push(Vec::new());
                if let Some((mut f, member)) = self.infer_member_item(item) {
                    let ret = f.ret.clone();
                    // The left of `by` takes no arguments.
                    if item.by.is_some() {
                        self.infer_supply_args(item.res, item.args.as_ref(), item.span, &[]);
                    }
                    let (_, supplied) = item.supplier();
                    let args = match supplied {
                        _ if self.is_static_member(member) => {
                            self.static_member_args(member, supplied)
                        }
                        Some(args) => {
                            let labels = self.sigs.get(member).map(|s| s.labels.clone());
                            self.check_args(
                                Some(&program.defs[member].name),
                                labels.as_deref(),
                                &f.params,
                                &[],
                                &args.args,
                                args.span,
                            )
                        }
                        // A member whose init takes parameters needs them, as a handler does
                        // (E4104, `[effect.with]`).
                        None => {
                            if !f.params.is_empty() {
                                let labels = self.sigs.get(member).map(|s| s.labels.clone());
                                self.diags.push(Diagnostic {
                                    span: Some(item.supplier_span()),
                                    kind: DiagnosticKind::MissingMemberArgs {
                                        member: program.defs[member].name.clone(),
                                        effect: item
                                            .supplier_label()
                                            .map(|l| program.defs[l].name.clone())
                                            .unwrap_or_else(|| self.member_effect_name(member)),
                                        params: labels
                                            .unwrap_or_default()
                                            .into_iter()
                                            .flatten()
                                            .collect(),
                                    },
                                });
                            } else {
                                let effect = item
                                    .supplier_label()
                                    .map(|l| program.defs[l].name.clone())
                                    .unwrap_or_else(|| self.member_effect_name(member));
                                self.item_without_parens(
                                    item.supplier_span(),
                                    format!("{effect}.{}", program.defs[member].name),
                                    "handler member",
                                );
                            }
                            Vec::new()
                        }
                    };
                    // The capability of the item itself (`[effect.with]`).
                    if let Some(local) = item.bind {
                        let ty = match self.ctx.resolve(&ret) {
                            Ty::Cap(tags, _) if !tags.is_empty() => {
                                let cap = self.item_cap(
                                    expr,
                                    i,
                                    program.locals[local].name.clone(),
                                    tags[0].clone(),
                                );
                                Ty::Cap(tags, Row::from_elems([cap]))
                            }
                            ty => ty,
                        };
                        self.set_local(local, ty);
                        self.member_bound.insert(local);
                    }
                    if let Some(alias) = &item.through_alias {
                        self.unify_alias_args(alias, &f.uses, item.supplier_span());
                    }
                    self.record_member(expr, i, item, member, &f);
                    if let Some(alias) = &item.through_alias {
                        f.uses = self.through_alias_uses(alias, &f.uses);
                    }
                    opened.push((i, f));
                    return args;
                }
                if let Res::Def(def) = item.res
                    && item.bind.is_some()
                    && matches!(program.item(def), Some(Item::Layer(_)))
                {
                    self.diags.push(Diagnostic {
                        span: Some(item.span),
                        kind: DiagnosticKind::BoundLayer {
                            layer: program.defs[def].name.clone(),
                        },
                    });
                }
                // The capability of every effect the item provides: all of them for a handler
                // of several effects (`[effect.with]`).
                if let Some(local) = item.bind {
                    let tags: Vec<Tag> = entries
                        .iter()
                        .filter(|e| e.origin == i && !e.from_layer)
                        .map(|e| e.effect.clone())
                        .collect();
                    let ty = if tags.is_empty() {
                        Ty::Error
                    } else {
                        let cap = self.item_cap(
                            expr,
                            i,
                            program.locals[local].name.clone(),
                            tags[0].clone(),
                        );
                        Ty::cap(tags, Row::from_elems([cap]))
                    };
                    self.set_local(local, ty);
                }
                let ty_args = &insts[i].args;
                let (args, rows) = match item.by {
                    // The left of `by` takes no arguments.
                    Some((by, by_span)) => {
                        self.infer_supply_args(item.res, item.args.as_ref(), item.span, &[]);
                        self.infer_supply_args(by, item.by_init_args.as_ref(), by_span, ty_args)
                    }
                    None => {
                        self.infer_supply_args(item.res, item.args.as_ref(), item.span, ty_args)
                    }
                };
                cap_rows[i] = rows;
                args
            })
            .collect();
        self.with_args.insert(expr, args);
        if cap_rows.iter().any(|c| !c.is_empty()) {
            self.with_layer_caps.insert(expr, cap_rows.clone());
        }
        self.with_cap_rows.insert(expr, cap_rows);
        // The arguments of init may have determined the type arguments; only then does the item
        // take part in overriding (`[effect.with]`).
        for (i, inst) in insts.iter().enumerate() {
            if !inst.args.is_empty() && !inst.determined && self.inst_known(inst) {
                let mut inst = inst.clone();
                inst.determined = true;
                self.freeze(&mut inst);
                if let Some(v) = self.item_insts.get_mut(expr) {
                    v[i] = inst;
                }
            }
        }
        let insts_now = self.item_insts(expr, items);
        let entries =
            crate::decl::layer::with_entries(program, self.sigs, self.ty_table, items, &insts_now);
        self.check_item_overrides(expr, &entries);
        if !opened.is_empty() {
            self.with_members.insert(expr, opened);
        }
    }

    /// Gives the effect in `uses`, the R of opening a handler member by the name of its effect, the
    /// type arguments of the alias that the member is written through. The alias itself is checked
    /// where it is declared.
    fn unify_alias_args(&mut self, alias: &ThroughAlias, uses: &Row, span: Span) {
        let reported = self.diags.len();
        let written = if alias.ty_args.is_empty() {
            Some(self.effect_tag_omitted(alias.effect))
        } else {
            self.effect_tag_written(alias.effect, &alias.ty_args, span)
        };
        self.diags.truncate(reported);
        let opened = uses.effect_tags().next().cloned();
        if let (Some(written), Some(opened)) = (written, opened) {
            self.ctx.same_tag(&written, &opened);
        }
    }

    /// `uses` with the effect as a name of its own ([`CapId::Named`]) that `alias` provides: a
    /// `with` that provides the effect by name removes it, and what is left of it in the R of a
    /// body tells that this item would use the effect by name there
    /// ([`Self::check_through_aliases`]). E4404 reports the item, so E4301 does not.
    fn through_alias_uses(&mut self, alias: &ThroughAlias, uses: &Row) -> Row {
        self.through_aliases.push(alias.alias);
        Row::from_elems(uses.elems().iter().map(|e| match e {
            RowElem::Tag(tag) => RowElem::Cap(CapElem {
                id: CapId::Named {
                    provider: alias.alias,
                    effect: tag.def,
                },
                name: self.program.defs[tag.def].name.clone(),
                tag: tag.clone(),
            }),
            e => e.clone(),
        }))
    }

    /// An item `x = E` or `x = L`, where `effect` is E or L (`[effect.with]`). E is written as in
    /// `use E`: with its type arguments, which only Tasks and Spawn may omit (`[task.group]`,
    /// `[task.background]`); the others are E4008, whose help also names opening the built-in
    /// handler with the name of the effect. An effect that only the host provides is E4402, unless
    /// the item stands for an effect alias written as an argument (`[effect.use]`), which is
    /// reported where it is declared (`check/host_use.rs`).
    fn bound_provider_inst(&mut self, item: &WithItem, effect: DefId) -> items::ItemInst {
        let program = self.program;
        let is_written = program.alias_argument(std::slice::from_ref(item)).is_none();
        if program.is_provided_by_host(effect) {
            if is_written {
                self.diags.push(Diagnostic {
                    span: Some(item.span),
                    kind: DiagnosticKind::use_host_effect(program, effect, true),
                });
            }
            return items::ItemInst::default();
        }
        let reported = self.diags.len();
        let bound = if item.ty_args.is_empty() && self.is_group(effect) {
            Some(self.effect_tag_omitted(effect))
        } else {
            self.effect_tag_written(effect, &item.ty_args, item.span)
        };
        if let Some(handler) = program.twin_handler(effect).filter(|_| is_written) {
            for d in &mut self.diags[reported..] {
                if let DiagnosticKind::MissingEffectTypeArgs { open, .. } = &mut d.kind {
                    *open = Some(item_with_params(program, handler));
                }
            }
        }
        items::ItemInst {
            bound,
            ..items::ItemInst::default()
        }
    }

    /// An item `X by S` (`[effect.label]`), where `source` is S and `span` where it is written. X
    /// is written with its type arguments, also Tasks and Spawn (E4008). A source that cannot
    /// serve X is E4203, reported here, except for a handler member, which is inferred with its
    /// arguments ([`Self::record_member`]).
    ///
    /// The type arguments of a handler are inferred from X, which fits in one way only, before
    /// the arguments of init are checked.
    fn served_inst(&mut self, item: &WithItem, source: Res, span: Span) -> items::ItemInst {
        let program = self.program;
        let x = match item.res {
            Res::Def(x) => self.effect_tag_written(x, &item.ty_args, item.span),
            _ => None,
        };
        // A label whose underlying effect cannot be used is reported at its declaration (E4201),
        // and wrong type arguments where they are read. The source is still inferred.
        let known = x.as_ref().filter(|x| {
            !x.args.contains(&Ty::Error)
                && (!crate::decl::signature::is_label(program, x.def)
                    || self.sigs.label_base(x.def).is_some())
        });
        let known = known.cloned();
        let mut inst = items::ItemInst::default();
        let mut supplier = None;
        if let Some(cap) = item.by_value {
            let ty = self.infer_expr(cap);
            let ty = self.self_as_capability(cap, ty);
            // An effect alias is not a capability, which is reported where the names are resolved
            // (E4404).
            let is_alias = matches!(program.exprs[cap].kind, ExprKind::Use { .. });
            if let Some(x) = &known
                && !is_alias
                && self.check_cap_source(x, cap, &ty, span)
            {
                supplier = Some(Supplier::Cap(cap));
            }
        } else if let Res::Def(def) = source
            && !crate::decl::layer::is_member_item(program, item)
        {
            if program.defs[def].kind == DefKind::Effect {
                let y = self.effect_tag_written(def, &item.by_args, span);
                if let (Some(x), Some(y)) = (&known, y.filter(|y| !y.args.contains(&Ty::Error)))
                    && self.check_effect_source(x, &y, span)
                {
                    supplier = Some(Supplier::Effect(y));
                }
            } else {
                inst = self.instantiate_item(source, &item.by_args, span, false);
                let effects = handler_tags(self.sigs, self.ty_table, def, &inst.args);
                if let Some(x) = &known
                    && !effects.is_empty()
                    && self.check_source(x, program.defs[def].name.clone(), &effects, span)
                {
                    supplier = Some(Supplier::Handler(def));
                }
                self.freeze(&mut inst);
            }
        }
        inst.owner = self.current;
        inst.served = x.map(|effect| Served {
            effect,
            source: supplier,
        });
        inst
    }

    /// Whether the effect or the label Y serves X in `X by Y`: Y is not X, and it is the effect of
    /// X or a label of it. Otherwise E4203.
    fn check_effect_source(&mut self, x: &Tag, y: &Tag, span: Span) -> bool {
        let name = self.show_tag(y);
        if x.def != y.def {
            let provided = self.sigs.base_of(y).clone();
            return self.check_source(x, name, &[provided], span);
        }
        let reason = if name == self.show_tag(x) {
            SourceMismatchReason::Itself
        } else {
            SourceMismatchReason::Provides(name.clone())
        };
        self.source_mismatch(x, name, reason, span);
        false
    }

    /// Whether the capability `cap` of the type `ty` serves X in `X by c`. Otherwise E4203. One of
    /// several effects gives the handler of the effect of X, as an argument of that type does
    /// ([`Self::check_cap_arg`]).
    fn check_cap_source(&mut self, x: &Tag, cap: ExprId, ty: &Ty, span: Span) -> bool {
        let name = cap_as_written(self.program, cap);
        let effects = match self.ctx.shallow_resolve(ty).into_owned() {
            Ty::Cap(effects, _) => effects,
            Ty::Error => return false,
            ty => {
                let ty = self.ctx.resolve(&ty);
                self.source_mismatch(x, name, SourceMismatchReason::Type(ty), span);
                return false;
            }
        };
        if !self.check_source(x, name, &effects, span) {
            return false;
        }
        if effects.len() > 1 {
            let base = self.sigs.base_of(x).clone();
            self.narrowings.insert(cap, vec![base]);
        }
        true
    }

    /// Whether one of `effects`, what the source `name` provides, is the effect of X (X itself, or
    /// the underlying effect of the label X). Its type arguments are unified with those of X, whose
    /// sets it has to include (`[task.group]`). Otherwise E4203.
    fn check_source(&mut self, x: &Tag, name: SmolStr, effects: &[Tag], span: Span) -> bool {
        let base = self.sigs.base_of(x).clone();
        self.ctx.push_hint(span);
        let serves = effects
            .iter()
            .any(|e| self.includes_sets(e, &base) && self.ctx.same_tag(e, &base));
        self.ctx.pop_hint();
        if serves {
            return true;
        }
        let provided: Vec<SmolStr> = effects.iter().map(|e| self.show_tag(e)).collect();
        let reason = SourceMismatchReason::Provides(SmolStr::new(provided.join(" + ")));
        self.source_mismatch(x, name, reason, span);
        false
    }

    /// Whether the set type arguments of `provided` have every element of those of `x`
    /// (`Tasks[E, R]`). One that is still inferred, as those of `tasks = Tasks()`, gets them where
    /// the tags are unified.
    fn includes_sets(&mut self, provided: &Tag, x: &Tag) -> bool {
        provided.args.iter().zip(&x.args).all(|(have, want)| {
            let (Ty::Set(_, have), Ty::Set(_, want)) = (have, want) else {
                return true;
            };
            let (have, want) = (self.ctx.resolve_row(have), self.ctx.resolve_row(want));
            have.vars().next().is_some()
                || want.elems().iter().all(|e| {
                    have.contains(e)
                        || matches!(e, RowElem::Tag(t)
                            if have.tags().any(|h| self.ctx.could_be_same_tag(h, t)))
                })
        })
    }

    fn source_mismatch(
        &mut self,
        x: &Tag,
        source: SmolStr,
        reason: SourceMismatchReason,
        span: Span,
    ) {
        let label_of = self.sigs.label_base(x.def).cloned();
        let label_of = label_of.map(|base| self.show_tag(&base));
        let effect = self.show_tag(x);
        self.diags.push(Diagnostic {
            span: Some(span),
            kind: DiagnosticKind::SourceMismatch {
                effect,
                label_of,
                source,
                reason,
            },
        });
    }

    /// Records the handler member `member` that the `i`-th item of the `with` `expr` opens, with
    /// effects(M) as they resolve now, after the arguments of the item are checked
    /// ([`crate::decl::layer::OpenedMember`]). From then on the item provides them as the other
    /// items do (`crate::decl::layer::with_entries`).
    fn record_member(
        &mut self,
        expr: ExprId,
        i: usize,
        item: &WithItem,
        member: DefId,
        f: &crate::ty::FnTy,
    ) {
        let Ty::Cap(effects, _) = self.ctx.resolve(&f.ret) else {
            return;
        };
        // On the right of `by`, the effect of the member that serves X fits in one way only
        // (`[effect.label]`), as for a handler with type parameters (`served_inst`).
        let served = self
            .item_insts
            .get(expr)
            .and_then(|v| v.get(i))
            .and_then(|inst| inst.served.clone())
            .map(|s| s.effect);
        let serves = served.as_ref().is_some_and(|x| {
            let name = crate::decl::layer::member_as_written(self.program, item);
            self.check_source(x, name, &effects, item.supplier_span())
        });
        let effects: Vec<Tag> = effects
            .iter()
            .map(|t| t.map_args(|a| self.ctx.resolve(a)))
            .collect();
        let provider = match item.supplier_cap() {
            Some((cap, _)) => MemberProvider::Cap(*cap),
            None => {
                let uses = self.ctx.resolve_row(&f.uses);
                let Some(tag) = uses.effect_tags().next().cloned() else {
                    return;
                };
                MemberProvider::Effect(tag)
            }
        };
        if let Some(inst) = self.item_insts.get_mut(expr).and_then(|v| v.get_mut(i)) {
            if serves && let Some(served) = &mut inst.served {
                served.source = Some(Supplier::Member {
                    member,
                    provider: provider.clone(),
                    item: i,
                });
            }
            inst.member = Some(OpenedMember {
                member,
                provider,
                effects,
            });
        }
    }

    /// The handler member an item of `with` opens (`Files.Open(p)` or `fs.Open(p)`, also on the
    /// right of `by`).
    pub(super) fn member_item(&self, item: &WithItem) -> Option<DefId> {
        match (item.supplier().0, item.supplier_cap()) {
            (Res::Def(def), _) if self.program.defs[def].kind == DefKind::Member => Some(def),
            (_, Some((cap, _))) => self.member_opens.get(*cap).copied(),
            _ => None,
        }
    }

    /// E3101 when the type arguments written on a member item do not match the `expected`
    /// visible type parameters, as for a handler item (`[grammar.decl]`, #1651). No type
    /// arguments written is always accepted: they are then found by inference.
    fn check_member_ty_args(&mut self, item: &WithItem, expected: usize) {
        let written = item.supplier_ty_args();
        if !written.is_empty() && written.len() != expected {
            self.diags.push(Diagnostic {
                span: Some(item.span),
                kind: DiagnosticKind::WrongTypeArgCount {
                    name: member_as_written(self.program, item),
                    expected,
                    found: written.len(),
                },
            });
        }
    }

    /// For an item of `with` that opens a handler member, also on the right of `by`, the type of
    /// opening it (`[type.rules]`): the parameters of the init, the capability opened, the
    /// member's E, and the R that names the effect (`Files`), the label (`Audit`) or the
    /// capability (`fs`).
    pub(super) fn infer_member_item(
        &mut self,
        item: &WithItem,
    ) -> Option<(crate::ty::FnTy, DefId)> {
        let program = self.program;
        let (ty, member) = match (item.supplier().0, item.supplier_cap()) {
            (Res::Def(member), _) if program.defs[member].kind == DefKind::Member => {
                // The type arguments written on a member item are counted as for a handler
                // item (E3101): those of the effect that declares the member and of the
                // member itself (`Factory.Open[Int]`, #1651).
                let own = match program.item(member) {
                    Some(Item::Member(m)) => m.sig.type_params.len(),
                    _ => 0,
                };
                let owner = program.defs[member]
                    .parent
                    .map(|effect| crate::decl::lower::effect_params(program, effect).len())
                    .unwrap_or(0);
                self.check_member_ty_args(item, owner + own);
                let ty = self.instantiate_def(member, item.supplier_span()).0;
                let ty = match item.supplier_label() {
                    Some(label) => through_label(ty, label),
                    None => ty,
                };
                (ty, member)
            }
            (_, Some((cap, name))) => {
                let cap_ty = self.infer_expr(*cap);
                let tags = match self.ctx.shallow_resolved(cap_ty) {
                    Ty::Cap(tags, _) => tags,
                    Ty::Error => return None,
                    ty => {
                        let ty = self.ctx.resolve(&ty);
                        self.diags.push(Diagnostic {
                            span: Some(name.span),
                            kind: DiagnosticKind::NoFieldOrFunction {
                                ty,
                                name: name.name.clone(),
                            },
                        });
                        return None;
                    }
                };
                let found = tags.iter().find_map(|t| {
                    program
                        .effect_member(t.def, &name.name)
                        .map(|m| (t.clone(), m))
                });
                let Some((tag, member)) = found else {
                    self.diags.push(Diagnostic {
                        span: Some(name.span),
                        kind: DiagnosticKind::UnknownOperation {
                            effect: cap_effects_name(program, &tags),
                            op: name.name.clone(),
                        },
                    });
                    return None;
                };
                self.member_opens.insert(*cap, member);
                // Through a capability the effect's type arguments are already fixed by the
                // capability's type, so only the member's own can be written (E3101, #1651).
                let own = match program.item(member) {
                    Some(Item::Member(m)) => m.sig.type_params.len(),
                    _ => 0,
                };
                self.check_member_ty_args(item, own);
                (self.cap_member_ty(*cap, &tag, member), member)
            }
            _ => return None,
        };
        match ty {
            Ty::Fn(f) => Some((*f, member)),
            _ => None,
        }
    }

    /// Whether `member` is declared without parentheses (`[effect.dyn-handler]`).
    fn is_static_member(&self, member: DefId) -> bool {
        matches!(self.program.item(member), Some(Item::Member(m)) if m.kind == MemberKind::Static)
    }

    /// An item that opens the static `member` has no parentheses, also no empty ones (E4104,
    /// `[effect.dyn-handler]`).
    fn static_member_args(
        &mut self,
        member: DefId,
        args: Option<&SupplyArgs>,
    ) -> Vec<Option<ExprId>> {
        for arg in args.iter().flat_map(|a| &a.args) {
            self.infer_expr(arg.value);
        }
        if let Some(args) = args {
            self.diags.push(Diagnostic {
                span: Some(args.span),
                kind: DiagnosticKind::UnexpectedInitArgs {
                    name: self.program.defs[member].name.clone(),
                    kind: "handler member",
                    parens: false,
                },
            });
        }
        Vec::new()
    }

    /// Checks a handler member item inside a layer (`E.M(args)` or `c.M(args)`, `[effect.layer]`).
    /// Returns `None` if `m` is not a handler member item.
    pub(super) fn infer_layer_member(
        &mut self,
        m: &LayerMember,
    ) -> Option<(Option<LayerMemberOpened>, Vec<Option<ExprId>>)> {
        let program = self.program;
        let is_member = m.cap.is_some()
            || matches!(m.res, Res::Def(def) if program.defs[def].kind == DefKind::Member);
        if !is_member {
            return None;
        }
        let found: Option<(crate::ty::FnTy, DefId)> = match (m.res, m.cap.as_ref()) {
            (Res::Def(member), _) if program.defs[member].kind == DefKind::Member => {
                match self.instantiate_def(member, m.span).0 {
                    Ty::Fn(f) => Some((*f, member)),
                    _ => None,
                }
            }
            (_, Some((cap, name))) => {
                let cap_ty = self.infer_expr(*cap);
                let tags = match self.ctx.shallow_resolved(cap_ty) {
                    Ty::Cap(tags, _) => tags,
                    Ty::Error => None?,
                    ty => {
                        let ty = self.ctx.resolve(&ty);
                        self.diags.push(Diagnostic {
                            span: Some(name.span),
                            kind: DiagnosticKind::NoFieldOrFunction {
                                ty,
                                name: name.name.clone(),
                            },
                        });
                        None?
                    }
                };
                let found = tags.iter().find_map(|t| {
                    program
                        .effect_member(t.def, &name.name)
                        .map(|m| (t.clone(), m))
                });
                let Some((tag, member)) = found else {
                    self.diags.push(Diagnostic {
                        span: Some(name.span),
                        kind: DiagnosticKind::UnknownOperation {
                            effect: cap_effects_name(program, &tags),
                            op: name.name.clone(),
                        },
                    });
                    for arg in m.args.iter().flat_map(|a| &a.args) {
                        self.infer_expr(arg.value);
                    }
                    return Some((None, Vec::new()));
                };
                self.member_opens.insert(*cap, member);
                match self.cap_member_ty(*cap, &tag, member) {
                    Ty::Fn(f) => Some((*f, member)),
                    _ => None,
                }
            }
            _ => None,
        };
        let Some((f, member)) = found else {
            for arg in m.args.iter().flat_map(|a| &a.args) {
                self.infer_expr(arg.value);
            }
            return Some((None, Vec::new()));
        };
        let args = match m.args.as_ref() {
            args if self.is_static_member(member) => self.static_member_args(member, args),
            Some(args) => {
                let labels = self.sigs.get(member).map(|s| s.labels.clone());
                self.check_args(
                    Some(&program.defs[member].name),
                    labels.as_deref(),
                    &f.params,
                    &[],
                    &args.args,
                    args.span,
                )
            }
            None => {
                if !f.params.is_empty() {
                    let labels = self.sigs.get(member).map(|s| s.labels.clone());
                    self.diags.push(Diagnostic {
                        span: Some(m.span),
                        kind: DiagnosticKind::MissingMemberArgs {
                            member: program.defs[member].name.clone(),
                            effect: self.member_effect_name(member),
                            params: labels.unwrap_or_default().into_iter().flatten().collect(),
                        },
                    });
                } else {
                    let effect = self.member_effect_name(member);
                    self.item_without_parens(
                        m.span,
                        format!("{effect}.{}", program.defs[member].name),
                        "handler member",
                    );
                }
                Vec::new()
            }
        };
        let arg_caps = self.arg_caps(&f.params);
        let opened = match self.ctx.resolve(&f.ret) {
            Ty::Cap(effects, _) => {
                let effects: Vec<Tag> = effects
                    .iter()
                    .map(|t| t.map_args(|a| self.ctx.resolve(a)))
                    .collect();
                let provider = match m.cap.as_ref() {
                    Some((cap, _)) => Some(MemberProvider::Cap(*cap)),
                    None => {
                        let uses = self.ctx.resolve_row(&f.uses);
                        uses.effect_tags()
                            .next()
                            .cloned()
                            .map(MemberProvider::Effect)
                    }
                };
                provider.map(|provider| LayerMemberOpened {
                    member,
                    provider,
                    effects,
                    uses: f.uses.clone(),
                    arg_caps,
                    fails: f.fails.clone(),
                })
            }
            _ => None,
        };
        Some((opened, args))
    }

    /// Checks the arguments written after `target` (`WorkerKv(binding: "KV")` or
    /// `AppLive(db_url: url)`) against the parameters of its init or of the layer, as the
    /// arguments of a call (`[effect.handler]`, `[effect.layer]`, spec 6.2), and returns them
    /// reordered by parameter, with the capability sets the item gives the parameters (`Bound(i)`
    /// of [`crate::decl::signature::InitParams`]). A handler whose init takes parameters or a
    /// layer with parameters needs them (E4104); anything else takes none (E4104). A handler that
    /// something is made or run for ([`handler_has_parens`]) and a layer have parentheses also
    /// without arguments (E4108); nothing else has them (E4104, `[effect.with]`). `span` is where
    /// `target` is written.
    ///
    /// For a handler with type parameters, the types of the parameters are instantiated with
    /// `ty_args`, the type arguments of the item (`[effect.with]`).
    pub(super) fn infer_supply_args(
        &mut self,
        target: Res,
        args: Option<&SupplyArgs>,
        span: Span,
        ty_args: &[Ty],
    ) -> (Vec<Option<ExprId>>, Vec<Row>) {
        let program = self.program;
        let sigs = self.sigs;
        enum Target {
            Handler(DefId),
            Layer(DefId),
        }
        let target_kind = match target {
            Res::Def(def) if matches!(program.item(def), Some(Item::Handler(_))) => {
                Some(Target::Handler(def))
            }
            Res::Def(def) if matches!(program.item(def), Some(Item::Layer(_))) => {
                Some(Target::Layer(def))
            }
            _ => None,
        };
        let instantiated = target_kind.as_ref().and_then(|t| match t {
            Target::Handler(h) => sigs.init_params(*h).map(|p| {
                let mut p = p.clone();
                if !ty_args.is_empty() {
                    p.tys = p.tys.iter().map(|t| substitute_bound(t, ty_args)).collect();
                }
                p
            }),
            Target::Layer(l) => sigs.layer_params(*l).cloned(),
        });
        let has_parens = match target_kind {
            Some(Target::Handler(h)) => handler_has_parens(program, h),
            Some(Target::Layer(_)) => true,
            None => false,
        };
        let params = target_kind.as_ref().zip(instantiated.as_ref());
        match (params, args) {
            (None, None) => {
                match target_kind {
                    Some(Target::Handler(def)) if has_parens => {
                        self.item_without_parens(span, &program.defs[def].name, "handler");
                    }
                    Some(Target::Layer(def)) => {
                        self.item_without_parens(span, &program.defs[def].name, "layer");
                    }
                    _ => {}
                }
                (Vec::new(), Vec::new())
            }
            // `H()` for an init without parameters, `AppBase()`.
            (None, Some(args)) if has_parens && args.args.is_empty() => (Vec::new(), Vec::new()),
            (Some((Target::Handler(h), params)), None) => {
                self.diags.push(Diagnostic {
                    span: Some(span),
                    kind: DiagnosticKind::MissingInitArgs {
                        handler: program.defs[*h].name.clone(),
                        params: params.labels.iter().flatten().cloned().collect(),
                    },
                });
                // No argument gives a capability: the parameters' sets are empty, so that
                // requires(H) does not name them (`Bound(i)`) where the item is.
                (Vec::new(), vec![Row::empty(); params.caps])
            }
            (Some((Target::Layer(l), params)), None) => {
                self.diags.push(Diagnostic {
                    span: Some(span),
                    kind: DiagnosticKind::MissingLayerArgs {
                        layer: program.defs[*l].name.clone(),
                        params: params.labels.iter().flatten().cloned().collect(),
                    },
                });
                // No argument gives a capability: the parameters' sets are empty, so that
                // items of the layer do not leave unbound `Bound(i)` where the layer is used.
                (Vec::new(), vec![Row::empty(); params.caps])
            }
            (None, Some(args)) => {
                if let Res::Def(def) = target {
                    let kind = match program.defs[def].kind {
                        DefKind::Effect if crate::decl::signature::is_label(program, def) => {
                            "label"
                        }
                        kind => kind.describe(),
                    };
                    self.diags.push(Diagnostic {
                        span: Some(args.span),
                        kind: DiagnosticKind::UnexpectedInitArgs {
                            name: program.defs[def].name.clone(),
                            kind,
                            parens: has_parens,
                        },
                    });
                }
                for arg in &args.args {
                    self.infer_expr(arg.value);
                }
                (Vec::new(), Vec::new())
            }
            (Some((t, params)), Some(args)) => {
                let def = match t {
                    Target::Handler(d) | Target::Layer(d) => *d,
                };
                // The item decides the capability sets of the parameters.
                let rows: Vec<Row> = (0..params.caps)
                    .map(|_| Row::var(self.ctx.new_row_var()))
                    .collect();
                let tys: Vec<Ty> = params
                    .tys
                    .iter()
                    .map(|t| substitute(t, &[], &rows))
                    .collect();
                let checked = self.check_args(
                    Some(&program.defs[def].name),
                    Some(&params.labels),
                    &tys,
                    &[],
                    &args.args,
                    args.span,
                );
                (checked, rows)
            }
        }
    }

    /// E4108 at `span`: `name`, a `kind`, is opened without the parentheses it has to have
    /// (`[effect.with]`).
    fn item_without_parens(&mut self, span: Span, name: impl AsRef<str>, kind: &'static str) {
        self.diags.push(Diagnostic {
            span: Some(span),
            kind: DiagnosticKind::ItemWithoutParens {
                name: SmolStr::new(name),
                kind,
            },
        });
    }

    /// A handler value's constructor can only be used inside that handler's init (E4005, spec
    /// 8.4), since constructing it elsewhere would skip init and release.
    pub(super) fn check_handler_ctor(&mut self, def: DefId, span: Span) {
        let program = self.program;
        let Some(Item::Ctor(ctor)) = program.item(def) else {
            return;
        };
        if program.defs[ctor.owner].kind != DefKind::Handler || self.in_init == Some(ctor.owner) {
            return;
        }
        self.diags.push(Diagnostic {
            span: Some(span),
            kind: DiagnosticKind::HandlerCtorOutsideInit {
                handler: program.defs[ctor.owner].name.clone(),
                // `[diag.list]` shows the parentheses with arguments, whether or not init takes any.
                item: if handler_has_parens(program, ctor.owner) {
                    SmolStr::new(format!("{}(...)", program.defs[ctor.owner].name))
                } else {
                    program.defs[ctor.owner].name.clone()
                },
            },
        });
    }

    /// A value of a capability-bound type of E can be constructed only inside a handler of E
    /// (E4407, `[type.rules]`). Returns the capability the value records: the handler's `self`.
    pub(super) fn check_bound_ctor(&mut self, def: DefId, span: Span) -> Option<CapElem> {
        let program = self.program;
        let owner = match program.item(def) {
            Some(Item::Ctor(ctor)) => ctor.owner,
            _ => return None,
        };
        let effect = self.ty_table.bound_effect(owner)?;
        let handler = self.self_handler;
        let implements = handler.and_then(|h| {
            self.sigs
                .handler_effects(h)
                .iter()
                .find(|t| t.def == effect)
                .map(|t| (h, t.clone()))
        });
        match implements {
            Some((h, tag)) => Some(CapElem {
                id: CapId::SelfOf(h),
                name: SmolStr::new("self"),
                tag,
            }),
            None => {
                self.diags.push(Diagnostic {
                    span: Some(span),
                    kind: DiagnosticKind::BoundTypeOutsideHandler {
                        ty: program.defs[owner].name.clone(),
                        effect: program.defs[effect].name.clone(),
                    },
                });
                None
            }
        }
    }

    /// Puts `cap` in the set of the capability-bound type that the constructor type `ty` makes.
    pub(super) fn record_maker(&mut self, ty: &Ty, cap: CapElem) {
        let made = match ty {
            Ty::Fn(f) => &f.ret,
            ty => ty,
        };
        let Ty::Named(con, args) = made else {
            return;
        };
        let def = self.ty_table.def(*con);
        let Some(i) = self.ty_table.decl_caps(def).map(|c| c.visible) else {
            return;
        };
        if let Some(Ty::Set(SetKind::Caps, row)) = args.get(i) {
            self.ctx.add_subset_of(
                SetKind::Caps,
                Row::from_elems([RowElem::Cap(cap)]),
                row.clone(),
                Origin::Lambda,
            );
        }
    }
}

/// How an item opens the built-in handler `handler`, with the names of the parameters of its init
/// (`Queue(capacity: ...)`), for a help. Also for another handler, which has the parentheses that
/// an item with it has.
pub(crate) fn item_with_params(program: &Program, handler: DefId) -> SmolStr {
    let name = &program.defs[handler].name;
    let params: Vec<String> = match program.item(handler) {
        // The fields of a built-in handler without a written init are the parameters of its init.
        Some(Item::Handler(h)) if h.init_params.is_empty() => h
            .fields
            .iter()
            .map(|f| format!("{}: ...", f.name))
            .collect(),
        Some(Item::Handler(h)) => h
            .init_params
            .iter()
            .map(|p| format!("{}: ...", program.locals[p.local].name))
            .collect(),
        _ => Vec::new(),
    };
    if params.is_empty() && !handler_has_parens(program, handler) {
        return name.clone();
    }
    SmolStr::new(format!("{name}({})", params.join(", ")))
}
