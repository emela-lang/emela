//! Monomorphization: a Core IR → Core IR pass that makes every function monomorphic. Lowering runs
//! it for build, run and test (`LowerInput::target`), so every backend gets monomorphic IR there.
//!
//! Starting from the roots, each function is copied once per instantiation it is used with
//! (worklist-driven, deduplicated by an interned key): the key is the function and its type
//! arguments with the type parameters of the caller already substituted, so it is fully concrete.
//! Type arguments of set type parameters (`R(f)` of `List.map`) are [`SetSummary`]s, so the key
//! includes whether the instantiating sets fail, suspend and need the evidence table. Inside a
//! copy those are known, so function types become exact ([`subst_type`]): a function value is
//! called with the evidence table exactly when it takes one. The worklist ends unless a function
//! calls itself, or a type contains itself, with larger and larger type arguments, which
//! [`endless`] recognizes.
//!
//! The pass works in two steps per expression, kept apart so that more can be added to each:
//!
//! 1. Types are instantiated ([`Subst`]): `Type::Param` in locals, return types, `ty_args`, lambda
//!    and list types, and the effects of capability types and evidence table keys that mention
//!    type parameters (`State[$modify.0]` becomes `State[Int]`).
//! 2. Call targets are rewritten ([`Mono::target`]): a direct call or a function value with type
//!    arguments becomes the copy for them. A trait function (`Module::dispatch`) becomes the copy
//!    of the impl function for the type its `Self` is instantiated with, or of its own default
//!    implementation, which is thus copied per type (spec 10.3). The function of a derived impl
//!    is generated for the type ([`derive`], spec 10.5).
//!
//! What changes besides types, because flags became exact:
//!
//! - A copy whose own R no longer needs the evidence table drops its evidence parameter, and calls
//!   to it drop the argument. Likewise lambdas and calls of function values.
//! - `fails` of a copy, and the marks of calls to it, come from the instantiated E.
//! - Evidence table keys added for a call to a generic function (`generic_ev` in lowering) belong
//!   to the callee, so they are instantiated with the call's type arguments.
//!
//! A call for another instantiation of the enclosing function, or a call of a trait function, is
//! resolved to a copy here, and that can be the very copy that contains the call. So the copies are
//! loopified at the end ([`crate::tail::loopify_copies`]). A self tail call whose type arguments
//! differ only in sets (the E and R of function values) stays in its copy as well: one copy is made
//! for the joined sets ([`Mono::joined_sets`]).
//!
//! Enums are not copied: their definitions stay generic, and their uses carry concrete type
//! arguments (`Type::Enum(id, args)`), from which backends compute field representations. A
//! capability type in a field that depends on the type parameters becomes a type parameter of its
//! own ([`capability`]), since the output has only concrete effect instances. Effects
//! are rebuilt: the output has each effect instance that is used once, keyed like lowering's
//! evidence table keys (the declaration and the type arguments without E and R).
//!
//! The keys, the worklist and the substitution do not depend on the shape of the Core tree, so
//! that the pass can later run on another IR (a flow IR) as well.
//!
//! # Why JS is monomorphized too
//!
//! Traits are then resolved in one place, here, and JS needs no dictionary passing of its own.
//! The C and WASM backends monomorphize the IR they receive again; on monomorphic IR that changes
//! neither names nor shapes (it starts from roots without type parameters and follows only calls
//! without type arguments), but for a self tail call that a pass made in between, which comes out
//! as a loop.
//!
//! Suspending copies from lowering (`name$suspend<bits>`) overlap with what set summaries say, but
//! stay: the bits that pick a copy and the `suspends` flag of a summary come from the same set, so
//! they cannot disagree, and since the key includes the summaries each copy is its own
//! instantiation.
//!
//! # Cost
//!
//! Measured on 2026-10-15 (release builds). On a generated program of 4000 functions, the part
//! reachable from main (1005 functions) took 6 ms; with every function as a root (4139, 35
//! generic, giving 4153) 23 ms, and `verify_monomorphic` 8 ms, against 1.3–1.5 s for type
//! checking, lowering and verification. For `emela build` of generated generic-heavy programs, the
//! JS output grew 4.6–5.1 times (shortening the names still leaves 4.3–4.8: it is the number of
//! copies, as each instantiation of `List.map` also copies `fold`, `reverse` and `reverse_onto`)
//! and the time 1.1–1.3 times; the programs in `examples/` changed by 0.97–1.14 times.

mod capability;
mod debug;
mod derive;
mod endless;

use std::collections::VecDeque;

use la_arena::ArenaMap;
use rustc_hash::{FxHashMap, FxHashSet};

use self::capability::{CapEnum, CapParams};
pub use self::endless::Generic;
use self::endless::{Growth, Walk};
use crate::intrinsics::Builtin;
use crate::ir::dump::type_name;
use crate::ir::typing::Typer;
use crate::ir::*;

/// Monomorphizes the module from its exported functions, a generic one instantiated at `Any`
/// ([`monomorphize_traced`]). Panics if the copies have no end ([`Monomorphized::endless`]).
pub fn monomorphize(m: &Module) -> Module {
    let mono = monomorphize_traced(m, &exported(m), &FxHashSet::default());
    assert_eq!(mono.endless, [], "copies without end");
    mono.module
}

/// The exported functions of `m`, the roots of a normal build.
pub(crate) fn exported(m: &Module) -> Vec<FnId> {
    m.functions
        .iter()
        .filter(|(_, f)| f.exported)
        .map(|(id, _)| id)
        .collect()
}

/// Monomorphizes the module from `roots` (the entry, test functions, every function for tests).
/// Returns the new module and, per root, its function in it.
///
/// A generic root that takes no arguments (a test or `main` whose inferred type has type
/// parameters, such as a test that joins a child fiber that only panics) is instantiated with
/// `Never` for its ordinary type parameters and the empty set for its set type parameters (see
/// `Mono::root_type_args`); the copy is not exported. A generic root that takes arguments has no sound
/// default instantiation (a caller could pass any type) and gives `None`: the caller reports it.
///
/// Panics if the copies have no end ([`Monomorphized::endless`]). Lowering has reported that for the
/// modules backends get.
pub fn monomorphize_from(m: &Module, roots: &[FnId]) -> (Module, Vec<Option<FnId>>) {
    let caps = capability::cap_params(m);
    let mut mono = Mono::new(m, caps.as_ref());
    let out_roots = roots
        .iter()
        .map(|&f| {
            let args = mono.root_type_args(f)?;
            Some(mono.target(f, &args).f)
        })
        .collect();
    mono.run(&FxHashSet::default());
    assert_eq!(mono.growth.endless, [], "copies without end");
    (mono.out, out_roots)
}

/// What [`monomorphize_traced`] returns.
pub struct Monomorphized {
    pub module: Module,
    /// Per root, its function in `module`.
    pub roots: Vec<FnId>,
    /// Per function of `module`, the function of the input it copies.
    pub origins: ArenaMap<FnId, FnId>,
    /// Trait functions called for a type without an impl, as `Show.show` and the type's name.
    /// The type checker accepts only types with an impl, so this guards against the two
    /// disagreeing: such a call reaches the trait function's body, which panics. A generic root
    /// instantiated at `Any` is an exported fn, whose parameters and return value are boundary
    /// types (E5101), so it gets no value of a type parameter to call a trait function on.
    pub missing_impls: Vec<(String, String)>,
    /// The definitions that need copies without end for each other, the ones that make the type
    /// arguments larger first. `module` is not finished if there are any.
    pub endless: Vec<Generic>,
}

/// Monomorphizes the module from `roots` (the exported functions or the test functions; lowering
/// runs it for build, run and test). Also tells which input function each output function copies,
/// so that what is found in the output can be reported at the source (E5001 in lowering).
///
/// Unlike [`monomorphize_from`], a generic root is instantiated whether or not it takes arguments.
/// It has no single instantiation, so it is instantiated for callers that see every value the same
/// way (the host, for an exported fn with a type parameter its boundary types do not use):
/// `Type::Any` for each type parameter, and for each set type parameter a set that fails and needs
/// the evidence table but does not suspend, the flags polymorphic lowering gives such a function.
/// The copy keeps the original name, whether it is exported and its host names.
///
/// `left` has the functions that [`crate::tail::loopify`] left for their copies to become loops.
pub fn monomorphize_traced(m: &Module, roots: &[FnId], left: &FxHashSet<FnId>) -> Monomorphized {
    let caps = capability::cap_params(m);
    let mut mono = Mono::new(m, caps.as_ref());
    let out_roots = roots.iter().map(|&f| mono.root(f)).collect();
    mono.run(left);
    Monomorphized {
        module: mono.out,
        roots: out_roots,
        origins: mono.origins,
        missing_impls: mono.missing_impls,
        endless: mono.growth.endless,
    }
}

