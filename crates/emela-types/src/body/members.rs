//! Field access, capability operations and handler members, and updates of constructors.

use emela_resolve::hir::{
    Arg, DefId, ExprId, ExprKind, Item, Label, LocalKind, MemberKind, Res, Span, TypeKind,
};
use smol_str::SmolStr;

use super::{BodyInfer, FieldTy, Keep, OpenByName, OpenSite, RowDiff, cap_effects_name};
use crate::decl::layer::Supplier;
use crate::decl::lower::is_intrinsic_effect;
use crate::diagnostic::{Diagnostic, DiagnosticKind, OpenedThrough};
use crate::infer::{Origin, SetKind};
use crate::ty::{CapElem, CapId, Row, RowElem, Tag, Ty, substitute, substitute_bound};

impl OpenSite {
    /// The `with`s inside the init at whose end the handler opened may have to be released, when
    /// its provider is one of `providers`: those that provide them.
    ///
    /// Which one provides it is known only at run time if `providers` come from more than one place,
    /// or if a closure opens the member through what is outside it. An opening by name then has
    /// [`OpenByName::nearest`] too.
    fn may_end_with(&self, providers: &Row) -> Vec<ExprId> {
        let mut places: Vec<Option<ExprId>> = Vec::new();
        for e in providers.elems() {
            let place = match e {
                RowElem::Cap(c) => provider_with(c).filter(|w| self.withs.contains(w)),
                _ => None,
            };
            if !places.contains(&place) {
                places.push(place);
            }
        }
        if let Some(name) = &self.by_name {
            let outside = |place: &Option<ExprId>| {
                name.own_withs.is_some_and(|n| {
                    let own = &self.withs[self.withs.len() - n..];
                    place.is_none_or(|w| !own.contains(&w))
                })
            };
            if places.len() > 1 || places.iter().any(outside) {
                places.push(name.nearest);
            }
        }
        places.into_iter().flatten().collect()
    }

    /// What the capability opened records when its provider is one of `providers`: the `with`s
    /// inside the init that it cannot leave.
    pub(super) fn opened(&self, providers: &Row) -> Row {
        Row::from_elems(self.may_end_with(providers).into_iter().map(|with| {
            RowElem::Cap(CapElem {
                id: CapId::Item {
                    with,
                    item: crate::ty::OPENED_IN_INIT,
                },
                name: self.name.clone(),
                tag: self.tag.clone(),
            })
        }))
    }
}

/// The `with` that made the capability `cap`, or that provides by name the effect it names.
fn provider_with(cap: &CapElem) -> Option<ExprId> {
    match cap.id {
        CapId::Item { with, .. } => Some(with),
        CapId::Named { provider, .. } => Some(provider),
        _ => None,
    }
}

