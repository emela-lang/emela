//! The emitter: Heap IR (stage `RefCounted`) to C.
//!
//! The Heap IR already says everything the C needs: the evaluation order (ANF), where control
//! goes (structured statements, failure and defect landings), and when references are added and
//! given up (`dup` and `drop`). The emitter follows it mechanically:
//!
//! - Every IR variable is a C local (`v12`) declared at the top of its function. Values that
//!   leave a compound statement through `yield` or `break` are assigned to its destination,
//!   followed by a `goto` to the label after the statement; `recur` assigns the loop variables
//!   and jumps to the loop head.
//! - A call's defect landing is `if (em_defect != NULL) { … }` after the call, and its failure
//!   landing `if (em_failure != NULL) { … }`. `unwind` and `fail` return a dummy value.
//! - Heap objects get descriptors (`em_d3`) per shape: the constructor tag, the enum of an error
//!   value, and which slots hold references. Constructors without fields, string literals and
//!   closures without captures are static objects, which reference counting skips.
//! - A record or a tuple whose fields are all 8-byte scalars (or such aggregates) is held by
//!   value, as a C struct: [`crate::layout`] decides which types are, and the emitter holds every
//!   value of a type in that form. It boxes the value where the Heap IR makes it a reference (a
//!   list element, a closure environment slot, a field of an enum value, `Any`), so the IR's
//!   `Repr::Ref` and its `dup` and `drop` still describe the program.
//! - Copies of an Emela function whose C is the same are one C function: [`crate::merge`] says
//!   which, once the bodies are written. Until then, the text has a [`names::placeholder`] where
//!   it names a function.
//!
//! [`CTy`] is the C type of a value: a scalar by representation, or the struct of a layout.

use emela_core::{Builtin, CtorRef, EnumId, FiberOp, HostModule, HostRef, KernelOp, Type, TypeId};
use emela_lir::analysis::owned_append::owned_append;
use emela_lir::{
    ArrayElementForm, ArrayElementLayout, Callee, CaseKey, Const, DropKind, FnId, Function,
    LabelId, Module, OnFail, Operand, PrimOp, PrimTy, Repr, RuntimeOp, SeqId, Stage, Stmt, StmtId,
    Suspend, SwitchOn, Term, Unpack, Value, VarId, enum_repr, repr_of, repr_of_subst,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::check::display_name;
use crate::layout::Values;
use crate::merge;
use crate::names;
use crate::symbols::Symbols;
use crate::writer::{Writer, call, init_list, param, signature};
use crate::{CError, CErrorKind, COutput, RUNTIME_H_FILE};

mod builtin;
mod entry;
mod external;
mod value;

/// What the generated `main` runs, shared with [`emela_lir::prepare`].
pub(crate) use emela_lir::prepare::Run;

/// `scheduler` is the functions of `Rootstock.Scheduler` that the runtime calls, in the order of
/// `Scheduler::NAMES`; empty in a program without one.
pub(crate) fn emit(
    m: &Module,
    entry: &Run,
    scheduler: &[FnId],
    values: bool,
    profiling: bool,
) -> Result<COutput, Vec<CError>> {
    assert_eq!(
        m.stage,
        Stage::RefCounted,
        "the C emitter reads the Heap IR"
    );
    let mut entry_and_sched = entry.roots();
    entry_and_sched.extend_from_slice(scheduler);
    let mut e = Emitter {
        m,
        fn_names: m
            .functions
            .iter()
            .map(|(id, f)| names::function(ix(id), &f.name))
            .collect(),
        values: if values {
            Values::new_with_roots(m, &entry_and_sched)
        } else {
            Values::none(m)
        },
        results: FxHashMap::default(),
        descs: FxHashMap::default(),
        array_descs: FxHashMap::default(),
        lits: FxHashMap::default(),
        nullary: FxHashMap::default(),
        closures: FxHashMap::default(),
        static_objs: FxHashMap::default(),
        inline: inline_functions(m),
        statics: Writer::new(),
        types: Writer::new(),
        host_protos: Writer::new(),
        host_names: FxHashSet::default(),
        bundled: Vec::new(),
        host_files: Vec::new(),
        consts: Vec::new(),
        error_shows: m.error_shows.iter().copied().collect(),
        errors: Vec::new(),
        symbols: profiling.then(Symbols::default),
    };
    e.values.declare(&mut e.types);
    e.declare_results();
    // The bodies come first: the output has a function once for all that are the same.
    let bodies: Vec<String> = m
        .functions
        .iter()
        .map(|(id, f)| {
            let mut out = Writer::new();
            if let Some(ext) = &f.external {
                e.external(&mut out, id, f, ext);
            } else {
                e.function(&mut out, id, f);
            }
            out.finish()
        })
        .collect();
    let origins = m.functions.iter().map(|(_, f)| f.origin.as_deref());
    let merged = merge::representatives(origins.zip(bodies.iter().map(String::as_str)));
    let mut protos = Writer::new();
    for (id, f) in m.functions.iter() {
        if merged[ix(id)] != ix(id) {
            continue;
        }
        let machine = is_machine(f);
        if f.constant {
            let sig = e.signature(id, f, "_init");
            e.labelled_proto(&mut protos, id, "init", false, &sig);
        }
        let sig = e.signature(id, f, "");
        e.labelled_proto(&mut protos, id, "", f.constant || machine, &sig);
        if machine {
            let sig = e.machine_signature(id, f);
            e.labelled_proto(&mut protos, id, "sm", false, &sig);
            let name = names::placeholder(ix(id));
            let sig = signature("em_word", &format!("{name}_resume"), ["em_ref", "em_word"]);
            e.labelled_proto(&mut protos, id, "resume", true, &sig);
        }
    }
    let mut run = Writer::new();
    e.scheduler(&mut run, scheduler);
    match entry {
        Run::Main(main, exports) => {
            e.c_exports(&mut run, exports);
            e.c_main(&mut run, *main);
        }
        Run::Tests(tests) => e.c_test_main(&mut run, tests),
    }
    if !e.errors.is_empty() {
        return Err(e.errors);
    }
    let mut out = Writer::new();
    out.comment("Generated by Emela.");
    if m.functions.iter().any(|(_, f)| counts_positions(f)) {
        // GCC turns a loop into SIMD instructions at `-O2` only if that needs no check when the loop
        // starts. The arrays of a loop may be the same one, so ours need a check. The pragma may
        // drop options of the command line, so it says again what the output depends on: values are
        // read through more than one type, and a product is rounded before it is added.
        out.raw("#if defined(__GNUC__) && !defined(__clang__)");
        out.raw(
            "#pragma GCC optimize(\"vect-cost-model=dynamic\", \"no-strict-aliasing\", \"fp-contract=off\")",
        );
        out.raw("#endif");
    }
    out.include(RUNTIME_H_FILE);
    out.blank();
    out.append(std::mem::take(&mut e.types));
    if !e.host_protos.is_empty() {
        out.comment("Host functions (`[ext.boundary]`).");
        out.append(std::mem::take(&mut e.host_protos));
        out.blank();
    }
    out.append(protos);
    out.blank();
    out.append(std::mem::take(&mut e.statics));
    out.blank();
    let mut copies = vec![Vec::new(); bodies.len()];
    for ((_, f), &first) in m.functions.iter().zip(&merged) {
        copies[first].push(f);
    }
    for (body, copies) in bodies.iter().zip(copies) {
        if copies.is_empty() {
            continue;
        }
        for f in copies {
            match &f.external {
                Some(_) => out.comment(&format!("external {}", f.name)),
                None => out.comment(&f.name),
            }
        }
        out.append_text(body);
        out.blank();
    }
    out.append(run);
    let bundled = m
        .core
        .bundled_files
        .iter()
        .filter(|file| e.bundled.contains(&file.path))
        .map(|file| (file.path.clone(), file.contents.clone()))
        .collect();
    Ok(COutput {
        main: names::resolve(&out.finish(), |i| &e.fn_names[merged[i]]),
        bundled,
        host_files: e.host_files,
        symbols: e.symbols.map(Symbols::finish).unwrap_or_default(),
    })
}

fn ix<T>(id: la_arena::Idx<T>) -> usize {
    u32::from(id.into_raw()) as usize
}

/// Whether the function has a loop that counts a position in an array without testing it
/// ([`PrimTy::Pos`]).
fn counts_positions(f: &Function) -> bool {
    f.stmts.iter().any(|(_, s)| {
        matches!(
            s,
            Stmt::Let {
                value: Value::Prim {
                    ty: PrimTy::Pos,
                    ..
                },
                ..
            }
        )
    })
}

/// The shape of a heap object made by the program.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct DescKey {
    tag: u32,
    /// The enum index of an error value, or -1.
    enum_id: i32,
    name: String,
    show: Option<FnId>,
    refs: Vec<bool>,
    /// The size of a value held by value, whose box this is; 0 for any other object.
    value_size: u32,
}

/// The descriptor fields of an array element form, per the fixed runtime's contract in
/// `emela_runtime.h`: `(refs[0], value_size)`. An inline all-scalar element has `refs[0] =
/// false` and `value_size = 8 * slots`; a one-word element keeps `value_size = 0`.
fn array_descriptor_fields(form: &ArrayElementForm) -> (bool, u32) {
    (form.refs(), form.value_size())
}

/// The runtime descriptor fields of the box of one inline element: fixed fields, one slot
/// per scalar leaf, no references, and `value_size = 8 * slots`.
struct ArrayElementDesc {
    tag: u32,
    name: String,
    refs: Vec<bool>,
    value_size: u32,
}

/// The descriptor fields of the box of an inline element, or `None` for a one-word element
/// (which the runtime stores directly rather than through a box of this shape).
fn array_element_descriptor(form: &ArrayElementForm) -> Option<ArrayElementDesc> {
    let ArrayElementForm::Inline(layout) = form else {
        return None;
    };
    Some(ArrayElementDesc {
        tag: layout.tag,
        name: layout.name.clone(),
        refs: vec![false; layout.slots()],
        value_size: layout.size as u32,
    })
}

/// Reference to a compile-time static C heap object (`rc == 0`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum StaticRef {
    Null,
    Lit(usize),
    Nullary(usize),
    Closure(usize),
    Obj(usize),
}

/// Compile-time constant slot value inside a promoted static C heap object.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum StaticWord {
    I32(i32),
    I64(i64),
    F64(u64),
    Ref(StaticRef),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum StaticDesc {
    User(usize),
    ConsVal,
    ConsRef,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct StaticObjKey {
    desc: StaticDesc,
    slots: Vec<StaticWord>,
}

struct Emitter<'m> {
    m: &'m Module,
    /// The C names of the functions. The text has a [`names::placeholder`] in their place.
    fn_names: Vec<String>,
    /// The types that are held by value, and their C structs.
    values: Values<'m>,
    /// The structs that functions with several results return ([`Function::results`]), by the C
    /// types of their members, so that functions that differ only in the Core types are the same C.
    results: FxHashMap<Vec<String>, usize>,
    descs: FxHashMap<DescKey, usize>,
    /// The descriptor of an array of inline values, by `value_size` (the only field that differs
    /// between them).
    array_descs: FxHashMap<u32, usize>,
    lits: FxHashMap<Vec<u8>, usize>,
    /// Static objects of constructors without fields, by descriptor.
    nullary: FxHashMap<usize, usize>,
    /// Static closure records without captures, by function.
    closures: FxHashMap<FnId, usize>,
    /// Promoted static constant heap objects (constructors, tuples, cons cells with all-constant
    /// fields, `rc == 0`), deduplicated by descriptor and slot contents.
    static_objs: FxHashMap<StaticObjKey, usize>,
    /// The functions to mark `inline` ([`inline_functions`]).
    inline: FxHashSet<FnId>,
    /// Descriptors, literals and other static data, in order of first use.
    statics: Writer,
    /// The declarations of the struct types, before every use.
    types: Writer,
    host_protos: Writer,
    host_names: FxHashSet<String>,
    bundled: Vec<String>,
    host_files: Vec<String>,
    /// The const functions, for the cleanup at exit.
    consts: Vec<FnId>,
    /// The `show` of each error enum's descriptor (`emela_lir::Module::error_shows`), which shows a
    /// failure that reaches the entry.
    error_shows: FxHashMap<EnumId, FnId>,
    errors: Vec<CError>,
    /// The symbols of the functions, in a profiling build.
    symbols: Option<Symbols>,
}

/// Where a `yield` goes: the destination of the enclosing statement and the label after it.
#[derive(Clone)]
struct Yield {
    dst: Option<VarId>,
    end: String,
    /// Whether the end of the sequence is right before the label, so that its final `yield`
    /// needs no `goto`.
    falls: bool,
}