impl Mono<'_> {
    /// The type arguments the root `f` is instantiated with, in the output's table: `Never` for an
    /// ordinary type parameter and the empty set for a set type parameter. `None` for a generic
    /// function that takes arguments (other than the evidence table).
    ///
    /// Sound for a root that takes no arguments and that nothing calls (the entry, a test), by
    /// parametricity. The body cannot make a value of an ordinary type parameter, and no argument
    /// brings one in, so no value of it exists at run time: it is the type of a result that never
    /// arrives (joining a child that only panics), which is what `Never` says, and `Never` may also
    /// stand for an error type (`fail` of a value that never arrives). A set type parameter stands
    /// for elements that only callers would add: what the body itself fails with or uses is already
    /// among the set's other elements, so the empty set (neither fails, suspends nor needs the
    /// evidence table) leaves the exact flags.
    fn root_type_args(&mut self, f: FnId) -> Option<Vec<TypeId>> {
        let m = self.m;
        let def = &m.functions[f];
        if def.type_params == 0 {
            return Some(Vec::new());
        }
        let inputs = def.params.len() - usize::from(m.takes_ev(f));
        if inputs > 0 {
            return None;
        }
        let empty = self.out.intern(Type::Set(SetSummary::default()));
        let args = (0..def.type_params)
            .map(|i| {
                if def.set_params.contains(&i) {
                    empty
                } else {
                    TypeId::NEVER
                }
            })
            .collect();
        Some(args)
    }
}

/// A copy of a function for one instantiation.
#[derive(Clone)]
struct Spec {
    old: FnId,
    args: Vec<TypeId>,
    new: FnId,
}

/// How to call a copy ([`Mono::target`]).
#[derive(Clone, Copy)]
struct Target {
    f: FnId,
    /// The original took the evidence table but the copy does not.
    drops_ev: bool,
    fails: bool,
    suspends: bool,
}

/// What an old local became in the copy being defined.
#[derive(Clone, Copy)]
enum NewLocal {
    Local(Local),
    /// A dropped evidence parameter: its uses become `()`.
    Unit,
}

struct Mono<'a> {
    m: &'a Module,
    out: Module,
    /// The enums with type parameters for capabilities ([`capability`]), if any.
    caps: Option<&'a FxHashMap<EnumId, CapEnum>>,
    /// Types of old expressions (the callees of indirect calls).
    typer: Typer<'a>,
    /// Copies by function and type arguments (the key).
    specs: FxHashMap<(FnId, Box<[TypeId]>), Target>,
    worklist: VecDeque<Spec>,
    /// Output functions → the input functions they copy.
    origins: ArenaMap<FnId, FnId>,
    names: FxHashSet<String>,
    /// Effect instances in the output, by declaration and erased type arguments.
    effects: FxHashMap<(String, Vec<TypeId>), EffectId>,
    /// Old effects without type parameters → their instance in the output.
    plain_effects: FxHashMap<EffectId, EffectId>,
    /// Whether a type of the output table mentions a capability type or an enum that gets type
    /// parameters for capabilities ([`capability`]), by ID (`None`: not known yet).
    has_handler: Vec<Option<bool>>,
    /// Types imported from `typer`'s extension of the old table.
    imported: FxHashMap<TypeId, TypeId>,
    /// Per copy being defined: its type arguments, old locals → new, and substituted types.
    args: Vec<TypeId>,
    locals: FxHashMap<Local, NewLocal>,
    memo: FxHashMap<TypeId, TypeId>,
    /// The variable types of the enclosing loops in the copy being defined, innermost last.
    loops: Vec<Vec<TypeId>>,
    /// See [`Monomorphized::missing_impls`].
    missing_impls: Vec<(String, String)>,
    /// Derived impl functions whose bodies are not generated yet ([`Mono::derived_target`]).
    derived_work: Vec<derive::DerivedSpec>,
    /// Error enums whose display ([`Mono::error_display`]) is decided.
    error_seen: FxHashSet<EnumId>,
    /// The functions showing values of a type that does not satisfy Show for `dbg`
    /// ([`Mono::debug_val`]), by type.
    debug_fns: FxHashMap<TypeId, FnId>,
    /// The entries of output functions that do not take the evidence table, for their use as
    /// values ([`Mono::ev_entry`]).
    ev_entries: FxHashMap<FnId, FnId>,
    /// Finds copies without end ([`endless`]).
    growth: Growth,
}

impl<'a> Mono<'a> {
    /// `caps` is [`capability::cap_params`] of `m`.
    fn new(m: &'a Module, caps: Option<&'a CapParams>) -> Self {
        // The same module with more effects and types.
        let m = caps.map_or(m, |c| &c.module);
        let out = Module {
            enums: m.enums.clone(),
            option: m.option,
            bundled_files: m.bundled_files.clone(),
            types: m.types.clone(),
            // For a later pass on the output (the C and WASM backends monomorphize again).
            trait_impls: m.trait_impls.clone(),
            show_trait: m.show_trait,
            http_service: m.http_service,
            ..Module::default()
        };
        Mono {
            m,
            out,
            caps: caps.map(|c| &c.enums),
            typer: Typer::new(m),
            specs: FxHashMap::default(),
            worklist: VecDeque::new(),
            origins: ArenaMap::default(),
            names: FxHashSet::default(),
            effects: FxHashMap::default(),
            plain_effects: FxHashMap::default(),
            has_handler: Vec::new(),
            imported: FxHashMap::default(),
            args: Vec::new(),
            locals: FxHashMap::default(),
            memo: FxHashMap::default(),
            loops: Vec::new(),
            missing_impls: Vec::new(),
            derived_work: Vec::new(),
            error_seen: FxHashSet::default(),
            debug_fns: FxHashMap::default(),
            ev_entries: FxHashMap::default(),
            growth: Growth::default(),
        }
    }

    /// Defines copies and derived impl functions until none is left, and loopifies them
    /// ([`crate::tail::loopify_copies`]); or until they are found to have no end.
    fn run(&mut self, left: &FxHashSet<FnId>) {
        self.map_enum_fields();
        while self.growth.endless.is_empty() {
            if let Some(spec) = self.worklist.pop_front() {
                self.define(spec);
            } else if let Some(d) = self.derived_work.pop() {
                self.define_derived(d);
            } else {
                crate::tail::loopify_copies(&mut self.out, &self.origins, left);
                break;
            }
        }
    }

    // ---- Step 1: types ----

    /// The enums are copied as they are, but the effects are numbered anew in the output
    /// ([`Mono::effect`]), so a capability field (`handler ReadFile`, `[effect.handler]`) is
    /// mapped to the output's effect. Type parameters of the enum stay, and those for its
    /// capabilities ([`capability`]) are added.
    fn map_enum_fields(&mut self) {
        for (&id, e) in self.caps.into_iter().flatten() {
            let def = &mut self.out.enums[id];
            def.params += e.caps.len();
            for (v, tys) in def.variants.iter_mut().zip(&e.fields) {
                v.tys.clone_from(tys);
            }
        }
        let ids: Vec<EnumId> = self.out.enums.iter().map(|(id, _)| id).collect();
        for id in ids {
            for v in 0..self.out.enums[id].variants.len() {
                let tys = self.out.enums[id].variants[v].tys.clone();
                if !tys.iter().any(|&t| self.has_handler(t)) {
                    continue;
                }
                let tys = tys.iter().map(|&t| self.ty(t)).collect();
                self.out.enums[id].variants[v].tys = tys;
            }
        }
        self.memo.clear();
    }

    /// `ty` of the old module with the current copy's type arguments substituted.
    fn ty(&mut self, ty: TypeId) -> TypeId {
        if let Some(&t) = self.memo.get(&ty) {
            return t;
        }
        let args = std::mem::take(&mut self.args);
        let t = subst_type(
            &mut Subst {
                mono: self,
                args: &args,
            },
            ty,
            &args,
        );
        self.args = args;
        self.memo.insert(ty, t);
        t
    }

    fn tys(&mut self, tys: &[TypeId]) -> Vec<TypeId> {
        tys.iter().map(|&t| self.ty(t)).collect()
    }

