//! Type parameters for the capabilities in the fields of generic enums.
//!
//! An enum keeps its generic definition in the output, and a use of it carries its type arguments
//! (`Type::Enum(id, args)`), from which the type of a field is read by substitution. That does
//! not work for a field of type `use Cell[T]` (`[effect.use]`), as in `type Held[T](cell: use
//! Cell[T])` or in the state of `handler Forward[T](inner: use Cell[T])`: the capability type
//! names an effect instance (`Type::Handler`), and the instance of the definition (`Cell[A]`) is
//! not one of the output.
//!
//! So the output's definition gets a type parameter for each such capability type in its fields,
//! after its own (`Held[A, B](B)`), and each use passes the instance for its type arguments
//! (`Held[Int, use Cell[Int]]`, `Mono::with_caps`). Capability types that a field reaches through
//! another enum (`type Outer[T](held: Held[T])`) are parameters of the outer enum too, which
//! passes them on.
//!
//! This module finds those capability types and rewrites the field types, still in terms of the
//! effects of the input ([`cap_params`]).

use rustc_hash::{FxHashMap, FxHashSet};

use crate::ir::dump::type_name;
use crate::ir::*;

/// How many times a capability type may be passed on through the same enum. An enum that contains
/// itself at other type arguments (`Nest[List[T]]` in `Nest[T]`) needs an instance for each level,
/// which has no end.
const MAX_REPEATS: usize = 8;
/// The most capability types of one enum, for the same reason.
const MAX_CAPS: usize = 256;

/// The enums that get type parameters for capabilities.
pub(super) struct CapParams {
    /// The input, whose effects and types are extended with the instances found here
    /// (`Cell[List[A]]` for a field `Held[List[T]]`). Its enums are as they were.
    pub(super) module: Module,
    pub(super) enums: FxHashMap<EnumId, CapEnum>,
}

pub(super) struct CapEnum {
    /// The capability type that each new type parameter stands for, in terms of the enum's own.
    pub(super) caps: Vec<TypeId>,
    /// The field types by variant, with the new type parameters.
    pub(super) fields: Vec<Vec<TypeId>>,
}

/// Finds the enums of `m` with a capability type that mentions a type parameter in their fields.
/// `None` if there are none.
///
/// An enum that would need type parameters without end ([`MAX_REPEATS`]) is left out: its field
/// types stay as they are, which the verifier reports.
pub(super) fn cap_params(m: &Module) -> Option<CapParams> {
    let direct = m.enums.iter().any(|(_, e)| {
        let mut tys = e.variants.iter().flat_map(|v| &v.tys);
        tys.any(|&t| has_generic_cap(m, t))
    });
    if !direct {
        return None;
    }
    let mut finder = Finder::new(m.clone());
    finder.find();
    let ids: Vec<EnumId> = finder
        .m
        .enums
        .iter()
        .map(|(id, _)| id)
        .filter(|id| finder.caps.get(id).is_some_and(|c| !c.is_empty()))
        .collect();
    let mut enums = FxHashMap::default();
    for id in ids {
        let fields = finder
            .fields(id)
            .into_iter()
            .map(|tys| tys.into_iter().map(|t| finder.rewrite(id, t)).collect())
            .collect();
        let caps = finder.caps[&id].iter().map(|c| c.ty).collect();
        enums.insert(id, CapEnum { caps, fields });
    }
    Some(CapParams {
        module: finder.m,
        enums,
    })
}

/// Whether the effect mentions a type parameter.
fn is_generic(m: &Module, e: EffectId) -> bool {
    m.effects[e].args.iter().any(|&t| m.types.has_param(t))
}

/// Whether `ty` mentions a capability type of a generic effect instance.
fn has_generic_cap(m: &Module, ty: TypeId) -> bool {
    match m.ty(ty) {
        Type::Handler(e) => is_generic(m, *e),
        Type::Tuple(ts) | Type::Enum(_, ts) => ts.iter().any(|&t| has_generic_cap(m, t)),
        Type::List(t) | Type::Array(t) | Type::Cell(t) => has_generic_cap(m, *t),
        Type::Fn(f) => f.params.iter().any(|&t| has_generic_cap(m, t)) || has_generic_cap(m, f.ret),
        _ => false,
    }
}

