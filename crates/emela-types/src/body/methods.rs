//! Field access and method calls (`[type.rules]`).
//!
//! `x.f` is a field of the type of x, or an operation of a capability value. Called, `x.f(a)` can
//! also be a method call: `M.f(x, a)` of the module M that defines the type of x, or
//! `Trait.f(x, a)` of a trait visible by name in the calling module.
//!
//! The callee `x.f` of a method call is typed as a reference to the function it finds: it gets
//! that function's instantiated type, type arguments and sets (`exprs`, `type_args`,
//! `type_rows`), and `methods` names the function. The `calls` of the call put x first, as for a
//! pipe. E and R then flow as for `M.f(x, a)`: x is the callee's sub-expression and is evaluated
//! first, and the callee's function type brings the function's E and R.

use emela_resolve::hir::{
    Arg, DefId, DefKind, DefModule, ExprId, ExprKind, Item, Label, Program, Res, Span, TypeKind,
};
use smol_str::SmolStr;

use super::calls::default_indices;
use super::{BodyInfer, FieldTy, fn_parts};
use crate::FnTy;
use crate::decl::methods::{candidate_traits, defining_module, erase_args, takes_self, trait_fns};
use crate::decl::signature::param_labels;
use crate::decl::traits::head_def;
use crate::diagnostic::DiagnosticKind;
use crate::ty::{CapElem, CapId, Row, RowElem, Ty};

/// What `x.f` stands for.
pub(super) enum Dot {
    /// A field, an operation of a capability value, or `Ty::Error` once a diagnostic is
    /// reported: the type of the value.
    Value(Ty),
    /// The function a method call calls. Only for a callee.
    Method(DefId),
}

/// The field of a type with a given name.
enum Field {
    /// The field index and type.
    Found(usize, Ty),
    /// An opaque type outside its module, whose fields cannot be accessed (E2105).
    Opaque,
    /// The type has fields, but none with that name.
    Missing,
    /// A type without fields.
    NotARecord,
}