    /// The effect `e` of the old module seen with type arguments `args` (those of the function the
    /// effect's type parameters belong to).
    ///
    /// The type arguments of the instance name it and are not types of values, so the enums in
    /// them have only their own type arguments, without those for capabilities ([`capability`]).
    /// With them, `Node[Int]` and the instance `Cell[Node[Int]]` would need each other for
    /// `type Node[T](parent: use Cell[Node[T]])`.
    fn effect(&mut self, e: EffectId, args: &[TypeId]) -> EffectId {
        if let Some(&id) = self.plain_effects.get(&e) {
            return id;
        }
        let def = &self.m.effects[e];
        let new_args: Vec<TypeId> = def
            .args
            .iter()
            .map(|&t| {
                let t = subst_type(&mut KeySubst { mono: self, args }, t, args);
                self.without_caps(t)
            })
            .collect();
        let key_args: Vec<TypeId> = new_args
            .iter()
            .map(|&t| self.out.types.erase_sets(t))
            .collect();
        let key = (def.decl.clone(), key_args);
        let generic = def.args.iter().any(|&t| self.m.types.has_param(t));
        if let Some(&id) = self.effects.get(&key) {
            if !generic {
                self.plain_effects.insert(e, id);
            }
            return id;
        }
        let mut name = if generic {
            let names: Vec<String> = new_args
                .iter()
                .map(|&t| type_name(&self.out, &self.out.types, t))
                .collect();
            format!("{}[{}]", def.decl, names.join(", "))
        } else {
            def.name.clone()
        };
        while self.out.effects.iter().any(|(_, d)| d.name == name) {
            name.push('\'');
        }
        // Added before its operations, whose types might mention the effect itself.
        let label_of = def.label_of;
        let id = self.out.add_effect(EffectDef {
            name,
            decl: def.decl.clone(),
            args: new_args,
            ops: Vec::new(),
            label_of: None,
            display: def.display,
        });
        self.effects.insert(key, id);
        if !generic {
            self.plain_effects.insert(e, id);
        }
        let ops = def
            .ops
            .iter()
            .map(|op| {
                // An operation's own type parameters (only in built-in effects) stay.
                let a: &[TypeId] = if op.type_params == 0 { args } else { &[] };
                let mut s = Subst {
                    mono: self,
                    args: a,
                };
                OpDef {
                    params: op
                        .params
                        .iter()
                        .map(|&t| subst_type(&mut s, t, a))
                        .collect(),
                    ret: subst_type(&mut s, op.ret, a),
                    ..op.clone()
                }
            })
            .collect();
        self.out.effects[id].ops = ops;
        // The base of a label has no type parameters (E4201 and its restriction).
        self.out.effects[id].label_of = label_of.map(|b| self.effect(b, &[]));
        id
    }

    /// The effect `e` inside the copy being defined.
    fn effect_here(&mut self, e: EffectId) -> EffectId {
        let args = std::mem::take(&mut self.args);
        let id = self.effect(e, &args);
        self.args = args;
        id
    }

    /// The type arguments of the enum `id` in the output for its own type arguments `args`:
    /// followed by the capability types for them ([`capability`]). Unchanged if `args` has them.
    fn with_caps(&mut self, id: EnumId, mut args: Vec<TypeId>) -> Vec<TypeId> {
        let Some(e) = self.caps.and_then(|c| c.get(&id)) else {
            return args;
        };
        if args.len() != self.m.enums[id].params {
            return args;
        }
        let own = args.clone();
        for &cap in &e.caps {
            let mut s = Subst {
                mono: self,
                args: &own,
            };
            args.push(subst_type(&mut s, cap, &own));
        }
        args
    }

    /// The output type `ty` with only their own type arguments on the enums in it (the reverse of
    /// [`Mono::with_caps`]).
    fn without_caps(&mut self, ty: TypeId) -> TypeId {
        let Some(caps) = self.caps else {
            return ty;
        };
        if !self.has_handler(ty) {
            return ty;
        }
        let new = match self.out.ty(ty).clone() {
            Type::Enum(id, mut ts) => {
                if caps.contains_key(&id) {
                    ts.truncate(self.m.enums[id].params);
                }
                Type::Enum(id, self.all_without_caps(&ts))
            }
            Type::Tuple(ts) => Type::Tuple(self.all_without_caps(&ts)),
            Type::List(t) => Type::List(self.without_caps(t)),
            Type::Array(t) => Type::Array(self.without_caps(t)),
            Type::Cell(t) => Type::Cell(self.without_caps(t)),
            Type::Fn(f) => Type::Fn(FnType {
                params: self.all_without_caps(&f.params),
                ret: self.without_caps(f.ret),
                ..f
            }),
            _ => return ty,
        };
        self.out.intern(new)
    }

    fn all_without_caps(&mut self, tys: &[TypeId]) -> Vec<TypeId> {
        tys.iter().map(|&t| self.without_caps(t)).collect()
    }

    /// Whether the output type `ty` mentions a capability type, or an enum whose type arguments
    /// [`Mono::with_caps`] completes with capability types.
    fn has_handler(&mut self, ty: TypeId) -> bool {
        let i = ty.index();
        if self.has_handler.len() <= i {
            self.has_handler
                .resize(self.out.types.len().max(i + 1), None);
        }
        if let Some(b) = self.has_handler[i] {
            return b;
        }
        let b = match self.out.types[ty].clone() {
            Type::Handler(_) => true,
            Type::Enum(id, _) if self.caps.is_some_and(|c| c.contains_key(&id)) => true,
            Type::Tuple(ts) | Type::Enum(_, ts) => ts.iter().any(|&t| self.has_handler(t)),
            Type::List(t) | Type::Array(t) | Type::Cell(t) => self.has_handler(t),
            Type::Fn(f) => f.params.iter().any(|&t| self.has_handler(t)) || self.has_handler(f.ret),
            _ => false,
        };
        self.has_handler[i] = Some(b);
        b
    }

    /// A type of the old typer's table (which extends the old module's) in the output table.
    fn import(&mut self, ty: TypeId) -> TypeId {
        if ty.index() < self.m.types.len() {
            return ty;
        }
        if let Some(&t) = self.imported.get(&ty) {
            return t;
        }
        let new = match self.typer.ty(ty).clone() {
            Type::Tuple(ts) => Type::Tuple(ts.iter().map(|&t| self.import(t)).collect()),
            Type::List(t) => Type::List(self.import(t)),
            Type::Array(t) => Type::Array(self.import(t)),
            Type::Enum(id, ts) => Type::Enum(id, ts.iter().map(|&t| self.import(t)).collect()),
            Type::Cell(t) => Type::Cell(self.import(t)),
            Type::Set(s) => Type::Set(SetSummary {
                params: s.params.iter().map(|&t| self.import(t)).collect(),
                ..s
            }),
            Type::Fn(f) => Type::Fn(FnType {
                params: f.params.iter().map(|&t| self.import(t)).collect(),
                ret: self.import(f.ret),
                sets: f.sets.map(|s| FnSets {
                    errors: self.import(s.errors),
                    effects: self.import(s.effects),
                }),
                ..f
            }),
            t => t,
        };
        let t = self.out.intern(new);
        self.imported.insert(ty, t);
        t
    }

    // ---- Step 2: call targets ----

    /// The copy of the root `f`: its only instantiation, or for a generic `f` the one at
    /// [`Mono::uniform_args`], named and exported like `f`.
    fn root(&mut self, f: FnId) -> FnId {
        let old = &self.m.functions[f];
        if old.type_params == 0 {
            return self.target(f, &[]).f;
        }
        let args = self.uniform_args(f);
        let new = self.target(f, &args).f;
        let (name, exported, host_exports) =
            (old.name.clone(), old.exported, old.host_exports.clone());
        // Other copies of `f` have type arguments in their names, so the plain name is free.
        self.names.insert(name.clone());
        let copy = &mut self.out.functions[new];
        copy.name = name;
        copy.exported = exported;
        copy.host_exports = host_exports;
        new
    }

    /// Type arguments for a generic root ([`monomorphize_from`]): `Any`, or for a set type
    /// parameter a set that fails and needs the evidence table but does not suspend. That matches
    /// how lowering's original copy calls the functions it is given; a suspending copy
    /// (`List.map$suspend8`) is never a root.
    fn uniform_args(&mut self, f: FnId) -> Vec<TypeId> {
        let old = &self.m.functions[f];
        let types = &self.m.types;
        let mut sets = FxHashSet::default();
        for &p in &old.params {
            set_params(types, self.m.locals[p].ty, &mut sets);
        }
        set_params(types, old.ret, &mut sets);
        if let Some(s) = old.sets {
            set_params(types, s.errors, &mut sets);
            set_params(types, s.effects, &mut sets);
        }
        let set = self.out.intern(Type::Set(SetSummary {
            fails: true,
            suspends: false,
            ev: true,
            params: Vec::new(),
        }));
        (0..old.type_params)
            .map(|i| if sets.contains(&i) { set } else { TypeId::ANY })
            .collect()
    }

