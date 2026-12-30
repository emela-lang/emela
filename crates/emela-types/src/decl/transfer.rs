//! Structural check for the experimental `Transferable` bound (`[trait.transferable]`).
//!
//! Each application must have transferable arguments, even on a recursive edge.
//! This lets us inspect a declaration once per check, assuming its parameters
//! are transferable. Expanding substitutions such as `Tree[List[A]]` in the
//! fields of `Tree[A]` would instead build an unbounded family of types.

use emela_resolve::hir::{DefId, DefKind, Item, Program, Res, TypeId, TypeKind};
use rustc_hash::FxHashSet;

use super::lower::{TyTable, decl_fields};
use crate::ty::Ty;

pub(super) fn check(
    program: &Program,
    table: &TyTable,
    ty: &Ty,
    bound: impl Fn(u32) -> bool,
) -> Result<(), String> {
    let mut check = Check {
        program,
        seen: FxHashSet::default(),
    };
    check.value(table, ty, &bound)
}

struct Check<'a> {
    program: &'a Program,
    seen: FxHashSet<DefId>,
}

impl Check<'_> {
    fn value(
        &mut self,
        table: &TyTable,
        ty: &Ty,
        bound: &impl Fn(u32) -> bool,
    ) -> Result<(), String> {
        match ty {
            Ty::Prim(_) | Ty::Never | Ty::Error => Ok(()),
            Ty::Var(_) => Err(
                "the type is undetermined. Add a type annotation or a `Transferable` bound".into(),
            ),
            Ty::Bound(i) if bound(*i) => Ok(()),
            Ty::Bound(_) => Err("the type parameter needs a `Transferable` bound".into()),
            Ty::Fn(_) => Err("function values are local to a heap".into()),
            Ty::Cap(..) => Err("capabilities are local to a heap".into()),
            Ty::Set(..) => Err("a set is not a value type".into()),
            Ty::List(element) => self.value(table, element, bound),
            Ty::Tuple(elements) => {
                for t in elements {
                    self.value(table, t, bound)?;
                }
                Ok(())
            }
            Ty::Named(id, args) => {
                let def = table.def(*id);
                self.declaration(def)?;
                for (i, t) in args.iter().enumerate() {
                    self.value(table, t, bound)
                        .map_err(|reason| self.in_argument(def, i, reason))?;
                }
                Ok(())
            }
        }
    }

    fn in_argument(&self, def: DefId, index: usize, reason: String) -> String {
        let name = &self.program.defs[def].name;
        format!("in type argument {} of `{name}`, {reason}", index + 1)
    }

    fn declaration(&mut self, def: DefId) -> Result<(), String> {
        let program = self.program;
        let data = &program.defs[def];
        if matches!(data.kind, DefKind::BuiltinType | DefKind::TypeParam) || !self.seen.insert(def)
        {
            return Ok(());
        }
        let name = &data.name;
        match program.item(def) {
            Some(Item::Type(t)) if t.bound.is_some() => {
                return Err(format!("`{name}` is capability-bound"));
            }
            Some(Item::Enum(t)) if t.bound.is_some() => {
                return Err(format!("`{name}` is capability-bound"));
            }
            Some(Item::Type(t)) if t.is_intrinsic => {
                return if program.std_def("Bytes", "Bytes") == Some(def)
                    || program.std_def("Array", "Array") == Some(def)
                {
                    Ok(())
                } else {
                    Err(format!("`{name}` is a runtime type"))
                };
            }
            Some(Item::Type(t)) if t.ctor.is_none() => {
                return Err(format!("`{name}` is a host type"));
            }
            Some(Item::Type(_) | Item::Enum(_) | Item::Error(_)) => {}
            _ => return Err(format!("`{name}` is not a data type")),
        }
        if data.is_opaque {
            return Err(format!("`{name}` is opaque"));
        }
        for (ctor, field, ty) in decl_fields(program, def) {
            self.field(ty).map_err(|reason| {
                let constructor = &program.defs[ctor].name;
                format!("in `{constructor}.{field}`, {reason}")
            })?;
        }
        Ok(())
    }

    /// The type as written in a constructor, before hidden capability sets
    /// are added. This retains the field that introduced the restriction.
    fn field(&mut self, ty: TypeId) -> Result<(), String> {
        let program = self.program;
        match &program.types[ty].kind {
            TypeKind::Path { res, args } => {
                let Res::Def(def) = *res else {
                    return Ok(());
                };
                self.declaration(def)?;
                for (i, &arg) in args.iter().enumerate() {
                    self.field(arg)
                        .map_err(|reason| self.in_argument(def, i, reason))?;
                }
                Ok(())
            }
            TypeKind::Tuple(ts) => {
                for &t in ts {
                    self.field(t)?;
                }
                Ok(())
            }
            TypeKind::Unit | TypeKind::Missing => Ok(()),
            TypeKind::Fn { .. } => Err("function values are local to a heap".into()),
            TypeKind::Cap(_) => Err("capabilities are local to a heap".into()),
            TypeKind::ErrorSet(_) | TypeKind::EffectSet(_) => {
                Err("a set is not a value type".into())
            }
            TypeKind::SelfType => Err("an abstract Self type needs a `Transferable` bound".into()),
        }
    }
}
