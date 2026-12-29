//! Looks up the definitions of the bundled modules by name.

use std::cell::OnceCell;

use emela_resolve::hir::{DefId, DefKind, DefModule, Program};
use emela_resolve::{ModuleId, ModuleMap};
use la_arena::ArenaMap;
use rustc_hash::FxHashMap;

use super::Lowerer;
use crate::ir::{CtorRef, EnumId};

/// The bundled modules by name.
pub(super) struct Bundled<'a> {
    hir: &'a Program,
    modules: FxHashMap<&'a str, Module<'a>>,
}

struct Module<'a> {
    id: ModuleId,
    /// Gathered when the first is looked up. A program uses few of the modules.
    defs: OnceCell<FxHashMap<&'a str, Vec<DefId>>>,
}

impl<'a> Bundled<'a> {
    pub(super) fn new(
        hir: &'a Program,
        modules: &ModuleMap,
        names: &'a ArenaMap<ModuleId, String>,
    ) -> Self {
        let modules = names
            .iter()
            .filter(|&(id, _)| modules.is_core(id))
            .map(|(id, name)| {
                let defs = OnceCell::new();
                (name.as_str(), Module { id, defs })
            })
            .collect();
        Bundled { hir, modules }
    }

    /// The definitions `name` of `module`, first the one declared first.
    fn defs(&self, module: &str, name: &str) -> &[DefId] {
        let Some(module) = self.modules.get(module) else {
            return &[];
        };
        let defs = module.defs.get_or_init(|| {
            let mut defs: FxHashMap<&str, Vec<DefId>> = FxHashMap::default();
            for (def, data) in self.hir.defs.iter() {
                if data.module == DefModule::Source(module.id) {
                    defs.entry(&data.name).or_default().push(def);
                }
            }
            defs
        });
        defs.get(name).map_or(&[], Vec::as_slice)
    }
}

impl Lowerer<'_> {
    /// The definitions `name` of the bundled module `module`: a type and its constructor share one.
    pub(super) fn bundled_defs(&self, module: &str, name: &str) -> impl Iterator<Item = DefId> {
        self.bundled.defs(module, name).iter().copied()
    }

    /// The definition `name` of kind `kind` in the bundled module `module`.
    pub(super) fn bundled_def(&self, module: &str, name: &str, kind: DefKind) -> Option<DefId> {
        self.bundled_defs(module, name)
            .find(|&def| self.hir.defs[def].kind == kind)
    }

    /// The type `name` of the bundled module `module`, with its enum.
    pub(super) fn bundled_type(&self, module: &str, name: &str) -> Option<(DefId, EnumId)> {
        self.bundled_defs(module, name)
            .find_map(|def| Some((def, *self.enums.get(def)?)))
    }

    /// The constructor `name` (of an error or of an enum) of the bundled module `module`.
    pub(super) fn bundled_ctor(&self, module: &str, name: &str) -> Option<CtorRef> {
        self.bundled_defs(module, name)
            .find_map(|def| self.ctors.get(def).copied())
    }
}