    /// The copy of `f` for the (already substituted) type arguments `args`, created on first use.
    /// For a trait function, the copy of the impl function for `Self` (`args[0]`), or of the
    /// default implementation when the impl does not define the function. The sets in `args` can be
    /// joined with others first ([`Self::joined_sets`]).
    fn target(&mut self, f: FnId, args: &[TypeId]) -> Target {
        if let Some(&t) = self.specs.get(&(f, args.into())) {
            return t;
        }
        if let Some(dispatch) = self.m.dispatch.get(&f) {
            if let Some((impl_fn, mut impl_args)) = self.pick_impl(f, dispatch, args) {
                impl_args.extend_from_slice(&args[1..]);
                let t = self.target(impl_fn, &impl_args);
                self.specs.insert((f, args.into()), t);
                return t;
            }
            if let Some(t) = self.derived_target(f, args) {
                self.specs.insert((f, args.into()), t);
                return t;
            }
            if !dispatch.default {
                let ty = type_name(&self.out, &self.out.types, args[0]);
                let missing = (self.m.functions[f].name.clone(), ty);
                if !self.missing_impls.contains(&missing) {
                    self.missing_impls.push(missing);
                }
            }
        }
        let joined = self.joined_sets(f, args);
        if joined != args {
            // Joined again there: the sets that a call passes on can depend on those it is for.
            let t = self.target(f, &joined);
            self.specs.insert((f, args.into()), t);
            return t;
        }
        let old = &self.m.functions[f];
        let old_ev = self.m.takes_ev(f);
        // The function's own E and R decide `fails` and the evidence table exactly once the set
        // type parameters are known.
        let (fails, ev) = match old.sets {
            Some(sets) => {
                let mut s = Subst { mono: self, args };
                let errors = subst_type(&mut s, sets.errors, args);
                let effects = subst_type(&mut s, sets.effects, args);
                let (Type::Set(e), Type::Set(r)) =
                    (&self.out.types[errors], &self.out.types[effects])
                else {
                    unreachable!("a function's E and R are sets");
                };
                (old.fails && e.fails, old_ev && r.ev)
            }
            None => (old.fails, old_ev),
        };
        let mut name = old.name.clone();
        if !args.is_empty() {
            let names: Vec<String> = args
                .iter()
                .map(|&t| type_name(&self.out, &self.out.types, t))
                .collect();
            name = format!("{name}[{}]", names.join(", "));
        }
        if !self.names.insert(name.clone()) {
            let mut i = 2;
            while !self.names.insert(format!("{name}#{i}")) {
                i += 1;
            }
            name = format!("{name}#{i}");
        }
        // The signature is made here, so that calls and references can be adapted to it before
        // the body is defined.
        let drops_ev = old_ev && !ev;
        let kept = old.params.len() - usize::from(drops_ev);
        let params = old.params[..kept]
            .iter()
            .map(|&p| {
                let data = &self.m.locals[p];
                let ty = subst_type(&mut Subst { mono: self, args }, data.ty, args);
                self.out.local(&data.hint, ty)
            })
            .collect();
        let ret = subst_type(&mut Subst { mono: self, args }, old.ret, args);
        let new = self.out.functions.alloc(Function {
            name,
            origin: old.origin.clone(),
            exported: old.exported && args.is_empty(),
            host_exports: if args.is_empty() {
                old.host_exports.clone()
            } else {
                Vec::new()
            },
            params,
            ret,
            type_params: 0,
            set_params: Vec::new(),
            fails,
            body: Expr::Lit(Lit::Unit),
            external: old.external.clone(),
            suspends: old.suspends,
            constant: old.constant,
            sets: None,
        });
        self.origins.insert(new, f);
        self.requested(new, Generic::Fn(f), args);
        let t = Target {
            f: new,
            drops_ev,
            fails,
            suspends: old.suspends,
        };
        self.specs.insert((f, args.into()), t);
        self.worklist.push_back(Spec {
            old: f,
            args: args.to_vec(),
            new,
        });
        t
    }

    /// `args` with their sets joined with those that `f` passes on when it calls itself in tail
    /// position for types that differ in nothing else.
    ///
    /// The E and R of a function value are type arguments, so `fn go(n: Int, f: fn() -> Int)` that
    /// calls itself with another function than `f` can need another instantiation, though no type
    /// differs. The two would call each other in tail position and consume stack
    /// (`[target.tail-call]`). One copy for the joined sets does for both, and its call of itself
    /// becomes a next iteration ([`crate::tail`]): a function value is called in the same way
    /// whatever its sets are ([`Mono::coerce`]), and what the tail calls fail with and use is in
    /// the E and R of `f` without the join. Nor do the sets inside the types, as in `Exit[Int, E]`,
    /// decide how a value is represented or which handler is used ([`TypeTable::erase_sets`]).
    fn joined_sets(&mut self, f: FnId, args: &[TypeId]) -> Vec<TypeId> {
        let mut joined = args.to_vec();
        for ty_args in crate::tail::self_tail_calls(self.m, f) {
            let next: Option<Vec<TypeId>> = (joined.iter().zip(ty_args))
                .map(|(&ty, &passed)| {
                    let passed = subst_type(&mut Subst { mono: self, args }, passed, args);
                    self.out.types.join_sets(ty, passed)
                })
                .collect();
            joined = next.unwrap_or(joined);
        }
        joined
    }

    /// The impl function of trait function `f` for `Self` = `args[0]`, and the impl's type
    /// arguments: what its type parameters stand for in `Self` (`Int` and `String` in
    /// `Pair[$0, $1]` for `Pair[Int, String]`).
    fn pick_impl(
        &self,
        f: FnId,
        dispatch: &Dispatch,
        args: &[TypeId],
    ) -> Option<(FnId, Vec<TypeId>)> {
        let self_ty = *args.first()?;
        // The trait function's type parameters are `Self` and its own; the impl function's are
        // the impl's and the same own ones.
        let own = self.m.functions[f].type_params.saturating_sub(1);
        dispatch.impls.iter().find_map(|&(pattern, impl_fn)| {
            let n = self.m.functions[impl_fn].type_params.saturating_sub(own);
            let mut bound = vec![None; n];
            self.bind_head(pattern, self_ty, &mut bound).then(|| {
                let args = bound
                    .into_iter()
                    .map(|t| t.unwrap_or(TypeId::UNIT))
                    .collect();
                (impl_fn, args)
            })
        })
    }

    /// Matches the impl's type `pattern` (of the input, with the impl's type parameters) against
    /// the type `actual` (of the output), binding the type parameters in `bound`.
    fn bind_head(&self, pattern: TypeId, actual: TypeId, bound: &mut [Option<TypeId>]) -> bool {
        match (self.m.ty(pattern), self.out.ty(actual)) {
            (Type::Param(i), _) => {
                if let Some(slot) = bound.get_mut(*i) {
                    *slot = Some(actual);
                }
                true
            }
            // `actual` may have more type arguments, for capabilities ([`capability`]). They
            // follow from the others.
            (Type::Enum(a, ps), Type::Enum(b, xs)) => {
                a == b
                    && ps.len() <= xs.len()
                    && ps
                        .iter()
                        .zip(xs)
                        .all(|(&p, &x)| self.bind_head(p, x, bound))
            }
            (Type::List(p), Type::List(x)) | (Type::Array(p), Type::Array(x)) => {
                self.bind_head(*p, *x, bound)
            }
            (Type::Tuple(ps), Type::Tuple(xs)) => {
                ps.len() == xs.len()
                    && ps
                        .iter()
                        .zip(xs)
                        .all(|(&p, &x)| self.bind_head(p, x, bound))
            }
            // The output table extends the input's, so a type without parameters has one ID.
            _ => pattern == actual,
        }
    }

    /// Defines the body of a copy.
    fn define(&mut self, spec: Spec) {
        let m = self.m;
        let old = &m.functions[spec.old];
        self.growth.current = Some(spec.new);
        self.args = spec.args;
        self.locals.clear();
        self.memo.clear();
        let new = &self.out.functions[spec.new];
        for (i, &p) in old.params.iter().enumerate() {
            let n = match new.params.get(i) {
                Some(&l) => NewLocal::Local(l),
                // The dropped evidence parameter.
                None => NewLocal::Unit,
            };
            self.locals.insert(p, n);
        }
        if old.external.is_some() {
            return;
        }
        let ret = new.ret;
        let body = self.expr(&old.body);
        let body = self.coerce(body, ret);
        self.out.functions[spec.new].body = body;
    }

    // ---- Adapting values to their slots ----

    /// `new` adapted to flow into a slot of type `slot`: `()` passed where there is no evidence
    /// table becomes the empty table, which the backends represent without allocating.
    ///
    /// Function values need no adapting: every function value takes the evidence table whatever
    /// its R (`Lowerer::ty_takes_ev`), so a value with a smaller R is already called as one with
    /// a larger R, also inside a list, a tuple or an enum (#717).
    fn coerce(&mut self, new: Expr, slot: TypeId) -> Expr {
        match new {
            Expr::Lit(Lit::Unit) if slot == TypeId::EVIDENCE => Expr::Provide {
                base: None,
                bindings: Vec::new(),
            },
            new => new,
        }
    }

