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

use emela_core::{Builtin, EnumId, FiberOp, HostModule, HostRef, KernelOp, Type, TypeId};
use emela_lir::analysis::owned_append::owned_append;
use emela_lir::{
    ArrayElementForm, ArrayElementLayout, Callee, CaseKey, Const, DropKind, FnId, Function,
    LabelId, Module, OnFail, Operand, PrimOp, PrimTy, Repr, RuntimeOp, SeqId, Stage, Stmt, StmtId,
    Suspend, SwitchOn, Term, Unpack, Value, VarId, enum_repr, repr_of,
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
    let mut e = Emitter {
        m,
        fn_names: m
            .functions
            .iter()
            .map(|(id, f)| names::function(ix(id), &f.name))
            .collect(),
        values: if values {
            Values::new(m)
        } else {
            Values::none(m)
        },
        descs: FxHashMap::default(),
        array_descs: FxHashMap::default(),
        lits: FxHashMap::default(),
        nullary: FxHashMap::default(),
        closures: FxHashMap::default(),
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

struct Emitter<'m> {
    m: &'m Module,
    /// The C names of the functions. The text has a [`names::placeholder`] in their place.
    fn_names: Vec<String>,
    /// The types that are held by value, and their C structs.
    values: Values<'m>,
    descs: FxHashMap<DescKey, usize>,
    /// The descriptor of an array of inline values, by `value_size` (the only field that differs
    /// between them).
    array_descs: FxHashMap<u32, usize>,
    lits: FxHashMap<Vec<u8>, usize>,
    /// Static objects of constructors without fields, by descriptor.
    nullary: FxHashMap<usize, usize>,
    /// Static closure records without captures, by function.
    closures: FxHashMap<FnId, usize>,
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
            if self.values.index(f.vars[*x].ty).is_some()
                && self.values.index(f.vars[*d].ty).is_none()
                && f.vars[*d].repr == Repr::Ref
            {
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
            CTy::Agg(i) => self.values.get(i).init(std::iter::empty()),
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
        let desc = self.layout_desc(i);
        call(
            "em_box_value",
            [format!("&{value}"), format!("&em_d{desc}")],
        )
    }

    /// The value of layout `i` in the box `boxed` (`EM_UNBOX`), the inverse of [`Self::box_of`].
    fn unboxed(&self, i: usize, boxed: &str) -> String {
        unboxed(&self.values.get(i).c_ty, boxed)
    }

    /// The descriptor of a box of layout `i` (the shape it would have as a heap object).
    fn layout_desc(&mut self, i: usize) -> usize {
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

    /// `RET name(PARAMS)`.
    fn signature(&self, id: FnId, f: &Function, suffix: &str) -> String {
        let params = f
            .params
            .iter()
            .map(|&p| param(self.ty_cty(f.vars[p].ty), &var(p)));
        signature(
            self.ty_cty(f.ret),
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

    /// A static string object.
    fn literal(&mut self, bytes: &[u8]) -> String {
        let n = match self.lits.get(bytes) {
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
        };
        format!("((em_ref)&em_s{n})")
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

    fn function(&mut self, out: &mut Writer, id: FnId, f: &Function) {
        let Some(body) = f.body else {
            self.internal(format!("fn {} has no body", f.name));
            return;
        };
        let ret = self.ct(f.ret);
        let machine = is_machine(f).then(|| names::placeholder(ix(id)));
        let (view_slots, views_by_source) = self.view_slots(f);
        let view_slot_count = view_slots.len();
        let mut cx = Cx {
            f,
            dummy: dummy(ret, &self.values),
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
        };
        self.seq(&mut cx, body, None);
        let sig = match &machine {
            Some(_) => self.machine_signature(id, f),
            None => self.signature(id, f, if f.constant { "_init" } else { "" }),
        };
        let locals: Vec<(String, String, String)> = f
            .vars
            .iter()
            .filter(|(v, _)| !f.params.contains(v))
            .map(|(v, data)| {
                (
                    self.ty_cty(data.ty).to_owned(),
                    var(v),
                    self.zero(self.ct(data.ty)),
                )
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
            CTy::Agg(i) => (Repr::Ref, Some((i, self.cty(ret).to_owned()))),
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
        let f = cx.f;
        let seq = &f.seqs[id];
        let mut done = None;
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
            self.stmt(cx, s);
        }
        self.term(cx, &seq.term, y);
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
            Term::Return(v) => match v {
                Some(v) => {
                    let v = self.operand(v);
                    cx.release_views();
                    cx.w.ret(Some(&v));
                }
                None => cx.dummy_return(),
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
                self.value(cx, *dst, value);
                if cx.cell.take().is_some() {
                    self.internal(format!("a value that takes no cell in {}", f.name));
                }
                if cx.view_slot.take().is_some() {
                    self.internal(format!(
                        "a view slot was not consumed by its coercion in {}",
                        f.name
                    ));
                }
                if let Some(edge) = on_suspend {
                    self.suspend_edge(cx, edge, *dst);
                }
                if let Some(landing) = on_defect {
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
                if let Some(d) = dst {
                    cx.release_var_views(*d);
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
            }
            Stmt::Block { dst, label, body } => {
                let y = Yield::new(*dst, stmt_label(id, "end"));
                cx.labels.insert(*label, y.clone());
                cx.w.block_begin();
                self.seq(cx, *body, Some(&y.falling()));
                cx.w.end();
                cx.label(&y.end);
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
                        cx.w.stmt(&call("em_cell_drop", [var(*v), slots.to_string()]));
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

    /// `em_dup(v)` or `em_drop(v)`, unless the value is held by value: then it owns no reference
    /// and there is nothing to count.
    fn count(&mut self, cx: &mut Cx<'_>, op: &str, v: VarId) {
        if self.values.index(cx.f.vars[v].ty).is_none() {
            cx.w.stmt(&call(op, [var(v)]));
        }
    }

    /// Allocates an object of `desc` with `args` in its slots (consumed: the IR passes their
    /// references on).
    fn alloc(
        &mut self,
        cx: &mut Cx<'_>,
        dst: Option<VarId>,
        desc: usize,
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
        let (desc, n) = (format!("&em_d{desc}"), n.to_string());
        let new = match cx.cell.take() {
            Some(cell) => call("em_alloc_in", [var(cell), desc, n]),
            None => call("em_alloc", [desc, n]),
        };
        cx.w.assign(&target, &new);
        let mut slot = 0;
        if let Some(first) = first {
            set_slot(&mut cx.w, &target, "0", &first);
            slot = 1;
        }
        for a in args {
            let w = self.word(cx.f, a);
            set_slot(&mut cx.w, &target, &slot.to_string(), &w);
            slot += 1;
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
        let Some(d) = dst else {
            self.internal(format!("aggregate without a destination in {}", cx.f.name));
            return;
        };
        let values: Vec<String> = args.iter().map(|o| self.operand(o)).collect();
        let init = self.values.get(i).init(values.into_iter());
        let c_ty = self.values.get(i).c_ty.clone();
        cx.w.assign(&var(d), &format!("({c_ty}){init}"));
    }

    /// A `drop` that takes its value apart (`opt::reuse`, [`Unpack`]).
    ///
    /// It is written out here, where cc sees the count of a cell with few references (a list cell,
    /// `Some`) and what becomes of it. For a cell with [`UNPACK_CALL`] references to release, those
    /// releases are most of the code, and the runtime makes them (`em_unpack`).
    fn unpack(&mut self, cx: &mut Cx<'_>, v: VarId, unpack: &Unpack) {
        let f = cx.f;
        let v = var(v);
        // A slot read into a value held by value holds a box of it, which nothing took over.
        let (boxed, moved): (Vec<_>, Vec<_>) = unpack
            .moved
            .iter()
            .partition(|&&(_, x)| self.values.index(f.vars[x].ty).is_some());
        let mut rest = unpack.rest.clone();
        rest.extend(boxed.iter().map(|&(slot, _)| slot));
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
    /// type by value (the same form as its struct layout); otherwise the elements stay words.
    fn elem_storage(&self, elem_ty: TypeId) -> ElemStorage {
        let refs = self.repr(elem_ty) == Repr::Ref;
        if self.values.enabled()
            && let Some(index) = self.values.index(elem_ty)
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

    fn nullary(&mut self, desc: usize) -> String {
        let n = match self.nullary.get(&desc) {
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
        };
        format!("((em_ref)&em_n{n})")
    }

    fn static_closure(&mut self, function: FnId) -> String {
        let n = match self.closures.get(&function) {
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
        };
        format!("((em_ref)&em_k{n})")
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
        let mut params = vec!["em_ref".to_owned()];
        params.extend(
            args.iter()
                .map(|o| self.ty_cty(Self::operand_ty(f, o)).to_owned()),
        );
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