impl BodyInfer<'_> {
    /// The type of a capability operation `log.info` (spec 8.2): the declared operation type with
    /// the effect added to R. Effect type parameters are replaced with the capability value's
    /// type arguments (`get` of `use State[Int]` is `fn() -> Int`, spec 8.1).
    ///
    /// When `base` is a capability value captured by the closure or local fn being inferred, the
    /// R is the capability itself (`uses { primary }`, `[effect.use]`); it widens to the effect.
    /// An operation on a capability of `tags`. Only the operations of those effects can be
    /// called (`[effect.use]`); calling one adds its own effect (`[type.rules]`).
    pub(super) fn infer_op(
        &mut self,
        expr: ExprId,
        base: ExprId,
        tags: &[Tag],
        name: &Label,
    ) -> Ty {
        let program = self.program;
        // `fs.Open(p)` opens a handler member of the handler that provides `fs`
        // (`[effect.use]`).
        if name.name.starts_with(|c: char| c.is_ascii_uppercase()) {
            return self.infer_cap_member(expr, base, tags, name);
        }
        // A label has the operations of its base (issue #255).
        let find = |name: &str| {
            tags.iter().find_map(|t| {
                program
                    .effect_ops(t.def)
                    .iter()
                    .copied()
                    .find(|&op| program.defs[op].name == name)
                    .map(|op| (t, op))
            })
        };
        let mut found = find(&name.name);
        // `poll` of Queue is now `try_take` (E2115, `[task.queue]`).
        if found.is_none()
            && name.name == "poll"
            && let Some((tag, op)) = find("try_take")
            && is_intrinsic_effect(program, self.sigs.base_of(tag).def)
        {
            self.diags.push(Diagnostic {
                span: Some(name.span),
                kind: DiagnosticKind::RenamedOperation {
                    old: name.name.clone(),
                    new: program.defs[op].name.clone(),
                },
            });
            found = Some((tag, op));
        }
        let Some((tag, op)) = found else {
            return self.field_error(
                name,
                DiagnosticKind::UnknownOperation {
                    effect: cap_effects_name(program, tags),
                    op: name.name.clone(),
                },
            );
        };
        // `tasks.join(t)`: the task and the capability would be two independent sets, so the
        // operation is called only through the function `join` of the task, which records its
        // capability (`[task.group]`).
        if let Some(bound) = self.bound_receiver(op) {
            return self.field_error(
                name,
                DiagnosticKind::BoundOpThroughCapability {
                    op: name.name.clone(),
                    ty: program.defs[bound].name.clone(),
                },
            );
        }
        self.ops.insert(expr, op);
        // The effect's type parameters come first in the operation's scheme, followed by the
        // operation's own (`start[A]`, spec 8.1), which are instantiated per reference. Through a
        // label, they are the base's type arguments (`effect Hits of State[Int]`).
        let args = self.sigs.base_of(tag).args.clone();
        let mut receiver = None;
        let ty = self.sigs.get(op).map(|sig| {
            let n = args.len().min(sig.scheme.params.len());
            let (fresh, fresh_rows) = self.ctx.fresh_args(&sig.scheme.params[n..]);
            let mut tys = args[..n].to_vec();
            let mut rows: Vec<Row> = tys
                .iter()
                .enumerate()
                .map(|(i, a)| match a {
                    Ty::Set(_, row) => row.clone(),
                    _ => Row::from_elems([RowElem::Bound(i as u32)]),
                })
                .collect();
            if !fresh.is_empty() {
                self.type_args.insert(expr, fresh.clone());
            }
            // The set of the receiver (`[effect.handler]`, `op_signature`): the capability the
            // operation is called on.
            if sig
                .scheme
                .params
                .last()
                .is_some_and(|p| p.name == "C(self)")
                && let Some(row) = fresh_rows.last()
            {
                receiver = Some(row.clone());
            }
            tys.extend(fresh);
            rows.extend(fresh_rows);
            substitute(&sig.scheme.ty, &tys, &rows)
        });
        if let Some(row) = receiver
            && let Some(ty) = self.exprs.get(base)
            && let Ty::Cap(_, caps) = &*self.ctx.shallow_resolve(ty)
        {
            self.ctx
                .add_subset_of(SetKind::Caps, caps.clone(), row, Origin::Lambda);
        }
        // The capabilities the receiver may be (`[effect.use]`): each counts as the effect of
        // the operation for whether the call may suspend. The name of an effect is the effect.
        let mut uses = self.receiver_uses(base, tag);
        match ty {
            // The capabilities passed to the operation's capability parameters are in R too.
            Some(Ty::Fn(f)) => {
                uses.extend(&f.uses);
                Ty::func_sets(f.params, f.ret, f.fails, uses)
            }
            _ => Ty::Error,
        }
    }

    /// The capability-bound type through whose function the operation `op` of a built-in effect is
    /// called: the type of its first parameter, bound to that effect (`join(task: Task[A])` of
    /// Tasks, `[task.group]`). `None` for an operation called through a capability.
    pub(super) fn bound_receiver(&self, op: DefId) -> Option<DefId> {
        let program = self.program;
        let effect = program.defs[op].parent?;
        if !is_intrinsic_effect(program, effect) {
            return None;
        }
        let Some(Item::Op(item)) = program.item(op) else {
            return None;
        };
        let TypeKind::Path {
            res: Res::Def(ty), ..
        } = program.types[item.sig.params.first()?.ty?].kind
        else {
            return None;
        };
        (self.ty_table.bound_effect(ty) == Some(effect)).then_some(ty)
    }

    /// The name of the effect that declares the handler member `member`.
    pub(super) fn member_effect_name(&self, member: DefId) -> SmolStr {
        let program = self.program;
        program.defs[member]
            .parent
            .map(|e| program.defs[e].name.clone())
            .unwrap_or_default()
    }

    /// The sets of the fields of `handler` as they are in its operation bodies and release: the
    /// hidden set type parameters of the handler's type, `Bound(i)` after the written type
    /// parameters (`[effect.handler]`). They are decided at each item of a with that runs the
    /// init. The written set type parameters of a built-in handler (`Background[E, R]`) are not.
    pub(super) fn field_sets(&self, handler: DefId) -> Vec<RowElem> {
        let Some(caps) = self.ty_table.decl_caps(handler) else {
            return Vec::new();
        };
        let n = self.ty_table.self_ty(handler).map_or(0, |ty| match ty {
            Ty::Named(_, args) => args.len(),
            _ => 0,
        });
        (caps.visible..n)
            .map(|i| RowElem::Bound(i as u32))
            .collect()
    }

    /// Opening a handler member is written only as an item of `with` and, as a call, inside an
    /// init (E4106, `[effect.use]`, `[effect.handler]`). Records the opening. `base` is the
    /// capability that it is opened through, if not the name of its effect.
    pub(super) fn check_member_open(
        &mut self,
        expr: ExprId,
        member: DefId,
        base: Option<ExprId>,
        span: Span,
    ) {
        self.member_opens.insert(expr, member);
        let kind = match self.program.item(member) {
            Some(Item::Member(m)) => m.kind,
            _ => MemberKind::Init,
        };
        // The name it is opened through: a label keeps its own (`[effect.label]`).
        let effect = match self.program.member_labels.get(expr) {
            Some(&label) => self.program.defs[label].name.clone(),
            None => self.member_effect_name(member),
        };
        let through = |cx: &Self| match base {
            Some(base) => cx.opened_through(base),
            None => OpenedThrough::Effect,
        };
        if self.in_init.is_none()
            || self.in_dyn
            || kind != MemberKind::Init
            || !self.member_callees.contains(&expr)
        {
            self.diags.push(Diagnostic {
                span: Some(span),
                kind: DiagnosticKind::MemberOutsideInit {
                    member: self.program.defs[member].name.clone(),
                    effect,
                    kind,
                    through: through(self),
                },
            });
        } else if !self.in_core() {
            self.diags.push(Diagnostic {
                span: Some(self.program.exprs[expr].span),
                kind: DiagnosticKind::MemberInInit {
                    member: self.program.defs[member].name.clone(),
                    effect,
                    through: through(self),
                },
            });
        }
    }

    /// What `base` is for an item of `with`, which takes the name of a variable only
    /// (`[grammar.decl]`): neither `self` nor a local without a written name.
    fn opened_through(&self, base: ExprId) -> OpenedThrough {
        let local = match self.program.exprs[base].kind {
            ExprKind::Path(Res::Local(local)) => local,
            // `(use E).M(...)` uses the effect by name (E4410).
            ExprKind::Use { .. } => return OpenedThrough::Effect,
            _ => return OpenedThrough::Expr,
        };
        let local = &self.program.locals[local];
        match local.kind {
            LocalKind::SelfParam
            | LocalKind::PatParam
            | LocalKind::ForSource
            | LocalKind::AliasArgument => OpenedThrough::Expr,
            _ => OpenedThrough::Variable(local.name.clone()),
        }
    }

    /// The type `ty` of opening `member` at `expr` inside an init, through the capability `base`
    /// or the name of its effect. A handler opened through a handler that a `with` inside the init
    /// provides cannot leave that `with` (`[effect.handler]`), so the capability opened records
    /// it ([`OpenSite`]).
    ///
    /// Which `with`s provide `base` is in its capability set. For the value of a local, a field
    /// or a call, that is known only once the sets are solved: the set of the capability opened is
    /// then a set variable that [`Keep::Opened`] gives its solution. So it is for a name, whose
    /// provider may be such a value ([`Self::resolve_opens`]).
    pub(super) fn opened_in_init(
        &mut self,
        expr: ExprId,
        member: DefId,
        base: Option<ExprId>,
        ty: Ty,
    ) -> Ty {
        if self.init_withs.is_empty() {
            return ty;
        }
        let Ty::Fn(mut f) = ty else {
            return ty;
        };
        let Ty::Cap(tags, _) = &f.ret else {
            return Ty::Fn(f);
        };
        let tags = tags.clone();
        let Some(tag) = tags.first().cloned() else {
            return Ty::Fn(f);
        };
        let mut by_name = None;
        let providers = match base {
            Some(base) => match self.exprs.get(base).map(|t| self.ctx.shallow_resolve(t)) {
                Some(t) => match &*t {
                    Ty::Cap(_, caps) => caps.clone(),
                    _ => return Ty::Fn(f),
                },
                None => return Ty::Fn(f),
            },
            None => {
                // The R of the opening is the effect or the label that it names.
                let Some(effect) = f.uses.effect_tags().next().cloned() else {
                    return Ty::Fn(f);
                };
                let Some(declares) = self.program.defs[member].parent else {
                    return Ty::Fn(f);
                };
                let nearest = match self.anchor_name(&Tag::new(declares)) {
                    RowElem::Cap(c) => provider_with(&c).filter(|w| self.init_withs.contains(w)),
                    _ => None,
                };
                let around = self.name_providers.clone();
                let own_withs = around.iter().rposition(Option::is_none).map(|closure| {
                    let own = around[closure..].iter().flatten();
                    own.filter(|(w, _)| self.init_withs.contains(w)).count()
                });
                by_name = Some(OpenByName {
                    effect,
                    around,
                    own_withs,
                    nearest,
                });
                Row::var(self.ctx.new_row_var())
            }
        };
        let site = OpenSite {
            expr,
            withs: self.init_withs.clone(),
            providers: providers.clone(),
            by_name,
            name: self.program.defs[member].name.clone(),
            tag,
        };
        let index = self.open_sites.len();
        let known = Row::from_elems(
            (providers.elems().iter())
                .filter(|e| !matches!(e, RowElem::Var(_)))
                .cloned(),
        );
        let mut opened = site.opened(&known);
        for src in providers.vars() {
            let dst = self.ctx.new_row_var();
            self.row_diffs.push(RowDiff {
                dst,
                src,
                minus: Vec::new(),
                own: Vec::new(),
                keep: Keep::Opened(index),
            });
            opened.insert(RowElem::Var(dst));
        }
        self.open_sites.push(site);
        if !opened.is_empty() {
            f.ret = Ty::Cap(tags, opened);
        }
        Ty::Fn(f)
    }

    /// Before the sets are solved, once the type arguments of the items of each `with` are known:
    /// the providers of the handler members opened by name inside an init.
    pub(super) fn resolve_opens(&mut self) {
        let sites = std::mem::take(&mut self.open_sites);
        for site in &sites {
            if let Some(name) = &site.by_name {
                let caps = self.name_source(name);
                self.ctx
                    .add_subset_of(SetKind::Caps, caps, site.providers.clone(), Origin::Lambda);
            }
        }
        self.open_sites = sites;
    }

    /// The capabilities that may provide the effect or the label that `name` opens a member of. An
    /// item `X by S` opens no handler if S is an effect, a label or a capability
    /// (`[effect.label]`), so what provides S is looked for: an effect or a label in the same
    /// `with`, then in those around it. Empty if no `with` inside the init provides it, so that its
    /// provider is a requirement of the init.
    ///
    /// The name may be provided by what calls the closure that opens the member, which is not
    /// known here. [`OpenByName::nearest`] is then taken as its provider.
    fn name_source(&mut self, name: &OpenByName) -> Row {
        let program = self.program;
        let provided_by = |with: ExprId| {
            RowElem::Cap(CapElem {
                id: CapId::Named {
                    provider: with,
                    effect: name.effect.def,
                },
                name: program.defs[name.effect.def].name.clone(),
                tag: name.effect.clone(),
            })
        };
        let by_caller = || Row::from_elems(name.nearest.map(provided_by));
        let mut effect = name.effect.map_args(|a| self.ctx.resolve(a));
        for provider in name.around.iter().rev() {
            let Some((provider, provides)) = provider else {
                return by_caller();
            };
            let ExprKind::With { handlers, .. } = &program.exprs[*provider].kind else {
                // A function that provides the effect to the closure passed to it.
                if (provides.iter()).any(|p| self.ctx.could_be_same_tag(p, &effect)) {
                    return by_caller();
                }
                continue;
            };
            let insts = self.item_insts(*provider, handlers);
            let mut entries = crate::decl::layer::with_entries(
                program,
                self.sigs,
                self.ty_table,
                handlers,
                &insts,
            );
            entries.retain(|e| e.named);
            // A later item takes precedence. Each is followed once: items that provide one
            // another are E4101.
            while let Some(i) =
                (entries.iter()).rposition(|e| self.ctx.could_be_same_tag(&e.effect, &effect))
            {
                match entries.remove(i).supplier {
                    Supplier::Handler(_) | Supplier::Member { .. } => {
                        return Row::from_elems([provided_by(*provider)]);
                    }
                    Supplier::Cap(cap) => {
                        let ty = self.exprs.get(cap).map(|t| self.ctx.shallow_resolve(t));
                        return match ty.as_deref() {
                            Some(Ty::Cap(_, caps)) => caps.clone(),
                            _ => Row::empty(),
                        };
                    }
                    Supplier::Effect(source) => effect = source,
                }
            }
        }
        Row::empty()
    }

    /// Once the sets are solved: the `with` at whose end each handler member opened inside an init
    /// is released, if a `with` inside the init provides its provider (`[effect.handler]`).
    ///
    /// The provider may be one of several capabilities (the value of a `match`), and then the
    /// innermost `with` of them releases the member. Which one opened it is known only at run time,
    /// and at the end of an outer `with` the handler of an inner one is released already.
    pub(super) fn finish_opens(&mut self) {
        for site in std::mem::take(&mut self.open_sites) {
            let providers = self.ctx.resolve_row(&site.providers);
            let ends = site.may_end_with(&providers);
            if let Some(with) = site.withs.iter().rev().find(|w| ends.contains(w)) {
                self.member_open_withs.insert(site.expr, *with);
            }
        }
    }

    /// The type of opening the handler member `name` through the capability `base` of `tag`
    /// (`fs.Open`, `[type.rules]`): the member's type with the effect's type parameters replaced
    /// by the capability's type arguments, and the capability itself as its R, as for an
    /// operation ([`Self::infer_op`]).
    pub(super) fn infer_cap_member(
        &mut self,
        expr: ExprId,
        base: ExprId,
        tags: &[Tag],
        name: &Label,
    ) -> Ty {
        let program = self.program;
        let found = tags
            .iter()
            .find_map(|t| program.effect_member(t.def, &name.name).map(|m| (t, m)));
        let Some((tag, member)) = found else {
            return self.field_error(
                name,
                DiagnosticKind::UnknownOperation {
                    effect: cap_effects_name(program, tags),
                    op: name.name.clone(),
                },
            );
        };
        self.check_member_open(expr, member, Some(base), name.span);
        let ty = self.cap_member_ty(base, tag, member);
        self.opened_in_init(expr, member, Some(base), ty)
    }

    /// The type of opening `member` through the capability `cap` of `tag`. The effect's type
    /// parameters are the capability's type arguments. The set type parameters that follow them,
    /// those of the capabilities in the parameter types of the init, get fresh sets at each
    /// opening, which the arguments decide, as at a call (`[type.rules]`).
    pub(super) fn cap_member_ty(&mut self, cap: ExprId, tag: &Tag, member: DefId) -> Ty {
        let args = self.sigs.base_of(tag).args.clone();
        let sigs = self.sigs;
        let Some(Ty::Fn(f)) = sigs.get(member).map(|sig| {
            let n = args.len().min(sig.scheme.params.len());
            let (fresh, fresh_rows) = self.ctx.fresh_args(&sig.scheme.params[n..]);
            let mut tys = args[..n].to_vec();
            let mut rows: Vec<Row> = tys
                .iter()
                .map(|a| match a {
                    Ty::Set(_, row) => row.clone(),
                    _ => Row::empty(),
                })
                .collect();
            tys.extend(fresh);
            rows.extend(fresh_rows);
            substitute(&sig.scheme.ty, &tys, &rows)
        }) else {
            return Ty::Error;
        };
        let uses = self.receiver_uses(cap, tag);
        Ty::func_sets(f.params, f.ret, f.fails, uses)
    }

    /// What calling an operation of `tag` on the capability `base` adds to R: the capabilities
    /// it may be (`[effect.use]`). Each counts as `tag` for whether the call may suspend. The
    /// name of an effect is the effect itself in R.
    pub(super) fn receiver_uses(&mut self, base: ExprId, tag: &Tag) -> Row {
        let ty = self.exprs.get(base);
        match ty.map(|t| self.ctx.shallow_resolve(t)).as_deref() {
            Some(Ty::Cap(_, caps)) => Row::from_elems(caps.elems().iter().map(|e| match e {
                RowElem::Cap(c) if matches!(c.id, CapId::Named { .. }) => {
                    RowElem::Tag(c.tag.clone())
                }
                RowElem::Cap(c) => RowElem::Cap(CapElem {
                    tag: tag.clone(),
                    ..c.clone()
                }),
                e => e.clone(),
            })),
            _ => Row::of_tag(tag.clone()),
        }
    }

    /// The type of field `field` of type definition `type_def` applied to `args`. Fields come from
    /// the constructor's declared type (labels and parameter types).
    pub(super) fn field_ty(&mut self, type_def: DefId, args: &[Ty], field: &SmolStr) -> FieldTy {
        let program = self.program;
        let ctor = match program.item(type_def) {
            Some(Item::Type(item)) => match item.ctor {
                Some(ctor) => ctor,
                None => return FieldTy::NotARecord,
            },
            // An error is its own constructor.
            Some(Item::Error(_)) => type_def,
            // A handler value's fields (`self.conn`, spec 8.4).
            Some(Item::Handler(item)) => match item.ctor {
                Some(ctor) => ctor,
                None => return FieldTy::NoSuchField,
            },
            _ => return FieldTy::NotARecord,
        };
        let Some(sig) = self.sigs.get(ctor) else {
            return FieldTy::NotARecord;
        };
        let Ty::Fn(f) = &sig.scheme.ty else {
            // A type or error without fields.
            return FieldTy::NoSuchField;
        };
        match sig.labels.iter().position(|l| l.as_ref() == Some(field)) {
            Some(i) => FieldTy::Found(i, substitute_bound(&f.params[i], args)),
            None => FieldTy::NoSuchField,
        }
    }

    /// Pushes a field diagnostic at the field name and returns `Ty::Error`.
    pub(super) fn field_error(&mut self, name: &Label, kind: DiagnosticKind) -> Ty {
        self.diags.push(Diagnostic {
            span: Some(name.span),
            kind,
        });
        Ty::Error
    }

    /// The type of an update `C(f: e, ..base)` (spec 5.3).
    ///
    /// The constructor's type is instantiated twice: once for the value being built and once for
    /// `base`, and the type arguments may differ. Written fields are checked against the first;
    /// unwritten fields are carried over from `base`, so their types in the two instances are
    /// unified.
    ///
    /// In the reordered arguments, only written fields are `Some`; unwritten ones are `None`
    /// (carried over from `base`).
    pub(super) fn infer_update(
        &mut self,
        expr: ExprId,
        ctor: ExprId,
        fields: &[Arg],
        base: ExprId,
    ) -> Ty {
        let program = self.program;
        let sigs = self.sigs;
        let ctor_ty = self.infer_expr(ctor);
        let ExprKind::Path(Res::Def(ctor_def)) = program.exprs[ctor].kind else {
            // Name resolution has reported non-constructors.
            for field in fields {
                self.infer_expr(field.value);
            }
            self.infer_expr(base);
            return Ty::Error;
        };
        let Ty::Fn(made) = self.ctx.shallow_resolve(&ctor_ty).into_owned() else {
            // A constructor without fields (or without a declared type).
            self.check_expr(base, &ctor_ty);
            for field in fields {
                self.infer_expr(field.value);
            }
            return ctor_ty;
        };
        let Some(sig) = sigs.get(ctor_def) else {
            return Ty::Error;
        };
        let base_ty = self.ctx.instantiate(&sig.scheme);
        let Ty::Fn(from) = base_ty else {
            return Ty::Error;
        };
        self.check_expr(base, &from.ret);

        let mut written = vec![false; made.params.len()];
        let mut slots: Vec<Option<ExprId>> = vec![None; made.params.len()];
        for field in fields {
            let Some(label) = &field.label else {
                // Name resolution has reported fields written by position.
                self.infer_expr(field.value);
                continue;
            };
            let slot = sig
                .labels
                .iter()
                .position(|l| l.as_ref() == Some(&label.name));
            match slot {
                Some(i) if written[i] => {
                    self.diags.push(Diagnostic {
                        span: Some(label.span),
                        kind: DiagnosticKind::DuplicateArg {
                            label: label.name.clone(),
                        },
                    });
                    self.infer_expr(field.value);
                }
                Some(i) => {
                    written[i] = true;
                    slots[i] = Some(field.value);
                    self.check_expr(field.value, &made.params[i]);
                }
                None => {
                    let ty = self.ctx.resolve(&made.ret);
                    self.diags.push(Diagnostic {
                        span: Some(label.span),
                        kind: DiagnosticKind::NoField {
                            ty,
                            field: label.name.clone(),
                        },
                    });
                    self.infer_expr(field.value);
                }
            }
        }

        // Unwritten fields are carried over from base.
        let base_span = program.exprs[base].span;
        for (i, was_written) in written.iter().enumerate() {
            if !was_written {
                self.coerce_at(base_span, &made.params[i], &from.params[i]);
            }
        }
        self.calls.insert(expr, slots);

        made.ret
    }
}