    /// `f` itself if it takes the evidence table, otherwise its entry `f$ev`, created on first
    /// use: the same parameters plus the table, which it drops, calling `f` directly. A function
    /// value always takes the table (`Lowerer::ty_takes_ev`), so a function referenced as a value
    /// is referenced through its entry. The entry has no captures, so the value needs no
    /// allocation.
    fn ev_entry(&mut self, f: FnId) -> FnId {
        if self.out.takes_ev(f) {
            return f;
        }
        if let Some(&e) = self.ev_entries.get(&f) {
            return e;
        }
        let func = &self.out.functions[f];
        let (fname, origin, fparams, ret, fails, suspends) = (
            func.name.clone(),
            func.origin.clone(),
            func.params.clone(),
            func.ret,
            func.fails,
            func.suspends,
        );
        let mut params: Vec<Local> = fparams
            .iter()
            .map(|&p| {
                let data = &self.out.locals[p];
                let (hint, ty) = (data.hint.clone(), data.ty);
                self.out.local(&hint, ty)
            })
            .collect();
        let args = params.iter().map(|&p| Expr::Var(p)).collect();
        params.push(self.out.local("ev", TypeId::EVIDENCE));
        let name = self.fresh_name(format!("{fname}$ev"));
        let entry = self.out.functions.alloc(Function {
            name,
            origin,
            exported: false,
            host_exports: Vec::new(),
            params,
            ret,
            type_params: 0,
            set_params: Vec::new(),
            fails,
            body: Expr::Call {
                callee: Callee::Direct {
                    f,
                    ty_args: Vec::new(),
                },
                args,
                fails,
                suspends,
            },
            external: None,
            suspends,
            constant: false,
            sets: None,
        });
        if let Some(&old) = self.origins.get(f) {
            self.origins.insert(entry, old);
        }
        self.ev_entries.insert(f, entry);
        entry
    }

    // ---- The Core tree ----

    /// A new local for an old one being bound.
    fn bind(&mut self, l: Local) -> Local {
        let data = &self.m.locals[l];
        let ty = self.ty(data.ty);
        let new = self.out.local(&data.hint, ty);
        self.locals.insert(l, NewLocal::Local(new));
        new
    }

    /// The new local of an old one (bound earlier, or bound here if not).
    fn local(&mut self, l: Local) -> NewLocal {
        match self.locals.get(&l) {
            Some(&n) => n,
            None => NewLocal::Local(self.bind(l)),
        }
    }

    fn exprs(&mut self, es: &'a [Expr]) -> Vec<Expr> {
        es.iter().map(|e| self.expr(e)).collect()
    }

    /// Rewrites values flowing into slots of types `slots` ([`Mono::coerce`]); values past the end
    /// of `slots` are only rewritten.
    fn values(&mut self, es: &'a [Expr], slots: &[TypeId]) -> Vec<Expr> {
        es.iter()
            .enumerate()
            .map(|(i, e)| {
                let new = self.expr(e);
                match slots.get(i) {
                    Some(&slot) => self.coerce(new, slot),
                    None => new,
                }
            })
            .collect()
    }

    /// Rewrites a value flowing into a slot of type `slot`.
    fn value(&mut self, e: &'a Expr, slot: TypeId) -> Expr {
        let new = self.expr(e);
        self.coerce(new, slot)
    }

    fn local_tys(&self, ls: &[Local]) -> Vec<TypeId> {
        ls.iter().map(|&l| self.out.locals[l].ty).collect()
    }

    fn expr(&mut self, e: &'a Expr) -> Expr {
        match e {
            Expr::Lit(lit) => Expr::Lit(lit.clone()),
            Expr::Var(l) => match self.local(*l) {
                NewLocal::Local(n) => Expr::Var(n),
                NewLocal::Unit => Expr::Lit(Lit::Unit),
            },
            Expr::Fn { f, ty_args } => {
                let args = self.tys(ty_args);
                let f = self.target(*f, &args).f;
                Expr::Fn {
                    f: self.ev_entry(f),
                    ty_args: Vec::new(),
                }
            }
            Expr::Let { .. } => {
                // Walked in a loop, so long chains do not deepen the stack.
                let mut binds = Vec::new();
                let mut e = e;
                while let Expr::Let { var, value, body } = e {
                    let var = self.bind(*var);
                    let slot = self.out.locals[var].ty;
                    binds.push((var, self.value(value, slot)));
                    e = body;
                }
                let mut out = self.expr(e);
                for (var, value) in binds.into_iter().rev() {
                    out = Expr::Let {
                        var,
                        value: Box::new(value),
                        body: Box::new(out),
                    };
                }
                out
            }
            Expr::Call {
                callee,
                args,
                fails,
                suspends,
            } => self.call(callee, args, *fails, *suspends),
            Expr::Builtin {
                op: Builtin::ShowNested,
                ty_args,
                args,
            } => self.show_nested(ty_args, args),
            Expr::Builtin {
                op: op @ (Builtin::Dbg | Builtin::Inspect),
                ty_args,
                args,
            } => self.inspect(*op, ty_args, args),
            Expr::Builtin { op, ty_args, args } => Expr::Builtin {
                op: *op,
                ty_args: self.tys(ty_args),
                args: self.exprs(args),
            },
            Expr::Ctor {
                ctor,
                ty_args,
                args,
            } => {
                let ty_args = self.tys(ty_args);
                let ty_args = self.with_caps(ctor.enum_id, ty_args);
                let fields = self.out.variant(*ctor).tys.clone();
                let slots: Vec<TypeId> = fields
                    .iter()
                    .map(|&t| self.out.types.subst(t, &ty_args))
                    .collect();
                Expr::Ctor {
                    ctor: *ctor,
                    args: self.values(args, &slots),
                    ty_args,
                }
            }
            Expr::Field { base, ctor, index } => Expr::Field {
                base: Box::new(self.expr(base)),
                ctor: *ctor,
                index: *index,
            },
            Expr::Tuple(es) => Expr::Tuple(self.exprs(es)),
            Expr::List { elem, elems, tail } => {
                let elem = self.ty(*elem);
                let elems = self.values(elems, &vec![elem; elems.len()]);
                Expr::List {
                    elem,
                    elems,
                    tail: tail.as_ref().map(|t| Box::new(self.expr(t))),
                }
            }
            Expr::If { cond, then, else_ } => Expr::If {
                cond: Box::new(self.expr(cond)),
                then: Box::new(self.expr(then)),
                else_: Box::new(self.expr(else_)),
            },
            Expr::Match { scrutinee, arms } => Expr::Match {
                scrutinee: Box::new(self.expr(scrutinee)),
                arms: self.arms(arms),
            },
            Expr::Binary {
                op: op @ (BinOp::Eq | BinOp::Ne),
                ty: OpTy::Structural,
                lhs,
                rhs,
            } => {
                let t = self.typer.type_of(lhs);
                let t = self.import(t);
                let t = self.ty(t);
                let (a, b) = (self.expr(lhs), self.expr(rhs));
                self.structural_eq(*op, t, a, b)
            }
            Expr::Binary { op, ty, lhs, rhs } => Expr::Binary {
                op: *op,
                ty: *ty,
                lhs: Box::new(self.expr(lhs)),
                rhs: Box::new(self.expr(rhs)),
            },
            Expr::Unary { op, ty, operand } => Expr::Unary {
                op: *op,
                ty: *ty,
                operand: Box::new(self.expr(operand)),
            },
            Expr::Lambda {
                params,
                ty,
                body,
                suspends,
            } => {
                let new_ty = self.ty(*ty);
                let ps = params.iter().map(|&p| self.bind(p)).collect();
                let ret = match self.out.ty(new_ty) {
                    Type::Fn(f) => f.ret,
                    _ => TypeId::ANY,
                };
                let loops = std::mem::take(&mut self.loops);
                let body = self.value(body, ret);
                self.loops = loops;
                Expr::Lambda {
                    params: ps,
                    ty: new_ty,
                    body: Box::new(body),
                    suspends: *suspends,
                }
            }
            Expr::Concat(parts) => Expr::Concat(
                parts
                    .iter()
                    .map(|p| match p {
                        StrPart::Lit(s) => StrPart::Lit(s.clone()),
                        StrPart::Value(v, ty) => {
                            let ty = self.ty(*ty);
                            let v = self.expr(v);
                            self.show_part(v, ty)
                        }
                    })
                    .collect(),
            ),
            Expr::Loop { vars, inits, body } => {
                let new_vars: Vec<Local> = vars.iter().map(|&v| self.bind(v)).collect();
                let tys = self.local_tys(&new_vars);
                let inits = self.values(inits, &tys);
                self.loops.push(tys);
                let body = self.expr(body);
                self.loops.pop();
                Expr::Loop {
                    vars: new_vars,
                    inits,
                    body: Box::new(body),
                }
            }
            Expr::Recur(args) => {
                let tys = self.loops.last().cloned().unwrap_or_default();
                Expr::Recur(self.values(args, &tys))
            }
            Expr::Assert(a) => {
                let cond = match &a.cond {
                    AssertCond::Compare {
                        op,
                        op_ty,
                        ty,
                        lhs,
                        rhs,
                    } => {
                        let ty = self.ty(*ty);
                        let (lhs, rhs) = (self.expr(lhs), self.expr(rhs));
                        let compare = |m: &mut Self, l: Expr, r: Expr| {
                            if *op_ty == OpTy::Structural {
                                m.structural_eq(*op, ty, l, r)
                            } else {
                                Expr::Binary {
                                    op: *op,
                                    ty: *op_ty,
                                    lhs: Box::new(l),
                                    rhs: Box::new(r),
                                }
                            }
                        };
                        // The sides are shown only if their type satisfies Show (spec 13.2).
                        if !self.shows(ty) {
                            AssertCond::Bool(compare(self, lhs, rhs))
                        } else if let Some(show) =
                            self.m.traits.show.filter(|_| self.written_show(ty))
                        {
                            // Through the impl: the sides are bound first and shown if it fails.
                            let l = self.out.local("left", ty);
                            let r = self.out.local("right", ty);
                            let test = compare(self, Expr::Var(l), Expr::Var(r));
                            let failed = self.assert_failed(show, a, *op, ty, l, r);
                            return assert_bound(test, failed, (l, lhs), (r, rhs));
                        } else if *op_ty == OpTy::Structural
                            && let Some(eq) = self.m.traits.eq
                            && !self.structural(eq, ty, &mut Walk::default())
                        {
                            // Compared through Eq's impl and shown by the backend.
                            let l = self.out.local("left", ty);
                            let r = self.out.local("right", ty);
                            let decide = self.structural_eq(*op, ty, Expr::Var(l), Expr::Var(r));
                            let shown = Assert::shown(decide, *op, ty, (l, lhs), (r, rhs), &a.text);
                            return Assert::at(shown, a.location.clone());
                        } else {
                            AssertCond::Compare {
                                op: *op,
                                op_ty: *op_ty,
                                ty,
                                lhs,
                                rhs,
                            }
                        }
                    }
                    AssertCond::Shown {
                        cond,
                        op,
                        ty,
                        lhs,
                        rhs,
                    } => {
                        let ty = self.ty(*ty);
                        let cond = self.expr(cond);
                        let (lhs, rhs) = (self.expr(lhs), self.expr(rhs));
                        if !self.shows(ty) {
                            AssertCond::Bool(cond)
                        } else if let Some(show) =
                            self.m.traits.show.filter(|_| self.written_show(ty))
                            // The sides are variables bound before the assert (`Assert::shown`).
                            && let (Expr::Var(l), Expr::Var(r)) = (&lhs, &rhs)
                        {
                            let failed = self.assert_failed(show, a, *op, ty, *l, *r);
                            return Expr::If {
                                cond: Box::new(cond),
                                then: Box::new(Expr::Lit(Lit::Unit)),
                                else_: Box::new(failed),
                            };
                        } else {
                            AssertCond::Shown {
                                cond,
                                op: *op,
                                ty,
                                lhs,
                                rhs,
                            }
                        }
                    }
                    AssertCond::Bool(c) => AssertCond::Bool(self.expr(c)),
                };
                Expr::Assert(Box::new(Assert {
                    cond,
                    text: a.text.clone(),
                    location: a.location.clone(),
                }))
            }
            Expr::Fail(v) => {
                let ty = self.typer.type_of(v);
                let ty = self.import(ty);
                let ty = self.ty(ty);
                self.error_display(ty);
                Expr::Fail(Box::new(self.expr(v)))
            }
            Expr::Escape { body, arms } => Expr::Escape {
                body: Box::new(self.expr(body)),
                arms: self.arms(arms),
            },
            Expr::Use { ctx, effect } => Expr::Use {
                ctx: Box::new(self.expr(ctx)),
                effect: self.effect_here(*effect),
            },
            Expr::Provide { base, bindings } => self.provide(base.as_deref(), bindings, None),
            Expr::Handler { name, effect, ops } => Expr::Handler {
                name: name.clone(),
                effect: self.effect_here(*effect),
                ops: self.exprs(ops),
            },
            Expr::With { binds, body } => {
                let binds = binds
                    .iter()
                    .map(|b| {
                        let var = self.bind(b.var);
                        let slot = self.out.locals[var].ty;
                        let value = self.value(&b.value, slot);
                        WithBind {
                            var,
                            value,
                            release: b.release.as_ref().map(|r| Release {
                                handler: r.handler.clone(),
                                body: self.expr(&r.body),
                                mark: r.mark,
                            }),
                        }
                    })
                    .collect();
                Expr::With {
                    binds,
                    body: Box::new(self.expr(body)),
                }
            }
            Expr::Fiber { op, args } => Expr::Fiber {
                op: *op,
                args: self.exprs(args),
            },
        }
    }

