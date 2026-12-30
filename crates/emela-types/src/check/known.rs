//! What a check found in the bodies of the bundled core, for the check of another program
//! ([`KnownTypes`]).

use emela_resolve::ModuleName;
use emela_resolve::hir::{DefId, DefKind, DefModule, Item, NameRef, Program, RefTarget};
use la_arena::ArenaMap;
use smol_str::SmolStr;

use crate::body::WaitingPart;
use crate::check::program_types::ProgramTypes;
use crate::decl::lower::TyTable;
use crate::decl::signature::{Signature, Signatures};
use crate::decl::traits::in_core;
use crate::diagnostic::Diagnostic;
use crate::ty::{CapElem, CapId, Row, RowElem, Scheme, SetKind, Tag, Ty, TyConId, TyParam};

/// What a check found in the bodies of the bundled core and checking other modules reads: the
/// inferred types of fns and consts, what handlers require, and which parts of handlers may
/// suspend ([`crate::check_program_knowing`]).
///
/// The bundled core refers to nothing outside it, so the answers are the same in every program
/// that reads the same modules of it. A core read from a directory (`[cmd.lib-dir]`) may name a
/// module of the program; nothing is kept of such a core.
///
/// The types of the expressions in the bodies are not kept. Only what looks into the core itself
/// reads them.
pub struct KnownTypes {
    /// The definitions of the core, in the order of their ids. Another program gives them other
    /// ids, in the same order, since name resolution goes through the modules, and through the
    /// items of a module, in order.
    defs: Vec<CoreDef>,
    /// The named types in the types here → their definitions.
    cons: ArenaMap<TyConId, DefId>,
    sigs: Vec<(DefId, Signature)>,
    handler_uses: Vec<(DefId, Row)>,
    handler_fails: Vec<(DefId, Row)>,
    /// See [`ProgramTypes::waiting_parts`].
    waiting_parts: Vec<(DefId, bool)>,
}

impl KnownTypes {
    /// What `types`, the check of `program`, found in the core. `None` if it reported something
    /// there, if the core names something outside it, or if a type has the id of an expression,
    /// which no other program has.
    pub fn new(program: &Program, types: &ProgramTypes) -> Option<Self> {
        let reported = |d: &Diagnostic| {
            d.span
                .is_some_and(|s| in_core(program, &DefModule::Source(s.module)))
        };
        if types.diags.iter().any(reported) || program.refs.iter().any(|r| leaves_core(program, r))
        {
            return None;
        }
        let defs = core_definitions(program)?;
        let rows = |table: &ArenaMap<DefId, Row>| -> Vec<(DefId, Row)> {
            defs.iter()
                .filter_map(|&(def, ..)| Some((def, table.get(def)?.clone())))
                .collect()
        };
        let known = KnownTypes {
            sigs: defs
                .iter()
                .filter(|&&(def, ..)| match program.item(def) {
                    Some(Item::Fn(item)) => item.body.is_some(),
                    Some(Item::Const(_)) => true,
                    _ => false,
                })
                .filter_map(|&(def, ..)| Some((def, types.sigs.get(def)?.clone())))
                .collect(),
            handler_uses: rows(&types.handler_uses),
            handler_fails: rows(&types.handler_fails),
            waiting_parts: defs
                .iter()
                .flat_map(|&(def, ..)| [(def, false), (def, true)])
                .filter(|part| types.waiting_parts.contains(part))
                .collect(),
            cons: types
                .ty_table
                .cons
                .iter()
                .map(|(con, _)| (con, types.ty_table.def(con)))
                .collect(),
            defs,
        };
        let sigs = known.sigs.iter().map(|(_, sig)| sig.scheme.ty.clone());
        let rows = known.handler_uses.iter().chain(&known.handler_fails);
        let rows = rows.map(|(_, row)| Ty::Set(SetKind::Effects, row.clone()));
        (!sigs.chain(rows).any(|ty| names_expression(&ty))).then_some(known)
    }

    /// Adds the answers to the tables of the check of `program`. If `program` does not read the
    /// modules of the core that this was made from, adds nothing and returns `false`.
    pub(super) fn add_to(
        &self,
        program: &Program,
        sigs: &mut Signatures,
        types: &mut ProgramTypes,
        waiting_parts: &mut Vec<WaitingPart>,
    ) -> bool {
        let Some(ids) = self.ids_in(program, &types.ty_table) else {
            return false;
        };
        for (def, sig) in &self.sigs {
            let def = ids.def(*def);
            // Declared types are read from the source in every check.
            if sigs.get(def).is_none() {
                sigs.insert(
                    def,
                    Signature {
                        scheme: ids.scheme(&sig.scheme),
                        labels: sig.labels.clone(),
                    },
                );
            }
        }
        let rows = |rows: &[(DefId, Row)]| -> Vec<(DefId, Row)> {
            rows.iter()
                .map(|(def, row)| (ids.def(*def), ids.row(row)))
                .collect()
        };
        types.handler_uses.extend(rows(&self.handler_uses));
        types.handler_fails.extend(rows(&self.handler_fails));
        waiting_parts.extend(
            self.waiting_parts
                .iter()
                .map(|&(handler, release)| WaitingPart {
                    handler: ids.def(handler),
                    release,
                    waits: true,
                    withs: Vec::new(),
                }),
        );
        true
    }

