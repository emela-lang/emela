//! Structural equality (`==` and `!=` on lists, tuples and enums): a call of `$eq` of the runtime.
//!
//! Two references to the same object are equal without a look inside, unless a Float is in there:
//! NaN is not equal to itself (`[trait.builtin]`), so neither is a value that holds one. The type
//! says whether that can be, and the call passes it on.

use std::collections::HashSet;

use emela_core::{BinOp, Type, TypeId, Typer, subst_type};

use super::Emitter;

impl Emitter<'_> {
    /// `a` and `b` are evaluated JS expressions of type `ty`, a type of `typer`.
    pub(super) fn structural_js(
        &mut self,
        op: BinOp,
        typer: &mut Typer<'_>,
        ty: TypeId,
        a: &str,
        b: &str,
    ) -> String {
        let floats = if may_hold_float(typer, ty) {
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

/// Whether a value of type `ty` may have a Float in it: whether one of the types that its elements
/// and fields lead to is `Float`. A type argument that no field has the type of does not count.
fn may_hold_float(typer: &mut Typer<'_>, ty: TypeId) -> bool {
    // A type that applies itself to ever larger arguments (`Nest[(A, A)]` in `Nest[A]`) leads to
    // types without end. Then the answer is yes, which costs time only.
    const MOST_TYPES: usize = 1000;
    let mut seen = HashSet::from([ty]);
    let mut open = vec![ty];
    while let Some(ty) = open.pop() {
        let inside = match typer.ty(ty).clone() {
            Type::Float | Type::Any => return true,
            Type::List(t) | Type::Array(t) => vec![t],
            Type::Tuple(ts) => ts,
            Type::Enum(id, args) => {
                let variants = &typer.module().enums[id].variants;
                let fields: Vec<TypeId> = variants.iter().flat_map(|v| &v.tys).copied().collect();
                fields
                    .into_iter()
                    .map(|t| subst_type(typer, t, &args))
                    .collect()
            }
            _ => Vec::new(),
        };
        open.extend(inside.into_iter().filter(|&t| seen.insert(t)));
        if seen.len() > MOST_TYPES {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use emela_core::{EnumDef, EnumId, Module, VariantDef};

    use super::*;

    /// `enum Name[P0, …] { A(fields…), B }`, whose fields `fields` gives from the enum itself.
    fn enum_(
        m: &mut Module,
        params: usize,
        fields: impl FnOnce(&mut Module, EnumId) -> Vec<TypeId>,
    ) -> EnumId {
        let id = m.add_enum(EnumDef {
            name: "Name".into(),
            params,
            variants: vec![VariantDef::unit("B")],
            error: false,
            external: false,
        });
        let fields = fields(m, id);
        m.enums[id]
            .variants
            .push(VariantDef::positional("A", fields));
        id
    }

    #[test]
    fn a_float_is_found_in_the_fields_that_a_value_can_have() {
        let mut m = Module::new();
        // enum Tree[A] { Leaf, Node(A, Tree[A]) }
        let tree = enum_(&mut m, 1, |m, tree| {
            let a = m.type_param(0);
            vec![a, m.enum_type(tree, vec![a])]
        });
        let ints = m.enum_type(tree, vec![TypeId::INT]);
        let floats = m.enum_type(tree, vec![TypeId::FLOAT]);
        // type Reading(Tree[Float], Int)
        let reading = enum_(&mut m, 0, |_, _| vec![floats, TypeId::INT]);
        let reading = m.enum_type(reading, vec![]);
        // type Label[A](List[Int]) and type Marked[A](Label[A], Int): no value has the argument in it.
        let label = enum_(&mut m, 1, |m, _| vec![m.list(TypeId::INT)]);
        let marked = enum_(&mut m, 1, |m, _| {
            let a = m.type_param(0);
            vec![m.enum_type(label, vec![a]), TypeId::INT]
        });
        let marked = m.enum_type(marked, vec![TypeId::FLOAT]);
        // enum Nest[A] { Flat, Deep(Nest[(A, A)]) }
        let nest = enum_(&mut m, 1, |m, nest| {
            let a = m.type_param(0);
            let pair = m.tuple(vec![a, a]);
            vec![m.enum_type(nest, vec![pair])]
        });
        let nest = m.enum_type(nest, vec![TypeId::INT]);

        let list = m.list(ints);
        let pair = m.tuple(vec![list, TypeId::STRING, marked]);
        let mixed = m.tuple(vec![list, reading]);
        let mut typer = Typer::new(&m);
        for ty in [ints, marked, list, pair] {
            assert!(!may_hold_float(&mut typer, ty));
        }
        for ty in [TypeId::FLOAT, floats, reading, mixed, nest] {
            assert!(may_hold_float(&mut typer, ty));
        }
    }
}