    /// An evidence table extension. Keys mentioning type parameters belong to the function being
    /// defined, except in the table passed to a generic function (`callee` is then its type
    /// arguments), whose keys are the callee's (`generic_ev` in lowering).
    fn provide(
        &mut self,
        base: Option<&'a Expr>,
        bindings: &'a [(EffectId, Expr)],
        callee: Option<&[TypeId]>,
    ) -> Expr {
        // A base that was a dropped evidence parameter is no table at all.
        let base = base
            .map(|b| self.expr(b))
            .filter(|b| !matches!(b, Expr::Lit(Lit::Unit)));
        let bindings: Vec<(EffectId, Expr)> = bindings
            .iter()
            .map(|(e, h)| {
                let key = match callee {
                    Some(args) => self.effect(*e, args),
                    None => self.effect_here(*e),
                };
                (key, self.expr(h))
            })
            // Once instantiated, the callee's key is often the caller's (`State[$modify.0]` and
            // `State[Int]`), and binding the handler looked up from the base under its own key
            // changes nothing.
            .filter(|(key, h)| {
                !matches!((h, &base), (Expr::Use { ctx, effect }, Some(b)) if effect == key && **ctx == *b)
            })
            .collect();
        match base {
            Some(b) if bindings.is_empty() => b,
            base => Expr::Provide {
                base: base.map(Box::new),
                bindings,
            },
        }
    }

    /// `a == b` (or `!=`) on values of type `ty`, compared by structure (`OpTy::Structural`) when
    /// that gives what Eq gives, otherwise through `Eq.eq` (spec 10.3, 10.6). A non-structural
    /// `op_ty` is kept as is.
    fn structural_eq(&mut self, op: BinOp, ty: TypeId, a: Expr, b: Expr) -> Expr {
        let binary = |a: Expr, b: Expr| Expr::Binary {
            op,
            ty: OpTy::Structural,
            lhs: Box::new(a),
            rhs: Box::new(b),
        };
        let Some(eq) = self.m.traits.eq else {
            return binary(a, b);
        };
        if !matches!(op, BinOp::Eq | BinOp::Ne) || self.structural(eq, ty, &mut Walk::default()) {
            return binary(a, b);
        }
        let call = self.trait_call(eq, ty, vec![a, b]);
        if op == BinOp::Ne {
            Expr::Unary {
                op: UnOp::Not,
                ty: OpTy::Bool,
                operand: Box::new(call),
            }
        } else {
            call
        }
    }

    /// An interpolated value of type `ty`: shown by structure when that gives what Show gives,
    /// otherwise through `Show.show` (spec 10.3, 10.6).
    fn show_part(&mut self, v: Expr, ty: TypeId) -> StrPart {
        if let Some(show) = self.m.traits.show
            && !self.structural(show, ty, &mut Walk::default())
        {
            return StrPart::Value(self.trait_call(show, ty, vec![v]), TypeId::STRING);
        }
        StrPart::Value(v, ty)
    }

    /// A call of the Prelude's trait function `f` (pure, without the evidence table) for `Self` =
    /// `ty`.
    fn trait_call(&mut self, f: FnId, ty: TypeId, args: Vec<Expr>) -> Expr {
        let t = self.target(f, &[ty]);
        Expr::Call {
            callee: Callee::Direct {
                f: t.f,
                ty_args: Vec::new(),
            },
            args,
            fails: t.fails,
            suspends: t.suspends,
        }
    }

    /// Whether the trait function `f` (Eq.eq or Show.show) on `ty` gives what the structural
    /// operation gives (spec 10.6: types whose impls are all derived may be compared and shown by
    /// their structure). True for the impls the compiler and core provide
    /// (`Dispatch::structural`) and for derived impls (`mono/derive.rs`), when every part is so
    /// too. A type with an impl written in source is not. `walk` breaks cycles of
    /// recursive types. The answer has no meaning once the parts are found to have no end
    /// ([`endless`]).
    fn structural(&mut self, f: FnId, ty: TypeId, walk: &mut Walk) -> bool {
        if !self.growth.endless.is_empty() {
            return false;
        }
        // A part that is not structural ends the whole walk: this type has none so far.
        if walk.has_been_in(ty) {
            return true;
        }
        let parts: Vec<TypeId> = match self.out.ty(ty).clone() {
            Type::Int
            | Type::Int64
            | Type::UInt8
            | Type::UInt
            | Type::UInt64
            | Type::Float
            | Type::Bool
            | Type::String
            | Type::Unit
            | Type::Never
            | Type::Any => return true,
            // Their Eq, Ord and Show are written in `std/bytes.emel` and `std/array.emel`.
            Type::Bytes | Type::Array(_) => return false,
            Type::List(t) => vec![t],
            Type::Tuple(ts) => ts,
            Type::Enum(id, args) => {
                if self.out.enums[id].external {
                    return false;
                }
                let mut parts = Vec::new();
                for v in 0..self.out.enums[id].variants.len() {
                    for t in self.out.enums[id].variants[v].tys.clone() {
                        parts.push(self.out.types.subst(t, &args));
                    }
                }
                parts
            }
            _ => return false,
        };
        if let Some(dispatch) = self.m.dispatch.get(&f)
            && let Some((impl_fn, _)) = self.pick_impl(f, dispatch, &[ty])
            && !dispatch.structural.contains(&impl_fn)
        {
            return false;
        }
        self.enter(f, ty, walk);
        let ok = parts.into_iter().all(|t| self.structural(f, t, walk));
        walk.leave();
        ok
    }

