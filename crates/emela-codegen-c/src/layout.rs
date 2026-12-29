//! Records and tuples held by value in the C output: the prototype of `Repr::Agg`.
//!
//! A record (the one-variant enum that `type Body(…)` makes) or a tuple whose fields are all
//! 8-byte scalars, or such aggregates, is emitted as a C struct and held **by value**: a local is
//! the struct, a parameter and a result are passed by value, and an array of the type holds the
//! structs inline (one allocation for the whole array, no object per element). The alternative,
//! which every other value keeps, is a heap object with a header and a count.
//!
//! Whether a value is a pointer or its bytes is implementation-defined memory representation, so
//! this needs no proposal (`[target.unspecified]`); only the number of allocations and the timing
//! of running out of memory change, and those are implementation-defined too.
//!
//! # Where the layout is chosen
//!
//! Here, in the C backend, at the point of emission, and not in the LIR. The Heap IR keeps
//! saying `Repr::Ref` for these values and does not change; the wasm and JS backends, the
//! verifiers, the dumps and the Core and LIR passes do not change either. The reasons:
//!
//! - It is a C layout decision. The IR's `Repr` is shared by three backends whose layouts differ
//!   (wasm would use a stride in linear memory, JS would keep objects).
//! - `Repr` is `Copy`, small, and used for `em_word` slots, state-machine frames, boxing and
//!   builtin signatures. An aggregate cannot go in an `em_word`, so a LIR `Repr::Agg` would have
//!   to teach all of those places, in all three backends, what to do with it, to save what this
//!   module saves in one.
//! - The existing escape analysis and SRA are not reused because they are not needed: a value
//!   that escapes is boxed at the boundary where it becomes a reference (see below), so nothing
//!   has to deopt. SRA still runs on non-escaping tuples in the LIR, before this.
//!
//! # The boxed form
//!
//! A value of such a type still has to be a heap reference in five places: a list element, a
//! closure environment slot, the field of an enum value (`Some(body)`, `Any`), the slot of a
//! state-machine frame, and the remembered value of a `const`. There the
//! emitter boxes it: a heap object whose slots are the bytes of the struct, one 8-byte slot per 8
//! bytes. Every field is exactly 8 bytes wide (a 32-bit scalar is padded) or a nested struct of
//! 8-byte fields, so a box and a struct have the same layout, and boxing and unboxing are
//! `memcpy`. A box is made only where a reference is needed: a `Body` that lives in an `Array`,
//! in locals and in loops is never boxed.
//!
//! # What is not held by value
//!
//! A type is held by value only if the whole program uses it in ways the emitter converts. The
//! following keep the boxed representation for the type:
//!
//! - an argument of a fiber or runtime operation, or of a `Cell`;
//! - an argument of an effect operation with type parameters of its own (`start[A]` of
//!   `Tasks`), and the result of a function passed to it: its one implementation takes every
//!   `A` as a reference;
//! - a type with a field that is not a scalar or such an aggregate (`String`, `List`, a
//!   multi-variant enum, `Any`, …): that field is a reference.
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

