//! Records and tuples that the WASM backend holds by value in WASM locals (E1, steps 1–5).
//!
//! Eligibility and the leaf layout are shared with the C backend in
//! `emela_lir::analysis::values` ([`Options::wasm`](emela_lir::analysis::values::Options::wasm)).
//! A record (`type Point(x: Int, y: Int)`, an enum with exactly one variant) or a tuple whose
//! leaves are all `i32`, `i64` or `f64` has a layout whose leaves are a **span of WASM locals**:
//! one local per scalar leaf of the layout, in field order. A nested record or tuple expands in
//! place, so the leaves are the slots a box of the value would have (`8` bytes each). The WASM
//! Heap IR is unchanged: these values still have [`Repr::Ref`](emela_lir::Repr::Ref) there; only
//! the emitter's local layout differs.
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
//! # The call ABI and exclusions
//!
//! Every call of a function type uses one signature. A function whose WASM signature no other
//! calling convention sees (not exported, external, a const, the entry, an error `show` function)
//! follows the layouts: an `Agg` parameter is its leaves, and an `Agg` result is zero or several
//! WASM results. A suspending function follows the same rule; only a multi-leaf result that
//! crosses the runtime's one-word resume channel stays boxed. See
//! [`emela_lir::analysis::values`] for the whole-module exclusion rules.
//!
//! # The layout
//!
//! Unlike C, padding after a 32-bit field is not a leaf: every WASM local has its own type, so
//! `Mixed(n: Int, f: Float)` is two locals (`i32`, `f64`) rather than a padded struct. The number
//! of leaves is still the number of 8-byte slots a box of the value has, which is what the escape
//! boundaries store (E1 step 5).

use emela_core::{Type, TypeId};
pub(crate) use emela_lir::analysis::values::Layout;
use emela_lir::analysis::values::{FieldSpan, Options, Values as SharedValues};
use emela_lir::{Callee, FnId, Function, Module, Operand, Repr, Stmt, Term, Value, repr_of};
use rustc_hash::{FxHashMap, FxHashSet};

/// Maximum number of flattened wasm locals allowed for a never-boxed mixed-ref tuple.
const MAX_MIXED_LEAVES: usize = 4;

/// The types of a module that can be held by value, with their layouts.
#[derive(Debug)]
pub(crate) struct Values<'m> {
    core: &'m emela_core::Module,
    layouts: Vec<Layout>,
    /// The layout of each type that was asked for (`None`: held as it was).
    of: FxHashMap<TypeId, Option<usize>>,
}