    /// `dbg(x)` and `inspect(x)` (spec 10.6). A type whose display reaches no written Show impl
    /// ([`Mono::written_show`]) keeps the builtin, which shows the structure: what its Show gives,
    /// and for `dbg` of a type without Show, its constructed form. Otherwise `inspect` (which the
    /// type checker gives only types with Show) calls `Show.show`, and `dbg` prints with
    /// `Builtin::DebugPrint` the text of `Show.show`, or for a type that does not satisfy Show its
    /// constructed form with the parts that do shown through Show ([`Mono::debug_val`]).
    fn inspect(&mut self, op: Builtin, ty_args: &'a [TypeId], args: &'a [Expr]) -> Expr {
        let ty_args = self.tys(ty_args);
        let mut args = self.exprs(args);
        let ty = ty_args[0];
        let Some(show) = self.m.traits.show.filter(|_| self.written_show(ty)) else {
            return Expr::Builtin { op, ty_args, args };
        };
        let value = args.remove(0);
        if op == Builtin::Inspect {
            return self.trait_call(show, ty, vec![value]);
        }
        let v = self.out.local("value", ty);
        let text = if self.shows(ty) {
            self.trait_call(show, ty, vec![Expr::Var(v)])
        } else {
            let part = self.debug_val(ty, v);
            Expr::Concat(vec![part])
        };
        let shown = self.out.local("shown", TypeId::UNIT);
        let print = Expr::Builtin {
            op: Builtin::DebugPrint,
            ty_args: Vec::new(),
            args: vec![text],
        };
        Expr::Let {
            var: v,
            value: Box::new(value),
            body: Box::new(Expr::Let {
                var: shown,
                value: Box::new(print),
                body: Box::new(Expr::Var(v)),
            }),
        }
    }

    /// Whether `ty` satisfies Show (spec 10.6), what the debug display of `dbg`, assert and errors
    /// reaching the entry asks without the type checker.
    fn shows(&self, ty: TypeId) -> bool {
        self.m
            .show_trait
            .is_some_and(|show| self.satisfies(show, ty, &mut FxHashSet::default()))
    }

    /// Whether `ty` satisfies the trait `tr`: a written or derived impl for its head whose type
    /// parameters' constraints its type arguments satisfy (`impl Wrap[A: Eq]: Show` needs the
    /// argument's Eq), or the compiler's impls of Eq, Ord and Show for the basic types and tuples
    /// (spec 10.2, 10.5, 10.6). Function and capability types satisfy none. `seen` takes a
    /// recursive type to satisfy the trait inside itself.
    fn satisfies(
        &self,
        tr: TraitRef,
        ty: TypeId,
        seen: &mut FxHashSet<(TraitRef, TypeId)>,
    ) -> bool {
        // A type that does not satisfy its trait ends the whole search, so here none was found yet.
        if !seen.insert((tr, ty)) {
            return true;
        }
        let traits = &self.m.trait_impls[tr];
        let t = self.out.ty(ty);
        match t {
            Type::Never | Type::Any | Type::Set(_) => return true,
            Type::Fn(_)
            | Type::Handler(_)
            | Type::Evidence
            | Type::Cell(_)
            | Type::FiberScope
            | Type::Param(_) => return false,
            _ => {}
        }
        for (pattern, bounds) in &traits.impls {
            let mut bound = vec![None; bounds.len()];
            if !self.bind_head(*pattern, ty, &mut bound) {
                continue;
            }
            return bound.iter().zip(bounds).all(|(arg, traits)| {
                arg.is_none_or(|arg| traits.iter().all(|&b| self.satisfies(b, arg, seen)))
            });
        }
        let Some(op) = traits.builtin else {
            return false;
        };
        match t {
            Type::Float => op != DeriveOp::Compare,
            Type::Int
            | Type::Int64
            | Type::UInt8
            | Type::UInt
            | Type::UInt64
            | Type::Bool
            | Type::String
            | Type::Unit => true,
            Type::Tuple(ts) => ts.iter().all(|&t| self.satisfies(tr, t, seen)),
            _ => false,
        }
    }

    /// Whether the debug display of `ty` reaches a written Show impl (one not in
    /// `Dispatch::structural`): the type or a part of it (a field, an element) has one. Without
    /// one, the backends' display of the structure is the debug display (spec 10.6).
    fn written_show(&mut self, ty: TypeId) -> bool {
        let Some(show) = self.m.traits.show else {
            return false;
        };
        self.written_show_in(show, ty, &mut Walk::default())
    }

    fn written_show_in(&mut self, show: FnId, ty: TypeId, walk: &mut Walk) -> bool {
        // As in `structural`.
        if !self.growth.endless.is_empty() {
            return true;
        }
        if walk.has_been_in(ty) {
            return false;
        }
        let parts: Vec<TypeId> = match self.out.ty(ty).clone() {
            // Their only Show is the one written in `std/bytes.emel` and `std/array.emel`.
            Type::Bytes | Type::Array(_) => return true,
            Type::List(t) => vec![t],
            Type::Tuple(ts) => ts,
            Type::Enum(id, args) => {
                if let Some(dispatch) = self.m.dispatch.get(&show)
                    && let Some((impl_fn, _)) = self.pick_impl(show, dispatch, &[ty])
                    && !dispatch.structural.contains(&impl_fn)
                {
                    return true;
                }
                let mut parts = Vec::new();
                for v in 0..self.out.enums[id].variants.len() {
                    for t in self.out.enums[id].variants[v].tys.clone() {
                        parts.push(self.out.types.subst(t, &args));
                    }
                }
                parts
            }
            _ => return false,
        };
        self.enter(show, ty, walk);
        let found = parts
            .into_iter()
            .any(|t| self.written_show_in(show, t, walk));
        walk.leave();
        found
    }

    /// Records how a failure with an error of type `ty` is shown if it reaches the entry or a
    /// test (spec 14.3): by its Show, through the impl if written, or else by its name (not
    /// recorded).
    fn error_display(&mut self, ty: TypeId) {
        let Type::Enum(id, _) = *self.out.ty(ty) else {
            return;
        };
        if !self.out.enums[id].error || !self.error_seen.insert(id) {
            return;
        }
        // Already decided by an earlier pass, whose module this is.
        if let Some(&display) = self.m.error_display.get(&id) {
            let display = match display {
                ErrorDisplay::Impl(f) => ErrorDisplay::Impl(self.target(f, &[]).f),
                ErrorDisplay::Structure => ErrorDisplay::Structure,
            };
            self.out.error_display.insert(id, display);
            return;
        }
        if !self.shows(ty) {
            return;
        }
        let display = match self.m.traits.show.filter(|_| self.written_show(ty)) {
            Some(show) => ErrorDisplay::Impl(self.target(show, &[ty]).f),
            None => ErrorDisplay::Structure,
        };
        self.out.error_display.insert(id, display);
    }

    /// The defect of a failed comparison assert, showing the sides `l` and `r` through Show
    /// (spec 13.2), in the backends' message.
    fn assert_failed(
        &mut self,
        show: FnId,
        a: &Assert,
        op: BinOp,
        ty: TypeId,
        l: Local,
        r: Local,
    ) -> Expr {
        let head = if a.text.is_empty() {
            format!("left {} right", comparison_text(op))
        } else {
            a.text.clone()
        };
        let message = Expr::Concat(vec![
            StrPart::Lit(format!("assertion failed: {head}\n  left: ")),
            StrPart::Value(
                self.trait_call(show, ty, vec![Expr::Var(l)]),
                TypeId::STRING,
            ),
            StrPart::Lit("\n right: ".to_owned()),
            StrPart::Value(
                self.trait_call(show, ty, vec![Expr::Var(r)]),
                TypeId::STRING,
            ),
        ]);
        // The location stays outside the message (`[test.assert]`).
        let (op, args) = match &a.location {
            Some(location) => (
                Builtin::AssertFail,
                vec![message, Expr::Lit(Lit::String(location.clone()))],
            ),
            None => (Builtin::Panic, vec![message]),
        };
        Expr::Builtin {
            op,
            ty_args: Vec::new(),
            args,
        }
    }

