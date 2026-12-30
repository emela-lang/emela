//! The representation of an array element, shared by the C and WASM backends and the fixed C
//! runtime contract.
//!
//! An array of scalar elements stores one 8-byte word per element ([`ArrayElementForm::Word`]).
//! An array whose element type is an all-scalar record or tuple stores each element inline as
//! one 8-byte slot per scalar leaf ([`ArrayElementForm::Inline`]): the array descriptor's
//! `refs[0]` is false and its `value_size` is `8 * leaves.len()`, and a box of one element has
//! the same size and no reference slots. The C and WASM runtimes both use this layout; building
//! it here keeps the answer for a given type in one place.

use emela_core::{Type, TypeId};

use crate::analysis::values::{FieldSpan, all_scalar_with};
use crate::{Repr, repr_of};

/// The flattened layout of an inline array element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrayElementLayout {
    /// The record or tuple name, used for the descriptor of a box of the element.
    pub name: String,
    /// The scalar leaves, in field order, one 8-byte slot each.
    pub leaves: Vec<Repr>,
    /// The leaf range of each field, in field-definition order.
    pub fields: Vec<FieldSpan>,
    /// The byte size of one element and of its box: `8 * leaves.len()`.
    pub size: usize,
    /// The constructor tag of a box of the type (0: one variant).
    pub tag: u32,
    /// Whether any field is a nested record or tuple expanded in place.
    pub nested: bool,
}

impl ArrayElementLayout {
    /// The number of 8-byte slots one element occupies in the array.
    pub fn slots(&self) -> usize {
        self.leaves.len()
    }
}

/// How one element of an array is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArrayElementForm {
    /// One 8-byte word: a scalar value or a reference to a heap object.
    Word {
        /// Whether the word is a reference (`refs[0]` of the array descriptor).
        refs: bool,
    },
    /// An all-scalar record or tuple stored inline, one 8-byte slot per scalar leaf.
    Inline(ArrayElementLayout),
}

impl ArrayElementForm {
    /// The form of the elements of the array type `array_ty`.
    ///
    /// A type that is not an array has the word form; callers only ask about array types.
    pub fn of_array(core: &emela_core::Module, array_ty: TypeId) -> Self {
        Self::of_array_with(core, array_ty, true)
    }

    /// The form of the elements of the array type `array_ty`, expanding a nested element only when
    /// `allow_nested` is true.
    ///
    /// With `allow_nested` false, a nested element is rejected as a word before its leaves are
    /// built; a flat all-scalar element is still inline.
    pub fn of_array_with(core: &emela_core::Module, array_ty: TypeId, allow_nested: bool) -> Self {
        match core.ty(array_ty) {
            Type::Array(elem) => Self::of_element_with(core, *elem, allow_nested),
            _ => Self::Word { refs: false },
        }
    }

    /// The form of an array whose element type is `elem_ty`.
    pub fn of_element(core: &emela_core::Module, elem_ty: TypeId) -> Self {
        Self::of_element_with(core, elem_ty, true)
    }

    /// The form of an array whose element type is `elem_ty`, expanding a nested element only when
    /// `allow_nested` is true.
    pub fn of_element_with(core: &emela_core::Module, elem_ty: TypeId, allow_nested: bool) -> Self {
        match all_scalar_with(core, elem_ty, allow_nested) {
            Some(layout) => Self::Inline(ArrayElementLayout {
                name: layout.name,
                leaves: layout.leaves,
                fields: layout.fields,
                size: layout.size,
                tag: layout.tag,
                nested: layout.nested,
            }),
            None => Self::Word {
                refs: repr_of(core, elem_ty) == Repr::Ref,
            },
        }
    }

    /// Whether the array's elements are references (`refs[0]` of the array descriptor).
    pub fn refs(&self) -> bool {
        match self {
            ArrayElementForm::Word { refs } => *refs,
            ArrayElementForm::Inline(_) => false,
        }
    }

    /// The size in bytes of one inline element and its box, or 0 for one-word elements
    /// (`value_size` of the runtime descriptor).
    pub fn value_size(&self) -> u32 {
        match self {
            ArrayElementForm::Word { .. } => 0,
            ArrayElementForm::Inline(layout) => layout.size as u32,
        }
    }

    /// The number of 8-byte slots one element occupies (one for a word element).
    pub fn slots(&self) -> usize {
        match self {
            ArrayElementForm::Word { .. } => 1,
            ArrayElementForm::Inline(layout) => layout.slots(),
        }
    }