impl<'m> Values<'m> {
    /// The layouts of `m`, for the types the whole module uses in a way the emitter converts.
    ///
    /// `roots` are the functions the entry calls directly before any IR body (the monomorphized
    /// `main`, or the test functions): their signatures are not flattened, because the entry
    /// thunk calls them with the boxed form.
    pub(crate) fn new(m: &'m Module, roots: &[FnId]) -> Values<'m> {
        // Phase 1: build all-scalar layouts via the shared Layer 6 `emela_lir::analysis::values`.
        let shared = SharedValues::new(m, Options::wasm(roots));
        let scalar_layouts = shared.layouts().to_vec();
        let scalar_of: FxHashMap<TypeId, usize> = shared.assigned().collect();

        // Phase 2: extend with never-boxed mixed-ref tuples (`has_refs() == true`).
        let mixed_excluded =
            mixed_excluded(m, roots, shared.excluded(), &scalar_layouts, &scalar_of);
        let mut values = Values {
            core: &m.core,
            layouts: scalar_layouts,
            of: scalar_of.into_iter().map(|(k, v)| (k, Some(v))).collect(),
        };
        for (_, f) in m.functions.iter() {
            for (_, var) in f.vars.iter() {
                values.try_mixed_tuple(var.ty, &mixed_excluded);
            }
            values.try_mixed_tuple(f.ret, &mixed_excluded);
            for &ty in f.results.iter().flatten() {
                values.try_mixed_tuple(ty, &mixed_excluded);
            }
        }
        values
    }

    /// No layouts: every value keeps its boxed representation.
    pub(crate) fn none(m: &'m Module) -> Values<'m> {
        Values {
            core: &m.core,
            layouts: Vec::new(),
            of: FxHashMap::default(),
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

    /// Tries to assign a never-boxed mixed-ref tuple layout to `ty` if not already laid out and
    /// not in `mixed_excluded`.
    fn try_mixed_tuple(&mut self, ty: TypeId, mixed_excluded: &FxHashSet<TypeId>) -> Option<usize> {
        if let Some(&known) = self.of.get(&ty) {
            return known;
        }
        let layout = if !mixed_excluded.contains(&ty) {
            self.build_mixed_tuple(ty)
        } else {
            None
        };
        let index = layout.map(|l| {
            self.layouts.push(l);
            self.layouts.len() - 1
        });
        self.of.insert(ty, index);
        index
    }

    /// A never-boxed mixed-ref tuple layout: `1..=MAX_MIXED_LEAVES` leaves with at least one
    /// `Repr::Ref` leaf. Each field is a scalar, a nested all-scalar value, or a single `Ref`.
    fn build_mixed_tuple(&self, ty: TypeId) -> Option<Layout> {
        let Type::Tuple(elems) = self.core.ty(ty) else {
            return None;
        };
        if elems.is_empty() {
            return None;
        }
        let mut leaves = Vec::new();
        let mut spans = Vec::new();
        let mut nested = false;
        for &field in elems {
            let start = leaves.len();
            match repr_of(self.core, field) {
                Repr::I32 => leaves.push(Repr::I32),
                Repr::I64 => leaves.push(Repr::I64),
                Repr::F64 => leaves.push(Repr::F64),
                Repr::Ref => match self.of.get(&field).copied().flatten() {
                    Some(index) if !self.layouts[index].has_refs() => {
                        nested = true;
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
        let size = 8 * leaves.len();
        Some(Layout {
            name: "tuple".to_owned(),
            leaves,
            fields: spans,
            size,
            tag: 0,
            nested,
        })
    }
}

/// Adds `ty` and every type argument reachable from it to `out`.
fn mark_subtree(core: &emela_core::Module, ty: TypeId, out: &mut FxHashSet<TypeId>) {
    let mut seen = FxHashSet::default();
    mark_subtree_in(core, ty, out, &mut seen);
}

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

/// Computes the exclusion set for never-boxed mixed-ref tuples, starting from the shared
/// all-scalar exclusion set and iterating to a fixed point over direct calls and tuple ops.
fn mixed_excluded(
    m: &Module,
    roots: &[FnId],
    scalar_excluded: &FxHashSet<TypeId>,
    scalar_layouts: &[Layout],
    scalar_of: &FxHashMap<TypeId, usize>,
) -> FxHashSet<TypeId> {
    let core = &m.core;
    let mut mixed = scalar_excluded.clone();
    let roots: FxHashSet<FnId> = roots.iter().copied().collect();
    let flat = |id: FnId| flat_function(m, id, &m.functions[id], &roots);

    for ty in core.types.iter() {
        match ty {
            Type::Cell(elem) | Type::Array(elem) | Type::List(elem) => {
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

    for (_, effect) in core.effects.iter() {
        for op in effect.ops.iter() {
            for &p in &op.params {
                mixed.insert(p);
            }
            mixed.insert(op.ret);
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
        if !flat(id) || f.suspends || has_suspend_edge {
            for (_, var) in f.vars.iter() {
                mixed.insert(var.ty);
            }
            mixed.insert(f.ret);
            mixed.extend(f.results.iter().flatten());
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
            if let (Some(d), Some(_)) = (dst, on_suspend) {
                mixed.insert(f.vars[*d].ty);
            }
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
            let mut mark_mixed = |o: &Operand| {
                if let Operand::Var(v) = o {
                    mixed.insert(f.vars[*v].ty);
                }
            };
            match value {
                Value::Prim { args, .. } | Value::Builtin { args, .. } => {
                    for a in args {
                        mark_mixed(a);
                    }
                }
                Value::Fiber { args, .. } | Value::Runtime { args, .. } => {
                    for a in args {
                        if let Operand::Var(v) = a {
                            mark_subtree(core, f.vars[*v].ty, &mut mixed);
                        }
                    }
                }
                Value::Call {
                    callee: Callee::Op { effect, op, .. },
                    args,
                    ..
                } if core.effects[*effect].ops[*op].type_params > 0 => {
                    for a in args {
                        if let Operand::Var(v) = a {
                            let ty = f.vars[*v].ty;
                            mixed.insert(ty);
                            if let Type::Fn(ft) = core.ty(ty) {
                                mixed.insert(ft.ret);
                            }
                        }
                    }
                }
                Value::Call {
                    callee,
                    args,
                    suspends,
                    ..
                } => {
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
                        mixed.insert(f.vars[v].ty);
                    }
                }
                Value::IsError { error, .. } | Value::AsError { error, .. } => {
                    mixed.insert(f.vars[*error].ty);
                }
                Value::ListIsEmpty(v) | Value::ListHead(v) | Value::ListTail(v) => {
                    mixed.insert(f.vars[*v].ty);
                }
                Value::EvLookup { ev, .. } => {
                    mixed.insert(f.vars[*ev].ty);
                }
                Value::EvExtend { base, bindings } => {
                    if let Some(b) = base {
                        mixed.insert(f.vars[*b].ty);
                    }
                    for &(_, v) in bindings {
                        mixed.insert(f.vars[v].ty);
                    }
                }
                Value::EnvGet { env, .. } => {
                    mixed.insert(f.vars[*env].ty);
                }
                Value::Field { base, .. } | Value::Tag(base) => {
                    mixed.insert(f.vars[*base].ty);
                }
                Value::TupleGet { .. } | Value::Const(_) | Value::Closure(_) => {}
            }
        }
    }

    loop {
        let mut extra_mixed = FxHashSet::default();
        let mut probe = Values {
            core,
            layouts: scalar_layouts.to_vec(),
            of: scalar_of.iter().map(|(&k, &v)| (k, Some(v))).collect(),
        };
        let repr_key = |probe: &mut Values<'_>, ty: TypeId| -> Vec<Repr> {
            match probe.try_mixed_tuple(ty, &mixed) {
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
                let Term::Return(vs) = &seq.term else {
                    continue;
                };
                let results = f.results.as_deref().unwrap_or(std::slice::from_ref(&f.ret));
                for (o, &rt) in vs.iter().zip(results) {
                    if operand_key(&mut probe, f, o) != repr_key(&mut probe, rt) {
                        extra_mixed.insert(rt);
                        if let Operand::Var(v) = o {
                            extra_mixed.insert(f.vars[*v].ty);
                        }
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
                let Stmt::Let {
                    dst, dsts, value, ..
                } = stmt
                else {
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
                                if probe.try_mixed_tuple(pt, &mixed).is_none()
                                    || probe.try_mixed_tuple(at, &mixed).is_none()
                                    || repr_key(&mut probe, at) != repr_key(&mut probe, pt)
                                {
                                    extra_mixed.insert(pt);
                                    extra_mixed.insert(at);
                                }
                            }
                        }
                        if let Some(d) = dst {
                            let dt = f.vars[*d].ty;
                            if probe.try_mixed_tuple(callee.ret, &mixed).is_none()
                                || probe.try_mixed_tuple(dt, &mixed).is_none()
                                || repr_key(&mut probe, dt) != repr_key(&mut probe, callee.ret)
                            {
                                extra_mixed.insert(dt);
                                extra_mixed.insert(callee.ret);
                            }
                        }
                        for (&d, &rt) in dsts.iter().zip(callee.results.iter().flatten()) {
                            let dt = f.vars[d].ty;
                            if repr_key(&mut probe, dt) != repr_key(&mut probe, rt) {
                                extra_mixed.insert(dt);
                                extra_mixed.insert(rt);
                            }
                        }
                    }
                    Value::Tuple(elems) => {
                        if let Some(d) = dst {
                            let dt = f.vars[*d].ty;
                            if let Some(idx) = probe.try_mixed_tuple(dt, &mixed)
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
                            if let Some(idx) = probe.try_mixed_tuple(bt, &mixed)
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
        let before = mixed.len();
        mixed.extend(extra_mixed);
        if mixed.len() == before {
            break;
        }
    }
    mixed
}

#[cfg(test)]
mod tests {
    use super::*;
    use emela_core::{EffectDef, EnumDef, OpDef, Type, VariantDef};
    use emela_lir::analysis::values::{FieldSpan, all_scalar};
    use emela_lir::{Callee, Const, FnBuilder, Operand, Repr, Term, Value};

    /// The layouts of a module with one function, whose body `build` writes. The module is
    /// leaked, so that the layouts can borrow it for the length of a test.
    fn values_of(
        core: emela_core::Module,
        build: impl FnOnce(&mut FnBuilder<'_>),
    ) -> Values<'static> {
        let mut m = Module::new(core);
        let mut b = FnBuilder::new(&m.core, "f");
        build(&mut b);
        b.term(Term::Return(vec![]));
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
        g.term(Term::Return(vec![]));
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
        f.term(Term::Return(vec![]));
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
        f.term(Term::Return(vec![]));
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
        g.term(Term::Return(vec![]));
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
        f.term(Term::Return(vec![]));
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
        g.term(Term::Return(vec![]));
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
        f.term(Term::Return(vec![]));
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
        g.term(Term::Return(vec![]));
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
        f.term(Term::Return(vec![]));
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
    fn a_nested_record_expands_into_the_inline_array_layout() {
        // A nested record of scalar fields expands in place: it has no reference leaf, so the
        // array element is still a flat span of 8-byte scalar slots when the record is held by
        // value.
        let mut core = emela_core::Module::new();
        let inner = record(
            &mut core,
            "Point",
            vec![("x", TypeId::INT), ("y", TypeId::INT)],
        );
        let outer = record(&mut core, "Line", vec![("a", inner), ("b", inner)]);
        let layout = all_scalar(&core, outer).expect("a nested all-scalar record");
        assert_eq!(layout.slots(), 4);
        assert_eq!(layout.size, 32);
        assert!(layout.nested);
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
        g.term(Term::Return(vec![Operand::Var(t)]));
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
        f.term(Term::Return(vec![]));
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
        g.term(Term::Return(vec![Operand::Var(t)]));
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
        f.term(Term::Return(vec![]));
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
