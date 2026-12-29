//! Structural equality (`==` and `!=` on lists, tuples and enums): a call of `$eq` of the runtime.
//!
//! Two references to the same object are equal without a look inside, unless a Float is in there:
//! NaN is not equal to itself (`[trait.builtin]`), so neither is a value that holds one. The type
//! says whether that can be, and the call passes it on.

use std::collections::BTreeSet;

use emela_core::{BinOp, EnumId, Type, TypeId, Typer};

use super::Emitter;

impl Emitter<'_> {
    /// `a` and `b` are evaluated JS expressions of type `ty`, a type of `typer`.
    pub(super) fn structural_js(
        &mut self,
        op: BinOp,
        typer: &Typer<'_>,
        ty: TypeId,
        a: &str,
        b: &str,
    ) -> String {
        let floats = if may_hold_float(typer, ty, &mut BTreeSet::new()) {
            ", true"
        } else {
            ""
        };
        let eq = format!("{}({a}, {b}{floats})", self.rt("$eq"));
        match op {
            BinOp::Eq => eq,
            BinOp::Ne => format!("(!{eq})"),
            _ => panic!("invalid IR: binary {op:?} cannot be applied to a structure"),
        }
    }
}

/// Whether a value of the type may have a Float in it. `seen` holds the enums already looked into.
fn may_hold_float(typer: &Typer<'_>, ty: TypeId, seen: &mut BTreeSet<EnumId>) -> bool {
    match typer.ty(ty) {
        Type::Float | Type::Any => true,
        Type::List(t) | Type::Array(t) => may_hold_float(typer, *t, seen),
        Type::Tuple(ts) => ts.iter().any(|&t| may_hold_float(typer, t, seen)),
        // The arguments stand for the type parameters in the fields.
        Type::Enum(id, args) => {
            args.iter().any(|&t| may_hold_float(typer, t, seen))
                || seen.insert(*id)
                    && typer.module().enums[*id]
                        .variants
                        .iter()
                        .flat_map(|v| &v.tys)
                        .any(|&t| may_hold_float(typer, t, seen))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use emela_core::{EnumDef, Module, VariantDef};

    use super::*;

    #[test]
    fn a_float_is_found_in_fields_and_type_arguments() {
        let mut m = Module::new();
        let def = |name: &str, params, variants| EnumDef {
            name: name.into(),
            params,
            variants,
            error: false,
            external: false,
        };
        // enum Tree[A] { Leaf, Node(A, Tree[A]) }
        let tree = m.add_enum(def("Tree", 1, vec![VariantDef::unit("Leaf")]));
        let a = m.types.intern(Type::Param(0));
        let inner = m.types.intern(Type::Enum(tree, vec![a]));
        let node = VariantDef::positional("Node", vec![a, inner]);
        m.enums[tree].variants.push(node);
        // type Reading(Tree[Float], Int)
        let floats = m.types.intern(Type::Enum(tree, vec![TypeId::FLOAT]));
        let reading = VariantDef::positional("Reading", vec![floats, TypeId::INT]);
        let reading = m.add_enum(def("Reading", 0, vec![reading]));
        let reading = m.types.intern(Type::Enum(reading, vec![]));

        let ints = m.types.intern(Type::Enum(tree, vec![TypeId::INT]));
        let list = m.types.intern(Type::List(ints));
        let pair = m.types.intern(Type::Tuple(vec![list, TypeId::STRING]));
        let mixed = m.types.intern(Type::Tuple(vec![list, reading]));

        let typer = Typer::new(&m);
        let holds = |ty| may_hold_float(&typer, ty, &mut BTreeSet::new());
        assert!(!holds(ints) && !holds(pair));
        assert!(holds(floats) && holds(reading) && holds(mixed));
    }
}
