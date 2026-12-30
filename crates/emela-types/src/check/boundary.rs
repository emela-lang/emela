//! Boundary types (`[ext.boundary]`): which types cross between the program and the host, and the
//! check of the declarations of external functions (E5006). The types given to the type parameters
//! of an external function are checked where it is referred to (`body/boundary.rs`), and exported
//! fns in [`super::export`] (E5101).

use emela_resolve::hir::{Item, Program, TypeId};
use smol_str::SmolStr;

use crate::body::without_sets;
use crate::decl::lower::TyTable;
use crate::decl::signature::Signatures;
use crate::diagnostic::{BoundaryPlace, Diagnostic, DiagnosticKind, NonBoundary};
use crate::ty::{RowElem, Ty};

/// Whether `ty` is a boundary type (`[ext.boundary]`). `param` is what a type parameter counts as:
/// it is one in the declaration of an external function, since the type given to it is checked at
/// each reference (`[ext.decl]`), and nowhere else.
///
/// A type variable left undetermined after inference is not one: no type is chosen for it.
/// `Ty::Error` counts as one, since it is reported already.
pub(crate) fn is_boundary(program: &Program, ty_table: &TyTable, ty: &Ty, param: bool) -> bool {
    match ty {
        Ty::Prim(_) | Ty::Error => true,
        Ty::Bound(_) => param,
        Ty::Named(con, args) => match program.item(ty_table.def(*con)) {
            // A built-in type: `Bytes` and `Array[A]`. `Task`, which is bound to a capability, is
            // not one: its values cannot leave the with of the capability through the host.
            Some(Item::Type(t)) if t.is_intrinsic => {
                t.bound.is_none()
                    && args
                        .iter()
                        .all(|a| is_boundary(program, ty_table, a, param))
            }
            // A type without a constructor that is not built in is an `@external type`: a host
            // object, whatever its type arguments are.
            Some(Item::Type(t)) => t.ctor.is_none(),
            _ => false,
        },
        _ => false,
    }
}

/// Whether `ty`, which is not a boundary type, is one that inference did not determine, or an
/// `Array` of one. A type annotation can make it a boundary type.
pub(crate) fn is_undetermined(program: &Program, ty_table: &TyTable, ty: &Ty) -> bool {
    match ty {
        Ty::Var(_) => true,
        Ty::Named(con, args) => {
            matches!(program.item(ty_table.def(*con)), Some(Item::Type(t)) if t.is_intrinsic && t.bound.is_none())
                && args.iter().any(|a| is_undetermined(program, ty_table, a))
        }
        _ => false,
    }
}

/// The types of the parameters and the return type of each external function are boundary types
/// (E5006), reported at the type.
pub(crate) fn check(
    program: &Program,
    ty_table: &TyTable,
    sigs: &Signatures,
    diags: &mut Vec<Diagnostic>,
) {
    for (def, item) in program.items.iter() {
        let Item::Fn(f) = item else { continue };
        if !f.is_external {
            continue;
        }
        let Some(sig) = sigs.get(def) else { continue };
        let Ty::Fn(fn_ty) = &sig.scheme.ty else {
            continue;
        };
        let mut check = |ty: &Ty, written: Option<TypeId>, place| {
            if is_boundary(program, ty_table, ty, true) {
                return;
            }
            // Without the sets that the declaration does not write (`E(f)`, `R(f)`).
            let written_params = f.sig.type_params.len() as u32;
            let ty = without_sets(
                ty,
                &|e| matches!(e, RowElem::Bound(i) if *i >= written_params),
            );
            let shown = ty.display_with(&ty_table.cons, &sig.scheme.params);
            diags.push(Diagnostic {
                span: written.and_then(|t| program.types[t].span),
                kind: DiagnosticKind::NotBoundaryExternal {
                    function: program.defs[def].name.clone(),
                    ty: SmolStr::new(shown.to_string()),
                    place,
                    what: match ty {
                        Ty::Fn(_) => NonBoundary::Function,
                        _ => NonBoundary::Other,
                    },
                },
            });
        };
        for (ty, p) in fn_ty.params.iter().zip(&f.sig.params) {
            check(ty, p.ty, BoundaryPlace::Param);
        }
        check(&fn_ty.ret, f.sig.ret, BoundaryPlace::Return);
    }
}