impl Yield {
    fn new(dst: Option<VarId>, end: String) -> Self {
        Yield {
            dst,
            end,
            falls: false,
        }
    }

    fn falling(&self) -> Self {
        Yield {
            falls: true,
            ..self.clone()
        }
    }
}

/// The runtime descriptor identity of a heap cell unpacked for reuse.
#[derive(Debug, Clone, PartialEq, Eq)]
enum CellDesc {
    User(DescKey),
    ConsVal,
    ConsRef,
}

/// Metadata for a reuse cell variable ([`Unpack::cell`]) of a heap unpack.
#[derive(Debug, Clone)]
struct CellInfo {
    /// The source variable unpacked to produce this cell (`Stmt::Drop(src)`).
    src: VarId,
    /// Original descriptor of `src`, when statically known.
    desc: Option<CellDesc>,
    /// Slots holding boxed scalar-only value layouts (`CTy::Agg(j)`) kept alive inside `cell`
    /// across `unpack()` because at least one `f.reuse` consumer reuses the unpacked view back
    /// into the same slot.
    kept_boxed: Vec<usize>,
}

/// The constructor shape known for a variable during reuse-cell pre-analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellShape {
    Ctor(CtorRef),
    Tuple,
    Cons,
    Nil,
}

#[derive(Default)]
struct CellShapes {
    of: FxHashMap<VarId, CellShape>,
    trail: Vec<(VarId, Option<CellShape>)>,
    empty_tests: FxHashMap<VarId, VarId>,
}

impl CellShapes {
    fn set(&mut self, v: VarId, shape: CellShape) {
        if self.of.get(&v) != Some(&shape) {
            let before = self.of.insert(v, shape);
            self.trail.push((v, before));
        }
    }

    fn mark(&self) -> usize {
        self.trail.len()
    }

    fn undo(&mut self, mark: usize) {
        for (v, before) in self.trail.drain(mark..).rev() {
            match before {
                Some(shape) => self.of.insert(v, shape),
                None => self.of.remove(&v),
            };
        }
    }

    fn learn(&mut self, dst: Option<VarId>, value: &Value) {
        match value {
            Value::Field { base, ctor, .. } => self.set(*base, CellShape::Ctor(*ctor)),
            Value::TupleGet { base, .. } => self.set(*base, CellShape::Tuple),
            Value::ListHead(v) | Value::ListTail(v) => self.set(*v, CellShape::Cons),
            _ => {}
        }
        let Some(d) = dst else { return };
        match value {
            Value::Make { ctor, .. } => self.set(d, CellShape::Ctor(*ctor)),
            Value::Tuple(_) => self.set(d, CellShape::Tuple),
            Value::List { elems, .. } if !elems.is_empty() => self.set(d, CellShape::Cons),
            Value::ListIsEmpty(v) => {
                self.empty_tests.insert(d, *v);
            }
            _ => {}
        }
    }
}

/// The function being emitted.
struct Cx<'a> {
    f: &'a Function,
    /// What `unwind` and `fail` return in this function.
    dummy: Option<String>,
    /// The body, one level in.
    w: Writer,
    /// Blocks by label: their destination and end label.
    labels: FxHashMap<LabelId, Yield>,
    /// The enclosing loops, innermost last: their variables and head label.
    loops: Vec<(Vec<VarId>, String)>,
    used_labels: FxHashSet<String>,
    /// For a suspending function emitted as a state machine, its C name (its resume function
    /// is `name_resume`).
    machine: Option<String>,
    /// The cell that the next allocation of the statement being emitted writes into
    /// ([`Function::reuse`]).
    cell: Option<VarId>,
    /// The resume points met so far.
    resumes: Vec<ResumePoint>,
    /// The per-conversion view slot (`em_vwK`) of each `Agg -> Any` conversion statement.
    /// Each slot holds the creation reference of the box made by that conversion until the
    /// conversion runs again, its source ends, or the function returns.
    view_slots: FxHashMap<StmtId, usize>,
    /// The view slots created from each by-value source variable, in slot order.
    views_by_source: FxHashMap<VarId, Vec<usize>>,
    /// The number of per-conversion view slots in this function.
    view_slot_count: usize,
    /// The view slot of the `Agg -> Any` statement currently being emitted, if any.
    view_slot: Option<usize>,
    /// SSA variables in the current dominating scope whose values are compile-time constants or
    /// static heap objects, for promoting compound constant objects to static storage (`rc == 0`).
    static_vars: FxHashMap<VarId, StaticWord>,
    /// Trail of variables inserted into `static_vars` so exiting a `seq` rolls them back in O(1).
    static_trail: Vec<VarId>,
    /// View variables (`Field`, `TupleGet`, `ListHead`, `ListTail`) mapped to `(base, slot)`.
    view_source: FxHashMap<VarId, (VarId, usize)>,
    /// Reuse-cell metadata for heap unpacks (`Unpack::cell`).
    cells: FxHashMap<VarId, CellInfo>,
    /// Straight-line `ArrayLoadUnchecked` loads of by-value aggregates in the current `Seq`:
    /// `dst_var -> (arr_var, idx_operand)`. Cleared across compound statements and mutating ops.
    seq_agg_loads: FxHashMap<VarId, (VarId, Operand)>,
    /// By-value scalar-only aggregate field reads (`Field` / `TupleGet`):
    /// `dst_var -> (base_var, field_index)`.
    agg_field_reads: FxHashMap<VarId, (VarId, usize)>,
    /// By-value scalar-only aggregate constructors (`Make` / `Tuple`):
    /// `dst_var -> field_args`.
    agg_ctors: FxHashMap<VarId, Vec<Operand>>,
}

/// A resume point of a state machine: what the frame of `state` restores, and where the input
/// goes.
struct ResumePoint {
    state: u32,
    /// Each saved variable, and the C struct of its type if that is held by value: then the
    /// frame's slot is a box.
    saved: Vec<(VarId, Option<String>)>,
    dst: Option<VarId>,
}

/// The most statements a function may have to be marked `inline`.
const MAX_INLINE_STMTS: usize = 64;

/// The number of references to release from which on the runtime takes a value apart.
const UNPACK_CALL: usize = 3;

/// The functions to mark `inline`: small, without a loop, and called by a function that has one.
///
/// A step of a loop is often a helper of a few comparisons, each of which may stop the program. A
/// C compiler counts those exits and leaves the helper as a call per element. The mark is a hint:
/// the C compiler still decides, and the program means the same either way. Marking only what a
/// loop may repeat keeps the code from growing where a call costs nothing noticeable.
fn inline_functions(m: &Module) -> FxHashSet<FnId> {
    let loops = |f: &Function| f.stmts.iter().any(|(_, s)| matches!(s, Stmt::Loop { .. }));
    let small = |f: &Function| {
        f.external.is_none()
            && !f.constant
            && !is_machine(f)
            && f.stmts.len() <= MAX_INLINE_STMTS
            && !loops(f)
    };
    m.functions
        .iter()
        .filter(|(_, f)| loops(f))
        .flat_map(|(_, f)| f.stmts.iter())
        .filter_map(|(_, s)| match s {
            Stmt::Let {
                value:
                    Value::Call {
                        callee: Callee::Direct(callee),
                        ..
                    },
                ..
            } => Some(*callee),
            _ => None,
        })
        .filter(|&callee| small(&m.functions[callee]))
        .collect()
}

/// Whether the function is emitted as a state machine: a suspending function with suspension
/// points.
fn is_machine(f: &Function) -> bool {
    f.suspends
        && f.body.is_some()
        && f.stmts.iter().any(|(_, s)| {
            matches!(
                s,
                Stmt::Let {
                    on_suspend: Some(_),
                    ..
                }
            )
        })
}

/// The struct `c_ty` in the box `boxed`, as an expression. The type is in the C, so the C compiler
/// knows the size and copies the value with a few loads.
fn unboxed(c_ty: &str, boxed: &str) -> String {
    call("EM_UNBOX", [c_ty, boxed])
}

/// The entry of a state machine with a frame: restores the saved variables of the frame's state,
/// frees the frame, takes the input as the suspended value's result and jumps after it.
fn resume_dispatch(w: &mut Writer, f: &Function, resumes: &[ResumePoint]) {
    w.if_("em_fr != NULL", |w| {
        w.switch(&slot("em_fr", 1, Repr::I32), |w| {
            for r in resumes {
                w.case(&r.state.to_string(), |w| {
                    for (i, (v, c_ty)) in r.saved.iter().enumerate() {
                        let v = *v;
                        let from = slot("em_fr", i + 3, f.vars[v].repr);
                        if let Some(c_ty) = c_ty {
                            // The frame owns the box; the struct is its bytes and owns nothing.
                            w.assign(&var(v), &unboxed(c_ty, &from));
                            w.stmt(&call("em_drop", [from]));
                        } else {
                            w.assign(&var(v), &from);
                        }
                    }
                    w.stmt("em_frame_free(em_fr)");
                    if let Some(d) = r.dst {
                        w.assign(&var(d), &format!("em_in.{}", acc(f.vars[d].repr)));
                    }
                    w.goto(&format!("em_r{}", r.state));
                });
            }
            w.default_case(|w| w.stmt("em_unreachable()"));
        });
    });
}

impl Cx<'_> {
    fn goto(&mut self, label: &str) {
        self.used_labels.insert(label.to_owned());
        self.w.goto(label);
    }

    /// The label line, if anything jumps to it.
    fn label(&mut self, label: &str) {
        if self.used_labels.contains(label) {
            self.w.label(label);
        }
    }

    /// Releases one `Agg -> Any` view slot and clears it so a later release is a no-op.
    fn release_view_slot(&mut self, slot: usize) {
        let local = view_slot(slot);
        self.w.stmt(&call("em_drop", [local.clone()]));
        self.w.assign(&local, "NULL");
    }

    /// Releases the creation references of the `Agg -> Any` boxes made from `v`, if `v` is a
    /// by-value source variable.
    fn release_var_views(&mut self, v: VarId) {
        if let Some(slots) = self.views_by_source.get(&v).cloned() {
            for slot in slots {
                self.release_view_slot(slot);
            }
        }
    }

    /// Releases every `Agg -> Any` creation reference this call still holds.
    fn release_views(&mut self) {
        for slot in 0..self.view_slot_count {
            self.w.stmt(&call("em_drop", [view_slot(slot)]));
        }
    }

    /// What `unwind` and `fail` return.
    fn dummy_return(&mut self) {
        self.release_views();
        self.w.ret(self.dummy.as_deref());
    }
}

/// How one element of an array is stored in the C backend, from the shared
/// [`ArrayElementForm`] and the C by-value layouts.
#[derive(Debug, Clone)]
pub(super) enum ElemStorage {
    /// One word: a scalar or a reference to a heap object.
    Word { refs: bool },
    /// An inline all-scalar record or tuple: `index` is its C by-value layout, and `layout` is
    /// the shared layout used for the descriptors and the stride.
    Inline {
        index: usize,
        layout: ArrayElementLayout,
    },
}

/// The C type of a value: a scalar by representation, or the struct of a layout
/// ([`crate::layout`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CTy {
    Scalar(Repr),
    Agg(usize),
}

impl CTy {
    fn is_void(self) -> bool {
        self == CTy::Scalar(Repr::Void)
    }

    fn repr(self) -> Repr {
        match self {
            CTy::Scalar(r) => r,
            CTy::Agg(_) => Repr::Ref,
        }
    }
}

/// The value `unwind`, `fail` and failed conversions return in a function returning `r`.
fn dummy(t: CTy, values: &Values<'_>) -> Option<String> {
    match t {
        CTy::Scalar(Repr::Void) => None,
        CTy::Scalar(_) => Some("0".to_owned()),
        CTy::Agg(i) => Some(format!("({}){{0}}", values.get(i).c_ty)),
    }
}

/// `EM_SLOT(object, i, a)`: a slot of an object, read as a value of the representation.
fn slot(object: &str, i: usize, r: Repr) -> String {
    call("EM_SLOT", [object, &i.to_string(), acc(r)])
}

/// `EM_SET_SLOT(object, i, word);`: stores a word ([`word_of`]) in a slot of an object. `i` is an
/// expression.
fn set_slot(w: &mut Writer, object: &str, i: &str, word: &str) {
    w.stmt(&call("EM_SET_SLOT", [object, i, word]));
}

/// `(em_word){.a = value}`: a word holding a value of the representation.
fn word_of(r: Repr, value: &str) -> String {
    format!("(em_word){{.{} = {value}}}", acc(r))
}

fn var(v: VarId) -> String {
    format!("v{}", ix(v))
}

/// The local `em_ref` slot holding the creation reference of an `Agg -> Any` conversion.
fn view_slot(slot: usize) -> String {
    format!("em_vw{slot}")
}

