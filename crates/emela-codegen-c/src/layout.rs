//! Records and tuples held by value in the C output: the C shape of [`emela_lir::analysis::values`].
//!
//! A record (the one-variant enum that `type Body(…)` makes) or a tuple whose fields are all
//! 8-byte scalars, or such aggregates, is emitted as a C struct and held **by value**: a local is
//! the struct, a parameter and a result are passed by value, and an array of the type holds the
//! structs inline (one allocation for the whole array, no object per element). The alternative,
//! which every other value keeps, is a heap object with a header and a count.
//!
//! Eligibility and the leaf layout are shared with the WASM backend in
//! `emela_lir::analysis::values` ([`Options::c`](emela_lir::analysis::values::Options::c)), and
//! arrays of these values take their element layout from the shared
//! [`emela_lir::ArrayElementForm`] (`emit::ElemStorage`). This module adds only the C shape:
//! `em_aN` typedefs, `fN` field names, the `pN` padding member after an `Int` (`pad32`),
//! `_Static_assert` checks and the struct initializer. The Heap IR keeps saying `Repr::Ref` for
//! these values and does not change.
//!
//! # The boxed form
//!
//! A value of such a type still has to be a heap reference in five places: a list element, a
//! closure environment slot, the field of an enum value (`Some(body)`, `Any`), the slot of a
//! state-machine frame, and the remembered value of a `const`. There the emitter boxes it:
//! a heap object whose slots are the bytes of the struct, one 8-byte slot per 8 bytes. Every field
//! is exactly 8 bytes wide (a 32-bit scalar is padded) or a nested struct of 8-byte fields, so a
//! box and a struct have the same layout, and boxing and unboxing are `memcpy`.
//!
//! # The C shape
//!
//! ```c
//! typedef struct { double f0; double f1; } em_a3;
//! _Static_assert(sizeof(em_a3) == 16, "the layout of Body");
//! ```
//!
//! Fields are `f0`, `f1`, … in field-definition order; the padding after a 32-bit field is `p0`,
//! `p1`, …. The names the program uses for them are not in the C: they are in the comment of the
//! declaration.

use emela_core::TypeId;
use emela_lir::analysis::values::{Layout as SharedLayout, Options, Values as SharedValues};
use emela_lir::{Module, Repr};

use crate::writer::Writer;

/// A type held by value, and the C struct that holds it.
#[derive(Debug, Clone)]
pub(crate) struct Layout {
    /// The C typedef name (`em_a3`).
    pub(crate) c_ty: String,
    /// The members of the struct, in order, including the padding after a 32-bit field.
    fields: Vec<Field>,
    /// The member of each field, in field-definition order.
    names: Vec<String>,
    /// The size in bytes: a multiple of 8, and `8 * slots()`.
    pub(crate) size: usize,
    /// The constructor tag of a box of this type (0: it has one variant).
    pub(crate) tag: u32,
    /// The name of a box of this type, for the allocation report.
    pub(crate) name: String,
}

#[derive(Debug, Clone)]
struct Field {
    /// `double`, `int64_t`, `int32_t`, or the typedef of a nested layout.
    c_ty: String,
    /// `f3`, or `p3` for the padding after `f3`.
    name: String,
}

impl Layout {
    fn from_shared(
        index: usize,
        shared: &SharedLayout,
        nested: impl Fn(usize) -> Option<usize>,
        pad32: bool,
    ) -> Self {
        let mut fields = Vec::new();
        let mut names = Vec::new();
        for (at, span) in shared.fields.iter().enumerate() {
            let f = format!("f{at}");
            names.push(f.clone());
            let c_ty = match nested(at) {
                // A nested record or tuple, held inline (its own padding is inside the typedef).
                Some(child) => format!("em_a{child}"),
                None => match shared.leaves[span.start] {
                    Repr::I32 => "int32_t".to_owned(),
                    Repr::I64 => "int64_t".to_owned(),
                    Repr::F64 => "double".to_owned(),
                    Repr::Ref | Repr::Void => unreachable!("a by-value leaf is a scalar"),
                },
            };
            fields.push(Field { c_ty, name: f });
            if pad32 && nested(at).is_none() && shared.leaves[span.start] == Repr::I32 {
                fields.push(Field {
                    c_ty: "int32_t".to_owned(),
                    name: format!("p{at}"),
                });
            }
        }
        Layout {
            c_ty: format!("em_a{index}"),
            fields,
            names,
            size: shared.size,
            tag: shared.tag,
            name: shared.name.clone(),
        }
    }

    /// The number of 8-byte slots the bytes of a value take: the slots of its box.
    pub(crate) fn slots(&self) -> usize {
        self.size / 8
    }

    /// The C member that holds field `i`.
    pub(crate) fn member(&self, index: usize) -> &str {
        &self.names[index]
    }

