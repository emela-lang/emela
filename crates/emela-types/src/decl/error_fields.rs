//! The fields of an error whose types hold a capability (E4411, `[error.decl]`).
//!
//! The search reads the types as written and follows the declarations they name, not the hidden
//! capability sets of those declarations ([`super::lower::DeclCaps`]): of declarations that refer
//! to each other, one can have no hidden set for a capability that another holds.

use emela_resolve::hir::{DefId, DefKind, EffectSet, Item, Program, Res, TypeId, TypeKind};
use rustc_hash::{FxHashMap, FxHashSet};
use smol_str::SmolStr;

use super::lower::{TyTable, decl_fields, type_param_defs};
use crate::diagnostic::{Diagnostic, DiagnosticKind};

/// What a type holds.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Held {
    /// The capability type or the capability-bound type.
    ty: TypeId,
    /// The declaration whose field has `ty` written in it.
    owner: DefId,
    /// The type or enum named in the field of the error through which it holds `ty`. `None` when
    /// `ty` is written in the field itself.
    through: Option<DefId>,
}

/// The types of the fields of every error that hold a capability.
pub(crate) fn find(program: &Program) -> FxHashMap<TypeId, Held> {
    let mut search = Search {
        program,
        visited: FxHashSet::default(),
    };
    let mut out = FxHashMap::default();
    for (def, data) in program.defs.iter() {
        if data.kind != DefKind::Error {
            continue;
        }
        for (_, _, ty) in decl_fields(program, def) {
            if let Some(held) = search.ty(def, ty) {
                out.insert(ty, held);
                // The declarations on the way to what was found hold it too, so they are not
                // passed over in the next field. Those of a search that finds nothing are.
                search.visited.clear();
            }
        }
    }
    out
}

struct Search<'a> {
    program: &'a Program,
    /// The declarations already followed, which hold no capability or are being followed.
    visited: FxHashSet<DefId>,
}

impl Search<'_> {
    /// The first capability that `ty`, written in a field of `owner`, holds. The parameters of a
    /// function type do not count: the code that calls the function passes the capability.
    fn ty(&mut self, owner: DefId, ty: TypeId) -> Option<Held> {
        let program = self.program;
        let here = Held {
            ty,
            owner,
            through: None,
        };
        match &program.types[ty].kind {
            // One of an effect that only the host provides is E4402 (`check/host_use.rs`), and
            // name resolution has reported a name that is not an effect.
            TypeKind::Cap(effects) => effects
                .iter()
                .all(|e| {
                    matches!(e.res, Res::Def(d) if program.defs[d].kind == DefKind::Effect
                        && !program.is_provided_by_host(d))
                })
                .then_some(here),
            TypeKind::Path { res, args } => {
                let def = match res {
                    Res::Def(def) => Some(*def),
                    _ => None,
                };
                if def.is_some_and(|d| is_bound(program, d)) {
                    return Some(here);
                }
                args.iter()
                    .find_map(|&a| self.ty(owner, a))
                    .or_else(|| self.decl(def?))
            }
            TypeKind::Tuple(elems) => elems.iter().find_map(|&e| self.ty(owner, e)),
            TypeKind::Fn { ret, uses, .. } => ret
                .and_then(|r| self.ty(owner, r))
                .or_else(|| self.effects(owner, uses.as_ref()?)),
            TypeKind::EffectSet(set) => self.effects(owner, set),
            TypeKind::SelfType | TypeKind::Unit | TypeKind::ErrorSet(_) | TypeKind::Missing => None,
        }
    }

    /// The type arguments of the effects of a set (`State[use Counter]`).
    fn effects(&mut self, owner: DefId, set: &EffectSet) -> Option<Held> {
        set.items
            .iter()
            .flat_map(|e| &e.args)
            .find_map(|&a| self.ty(owner, a))
    }

    /// The first capability that a field of the type or enum `def` holds. An error is not
    /// followed: one that holds a capability is reported itself.
    fn decl(&mut self, def: DefId) -> Option<Held> {
        let kind = self.program.defs[def].kind;
        if !matches!(kind, DefKind::Type | DefKind::Enum) || !self.visited.insert(def) {
            return None;
        }
        decl_fields(self.program, def)
            .into_iter()
            .find_map(|(_, _, ty)| self.ty(def, ty))
            .map(|held| Held {
                through: Some(def),
                ..held
            })
    }
}

/// Whether `def` is a capability-bound type (`uses E`, `[type.rules]`).
fn is_bound(program: &Program, def: DefId) -> bool {
    match program.item(def) {
        Some(Item::Type(t)) => t.bound.is_some(),
        Some(Item::Enum(e)) => e.bound.is_some(),
        _ => false,
    }
}

/// E4411 for each field of the error `def` that holds a capability, at the type of the field.
pub(crate) fn check(
    program: &Program,
    ty_table: &TyTable,
    def: DefId,
    diags: &mut Vec<Diagnostic>,
) {
    for (_, _, field) in decl_fields(program, def) {
        let Some(held) = ty_table.held_by_error(field) else {
            continue;
        };
        let defs = type_param_defs(program, held.owner);
        let params = match ty_table.con(held.owner) {
            Some(id) => ty_table.cons[id].params.as_slice(),
            None => &[],
        };
        let kinds = ty_table.param_kinds(held.owner, defs.len());
        // Its own mistakes are reported where the declaration that has it is read.
        let ty = ty_table.lower_head(program, &defs, &kinds, held.ty, &mut Vec::new());
        let shown = ty.display_with(&ty_table.cons, params).to_string();
        diags.push(Diagnostic {
            span: program.types[field].span,
            kind: DiagnosticKind::CapabilityInError {
                ty: SmolStr::new(shown),
                through: held.through.map(|d| program.defs[d].name.clone()),
            },
        });
    }
}
