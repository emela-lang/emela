//! Records and tuples that the WASM backend may hold by value in WASM locals (E1, steps 1–5).
//!
//! A record (`type Point(x: Int, y: Int)`, an enum with exactly one variant) or a tuple whose
//! leaves are all `i32`, `i64` or `f64` can be represented as a **span of WASM locals**: one local
//! per scalar leaf of its layout, in field order. A nested record or tuple expands in place, so
//! the leaves are the slots a box of the value would have (`8` bytes each). The WASM Heap IR is
//! unchanged: these values still have [`Repr::Ref`] there; only the emitter's local layout differs
//! (the C backend's `layout.rs` makes the same decision with C structs).
//!
//! # Escape boundaries
//!
//! A value held in locals is boxed where a reference is stored and unboxed where one is read
//! back (E1 step 5): a list head, an enum payload field, a closure capture and environment slot,
//! `Any`, and an array element. A box is an ordinary heap object whose slots are the value's
//! scalar leaves, with a descriptor whose `refs` are all false (the C backend's
//! `em_box_value`/`layout_desc`). The box is a reference owned by the containing list, enum,
//! closure or array; the local copy of the value owns nothing, so `dup`/`drop` stay no-ops for it.
//! A read of an inline all-scalar array element whose destination is held by value needs no box
//! at all: `ArrayGetOr`/`ArrayLoadUnchecked` load its leaves directly (E2 step 3).
//!
//! # What is never held by value here
//!
//! A type keeps `Repr::Ref` when the module uses it in a way that cannot be boxed soundly:
//!
//! - a parameter or result of a function whose wasm signature is reached through another calling
//!   convention (an exported, external or const function, the entry, an error `show` function);
//! - the result of a suspending function or effect operation, or of a call that may suspend, when it
//!   has more than one leaf: it is reported through the runtime's one-word resume channel;
//! - an element of `Cell` (its content is one word and is excluded with the type it contains);
//! - an argument of a builtin or a runtime operation (except `Array.set` and `Array.fill`, whose
//!   value is boxed), and a function value passed to a fiber operation (the runtime passes its
//!   result as one word, selected by representation);
//! - the result of a function value passed to an effect operation with type parameters of its own
//!   (`start[A]` of `Tasks`): the operation's one implementation takes every `A` as a reference.
//!
//! A type that is excluded, or that contains an excluded field, has no layout, and the emitter
//! keeps its boxed representation everywhere. The exclusion is a whole-module property: a type is
//! held by value only if every use in the whole program is one the converted slices handle.
//!
//! # The call ABI
//!
//! Every call of a function type uses one signature. A function whose wasm signature no other
//! calling convention sees (not exported, external, a const, the entry or an error `show`) follows
//! the layouts: an `Agg` parameter is its leaves, and an `Agg` result is zero or several wasm
//! results. A function used as a value (`MakeClosure`) follows the same rule, so a direct call and
//! a `call_indirect` of its type agree. A lifted closure keeps its environment as one reference
//! parameter; only its other parameters and its result may flatten.
//!
//! A suspending function follows the same rule. Its ordinary wrapper, the state-machine body (its
//! parameters then the frame pointer), its trampoline and every call of its type use the signature
//! the layouts give, so a direct call, a closure and a `call_indirect` agree. A by-value variable
//! saved across a suspension occupies one frame slot per scalar leaf, and the frame's descriptor
//! marks each of those slots inert; the restore path reads them back in the same order.
//!
//! An effect operation uses the layouts of its parameters: its implementation is a closure of the
//! same function type. A suspending operation's result of more than one leaf stays
//! boxed, because it comes back to a suspended caller through the one-word resume channel. A function value passed to a
//! fiber operation stays boxed with its parameters and result, because the runtime calls it and
//! carries one word (E1 step 4's documented limits). So does the result of one passed to an
//! operation with type parameters of its own, whose implementation calls it as a function that
//! returns `Any`.
//! No proposal is needed: `[target.unspecified]` leaves the memory representation of values to
//! the implementation, and this changes only how many objects are allocated.
//!
//! # The layout
//!
//! Unlike C, padding after a 32-bit field is not a leaf: every WASM local has its own type, so
//! `Mixed(n: Int, f: Float)` is two locals (`i32`, `f64`) rather than a padded struct. The number
//! of leaves is still the number of 8-byte slots a box of the value has, which is what the escape
//! boundaries store (E1 step 5).

use emela_core::{Builtin, Type, TypeId};
use emela_lir::{Callee, Const, FnId, Function, Module, Operand, Repr, Stmt, Term, Value, repr_of};
use rustc_hash::{FxHashMap, FxHashSet};

/// Maximum number of flattened wasm locals allowed for a never-boxed mixed-ref tuple.
const MAX_MIXED_LEAVES: usize = 4;

/// The flattened leaves of a value, in field order.
#[derive(Debug, Clone)]
pub(crate) struct Layout {
    /// The record, tuple or variant name (for diagnostics and tests).
    pub(crate) name: String,
    /// The flattened leaves. A nested value expands in place.
    pub(crate) leaves: Vec<Repr>,
    /// The leaf range of each field, in field-definition order.
    pub(crate) fields: Vec<FieldSpan>,
}

impl Layout {
    /// The number of 8-byte slots the value would occupy in a box: one per leaf.
    pub(crate) fn slots(&self) -> usize {
        self.leaves.len()
    }

    /// The first leaf and the number of leaves of field `index`.
    pub(crate) fn field(&self, index: usize) -> FieldSpan {
        self.fields[index]
    }