use emela_core::{Builtin, Type, TypeId};
use emela_lir::{
    Callee, Const, FnId, Function, LabelId, Module, Operand, Repr, SeqId, Stmt, Term, Value, VarId,
    repr_of,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::writer::Writer;

/// Maximum byte size of a mixed-ref value layout (4 × 8-byte slots = 32 bytes, covering 2-tuples
/// and 3-tuples so ARM64/x86_64 pass and return them in registers without copying large structs).
const MAX_MIXED_REF_SIZE: usize = 32;

/// A type held by value, and the C struct that holds it.
#[derive(Debug, Clone)]
pub(crate) struct Layout {
    /// The C typedef name (`em_a3`).
    pub(crate) c_ty: String,
    /// The members of the struct, in order, including the padding after a 32-bit field.
    fields: Vec<Field>,
    /// The member of each field, in field-definition order.
    names: Vec<String>,
    /// For each field in field-definition order, the C member access paths from this struct to
    /// every `em_ref` leaf owned by that field (e.g. `["f0"]` for a direct `em_ref`, `["f0.f0"]`
    /// for a nested mixed-ref layout, empty for scalars and scalar-only aggregates).
    field_refs: Vec<Vec<String>>,
    /// Whether this layout holds any `em_ref` leaf. A mixed-ref layout is never boxed or stored
    /// inline in an array; `dup`, `drop` and `unpack` count its `em_ref` leaves directly.
    pub(crate) has_refs: bool,
    /// The size in bytes: a multiple of 8, and `8 * slots()`.
    pub(crate) size: usize,
    /// The constructor tag of a box of this type (0: it has one variant).
    pub(crate) tag: u32,
    /// The name of a box of this type, for the allocation report.
    pub(crate) name: String,
}

#[derive(Debug, Clone)]
struct Field {
    /// `double`, `int64_t`, `int32_t`, `em_ref`, or the typedef of a nested layout.
    c_ty: String,
    /// `f3`, or `p3` for the padding after `f3`.
    name: String,
}

impl Layout {
    /// The number of 8-byte slots the bytes of a value take: the slots of its box.
    pub(crate) fn slots(&self) -> usize {
        self.size / 8
    }

    /// The C member that holds field `i`.
    pub(crate) fn member(&self, index: usize) -> &str {
        &self.names[index]
    }

    /// The C member paths to all `em_ref` leaves in field `index`.
    pub(crate) fn field_ref_members(&self, index: usize) -> &[String] {
        &self.field_refs[index]
    }

    /// The C member paths to all `em_ref` leaves in this struct, in field order.
    pub(crate) fn all_ref_members(&self) -> impl Iterator<Item = &str> {
        self.field_refs
            .iter()
            .flat_map(|rs| rs.iter().map(String::as_str))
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

    /// Zero initializer for local declarations and empty compound literals.
    pub(crate) fn zero_init(&self) -> String {
        if self.has_refs {
            "{0}".to_owned()
        } else {
            self.init(std::iter::empty())
        }
    }
}

/// The types of a module that are held by value, with their layouts.
#[derive(Debug)]
pub(crate) struct Values<'m> {
    core: &'m emela_core::Module,
    layouts: Vec<Layout>,
    /// The layout of each type that was asked for (`None`: held as it was).
    of: FxHashMap<TypeId, Option<usize>>,
    /// The types the module uses in a way that cannot be converted at all.
    excluded: FxHashSet<TypeId>,
    /// The types whose layout is being built, to stop at a type that would contain itself.
    building: FxHashSet<TypeId>,
}

impl<'m> Values<'m> {
    /// The layouts of `m`, for the types that the whole module uses in a way the emitter
    /// converts (see the module documentation).
    #[cfg(test)]
    pub(crate) fn new(m: &'m Module) -> Values<'m> {
        Self::new_with_roots(m, &[])
    }

    /// Like [`Values::new`], also treating `extra_roots` (entry points and scheduler adapters) as
    /// boundaries that cannot take or return mixed-ref value layouts.
    pub(crate) fn new_with_roots(m: &'m Module, extra_roots: &[FnId]) -> Values<'m> {
        // Phase 1: build all scalar-only layouts (`has_refs == false`), preserving existing
        // behavior and layout numbering identically for scalar-only types.
        let mut values = Values {
            core: &m.core,
            layouts: Vec::new(),
            of: FxHashMap::default(),
            excluded: excluded(m),
            building: FxHashSet::default(),
        };
        let mut all_types = Vec::new();
        let mut seen_types = FxHashSet::default();
        let mut record_ty = |ty: TypeId| {
            if seen_types.insert(ty) {
                all_types.push(ty);
            }
        };
        // The variables and the results are every type the emitter has to name.
        for (_, f) in m.functions.iter() {
            for (_, var) in f.vars.iter() {
                values.layout(var.ty);
                record_ty(var.ty);
            }
            values.layout(f.ret);
            record_ty(f.ret);
        }

        // Phase 2: extend with never-boxed mixed-ref layouts (`has_refs == true`).
        let scalar_layouts = values.layouts;
        let scalar_of: FxHashMap<TypeId, usize> = values
            .of
            .into_iter()
            .filter_map(|(k, v)| v.map(|i| (k, i)))
            .collect();
        let mut needs_boxing = initial_needs_boxing(m, &values.excluded, extra_roots, &all_types);

        let (layouts, of) = loop {
            let mut builder = MixedBuilder {
                core: &m.core,
                layouts: scalar_layouts.clone(),
                of: scalar_of.iter().map(|(&k, &v)| (k, Some(v))).collect(),
                needs_boxing: &needs_boxing,
                building: FxHashSet::default(),
                cycle_rejects: Vec::new(),
            };
            for &ty in &all_types {
                builder.layout(ty);
            }
            let MixedBuilder {
                layouts,
                of,
                cycle_rejects,
                ..
            } = builder;
            let mut changed = false;
            for cyc in cycle_rejects {
                changed |= needs_boxing.insert(cyc);
            }
            let mixed_idx = |ty: TypeId| -> Option<usize> {
                of.get(&ty)
                    .copied()
                    .flatten()
                    .filter(|&i| layouts[i].has_refs)
            };
            let reject = |ty: TypeId, needs_boxing: &mut FxHashSet<TypeId>, changed: &mut bool| {
                if mixed_idx(ty).is_some() {
                    *changed |= needs_boxing.insert(ty);
                }
            };
            let ct_key = |ty: TypeId| -> (Option<usize>, Repr) {
                match of.get(&ty).copied().flatten() {
                    Some(i) => (Some(i), Repr::Ref),
                    None => (None, repr_of(&m.core, ty)),
                }
            };

            // Any non-layout aggregate stores its fields in heap slots (boxing them), so none of
            // its field types may be a mixed-ref layout.
            for (&ty, &slot) in &of {
                if slot.is_none()
                    && let Some((_, fields)) = aggregate_fields(&m.core, ty)
                {
                    for ft in fields {
                        reject(ft, &mut needs_boxing, &mut changed);
                    }
                }
            }

            // Check every Make/Tuple/Field/TupleGet across the module for boxing or type mismatch.
            for (_, f) in m.functions.iter() {
                for (_, stmt) in f.stmts.iter() {
                    let Stmt::Let { dst, value, .. } = stmt else {
                        continue;
                    };
                    match value {
                        Value::Make { args, .. } | Value::Tuple(args) => {
                            let dst_ty = dst.map(|d| f.vars[d].ty);
                            match dst_ty.and_then(|t| of.get(&t).copied().flatten().map(|i| (t, i)))
                            {
                                None => {
                                    for a in args {
                                        reject(operand_ty(f, a), &mut needs_boxing, &mut changed);
                                    }
                                }
                                Some((dt, idx)) if layouts[idx].has_refs => {
                                    let expected = aggregate_fields(&m.core, dt).map(|(_, fs)| fs);
                                    let mismatch = match expected {
                                        Some(ref fs) if fs.len() == args.len() => args
                                            .iter()
                                            .zip(fs)
                                            .any(|(a, &ft)| ct_key(operand_ty(f, a)) != ct_key(ft)),
                                        _ => true,
                                    };
                                    if mismatch {
                                        reject(dt, &mut needs_boxing, &mut changed);
                                        for a in args {
                                            reject(
                                                operand_ty(f, a),
                                                &mut needs_boxing,
                                                &mut changed,
                                            );
                                        }
                                        if let Some(fs) = expected {
                                            for ft in fs {
                                                reject(ft, &mut needs_boxing, &mut changed);
                                            }
                                        }
                                    }
                                }
                                Some(_) => {}
                            }
                        }
                        Value::Field { base, index, .. } | Value::TupleGet { base, index } => {
                            let base_ty = f.vars[*base].ty;
                            match of.get(&base_ty).copied().flatten() {
                                None => {
                                    if let Some(d) = dst {
                                        reject(f.vars[*d].ty, &mut needs_boxing, &mut changed);
                                    }
                                }
                                Some(idx) if layouts[idx].has_refs => {
                                    if let Some(d) = dst {
                                        let dt = f.vars[*d].ty;
                                        let expected = aggregate_fields(&m.core, base_ty)
                                            .and_then(|(_, fs)| fs.get(*index).copied());
                                        if expected.is_none_or(|ft| ct_key(dt) != ct_key(ft)) {
                                            reject(base_ty, &mut needs_boxing, &mut changed);
                                            reject(dt, &mut needs_boxing, &mut changed);
                                            if let Some(ft) = expected {
                                                reject(ft, &mut needs_boxing, &mut changed);
                                            }
                                        }
                                    }
                                }
                                Some(_) => {}
                            }
                        }
                        _ => {}
                    }
                }
            }

            if !changed {
                break (layouts, of);
            }
        };

        Values {
            core: &m.core,
            layouts,
            of,
            excluded: values.excluded,
            building: FxHashSet::default(),
        }
    }

    /// No layouts: every value keeps its boxed representation (a test compiles a program this way
    /// to compare the two).
    pub(crate) fn none(m: &'m Module) -> Values<'m> {
        Values {
            core: &m.core,
            layouts: Vec::new(),
            of: FxHashMap::default(),
            excluded: FxHashSet::default(),
            building: FxHashSet::default(),
        }
    }

    /// The index of the layout of `ty`, if it is held by value.
    pub(crate) fn index(&self, ty: TypeId) -> Option<usize> {
        self.of.get(&ty).copied().flatten()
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
            // Scalar-only layouts are boxed/unboxed via `memcpy` and stored inline in arrays, so
            // their C byte size must match `l.size`. Mixed-ref layouts are never boxed.
            if !l.has_refs {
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
        }
        w.blank();
    }

    /// The scalar-only layout of `ty`, built on first use. It is not held by value if the module
    /// uses it in a way the emitter cannot convert, or if a field has no 8-byte scalar form.
    fn layout(&mut self, ty: TypeId) -> Option<usize> {
        if let Some(&known) = self.of.get(&ty) {
            return known;
        }
        if self.excluded.contains(&ty) || self.building.contains(&ty) {
            self.of.insert(ty, None);
            return None;
        }
        self.building.insert(ty);
        let layout = self.build(ty);
        self.building.remove(&ty);
        let index = layout.map(|l| {
            self.layouts.push(l);
            self.layouts.len() - 1
        });
        self.of.insert(ty, index);
        index
    }

    /// The scalar-only layout of `ty`, or `None` if it is not a record or tuple whose leaves are
    /// all scalars.
    fn build(&mut self, ty: TypeId) -> Option<Layout> {
        let (name, fields) = aggregate_fields(self.core, ty)?;
        let mut members = Vec::new();
        let mut names = Vec::new();
        let mut field_refs = Vec::new();
        let mut size = 0;
        for (at, field) in fields.into_iter().enumerate() {
            let (c_ty, pad, width) = self.field(field)?;
            // Every field starts at a multiple of 8 (a scalar is 8 bytes, or 4 with the padding
            // after it; a nested layout is a multiple of 8), and C needs no padding before one.
            debug_assert_eq!(size % 8, 0);
            debug_assert_eq!(width % 8, 0);
            names.push(format!("f{at}"));
            field_refs.push(Vec::new());
            members.push(Field {
                c_ty,
                name: format!("f{at}"),
            });
            if pad {
                members.push(Field {
                    c_ty: "int32_t".to_owned(),
                    name: format!("p{at}"),
                });
            }
            size += width;
        }
        if members.is_empty() {
            return None;
        }
        let index = self.layouts.len();
        Some(Layout {
            c_ty: format!("em_a{index}"),
            fields: members,
            names,
            field_refs,
            has_refs: false,
            size,
            tag: 0,
            name,
        })
    }

    /// The C type of one scalar-only field, whether it needs padding after it, and the bytes it
    /// takes (a multiple of 8); `None` if the field has no such form.
    fn field(&mut self, ty: TypeId) -> Option<(String, bool, usize)> {
        match repr_of(self.core, ty) {
            Repr::I32 => Some(("int32_t".to_owned(), true, 8)),
            Repr::I64 => Some(("int64_t".to_owned(), false, 8)),
            Repr::F64 => Some(("double".to_owned(), false, 8)),
            // A nested scalar-only record or tuple, held inline.
            Repr::Ref => {
                let index = self.layout(ty)?;
                let nested = &self.layouts[index];
                Some((nested.c_ty.clone(), false, nested.size))
            }
            Repr::Void => None,
        }
    }
}

/// Builder for Phase 2 (never-boxed mixed-ref layouts) in one fixpoint iteration.
struct MixedBuilder<'m, 'b> {
    core: &'m emela_core::Module,
    layouts: Vec<Layout>,
    of: FxHashMap<TypeId, Option<usize>>,
    needs_boxing: &'b FxHashSet<TypeId>,
    building: FxHashSet<TypeId>,
    cycle_rejects: Vec<TypeId>,
}

impl MixedBuilder<'_, '_> {
    fn layout(&mut self, ty: TypeId) -> Option<usize> {
        if let Some(&known) = self.of.get(&ty) {
            return known;
        }
        if self.needs_boxing.contains(&ty) {
            self.of.insert(ty, None);
            return None;
        }
        if self.building.contains(&ty) {
            self.cycle_rejects.push(ty);
            return None;
        }
        self.building.insert(ty);
        let layout = self.build(ty);
        self.building.remove(&ty);
        let index = layout.map(|l| {
            self.layouts.push(l);
            self.layouts.len() - 1
        });
        self.of.insert(ty, index);
        index
    }

    fn build(&mut self, ty: TypeId) -> Option<Layout> {
        let (name, fields) = aggregate_fields(self.core, ty)?;
        let mut members = Vec::new();
        let mut names = Vec::new();
        let mut field_refs = Vec::new();
        let mut size = 0;
        for (at, field_ty) in fields.into_iter().enumerate() {
            let (c_ty, pad, width, refs) = self.field(at, field_ty)?;
            debug_assert_eq!(size % 8, 0);
            debug_assert_eq!(width % 8, 0);
            size += width;
            if size > MAX_MIXED_REF_SIZE {
                return None;
            }
            names.push(format!("f{at}"));
            field_refs.push(refs);
            members.push(Field {
                c_ty,
                name: format!("f{at}"),
            });
            if pad {
                members.push(Field {
                    c_ty: "int32_t".to_owned(),
                    name: format!("p{at}"),
                });
            }
        }
        if members.is_empty() {
            return None;
        }
        let has_refs = field_refs.iter().any(|rs| !rs.is_empty());
        let index = self.layouts.len();
        Some(Layout {
            c_ty: format!("em_a{index}"),
            fields: members,
            names,
            field_refs,
            has_refs,
            size,
            tag: 0,
            name,
        })
    }

    /// The C type, padding flag, byte width, and `em_ref` member paths of field `at`.
    fn field(&mut self, at: usize, ty: TypeId) -> Option<(String, bool, usize, Vec<String>)> {
        match repr_of(self.core, ty) {
            Repr::I32 => Some(("int32_t".to_owned(), true, 8, Vec::new())),
            Repr::I64 => Some(("int64_t".to_owned(), false, 8, Vec::new())),
            Repr::F64 => Some(("double".to_owned(), false, 8, Vec::new())),
            Repr::Ref => {
                if self.building.contains(&ty) {
                    self.cycle_rejects.push(ty);
                    return None;
                }
                let prev_cycles = self.cycle_rejects.len();
                if let Some(index) = self.layout(ty) {
                    let nested = &self.layouts[index];
                    let refs: Vec<String> = nested
                        .all_ref_members()
                        .map(|m| format!("f{at}.{m}"))
                        .collect();
                    Some((nested.c_ty.clone(), false, nested.size, refs))
                } else if self.cycle_rejects.len() > prev_cycles {
                    // Abort building the outer layout when an inner field hit a cycle; the next
                    // fixpoint iteration will re-evaluate with the cyclic type boxed.
                    None
                } else {
                    Some(("em_ref".to_owned(), false, 8, vec![format!("f{at}")]))
                }
            }
            Repr::Void => None,
        }
    }
}

/// If `ty` is a non-empty tuple or a single-variant non-error non-external record with non-empty
/// fields, returns its name and resolved field types. Returns `None` if any field contains a
/// nested `Type::Param` that cannot be resolved to a concrete `TypeId`.
fn aggregate_fields(core: &emela_core::Module, ty: TypeId) -> Option<(String, Vec<TypeId>)> {
    match core.ty(ty) {
        Type::Tuple(elems) => {
            if elems.is_empty() {
                return None;
            }
            Some(("tuple".to_owned(), elems.clone()))
        }
        Type::Enum(id, args) => {
            let def = &core.enums[*id];
            // A record: one variant with fields. An enum with several variants needs a tag,
            // which this prototype does not give a value form.
            if def.error || def.external || def.variants.len() != 1 {
                return None;
            }
            let variant = &def.variants[0];
            if variant.fields.is_empty() {
                return None;
            }
            let mut resolved = Vec::with_capacity(variant.tys.len());
            for &t in &variant.tys {
                match core.ty(t) {
                    Type::Param(i) if *i < args.len() => resolved.push(args[*i]),
                    _ if core.types.has_param(t) => return None,
                    _ => resolved.push(t),
                }
            }
            Some((variant.name.clone(), resolved))
        }
        _ => None,
    }
}

fn operand_ty(f: &Function, o: &Operand) -> TypeId {
    match o {
        Operand::Var(v) => f.vars[*v].ty,
        Operand::Const(c) => match c {
            Const::Int(_) => TypeId::INT,
            Const::Int64(_) => TypeId::INT64,
            Const::Float(_) => TypeId::FLOAT,
            Const::Bool(_) => TypeId::BOOL,
            Const::String(_) => TypeId::STRING,
            Const::Unit => TypeId::UNIT,
        },
    }
}

/// Collects every type that must remain heap-allocated (boxed) if it contains references.
/// Any mixed-ref type appearing in any of these positions is excluded from by-value layouts.
fn initial_needs_boxing(
    m: &Module,
    base_excluded: &FxHashSet<TypeId>,
    extra_roots: &[FnId],
    all_types: &[TypeId],
) -> FxHashSet<TypeId> {
    let mut out = base_excluded.clone();

    // 1. Container types (`Array`, `List`, `Cell`, `Fn`, multi-variant/error/external `Enum`).
    let mut visited = FxHashSet::default();
    for &ty in all_types {
        mark_contained_types(&m.core, ty, &mut out, &mut visited);
    }

    // 2. Functions whose calling convention crosses a boundary (entry points, scheduler,
    // external, exported, const, suspending, lifted closures, error shows, address-taken fns).
    let mut excluded_fns: FxHashSet<FnId> = extra_roots.iter().copied().collect();
    for &(_, fn_id) in &m.error_shows {
        excluded_fns.insert(fn_id);
    }
    for (id, f) in m.functions.iter() {
        if f.external.is_some()
            || f.exported
            || f.constant
            || f.suspends
            || f.env.is_some()
            || f.body.is_none()
        {
            excluded_fns.insert(id);
        }
        for (_, stmt) in f.stmts.iter() {
            if let Stmt::Let {
                value: Value::MakeClosure { function, .. } | Value::FnRef(function),
                ..
            } = stmt
            {
                excluded_fns.insert(*function);
            }
        }
    }
    for &fn_id in &excluded_fns {
        let f = &m.functions[fn_id];
        out.insert(f.ret);
        for &p in &f.params {
            out.insert(f.vars[p].ty);
        }
        if let Some(env) = &f.env {
            out.extend(env.iter().copied());
        }
    }

    // 3. Statements and control-flow edges across every function.
    for (_, f) in m.functions.iter() {
        for (_, stmt) in f.stmts.iter() {
            let Stmt::Let {
                dst,
                value,
                on_suspend,
                ..
            } = stmt
            else {
                continue;
            };
            if let Some(edge) = on_suspend {
                if let Some(d) = dst {
                    out.insert(f.vars[*d].ty);
                }
                for &v in &edge.saved {
                    out.insert(f.vars[v].ty);
                }
            }
            match value {
                Value::Const(_) => {}
                Value::Prim { args, .. }
                | Value::Builtin { args, .. }
                | Value::Fiber { args, .. }
                | Value::Runtime { args, .. } => {
                    if let Some(d) = dst {
                        out.insert(f.vars[*d].ty);
                    }
                    for a in args {
                        out.insert(operand_ty(f, a));
                    }
                }
                Value::Call {
                    callee,
                    args,
                    suspends,
                    ..
                } => {
                    if *suspends {
                        if let Some(d) = dst {
                            out.insert(f.vars[*d].ty);
                        }
                        for a in args {
                            out.insert(operand_ty(f, a));
                        }
                    }
                    match callee {
                        Callee::Direct(g) => {
                            let target = &m.functions[*g];
                            if excluded_fns.contains(g) {
                                if let Some(d) = dst {
                                    out.insert(f.vars[*d].ty);
                                }
                                for a in args {
                                    out.insert(operand_ty(f, a));
                                }
                            } else {
                                for (a, &p) in args.iter().zip(&target.params) {
                                    let at = operand_ty(f, a);
                                    let pt = target.vars[p].ty;
                                    if at != pt {
                                        out.insert(at);
                                        out.insert(pt);
                                    }
                                }
                                if let Some(d) = dst {
                                    let dt = f.vars[*d].ty;
                                    if dt != target.ret {
                                        out.insert(dt);
                                        out.insert(target.ret);
                                    }
                                }
                            }
                        }
                        Callee::Indirect(c) => {
                            if let Some(d) = dst {
                                out.insert(f.vars[*d].ty);
                            }
                            for a in args {
                                out.insert(operand_ty(f, a));
                            }
                            if let Type::Fn(ft) = m.core.ty(f.vars[*c].ty) {
                                out.extend(ft.params.iter().copied());
                                out.insert(ft.ret);
                            }
                        }
                        Callee::Op { effect, op, .. } => {
                            if let Some(d) = dst {
                                out.insert(f.vars[*d].ty);
                            }
                            for a in args {
                                out.insert(operand_ty(f, a));
                            }
                            let def = &m.core.effects[*effect].ops[*op];
                            out.extend(def.params.iter().copied());
                            out.insert(def.ret);
                        }
                    }
                }
                Value::List { elems, tail } => {
                    if let Some(d) = dst {
                        out.insert(f.vars[*d].ty);
                    }
                    for e in elems {
                        out.insert(operand_ty(f, e));
                    }
                    if let Some(t) = tail {
                        out.insert(operand_ty(f, t));
                    }
                }
                Value::ListHead(v) | Value::ListTail(v) | Value::ListIsEmpty(v) => {
                    if let Some(d) = dst {
                        out.insert(f.vars[*d].ty);
                    }
                    out.insert(f.vars[*v].ty);
                }
                Value::MakeClosure { function, captures } => {
                    if let Some(d) = dst {
                        out.insert(f.vars[*d].ty);
                    }
                    for &c in captures {
                        out.insert(f.vars[c].ty);
                    }
                    let target = &m.functions[*function];
                    for &p in &target.params {
                        out.insert(target.vars[p].ty);
                    }
                    out.insert(target.ret);
                }
                Value::EnvGet { env, .. } => {
                    if let Some(d) = dst {
                        out.insert(f.vars[*d].ty);
                    }
                    out.insert(f.vars[*env].ty);
                }
                Value::FnRef(function) => {
                    let target = &m.functions[*function];
                    for &p in &target.params {
                        out.insert(target.vars[p].ty);
                    }
                    out.insert(target.ret);
                }
                Value::Closure(c) => {
                    for &v in &c.captures {
                        out.insert(f.vars[v].ty);
                    }
                }
                Value::Coerce(v) => {
                    out.insert(f.vars[*v].ty);
                    if let Some(d) = dst {
                        out.insert(f.vars[*d].ty);
                    }
                }
                Value::IsError { error, .. } | Value::AsError { error, .. } => {
                    out.insert(f.vars[*error].ty);
                    if let Some(d) = dst {
                        out.insert(f.vars[*d].ty);
                    }
                }
                Value::EvLookup { ev, .. } => {
                    out.insert(f.vars[*ev].ty);
                    if let Some(d) = dst {
                        out.insert(f.vars[*d].ty);
                    }
                }
                Value::EvExtend { base, bindings } => {
                    if let Some(d) = dst {
                        out.insert(f.vars[*d].ty);
                    }
                    if let Some(b) = base {
                        out.insert(f.vars[*b].ty);
                    }
                    for &(_, h) in bindings {
                        out.insert(f.vars[h].ty);
                    }
                }
                Value::Handler { ops, .. } => {
                    if let Some(d) = dst {
                        out.insert(f.vars[*d].ty);
                    }
                    for &o in ops {
                        out.insert(f.vars[o].ty);
                    }
                }
                Value::Make { .. }
                | Value::Tuple(_)
                | Value::Field { .. }
                | Value::TupleGet { .. }
                | Value::Tag(_) => {}
            }
        }
        if let Some(body) = f.body {
            let mut label_dsts = FxHashMap::default();
            let mut loop_stack = Vec::new();
            check_control_types(f, body, None, &mut label_dsts, &mut loop_stack, &mut out);
        }
    }

    out
}

/// Recursively walks `ty`, marking types contained inside boxing containers (`Array`, `List`,
/// `Cell`, `Fn`, multi-variant/error/external `Enum`).
fn mark_contained_types(
    core: &emela_core::Module,
    ty: TypeId,
    out: &mut FxHashSet<TypeId>,
    visited: &mut FxHashSet<TypeId>,
) {
    if !visited.insert(ty) || core.types.has_param(ty) {
        return;
    }
    match core.ty(ty) {
        Type::Array(elem) | Type::List(elem) | Type::Cell(elem) => {
            out.insert(*elem);
            mark_contained_types(core, *elem, out, visited);
        }
        Type::Fn(ft) => {
            for &p in &ft.params {
                out.insert(p);
                mark_contained_types(core, p, out, visited);
            }
            out.insert(ft.ret);
            mark_contained_types(core, ft.ret, out, visited);
        }
        Type::Handler(_, args) => {
            for &a in args {
                mark_contained_types(core, a, out, visited);
            }
        }
        Type::Tuple(elems) => {
            for &e in elems {
                mark_contained_types(core, e, out, visited);
            }
        }
        Type::Enum(id, args) => {
            for &a in args {
                mark_contained_types(core, a, out, visited);
            }
            let def = &core.enums[*id];
            let boxed_enum = def.error || def.external || def.variants.len() != 1;
            for variant in &def.variants {
                for &t in &variant.tys {
                    let resolved = match core.ty(t) {
                        Type::Param(i) if *i < args.len() => args[*i],
                        _ => t,
                    };
                    if !core.types.has_param(resolved) {
                        if boxed_enum {
                            out.insert(resolved);
                        }
                        mark_contained_types(core, resolved, out, visited);
                    }
                }
            }
        }
        _ => {}
    }
}

/// Checks that every `Return`, `Yield`, `Break`, `Loop` init, and `Recur` passes an operand of
/// the exact same `TypeId` as its target; if not, excludes both types from mixed-ref layouts.
fn check_control_types(
    f: &Function,
    seq_id: SeqId,
    yield_dst: Option<VarId>,
    label_dsts: &mut FxHashMap<LabelId, Option<VarId>>,
    loop_stack: &mut Vec<Vec<VarId>>,
    out: &mut FxHashSet<TypeId>,
) {
    let seq = &f.seqs[seq_id];
    for &s in &seq.stmts {
        match &f.stmts[s] {
            Stmt::Let {
                value, on_defect, ..
            } => {
                if let Some(d) = on_defect {
                    check_control_types(f, *d, yield_dst, label_dsts, loop_stack, out);
                }
                let on_fail = match value {
                    Value::Call { on_fail, .. } | Value::Fiber { on_fail, .. } => on_fail,
                    _ => &None,
                };
                if let Some(emela_lir::OnFail::Handle { error, body }) = on_fail {
                    out.insert(f.vars[*error].ty);
                    check_control_types(f, *body, yield_dst, label_dsts, loop_stack, out);
                }
            }
            Stmt::If {
                dst, then, else_, ..
            } => {
                check_control_types(f, *then, *dst, label_dsts, loop_stack, out);
                check_control_types(f, *else_, *dst, label_dsts, loop_stack, out);
            }
            Stmt::Switch {
                dst,
                cases,
                default,
                ..
            } => {
                for case in cases {
                    check_control_types(f, case.body, *dst, label_dsts, loop_stack, out);
                }
                if let Some(d) = default {
                    check_control_types(f, *d, *dst, label_dsts, loop_stack, out);
                }
            }
            Stmt::Loop {
                dst,
                vars,
                inits,
                body,
            } => {
                for (&v, init) in vars.iter().zip(inits) {
                    let vt = f.vars[v].ty;
                    let it = operand_ty(f, init);
                    if vt != it {
                        out.insert(vt);
                        out.insert(it);
                    }
                }
                loop_stack.push(vars.clone());
                check_control_types(f, *body, *dst, label_dsts, loop_stack, out);
                loop_stack.pop();
            }
            Stmt::Block { dst, label, body } => {
                label_dsts.insert(*label, *dst);
                check_control_types(f, *body, *dst, label_dsts, loop_stack, out);
            }
            Stmt::Protect { dst, body, cleanup } => {
                check_control_types(f, *body, *dst, label_dsts, loop_stack, out);
                check_control_types(f, *cleanup, None, label_dsts, loop_stack, out);
            }
            Stmt::Dup(_) | Stmt::Drop(_) => {}
        }
    }
    match &seq.term {
        Term::Return(Some(o)) => {
            let ot = operand_ty(f, o);
            if ot != f.ret {
                out.insert(ot);
                out.insert(f.ret);
            }
        }
        Term::Fail(o) => {
            out.insert(operand_ty(f, o));
        }
        Term::Yield(Some(o)) => {
            if let Some(d) = yield_dst {
                let ot = operand_ty(f, o);
                let dt = f.vars[d].ty;
                if ot != dt {
                    out.insert(ot);
                    out.insert(dt);
                }
            }
        }
        Term::Break {
            label,
            value: Some(o),
        } => {
            if let Some(Some(d)) = label_dsts.get(label) {
                let ot = operand_ty(f, o);
                let dt = f.vars[*d].ty;
                if ot != dt {
                    out.insert(ot);
                    out.insert(dt);
                }
            }
        }
        Term::Recur(args) => {
            if let Some(vars) = loop_stack.last() {
                for (&v, arg) in vars.iter().zip(args) {
                    let vt = f.vars[v].ty;
                    let at = operand_ty(f, arg);
                    if vt != at {
                        out.insert(vt);
                        out.insert(at);
                    }
                }
            }
        }
        _ => {}
    }
}

/// The types of `m` that the emitter cannot convert, so they keep the boxed representation (see
/// the module documentation).
fn excluded(m: &Module) -> FxHashSet<TypeId> {
    let mut out = FxHashSet::default();
    for (_, f) in m.functions.iter() {
        let var = |v: &Operand, out: &mut FxHashSet<TypeId>| {
            if let Operand::Var(v) = v {
                out.insert(f.vars[*v].ty);
            }
        };
        for (_, stmt) in f.stmts.iter() {
            let Stmt::Let { dst, value, .. } = stmt else {
                continue;
            };
            // A word comes back from a fiber operation, a runtime operation and a suspension; none of
            // them can hold a value.
            let word_result = matches!(
                value,
                Value::Fiber { .. } | Value::Runtime { .. } | Value::Call { suspends: true, .. }
            );
            if word_result && let Some(d) = dst {
                out.insert(f.vars[*d].ty);
            }
            let args: &[Operand] = match value {
                Value::Fiber { args, .. } | Value::Runtime { args, .. } => args,
                Value::Builtin {
                    op: Builtin::CellNew | Builtin::CellSet,
                    args,
                } => args,
                // An operation with type parameters of its own has one implementation for every
                // instantiation.
                Value::Call {
                    callee: Callee::Op { effect, op, .. },
                    args,
                    ..
                } if m.core.effects[*effect].ops[*op].type_params > 0 => args,
                _ => continue,
            };
            for o in args {
                var(o, &mut out);
                // A fiber operation calls the closure it is given through the runtime, which
                // passes the result as a word and a representation. An operation with type
                // parameters calls it as a function that returns a reference.
                if let Operand::Var(v) = o
                    && let Type::Fn(ft) = m.core.ty(f.vars[*v].ty)
                {
                    out.insert(ft.ret);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use emela_core::{EffectDef, EnumDef, OpDef, VariantDef};
    use emela_lir::{Const, FnBuilder, Term};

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
    fn a_never_boxed_record_with_a_reference_is_held_by_value() {
        let (values, types) = values_with(|core| {
            vec![
                record(
                    core,
                    "Named",
                    vec![("name", TypeId::STRING), ("id", TypeId::INT)],
                ),
                core.tuple(vec![TypeId::STRING, TypeId::INT]),
            ]
        });
        let named = values.get(values.index(types[0]).expect("never-boxed record"));
        assert!(named.has_refs);
        assert_eq!(named.size, 16);
        assert_eq!(named.field_ref_members(0), &["f0"]);
        assert!(named.field_ref_members(1).is_empty());

        let pair = values.get(values.index(types[1]).expect("never-boxed tuple"));
        assert!(pair.has_refs);
        assert_eq!(pair.size, 16);
        let mut w = Writer::new();
        values.declare(&mut w);
        let text = w.finish();
        assert!(
            text.contains("typedef struct { em_ref f0; int32_t f1; int32_t p1; } em_a0;"),
            "{text}"
        );
        assert!(
            text.contains("typedef struct { em_ref f0; int32_t f1; int32_t p1; } em_a1;"),
            "{text}"
        );
    }

    #[test]
    fn a_boxed_record_with_a_reference_keeps_the_box() {
        // Storing a mixed-ref record in a List, Array, or multi-variant Enum requires boxing, so
        // it stays heap-allocated.
        let (values, types) = values_with(|core| {
            let named = record(core, "Named", vec![("name", TypeId::STRING)]);
            let list = core.list(named);
            let pair = core.tuple(vec![TypeId::STRING, TypeId::INT]);
            let arr = core.types.intern(Type::Array(pair));
            let big = core.tuple(vec![
                TypeId::STRING,
                TypeId::INT,
                TypeId::INT,
                TypeId::INT,
                TypeId::INT,
            ]);
            vec![named, list, pair, arr, big]
        });
        assert_eq!(values.index(types[0]), None, "in List keeps box");
        assert_eq!(values.index(types[2]), None, "in Array keeps box");
        assert_eq!(values.index(types[4]), None, ">32 bytes keeps box");
    }

    #[test]
    fn a_mixed_ref_nested_in_a_boxed_outer_keeps_the_box() {
        let (values, types) = values_with(|core| {
            let inner = core.tuple(vec![TypeId::STRING, TypeId::INT]);
            let outer = core.tuple(vec![inner, TypeId::INT]);
            let list_outer = core.list(outer);
            vec![inner, outer, list_outer]
        });
        assert_eq!(values.index(types[1]), None, "outer is in List");
        assert_eq!(
            values.index(types[0]),
            None,
            "inner stored inside heap outer must stay boxed"
        );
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