impl BodyInfer<'_> {
    /// Looks up `x.f` (`expr`), where x is `base` of type `base_ty`. `call` tells whether `x.f`
    /// is the callee of a call. In order (`[type.rules]`): (1) a field; (2) the fns of the module
    /// that defines the type whose first parameter has that type at its head; (3) the functions
    /// that take `self` of the traits that the type implements, among those visible by name. A
    /// field is taken when it is not called, without looking further. More than one candidate is
    /// E3110; a function found but not called is E3106.
    pub(super) fn infer_dot(
        &mut self,
        expr: ExprId,
        base: ExprId,
        base_ty: &Ty,
        name: &Label,
        call: bool,
    ) -> Dot {
        // `x.` without a name is a syntax error.
        if name.name.is_empty() {
            return Dot::Value(Ty::Error);
        }
        let base_ty = self.ctx.shallow_resolve(base_ty);
        match &*base_ty {
            Ty::Cap(tags, _) => return Dot::Value(self.infer_op(expr, base, tags, name)),
            Ty::Error => return Dot::Value(Ty::Error),
            // `Never` satisfies the bound of every trait, but has no impl, and no module defines it,
            // so there is no function to find.
            Ty::Never => {
                let kind = DiagnosticKind::NoFields {
                    ty: Ty::Never,
                    field: name.name.clone(),
                };
                return Dot::Value(self.field_error(name, kind));
            }
            Ty::Var(_) => {
                let kind = DiagnosticKind::FieldOnUnknownType {
                    field: name.name.clone(),
                    call,
                };
                return Dot::Value(self.field_error(name, kind));
            }
            _ => {}
        }
        let field = self.lookup_field(&base_ty, &name.name);
        if let Field::Found(index, ty) = &field {
            let (index, ty) = (*index, ty.clone());
            // E3109 keeps the fns of the module apart from the fields, so only traits can also
            // be found here.
            let traits = if call {
                self.trait_methods(&base_ty, &name.name)
            } else {
                Vec::new()
            };
            if traits.is_empty() {
                self.fields.insert(expr, index);
                return Dot::Value(ty);
            }
            return Dot::Value(self.ambiguous_method(base, &base_ty, name, true, &traits));
        }
        // `self` in an operation body or in release is the capability of its handler with the
        // added power of reading its fields (`[effect.handler]`). When no field has the name,
        // its operations are reached as on any capability value.
        if let Some(tags) = self.self_capability_base(base, &name.name) {
            return Dot::Value(self.infer_op(expr, base, &tags, name));
        }
        let mut found = self.module_methods(&base_ty, &name.name);
        found.extend(self.trait_methods(&base_ty, &name.name));
        let ty = self.ctx.resolve(&base_ty);
        let kind = match (found.as_slice(), &field) {
            ([def], _) if call => return Dot::Method(*def),
            ([_], _) => DiagnosticKind::MethodNotCalled {
                ty,
                name: name.name.clone(),
                receiver: self.receiver_name(base),
            },
            ([_, _, ..], _) => {
                return Dot::Value(self.ambiguous_method(base, &base_ty, name, false, &found));
            }
            ([], Field::Opaque) => DiagnosticKind::OpaqueField {
                ty,
                field: name.name.clone(),
            },
            ([], Field::Missing) => DiagnosticKind::NoFieldOrFunction {
                ty,
                name: name.name.clone(),
            },
            ([], _) => DiagnosticKind::NoFields {
                ty,
                field: name.name.clone(),
            },
        };
        Dot::Value(self.field_error(name, kind))
    }

    /// Turns `base`, `self` in the body of a handler operation or release, into the capability
    /// of its handler so that its operations and handler members can be looked up, when the
    /// handler has an operation or member named `name`. Returns the effects of the capability.
    fn self_capability_base(
        &mut self,
        base: ExprId,
        name: &SmolStr,
    ) -> Option<Vec<crate::ty::Tag>> {
        let program = self.program;
        let ExprKind::Path(Res::Local(local)) = program.exprs[base].kind else {
            return None;
        };
        let &handler = self.self_owner.get(local)?;
        let tags = self.sigs.handler_effects(handler).to_vec();
        let has = if name.starts_with(|c: char| c.is_ascii_uppercase()) {
            tags.iter()
                .any(|t| program.effect_member(t.def, name).is_some())
        } else {
            tags.iter().any(|t| {
                program
                    .effect_ops(t.def)
                    .iter()
                    .any(|&op| program.defs[op].name == *name)
            })
        };
        if !has {
            return None;
        }
        let tag = self.self_cap_tag(handler);
        let cap = Ty::cap(
            tags.clone(),
            Row::from_elems([RowElem::Cap(CapElem {
                id: CapId::SelfOf(handler),
                name: SmolStr::new("self"),
                tag,
            })]),
        );
        self.exprs.insert(base, cap);
        self.self_caps.insert(base);
        Some(tags)
    }

    /// Types the call `x.f(args)` (`expr`) of the function `def` found for the callee `x.f`
    /// (`callee`) as `M.f(x, args)`. x (`base`) has already been inferred as `base_ty`, and is
    /// checked against the first parameter: only the head of its type was needed to find `def`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn infer_method_call(
        &mut self,
        expr: ExprId,
        callee: ExprId,
        base: ExprId,
        base_ty: &Ty,
        def: DefId,
        name: &Label,
        args: &[Arg],
        span: Span,
    ) -> Ty {
        let program = self.program;
        let (ty, tys, rows) = self.instantiate_def(def, name.span);
        if !tys.is_empty() {
            self.type_args.insert(callee, tys);
        }
        if !rows.is_empty() {
            self.type_rows.insert(callee, rows);
        }
        let ty = self.open_fails(ty);
        self.exprs.insert(callee, ty.clone());
        self.methods.insert(callee, def);
        let f = match self.ctx.shallow_resolved(ty) {
            Ty::Fn(f) if !f.params.is_empty() => *f,
            _ => {
                for arg in args {
                    self.infer_expr(arg.value);
                }
                return Ty::Error;
            }
        };
        let FnTy {
            params, ret, uses, ..
        } = f;
        self.coerce_at(program.exprs[base].span, &params[0], base_ty);
        self.callee = Some(self.called_def(def, &uses));
        // A fn of the same group without a declared type has no signature yet; its labels are
        // the names of its parameters.
        let labels: Option<Vec<Option<SmolStr>>> = match self.sigs.get(def) {
            Some(sig) => Some(sig.labels.iter().skip(1).cloned().collect()),
            None => fn_parts(program, def).map(|p| param_labels(program, &p.params[1..])),
        };
        // x is the first parameter, so its default value is never used.
        let defaults: Vec<usize> = (default_indices(program, def).into_iter())
            .filter_map(|i| i.checked_sub(1))
            .collect();
        let slots = self.check_args(
            Some(&name.name),
            labels.as_deref(),
            &params[1..],
            &defaults,
            args,
            span,
        );
        self.calls
            .insert(expr, std::iter::once(Some(base)).chain(slots).collect());
        ret
    }

    /// The field `name` of `ty`, if `ty` is a type with fields that can be accessed here.
    fn lookup_field(&mut self, ty: &Ty, name: &SmolStr) -> Field {
        let Ty::Named(id, args) = ty else {
            return Field::NotARecord;
        };
        let type_def = self.ty_table.def(*id);
        let data = &self.program.defs[type_def];
        let opaque = data.is_opaque && data.module != self.module;
        match self.field_ty(type_def, args, name) {
            FieldTy::NotARecord => Field::NotARecord,
            _ if opaque => Field::Opaque,
            FieldTy::Found(index, ty) => Field::Found(index, ty),
            FieldTy::NoSuchField => Field::Missing,
        }
    }

    /// The fns `name` of the module that defines the head of `ty`, whose first parameter has
    /// that head (step 2 of `[type.rules]`). Outside that module, only pub fns.
    /// The scope of the calling module is not looked at.
    fn module_methods(&mut self, ty: &Ty, name: &SmolStr) -> Vec<DefId> {
        let program = self.program;
        let Some(head) = head_def(program, self.ty_table, ty) else {
            return Vec::new();
        };
        let Some(module) = defining_module(program, head) else {
            return Vec::new();
        };
        let here = self.module == DefModule::Source(module);
        let mut found = Vec::new();
        for &def in &program.modules[module].items {
            let data = &program.defs[def];
            if data.kind == DefKind::Fn
                && data.name == *name
                && (data.is_pub || here)
                && self.first_param_head(def) == Some(head)
            {
                found.push(def);
            }
        }
        found
    }

    /// The head of the type of the first parameter of the fn `def`. For a fn whose type is not
    /// known yet, the type written in its declaration. Only `x.f` written without a call can
    /// meet such a fn: a method call gives the fns without a declared type an edge in the order
    /// of inference (`check::groups`).
    fn first_param_head(&mut self, def: DefId) -> Option<DefId> {
        let ty = match self.sigs.get(def) {
            Some(sig) => sig.scheme.ty.clone(),
            None => match self.pending_ty(def) {
                Some((ty, _)) => ty,
                None => return written_first_param(self.program, def),
            },
        };
        let Ty::Fn(f) = self.ctx.shallow_resolved(ty) else {
            return None;
        };
        let first = self.ctx.shallow_resolve(f.params.first()?);
        head_def(self.program, self.ty_table, &first)
    }

    /// The functions `name` that take `self` of the traits that `ty` implements (step 3 of
    /// `[type.rules]`): among the traits visible by name in the calling module and, for a type
    /// parameter, the traits of its bounds and their supertraits (a bound includes its
    /// supertraits, `[trait.call]`).
    fn trait_methods(&self, ty: &Ty, name: &SmolStr) -> Vec<DefId> {
        let program = self.program;
        let DefModule::Source(module) = self.module else {
            return Vec::new();
        };
        let env = self.current.map(|d| self.def_params(d)).unwrap_or_default();
        let head = erase_args(ty);
        // The trait function is looked for before the impl: checking the impl marks a derived
        // impl as used (W3301).
        candidate_traits(program, self.traits, module, ty, &env)
            .into_iter()
            .filter_map(|t| {
                let f = trait_fns(program, t)
                    .into_iter()
                    .find(|&f| program.defs[f].name == *name)?;
                takes_self(self.sigs, f).then_some((t, f))
            })
            .filter(|&(t, _)| {
                self.traits
                    .satisfies(program, self.ty_table, &head, t, &env)
                    .is_ok()
            })
            .map(|(_, f)| f)
            .collect()
    }

    /// Reports more than one candidate for a method call (E3110). `field` tells whether a field
    /// is among them, besides the functions `fns`.
    fn ambiguous_method(
        &mut self,
        base: ExprId,
        ty: &Ty,
        name: &Label,
        field: bool,
        fns: &[DefId],
    ) -> Ty {
        let program = self.program;
        let qualified = fns
            .iter()
            .map(|&f| {
                let data = &program.defs[f];
                // A fn of the calling module itself is written unqualified
                // (`[module.resolution]` does not include the current module name), so the
                // help must not propose `Module.name` for it (#1676).
                if data.module == self.module && data.kind != DefKind::TraitFn {
                    return SmolStr::new(data.name.as_str());
                }
                let owner = match (data.kind, data.parent, &data.module) {
                    (DefKind::TraitFn, Some(t), _) => program.defs[t].name.clone(),
                    (_, _, DefModule::Source(m)) => program.modules[*m].name.last().clone(),
                    _ => SmolStr::default(),
                };
                SmolStr::new(format!("{owner}.{}", data.name))
            })
            .collect();
        let kind = DiagnosticKind::AmbiguousMethod {
            ty: self.ctx.resolve(ty),
            name: name.name.clone(),
            field,
            qualified,
            receiver: self.receiver_name(base),
        };
        self.field_error(name, kind)
    }

    /// The definition a callee refers to: the definition of a `Path`, or the function that a
    /// method call calls.
    pub(super) fn callee_def(&self, callee: ExprId) -> Option<DefId> {
        match self.program.exprs[callee].kind {
            ExprKind::Path(Res::Def(def)) => Some(def),
            _ => self.methods.get(callee).copied(),
        }
    }

    /// The name of x in `x.f`, when it is a variable, for the help of a diagnostic.
    fn receiver_name(&self, base: ExprId) -> Option<SmolStr> {
        let program = self.program;
        match program.exprs[base].kind {
            ExprKind::Path(Res::Local(local)) => Some(program.locals[local].name.clone()),
            _ => None,
        }
    }
}

/// The definition of the type written for the first parameter of the fn `def`, if it is a
/// named type.
fn written_first_param(program: &Program, def: DefId) -> Option<DefId> {
    let Some(Item::Fn(item)) = program.item(def) else {
        return None;
    };
    let ty = item.sig.params.first()?.ty?;
    match program.types[ty].kind {
        TypeKind::Path {
            res: Res::Def(d), ..
        } if program.defs[d].kind != DefKind::TypeParam => Some(d),
        _ => None,
    }
}