    /// Whether any leaf is a heap reference (`Repr::Ref`), i.e. a never-boxed mixed-ref tuple.
    pub(crate) fn has_refs(&self) -> bool {
        self.leaves.contains(&Repr::Ref)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FieldSpan {
    pub(crate) start: usize,
    pub(crate) len: usize,
}

/// The types of a module that can be held by value, with their layouts.
#[derive(Debug)]
pub(crate) struct Values<'m> {
    core: &'m emela_core::Module,
    layouts: Vec<Layout>,
    /// The layout of each type that was asked for (`None`: held as it was).
    of: FxHashMap<TypeId, Option<usize>>,
    /// The types the module uses in a way that all-scalar by-value lowering cannot convert.
    excluded: FxHashSet<TypeId>,
    /// The types the module uses in any way that requires boxing, suspension frames, indirect/op
    /// calls or heap storage; mixed-ref tuples are excluded when present here.
    mixed_excluded: FxHashSet<TypeId>,
    /// The types whose layout is being built, to stop at a type that would contain itself.
    building: FxHashSet<TypeId>,
}

impl<'m> Values<'m> {
    /// The layouts of `m`, for the types the whole module uses in a way the emitter converts.
    ///
    /// `roots` are the functions the entry calls directly before any IR body (the monomorphized
    /// `main`, or the test functions): their signatures are not flattened, because the entry
    /// thunk calls them with the boxed form.
    pub(crate) fn new(m: &'m Module, roots: &[FnId]) -> Values<'m> {
        let (excluded, mixed_excluded) = excluded(m, roots);
        let mut values = Values {
            core: &m.core,
            layouts: Vec::new(),
            of: FxHashMap::default(),
            excluded,
            mixed_excluded,
            building: FxHashSet::default(),
        };
        // The variables and the results are every type the emitter has to name.
        for (_, f) in m.functions.iter() {
            for (_, var) in f.vars.iter() {
                values.layout(var.ty);
            }
            values.layout(f.ret);
        }
        values
    }

    /// No layouts: every value keeps its boxed representation.
    pub(crate) fn none(m: &'m Module) -> Values<'m> {
        Values {
            core: &m.core,
            layouts: Vec::new(),
            of: FxHashMap::default(),
            excluded: FxHashSet::default(),
            mixed_excluded: FxHashSet::default(),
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

    /// Whether any type of the module is held by value. A function with no such type needs no
    /// scratch local for a box.
    pub(crate) fn any(&self) -> bool {
        !self.layouts.is_empty()
    }

    /// The layout of `ty`, built on first use. It has none if the module uses it in an
    /// unconvertible way, or if a field has no scalar form (for all-scalar types) or exceeds the
    /// never-boxed mixed-ref tuple rules.
    fn layout(&mut self, ty: TypeId) -> Option<usize> {
        if let Some(&known) = self.of.get(&ty) {
            return known;
        }
        if self.building.contains(&ty) {
            self.of.insert(ty, None);
            return None;
        }
        self.building.insert(ty);
        let layout = if !self.excluded.contains(&ty) {
            self.build(ty)
        } else {
            None
        }
        .or_else(|| {
            if !self.mixed_excluded.contains(&ty) {
                self.build_mixed_tuple(ty)
            } else {
                None
            }
        });
        self.building.remove(&ty);
        let index = layout.map(|l| {
            self.layouts.push(l);
            self.layouts.len() - 1
        });
        self.of.insert(ty, index);
        index
    }

    /// The all-scalar layout of `ty`, or `None` if it is not a record or tuple whose leaves are
    /// all scalars.
    fn build(&mut self, ty: TypeId) -> Option<Layout> {
        let core = self.core;
        build_layout(core, ty, true, |field| {
            let index = self.layout(field)?;
            if self.layouts[index].has_refs() {
                return None;
            }
            Some(self.layouts[index].leaves.clone())
        })
    }

    /// A never-boxed mixed-ref tuple layout: `1..=MAX_MIXED_LEAVES` leaves with at least one
    /// `Repr::Ref` leaf. Each field is a scalar, a nested all-scalar value, or a single `Ref`.
    fn build_mixed_tuple(&mut self, ty: TypeId) -> Option<Layout> {
        let Type::Tuple(elems) = self.core.ty(ty) else {
            return None;
        };
        if elems.is_empty() {
            return None;
        }
        let mut leaves = Vec::new();
        let mut spans = Vec::new();
        for &field in elems {
            let start = leaves.len();
            match repr_of(self.core, field) {
                Repr::I32 => leaves.push(Repr::I32),
                Repr::I64 => leaves.push(Repr::I64),
                Repr::F64 => leaves.push(Repr::F64),
                Repr::Ref => match self.layout(field) {
                    Some(index) if !self.layouts[index].has_refs() => {
                        leaves.extend_from_slice(&self.layouts[index].leaves);
                    }
                    Some(_) => return None,
                    None => leaves.push(Repr::Ref),
                },
                Repr::Void => return None,
            }
            spans.push(FieldSpan {
                start,
                len: leaves.len() - start,
            });
        }
        if leaves.is_empty() || leaves.len() > MAX_MIXED_LEAVES || !leaves.contains(&Repr::Ref) {
            return None;
        }
        Some(Layout {
            name: "tuple".to_owned(),
            leaves,
            fields: spans,
        })
    }
}

/// The all-scalar layout of `ty` as an array element that can be stored inline (E2), ignoring
/// how the module uses it.
///
/// This is the pure part of [`Values`]'s predicate: a non-empty tuple or a single-variant,
/// non-error, non-external enum whose fields are scalars. It does not apply the local-only
/// exclusions (a function parameter, an array element and so on), so an array of the type can
/// store it inline even though the local-only slice would keep it boxed (E2).
///
/// A field of reference representation is rejected, directly or through a nested record. An
/// inline element is copied slot for slot and has no per-field reference map, so it holds only
/// scalar leaves. A nested record stays a box of its own: the array stores a reference to it (E1
/// step 5), or an inline element of several leaves once E2's element layout is widened (a later
/// step).
pub(crate) fn all_scalar(core: &emela_core::Module, ty: TypeId) -> Option<Layout> {
    build_layout(core, ty, false, |_| None)
}

/// The name and field types of a candidate aggregate, resolving a field's type parameter.
fn fields_of(core: &emela_core::Module, ty: TypeId) -> Option<(String, Vec<TypeId>)> {
    match core.ty(ty) {
        Type::Tuple(elems) => Some(("tuple".to_owned(), elems.clone())),
        Type::Enum(id, args) => {
            let def = &core.enums[*id];
            // A record: one variant with fields. A multi-variant enum needs a tag, which this
            // prototype does not give a value form; an error must be distinguishable by pointer,
            // and an external type is a host handle.
            if def.error || def.external || def.variants.len() != 1 {
                return None;
            }
            let variant = &def.variants[0];
            if variant.tys.is_empty() {
                return None;
            }
            let resolved: Vec<TypeId> = variant
                .tys
                .iter()
                .map(|&t| match core.ty(t) {
                    Type::Param(i) if *i < args.len() => args[*i],
                    _ => t,
                })
                .collect();
            Some((variant.name.clone(), resolved))
        }
        _ => None,
    }
}

/// Builds the layout of a candidate aggregate, flattening a nested record or tuple with `nested`.
fn build_layout(
    core: &emela_core::Module,
    ty: TypeId,
    allow_nested: bool,
    mut nested: impl FnMut(TypeId) -> Option<Vec<Repr>>,
) -> Option<Layout> {
    let (name, fields) = fields_of(core, ty)?;
    let mut leaves = Vec::new();
    let mut spans = Vec::new();
    for field in fields {
        let start = leaves.len();
        match repr_of(core, field) {
            Repr::I32 => leaves.push(Repr::I32),
            Repr::I64 => leaves.push(Repr::I64),
            Repr::F64 => leaves.push(Repr::F64),
            // A nested record or tuple, held inline. Anything else is a reference, which has no
            // place in a value. An array element rejects every reference field (see
            // [`all_scalar`]).
            Repr::Ref => {
                if !allow_nested {
                    return None;
                }
                leaves.extend_from_slice(&nested(field)?);
            }
            Repr::Void => return None,
        }
        spans.push(FieldSpan {
            start,
            len: leaves.len() - start,
        });
    }
    if leaves.is_empty() {
        return None;
    }
    Some(Layout {
        name,
        leaves,
        fields: spans,
    })
}

/// Adds `ty` and every type argument reachable from it to `out`. Used where a value is stored in a
/// position that cannot box it (a cell's content, a boxed function signature, a call by the runtime, a
/// one-word resume channel), so that nothing nested inside it can be held by value either.
fn mark_subtree(core: &emela_core::Module, ty: TypeId, out: &mut FxHashSet<TypeId>) {
    let mut seen = FxHashSet::default();
    mark_subtree_in(core, ty, out, &mut seen);
}

/// [`mark_subtree`] with the types already visited. A type may already be excluded (a
/// function type whose value is taken, for example) while one of its parts is not: the walk must
/// still reach the parts, so it tracks its own visits rather than stopping at the exclusion set.
fn mark_subtree_in(
    core: &emela_core::Module,
    ty: TypeId,
    out: &mut FxHashSet<TypeId>,
    seen: &mut FxHashSet<TypeId>,
) {
    if !seen.insert(ty) {
        return;
    }
    out.insert(ty);
    match core.ty(ty) {
        Type::Tuple(ts) => {
            for &t in ts {
                mark_subtree_in(core, t, out, seen);
            }
        }
        Type::Enum(_, args) => {
            for &t in args {
                mark_subtree_in(core, t, out, seen);
            }
        }
        Type::Array(t) | Type::List(t) | Type::Cell(t) => mark_subtree_in(core, *t, out, seen),
        Type::Fn(f) => {
            for &t in &f.params {
                mark_subtree_in(core, t, out, seen);
            }
            mark_subtree_in(core, f.ret, out, seen);
        }
        Type::Set(s) => {
            for &t in &s.params {
                mark_subtree_in(core, t, out, seen);
            }
        }
        _ => {}
    }
}

/// Whether the wasm signature of `f` follows the layouts of its parameters and result.
///
/// The signature is flattened only when no other calling convention can see it: the function is
/// not exported, external, a const, a root the entry thunk calls, or an error's `show` function
/// (the descriptor calls it through the table). Otherwise its parameters and result keep the
/// boxed form, so the entry, the external hosts, the runtime and the table need no change.
///
/// A suspending function follows the same rule. Its wrapper, its state-machine body, its
/// trampoline and every call of its type use one signature derived from the layouts, so a direct
/// call, a closure and a `call_indirect` agree. The one exception is its result, which crosses the
/// runtime's resume channel as a single word: [`excluded`] keeps a result of more than one leaf
/// boxed. A suspension edge in a function that is not marked suspending is a bug the ordinary
/// emitter reports; it is kept boxed defensively.
///
/// A function used as a value is not excluded: an indirect call now uses the same layouts as a
/// direct call, so `call_indirect`, a handler operation and every direct call of the type agree.
/// A lifted closure's environment parameter stays one reference (its type is not a value).
fn flat_function(m: &Module, id: FnId, f: &Function, roots: &FxHashSet<FnId>) -> bool {
    let edge = f.stmts.iter().any(|(_, s)| {
        matches!(
            s,
            Stmt::Let {
                on_suspend: Some(_),
                ..
            }
        )
    });
    !f.exported
        && f.external.is_none()
        && !f.constant
        && !roots.contains(&id)
        && !m.error_shows.iter().any(|&(_, show)| show == id)
        && (f.suspends || !edge)
}

/// The number of scalar leaves of `ty`'s layout, ignoring how the module uses it.
///
/// Eligibility is a whole-module property, but the rules for the result of a suspending function
/// and of a call that may suspend need the shape of the type before the exclusion set is final. A
/// type with no layout is `None`.
fn candidate_leaves(core: &emela_core::Module, ty: TypeId) -> Option<usize> {
    let mut probe = Values {
        core,
        layouts: Vec::new(),
        of: FxHashMap::default(),
        excluded: FxHashSet::default(),
        mixed_excluded: FxHashSet::default(),
        building: FxHashSet::default(),
    };
    let index = probe.build(ty)?;
    Some(index.leaves.len())
}

/// The types of `m` that the converted slices cannot hold by value:
/// `(all_scalar_excluded, mixed_ref_excluded)`.
///
/// The first pass marks the positions that always need a reference. For mixed-ref tuples
/// (`mixed_ref_excluded`), every boxing boundary, heap container, suspending function, closure
/// target and indirect/operation call is also excluded so mixed-ref tuples are never boxed.
/// The loop repeats until both sets are stable.
fn excluded(m: &Module, roots: &[FnId]) -> (FxHashSet<TypeId>, FxHashSet<TypeId>) {
    let core = &m.core;
    let mut out = FxHashSet::default();
    let mut mixed = FxHashSet::default();
    let roots: FxHashSet<FnId> = roots.iter().copied().collect();
    let flat = |id: FnId| flat_function(m, id, &m.functions[id], &roots);

    // A cell stores its content as one word. It cannot box a value (the content is excluded with
    // the type it contains), so `Cell` keeps the boxed form. Mixed-ref tuples also stay boxed
    // whenever reachable from any array, list, enum type argument, or nested inside another tuple.
    for ty in core.types.iter() {
        match ty {
            Type::Cell(elem) => {
                mark_subtree(core, *elem, &mut out);
                mark_subtree(core, *elem, &mut mixed);
            }
            Type::Array(elem) | Type::List(elem) => {
                mark_subtree(core, *elem, &mut mixed);
            }
            Type::Tuple(elems) => {
                for &e in elems {
                    mixed.insert(e);
                }
            }
            Type::Enum(_, args) => {
                for &a in args {
                    mark_subtree(core, a, &mut mixed);
                }
            }
            _ => {}
        }
    }

    // A suspending operation may come back to its caller through the one-word resume channel, whether
    // or not an implementation in the module suspends, so its result follows the rule for the result
    // of a suspending function below. Effect operations never pass/return mixed-ref tuples.
    for (_, effect) in core.effects.iter() {
        for op in effect.ops.iter() {
            for &p in &op.params {
                mixed.insert(p);
            }
            mixed.insert(op.ret);
            if op.suspend && candidate_leaves(core, op.ret).is_some_and(|leaves| leaves > 1) {
                out.insert(op.ret);
            }
        }
    }

    for (id, f) in m.functions.iter() {
        let has_suspend_edge = f.stmts.iter().any(|(_, s)| {
            matches!(
                s,
                Stmt::Let {
                    on_suspend: Some(_),
                    ..
                }
            )
        });
        // A parameter or result of a function whose signature is not flattened is part of a
        // boxed wasm signature, and its call sites pass a reference. A signature that is
        // flattened keeps the layout of each parameter and the result (E1 step 3); a parameter
        // whose own type is excluded still crosses the flattened signature as a reference.
        if !flat(id) {
            for &p in &f.params {
                out.insert(f.vars[p].ty);
            }
            out.insert(f.ret);
        }
        // Mixed-ref tuples never appear in non-flat or suspending functions.
        if !flat(id) || f.suspends || has_suspend_edge {
            for (_, var) in f.vars.iter() {
                mixed.insert(var.ty);
            }
            mixed.insert(f.ret);
        }
        // The result of a suspending function is reported by its trampoline through the runtime's
        // one-word resume channel (`out_word`, then the next frame's `in_word`). A result of more
        // than one leaf cannot cross it, so the type stays boxed module-wide; a one-leaf result is
        // the same single word a scalar result is. A result without a layout is already boxed.
        if flat(id) && f.suspends && candidate_leaves(core, f.ret).is_some_and(|leaves| leaves > 1)
        {
            out.insert(f.ret);
        }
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
            // The value of a call that may suspend comes back through the same one-word channel.
            // The rules above cover the suspending functions and operations of the module. A call
            // through a function value is marked by the type of that value, and the module may
            // have no suspending function with its result.
            if let (Some(d), Some(_)) = (dst, on_suspend) {
                mixed.insert(f.vars[*d].ty);
                if candidate_leaves(core, f.vars[*d].ty).is_some_and(|leaves| leaves > 1) {
                    out.insert(f.vars[*d].ty);
                }
            }
            // A variable saved across a suspension is copied into consecutive frame slots, one per
            // scalar leaf (see `emit::suspend`), so its type may be held by value too.
            // A call returns its leaves when the callee's signature follows the layouts, so its
            // destination is buildable in place like a construction. A value read out of a box
            // (`Field`, `ListHead`, `EnvGet`, `Coerce`, an array element) is unboxed into locals
            // (E1 step 5). A construction whose destination has no layout stores each field in a
            // box (an `Agg` field is itself boxed). Everything else (a builtin, a runtime
            // operation, a fiber operation) needs one reference, so the type stays boxed.
            let call = matches!(value, Value::Call { .. });
            let direct = call
                || matches!(
                    value,
                    Value::Make { .. }
                        | Value::Tuple(_)
                        | Value::Field { .. }
                        | Value::TupleGet { .. }
                        | Value::ListHead(_)
                        | Value::EnvGet { .. }
                        | Value::Coerce(_)
                        | Value::Builtin {
                            op: Builtin::ArrayGetOr | Builtin::ArrayLoadUnchecked,
                            ..
                        }
                        // A unit constant bound to a record-typed variable is test scaffolding
                        // (the Core IR never produces one: `()` has no representation).
                        | Value::Const(Const::Unit)
                );
            if let (Some(d), false) = (dst, direct) {
                out.insert(f.vars[*d].ty);
            }
            // Mixed-ref tuples may only be constructed by `Tuple` or returned by a direct
            // non-suspending call to a flat function; every other `dst` stays boxed.
            let mixed_dst_ok = match value {
                Value::Tuple(_) => true,
                Value::Call {
                    callee: Callee::Direct(g),
                    suspends: false,
                    ..
                } if flat(*g) && !m.functions[*g].suspends => true,
                _ => false,
            };
            if let (Some(d), false) = (dst, mixed_dst_ok) {
                mixed.insert(f.vars[*d].ty);
            }
            // Operands that cross into a reference-shaped position.
            let mut mark = |o: &Operand| {
                if let Operand::Var(v) = o {
                    out.insert(f.vars[*v].ty);
                }
            };
            let mut mark_mixed = |o: &Operand| {
                if let Operand::Var(v) = o {
                    mixed.insert(f.vars[*v].ty);
                }
            };
            match value {
                // A primitive takes words and cannot read a value held in locals. A builtin takes
                // references or words and the runtime duplicates what it keeps.
                Value::Prim { args, .. } => {
                    for a in args {
                        mark(a);
                        mark_mixed(a);
                    }
                }
                // `Array.set` consumes the array and borrows the index and value; `Array.GetOr`
                // takes the array, the index and a default value of the element type. The emitter
                // boxes a value held in locals (E1 step 5) or copies its leaves, so the element
                // type may stay by value. Mixed-ref tuples are never boxed for builtins.
                Value::Builtin {
                    op: Builtin::ArraySet | Builtin::ArrayGetOr,
                    args,
                } => {
                    for a in &args[..2.min(args.len())] {
                        mark(a);
                    }
                    for a in args {
                        mark_mixed(a);
                    }
                }
                // The emitter boxes the value of `Array.fill`, so its type may stay by value.
                Value::Builtin {
                    op: Builtin::ArrayFill | Builtin::ArrayMapRange,
                    args,
                } => {
                    for a in args {
                        mark_mixed(a);
                    }
                }
                Value::Builtin { args, .. } => {
                    for a in args {
                        mark(a);
                        mark_mixed(a);
                    }
                }
                // The runtime calls the function value with one word as its result. Exclude the
                // whole function value, including its parameters and result.
                Value::Fiber { args, .. } | Value::Runtime { args, .. } => {
                    for a in args {
                        if let Operand::Var(v) = a {
                            mark_subtree(core, f.vars[*v].ty, &mut out);
                            mark_subtree(core, f.vars[*v].ty, &mut mixed);
                        }
                    }
                }
                // An operation with type parameters of its own (`start[A]` of Tasks) has one
                // implementation, which calls the function it is given as one that returns `Any`:
                // the signature of a boxed result, whatever `A` is. What the result contains may
                // stay by value.
                Value::Call {
                    callee: Callee::Op { effect, op, .. },
                    args,
                    ..
                } if core.effects[*effect].ops[*op].type_params > 0 => {
                    for a in args {
                        if let Operand::Var(v) = a {
                            let ty = f.vars[*v].ty;
                            out.insert(ty);
                            mixed.insert(ty);
                            if let Type::Fn(ft) = core.ty(ty) {
                                out.insert(ft.ret);
                                mixed.insert(ft.ret);
                            }
                        }
                    }
                }
                // A direct call uses the callee's layout-derived signature. An indirect or
                // operation call uses the layout of each parameter, exactly as the closure it
                // enters does. Mixed-ref tuples are only passed to direct non-suspending calls.
                Value::Call {
                    callee,
                    args,
                    suspends,
                    ..
                } => {
                    let flattened = matches!(callee, Callee::Direct(g) if flat(*g))
                        || matches!(callee, Callee::Indirect(_) | Callee::Op { .. });
                    if !flattened {
                        for a in args {
                            mark(a);
                        }
                    }
                    let mixed_direct = !suspends
                        && matches!(callee, Callee::Direct(g) if flat(*g) && !m.functions[*g].suspends);
                    if !mixed_direct {
                        for a in args {
                            mark_mixed(a);
                        }
                        if let Callee::Indirect(c) = callee {
                            mixed.insert(f.vars[*c].ty);
                            if let Type::Fn(ft) = core.ty(f.vars[*c].ty) {
                                for &p in &ft.params {
                                    mixed.insert(p);
                                }
                                mixed.insert(ft.ret);
                            }
                        }
                    }
                }
                // All-scalar values are boxed at these boundaries (E1 step 5); mixed-ref tuples
                // never cross them.
                Value::List { elems, tail } => {
                    for e in elems {
                        mark_mixed(e);
                    }
                    if let Some(t) = tail {
                        mark_mixed(t);
                    }
                }
                Value::MakeClosure { function, captures } => {
                    let target = &m.functions[*function];
                    for &p in &target.params {
                        mixed.insert(target.vars[p].ty);
                    }
                    mixed.insert(target.ret);
                    for &c in captures {
                        mixed.insert(f.vars[c].ty);
                    }
                }
                Value::FnRef(g) => {
                    let target = &m.functions[*g];
                    for &p in &target.params {
                        mixed.insert(target.vars[p].ty);
                    }
                    mixed.insert(target.ret);
                }
                Value::Coerce(v) => {
                    mixed.insert(f.vars[*v].ty);
                }
                Value::Make { args, .. } | Value::Tuple(args) => {
                    for a in args {
                        mark_mixed(a);
                    }
                }
                Value::Handler { ops, .. } => {
                    for &v in ops {
                        out.insert(f.vars[v].ty);
                        mixed.insert(f.vars[v].ty);
                    }
                }
                Value::IsError { error, .. } | Value::AsError { error, .. } => {
                    out.insert(f.vars[*error].ty);
                    mixed.insert(f.vars[*error].ty);
                }
                Value::ListIsEmpty(v) | Value::ListHead(v) | Value::ListTail(v) => {
                    out.insert(f.vars[*v].ty);
                    mixed.insert(f.vars[*v].ty);
                }
                Value::EvLookup { ev, .. } => {
                    out.insert(f.vars[*ev].ty);
                    mixed.insert(f.vars[*ev].ty);
                }
                Value::EvExtend { base, bindings } => {
                    if let Some(b) = base {
                        out.insert(f.vars[*b].ty);
                        mixed.insert(f.vars[*b].ty);
                    }
                    for &(_, v) in bindings {
                        out.insert(f.vars[v].ty);
                        mixed.insert(f.vars[v].ty);
                    }
                }
                Value::EnvGet { env, .. } => {
                    out.insert(f.vars[*env].ty);
                    mixed.insert(f.vars[*env].ty);
                }
                Value::Field { base, .. } | Value::Tag(base) => {
                    mixed.insert(f.vars[*base].ty);
                }
                Value::TupleGet { .. } | Value::Const(_) | Value::Closure(_) => {}
            }
        }
    }

    // A flattened call passes a parameter the boxed form when the layout of the parameter type
    // is not available; a call's argument has the parameter's type, so this only completes a
    // type the signature already keeps boxed. Repeat, because excluding it can make another
    // parameter unbuildable.
    mixed.extend(out.iter().copied());
    loop {
        let mut extra_out = FxHashSet::default();
        let mut extra_mixed = FxHashSet::default();
        let mut probe = Values {
            core,
            layouts: Vec::new(),
            of: FxHashMap::default(),
            excluded: out.clone(),
            mixed_excluded: mixed.clone(),
            building: FxHashSet::default(),
        };
        let repr_key = |probe: &mut Values<'_>, ty: TypeId| -> Vec<Repr> {
            match probe.layout(ty) {
                Some(i) => probe.layouts[i].leaves.clone(),
                None => {
                    let r = repr_of(core, ty);
                    if r == Repr::Void { Vec::new() } else { vec![r] }
                }
            }
        };
        let operand_key = |probe: &mut Values<'_>, f: &Function, o: &Operand| -> Vec<Repr> {
            match o {
                Operand::Var(v) => repr_key(probe, f.vars[*v].ty),
                Operand::Const(c) => {
                    let r = c.repr();
                    if r == Repr::Void { Vec::new() } else { vec![r] }
                }
            }
        };
        for (_, f) in m.functions.iter() {
            for (_, seq) in f.seqs.iter() {
                if let Term::Return(Some(Operand::Var(v))) = &seq.term {
                    let vt = f.vars[*v].ty;
                    if vt != f.ret && repr_key(&mut probe, vt) != repr_key(&mut probe, f.ret) {
                        extra_mixed.insert(vt);
                        extra_mixed.insert(f.ret);
                    }
                }
            }
            for (_, stmt) in f.stmts.iter() {
                if let Stmt::Loop { vars, inits, .. } = stmt {
                    for (init, &lv) in inits.iter().zip(vars) {
                        let lt = f.vars[lv].ty;
                        if operand_key(&mut probe, f, init) != repr_key(&mut probe, lt) {
                            extra_mixed.insert(lt);
                            if let Operand::Var(v) = init {
                                extra_mixed.insert(f.vars[*v].ty);
                            }
                        }
                    }
                    continue;
                }
                let Stmt::Let { dst, value, .. } = stmt else {
                    continue;
                };
                match value {
                    Value::Call {
                        callee: Callee::Direct(g),
                        args,
                        ..
                    } if flat(*g) => {
                        let callee = &m.functions[*g];
                        for (a, &p) in args.iter().zip(&callee.params) {
                            if let Operand::Var(v) = a {
                                let pt = callee.vars[p].ty;
                                let at = f.vars[*v].ty;
                                if probe.layout(pt).is_none() {
                                    extra_out.insert(at);
                                    extra_mixed.insert(at);
                                }
                                if probe.layout(at).is_none()
                                    || repr_key(&mut probe, at) != repr_key(&mut probe, pt)
                                {
                                    extra_mixed.insert(pt);
                                    extra_mixed.insert(at);
                                }
                            }
                        }
                        if let Some(d) = dst {
                            let dt = f.vars[*d].ty;
                            if probe.layout(callee.ret).is_none()
                                || probe.layout(dt).is_none()
                                || repr_key(&mut probe, dt) != repr_key(&mut probe, callee.ret)
                            {
                                extra_mixed.insert(dt);
                                extra_mixed.insert(callee.ret);
                            }
                        }
                    }
                    Value::Tuple(elems) => {
                        if let Some(d) = dst {
                            let dt = f.vars[*d].ty;
                            if let Some(idx) = probe.layout(dt)
                                && probe.layouts[idx].has_refs()
                            {
                                let expected_leaves = probe.layouts[idx].leaves.clone();
                                let mut pushed = Vec::new();
                                for a in elems {
                                    pushed.extend(operand_key(&mut probe, f, a));
                                }
                                if pushed != expected_leaves {
                                    extra_mixed.insert(dt);
                                }
                            }
                        }
                    }
                    Value::TupleGet { base, index } => {
                        if let Some(d) = dst {
                            let bt = f.vars[*base].ty;
                            if let Some(idx) = probe.layout(bt)
                                && probe.layouts[idx].has_refs()
                            {
                                let span = probe.layouts[idx].field(*index);
                                let field_leaves = probe.layouts[idx].leaves
                                    [span.start..span.start + span.len]
                                    .to_vec();
                                let dt = f.vars[*d].ty;
                                if repr_key(&mut probe, dt) != field_leaves {
                                    extra_mixed.insert(bt);
                                    extra_mixed.insert(dt);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        let before = (out.len(), mixed.len());
        out.extend(extra_out);
        mixed.extend(extra_mixed);
        mixed.extend(out.iter().copied());
        if (out.len(), mixed.len()) == before {
            break;
        }
    }
    (out, mixed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use emela_core::{EffectDef, EnumDef, OpDef, VariantDef};
    use emela_lir::{Const, FnBuilder, Term, Value};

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
        Values::new(m, &[])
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
        assert_eq!(l.name, "Body");
        assert_eq!(l.leaves, [Repr::F64, Repr::F64, Repr::F64]);
        assert_eq!(l.slots(), 3);
        assert_eq!(l.field(2), FieldSpan { start: 2, len: 1 });
    }

    #[test]
    fn a_32_bit_field_is_its_own_leaf() {
        // Unlike C, the padding after an `Int` is not a leaf: a wasm local has its own type.
        let (values, types) = values_with(|core| {
            vec![record(
                core,
                "Mixed",
                vec![("n", TypeId::INT), ("f", TypeId::FLOAT)],
            )]
        });
        let l = values.get(values.index(types[0]).expect("a value"));
        assert_eq!(l.leaves, [Repr::I32, Repr::F64]);
        assert_eq!(l.slots(), 2);
        assert_eq!(l.field(0), FieldSpan { start: 0, len: 1 });
        assert_eq!(l.field(1), FieldSpan { start: 1, len: 1 });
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
        assert_eq!(
            l.leaves,
            [Repr::I32, Repr::I32, Repr::I32, Repr::I32, Repr::I32]
        );
        assert_eq!(l.slots(), 5, "two two-leaf points and one Int");
        assert_eq!(l.field(0), FieldSpan { start: 0, len: 2 });
        assert_eq!(l.field(1), FieldSpan { start: 2, len: 2 });
        assert_eq!(l.field(2), FieldSpan { start: 4, len: 1 });
    }

    #[test]
    fn a_tuple_is_held_by_value() {
        let (values, types) =
            values_with(|core| vec![core.tuple(vec![TypeId::INT, TypeId::FLOAT])]);
        let l = values.get(values.index(types[0]).expect("a value"));
        assert_eq!(l.name, "tuple");
        assert_eq!(l.leaves, [Repr::I32, Repr::F64]);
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
                    op: emela_core::Builtin::CellNew,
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

    #[test]
    fn a_value_in_a_list_is_held_by_value() {
        // A list cell's head is boxed at the boundary, so the record is still a value (E1
        // step 5).
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let list = core.types.list(rec);
        let values = values_of(core, |b| {
            let p = b.assign("p", rec, Value::Const(Const::Unit));
            b.assign(
                "xs",
                list,
                Value::List {
                    elems: vec![Operand::Var(p)],
                    tail: None,
                },
            );
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_value_in_an_enum_payload_is_held_by_value() {
        // A field of a boxed enum is boxed; a read of it into a value is unboxed.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let def = EnumDef {
            name: "Maybe".to_owned(),
            params: 0,
            variants: vec![
                VariantDef::positional("Some", vec![rec]),
                VariantDef::unit("None"),
            ],
            error: false,
            external: false,
        };
        let id = core.add_enum(def);
        let maybe = core.types.enum_type(id, vec![]);
        let values = values_of(core, |b| {
            let p = b.assign("p", rec, Value::Const(Const::Unit));
            let m = b.assign(
                "m",
                maybe,
                Value::Make {
                    ctor: emela_core::CtorRef {
                        enum_id: id,
                        variant: 0,
                    },
                    args: vec![Operand::Var(p)],
                },
            );
            b.assign(
                "q",
                rec,
                Value::Field {
                    base: m,
                    ctor: emela_core::CtorRef {
                        enum_id: id,
                        variant: 0,
                    },
                    index: 0,
                },
            );
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_value_captured_by_a_closure_is_held_by_value() {
        // A capture is a closure slot; the capture is boxed at construction and unboxed by
        // `env_get` (E1 step 5).
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let fty = core.fn_type(Vec::new(), TypeId::INT);
        let mut m = Module::new(core);
        let mut g = FnBuilder::new(&m.core, "g");
        g.term(Term::Return(None));
        let g = m.add(g.finish());
        let mut f = FnBuilder::new(&m.core, "f");
        let p = f.assign("p", rec, Value::Const(Const::Unit));
        f.assign(
            "c",
            fty,
            Value::MakeClosure {
                function: g,
                captures: vec![p],
            },
        );
        f.term(Term::Return(None));
        m.add(f.finish());
        let m: &'static Module = Box::leak(Box::new(m));
        let values = Values::new(m, &[]);
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_value_crossing_any_is_held_by_value() {
        // `Any` boxes the value into a one-slot reference; a conversion back unboxes it (E1
        // step 5).
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let values = values_of(core, |b| {
            let p = b.assign("p", rec, Value::Const(Const::Unit));
            b.assign("a", TypeId::ANY, Value::Coerce(p));
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_value_round_trips_through_any_in_the_emitter() {
        // A value boxed for `Any` and unboxed back: the emitter's `Coerce` path in both
        // directions (E1 step 5). The source language has no value of `Any`, so this exercises
        // the lowering with a hand-built module.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let ctor = emela_core::CtorRef {
            enum_id: match core.ty(rec) {
                Type::Enum(id, _) => *id,
                _ => unreachable!(),
            },
            variant: 0,
        };
        let mut m = Module::new(core);
        let mut f = FnBuilder::new(&m.core, "main");
        let p = f.assign(
            "p",
            rec,
            Value::Make {
                ctor,
                args: vec![Operand::Const(Const::Int(3))],
            },
        );
        let a = f.assign("a", TypeId::ANY, Value::Coerce(p));
        let q = f.assign("q", rec, Value::Coerce(a));
        f.assign(
            "n",
            TypeId::INT,
            Value::Field {
                base: q,
                ctor,
                index: 0,
            },
        );
        f.term(Term::Return(None));
        let main = m.add(f.finish());
        emela_lir::to_heap_with_options(&mut m, false, emela_lir::opt::Options::default());
        if let Err(errors) = emela_lir::verify(&m) {
            panic!("{errors:?}");
        }
        let out = crate::emit::emit(
            &m,
            &crate::emit::Run::Main(Some(main)),
            &[],
            crate::WasmOptions {
                values: true,
                ..crate::WasmOptions::default()
            },
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
        wasmparser::validate(&out.module).expect("the module is valid");
        let boxed = crate::emit::emit(
            &m,
            &crate::emit::Run::Main(Some(main)),
            &[],
            crate::WasmOptions::boxed(),
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
        wasmparser::validate(&boxed.module).expect("the boxed module is valid");
        assert_ne!(
            out.module, boxed.module,
            "the value must cross `Any` as a box of its leaves"
        );
    }

    #[test]
    fn a_value_in_an_array_is_held_by_value() {
        // An array element is boxed per element until E2's inline form (E1 step 5).
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let array = core.types.intern(Type::Array(rec));
        let values = values_of(core, |b| {
            b.assign("p", rec, Value::Const(Const::Unit));
            b.assign("xs", array, Value::Const(Const::Unit));
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_value_mapped_into_an_array_is_held_by_value() {
        // The `map_range` loop boxes the leaves the closure returns.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let array = core.types.intern(Type::Array(rec));
        let values = values_of(core, |b| {
            let c = b.assign("c", TypeId::ANY, Value::Const(Const::Unit));
            b.assign("p", rec, Value::Const(Const::Unit));
            b.assign(
                "xs",
                array,
                Value::Builtin {
                    op: emela_core::Builtin::ArrayMapRange,
                    args: vec![
                        Operand::Const(Const::Int(0)),
                        Operand::Const(Const::Int(3)),
                        Operand::Var(c),
                    ],
                },
            );
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_direct_function_result_is_held_by_value() {
        // The function's value is never taken, so its wasm signature is flattened and the
        // result is a span (E1 step 3).
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let values = values_of(core, |b| {
            b.set_ret(rec);
            b.assign("p", rec, Value::Const(Const::Unit));
        });
        assert_eq!(
            values.get(values.index(rec).expect("a value")).leaves,
            [Repr::I32]
        );
    }

    #[test]
    fn a_direct_function_parameter_is_held_by_value() {
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let values = values_of(core, |b| {
            b.param("p", rec);
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn an_argument_of_a_direct_call_is_held_by_value() {
        // The record crosses the flattened signature as its leaf, not as a reference.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let mut m = Module::new(core);
        let mut g = FnBuilder::new(&m.core, "g");
        g.param("p", rec);
        g.term(Term::Return(None));
        let g = m.add(g.finish());
        let mut f = FnBuilder::new(&m.core, "f");
        let p = f.assign("p", rec, Value::Const(Const::Unit));
        f.let_(
            None,
            Value::Call {
                callee: Callee::Direct(g),
                args: vec![Operand::Var(p)],
                suspends: false,
                on_fail: None,
            },
        );
        f.term(Term::Return(None));
        m.add(f.finish());
        let m: &'static Module = Box::leak(Box::new(m));
        let values = Values::new(m, &[]);
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_function_whose_value_is_taken_keeps_the_value_abi() {
        // A `MakeClosure` target is entered by `call_indirect`, which now uses the same layouts
        // as a direct call: the function type does not box the record.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let fty = core.fn_type(vec![rec], TypeId::UNIT);
        let mut m = Module::new(core);
        let mut g = FnBuilder::new(&m.core, "g");
        g.param("p", rec);
        g.term(Term::Return(None));
        let g = m.add(g.finish());
        let mut f = FnBuilder::new(&m.core, "f");
        f.assign(
            "c",
            fty,
            Value::MakeClosure {
                function: g,
                captures: Vec::new(),
            },
        );
        f.term(Term::Return(None));
        m.add(f.finish());
        let m: &'static Module = Box::leak(Box::new(m));
        let values = Values::new(m, &[]);
        assert_eq!(
            values.get(values.index(rec).expect("a value")).leaves,
            [Repr::I32]
        );
    }

    #[test]
    fn an_indirect_call_parameter_is_held_by_value() {
        // The closure takes the record, so both the closure's signature and the call's type are
        // its leaf.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let fty = core.fn_type(vec![rec], TypeId::UNIT);
        let mut m = Module::new(core);
        let mut g = FnBuilder::new(&m.core, "g");
        g.param("p", rec);
        g.term(Term::Return(None));
        let g = m.add(g.finish());
        let mut f = FnBuilder::new(&m.core, "f");
        let c = f.assign(
            "c",
            fty,
            Value::MakeClosure {
                function: g,
                captures: Vec::new(),
            },
        );
        let p = f.assign("p", rec, Value::Const(Const::Unit));
        f.let_(
            None,
            Value::Call {
                callee: Callee::Indirect(c),
                args: vec![Operand::Var(p)],
                suspends: false,
                on_fail: None,
            },
        );
        f.term(Term::Return(None));
        m.add(f.finish());
        let m: &'static Module = Box::leak(Box::new(m));
        let values = Values::new(m, &[]);
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_suspending_function_parameter_is_held_by_value() {
        // The wrapper, the state-machine body, the trampoline and every call of the type use one
        // signature derived from the layout, so the parameter flattens.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let values = values_of(core, |b| {
            b.set_suspends();
            b.param("p", rec);
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_one_leaf_suspending_result_is_held_by_value() {
        // The resume channel carries one word, which a one-leaf result is.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Meter", vec![("v", TypeId::INT)]);
        let values = values_of(core, |b| {
            b.set_suspends();
            b.set_ret(rec);
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_multi_leaf_suspending_result_keeps_the_box() {
        // The trampoline reports the result through the runtime's one-word resume channel.
        let mut core = emela_core::Module::new();
        let rec = record(
            &mut core,
            "Pair",
            vec![("a", TypeId::INT), ("b", TypeId::INT)],
        );
        let values = values_of(core, |b| {
            b.set_suspends();
            b.set_ret(rec);
        });
        assert_eq!(values.index(rec), None);
    }

    #[test]
    fn a_multi_leaf_suspending_operation_result_keeps_the_box() {
        // The one-word resume channel carries it, whether or not an implementation suspends.
        let mut core = emela_core::Module::new();
        let rec = record(
            &mut core,
            "Point",
            vec![("x", TypeId::INT), ("y", TypeId::INT)],
        );
        let mut op = emela_core::OpDef::new("tick", Vec::new(), rec);
        op.suspend = true;
        core.add_effect(emela_core::EffectDef {
            name: "Tick".to_owned(),
            decl: "Tick".to_owned(),
            args: Vec::new(),
            ops: vec![op],
            label_of: None,
            display: None,
        });
        let values = values_of(core, |b| {
            b.assign("p", rec, Value::Const(Const::Unit));
        });
        assert_eq!(values.index(rec), None);
    }

    #[test]
    fn an_exported_function_keeps_the_box() {
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let values = values_of(core, |b| {
            b.set_exported();
            b.param("p", rec);
        });
        assert_eq!(values.index(rec), None);
    }

    #[test]
    fn a_const_function_keeps_the_box() {
        // The const wrapper stores its result in one word of a static cell.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let values = values_of(core, |b| {
            b.set_constant();
            b.set_ret(rec);
            b.assign("p", rec, Value::Const(Const::Unit));
        });
        assert_eq!(values.index(rec), None);
    }

    // ---- the pure all-scalar predicate used for inline array elements (E2) ----

    #[test]
    fn an_all_scalar_record_has_an_array_layout() {
        let mut core = emela_core::Module::new();
        let rec = record(
            &mut core,
            "Point",
            vec![("x", TypeId::INT), ("y", TypeId::INT)],
        );
        let l = all_scalar(&core, rec).expect("an all-scalar record");
        assert_eq!(l.leaves, [Repr::I32, Repr::I32]);
        assert_eq!(l.slots(), 2);
    }

    #[test]
    fn an_all_scalar_tuple_has_an_array_layout() {
        let mut core = emela_core::Module::new();
        let t = core.tuple(vec![TypeId::INT64, TypeId::FLOAT]);
        let l = all_scalar(&core, t).expect("an all-scalar tuple");
        assert_eq!(l.leaves, [Repr::I64, Repr::F64]);
    }

    #[test]
    fn a_scalar_is_not_an_inline_element() {
        // A scalar array keeps its one-word element (stride 1); only a record or tuple has an
        // inline layout.
        let core = emela_core::Module::new();
        assert!(all_scalar(&core, TypeId::INT).is_none());
        assert!(all_scalar(&core, TypeId::FLOAT).is_none());
    }

    #[test]
    fn a_reference_field_has_no_array_layout() {
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Named", vec![("name", TypeId::STRING)]);
        assert!(all_scalar(&core, rec).is_none());
    }

    #[test]
    fn an_empty_record_has_no_array_layout() {
        let mut core = emela_core::Module::new();
        let def = EnumDef {
            name: "Empty".to_owned(),
            params: 0,
            variants: vec![VariantDef::unit("Empty")],
            error: false,
            external: false,
        };
        let id = core.add_enum(def);
        let ty = core.types.enum_type(id, vec![]);
        assert!(all_scalar(&core, ty).is_none());
    }

    #[test]
    fn a_multi_variant_enum_has_no_array_layout() {
        let mut core = emela_core::Module::new();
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
        let ty = core.types.enum_type(id, vec![]);
        assert!(all_scalar(&core, ty).is_none());
    }

    #[test]
    fn a_nested_record_has_no_inline_array_layout_yet() {
        // An inline array element has no per-field reference map, so it holds only scalar leaves.
        // A nested record is still boxed (E1 step 5) and a wider element layout is E2 step 3.
        let mut core = emela_core::Module::new();
        let inner = record(
            &mut core,
            "Point",
            vec![("x", TypeId::INT), ("y", TypeId::INT)],
        );
        let outer = record(&mut core, "Line", vec![("a", inner), ("b", inner)]);
        assert!(all_scalar(&core, outer).is_none());
    }

    #[test]
    fn a_type_used_as_a_parameter_still_has_an_array_layout() {
        // The array predicate is pure: it does not inherit the exclusion of a function whose
        // signature is not flattened, so an array of the type can still store it inline.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        assert_eq!(all_scalar(&core, rec).expect("a pure layout").slots(), 1);
        let values = values_of(core, |b| {
            b.set_exported();
            b.param("p", rec);
        });
        assert_eq!(
            values.index(rec),
            None,
            "the signature of an exported function keeps it boxed"
        );
    }

    // ---- never-boxed mixed-ref tuples ----

    #[test]
    fn a_never_boxed_mixed_ref_tuple_is_held_by_value() {
        let mut core = emela_core::Module::new();
        let tup = core.tuple(vec![TypeId::STRING, TypeId::INT]);
        let mut m = Module::new(core);
        let mut g = FnBuilder::new(&m.core, "make_pair");
        let s = g.param("s", TypeId::STRING);
        let n = g.param("n", TypeId::INT);
        g.set_ret(tup);
        let t = g.assign(
            "t",
            tup,
            Value::Tuple(vec![Operand::Var(s), Operand::Var(n)]),
        );
        g.term(Term::Return(Some(Operand::Var(t))));
        let g = m.add(g.finish());
        let mut f = FnBuilder::new(&m.core, "caller");
        let s = f.param("s", TypeId::STRING);
        let pair = f.assign(
            "pair",
            tup,
            Value::Call {
                callee: Callee::Direct(g),
                args: vec![Operand::Var(s), Operand::Const(Const::Int(1))],
                suspends: false,
                on_fail: None,
            },
        );
        f.assign(
            "first",
            TypeId::STRING,
            Value::TupleGet {
                base: pair,
                index: 0,
            },
        );
        f.term(Term::Return(None));
        m.add(f.finish());
        let m: &'static Module = Box::leak(Box::new(m));
        let values = Values::new(m, &[]);
        let l = values.get(values.index(tup).expect("never-boxed mixed-ref tuple"));
        assert_eq!(l.leaves, [Repr::Ref, Repr::I32]);
        assert!(l.has_refs());
    }

    #[test]
    fn a_mixed_ref_tuple_in_a_list_keeps_the_box() {
        let mut core = emela_core::Module::new();
        let tup = core.tuple(vec![TypeId::STRING, TypeId::INT]);
        let list = core.types.list(tup);
        let values = values_of(core, |b| {
            let s = b.param("s", TypeId::STRING);
            let t = b.assign(
                "t",
                tup,
                Value::Tuple(vec![Operand::Var(s), Operand::Const(Const::Int(1))]),
            );
            b.assign(
                "xs",
                list,
                Value::List {
                    elems: vec![Operand::Var(t)],
                    tail: None,
                },
            );
        });
        assert_eq!(values.index(tup), None);
    }

    #[test]
    fn a_mixed_ref_tuple_with_more_than_four_leaves_keeps_the_box() {
        let mut core = emela_core::Module::new();
        let tup = core.tuple(vec![
            TypeId::STRING,
            TypeId::INT,
            TypeId::INT,
            TypeId::INT,
            TypeId::INT,
        ]);
        let values = values_of(core, |b| {
            let s = b.param("s", TypeId::STRING);
            b.assign(
                "t",
                tup,
                Value::Tuple(vec![
                    Operand::Var(s),
                    Operand::Const(Const::Int(1)),
                    Operand::Const(Const::Int(2)),
                    Operand::Const(Const::Int(3)),
                    Operand::Const(Const::Int(4)),
                ]),
            );
        });
        assert_eq!(values.index(tup), None);
    }

    #[test]
    fn a_mixed_ref_tuple_in_a_closure_keeps_the_box() {
        let mut core = emela_core::Module::new();
        let tup = core.tuple(vec![TypeId::STRING, TypeId::INT]);
        let fty = core.fn_type(vec![TypeId::STRING], tup);
        let mut m = Module::new(core);
        let mut g = FnBuilder::new(&m.core, "g");
        let s = g.param("s", TypeId::STRING);
        g.set_ret(tup);
        let t = g.assign(
            "t",
            tup,
            Value::Tuple(vec![Operand::Var(s), Operand::Const(Const::Int(1))]),
        );
        g.term(Term::Return(Some(Operand::Var(t))));
        let g = m.add(g.finish());
        let mut f = FnBuilder::new(&m.core, "f");
        f.assign(
            "c",
            fty,
            Value::MakeClosure {
                function: g,
                captures: Vec::new(),
            },
        );
        f.term(Term::Return(None));
        m.add(f.finish());
        let m: &'static Module = Box::leak(Box::new(m));
        let values = Values::new(m, &[]);
        assert_eq!(values.index(tup), None);
    }

    #[test]
    fn a_mixed_ref_tuple_in_a_suspending_function_keeps_the_box() {
        let mut core = emela_core::Module::new();
        let tup = core.tuple(vec![TypeId::STRING, TypeId::INT]);
        let values = values_of(core, |b| {
            b.set_suspends();
            let s = b.param("s", TypeId::STRING);
            b.assign(
                "t",
                tup,
                Value::Tuple(vec![Operand::Var(s), Operand::Const(Const::Int(1))]),
            );
        });
        assert_eq!(values.index(tup), None);
    }
}