/// A capability type found for an enum.
#[derive(Clone)]
struct Cap {
    ty: TypeId,
    /// The enums it was passed on through, from the one with the field of that type.
    path: Vec<EnumId>,
}

struct Finder {
    m: Module,
    /// The effect instance for a declaration and erased type arguments: lowering makes one per
    /// definition that mentions it, and here those of an enum are one.
    instances: FxHashMap<(String, Vec<TypeId>), EffectId>,
    caps: FxHashMap<EnumId, Vec<Cap>>,
    /// The enums that would need type parameters without end.
    endless: FxHashSet<EnumId>,
}

impl Finder {
    fn new(m: Module) -> Self {
        let mut instances = FxHashMap::default();
        for (id, e) in m.effects.iter() {
            instances
                .entry((e.decl.clone(), e.args.clone()))
                .or_insert(id);
        }
        Finder {
            m,
            instances,
            caps: FxHashMap::default(),
            endless: FxHashSet::default(),
        }
    }

    fn fields(&self, id: EnumId) -> Vec<Vec<TypeId>> {
        let variants = &self.m.enums[id].variants;
        variants.iter().map(|v| v.tys.clone()).collect()
    }

    /// Collects the capability types of every enum until no enum gets a new one.
    fn find(&mut self) {
        let ids: Vec<EnumId> = self.m.enums.iter().map(|(id, _)| id).collect();
        let mut changed = true;
        while changed {
            changed = false;
            for &id in &ids {
                for ty in self.fields(id).into_iter().flatten() {
                    changed |= self.collect(id, ty);
                }
            }
        }
    }

    /// Adds the capability types that `ty`, in a field of `id`, mentions.
    fn collect(&mut self, id: EnumId, ty: TypeId) -> bool {
        match self.m.ty(ty).clone() {
            Type::Handler(e) => {
                let ty = self.canonical(e);
                self.add(id, Cap { ty, path: vec![id] })
            }
            Type::Tuple(ts) => self.collect_all(id, &ts),
            Type::List(t) | Type::Array(t) | Type::Cell(t) => self.collect(id, t),
            Type::Fn(f) => self.collect_all(id, &f.params) | self.collect(id, f.ret),
            Type::Enum(inner, args) => {
                let mut changed = self.collect_all(id, &args);
                for cap in self.caps.get(&inner).cloned().unwrap_or_default() {
                    let ty = self.subst(cap.ty, &args);
                    let mut path = cap.path;
                    path.push(id);
                    changed |= self.add(id, Cap { ty, path });
                }
                changed
            }
            _ => false,
        }
    }

    fn collect_all(&mut self, id: EnumId, tys: &[TypeId]) -> bool {
        let mut changed = false;
        for &t in tys {
            changed |= self.collect(id, t);
        }
        changed
    }

    fn add(&mut self, id: EnumId, cap: Cap) -> bool {
        if !has_generic_cap(&self.m, cap.ty) || self.endless.contains(&id) {
            return false;
        }
        let caps = self.caps.entry(id).or_default();
        if caps.iter().any(|c| c.ty == cap.ty) {
            return false;
        }
        let repeats = cap.path.iter().filter(|&&e| e == id).count();
        if repeats > MAX_REPEATS || caps.len() == MAX_CAPS {
            caps.clear();
            self.endless.insert(id);
        } else {
            caps.push(cap);
        }
        true
    }