    /// The inline layout, if the elements are stored inline.
    pub fn inline(&self) -> Option<&ArrayElementLayout> {
        match self {
            ArrayElementForm::Word { .. } => None,
            ArrayElementForm::Inline(layout) => Some(layout),
        }
    }

    /// Whether the elements are stored inline.
    pub fn is_inline(&self) -> bool {
        matches!(self, ArrayElementForm::Inline(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use emela_core::{EnumDef, TypeId, VariantDef};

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
    fn an_all_scalar_record_has_an_inline_layout() {
        let mut core = emela_core::Module::new();
        let point = record(
            &mut core,
            "Point",
            vec![("x", TypeId::INT), ("y", TypeId::INT)],
        );
        let array = core.types.intern(Type::Array(point));
        let form = ArrayElementForm::of_array(&core, array);
        assert!(!form.refs());
        assert_eq!(form.value_size(), 16);
        assert_eq!(form.slots(), 2);
        let layout = form.inline().expect("inline Point elements");
        assert_eq!(layout.name, "Point");
        assert_eq!(layout.leaves, [Repr::I32, Repr::I32]);
        assert_eq!(layout.size, 16);
        assert!(!layout.nested);
    }

    #[test]
    fn nested_and_tuple_elements_share_the_same_form() {
        let mut core = emela_core::Module::new();
        let point = record(
            &mut core,
            "Point",
            vec![("x", TypeId::INT), ("y", TypeId::INT)],
        );
        let line = record(&mut core, "Line", vec![("a", point), ("b", point)]);
        let line_array = core.types.intern(Type::Array(line));
        let line_form = ArrayElementForm::of_array(&core, line_array);
        let line_layout = line_form.inline().expect("inline Line elements");
        assert_eq!(line_layout.slots(), 4);
        assert_eq!(line_layout.size, 32);
        assert!(line_layout.nested);

        let tuple = core.tuple(vec![TypeId::INT64, TypeId::FLOAT]);
        let tuple_array = core.types.intern(Type::Array(tuple));
        let tuple_form = ArrayElementForm::of_array(&core, tuple_array);
        let tuple_layout = tuple_form.inline().expect("inline tuple elements");
        assert_eq!(tuple_layout.leaves, [Repr::I64, Repr::F64]);
        assert_eq!(tuple_layout.name, "tuple");
        assert_eq!(tuple_form.value_size(), 16);
    }

    #[test]
    fn scalar_and_reference_elements_stay_words() {
        let mut core = emela_core::Module::new();
        let named = record(&mut core, "Named", vec![("s", TypeId::STRING)]);
        for (ty, refs) in [
            (TypeId::INT, false),
            (TypeId::FLOAT, false),
            (TypeId::STRING, true),
            (named, true),
        ] {
            let array = core.types.intern(Type::Array(ty));
            let form = ArrayElementForm::of_array(&core, array);
            assert_eq!(form, ArrayElementForm::Word { refs });
            assert_eq!(form.value_size(), 0);
            assert_eq!(form.slots(), 1);
            assert!(form.inline().is_none());
        }
    }

    #[test]
    fn a_nested_element_is_rejected_before_expansion_when_nesting_is_not_allowed() {
        let mut core = emela_core::Module::new();
        let point = record(
            &mut core,
            "Point",
            vec![("x", TypeId::INT), ("y", TypeId::INT)],
        );
        let line = record(&mut core, "Line", vec![("a", point), ("b", point)]);
        let line_array = core.types.intern(Type::Array(line));
        let line_form = ArrayElementForm::of_array_with(&core, line_array, false);
        assert_eq!(line_form, ArrayElementForm::Word { refs: true });
        assert!(line_form.inline().is_none());

        let point_array = core.types.intern(Type::Array(point));
        let point_form = ArrayElementForm::of_array_with(&core, point_array, false);
        assert!(point_form.inline().is_some());
    }

    /// The same type questions give the same answer regardless of the backend; this is the
    /// shared representation the C and WASM emitters consume.
    #[test]
    fn the_form_does_not_depend_on_the_backend() {
        let mut core = emela_core::Module::new();
        let point = record(
            &mut core,
            "Point",
            vec![("x", TypeId::INT), ("y", TypeId::INT)],
        );
        let array = core.types.intern(emela_core::Type::Array(point));
        let first = ArrayElementForm::of_array(&core, array);
        assert_eq!(first, ArrayElementForm::of_array(&core, array));
        assert!(first.is_inline());
    }
}