    /// `String.show_nested(x)` (spec 10.6): `x` quoted for a String, otherwise `Show.show(x)`.
    fn show_nested(&mut self, ty_args: &'a [TypeId], args: &'a [Expr]) -> Expr {
        let ty = self.tys(ty_args)[0];
        let args = self.exprs(args);
        let show = self
            .m
            .traits
            .show
            .expect("lowering lowers Show.show for show_nested");
        if ty == TypeId::STRING {
            return Expr::Builtin {
                op: Builtin::ShowString,
                ty_args: Vec::new(),
                args,
            };
        }
        let t = self.target(show, &[ty]);
        Expr::Call {
            callee: Callee::Direct {
                f: t.f,
                ty_args: Vec::new(),
            },
            args,
            fails: t.fails,
            suspends: t.suspends,
        }
    }

    fn call(&mut self, callee: &'a Callee, args: &'a [Expr], fails: bool, suspends: bool) -> Expr {
        match callee {
            Callee::Direct { f, ty_args } => {
                let ty_args = self.tys(ty_args);
                let t = self.target(*f, &ty_args);
                let old_ev = self.m.takes_ev(*f);
                let slots = self.local_tys(&self.out.functions[t.f].params);
                let mut new_args = Vec::with_capacity(args.len());
                for (i, a) in args.iter().enumerate() {
                    let is_ev = old_ev && i + 1 == args.len();
                    if is_ev && t.drops_ev {
                        continue;
                    }
                    let new = match a {
                        Expr::Provide { base, bindings } if is_ev && !ty_args.is_empty() => {
                            self.provide(base.as_deref(), bindings, Some(&ty_args))
                        }
                        a => self.expr(a),
                    };
                    new_args.push(match slots.get(i) {
                        Some(&slot) => self.coerce(new, slot),
                        None => new,
                    });
                }
                Expr::Call {
                    callee: Callee::Direct {
                        f: t.f,
                        ty_args: Vec::new(),
                    },
                    args: new_args,
                    fails: t.fails,
                    suspends: t.suspends,
                }
            }
            Callee::Indirect(c) => {
                let old_ty = self.typer.type_of(c);
                let old_ty = self.import(old_ty);
                let old_ty = self.calling_type(old_ty);
                let new_ty = self.ty(old_ty);
                let new = match self.out.ty(new_ty) {
                    Type::Fn(b) => Some(b.clone()),
                    _ => None,
                };
                let callee = Callee::Indirect(Box::new(self.expr(c)));
                let (new_args, fails, suspends) = match new {
                    Some(b) => {
                        let mut slots = b.params.clone();
                        if b.ev {
                            slots.push(TypeId::EVIDENCE);
                        }
                        (
                            self.values(args, &slots),
                            fails && b.fails,
                            suspends && b.suspends,
                        )
                    }
                    None => (self.exprs(args), fails, suspends),
                };
                Expr::Call {
                    callee,
                    args: new_args,
                    fails,
                    suspends,
                }
            }
            Callee::Op {
                handler,
                effect,
                op,
                ty_args,
            } => {
                let handler = Box::new(self.expr(handler));
                let effect = self.effect_here(*effect);
                let ty_args = self.tys(ty_args);
                let slots: Vec<TypeId> = match self.out.effects[effect].ops.get(*op) {
                    Some(o) => o.params.clone(),
                    None => Vec::new(),
                };
                let slots: Vec<TypeId> = slots
                    .iter()
                    .map(|&t| self.out.types.subst(t, &ty_args))
                    .collect();
                Expr::Call {
                    args: self.values(args, &slots),
                    callee: Callee::Op {
                        handler,
                        effect,
                        op: *op,
                        ty_args,
                    },
                    fails,
                    suspends,
                }
            }
        }
    }

    /// The function type `ty`, imported from the typer, with `Any` for its parameter and return
    /// types that mention a capability type: what decides how a value of the type is called.
    ///
    /// The typer substitutes the type arguments of a generic definition without mapping effect
    /// instances, so the type of the field `run` of `type Box[T](run: fn(use Cell[T]) -> T)` names
    /// `Cell[A]` at every use. That instance is not one of the function being copied.
    fn calling_type(&mut self, ty: TypeId) -> TypeId {
        let Type::Fn(mut f) = self.out.ty(ty).clone() else {
            return ty;
        };
        for t in f.params.iter_mut().chain([&mut f.ret]) {
            if self.has_handler(*t) {
                *t = TypeId::ANY;
            }
        }
        self.out.intern(Type::Fn(f))
    }

    fn arms(&mut self, arms: &'a [Arm]) -> Vec<Arm> {
        arms.iter()
            .map(|arm| Arm {
                pat: self.pat(&arm.pat),
                guard: arm.guard.as_ref().map(|g| self.expr(g)),
                body: self.expr(&arm.body),
            })
            .collect()
    }

    fn pat(&mut self, p: &Pat) -> Pat {
        match p {
            Pat::Wild => Pat::Wild,
            Pat::Bind(l) => Pat::Bind(self.bind(*l)),
            Pat::Lit(lit) => Pat::Lit(lit.clone()),
            Pat::Ctor { ctor, fields } => Pat::Ctor {
                ctor: *ctor,
                fields: fields.iter().map(|f| self.pat(f)).collect(),
            },
            Pat::Tuple(ps) => Pat::Tuple(ps.iter().map(|q| self.pat(q)).collect()),
            Pat::List { elems, rest } => Pat::List {
                elems: elems.iter().map(|q| self.pat(q)).collect(),
                rest: rest.as_ref().map(|r| Box::new(self.pat(r))),
            },
        }
    }
}

/// The type table of the output during substitution with `args`: capability types of effects
/// that mention type parameters become their instances.
struct Subst<'m, 'a, 's> {
    mono: &'m mut Mono<'a>,
    args: &'s [TypeId],
}

impl TypeStore for Subst<'_, '_, '_> {
    fn table(&self) -> &TypeTable {
        &self.mono.out.types
    }

    fn intern_type(&mut self, ty: Type) -> TypeId {
        self.mono.out.intern(ty)
    }

    fn may_change(&mut self, ty: TypeId) -> bool {
        self.mono.out.types.has_param(ty) || self.mono.has_handler(ty)
    }

    fn map_effect(&mut self, effect: EffectId) -> EffectId {
        let args = self.args;
        self.mono.effect(effect, args)
    }

    fn enum_args(&mut self, id: EnumId, args: Vec<TypeId>) -> Vec<TypeId> {
        self.mono.with_caps(id, args)
    }
}

/// [`Subst`] for the type arguments of an effect instance ([`Mono::effect`]): enums do not get
/// type arguments for capabilities.
struct KeySubst<'m, 'a, 's> {
    mono: &'m mut Mono<'a>,
    args: &'s [TypeId],
}

impl TypeStore for KeySubst<'_, '_, '_> {
    fn table(&self) -> &TypeTable {
        &self.mono.out.types
    }

    fn intern_type(&mut self, ty: Type) -> TypeId {
        self.mono.out.intern(ty)
    }

    fn may_change(&mut self, ty: TypeId) -> bool {
        self.mono.out.types.has_param(ty) || self.mono.has_handler(ty)
    }

    fn map_effect(&mut self, effect: EffectId) -> EffectId {
        let args = self.args;
        self.mono.effect(effect, args)
    }
}

/// Adds the indices of the set type parameters mentioned in `ty` to `out`.
fn set_params(types: &TypeTable, ty: TypeId, out: &mut FxHashSet<usize>) {
    if !types.has_param(ty) {
        return;
    }
    match &types[ty] {
        Type::Set(s) => out.extend(s.params.iter().filter_map(|&p| match types[p] {
            Type::Param(i) => Some(i),
            _ => None,
        })),
        Type::Tuple(ts) | Type::Enum(_, ts) => {
            for &t in ts {
                set_params(types, t, out);
            }
        }
        Type::List(t) | Type::Array(t) | Type::Cell(t) => set_params(types, *t, out),
        Type::Fn(f) => {
            for &t in &f.params {
                set_params(types, t, out);
            }
            set_params(types, f.ret, out);
            if let Some(s) = f.sets {
                set_params(types, s.errors, out);
                set_params(types, s.effects, out);
            }
        }
        _ => {}
    }
}

/// `let l = lhs; let r = rhs; if test { () } else { failed }`: a comparison assert whose sides
/// are shown through Show if it fails (spec 13.2). Each side is evaluated once, left first.
fn assert_bound(
    test: Expr,
    failed: Expr,
    (l, lhs): (Local, Expr),
    (r, rhs): (Local, Expr),
) -> Expr {
    Expr::Let {
        var: l,
        value: Box::new(lhs),
        body: Box::new(Expr::Let {
            var: r,
            value: Box::new(rhs),
            body: Box::new(Expr::If {
                cond: Box::new(test),
                then: Box::new(Expr::Lit(Lit::Unit)),
                else_: Box::new(failed),
            }),
        }),
    }
}

/// The comparison as written in an assert's message (`left == right`).
fn comparison_text(op: BinOp) -> &'static str {
    match op {
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        _ => unreachable!("{op:?} is not an assert comparison"),
    }
}