    /// The field type `ty` of `id` with the new type parameters: `Type::Param` for each capability
    /// type that has one, and the type arguments for those of the enums inside.
    fn rewrite(&mut self, id: EnumId, ty: TypeId) -> TypeId {
        let new = match self.m.ty(ty).clone() {
            Type::Handler(e) => {
                let cap = self.canonical(e);
                let own = self.m.enums[id].params;
                match self.caps[&id].iter().position(|c| c.ty == cap) {
                    Some(i) => Type::Param(own + i),
                    None => return ty,
                }
            }
            Type::Tuple(ts) => Type::Tuple(self.rewrite_all(id, &ts)),
            Type::List(t) => Type::List(self.rewrite(id, t)),
            Type::Array(t) => Type::Array(self.rewrite(id, t)),
            Type::Cell(t) => Type::Cell(self.rewrite(id, t)),
            Type::Fn(f) => Type::Fn(FnType {
                params: self.rewrite_all(id, &f.params),
                ret: self.rewrite(id, f.ret),
                ..f
            }),
            Type::Enum(inner, args) => {
                let mut new = self.rewrite_all(id, &args);
                for cap in self.caps.get(&inner).cloned().unwrap_or_default() {
                    let cap = self.subst(cap.ty, &args);
                    new.push(self.rewrite(id, cap));
                }
                Type::Enum(inner, new)
            }
            _ => return ty,
        };
        self.m.intern(new)
    }

    fn rewrite_all(&mut self, id: EnumId, tys: &[TypeId]) -> Vec<TypeId> {
        tys.iter().map(|&t| self.rewrite(id, t)).collect()
    }

    fn subst(&mut self, ty: TypeId, args: &[TypeId]) -> TypeId {
        subst_type(&mut InstanceSubst { finder: self, args }, ty, args)
    }

    /// The capability type of `e`, the same for every instance with its declaration and type
    /// arguments.
    fn canonical(&mut self, e: EffectId) -> TypeId {
        let def = &self.m.effects[e];
        let id = self
            .instances
            .get(&(def.decl.clone(), def.args.clone()))
            .copied()
            .unwrap_or(e);
        self.m.handler(id)
    }

    /// The instance of `e` for the type arguments `args`.
    fn instance(&mut self, e: EffectId, args: &[TypeId]) -> EffectId {
        if !is_generic(&self.m, e) {
            return e;
        }
        let def = self.m.effects[e].clone();
        let new_args: Vec<TypeId> = def
            .args
            .iter()
            .map(|&t| {
                let t = self.subst(t, args);
                self.m.types.erase_sets(t)
            })
            .collect();
        let key = (def.decl.clone(), new_args.clone());
        if let Some(&id) = self.instances.get(&key) {
            return id;
        }
        let names: Vec<String> = new_args
            .iter()
            .map(|&t| type_name(&self.m, &self.m.types, t))
            .collect();
        // Added before its operations, whose types might mention the effect itself.
        let id = self.m.add_effect(EffectDef {
            name: format!("{}[{}]", def.decl, names.join(", ")),
            args: new_args,
            ops: Vec::new(),
            ..def.clone()
        });
        self.instances.insert(key, id);
        let mut ops = def.ops;
        for op in &mut ops {
            // An operation's own type parameters (only in built-in effects) stay.
            let args: &[TypeId] = if op.type_params == 0 { args } else { &[] };
            for p in &mut op.params {
                *p = self.subst(*p, args);
            }
            op.ret = self.subst(op.ret, args);
        }
        self.m.effects[id].ops = ops;
        id
    }
}

/// Substitution of an enum's type arguments in a field type, in terms of the type parameters of
/// the enum that has the field.
struct InstanceSubst<'f, 's> {
    finder: &'f mut Finder,
    args: &'s [TypeId],
}

impl TypeStore for InstanceSubst<'_, '_> {
    fn table(&self) -> &TypeTable {
        &self.finder.m.types
    }

    fn intern_type(&mut self, ty: Type) -> TypeId {
        self.finder.m.intern(ty)
    }

    fn may_change(&mut self, ty: TypeId) -> bool {
        self.finder.m.types.has_param(ty) || has_generic_cap(&self.finder.m, ty)
    }

    fn map_effect(&mut self, effect: EffectId) -> EffectId {
        let args = self.args;
        self.finder.instance(effect, args)
    }
}