pub(crate) fn cty(r: Repr) -> &'static str {
    match r {
        Repr::I32 => "int32_t",
        Repr::I64 => "int64_t",
        Repr::F64 => "double",
        Repr::Ref => "em_ref",
        Repr::Void => "void",
    }
}

/// The member of `em_word` holding a value of the representation.
fn acc(r: Repr) -> &'static str {
    match r {
        Repr::I32 => "i",
        Repr::I64 => "l",
        Repr::F64 => "f",
        Repr::Ref => "p",
        Repr::Void => "l",
    }
}

/// A call of a runtime function that takes the parts of a String and their number. The parts are a
/// compound literal, which lives until the end of the enclosing block: longer than the call.
fn concat_call(name: &str, parts: Vec<String>) -> String {
    let n = parts.len().to_string();
    call(
        name,
        [format!("(const em_ref[]){{{}}}", parts.join(", ")), n],
    )
}

fn stmt_label(s: StmtId, what: &str) -> String {
    format!("s{}_{what}", ix(s))
}

impl<'m> Emitter<'m> {
    fn core(&self) -> &'m emela_core::Module {
        &self.m.core
    }

    fn repr(&self, ty: TypeId) -> Repr {
        repr_of(self.core(), ty)
    }

    /// The per-conversion view slots of `Agg -> Any` conversions in `f`, keyed by statement and
    /// grouped by by-value source variable.
    fn view_slots(&self, f: &Function) -> (FxHashMap<StmtId, usize>, FxHashMap<VarId, Vec<usize>>) {
        let mut by_stmt = FxHashMap::default();
        let mut by_source: FxHashMap<VarId, Vec<usize>> = FxHashMap::default();
        for (id, stmt) in f.stmts.iter() {
            let Stmt::Let {
                dst: Some(d),
                value: Value::Coerce(x),
                ..
            } = stmt
            else {
                continue;
            };
            if let Some(i) = self.values.index(f.vars[*x].ty)
                && self.values.index(f.vars[*d].ty).is_none()
                && f.vars[*d].repr == Repr::Ref
            {
                debug_assert!(
                    !self.values.get(i).has_refs,
                    "mixed-ref value layout {} cannot be coerced to Any",
                    self.values.get(i).c_ty
                );
                let slot = by_stmt.len();
                by_stmt.insert(id, slot);
                by_source.entry(*x).or_default().push(slot);
            }
        }
        (by_stmt, by_source)
    }

    /// The C type of a value of the Core type `ty`: the struct of a value layout, or the scalar
    /// of its representation ([`crate::layout`]).
    fn ct(&self, ty: TypeId) -> CTy {
        match self.values.index(ty) {
            Some(i) => CTy::Agg(i),
            None => CTy::Scalar(repr_of(self.core(), ty)),
        }
    }

    /// The C type of `ct`.
    fn cty(&self, ct: CTy) -> &str {
        match ct {
            CTy::Scalar(r) => cty(r),
            CTy::Agg(i) => &self.values.get(i).c_ty,
        }
    }

    /// [`Emitter::cty`] of a Core type.
    fn ty_cty(&self, ty: TypeId) -> &str {
        self.cty(self.ct(ty))
    }

    /// An initializer of that type that is readable without a value: `{0, 0, …}` for a struct.
    /// A braced list is not an expression in C, so this goes only in a declaration; anywhere else
    /// the empty value is [`Emitter::zero_expr`].
    fn zero(&self, ct: CTy) -> String {
        match ct {
            CTy::Agg(i) => self.values.get(i).zero_init(),
            CTy::Scalar(_) => "0".to_owned(),
        }
    }

    /// [`Emitter::zero`] as an expression: a compound literal `(em_a3){0, 0, …}` for a struct.
    fn zero_expr(&self, ct: CTy) -> String {
        match ct {
            CTy::Agg(_) => format!("({}){}", self.cty(ct), self.zero(ct)),
            CTy::Scalar(Repr::Ref) => "NULL".to_owned(),
            CTy::Scalar(_) => self.zero(ct),
        }
    }

    /// The boxed form of a value of layout `i` (`em_box_value`): a heap object whose slots are the
    /// bytes of the value, for the places where the IR wants a reference.
    fn box_of(&mut self, value: &str, i: usize) -> String {
        debug_assert!(
            !self.values.get(i).has_refs,
            "mixed-ref value layout {} cannot be boxed",
            self.values.get(i).c_ty
        );
        let desc = self.layout_desc(i);
        call(
            "em_box_value",
            [format!("&{value}"), format!("&em_d{desc}")],
        )
    }

    /// The value of layout `i` in the box `boxed` (`EM_UNBOX`), the inverse of [`Self::box_of`].
    fn unboxed(&self, i: usize, boxed: &str) -> String {
        debug_assert!(
            !self.values.get(i).has_refs,
            "mixed-ref value layout {} cannot be unboxed",
            self.values.get(i).c_ty
        );
        unboxed(&self.values.get(i).c_ty, boxed)
    }

    /// The descriptor of a box of layout `i` (the shape it would have as a heap object).
    fn layout_desc(&mut self, i: usize) -> usize {
        debug_assert!(
            !self.values.get(i).has_refs,
            "mixed-ref value layout {} has no box descriptor",
            self.values.get(i).c_ty
        );
        let (tag, name, n) = {
            let l = self.values.get(i);
            (l.tag, l.name.clone(), l.slots())
        };
        let value_size = self.values.get(i).size as u32;
        self.desc(DescKey {
            tag,
            enum_id: -1,
            name,
            show: None,
            refs: vec![false; n],
            value_size,
        })
    }

    /// The descriptor of the box of one inline element, from the shared layout.
    fn elem_layout_desc(&mut self, layout: &ArrayElementLayout) -> usize {
        let form = ArrayElementForm::Inline(layout.clone());
        let desc = array_element_descriptor(&form)
            .expect("an inline element has an element box descriptor");
        self.desc(DescKey {
            tag: desc.tag,
            enum_id: -1,
            name: desc.name,
            show: None,
            refs: desc.refs,
            value_size: desc.value_size,
        })
    }

    /// The descriptor of an array of inline elements of `layout`.
    fn array_desc(&mut self, layout: &ArrayElementLayout) -> usize {
        let form = ArrayElementForm::Inline(layout.clone());
        let (refs, size) = array_descriptor_fields(&form);
        debug_assert!(!refs);
        if let Some(&n) = self.array_descs.get(&size) {
            return n;
        }
        let n = self.array_descs.len();
        self.statics
            .decl("static const uint8_t", &format!("em_ar{n}[]"), Some("{0}"));
        self.statics.decl(
            "static const em_desc",
            &format!("em_ad{n}"),
            Some(&init_list([
                "EM_KIND_ARRAY".to_owned(),
                "0".to_owned(),
                "0".to_owned(),
                "-1".to_owned(),
                "\"Array\"".to_owned(),
                "NULL".to_owned(),
                format!("em_ar{n}"),
                size.to_string(),
            ])),
        );
        self.array_descs.insert(size, n);
        n
    }

    fn internal(&mut self, message: impl Into<String>) {
        self.errors.push(CError::new(
            CErrorKind::Internal,
            format!("internal error in the C emitter: {}", message.into()),
        ));
    }

    /// The prototype `static SIG;` of a C function made for `id`, whose C name is that of `id`
    /// with `_role` (nothing for an empty `role`). In a profiling build it has an assembler label
    /// with the symbol of the function ([`Symbols::add`]). The label is on the prototype because a
    /// function definition cannot have one.
    fn labelled_proto(&mut self, out: &mut Writer, id: FnId, role: &str, wrapper: bool, sig: &str) {
        let mut c_name = self.fn_names[ix(id)].clone();
        if !role.is_empty() {
            c_name = format!("{c_name}_{role}");
        }
        let symbol = self
            .symbols
            .as_mut()
            .and_then(|s| s.add(&self.m.functions[id], c_name, role, wrapper));
        match symbol {
            Some(symbol) => out.static_proto(&format!("{sig} __asm__(\"{symbol}\")")),
            None => out.static_proto(sig),
        }
    }

    /// The C types of the results of `f`, if it returns the parts of its value.
    fn result_tys(&self, f: &Function) -> Option<Vec<String>> {
        let tys = f.results.as_ref()?.iter();
        Some(tys.map(|&t| self.ty_cty(t).to_owned()).collect())
    }

    /// Declares `typedef struct { int32_t r0; em_ref r1; } em_mv0;` for every list of results.
    fn declare_results(&mut self) {
        for (_, f) in self.m.functions.iter() {
            let Some(tys) = self.result_tys(f).filter(|tys| tys.len() > 1) else {
                continue;
            };
            if self.results.contains_key(&tys) {
                continue;
            }
            let n = self.results.len();
            let members: Vec<String> = tys
                .iter()
                .enumerate()
                .map(|(i, ty)| format!("{ty} r{i};"))
                .collect();
            self.types.raw(&format!(
                "typedef struct {{ {} }} em_mv{n};",
                members.join(" ")
            ));
            self.results.insert(tys, n);
        }
    }

    /// The C type that `f` returns: its value, its only result, or the struct of its results.
    fn ret_cty(&self, f: &Function) -> String {
        match self.result_tys(f) {
            None => self.ty_cty(f.ret).to_owned(),
            Some(tys) if tys.len() == 1 => tys[0].clone(),
            Some(tys) => format!("em_mv{}", self.results[&tys]),
        }
    }

    /// `RET name(PARAMS)`.
    fn signature(&self, id: FnId, f: &Function, suffix: &str) -> String {
        let params = f
            .params
            .iter()
            .map(|&p| param(self.ty_cty(f.vars[p].ty), &var(p)));
        signature(
            &self.ret_cty(f),
            &format!("{}{suffix}", names::placeholder(ix(id))),
            params,
        )
    }

    fn operand(&mut self, o: &Operand) -> String {
        match o {
            Operand::Var(v) => var(*v),
            Operand::Const(c) => self.constant(c),
        }
    }

    /// A `switch` key as C: a variant number or a literal.
    fn case_key(&mut self, key: &CaseKey) -> String {
        match key {
            CaseKey::Variant(k) => k.to_string(),
            CaseKey::Lit(c) => self.constant(c),
        }
    }

    fn constant(&mut self, c: &Const) -> String {
        match c {
            Const::Int(n) => names::int32(*n),
            Const::Int64(n) => names::int64(*n),
            Const::Float(x) => names::float(*x),
            Const::Bool(b) => if *b { "1" } else { "0" }.to_owned(),
            Const::String(s) => self.literal(s.as_bytes()),
            Const::Unit => "0".to_owned(),
        }
    }

    fn operand_repr(f: &Function, o: &Operand) -> Repr {
        match o {
            Operand::Var(v) => f.vars[*v].repr,
            Operand::Const(c) => c.repr(),
        }
    }

    /// The Core type of an operand (the type of a constant is its own).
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

    /// A static string object, returning its `em_s{n}` index.
    fn literal_id(&mut self, bytes: &[u8]) -> usize {
        match self.lits.get(bytes) {
            Some(&n) => n,
            None => {
                let n = self.lits.len();
                self.lits.insert(bytes.to_vec(), n);
                self.statics.decl(
                    &format!(
                        "static struct {{ em_hdr hdr; int64_t len; char bytes[{}]; }}",
                        bytes.len() + 1
                    ),
                    &format!("em_s{n}"),
                    Some(&init_list([
                        "EM_STATIC_HDR(&em_desc_string)".to_owned(),
                        bytes.len().to_string(),
                        names::string_literal(bytes),
                    ])),
                );
                n
            }
        }
    }

    /// A static string object.
    fn literal(&mut self, bytes: &[u8]) -> String {
        let n = self.literal_id(bytes);
        format!("((em_ref)&em_s{n})")
    }

    /// Returns a compile-time [`StaticWord`] for `o` when `o` is a constant scalar, string literal,
    /// nullary constructor, static closure, or previously promoted static object (and not a
    /// by-value aggregate that would require boxing).
    fn static_word_of(&mut self, cx: &Cx<'_>, o: &Operand) -> Option<StaticWord> {
        if self.values.index(Self::operand_ty(cx.f, o)).is_some() {
            return None;
        }
        match o {
            Operand::Const(c) => Some(self.static_const(c)),
            Operand::Var(v) => cx.static_vars.get(v).cloned(),
        }
    }

    fn static_const(&mut self, c: &Const) -> StaticWord {
        match c {
            Const::Int(n) => StaticWord::I32(*n),
            Const::Int64(n) => StaticWord::I64(*n),
            Const::Float(x) => StaticWord::F64(x.to_bits()),
            Const::Bool(b) => StaticWord::I32(i32::from(*b)),
            Const::String(s) => StaticWord::Ref(StaticRef::Lit(self.literal_id(s.as_bytes()))),
            Const::Unit => StaticWord::I32(0),
        }
    }

    fn static_obj(&mut self, desc: StaticDesc, slots: Vec<StaticWord>) -> usize {
        let key = StaticObjKey { desc, slots };
        if let Some(&n) = self.static_objs.get(&key) {
            return n;
        }
        let n = self.static_objs.len();
        let desc_expr = match key.desc {
            StaticDesc::User(d) => format!("&em_d{d}"),
            StaticDesc::ConsVal => "&em_desc_cons_val".to_owned(),
            StaticDesc::ConsRef => "&em_desc_cons_ref".to_owned(),
        };
        let slot_inits: Vec<String> = key
            .slots
            .iter()
            .map(|w| match w {
                StaticWord::I32(v) => format!("{{.i = {}}}", names::int32(*v)),
                StaticWord::I64(v) => format!("{{.l = {}}}", names::int64(*v)),
                // Use the integer union member so NaN / +/-Inf / -0.0 are exact C11 static
                // constant expressions with identical bit patterns.
                StaticWord::F64(bits) => format!("{{.l = {}}}", names::int64(*bits as i64)),
                StaticWord::Ref(r) => {
                    let p = match r {
                        StaticRef::Null => "NULL".to_owned(),
                        StaticRef::Lit(k) => format!("(em_ref)&em_s{k}"),
                        StaticRef::Nullary(k) => format!("(em_ref)&em_n{k}"),
                        StaticRef::Closure(k) => format!("(em_ref)&em_k{k}"),
                        StaticRef::Obj(k) => format!("(em_ref)&em_o{k}"),
                    };
                    format!("{{.p = {p}}}")
                }
            })
            .collect();
        self.statics.decl(
            &format!(
                "static struct {{ em_hdr hdr; em_word slots[{}]; }}",
                key.slots.len()
            ),
            &format!("em_o{n}"),
            Some(&init_list([
                format!("EM_STATIC_HDR({desc_expr})"),
                init_list(slot_inits),
            ])),
        );
        self.static_objs.insert(key, n);
        n
    }

    /// The descriptor's C name.
    fn desc(&mut self, key: DescKey) -> usize {
        if let Some(&n) = self.descs.get(&key) {
            return n;
        }
        let n = self.descs.len();
        let refs = if key.refs.is_empty() {
            "NULL".to_owned()
        } else {
            let flags = key.refs.iter().map(|&r| if r { "1" } else { "0" });
            self.statics.decl(
                "static const uint8_t",
                &format!("em_r{n}[]"),
                Some(&init_list(flags)),
            );
            format!("em_r{n}")
        };
        let show = match key.show {
            Some(f) => names::placeholder(ix(f)),
            None => "NULL".to_owned(),
        };
        let mut init = vec![
            "EM_KIND_FIELDS".to_owned(),
            key.refs.len().to_string(),
            key.tag.to_string(),
            key.enum_id.to_string(),
            names::string_literal(key.name.as_bytes()),
            show,
            refs,
        ];
        // Only the box of a value has a size to give (`fin` stays 0, as it is for the shapes the
        // program makes); every other descriptor keeps the shorter form.
        if key.value_size != 0 {
            init.push(key.value_size.to_string());
        }
        self.statics.decl(
            "static const em_desc",
            &format!("em_d{n}"),
            Some(&init_list(init)),
        );
        self.descs.insert(key, n);
        n
    }

    /// Computes the runtime [`CellDesc`] of a heap value of type `ty` known to have `shape` and
    /// `slots` fields, without mutating descriptor tables.
    fn cell_desc(&self, ty: TypeId, shape: CellShape, slots: usize) -> Option<CellDesc> {
        let core = self.core();
        match (core.ty(ty), shape) {
            (Type::List(elem), CellShape::Cons) if slots == 2 => {
                Some(if repr_of(core, *elem) == Repr::Ref {
                    CellDesc::ConsRef
                } else {
                    CellDesc::ConsVal
                })
            }
            (Type::Tuple(fields), CellShape::Tuple) if fields.len() == slots => {
                Some(CellDesc::User(DescKey {
                    tag: 0,
                    enum_id: -1,
                    name: "tuple".into(),
                    show: None,
                    refs: fields
                        .iter()
                        .map(|&t| repr_of(core, t) == Repr::Ref)
                        .collect(),
                    value_size: 0,
                }))
            }
            (Type::Enum(id, args), CellShape::Ctor(ctor)) if *id == ctor.enum_id => {
                let def = &core.enums[*id];
                if def.error || def.external || enum_repr(core, *id) != Repr::Ref {
                    return None;
                }
                let variant = def.variants.get(ctor.variant)?;
                if variant.tys.len() != slots {
                    return None;
                }
                Some(CellDesc::User(DescKey {
                    tag: ctor.variant as u32,
                    enum_id: -1,
                    name: variant.name.clone(),
                    show: None,
                    refs: variant
                        .tys
                        .iter()
                        .map(|&t| repr_of_subst(core, t, args) == Repr::Ref)
                        .collect(),
                    value_size: 0,
                }))
            }
            _ => None,
        }
    }

    /// Walks `seq_id` with scoped constructor shapes to record every heap `Unpack::cell`, its
    /// unpacked source variable, and its original descriptor.
    fn collect_cell_shapes(
        &self,
        f: &Function,
        seq_id: SeqId,
        shapes: &mut CellShapes,
        out: &mut FxHashMap<VarId, (StmtId, VarId, Option<CellDesc>)>,
    ) {
        let start = shapes.mark();
        for &s in &f.seqs[seq_id].stmts {
            match &f.stmts[s] {
                Stmt::Drop(v) => {
                    if let Some(unpack) = f.unpacks.get(&s)
                        && let Some(cell) = unpack.cell
                        && self.values.index(f.vars[*v].ty).is_none()
                    {
                        let desc = shapes
                            .of
                            .get(v)
                            .and_then(|&shape| self.cell_desc(f.vars[*v].ty, shape, unpack.slots));
                        out.insert(cell, (s, *v, desc));
                    }
                }
                Stmt::Let {
                    dst,
                    value,
                    on_defect,
                    ..
                } => {
                    shapes.learn(*dst, value);
                    if let Some(landing) = on_defect {
                        let mark = shapes.mark();
                        self.collect_cell_shapes(f, *landing, shapes, out);
                        shapes.undo(mark);
                    }
                    let on_fail = match value {
                        Value::Call { on_fail, .. } | Value::Fiber { on_fail, .. } => on_fail,
                        _ => &None,
                    };
                    if let Some(OnFail::Handle { body, .. }) = on_fail {
                        let mark = shapes.mark();
                        self.collect_cell_shapes(f, *body, shapes, out);
                        shapes.undo(mark);
                    }
                }
                Stmt::If {
                    cond, then, else_, ..
                } => {
                    if let Operand::Var(c) = cond
                        && let Some(&list) = shapes.empty_tests.get(c)
                    {
                        let mark = shapes.mark();
                        shapes.set(list, CellShape::Nil);
                        self.collect_cell_shapes(f, *then, shapes, out);
                        shapes.undo(mark);
                        let mark = shapes.mark();
                        shapes.set(list, CellShape::Cons);
                        self.collect_cell_shapes(f, *else_, shapes, out);
                        shapes.undo(mark);
                    } else {
                        let mark = shapes.mark();
                        self.collect_cell_shapes(f, *then, shapes, out);
                        shapes.undo(mark);
                        let mark = shapes.mark();
                        self.collect_cell_shapes(f, *else_, shapes, out);
                        shapes.undo(mark);
                    }
                }
                Stmt::Switch {
                    on, cases, default, ..
                } => {
                    let tag_enum = match on {
                        SwitchOn::Tag(v) => match self.core().ty(f.vars[*v].ty) {
                            Type::Enum(id, _) => Some((*v, *id)),
                            _ => None,
                        },
                        SwitchOn::Lit(_) => None,
                    };
                    for case in cases {
                        let mark = shapes.mark();
                        if let (Some((v, enum_id)), &[CaseKey::Variant(variant)]) =
                            (tag_enum, case.keys.as_slice())
                        {
                            shapes.set(v, CellShape::Ctor(CtorRef { enum_id, variant }));
                        }
                        self.collect_cell_shapes(f, case.body, shapes, out);
                        shapes.undo(mark);
                    }
                    if let Some(d) = default {
                        let mark = shapes.mark();
                        self.collect_cell_shapes(f, *d, shapes, out);
                        shapes.undo(mark);
                    }
                }
                Stmt::Loop { body, .. } | Stmt::Block { body, .. } => {
                    let mark = shapes.mark();
                    self.collect_cell_shapes(f, *body, shapes, out);
                    shapes.undo(mark);
                }
                Stmt::Protect { body, cleanup, .. } => {
                    let mark = shapes.mark();
                    self.collect_cell_shapes(f, *body, shapes, out);
                    shapes.undo(mark);
                    let mark = shapes.mark();
                    self.collect_cell_shapes(f, *cleanup, shapes, out);
                    shapes.undo(mark);
                }
                Stmt::Dup(_) => {}
            }
        }
        shapes.undo(start);
    }

    /// Pre-analyzes a function's `unpacks`, `reuse`, and field/tuple/list view definitions for
    /// Perceus reuse specialization (unchanged-field elision and unchanged-box elision).
    fn analyze_cells(
        &self,
        f: &Function,
        body: SeqId,
    ) -> (FxHashMap<VarId, (VarId, usize)>, FxHashMap<VarId, CellInfo>) {
        if !f.unpacks.values().any(|u| u.cell.is_some()) {
            return (FxHashMap::default(), FxHashMap::default());
        }
        let mut view_source = FxHashMap::default();
        for (_, stmt) in f.stmts.iter() {
            let Stmt::Let {
                dst: Some(d),
                value,
                ..
            } = stmt
            else {
                continue;
            };
            let src = match value {
                Value::Field { base, index, .. } | Value::TupleGet { base, index } => {
                    (*base, *index)
                }
                Value::ListHead(base) => (*base, 0),
                Value::ListTail(base) => (*base, 1),
                _ => continue,
            };
            view_source.insert(*d, src);
        }

        let mut raw_cells = FxHashMap::default();
        let mut shapes = CellShapes::default();
        self.collect_cell_shapes(f, body, &mut shapes, &mut raw_cells);
        if raw_cells.is_empty() {
            return (view_source, FxHashMap::default());
        }

        // Verify that every heap reuse cell is only ever consumed by supported `f.reuse` sites
        // (`Make`/`Tuple`/`List`) or `DropKind::Cell(slots)` drops, so keeping boxed scalar-value
        // slots alive inside `cell` can never leak or double-free.
        let mut unsafe_cells = FxHashSet::default();
        let mut reuse_sites: FxHashMap<VarId, Vec<StmtId>> = FxHashMap::default();
        for &p in &f.params {
            if raw_cells.contains_key(&p) {
                unsafe_cells.insert(p);
            }
        }
        for (stmt_id, stmt) in f.stmts.iter() {
            if let Some(&cell) = f.reuse.get(&stmt_id) {
                reuse_sites.entry(cell).or_default().push(stmt_id);
                if let Some(&(drop_stmt, _, _)) = raw_cells.get(&cell) {
                    let unpack_slots = f.unpacks[&drop_stmt].slots;
                    let supported = match stmt {
                        Stmt::Let {
                            dst: Some(_),
                            value,
                            ..
                        } => match value {
                            Value::Make { ctor, args } => {
                                let def = &self.core().enums[ctor.enum_id];
                                !def.error
                                    && enum_repr(self.core(), ctor.enum_id) == Repr::Ref
                                    && !args.is_empty()
                                    && args.len() == unpack_slots
                            }
                            Value::Tuple(args) => !args.is_empty() && args.len() == unpack_slots,
                            Value::List { elems, .. } => !elems.is_empty() && unpack_slots == 2,
                            _ => false,
                        },
                        _ => false,
                    };
                    if !supported {
                        unsafe_cells.insert(cell);
                    }
                }
            }
            match stmt {
                Stmt::Let {
                    dst,
                    value,
                    on_suspend,
                    ..
                } => {
                    if let Some(d) = dst
                        && raw_cells.contains_key(d)
                    {
                        unsafe_cells.insert(*d);
                    }
                    value.for_each_var(|v| {
                        if raw_cells.contains_key(&v) {
                            unsafe_cells.insert(v);
                        }
                    });
                    if let Some(edge) = on_suspend {
                        for &v in &edge.saved {
                            if raw_cells.contains_key(&v) {
                                unsafe_cells.insert(v);
                            }
                        }
                    }
                }
                Stmt::If { dst, cond, .. } => {
                    if let Some(d) = dst
                        && raw_cells.contains_key(d)
                    {
                        unsafe_cells.insert(*d);
                    }
                    if let Operand::Var(v) = cond
                        && raw_cells.contains_key(v)
                    {
                        unsafe_cells.insert(*v);
                    }
                }
                Stmt::Switch { dst, on, .. } => {
                    if let Some(d) = dst
                        && raw_cells.contains_key(d)
                    {
                        unsafe_cells.insert(*d);
                    }
                    let (SwitchOn::Tag(v) | SwitchOn::Lit(v)) = on;
                    if raw_cells.contains_key(v) {
                        unsafe_cells.insert(*v);
                    }
                }
                Stmt::Loop {
                    dst, vars, inits, ..
                } => {
                    if let Some(d) = dst
                        && raw_cells.contains_key(d)
                    {
                        unsafe_cells.insert(*d);
                    }
                    for &v in vars {
                        if raw_cells.contains_key(&v) {
                            unsafe_cells.insert(v);
                        }
                    }
                    for init in inits {
                        if let Operand::Var(v) = init
                            && raw_cells.contains_key(v)
                        {
                            unsafe_cells.insert(*v);
                        }
                    }
                }
                Stmt::Block { dst, .. } | Stmt::Protect { dst, .. } => {
                    if let Some(d) = dst
                        && raw_cells.contains_key(d)
                    {
                        unsafe_cells.insert(*d);
                    }
                }
                Stmt::Dup(v) => {
                    if raw_cells.contains_key(v) {
                        unsafe_cells.insert(*v);
                    }
                }
                Stmt::Drop(v) => {
                    if let Some(&(drop_stmt, _, _)) = raw_cells.get(v) {
                        let unpack_slots = f.unpacks[&drop_stmt].slots;
                        if f.unpacks.contains_key(&stmt_id)
                            || f.drop_kinds.get(&stmt_id) != Some(&DropKind::Cell(unpack_slots))
                        {
                            unsafe_cells.insert(*v);
                        }
                    }
                }
            }
        }
        let mut check_op = |op: &Operand| {
            if let Operand::Var(v) = op
                && raw_cells.contains_key(v)
            {
                unsafe_cells.insert(*v);
            }
        };
        for (_, seq) in f.seqs.iter() {
            match &seq.term {
                Term::Yield(Some(o))
                | Term::Fail(o)
                | Term::Break { value: Some(o), .. }
                | Term::Defect(o, _) => check_op(o),
                Term::Return(ops) | Term::Recur(ops) => {
                    for o in ops {
                        check_op(o);
                    }
                }
                Term::Yield(None)
                | Term::Break { value: None, .. }
                | Term::Unwind
                | Term::Unreachable => {}
            }
        }

        let mut cells = FxHashMap::default();
        for (cell, (drop_stmt, src, desc)) in raw_cells {
            let mut kept_boxed = Vec::new();
            if !unsafe_cells.contains(&cell)
                && let Some(sites) = reuse_sites.get(&cell)
            {
                let unpack = &f.unpacks[&drop_stmt];
                let mut candidate_boxed = FxHashSet::default();
                for &(slot_idx, x) in &unpack.moved {
                    if let Some(j) = self.values.index(f.vars[x].ty)
                        && !self.values.get(j).has_refs
                    {
                        candidate_boxed.insert(slot_idx);
                    }
                }
                for &slot_idx in &unpack.rest {
                    candidate_boxed.insert(slot_idx);
                }
                if !candidate_boxed.is_empty() {
                    for &site in sites {
                        let Stmt::Let {
                            dst: Some(d),
                            value,
                            ..
                        } = &f.stmts[site]
                        else {
                            continue;
                        };
                        if self.values.index(f.vars[*d].ty).is_some() {
                            continue;
                        }
                        match value {
                            Value::Make { args, .. } | Value::Tuple(args) => {
                                for (k, arg) in args.iter().enumerate() {
                                    if candidate_boxed.contains(&k)
                                        && let Operand::Var(x) = arg
                                        && view_source.get(x) == Some(&(src, k))
                                        && self
                                            .values
                                            .index(f.vars[*x].ty)
                                            .is_some_and(|j| !self.values.get(j).has_refs)
                                    {
                                        kept_boxed.push(k);
                                    }
                                }
                            }
                            Value::List { elems, .. } if !elems.is_empty() => {
                                if candidate_boxed.contains(&0)
                                    && let Some(Operand::Var(x)) = elems.last()
                                    && view_source.get(x) == Some(&(src, 0))
                                    && self
                                        .values
                                        .index(f.vars[*x].ty)
                                        .is_some_and(|j| !self.values.get(j).has_refs)
                                {
                                    kept_boxed.push(0);
                                }
                            }
                            _ => {}
                        }
                    }
                    kept_boxed.sort_unstable();
                    kept_boxed.dedup();
                }
            }
            cells.insert(
                cell,
                CellInfo {
                    src,
                    desc,
                    kept_boxed,
                },
            );
        }
        (view_source, cells)
    }

    /// Whether executing `value` could mutate an array of scalar-only aggregates in place, so
    /// straight-line `ArrayLoadUnchecked` tracking in the current `Seq` must be invalidated.
    fn may_mutate_agg_array(f: &Function, value: &Value) -> bool {
        match value {
            Value::Builtin {
                op:
                    Builtin::ArraySet
                    | Builtin::ArrayStoreUnchecked
                    | Builtin::CellSet
                    | Builtin::FieldSet(_),
                ..
            } => true,
            Value::Call { callee, args, .. } => {
                !(matches!(callee, Callee::Direct(_))
                    && args.iter().all(|a| Self::operand_repr(f, a) != Repr::Ref))
            }
            Value::Fiber { .. }
            | Value::Runtime {
                op: RuntimeOp::ArrayOwn,
                ..
            } => true,
            _ => false,
        }
    }

    fn function(&mut self, out: &mut Writer, id: FnId, f: &Function) {
        let Some(body) = f.body else {
            self.internal(format!("fn {} has no body", f.name));
            return;
        };
        let ret = self.ct(f.ret);
        let machine = is_machine(f).then(|| names::placeholder(ix(id)));
        let (view_slots, views_by_source) = self.view_slots(f);
        let view_slot_count = view_slots.len();
        let (view_source, cells) = self.analyze_cells(f, body);
        let mut cx = Cx {
            f,
            dummy: match f.results.as_deref() {
                None => dummy(ret, &self.values),
                Some(&[ty]) => dummy(self.ct(ty), &self.values),
                Some(_) => Some(format!("({}){{0}}", self.ret_cty(f))),
            },
            w: Writer::indented(1),
            labels: FxHashMap::default(),
            loops: Vec::new(),
            used_labels: FxHashSet::default(),
            machine: machine.clone(),
            cell: None,
            resumes: Vec::new(),
            view_slots,
            views_by_source,
            view_slot_count,
            view_slot: None,
            static_vars: FxHashMap::default(),
            static_trail: Vec::new(),
            view_source,
            cells,
            seq_agg_loads: FxHashMap::default(),
            agg_field_reads: FxHashMap::default(),
            agg_ctors: FxHashMap::default(),
        };
        self.seq(&mut cx, body, None);
        let sig = match &machine {
            Some(_) => self.machine_signature(id, f),
            None => self.signature(id, f, if f.constant { "_init" } else { "" }),
        };
        // `opt::reuse` gives every `Unpack::cell` the unpacked value's Core type, even when that
        // type is held by value as a C struct; a reuse cell is always a raw heap pointer (`em_ref`).
        let cell_vars: FxHashSet<VarId> = f.unpacks.values().filter_map(|u| u.cell).collect();
        let locals: Vec<(String, String, String)> = f
            .vars
            .iter()
            .filter(|(v, _)| !f.params.contains(v))
            .map(|(v, data)| {
                if cell_vars.contains(&v) {
                    ("em_ref".to_owned(), var(v), "0".to_owned())
                } else {
                    (
                        self.ty_cty(data.ty).to_owned(),
                        var(v),
                        self.zero(self.ct(data.ty)),
                    )
                }
            })
            .collect();
        let write = |w: &mut Writer| {
            for (ct, v, init) in &locals {
                w.decl(ct, v, Some(init));
            }
            for slot in 0..view_slot_count {
                w.decl("em_ref", &view_slot(slot), Some("NULL"));
            }
            if machine.is_some() {
                resume_dispatch(w, f, &cx.resumes);
            }
            w.append(cx.w);
        };
        if self.inline.contains(&id) {
            out.inline_func(&sig, write);
        } else {
            out.static_func(&sig, write);
        }
        if let Some(name) = &machine {
            self.machine_wrappers(out, id, f, name, ret);
        }
        if f.constant {
            self.const_wrapper(out, id, f, ret);
        }
    }

    /// `RET name_sm(em_ref em_fr, em_word em_in, PARAMS)`: the body of a suspending function,
    /// entered without a frame by the function itself and with one by the driver loop.
    fn machine_signature(&self, id: FnId, f: &Function) -> String {
        let mut params = vec![param("em_ref", "em_fr"), param("em_word", "em_in")];
        params.extend(
            f.params
                .iter()
                .map(|&p| param(self.ty_cty(f.vars[p].ty), &var(p))),
        );
        signature(
            self.ty_cty(f.ret),
            &format!("{}_sm", names::placeholder(ix(id))),
            params,
        )
    }

    /// The function itself (entering the state machine without a frame) and its resume function
    /// for the driver loop (entering it with a frame and the input, returning the result as a
    /// word).
    fn machine_wrappers(&self, out: &mut Writer, id: FnId, f: &Function, name: &str, ret: CTy) {
        let machine = format!("{name}_sm");
        let mut args = vec!["NULL".to_owned(), "(em_word){.l = 0}".to_owned()];
        args.extend(f.params.iter().map(|&p| var(p)));
        let enter = call(&machine, &args);
        out.static_func(&self.signature(id, f, ""), |w| {
            if ret.is_void() {
                w.stmt(&enter);
            } else {
                w.ret(Some(&enter));
            }
        });
        let mut zeros = vec!["fr".to_owned(), "in".to_owned()];
        zeros.extend(
            f.params
                .iter()
                .map(|&p| self.zero_expr(self.ct(f.vars[p].ty))),
        );
        let resume = call(&machine, &zeros);
        let sig = signature(
            "em_word",
            &format!("{name}_resume"),
            [param("em_ref", "fr"), param("em_word", "in")],
        );
        out.static_func(&sig, |w| {
            w.decl("em_word", "out", None);
            w.assign("out.l", "0");
            if ret.is_void() {
                w.stmt(&resume);
            } else {
                w.assign(&format!("out.{}", acc(ret.repr())), &resume);
            }
            w.ret(Some("out"));
        });
    }

    /// The function a const's callers call: evaluates the body once and remembers the value or
    /// the defect (`[data.const]`).
    fn const_wrapper(&mut self, out: &mut Writer, id: FnId, f: &Function, ret: CTy) {
        // A value is remembered as a box, whose bytes every reader copies out.
        let (ret, value) = match ret {
            CTy::Scalar(r) => (r, None),
            CTy::Agg(i) => {
                debug_assert!(
                    !self.values.get(i).has_refs,
                    "mixed-ref value layout {} cannot be remembered in a const",
                    self.values.get(i).c_ty
                );
                (Repr::Ref, Some((i, self.cty(ret).to_owned())))
            }
        };
        let n = ix(id);
        let name = names::placeholder(n);
        self.statics.decl(
            "static em_const",
            &format!("em_c{n}"),
            Some(&init_list([
                "0",
                "{0}",
                if ret == Repr::Ref { "true" } else { "false" },
                "NULL",
                names::string_literal(f.name.as_bytes()).as_str(),
            ])),
        );
        let cell = format!("&em_c{n}");
        let enter = format!("!{}", call("em_const_enter", [cell.as_str(), "&w"]));
        let leave = call("em_const_leave", [cell.as_str(), "w"]);
        let init = call(&format!("{name}_init"), [""; 0]);
        out.static_func(&self.signature(id, f, ""), |w| {
            w.decl("em_word", "w", None);
            if let Some((i, c_ty)) = &value {
                w.if_begin(&enter);
                w.decl(c_ty, "ready", Some("{0}"));
                w.if_("w.p != NULL", |w| {
                    w.assign("ready", &unboxed(c_ty, "w.p"));
                    w.stmt(&call("em_drop", ["w.p"]));
                });
                w.ret(Some("ready"));
                w.end();
                w.decl(c_ty, "v", Some(&init));
                w.assign("w.l", "0");
                let boxed = self.box_of("v", *i);
                w.if_("em_defect == NULL", |w| w.assign("w.p", &boxed));
                w.stmt(&leave);
                // `em_const_leave` keeps one reference and leaves the caller's: the box has no
                // other owner here.
                w.if_("w.p != NULL", |w| w.stmt(&call("em_drop", ["w.p"])));
                w.ret(Some("v"));
            } else if ret == Repr::Void {
                w.if_return(&enter, None);
                w.stmt(&init);
                w.assign("w.l", "0");
                w.stmt(&leave);
            } else {
                let a = acc(ret);
                w.if_return(&enter, Some(&format!("w.{a}")));
                w.decl(cty(ret), "v", Some(&init));
                w.assign("w.l", "0");
                w.assign(&format!("w.{a}"), "v");
                w.stmt(&leave);
                w.ret(Some("v"));
            }
        });
        self.consts.push(id);
    }

    fn seq(&mut self, cx: &mut Cx<'_>, id: SeqId, y: Option<&Yield>) {
        let mark = cx.static_trail.len();
        let saved_agg_loads = std::mem::take(&mut cx.seq_agg_loads);
        let f = cx.f;
        let seq = &f.seqs[id];
        let mut done = None;
        let mut returned = false;
        for (i, &s) in seq.stmts.iter().enumerate() {
            if done == Some(s) {
                continue;
            }
            if let Some(append) = owned_append(f, &seq.stmts[i..]) {
                let parts = append.parts.iter().map(|o| self.operand(o)).collect();
                let e = concat_call("em_string_concat_owned", parts);
                cx.w.assign(&var(append.dst), &e);
                done = Some(append.drop);
                continue;
            }
            if i + 1 == seq.stmts.len() && self.tail_call(cx, s, &seq.term) {
                returned = true;
                break;
            }
            self.stmt(cx, s);
        }
        if !returned {
            self.term(cx, &seq.term, y);
        }
        cx.seq_agg_loads = saved_agg_loads;
        while cx.static_trail.len() > mark {
            if let Some(v) = cx.static_trail.pop() {
                cx.static_vars.remove(&v);
            }
        }
    }

    fn term(&mut self, cx: &mut Cx<'_>, term: &Term, y: Option<&Yield>) {
        match term {
            Term::Yield(v) => {
                let Some(y) = y else {
                    self.internal(format!("yield without a target in {}", cx.f.name));
                    return;
                };
                if let (Some(dst), Some(v)) = (y.dst, v) {
                    let v = self.operand(v);
                    cx.w.assign(&var(dst), &v);
                    cx.release_var_views(dst);
                }
                if !y.falls {
                    cx.goto(&y.end);
                }
            }
            Term::Return(vs) => match &vs[..] {
                [] => cx.dummy_return(),
                [v] => {
                    let v = self.operand(v);
                    cx.release_views();
                    cx.w.ret(Some(&v));
                }
                vs => {
                    let vs: Vec<String> = vs.iter().map(|v| self.operand(v)).collect();
                    cx.release_views();
                    let ty = self.ret_cty(cx.f);
                    cx.w.ret(Some(&format!("({ty}){{{}}}", vs.join(", "))));
                }
            },
            Term::Fail(v) => {
                let v = self.operand(v);
                cx.w.assign("em_failure", &v);
                cx.dummy_return();
            }
            Term::Break { label, value } => {
                let Some(target) = cx.labels.get(label).cloned() else {
                    self.internal(format!("break to an unknown label in {}", cx.f.name));
                    return;
                };
                if let (Some(dst), Some(v)) = (target.dst, value) {
                    let v = self.operand(v);
                    cx.w.assign(&var(dst), &v);
                    cx.release_var_views(dst);
                }
                cx.goto(&target.end);
            }
            Term::Recur(args) => {
                let Some((vars, head)) = cx.loops.last().cloned() else {
                    self.internal(format!("recur outside a loop in {}", cx.f.name));
                    return;
                };
                // Parallel assignment: the new values may read the old ones.
                let values: Vec<String> = args.iter().map(|a| self.operand(a)).collect();
                cx.w.block_begin();
                for (i, &v) in vars.iter().enumerate() {
                    let ty = self.ty_cty(cx.f.vars[v].ty).to_owned();
                    cx.w.decl(&ty, &format!("t{i}"), Some(&values[i]));
                }
                for &v in &vars {
                    cx.release_var_views(v);
                }
                for (i, &v) in vars.iter().enumerate() {
                    cx.w.assign(&var(v), &format!("t{i}"));
                }
                cx.goto(&head);
                cx.w.end();
            }
            Term::Unwind => cx.dummy_return(),
            Term::Unreachable => cx.w.stmt("em_unreachable()"),
            Term::Defect(..) => self.internal(format!("defect left in {}", cx.f.name)),
        }
    }

    /// Emits `body` into a separate writer (to decide afterwards whether a label before it is
    /// used).
    fn capture(&mut self, cx: &mut Cx<'_>, body: impl FnOnce(&mut Self, &mut Cx<'_>)) -> Writer {
        let aside = cx.w.aside();
        let saved = std::mem::replace(&mut cx.w, aside);
        body(self, cx);
        std::mem::replace(&mut cx.w, saved)
    }

    fn stmt(&mut self, cx: &mut Cx<'_>, id: StmtId) {
        let f = cx.f;
        match &f.stmts[id] {
            Stmt::Let {
                dst,
                dsts,
                value,
                on_defect,
                on_suspend,
            } => {
                // Lowering runs the calls that may wait in place where a function does not suspend.
                if !f.suspends && emela_lir::may_suspend(value) {
                    self.internal(format!("a call that may wait in {}", f.name));
                }
                cx.cell = f.reuse.get(&id).copied();
                cx.view_slot = cx.view_slots.get(&id).copied();
                match value {
                    Value::Call {
                        callee: Callee::Direct(g),
                        args,
                        ..
                    } if !dsts.is_empty() => self.call_results(cx, dsts, *g, args),
                    _ => self.value(cx, *dst, value),
                }
                if cx.cell.take().is_some() {
                    self.internal(format!("a value that takes no cell in {}", f.name));
                }
                if cx.view_slot.take().is_some() {
                    self.internal(format!(
                        "a view slot was not consumed by its coercion in {}",
                        f.name
                    ));
                }
                if on_suspend.is_some() || Self::may_mutate_agg_array(f, value) {
                    cx.seq_agg_loads.clear();
                }
                if let Some(edge) = on_suspend {
                    self.suspend_edge(cx, edge, *dst);
                }
                let skip_defect = matches!(
                    value,
                    Value::Call {
                        callee: Callee::Direct(g),
                        ..
                    } if self.c_external_cannot_defect(&self.m.functions[*g])
                );
                if let Some(landing) = on_defect
                    && !skip_defect
                {
                    cx.w.if_begin("em_defect != NULL");
                    self.seq(cx, *landing, None);
                    cx.w.end();
                }
                let on_fail = match value {
                    Value::Call { on_fail, .. } | Value::Fiber { on_fail, .. } => on_fail,
                    _ => &None,
                };
                match on_fail {
                    Some(OnFail::Handle { error, body }) => {
                        cx.w.if_begin("em_failure != NULL");
                        cx.w.assign(&var(*error), "em_failure");
                        cx.w.assign("em_failure", "NULL");
                        self.seq(cx, *body, None);
                        cx.w.end();
                    }
                    Some(_) => self.internal(format!("Flow IR failure edge in {}", f.name)),
                    None => {}
                }
                for d in f.stmts[id].defs() {
                    cx.release_var_views(d);
                }
            }
            Stmt::If {
                dst,
                cond,
                then,
                else_,
            } => {
                let y = Yield::new(*dst, stmt_label(id, "end"));
                let cond = self.operand(cond);
                cx.w.if_begin(&cond);
                self.seq(cx, *then, Some(&y));
                cx.w.else_begin();
                self.seq(cx, *else_, Some(&y.falling()));
                cx.w.end();
                cx.label(&y.end);
                cx.seq_agg_loads.clear();
            }
            Stmt::Switch {
                dst,
                on,
                cases,
                default,
            } => {
                let y = Yield::new(*dst, stmt_label(id, "end"));
                let scrutinee = match on {
                    // A value held by value has one constructor, so its tag is 0.
                    SwitchOn::Tag(v) if self.values.index(f.vars[*v].ty).is_some() => {
                        "0".to_owned()
                    }
                    SwitchOn::Tag(v) if f.vars[*v].repr == Repr::Ref => call("em_tag", [var(*v)]),
                    SwitchOn::Tag(v) | SwitchOn::Lit(v) => var(*v),
                };
                cx.w.switch_begin(&scrutinee);
                for case in cases {
                    // Several keys of one case share its body: C lists their labels one after
                    // the other before it.
                    for key in &case.keys[..case.keys.len() - 1] {
                        cx.w.case_label(&self.case_key(key));
                    }
                    let key = self.case_key(&case.keys[case.keys.len() - 1]);
                    cx.w.case_begin(&key);
                    self.seq(cx, case.body, Some(&y));
                    cx.w.end();
                }
                match default {
                    Some(d) => {
                        cx.w.default_begin();
                        self.seq(cx, *d, Some(&y));
                        cx.w.end();
                    }
                    None => cx.w.default_stmt("em_unreachable()"),
                }
                cx.w.switch_end();
                cx.label(&y.end);
                cx.seq_agg_loads.clear();
            }
            Stmt::Loop {
                dst,
                vars,
                inits,
                body,
            } => {
                for &v in vars {
                    cx.release_var_views(v);
                }
                for (&v, init) in vars.iter().zip(inits) {
                    let init = self.operand(init);
                    cx.w.assign(&var(v), &init);
                }
                let y = Yield::new(*dst, stmt_label(id, "end")).falling();
                let head = stmt_label(id, "head");
                cx.loops.push((vars.clone(), head.clone()));
                let text = self.capture(cx, |e, cx| {
                    cx.w.block_begin();
                    e.seq(cx, *body, Some(&y));
                    cx.w.end();
                });
                cx.loops.pop();
                cx.label(&head);
                cx.w.append(text);
                cx.label(&y.end);
                for &v in vars {
                    cx.release_var_views(v);
                }
                cx.seq_agg_loads.clear();
            }
            Stmt::Block { dst, label, body } => {
                let y = Yield::new(*dst, stmt_label(id, "end"));
                cx.labels.insert(*label, y.clone());
                cx.w.block_begin();
                self.seq(cx, *body, Some(&y.falling()));
                cx.w.end();
                cx.label(&y.end);
                cx.seq_agg_loads.clear();
            }
            Stmt::Protect { .. } => self.internal(format!("protect left in {}", f.name)),
            Stmt::Dup(v) => self.count(cx, "em_dup", *v),
            Stmt::Drop(v) => {
                cx.release_var_views(*v);
                if let Some(unpack) = f.unpacks.get(&id) {
                    self.unpack(cx, *v, unpack);
                    return;
                }
                // Drop specialisation (C3/PR-027): a value whose payload holds no reference and
                // whose type has no finalizer gives its block back without walking it.
                let op = match cx.f.drop_kinds.get(&id) {
                    Some(&DropKind::Cell(slots)) => {
                        Self::emit_cell_drop(cx, *v, slots);
                        return;
                    }
                    Some(DropKind::Block) => "em_drop_block",
                    Some(DropKind::Static) => return,
                    Some(DropKind::Generic) | None => "em_drop",
                };
                self.count(cx, op, *v);
            }
        }
    }

    /// A suspension edge: when the value came back suspended, the function pushes a frame with
    /// the state and the saved variables onto the continuation and returns. Its resume point,
    /// where the frame's entry jumps with the input, is right after (before the landings).
    fn suspend_edge(&mut self, cx: &mut Cx<'_>, edge: &Suspend, dst: Option<VarId>) {
        let f = cx.f;
        let Some(name) = cx.machine.clone() else {
            self.internal(format!(
                "a suspension edge outside a state machine in {}",
                f.name
            ));
            return;
        };
        let mut refs = vec![false, false, true];
        refs.extend(edge.saved.iter().map(|&v| f.vars[v].repr == Repr::Ref));
        let desc = self.desc(DescKey {
            tag: 0,
            enum_id: -1,
            name: display_name(&f.name).to_owned(),
            show: None,
            refs,
            value_size: 0,
        });
        cx.w.if_begin("em_suspending");
        let frame = call(
            "em_frame_new",
            [
                format!("&em_d{desc}"),
                format!("{name}_resume"),
                edge.state.to_string(),
                edge.saved.len().to_string(),
            ],
        );
        cx.w.decl("em_ref", "fr", Some(&frame));
        for (i, &v) in edge.saved.iter().enumerate() {
            let w = self.word(f, &Operand::Var(v));
            set_slot(&mut cx.w, "fr", &(i + 3).to_string(), &w);
        }
        cx.w.stmt("em_frame_push(fr)");
        cx.dummy_return();
        cx.w.end();
        cx.w.label_at_margin(&format!("em_r{}", edge.state));
        cx.resumes.push(ResumePoint {
            state: edge.state,
            saved: edge
                .saved
                .iter()
                .map(|&v| {
                    let layout = self.values.index(f.vars[v].ty);
                    if let Some(i) = layout {
                        debug_assert!(
                            !self.values.get(i).has_refs,
                            "mixed-ref value layout {} cannot be saved in a suspension frame",
                            self.values.get(i).c_ty
                        );
                    }
                    (v, layout.map(|i| self.values.get(i).c_ty.clone()))
                })
                .collect(),
            dst,
        });
    }

    /// `dst = <expression>;`, or the expression alone without a destination.
    fn assign(cx: &mut Cx<'_>, dst: Option<VarId>, expr: &str) {
        match dst {
            Some(d) => cx.w.assign(&var(d), expr),
            None => cx.w.stmt(expr),
        }
    }

    /// `(em_word){.i = x}` for a slot: a scalar, or a box of a value held by value.
    fn word(&mut self, f: &Function, o: &Operand) -> String {
        let ct = self.ct(Self::operand_ty(f, o));
        let v = self.operand(o);
        match ct {
            CTy::Scalar(r) => word_of(r, &v),
            CTy::Agg(i) => format!("(em_word){{.p = {}}}", self.box_of(&v, i)),
        }
    }

    /// `em_dup(v)` or `em_drop(v)`: a scalar-only value layout owns no references so counting is
    /// a no-op; a mixed-ref value layout counts each of its `em_ref` leaf members directly.
    fn count(&mut self, cx: &mut Cx<'_>, op: &str, v: VarId) {
        match self.values.index(cx.f.vars[v].ty) {
            None => cx.w.stmt(&call(op, [var(v)])),
            Some(i) => {
                let layout = self.values.get(i);
                if layout.has_refs {
                    let child_op = if op == "em_dup" { "em_dup" } else { "em_drop" };
                    let base = var(v);
                    for member in layout.all_ref_members() {
                        cx.w.stmt(&call(child_op, [format!("{base}.{member}")]));
                    }
                }
            }
        }
    }

    /// Releases an unused reuse `cell` of `slots` fields, dropping any kept boxed scalar-value
    /// slots first when `cell != NULL`.
    fn emit_cell_drop(cx: &mut Cx<'_>, cell: VarId, slots: usize) {
        if let Some(info) = cx.cells.get(&cell)
            && !info.kept_boxed.is_empty()
        {
            let kept = info.kept_boxed.clone();
            let c = var(cell);
            cx.w.if_(&format!("{c} != NULL"), |w| {
                for slot_idx in kept {
                    w.stmt(&call("em_drop_block", [slot(&c, slot_idx, Repr::Ref)]));
                }
                w.stmt(&call("em_cell_free", [c.clone(), slots.to_string()]));
            });
            return;
        }
        cx.w.stmt(&call("em_cell_drop", [var(cell), slots.to_string()]));
    }

    /// Allocates an object of `desc` with `args` in its slots (consumed: the IR passes their
    /// references on).
    fn alloc(
        &mut self,
        cx: &mut Cx<'_>,
        dst: Option<VarId>,
        desc: usize,
        desc_key: Option<&DescKey>,
        first: Option<String>,
        args: &[Operand],
    ) {
        let n = args.len() + usize::from(first.is_some());
        let target = match dst {
            Some(d) => var(d),
            None => {
                self.internal(format!("allocation without a destination in {}", cx.f.name));
                return;
            }
        };
        let desc_expr = format!("&em_d{desc}");
        let n_str = n.to_string();
        if let Some(cell) = cx.cell.take() {
            if first.is_none()
                && let Some(info) = cx.cells.get(&cell).cloned()
            {
                let same_desc = desc_key
                    .is_some_and(|k| info.desc.as_ref() == Some(&CellDesc::User(k.clone())));
                let f = cx.f;
                let mut slot_unchanged = vec![false; args.len()];
                let mut any_unchanged = false;
                for (k, a) in args.iter().enumerate() {
                    let is_kept = info.kept_boxed.contains(&k);
                    if let Operand::Var(x) = a
                        && cx.view_source.get(x) == Some(&(info.src, k))
                    {
                        let unchanged = match self.ct(f.vars[*x].ty) {
                            CTy::Scalar(_) => same_desc && !is_kept,
                            CTy::Agg(_) => is_kept,
                        };
                        if unchanged {
                            slot_unchanged[k] = true;
                            any_unchanged = true;
                        }
                    }
                }
                if !info.kept_boxed.is_empty() || (same_desc && any_unchanged) {
                    debug_assert!(info.kept_boxed.iter().all(|&k| k < args.len()));
                    let c = var(cell);
                    let words: Vec<String> = args.iter().map(|a| self.word(f, a)).collect();
                    cx.w.if_begin(&call("EM_LIKELY", [format!("{c} != NULL")]));
                    cx.w.assign(&target, &c);
                    if !same_desc {
                        cx.w.assign(&format!("{target}->hdr.u.h.aux"), "0");
                        cx.w.assign(&format!("{target}->hdr.desc"), &desc_expr);
                    }
                    for (k, w) in words.iter().enumerate() {
                        if slot_unchanged[k] {
                            continue;
                        }
                        if info.kept_boxed.contains(&k) {
                            cx.w.stmt(&call("em_drop_block", [slot(&target, k, Repr::Ref)]));
                        }
                        set_slot(&mut cx.w, &target, &k.to_string(), w);
                    }
                    cx.w.else_begin();
                    cx.w.assign(&target, &call("em_alloc", [&desc_expr, &n_str]));
                    for (k, w) in words.iter().enumerate() {
                        set_slot(&mut cx.w, &target, &k.to_string(), w);
                    }
                    cx.w.end();
                    return;
                }
            }
            let new = call("em_alloc_in", [var(cell), desc_expr, n_str]);
            cx.w.assign(&target, &new);
        } else {
            let new = call("em_alloc", [desc_expr, n_str]);
            cx.w.assign(&target, &new);
        }
        let mut slot_idx = 0;
        if let Some(first) = first {
            set_slot(&mut cx.w, &target, "0", &first);
            slot_idx = 1;
        }
        for a in args {
            let w = self.word(cx.f, a);
            set_slot(&mut cx.w, &target, &slot_idx.to_string(), &w);
            slot_idx += 1;
        }
    }

    /// Which slots of an object made from `args` hold references. Taken from the arguments'
    /// representations: after monomorphisation they are fixed per type.
    fn refs_of(f: &Function, args: &[Operand]) -> Vec<bool> {
        args.iter()
            .map(|a| Self::operand_repr(f, a) == Repr::Ref)
            .collect()
    }

    /// `dst = (struct){args}`: a record or tuple held by value, without an allocation.
    fn aggregate(&mut self, cx: &mut Cx<'_>, dst: Option<VarId>, i: usize, args: &[Operand]) {
        // If `opt::reuse` threaded a heap cell to this constructor (possible for mixed-ref value
        // layouts since `reuse` treats them as heap cells), give back the unused cell cleanly.
        if let Some(cell) = cx.cell.take() {
            Self::emit_cell_drop(cx, cell, args.len());
        }
        let Some(d) = dst else {
            self.internal(format!("aggregate without a destination in {}", cx.f.name));
            return;
        };
        let values: Vec<String> = args.iter().map(|o| self.operand(o)).collect();
        let init = self.values.get(i).init(values.into_iter());
        let c_ty = self.values.get(i).c_ty.clone();
        cx.w.assign(&var(d), &format!("({c_ty}){init}"));
        if !self.values.get(i).has_refs {
            cx.agg_ctors.insert(d, args.to_vec());
        }
    }

    /// A `drop` that takes its value apart (`opt::reuse`, [`Unpack`]).
    ///
    /// It is written out here, where cc sees the count of a cell with few references (a list cell,
    /// `Some`) and what becomes of it. For a cell with [`UNPACK_CALL`] references to release, those
    /// releases are most of the code, and the runtime makes them (`em_unpack`).
    fn unpack(&mut self, cx: &mut Cx<'_>, v: VarId, unpack: &Unpack) {
        let f = cx.f;
        if let Some(i) = self.values.index(f.vars[v].ty) {
            // A value-layout struct is uniquely owned by this local and has no heap cell.
            // Moved fields were already read into their view variables, which take over ownership
            // of their references; drop only the unmoved `rest` fields' references and null out
            // any reuse cell variable so downstream `em_alloc_in` / `em_cell_drop` fall back.
            let base = var(v);
            let layout = self.values.get(i);
            for &slot_idx in &unpack.rest {
                for member in layout.field_ref_members(slot_idx) {
                    cx.w.stmt(&call("em_drop", [format!("{base}.{member}")]));
                }
            }
            if let Some(cell) = unpack.cell {
                cx.w.assign(&var(cell), "NULL");
            }
            return;
        }
        let v = var(v);
        // A slot read into a value held by value holds a box of it, which nothing took over.
        let (boxed, moved): (Vec<_>, Vec<_>) = unpack.moved.iter().partition(|&&(_, x)| {
            if let Some(j) = self.values.index(f.vars[x].ty) {
                debug_assert!(
                    !self.values.get(j).has_refs,
                    "mixed-ref value layout {} cannot be boxed in a heap cell",
                    self.values.get(j).c_ty
                );
                true
            } else {
                false
            }
        });
        let mut rest = unpack.rest.clone();
        rest.extend(boxed.iter().map(|&(slot, _)| slot));
        if let Some(cell) = unpack.cell
            && let Some(info) = cx.cells.get(&cell)
            && !info.kept_boxed.is_empty()
        {
            rest.retain(|slot_idx| !info.kept_boxed.contains(slot_idx));
        }
        rest.sort_unstable();
        if let ([(slot, _)], None) = (&moved[..], unpack.cell)
            && rest.len() >= UNPACK_CALL
        {
            cx.w.stmt(&call("em_unpack", [v, slot.to_string()]));
            return;
        }
        cx.w.if_begin(&call("em_unique", [v.clone()]));
        for i in rest {
            cx.w.stmt(&call("em_drop", [slot(&v, i, Repr::Ref)]));
        }
        match unpack.cell {
            Some(cell) => cx.w.assign(&var(cell), &v),
            None => {
                cx.w.stmt(&call("em_cell_free", [v.clone(), unpack.slots.to_string()]))
            }
        }
        cx.w.else_begin();
        for (_, x) in moved {
            cx.w.stmt(&call("em_dup", [var(x)]));
        }
        cx.w.stmt(&call("em_drop_shared", [v]));
        if let Some(cell) = unpack.cell {
            cx.w.assign(&var(cell), "NULL");
        }
        cx.w.end();
    }

    /// The representation of the first type argument of the enum type `ty` (`Exit[A, E]`,
    /// `Option[A]`), of the elements of the array type `ty`, or of the value of the function type
    /// `ty`.
    fn inner_repr(&self, ty: TypeId) -> Repr {
        match self.core().ty(ty) {
            Type::Enum(_, args) => args.first().map_or(Repr::Void, |&a| self.repr(a)),
            Type::Array(elem) => self.repr(*elem),
            Type::Fn(ft) => self.repr(ft.ret),
            _ => Repr::Ref,
        }
    }

    /// The C representation of the elements of an array of `elem_ty`, derived from the shared
    /// [`ArrayElementForm`]. A shared inline form is used when the C backend holds the element
    /// type by value as an all-scalar struct; mixed-ref layouts and other types stay words.
    fn elem_storage(&self, elem_ty: TypeId) -> ElemStorage {
        let refs = self.repr(elem_ty) == Repr::Ref;
        if self.values.enabled()
            && let Some(index) = self.values.index(elem_ty)
            && !self.values.get(index).has_refs
            && let ArrayElementForm::Inline(layout) =
                ArrayElementForm::of_element(self.core(), elem_ty)
        {
            return ElemStorage::Inline { index, layout };
        }
        ElemStorage::Word { refs }
    }

    fn array_elem_storage(&self, array_ty: TypeId) -> ElemStorage {
        match self.core().ty(array_ty) {
            Type::Array(elem) => self.elem_storage(*elem),
            _ => ElemStorage::Word { refs: false },
        }
    }

    fn elem_storage_of(&self, f: &Function, o: &Operand) -> ElemStorage {
        self.array_elem_storage(Self::operand_ty(f, o))
    }

    /// The `ref` argument of a word array read, which is told whether its elements are references
    /// instead of reading that from the array's descriptor (`emela_runtime.h`). Arrays are typed,
    /// so the element type of the variable settles it; `arr` is the rendered array operand, which
    /// is used only when it is not a variable. A read of an array whose elements are held by value
    /// does not come here: it takes the `_agg` path, which copies the element out.
    fn elem_refs(&self, f: &Function, args: &[Operand], arr: &str) -> String {
        match args.first() {
            Some(Operand::Var(v)) if self.inner_repr(f.vars[*v].ty) == Repr::Ref => {
                "true".to_owned()
            }
            Some(Operand::Var(_)) => "false".to_owned(),
            // There is no array constant, so this is not reached today; reading the descriptor in
            // the argument is what the runtime did before the flag existed.
            _ => format!("EM_ARRAY_REFS({arr})"),
        }
    }

    /// The descriptor of an array of `ty` (values are held inline; other elements are words,
    /// references or not).
    fn array_of(&mut self, ty: Option<TypeId>) -> String {
        match ty.map(|ty| self.array_elem_storage(ty)) {
            Some(ElemStorage::Inline { layout, .. }) => {
                let n = self.array_desc(&layout);
                format!("&em_ad{n}")
            }
            Some(ElemStorage::Word { refs: true }) => "&em_desc_array_ref".to_owned(),
            _ => "&em_desc_array_val".to_owned(),
        }
    }

    /// The descriptor of the box of an inline element, as a C expression.
    fn elem_desc(&mut self, layout: &ArrayElementLayout) -> String {
        let n = self.elem_layout_desc(layout);
        format!("&em_d{n}")
    }

    /// An operation on a cause or of `Rootstock.Kernel`: a call of the runtime. The runtime moves
    /// values of any type, so it is told their representation.
    fn fiber(&mut self, cx: &mut Cx<'_>, dst: Option<VarId>, op: FiberOp, args: &[Operand]) {
        let f = cx.f;
        let a: Vec<String> = args.iter().map(|o| self.operand(o)).collect();
        let arg_ty = |i: usize| match args.get(i) {
            Some(Operand::Var(v)) => Some(f.vars[*v].ty),
            _ => None,
        };
        let (name, n) = match op {
            FiberOp::CauseKind { .. } => ("em_cause_kind", 1),
            FiberOp::CauseToString => ("em_cause_to_string", 1),
            FiberOp::CauseRaise { .. } => ("em_cause_raise", 1),
            FiberOp::Kernel(op) => match op {
                KernelOp::Capture { .. } => {
                    let repr = arg_ty(0).map_or(Repr::Void, |t| self.inner_repr(t));
                    let args = [a[0].as_str(), repr_code(repr)];
                    return Self::assign(cx, dst, &call("em_kernel_capture", args));
                }
                KernelOp::Code => ("em_kernel_code", 1),
                KernelOp::RunCode => ("em_kernel_run_code", 1),
                KernelOp::Stop => ("em_kernel_stop", 0),
                KernelOp::Launch => ("em_kernel_launch", 1),
                KernelOp::Enter => ("em_kernel_enter", 1),
                KernelOp::Interruption { .. } => ("em_kernel_interruption", 0),
                KernelOp::IsInterruption => ("em_kernel_is_interruption", 1),
                KernelOp::Recast { .. } => unreachable!("not in the Flow IR"),
                KernelOp::AddNote => ("em_kernel_add_note", 2),
                KernelOp::Copy => ("em_kernel_copy", 1),
                KernelOp::Marks => ("em_kernel_marks", 2),
                KernelOp::WhenDone => ("em_kernel_when_done", 2),
                KernelOp::Cancel => ("em_kernel_cancel", 1),
                KernelOp::Later => ("em_kernel_later", 1),
            },
        };
        Self::assign(cx, dst, &call(name, &a[..n]));
    }

    fn nullary_id(&mut self, desc: usize) -> usize {
        match self.nullary.get(&desc) {
            Some(&n) => n,
            None => {
                let n = self.nullary.len();
                self.nullary.insert(desc, n);
                self.statics.decl(
                    "static em_hdr",
                    &format!("em_n{n}"),
                    Some(&format!("EM_STATIC_HDR(&em_d{desc})")),
                );
                n
            }
        }
    }

    fn static_closure_id(&mut self, function: FnId) -> usize {
        match self.closures.get(&function) {
            Some(&n) => n,
            None => {
                let n = self.closures.len();
                self.closures.insert(function, n);
                let desc = self.desc(DescKey {
                    tag: 0,
                    enum_id: -1,
                    name: display_name(&self.m.functions[function].name).to_owned(),
                    show: None,
                    refs: vec![false],
                    value_size: 0,
                });
                let fn_word = format!("{{.fn = (em_fnptr){}}}", names::placeholder(ix(function)));
                self.statics.decl(
                    "static struct { em_hdr hdr; em_word fn; }",
                    &format!("em_k{n}"),
                    Some(&init_list([format!("EM_STATIC_HDR(&em_d{desc})"), fn_word])),
                );
                n
            }
        }
    }

    fn call(&mut self, cx: &mut Cx<'_>, dst: Option<VarId>, callee: &Callee, args: &[Operand]) {
        let f = cx.f;
        let a: Vec<String> = args.iter().map(|o| self.operand(o)).collect();
        match callee {
            Callee::Direct(g) => {
                let e = call(&names::placeholder(ix(*g)), &a);
                Self::assign(cx, dst, &e);
            }
            Callee::Indirect(c) => {
                let Type::Fn(fty) = self.core().ty(f.vars[*c].ty) else {
                    self.internal(format!(
                        "calling a value that is not a function in {}",
                        f.name
                    ));
                    return;
                };
                let ret = self.ct(fty.ret);
                let e = self.closure_call(&var(*c), ret, f, args, &a);
                Self::assign(cx, dst, &e);
            }
            Callee::Op {
                handler,
                effect,
                op,
            } => {
                let def = &self.core().effects[*effect].ops[*op];
                let ret = self.ct(def.ret);
                let h = var(*handler);
                let closure = slot(&h, op + 1, Repr::Ref);
                cx.w.block_begin();
                let e = self.closure_call(&closure, ret, f, args, &a);
                Self::assign(cx, dst, &e);
                cx.w.end();
            }
        }
    }

    /// Returns the struct of a call whose results the function returns as they are, so that a C
    /// compiler can still make it a tail call. `false` if the statement is not such a call.
    fn tail_call(&mut self, cx: &mut Cx<'_>, id: StmtId, term: &Term) -> bool {
        let f = cx.f;
        let Stmt::Let {
            dsts,
            value:
                Value::Call {
                    callee: Callee::Direct(g),
                    args,
                    on_fail: None,
                    ..
                },
            on_defect: None,
            on_suspend: None,
            ..
        } = &f.stmts[id]
        else {
            return false;
        };
        let forwards = matches!(term, Term::Return(vs)
            if vs.len() == dsts.len() && vs.iter().zip(dsts).all(|(v, d)| *v == Operand::Var(*d)));
        if dsts.len() < 2
            || !forwards
            || cx.view_slot_count > 0
            || self.ret_cty(f) != self.ret_cty(&self.m.functions[*g])
        {
            return false;
        }
        let a: Vec<String> = args.iter().map(|o| self.operand(o)).collect();
        cx.w.ret(Some(&call(&names::placeholder(ix(*g)), &a)));
        true
    }

    /// Calls a function that returns the parts of its value ([`Function::results`]).
    fn call_results(&mut self, cx: &mut Cx<'_>, dsts: &[VarId], g: FnId, args: &[Operand]) {
        let a: Vec<String> = args.iter().map(|o| self.operand(o)).collect();
        let e = call(&names::placeholder(ix(g)), &a);
        if let &[dst] = dsts {
            return cx.w.assign(&var(dst), &e);
        }
        cx.w.block_begin();
        let ty = self.ret_cty(&self.m.functions[g]);
        cx.w.decl(&ty, "r", Some(&e));
        for (i, &dst) in dsts.iter().enumerate() {
            cx.w.assign(&var(dst), &format!("r.r{i}"));
        }
        cx.w.end();
    }

    /// Calls the closure record `closure` with itself as the environment, then `args`. The C
    /// function pointer is cast to the types of this call: a parameter or result held by value is
    /// the struct, like a direct call.
    fn closure_call(
        &self,
        closure: &str,
        ret: CTy,
        f: &Function,
        args: &[Operand],
        a: &[String],
    ) -> String {
        if let CTy::Agg(i) = ret {
            debug_assert!(
                !self.values.get(i).has_refs,
                "mixed-ref value layout {} cannot be returned by a closure call",
                self.values.get(i).c_ty
            );
        }
        let mut params = vec!["em_ref".to_owned()];
        params.extend(args.iter().map(|o| {
            let ct = self.ct(Self::operand_ty(f, o));
            if let CTy::Agg(i) = ct {
                debug_assert!(
                    !self.values.get(i).has_refs,
                    "mixed-ref value layout {} cannot be passed to a closure call",
                    self.values.get(i).c_ty
                );
            }
            self.cty(ct).to_owned()
        }));
        let mut call_args = vec![closure.to_owned()];
        call_args.extend(a.iter().cloned());
        format!(
            "(({} (*)({}))em_closure_fn({closure}))({})",
            self.cty(ret),
            params.join(", "),
            call_args.join(", ")
        )
    }
}

