//! The types given to the type parameters of an external function where it is referred to
//! (`[ext.decl]`): each is a boundary type (E5006).
//!
//! They are recorded at the reference and checked once the group is inferred and generalized,
//! since generalization decides which type variables are type parameters of the definition with the
//! reference. Such a type parameter is not a boundary type, because a reference to that definition
//! does not check again what is given to it.

use emela_resolve::hir::{DefId, Item, Span};
use rustc_hash::FxHashMap;
use smol_str::SmolStr;

use super::BodyInfer;
use super::refs::{mentions_bound, without_set_vars};
use crate::Scheme;
use crate::check::boundary::{is_boundary, is_undetermined};
use crate::decl::signature::Signature;
use crate::diagnostic::{BoundaryPlace, Diagnostic, DiagnosticKind, NonBoundary};
use crate::infer::replace_vars;
use crate::ty::{ParamKind, Ty, TyVar};

/// A type given to the type parameter `param` of the external function `callee`.
pub(super) struct BoundaryObligation {
    ty: Ty,
    callee: DefId,
    param: SmolStr,
    /// The span of the reference.
    span: Span,
    /// The definition with the reference (`Ty::Bound` in `ty` refers to its type parameters).
    owner: Option<DefId>,
}

impl BodyInfer<'_> {
    /// Records the types `tys` given to the type parameters of `def` that appear in its type, when
    /// it is an external function. Set type parameters appear only in function types, which its
    /// declaration cannot have.
    pub(super) fn require_boundary(&mut self, def: DefId, scheme: &Scheme, tys: &[Ty], span: Span) {
        if !matches!(self.program.item(def), Some(Item::Fn(f)) if f.is_external) {
            return;
        }
        for (i, (p, ty)) in scheme.params.iter().zip(tys).enumerate() {
            if p.kind == ParamKind::Type && mentions_bound(&scheme.ty, i as u32) {
                self.boundaries.push(BoundaryObligation {
                    ty: ty.clone(),
                    callee: def,
                    param: p.name.clone(),
                    span,
                    owner: self.current,
                });
            }
        }
    }

    /// Checks the recorded types (E5006). `inferred` and `generalized` are what generalization made
    /// of the definitions of the group without a declared type: their types, and the type
    /// parameters that replaced type variables.
    ///
    /// A type variable that is neither solved nor generalized by the definition with the reference
    /// (`stash(make_any())`) is not a boundary type. Choosing one would discard or misread what the
    /// host returns, so each reference that gives it asks for a type annotation.
    pub(super) fn check_boundaries(
        &mut self,
        inferred: &[(DefId, Signature)],
        generalized: &[(DefId, Vec<(TyVar, u32)>)],
    ) {
        let program = self.program;
        for ob in std::mem::take(&mut self.boundaries) {
            let of_owner = |def: &DefId| Some(*def) == ob.owner;
            let quantified: FxHashMap<TyVar, u32> = generalized
                .iter()
                .filter(|(def, _)| of_owner(def))
                .flat_map(|(_, vars)| vars.iter().copied())
                .collect();
            let ty = without_set_vars(&self.ctx.resolve(&ob.ty));
            let ty = replace_vars(&ty, &quantified, &FxHashMap::default());
            if is_boundary(program, self.ty_table, &ty, false) {
                continue;
            }
            let params = match inferred.iter().find(|(def, _)| of_owner(def)) {
                Some((_, sig)) => sig.scheme.params.clone(),
                None => ob.owner.map(|d| self.def_params(d)).unwrap_or_default(),
            };
            let shown = ty.display_with(&self.ty_table.cons, &params);
            self.diags.push(Diagnostic {
                span: Some(ob.span),
                kind: DiagnosticKind::NotBoundaryExternal {
                    function: program.defs[ob.callee].name.clone(),
                    ty: SmolStr::new(shown.to_string()),
                    place: BoundaryPlace::TypeParam(ob.param),
                    what: match ty {
                        Ty::Fn(_) => NonBoundary::Function,
                        Ty::Bound(i) if quantified.values().any(|q| *q == i) => {
                            NonBoundary::GeneralizedParam
                        }
                        // `Self` is a reserved word, so no written type parameter has the name.
                        Ty::Bound(i)
                            if params.get(i as usize).is_some_and(|p| p.name == "Self") =>
                        {
                            NonBoundary::SelfParam
                        }
                        Ty::Bound(_) => NonBoundary::TypeParam,
                        _ if is_undetermined(program, self.ty_table, &ty) => {
                            NonBoundary::Undetermined
                        }
                        _ => NonBoundary::Other,
                    },
                },
            });
        }
    }
}