    /// `{a, b, …}`, the initializer of the struct from the values of its fields in order (the
    /// padding after a 32-bit field is 0).
    pub(crate) fn init(&self, values: impl Iterator<Item = String>) -> String {
        let mut out = String::from("{");
        let mut values = values;
        for (i, f) in self.fields.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            if f.name.starts_with('p') {
                out.push('0');
            } else {
                out.push_str(&values.next().unwrap_or_else(|| "0".to_owned()));
            }
        }
        out.push('}');
        out
    }
}

/// The types of a module that are held by value, with their C layouts.
#[derive(Debug)]
pub(crate) struct Values<'m> {
    shared: SharedValues<'m>,
    layouts: Vec<Layout>,
    /// Whether types are held by value at all (`compile_with_values(..., false)` keeps every
    /// value boxed, including array elements).
    enabled: bool,
}

impl<'m> Values<'m> {
    /// The layouts of `m`, for the types that the whole module uses in a way the emitter
    /// converts (see `emela_lir::analysis::values`).
    pub(crate) fn new(m: &'m Module) -> Values<'m> {
        let shared = SharedValues::new(m, Options::c());
        let pad32 = shared.options().pad32;
        let layouts = shared
            .layouts()
            .iter()
            .enumerate()
            .map(|(index, l)| {
                Layout::from_shared(index, l, |at| shared.field_layout(index, at), pad32)
            })
            .collect();
        Values {
            shared,
            layouts,
            enabled: true,
        }
    }

    /// No layouts: every value keeps its boxed representation (a test compiles a program this way
    /// to compare the two).
    pub(crate) fn none(m: &'m Module) -> Values<'m> {
        Values {
            shared: SharedValues::none(m),
            layouts: Vec::new(),
            enabled: false,
        }
    }

    /// The index of the layout of `ty`, if it is held by value.
    pub(crate) fn index(&self, ty: TypeId) -> Option<usize> {
        self.shared.index(ty)
    }

    /// Whether the by-value representation is enabled (false for `Values::none`).
    pub(crate) fn enabled(&self) -> bool {
        self.enabled
    }

    pub(crate) fn get(&self, index: usize) -> &Layout {
        &self.layouts[index]
    }

    /// The C declarations of the struct types.
    pub(crate) fn declare(&self, w: &mut Writer) {
        if self.layouts.is_empty() {
            return;
        }
        w.comment(
            "Records and tuples held by value (`[target.unspecified]`: the representation is \
             implementation-defined).",
        );
        for l in &self.layouts {
            let members: Vec<String> = l
                .fields
                .iter()
                .map(|f| format!("{} {};", f.c_ty, f.name))
                .collect();
            w.raw(&format!(
                "typedef struct {{ {} }} {};",
                members.join(" "),
                l.c_ty
            ));
            let name: String = l
                .name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            w.raw(&format!(
                "_Static_assert(sizeof({}) == {}, \"the layout of {name}\");",
                l.c_ty, l.size
            ));
        }
        w.blank();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use emela_core::{Builtin, EffectDef, EnumDef, OpDef, VariantDef};
    use emela_lir::{Callee, Const, FnBuilder, Operand, Term, Value};

    /// The layouts of a module with one function, whose body `build` writes. The module is
    /// leaked, so that the layouts can borrow it for the length of a test.
    fn values_of(
        core: emela_core::Module,
        build: impl FnOnce(&mut FnBuilder<'_>),
    ) -> Values<'static> {
        let mut m = Module::new(core);
        let mut b = FnBuilder::new(&m.core, "f");
        build(&mut b);
        b.term(Term::Return(None));
        let f = b.finish();
        m.add(f);
        let m: &'static Module = Box::leak(Box::new(m));
        Values::new(m)
    }

    /// A module with one function holding a value of each type `make` returns.
    fn values_with(
        make: impl FnOnce(&mut emela_core::Module) -> Vec<TypeId>,
    ) -> (Values<'static>, Vec<TypeId>) {
        let mut core = emela_core::Module::new();
        let types = make(&mut core);
        let values = values_of(core, |b| {
            for &ty in &types {
                b.assign("v", ty, Value::Const(Const::Unit));
            }
        });
        (values, types)
    }

    fn record(core: &mut emela_core::Module, name: &str, fields: Vec<(&str, TypeId)>) -> TypeId {
        let def = EnumDef {
            name: name.to_owned(),
            params: 0,
            variants: vec![VariantDef::named(name, fields)],
            error: false,
            external: false,
        };
        let id = core.add_enum(def);
        core.types.enum_type(id, vec![])
    }

    #[test]
    fn a_record_of_floats_is_held_by_value() {
        let (values, types) = values_with(|core| {
            vec![record(
                core,
                "Body",
                vec![
                    ("x", TypeId::FLOAT),
                    ("y", TypeId::FLOAT),
                    ("mass", TypeId::FLOAT),
                ],
            )]
        });
        let i = values.index(types[0]).expect("a value");
        let l = values.get(i);
        assert_eq!(l.c_ty, "em_a0");
        assert_eq!(l.size, 24);
        assert_eq!(l.slots(), 3);
        assert_eq!(l.name, "Body");
    }

    #[test]
    fn a_32_bit_field_is_padded_to_a_slot() {
        let (values, types) = values_with(|core| {
            vec![record(
                core,
                "Mixed",
                vec![("n", TypeId::INT), ("f", TypeId::FLOAT)],
            )]
        });
        let l = values.get(values.index(types[0]).expect("a value"));
        assert_eq!(l.size, 16);
        let mut w = Writer::new();
        values.declare(&mut w);
        let text = w.finish();
        assert!(
            text.contains("typedef struct { int32_t f0; int32_t p0; double f1; } em_a0;"),
            "{text}"
        );
        assert!(
            text.contains("_Static_assert(sizeof(em_a0) == 16, \"the layout of Mixed\");"),
            "{text}"
        );
    }

    #[test]
    fn a_nested_record_is_held_inline() {
        let (values, types) = values_with(|core| {
            let inner = record(core, "Point", vec![("x", TypeId::INT), ("y", TypeId::INT)]);
            vec![record(
                core,
                "Pair",
                vec![("left", inner), ("right", inner), ("n", TypeId::INT)],
            )]
        });
        let l = values.get(values.index(types[0]).expect("a value"));
        assert_eq!(l.size, 40, "two 16-byte points and a padded Int");
        let mut w = Writer::new();
        values.declare(&mut w);
        let text = w.finish();
        assert!(
            text.contains("typedef struct { em_a0 f0; em_a0 f1; int32_t f2; int32_t p2; } em_a1;"),
            "{text}"
        );
    }

    #[test]
    fn a_tuple_is_held_by_value() {
        let (values, types) =
            values_with(|core| vec![core.tuple(vec![TypeId::INT, TypeId::FLOAT])]);
        let l = values.get(values.index(types[0]).expect("a value"));
        assert_eq!((l.size, l.name.as_str()), (16, "tuple"));
    }

    #[test]
    fn a_field_that_is_a_reference_keeps_the_box() {
        let (values, types) =
            values_with(|core| vec![record(core, "Named", vec![("name", TypeId::STRING)])]);
        assert_eq!(values.index(types[0]), None);
    }

    #[test]
    fn an_enum_with_several_variants_keeps_the_box() {
        let (values, types) = values_with(|core| {
            let def = EnumDef {
                name: "Shape".to_owned(),
                params: 0,
                variants: vec![
                    VariantDef::positional("Circle", vec![TypeId::FLOAT]),
                    VariantDef::unit("Empty"),
                ],
                error: false,
                external: false,
            };
            let id = core.add_enum(def);
            vec![core.types.enum_type(id, vec![])]
        });
        assert_eq!(values.index(types[0]), None);
    }

    #[test]
    fn a_value_in_a_cell_keeps_the_box() {
        // A cell stores its content as a word, so the whole program holds the record boxed.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let cell = core.types.cell(rec);
        let values = values_of(core, |b| {
            let p = b.assign("p", rec, Value::Const(Const::Unit));
            b.assign(
                "c",
                cell,
                Value::Builtin {
                    op: Builtin::CellNew,
                    args: vec![Operand::Var(p)],
                },
            );
        });
        assert_eq!(values.index(rec), None);
    }

    /// Whether `Point` is held by value in a module that passes a function returning it, or a list
    /// of it, to an operation with `type_params` type parameters of its own.
    fn by_value_as_a_result_for_an_operation(type_params: usize, list: bool) -> bool {
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let result = if list { core.list(rec) } else { rec };
        let task = core.fn_type(Vec::new(), result);
        let a = core.type_param(0);
        let param = if type_params == 0 {
            task
        } else {
            core.fn_type(Vec::new(), a)
        };
        let start = OpDef {
            type_params,
            ..OpDef::new("start", vec![param], TypeId::UNIT)
        };
        let effect = core.add_effect(EffectDef::new("Group", vec![start]));
        let group = core.handler(effect);
        let values = values_of(core, |b| {
            b.assign("p", rec, Value::Const(Const::Unit));
            let handler = b.assign("h", group, Value::Const(Const::Unit));
            let f = b.assign("f", task, Value::Const(Const::Unit));
            b.let_(
                None,
                Value::Call {
                    callee: Callee::Op {
                        handler,
                        effect,
                        op: 0,
                    },
                    args: vec![Operand::Var(f)],
                    suspends: false,
                    on_fail: None,
                },
            );
        });
        values.index(rec).is_some()
    }

    #[test]
    fn a_result_for_an_operation_with_type_parameters_keeps_the_box() {
        // Its one implementation takes the result as a reference, whatever the type is.
        assert!(by_value_as_a_result_for_an_operation(0, false));
        assert!(!by_value_as_a_result_for_an_operation(1, false));
        // A list is one already, whatever it holds.
        assert!(by_value_as_a_result_for_an_operation(1, true));
    }
}