    /// The ids in `program` of the definitions and the named types here. `None` if the
    /// definitions of the core are not those this was made from.
    fn ids_in(&self, program: &Program, ty_table: &TyTable) -> Option<Ids> {
        let now = core_definitions(program)?;
        let same = self.defs.len() == now.len()
            && (self.defs.iter().zip(&now)).all(|(a, b)| (&a.1, &a.2, a.3) == (&b.1, &b.2, b.3));
        if !same {
            return None;
        }
        let defs = (self.defs.iter().zip(&now)).map(|(a, b)| (a.0, b.0));
        let mut ids = Ids {
            defs: defs.collect(),
            cons: ArenaMap::default(),
        };
        for (con, &def) in self.cons.iter() {
            // The types of other modules are in no answer.
            if let Some(now) = ty_table.con(ids.def(def)) {
                ids.cons.insert(con, now);
            }
        }
        Some(ids)
    }
}

/// A definition of the core: its id, its module, its name and its kind.
type CoreDef = (DefId, ModuleName, SmolStr, DefKind);

/// The definitions of the core that have a source, in the order of their ids. `None` if the
/// program names something of a builtin module ([`emela_resolve::BuiltinModules`]): that gets its
/// id where it is first named, which depends on the other modules.
fn core_definitions(program: &Program) -> Option<Vec<CoreDef>> {
    let mut defs = Vec::new();
    for (def, data) in program.defs.iter() {
        match &data.module {
            DefModule::Builtin(_) => return None,
            DefModule::Prelude => {}
            DefModule::Source(module) if in_core(program, &data.module) => {
                let module = program.modules[*module].name.clone();
                defs.push((def, module, data.name.clone(), data.kind));
            }
            DefModule::Source(_) => {}
        }
    }
    Some(defs)
}

/// Whether `name`, written in the core, names a definition or a module outside it.
fn leaves_core(program: &Program, name: &NameRef) -> bool {
    if !in_core(program, &DefModule::Source(name.span.module)) {
        return false;
    }
    match name.target {
        RefTarget::Def(def) => !in_core(program, &program.defs[def].module),
        RefTarget::Module(module) => !in_core(program, &DefModule::Source(module)),
        RefTarget::Local(_) => false,
    }
}

/// Whether a capability in `ty` is told apart by an expression of a body.
fn names_expression(ty: &Ty) -> bool {
    let in_row = |row: &Row| {
        row.caps()
            .any(|c| !matches!(c.id, CapId::Quant(_) | CapId::SelfOf(_)))
    };
    let mut found = false;
    ty.visit(&mut |ty| {
        found |= match ty {
            Ty::Fn(f) => in_row(&f.fails) || in_row(&f.uses),
            Ty::Set(_, row) | Ty::Cap(_, row) => in_row(row),
            _ => false,
        };
    });
    found
}

/// The ids in a program of the definitions and named types of a [`KnownTypes`].
struct Ids {
    /// The Prelude is not here: name resolution makes it first, so its ids are the same in every
    /// program.
    defs: ArenaMap<DefId, DefId>,
    cons: ArenaMap<TyConId, TyConId>,
}

impl Ids {
    fn def(&self, def: DefId) -> DefId {
        self.defs.get(def).copied().unwrap_or(def)
    }

    fn scheme(&self, scheme: &Scheme) -> Scheme {
        let param = |p: &TyParam| TyParam {
            traits: p.traits.iter().map(|&t| self.def(t)).collect(),
            caps: (p.caps.as_ref()).map(|tags| tags.iter().map(|t| self.tag(t)).collect()),
            ..p.clone()
        };
        Scheme::new(
            scheme.params.iter().map(param).collect(),
            self.ty(&scheme.ty),
        )
    }

    fn ty(&self, ty: &Ty) -> Ty {
        match ty {
            Ty::Named(con, args) => Ty::named(self.cons[*con], args.iter().map(|arg| self.ty(arg))),
            Ty::Cap(tags, caps) => Ty::cap(tags.iter().map(|tag| self.tag(tag)), self.row(caps)),
            Ty::Fn(f) => Ty::func_sets(
                f.params.iter().map(|param| self.ty(param)),
                self.ty(&f.ret),
                self.row(&f.fails),
                self.row(&f.uses),
            ),
            Ty::Set(kind, row) => Ty::Set(*kind, self.row(row)),
            ty => ty.map_children(|child| self.ty(child)),
        }
    }

    fn tag(&self, tag: &Tag) -> Tag {
        Tag::with_args(
            self.def(tag.def),
            tag.args.iter().map(|arg| self.ty(arg)).collect(),
        )
    }

    fn row(&self, row: &Row) -> Row {
        Row::from_elems(row.elems().iter().map(|elem| match elem {
            RowElem::Tag(tag) => RowElem::Tag(self.tag(tag)),
            RowElem::Of(ty) => RowElem::Of(self.ty(ty)),
            RowElem::Cap(cap) => RowElem::Cap(CapElem {
                id: match cap.id {
                    CapId::SelfOf(handler) => CapId::SelfOf(self.def(handler)),
                    id => id,
                },
                name: cap.name.clone(),
                tag: self.tag(&cap.tag),
            }),
            RowElem::Bound(_) | RowElem::Var(_) => elem.clone(),
        }))
    }
}