/// The runtime's constant for a representation (`EM_REPR_I32`).
fn repr_code_of(t: CTy) -> &'static str {
    repr_code(t.repr())
}

fn repr_code(r: Repr) -> &'static str {
    match r {
        Repr::I32 => "EM_REPR_I32",
        Repr::I64 => "EM_REPR_I64",
        Repr::F64 => "EM_REPR_F64",
        Repr::Ref => "EM_REPR_REF",
        Repr::Void => "EM_REPR_VOID",
    }
}

fn prim(op: PrimOp, ty: PrimTy, a: &[String]) -> String {
    let bin = |sym: &str| format!("({} {sym} {})", a[0], a[1]);
    match ty {
        // The result is known to fit, so this is the signed arithmetic of C, which may not
        // overflow: the C compiler then sees that `b + i` moves by one when `i` does.
        PrimTy::Pos => bin(op.symbol()),
        PrimTy::I32 | PrimTy::I64 => {
            let p = if ty == PrimTy::I32 { "em_i" } else { "em_l" };
            match op {
                PrimOp::Add => format!("{p}add({}, {})", a[0], a[1]),
                PrimOp::Sub => format!("{p}sub({}, {})", a[0], a[1]),
                PrimOp::Mul => format!("{p}mul({}, {})", a[0], a[1]),
                PrimOp::Div => format!("{p}div({}, {})", a[0], a[1]),
                PrimOp::Rem => format!("{p}rem({}, {})", a[0], a[1]),
                PrimOp::Neg => format!("{p}neg({})", a[0]),
                PrimOp::Not => format!("(!{})", a[0]),
                _ => bin(op.symbol()),
            }
        }
        // An unsigned value is its bits in the signed C type of its representation
        // (`emela_lir::repr_of`). Unsigned arithmetic in C wraps modulo 2^n, so the operations
        // run on the unsigned type of the width and the result goes back as bits; a UInt8 keeps
        // its low 8 bits, taken while the value is unsigned so that it fits the signed type
        // before the conversion. The divisor is not 0 (the Heap IR tests it first).
        PrimTy::U8 | PrimTy::U32 | PrimTy::U64 => {
            let (s, u) = if ty == PrimTy::U64 {
                ("int64_t", "uint64_t")
            } else {
                ("int32_t", "uint32_t")
            };
            let mask = if ty == PrimTy::U8 { " & 0xFF" } else { "" };
            let arith =
                |sym: &str| format!("(({s})(((({u}){}) {sym} (({u}){})){mask}))", a[0], a[1]);
            match op {
                PrimOp::Add => arith("+"),
                PrimOp::Sub => arith("-"),
                PrimOp::Mul => arith("*"),
                PrimOp::Div => format!("(({s})(({u}){} / ({u}){}))", a[0], a[1]),
                PrimOp::Rem => format!("(({s})(({u}){} % ({u}){}))", a[0], a[1]),
                PrimOp::Not => format!("(!{})", a[0]),
                PrimOp::Neg => unreachable!("unary minus on an unsigned type is a compile error"),
                _ => format!("(({u}){} {} ({u}){})", a[0], op.symbol(), a[1]),
            }
        }
        PrimTy::F64 => match op {
            PrimOp::Rem => format!("em_fmod({}, {})", a[0], a[1]),
            // The operand may be a negative constant, and `--` is the decrement operator.
            PrimOp::Neg => format!("(-({}))", a[0]),
            PrimOp::Not => format!("(!{})", a[0]),
            _ => bin(op.symbol()),
        },
        PrimTy::String => match op {
            PrimOp::Eq => format!("em_str_eq({}, {})", a[0], a[1]),
            PrimOp::Ne => format!("(!em_str_eq({}, {}))", a[0], a[1]),
            _ => format!("(em_str_cmp({}, {}) {} 0)", a[0], a[1], op.symbol()),
        },
    }
}
