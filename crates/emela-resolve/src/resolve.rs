//! The entry point of name resolution: collects declarations, resolves imports, and lowers
//! declaration contents to HIR.
//!
//! Three phases:
//!
//! 1. Collect declarations: per module, register definitions in separate namespaces (types,
//!    constructors, values)
//! 2. Imports: once every module's declarations are in, bring the listed names and modules into
//!    scope
//! 3. Lower: turn declaration contents (types, expressions, patterns) into HIR ([`lower`])
//!
//! Namespaces are chosen by position: left of `.` only modules and traits are looked up, in type
//! positions only types, and for type names in expressions and patterns only constructors. So a
//! module `Email` and a type `Email` inside it (spec 4.4) do not collide.

mod delegations;
mod lower;

use emela_syntax::ast::{self, AstNode, HasAttrs};
use emela_syntax::{SyntaxNode, SyntaxToken};
use la_arena::ArenaMap;
use rowan::TextRange;
use rustc_hash::{FxHashMap, FxHashSet};
use smol_str::SmolStr;

use crate::builtins::{BuiltinKind, BuiltinModules, build_prelude};
use crate::diagnostic::{Diagnostic, DiagnosticKind, Expected};
use crate::hir::{
    DefData, DefId, DefKind, DefModule, EffectRef, EffectSet, ErrorSet, Expr, ExprId, ExprKind,
    Fields, Item, LocalData, LocalId, LocalKind, ModuleItems, NameRef, ParamDefault, Pat, PatId,
    Program, RefTarget, Res, Span, Stmt, TypeId, TypeKind, TypeRef,
};
use crate::source::{ModuleId, ModuleMap};
use crate::suggest::best_match;
use crate::{Import, ModuleName};

pub use lower::{alias_name, implicit_import, string_attr, string_attr_value};

/// Module names live separately, in [`ModuleScope::modules`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Ns {
    /// Type names: type, enum, error, effect, handler, layer, trait.
    Type = 0,
    /// Type names in expressions and patterns: constructors, variants, errors, handlers with
    /// fields.
    Ctor = 1,
    /// Lowercase and uppercase names: fn and const.
    Value = 2,
}

const NAMESPACES: [Ns; 3] = [Ns::Type, Ns::Ctor, Ns::Value];

/// The name of the External of a module (`[effect.external]`).
pub(crate) const EXTERNAL: &str = "External";

/// A module that can be written left of `.`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ModRef {
    Source(ModuleId),
    Builtin(SmolStr),
}

#[derive(Debug, Clone)]
pub(crate) struct Entry<T> {
    pub(crate) target: T,
    /// The range of the definition's name or of the import's name.
    pub(crate) range: Option<TextRange>,
    /// Brought in by an import; not visible to other modules.
    pub(crate) imported: bool,
}

#[derive(Debug, Default)]
pub(crate) struct ModuleScope {
    names: [FxHashMap<SmolStr, Entry<DefId>>; 3],
    pub(crate) modules: FxHashMap<SmolStr, Entry<ModRef>>,
    /// The variants the module defines, by name, of every enum. The constructor namespace keeps
    /// one of them per name; two enums of one module MAY have variants with the same name
    /// (`[module.resolution]`), and this tells where the unqualified name and `M.V` are
    /// ambiguous (E2114).
    variants: FxHashMap<SmolStr, Vec<DefId>>,
}

impl ModuleScope {
    pub(crate) fn get(&self, ns: Ns, name: &str) -> Option<&Entry<DefId>> {
        self.names[ns as usize].get(name)
    }

    pub(crate) fn names(&self, ns: Ns) -> impl Iterator<Item = &SmolStr> {
        self.names[ns as usize].keys()
    }
}

/// A declaration handed to the lowering phase.
pub(crate) struct Pending {
    pub(crate) module: ModuleId,
    pub(crate) def: DefId,
    pub(crate) item: ast::Item,
    /// Variants, effect operations and trait functions, in declaration order.
    pub(crate) children: Vec<DefId>,
    /// The constructor of a type or handler.
    pub(crate) ctor: Option<DefId>,
}

/// The names that the effect and the handler `Tasks` of `Std.Task` had (`[task.group]`).
const OLD_TASKS_NAMES: &[&str] = &["TaskGroup", "Group"];

/// What the name left of `.` resolves to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DotLeft {
    Module(ModRef),
    Trait(DefId),
    /// An effect, whose handler members are named after `.` (`Files.Open`, `[effect.with]`), and
    /// where its name is written.
    Effect(DefId, TextRange),
    /// A module and an effect of the same name (`State`). A handler member of the effect is
    /// named if it has one of that name; otherwise the module's definition.
    ModuleOrEffect(ModRef, DefId, TextRange),
    /// An enum, whose variants are named after `.` (`Kind.Whitespace`, `[data.enum]`), and where
    /// its name is written. It is looked up only when no module of that name is in scope.
    Enum(DefId, TextRange),
}

pub(crate) struct Resolver<'a> {
    modules: &'a ModuleMap,
    builtins: &'a dyn BuiltinModules,
    builtin_modules: Vec<SmolStr>,
    builtin_defs: FxHashMap<(SmolStr, SmolStr), DefId>,
    program: Program,
    scopes: ArenaMap<ModuleId, ModuleScope>,
    prelude: [FxHashMap<SmolStr, DefId>; 3],
    /// Trait functions and effect operations, looked up by name.
    members: FxHashMap<DefId, Vec<DefId>>,
    /// Effects declared as labels (`effect AuditLog of Console`, `[effect.label]`), with the
    /// underlying effect as written.
    labels: FxHashMap<DefId, SmolStr>,
    /// The inner handlers of each handler, with their constructors, in declaration order
    /// (`[effect.handler]`).
    inner_handlers: FxHashMap<DefId, Vec<(DefId, Option<DefId>)>>,
    /// The top-level `dyn handler`s (`[effect.dyn-handler]`).
    dyn_handlers: FxHashSet<DefId>,
    /// The variants of each enum, in declaration order: the scope of the enum (`[data.enum]`).
    variants: FxHashMap<DefId, Vec<DefId>>,
    diagnostics: Vec<Diagnostic>,
    /// The E4410s, as indices of `diagnostics`, with the [`ExprKind::Use`] of each.
    pub(crate) use_exprs: Vec<(usize, ExprId)>,
}

/// Modules missing from `files` (files that could not be read) are treated as empty.
///
/// Diagnostics are ordered by module, and by position within a module.
pub fn resolve(
    modules: &ModuleMap,
    files: &ArenaMap<ModuleId, ast::SourceFile>,
    builtins: &dyn BuiltinModules,
) -> (Program, Vec<Diagnostic>) {
    let mut resolver = Resolver::new(modules, builtins);
    let mut pending = Vec::new();
    for (module, _) in modules.iter() {
        resolver.add_module(module);
        if let Some(file) = files.get(module) {
            pending.extend(resolver.collect(module, file));
        }
    }
    resolver.declare_externals();
    resolver.use_core_prelude();
    resolver.keep_old_names();
    for (module, _) in modules.iter() {
        if let Some(file) = files.get(module) {
            resolver.imports(module, file);
        }
        if !modules.is_core(module) {
            resolver.warn_prelude_shadowing(module);
        }
    }
    for (module, _) in modules.iter() {
        resolver.record_visible_traits(module);
    }
    // Labels first: `L.Open` names a handler member of the base of the label L
    // (`[effect.label]`), which is known once the label is lowered. A label has no body, so this
    // allocates no expressions or locals before the other items.
    let (labels, others): (Vec<Pending>, Vec<Pending>) = pending
        .into_iter()
        .partition(|p| matches!(&p.item, ast::Item::Effect(e) if e.label().is_some()));
    for pending in labels.into_iter().chain(others) {
        lower::lower_item(&mut resolver, pending);
    }
    lower::implement_members(&mut resolver);
    resolver.help_generic_effects();
    resolver.declare_delegations();
    resolver.check_fn_field_names();
    resolver.reject_old_names(files);
    let Resolver {
        program,
        mut diagnostics,
        ..
    } = resolver;
    // Reorder by module, and by position within a file; ties keep discovery order.
    let order: FxHashMap<_, _> = modules
        .iter()
        .enumerate()
        .map(|(i, (_, m))| (m.file.clone(), i))
        .collect();
    diagnostics.sort_by_key(|d| {
        let file = order.get(&d.file).copied().unwrap_or(usize::MAX);
        (file, d.range.map(|r| (r.start(), r.end())))
    });
    (program, diagnostics)
}

/// For the import graph.
pub fn imports(file: &ast::SourceFile) -> Vec<Import> {
    file.imports()
        .filter_map(|import| {
            let path = import.path()?;
            let segments: Vec<SmolStr> = path.segments().map(|t| t.text().into()).collect();
            if segments.is_empty() {
                return None;
            }
            Some(Import {
                path: ModuleName::new(segments),
                range: path.syntax().text_range(),
            })
        })
        .collect()
}

pub(crate) fn token_name(token: &SyntaxToken) -> (SmolStr, TextRange) {
    (token.text().into(), token.text_range())
}

impl<'a> Resolver<'a> {
    fn new(modules: &'a ModuleMap, builtins: &'a dyn BuiltinModules) -> Self {
        let mut program = Program::default();
        build_prelude(&mut program);
        let mut prelude: [FxHashMap<SmolStr, DefId>; 3] = Default::default();
        for &def in &program.prelude.defs {
            let data = &program.defs[def];
            let ns = match data.kind {
                DefKind::Ctor => Ns::Ctor,
                DefKind::Fn => Ns::Value,
                _ => Ns::Type,
            };
            prelude[ns as usize].insert(data.name.clone(), def);
        }
        let mut members: FxHashMap<DefId, Vec<DefId>> = FxHashMap::default();
        let mut variants: FxHashMap<DefId, Vec<DefId>> = FxHashMap::default();
        for (def, data) in program.defs.iter() {
            let Some(parent) = data.parent else { continue };
            if data.kind == DefKind::TraitFn {
                members.entry(parent).or_default().push(def);
            } else if data.kind == DefKind::Ctor && program.defs[parent].kind == DefKind::Enum {
                variants.entry(parent).or_default().push(def);
            }
        }
        Resolver {
            modules,
            builtins,
            builtin_modules: builtins.modules(),
            builtin_defs: FxHashMap::default(),
            program,
            scopes: ArenaMap::default(),
            prelude,
            members,
            labels: FxHashMap::default(),
            inner_handlers: FxHashMap::default(),
            dyn_handlers: FxHashSet::default(),
            variants,
            diagnostics: Vec::new(),
            use_exprs: Vec::new(),
        }
    }

    /// Replaces the help of E4410 for an effect with type parameters (`[effect.use]`): the others
    /// use the effect by name, which is deprecated for such an effect (W4301, `[effect.decl]`).
    /// Runs once every item is lowered, since an effect can be declared after its use.
    fn help_generic_effects(&mut self) {
        for (i, expr) in std::mem::take(&mut self.use_exprs) {
            if let ExprKind::Use {
                effect: Res::Def(effect),
                args,
            } = &self.program.exprs[expr].kind
                && self.program.is_generic_effect(*effect)
                && let DiagnosticKind::UseExpression { rewrite, .. } = &mut self.diagnostics[i].kind
            {
                let example = self.program.written_capability_example(*effect, args);
                *rewrite = crate::UseRewrite::Capability(example);
            }
        }
    }

    /// The number of diagnostics reported so far, for [`Self::diagnostics_since`].
    pub(crate) fn diagnostic_count(&self) -> usize {
        self.diagnostics.len()
    }

    /// The diagnostics reported since there were `count` of them.
    pub(crate) fn diagnostics_since(&mut self, count: usize) -> &mut [Diagnostic] {
        &mut self.diagnostics[count..]
    }

    pub(crate) fn error(&mut self, module: ModuleId, range: TextRange, kind: DiagnosticKind) {
        self.diagnostics.push(Diagnostic {
            file: self.modules[module].file.clone(),
            range: Some(range),
            kind,
        });
    }

    /// Records into [`Program::refs`].
    pub(crate) fn refer(&mut self, module: ModuleId, range: TextRange, target: RefTarget) {
        let span = Span { module, range };
        self.program.refs.push(NameRef { span, target });
    }

    pub(crate) fn alloc_def(
        &mut self,
        module: ModuleId,
        name: SmolStr,
        range: TextRange,
        kind: DefKind,
        parent: Option<DefId>,
    ) -> DefId {
        let (is_pub, is_opaque) = match parent {
            Some(p) if kind == DefKind::Ctor => {
                (self.program.defs[p].is_pub, self.program.defs[p].is_opaque)
            }
            _ => (false, false),
        };
        self.program.defs.alloc(DefData {
            name,
            kind,
            module: DefModule::Source(module),
            parent,
            span: Some(Span { module, range }),
            is_pub,
            is_opaque,
        })
    }

    /// Reports an fn of the module of a type, whose first parameter has that type at its head and
    /// whose name is a field of that type (E3109, `[data.type]`). Types with fields are types,
    /// errors and handlers with fields. Runs after every item is lowered, since it reads the
    /// resolved type of the first parameter.
    fn check_fn_field_names(&mut self) {
        let program = &self.program;
        let mut found = Vec::new();
        for (def, item) in program.items.iter() {
            let Item::Fn(f) = item else { continue };
            let data = &program.defs[def];
            let (DefModule::Source(module), Some(span)) = (&data.module, data.span) else {
                continue;
            };
            let Some(ty) = f.sig.params.first().and_then(|p| p.ty) else {
                continue;
            };
            let TypeKind::Path {
                res: Res::Def(ty_def),
                ..
            } = program.types[ty].kind
            else {
                continue;
            };
            if program.defs[ty_def].module != data.module {
                continue;
            }
            let fields = match program.item(ty_def) {
                Some(Item::Type(t)) => &t.fields,
                Some(Item::Error(e)) => &e.fields,
                Some(Item::Handler(h)) => match h.ctor.and_then(|c| program.item(c)) {
                    Some(Item::Ctor(c)) => &c.fields,
                    _ => continue,
                },
                _ => continue,
            };
            let Fields::Named(fields) = fields else {
                continue;
            };
            if fields.iter().any(|field| field.name == data.name) {
                found.push((
                    *module,
                    span.range,
                    DiagnosticKind::FnNamedLikeField {
                        name: data.name.clone(),
                        ty: program.defs[ty_def].name.clone(),
                    },
                ));
            }
        }
        for (module, range, kind) in found {
            self.error(module, range, kind);
        }
    }

    /// Gives `module` an empty scope and an empty list of items, before its declarations are
    /// collected.
    fn add_module(&mut self, module: ModuleId) {
        self.scopes.insert(module, ModuleScope::default());
        self.program.modules.insert(
            module,
            ModuleItems {
                name: self.modules[module].name.clone(),
                items: Vec::new(),
                is_core: self.modules.is_core(module),
                traits: Vec::new(),
                features: self.modules.features(module).to_vec(),
            },
        );
    }

    /// Records the traits visible in `module` into [`ModuleItems::traits`], once its imports are
    /// resolved.
    fn record_visible_traits(&mut self, module: ModuleId) {
        let traits = self.visible_traits(module);
        self.program.modules[module].traits = traits;
    }

    /// The bundled `Std.Task`, if there is one, with its effect `Tasks` (`[task.group]`).
    fn tasks_effect(&self) -> Option<(ModuleId, DefId)> {
        let task = self
            .modules
            .lookup(&ModuleName::new([crate::STD, "Task"]))
            .filter(|&m| self.modules.is_core(m))?;
        let tasks = self.scopes[task].get(Ns::Type, "Tasks")?.target;
        Some((task, tasks))
    }

    /// Makes the removed names `TaskGroup` and `Group` of `Std.Task` refer to `Tasks`, so that a
    /// program with them gets one error per name (E2115, [`Self::reject_old_names`]) and is checked
    /// as if it had the new name.
    fn keep_old_names(&mut self) {
        let Some((task, tasks)) = self.tasks_effect() else {
            return;
        };
        for old in OLD_TASKS_NAMES {
            self.scopes[task].names[Ns::Type as usize]
                .entry((*old).into())
                .or_insert(Entry {
                    target: tasks,
                    range: None,
                    imported: false,
                });
        }
    }

    /// E2115 for each reference to `Tasks` by an old name.
    fn reject_old_names(&mut self, files: &ArenaMap<ModuleId, ast::SourceFile>) {
        let Some((_, tasks)) = self.tasks_effect() else {
            return;
        };
        // The handler of the same name stands for its effect.
        let handler = self.program.twin_handler(tasks);
        let mut found: Vec<(ModuleId, TextRange, SmolStr)> = Vec::new();
        for r in &self.program.refs {
            let RefTarget::Def(def) = r.target else {
                continue;
            };
            let module = r.span.module;
            if (def != tasks && Some(def) != handler) || self.modules.is_core(module) {
                continue;
            }
            if self.program.is_in_non_pattern(r.span) {
                continue;
            }
            let token = files.get(module).and_then(|f| {
                f.syntax()
                    .token_at_offset(r.span.range.start())
                    .right_biased()
            });
            if let Some(token) = token
                && OLD_TASKS_NAMES.contains(&token.text())
            {
                found.push((module, r.span.range, token.text().into()));
            }
        }
        // An import refers to a name once per namespace.
        let mut seen = FxHashSet::default();
        found.retain(|(module, range, _)| seen.insert((*module, *range)));
        for (module, range, old) in found {
            let new = "Tasks".into();
            self.error(module, range, DiagnosticKind::Renamed { old, new });
        }
    }

    /// If the namespace already has the name, reports a duplicate and keeps the earlier one.
    fn insert(&mut self, module: ModuleId, ns: Ns, name: SmolStr, entry: Entry<DefId>) {
        let scope = &mut self.scopes[module];
        match scope.names[ns as usize].get(&name) {
            Some(first) => {
                // Re-importing the same definition through another import is not a duplicate.
                if first.target == entry.target {
                    return;
                }
                let first = first.range;
                if let Some(range) = entry.range {
                    self.error(module, range, DiagnosticKind::Duplicate { name, first });
                }
            }
            None => {
                scope.names[ns as usize].insert(name, entry);
            }
        }
    }

    /// The variant `def` of `owner`, named `name`, into the constructor namespace. It does not
    /// collide with a variant of another enum of the module (`[module.resolution]`): the
    /// namespace keeps the first, and [`ModuleScope::variants`] keeps both. A variant of the same
    /// enum or any other constructor of that name is a duplicate (E2103).
    fn insert_variant(
        &mut self,
        module: ModuleId,
        owner: DefId,
        name: SmolStr,
        def: DefId,
        range: TextRange,
    ) {
        let scope = &self.scopes[module];
        let other_enum = scope.get(Ns::Ctor, &name).is_some_and(|first| {
            !first.imported
                && self
                    .enum_of_variant(first.target)
                    .is_some_and(|parent| parent != owner)
        });
        let same_enum = scope.variants.get(&name).is_some_and(|defs| {
            defs.iter()
                .any(|&d| self.program.defs[d].parent == Some(owner))
        });
        if !same_enum {
            self.scopes[module]
                .variants
                .entry(name.clone())
                .or_default()
                .push(def);
        }
        if other_enum {
            return;
        }
        self.insert(
            module,
            Ns::Ctor,
            name,
            Entry {
                target: def,
                range: Some(range),
                imported: false,
            },
        );
    }

    /// The enum whose variant `def` is.
    pub(crate) fn enum_of_variant(&self, def: DefId) -> Option<DefId> {
        let data = &self.program.defs[def];
        let parent = data.parent.filter(|_| data.kind == DefKind::Ctor)?;
        (self.program.defs[parent].kind == DefKind::Enum).then_some(parent)
    }

    /// The variants named `name` of the enums of `target` that are visible in `from`: every one
    /// in `target` itself, and the pub ones elsewhere (`[module.resolution]`). Two or more make
    /// the unqualified name and `M.V` ambiguous (E2114).
    pub(crate) fn visible_variants(
        &self,
        target: ModuleId,
        from: ModuleId,
        name: &str,
    ) -> Vec<DefId> {
        self.scopes[target]
            .variants
            .get(name)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&d| target == from || self.program.defs[d].is_pub)
            .filter(|&d| !self.program.hides_experimental(from, d))
            .collect()
    }

    /// The variant `name` of the enum `owner` (`E.V`, `[data.enum]`).
    pub(crate) fn variant(&self, owner: DefId, name: &str) -> Option<DefId> {
        self.variants
            .get(&owner)?
            .iter()
            .copied()
            .find(|&d| self.program.defs[d].name == name)
    }

    /// The names of the variants of the enum `owner` that `from` sees, for a suggestion.
    pub(crate) fn variant_names(&self, owner: DefId, from: ModuleId) -> Vec<SmolStr> {
        self.variants
            .get(&owner)
            .into_iter()
            .flatten()
            .filter(|&&d| !self.program.hides_experimental(from, d))
            .map(|&d| self.program.defs[d].name.clone())
            .collect()
    }

    fn collect(&mut self, module: ModuleId, file: &ast::SourceFile) -> Vec<Pending> {
        let mut pending = Vec::new();
        let mut impl_count = 0;
        for item in file.items() {
            let syntax = item.syntax().clone();
            let (kind, name_token, is_pub, is_opaque) = match &item {
                ast::Item::Import(_) => continue,
                ast::Item::Fn(it) => (DefKind::Fn, it.name(), it.is_pub(), false),
                ast::Item::Type(it) => (DefKind::Type, it.name(), it.is_pub(), it.is_opaque()),
                ast::Item::Enum(it) => (DefKind::Enum, it.name(), it.is_pub(), it.is_opaque()),
                ast::Item::Error(it) => (DefKind::Error, it.name(), it.is_pub(), false),
                ast::Item::Const(it) => (DefKind::Const, it.name(), it.is_pub(), false),
                ast::Item::Effect(it) => (DefKind::Effect, it.name(), it.is_pub(), false),
                ast::Item::Handler(it) => (DefKind::Handler, it.name(), it.is_pub(), false),
                ast::Item::Layer(it) => (DefKind::Layer, it.name(), it.is_pub(), false),
                ast::Item::Trait(it) => (DefKind::Trait, it.name(), it.is_pub(), false),
                ast::Item::Impl(_) => (DefKind::Impl, None, false, false),
            };
            if !matches!(item, ast::Item::Fn(_)) {
                // A built-in effect (`Tasks`, `[task.group]`) and a built-in type (`Bytes`,
                // `[api.std.bytes]`) are marked with `@intrinsic`.
                // A built-in handler (`Queue`, `[kw.annotation]`) has no body.
                let allowed = match &item {
                    ast::Item::Effect(_) => true,
                    ast::Item::Type(it) => it.field_list().is_none(),
                    ast::Item::Handler(it) => it.declares_only(),
                    _ => false,
                };
                self.check_intrinsic(module, &syntax, allowed);
            }
            let (name, range) = match &name_token {
                Some(token) => token_name(token),
                None if kind == DefKind::Impl => {
                    impl_count += 1;
                    (format!("impl#{impl_count}").into(), syntax.text_range())
                }
                // A declaration whose name could not be read already has a syntax diagnostic.
                None => continue,
            };
            let def = self.alloc_def(module, name.clone(), range, kind, None);
            self.program.defs[def].is_pub = is_pub;
            self.program.defs[def].is_opaque = is_opaque;
            self.program.modules[module].items.push(def);
            let entry = Entry {
                target: def,
                range: Some(range),
                imported: false,
            };
            match kind {
                DefKind::Fn | DefKind::Const => self.insert(module, Ns::Value, name.clone(), entry),
                DefKind::Error => {
                    self.insert(module, Ns::Type, name.clone(), entry.clone());
                    self.insert(module, Ns::Ctor, name.clone(), entry);
                }
                DefKind::Impl => {}
                DefKind::Handler if self.twin_of(module, &item, &name).is_some() => {
                    let effect = self.twin_of(module, &item, &name).expect("checked above");
                    self.program.twin_handlers.insert(effect, def);
                }
                _ => self.insert(module, Ns::Type, name.clone(), entry),
            }

            if matches!(&item, ast::Item::Handler(it) if it.is_dyn()) {
                self.dyn_handlers.insert(def);
            }
            let mut children = Vec::new();
            let mut ctor = None;
            match &item {
                ast::Item::Type(it) if it.field_list().is_some() => {
                    ctor = Some(self.define_ctor(module, def, &name, range));
                }
                // A handler without fields still needs a constructor for its value if it has
                // `init` (spec 8.4).
                // A built-in handler has none: its value is made by the runtime.
                ast::Item::Handler(it)
                    if !it.declares_only()
                        && (it.field_list().is_some() || it.init().is_some()) =>
                {
                    ctor = Some(self.define_ctor(module, def, &name, range));
                }
                ast::Item::Enum(it) => {
                    for variant in it.variants() {
                        let Some(token) = variant.name() else {
                            continue;
                        };
                        let (vname, vrange) = token_name(&token);
                        let v =
                            self.alloc_def(module, vname.clone(), vrange, DefKind::Ctor, Some(def));
                        self.insert_variant(module, def, vname, v, vrange);
                        children.push(v);
                    }
                    self.variants.insert(def, children.clone());
                }
                ast::Item::Effect(it) => {
                    if let Some(label) = it.label() {
                        let path = label.base().map(|p| p.syntax().text().to_string());
                        let args = label.base_type_args().map(|l| l.text().to_string());
                        self.labels
                            .insert(def, path.into_iter().chain(args).collect());
                    }
                    let names = it.ops().filter_map(|op| op.name());
                    children = self.define_members(module, def, DefKind::Op, names);
                    // Handler members are type names, so they cannot clash with operations.
                    let names = it.members().filter_map(|m| m.name());
                    children.extend(self.define_members(module, def, DefKind::Member, names));
                }
                ast::Item::Trait(it) => {
                    let names = it.fns().filter_map(|f| f.name());
                    children = self.define_members(module, def, DefKind::TraitFn, names);
                }
                _ => {}
            }
            if let ast::Item::Handler(it) = &item {
                self.collect_inner_handlers(module, def, it.inner_handlers());
            }
            if matches!(kind, DefKind::Effect | DefKind::Trait) {
                self.members.insert(def, children.clone());
            }
            pending.push(Pending {
                module,
                def,
                item,
                children,
                ctor,
            });
        }
        pending
    }

    /// `@intrinsic` is allowed only on fns without a body, on effects (built-in effects such
    /// as `Tasks`, spec 8.1) and on types without fields (built-in types such as `Bytes`,
    /// `[kw.annotation]`) in the bundled core sources. `allowed` tells whether `node` is one of
    /// those. Fns in traits, impls and handlers are checked too (never allowed), although the
    /// parser does not put annotations inside those bodies yet.
    /// The effect that `item`, a handler named `name`, may share its name with: one declared
    /// earlier in the same module, when `item` is a built-in handler of the bundled sources
    /// (`@intrinsic`, without a body) that implements only that effect (`[module.resolution]`).
    /// Any other handler with the name of an effect is a duplicate (E2103).
    fn twin_of(&self, module: ModuleId, item: &ast::Item, name: &SmolStr) -> Option<DefId> {
        let ast::Item::Handler(h) = item else {
            return None;
        };
        let intrinsic = h
            .syntax()
            .children()
            .filter_map(ast::Annotation::cast)
            .any(|a| a.name().is_some_and(|n| n.text() == "intrinsic"));
        if !intrinsic || !h.declares_only() || !self.modules.is_core(module) {
            return None;
        }
        let mut effects = h.effects();
        let only = effects.next()?;
        if effects.next().is_some() {
            return None;
        }
        let path = only.path()?;
        let mut segments = path.segments();
        let segment = segments.next()?;
        if segments.next().is_some() || segment.text() != name.as_str() {
            return None;
        }
        let entry = self.scopes[module].get(Ns::Type, name)?;
        (!entry.imported && self.program.defs[entry.target].kind == DefKind::Effect)
            .then_some(entry.target)
    }

    pub(crate) fn check_intrinsic(&mut self, module: ModuleId, node: &SyntaxNode, allowed: bool) {
        let Some(annotation) = node
            .children()
            .filter_map(ast::Annotation::cast)
            .find(|a| a.name().is_some_and(|n| n.text() == "intrinsic"))
        else {
            return;
        };
        let range = annotation.syntax().text_range();
        if !allowed {
            self.error(module, range, DiagnosticKind::MisplacedIntrinsic);
        } else if !self.modules.is_core(module) {
            self.error(module, range, DiagnosticKind::IntrinsicOutsideCore);
        }
    }

    /// The inner handlers of a handler (`[effect.handler]`), recursively. They are not put in any
    /// scope: an inner handler cannot be referred to by name, and its init constructs its value
    /// with `Self`.
    pub(crate) fn collect_inner_handlers(
        &mut self,
        module: ModuleId,
        outer: DefId,
        decls: impl Iterator<Item = ast::HandlerDecl>,
    ) {
        let mut inner = Vec::new();
        for it in decls {
            let Some(token) = it.name() else { continue };
            let (name, range) = token_name(&token);
            let def = self.alloc_def(module, name.clone(), range, DefKind::Handler, Some(outer));
            let ctor = (it.field_list().is_some() || it.init().is_some())
                .then(|| self.alloc_def(module, name.clone(), range, DefKind::Ctor, Some(def)));
            self.collect_inner_handlers(module, def, it.inner_handlers());
            inner.push((def, ctor));
        }
        if !inner.is_empty() {
            self.inner_handlers.insert(outer, inner);
        }
    }

    /// The same-named constructor of a type or handler.
    fn define_ctor(
        &mut self,
        module: ModuleId,
        owner: DefId,
        name: &SmolStr,
        range: TextRange,
    ) -> DefId {
        let ctor = self.alloc_def(module, name.clone(), range, DefKind::Ctor, Some(owner));
        self.insert(
            module,
            Ns::Ctor,
            name.clone(),
            Entry {
                target: ctor,
                range: Some(range),
                imported: false,
            },
        );
        ctor
    }

    /// Effect operations and trait functions. Names may not repeat within a declaration.
    fn define_members(
        &mut self,
        module: ModuleId,
        parent: DefId,
        kind: DefKind,
        names: impl Iterator<Item = SyntaxToken>,
    ) -> Vec<DefId> {
        let mut seen: FxHashMap<SmolStr, TextRange> = FxHashMap::default();
        let mut defs = Vec::new();
        for token in names {
            let (name, range) = token_name(&token);
            if let Some(&first) = seen.get(&name) {
                self.error(
                    module,
                    range,
                    DiagnosticKind::Duplicate {
                        name,
                        first: Some(first),
                    },
                );
                continue;
            }
            seen.insert(name.clone(), range);
            defs.push(self.alloc_def(module, name, range, kind, Some(parent)));
        }
        defs
    }

    fn imports(&mut self, module: ModuleId, file: &ast::SourceFile) {
        for import in file.imports() {
            let Some(path) = import.path() else { continue };
            let segments: Vec<SyntaxToken> = path.segments().collect();
            let Some(last) = segments.last() else {
                continue;
            };
            let name = ModuleName::new(segments.iter().map(|t| SmolStr::from(t.text())));
            // The import graph has already reported undefined modules.
            let Some(target) = self.modules.lookup_from(module, &name) else {
                continue;
            };
            // Each path prefix points to the module of that name (the `Http` of
            // `import Http.Client`).
            for (i, segment) in segments.iter().enumerate() {
                let prefix =
                    ModuleName::new(segments[..=i].iter().map(|t| SmolStr::from(t.text())));
                if let Some(m) = self.modules.lookup_from(module, &prefix) {
                    self.refer(module, segment.text_range(), RefTarget::Module(m));
                }
            }
            let (alias, alias_range) = token_name(last);
            let scope = &mut self.scopes[module];
            match scope.modules.get(&alias) {
                Some(first) if first.target != ModRef::Source(target) => {
                    let first = first.range;
                    self.error(
                        module,
                        alias_range,
                        DiagnosticKind::Duplicate { name: alias, first },
                    );
                }
                Some(_) => {}
                None => {
                    scope.modules.insert(
                        alias,
                        Entry {
                            target: ModRef::Source(target),
                            range: Some(alias_range),
                            imported: true,
                        },
                    );
                }
            }
            for token in import.names() {
                self.import_name(module, target, &name, &token);
            }
        }
    }

    /// The `x` of `import A.B.{x}`. Brings in the pub definitions from every namespace.
    fn import_name(
        &mut self,
        module: ModuleId,
        target: ModuleId,
        target_name: &ModuleName,
        token: &SyntaxToken,
    ) {
        let (name, range) = token_name(token);
        let mut found: Vec<(Ns, DefId)> = NAMESPACES
            .iter()
            .filter_map(|&ns| {
                let entry = self.scopes[target].get(ns, &name)?;
                (!entry.imported && !self.program.hides_experimental(module, entry.target))
                    .then_some((ns, entry.target))
            })
            .collect();
        // The variants of that name visible here stand for the constructor: one is imported,
        // and two or more are two definitions with the same name (E2103, `[module.resolution]`).
        match self.visible_variants(target, module, &name).as_slice() {
            [] => {}
            [only, rest @ ..] => {
                if !rest.is_empty() {
                    self.error(
                        module,
                        range,
                        DiagnosticKind::Duplicate {
                            name: name.clone(),
                            first: None,
                        },
                    );
                }
                let only = *only;
                for (ns, def) in &mut found {
                    if *ns == Ns::Ctor {
                        *def = only;
                    }
                }
            }
        }
        if found.is_empty() {
            let names = NAMESPACES
                .iter()
                .flat_map(|&ns| self.declared_names(target, ns, module));
            let suggestion = best_match(&name, names);
            self.error(
                module,
                range,
                DiagnosticKind::UndefinedMember {
                    name,
                    owner: target_name.to_string().into(),
                    owner_kind: "module",
                    suggestion,
                },
            );
            return;
        }
        let public: Vec<_> = found
            .into_iter()
            .filter(|&(_, def)| self.program.defs[def].is_pub)
            .collect();
        if public.is_empty() {
            self.error(
                module,
                range,
                DiagnosticKind::Private {
                    name,
                    module: target_name.clone(),
                },
            );
            return;
        }
        for (ns, def) in public {
            self.refer(module, range, RefTarget::Def(def));
            self.insert(
                module,
                ns,
                name.clone(),
                Entry {
                    target: def,
                    range: Some(range),
                    imported: true,
                },
            );
        }
    }

    /// The names in `ns` that `target` declares itself and `from` sees, for a suggestion.
    fn declared_names(
        &self,
        target: ModuleId,
        ns: Ns,
        from: ModuleId,
    ) -> impl Iterator<Item = &SmolStr> {
        self.scopes[target].names[ns as usize]
            .iter()
            .filter(move |(_, e)| !e.imported && !self.program.hides_experimental(from, e.target))
            .map(|(n, _)| n)
    }

    /// Declares the External of every module (`[effect.external]`). It is not put in the scope of
    /// the module: [`Resolver::lookup`] and [`Resolver::module_member`] find it under the name
    /// `External` when the module has no definition or import of that name.
    fn declare_externals(&mut self) {
        let modules: Vec<ModuleId> = self.modules.iter().map(|(m, _)| m).collect();
        for module in modules {
            let def = self.program.defs.alloc(DefData {
                name: EXTERNAL.into(),
                kind: DefKind::Effect,
                module: DefModule::Source(module),
                parent: None,
                span: None,
                is_pub: true,
                is_opaque: false,
            });
            self.program.items.insert(
                def,
                crate::hir::Item::Effect(crate::hir::EffectItem {
                    type_params: Vec::new(),
                    ops: Vec::new(),
                    members: Vec::new(),
                    is_intrinsic: false,
                    label: None,
                }),
            );
            self.program.externals.insert(module, def);
        }
    }

    /// Warns if module definitions or imports hide Prelude names. `External` is treated as a
    /// name of the Prelude (`[effect.external]`).
    fn warn_prelude_shadowing(&mut self, module: ModuleId) {
        let mut shadowing: Vec<(TextRange, SmolStr)> = Vec::new();
        for ns in NAMESPACES {
            for (name, entry) in &self.scopes[module].names[ns as usize] {
                let shadows = self.prelude[ns as usize]
                    .get(name)
                    .is_some_and(|&def| !self.program.hides_experimental(module, def));
                if (shadows || name == EXTERNAL)
                    && let Some(range) = entry.range
                {
                    shadowing.push((range, name.clone()));
                }
            }
        }
        // Every variant of that name, not only the one the constructor namespace keeps.
        for (name, variants) in &self.scopes[module].variants {
            let shadows = self.prelude[Ns::Ctor as usize]
                .get(name)
                .is_some_and(|&def| !self.program.hides_experimental(module, def));
            if shadows {
                for &v in variants {
                    if let Some(span) = self.program.defs[v].span {
                        shadowing.push((span.range, name.clone()));
                    }
                }
            }
        }
        // A definition hiding both a type and a constructor (type, error) is reported once.
        shadowing.sort_by_key(|(range, _)| (range.start(), range.end()));
        shadowing.dedup();
        for (range, name) in shadowing {
            self.error(module, range, DiagnosticKind::ShadowsPrelude { name });
        }
    }

    /// Looks in the module's namespaces and the Prelude. Locals and type parameters are checked
    /// first by the caller.
    /// `External` names the External of the module when the module has no definition or import
    /// of that name (`[effect.external]`).
    pub(crate) fn lookup(&self, module: ModuleId, ns: Ns, name: &str) -> Option<DefId> {
        self.scopes[module]
            .get(ns, name)
            .map(|e| e.target)
            .or_else(|| self.external_named(module, ns, name))
            .or_else(|| {
                self.prelude[ns as usize]
                    .get(name)
                    .copied()
                    .filter(|&def| !self.program.hides_experimental(module, def))
            })
    }

    /// The External of `module` if `name` is `External` in the type namespace.
    fn external_named(&self, module: ModuleId, ns: Ns, name: &str) -> Option<DefId> {
        (ns == Ns::Type && name == EXTERNAL)
            .then(|| self.program.external_effect(module))
            .flatten()
    }

    /// The traits that can be written unqualified in `module` ([`ModuleItems::traits`]).
    fn visible_traits(&self, module: ModuleId) -> Vec<DefId> {
        let mut traits: Vec<DefId> = self.scopes[module]
            .names(Ns::Type)
            .chain(self.prelude[Ns::Type as usize].keys())
            .filter_map(|name| self.lookup(module, Ns::Type, name))
            .filter(|&def| self.program.defs[def].kind == DefKind::Trait)
            .collect();
        traits.sort_by_key(|def| def.into_raw());
        traits.dedup();
        traits
    }

    /// "Did you mean" candidates: names in the module's namespaces, and those of the Prelude that
    /// the module sees.
    pub(crate) fn candidates(&self, module: ModuleId, ns: Ns) -> Vec<SmolStr> {
        let prelude = self.prelude[ns as usize]
            .iter()
            .filter(|&(_, &def)| !self.program.hides_experimental(module, def))
            .map(|(name, _)| name);
        self.scopes[module]
            .names(ns)
            .chain(prelude)
            .cloned()
            .collect()
    }

    /// Looks up a type name left of `.`. If not found at module level (definitions and imports),
    /// tries the built-in modules and the Prelude traits. If a module and a trait are both found
    /// at the same level, reports an ambiguity.
    /// A trait, an effect or an enum as the left of `.`, written at `range`.
    pub(crate) fn dot_left_def(&self, def: DefId, range: TextRange) -> DotLeft {
        match self.program.defs[def].kind {
            DefKind::Effect => DotLeft::Effect(def, range),
            DefKind::Enum => DotLeft::Enum(def, range),
            _ => DotLeft::Trait(def),
        }
    }

    pub(crate) fn lookup_dot_left(
        &mut self,
        module: ModuleId,
        name: &SmolStr,
        range: TextRange,
    ) -> Option<DotLeft> {
        let scope = &self.scopes[module];
        let as_module = scope.modules.get(name).map(|e| e.target.clone());
        let as_trait = scope
            .get(Ns::Type, name)
            .map(|e| e.target)
            .filter(|&d| matches!(self.program.defs[d].kind, DefKind::Trait | DefKind::Effect));
        let found = match (as_module, as_trait) {
            (Some(m), Some(e)) if self.program.defs[e].kind == DefKind::Effect => {
                Some(DotLeft::ModuleOrEffect(m, e, range))
            }
            (Some(_), Some(_)) => {
                self.error(
                    module,
                    range,
                    DiagnosticKind::Ambiguous { name: name.clone() },
                );
                return None;
            }
            (Some(m), None) => Some(DotLeft::Module(m)),
            (None, Some(t)) => Some(self.dot_left_def(t, range)),
            (None, None) => {
                if let Some(core) = self.core_module(name) {
                    Some(DotLeft::Module(ModRef::Source(core)))
                } else if self.builtin_modules.contains(name) {
                    Some(DotLeft::Module(ModRef::Builtin(name.clone())))
                } else if let Some(def) = scope
                    .get(Ns::Type, name)
                    .map(|e| e.target)
                    .filter(|&d| self.program.defs[d].kind == DefKind::Enum)
                {
                    // An enum is looked up only when no module of that name is in scope, the
                    // built-in modules included (`[module.resolution]`).
                    Some(DotLeft::Enum(def, range))
                } else {
                    self.prelude[Ns::Type as usize]
                        .get(name)
                        .copied()
                        .filter(|&d| !self.program.hides_experimental(module, d))
                        .and_then(|d| match self.program.defs[d].kind {
                            DefKind::Trait => Some(DotLeft::Trait(d)),
                            // `Ordering.Less` (`[module.resolution]`).
                            DefKind::Enum if scope.get(Ns::Type, name).is_none() => {
                                Some(DotLeft::Enum(d, range))
                            }
                            _ => None,
                        })
                }
            }
        };
        if found.is_some() {
            return found;
        }
        // If it is a name of another kind, say so.
        if let Some(def) = self.lookup(module, Ns::Type, name) {
            let found = self.program.defs[def].kind.describe();
            self.error(
                module,
                range,
                DiagnosticKind::WrongKind {
                    name: name.clone(),
                    expected: Expected::ModuleOrTrait,
                    found,
                },
            );
            return None;
        }
        let mut candidates: Vec<SmolStr> = self.scopes[module].modules.keys().cloned().collect();
        candidates.extend(self.builtin_modules.iter().cloned());
        candidates.extend(
            self.modules
                .iter()
                .filter(|&(id, _)| self.modules.is_core(id) && self.modules.can_see(module, id))
                .map(|(_, m)| m.name.last().clone()),
        );
        candidates.extend(self.candidates(module, Ns::Type).into_iter().filter(|n| {
            self.lookup(module, Ns::Type, n)
                .is_some_and(|d| self.program.defs[d].kind == DefKind::Trait)
        }));
        let suggestion = best_match(name, &candidates);
        self.error(
            module,
            range,
            DiagnosticKind::UndefinedName {
                name: name.clone(),
                expected: Expected::ModuleOrTrait,
                suggestion,
            },
        );
        None
    }

    /// A non-pub definition from another module is reported, then still returned so resolution
    /// can continue. Reports and returns `None` if not found.
    pub(crate) fn module_member(
        &mut self,
        module: ModuleId,
        target: &ModRef,
        ns: Ns,
        name: &SmolStr,
        range: TextRange,
    ) -> Option<DefId> {
        match target {
            ModRef::Source(target) => {
                let target = *target;
                if ns == Ns::Ctor {
                    // A variant of two enums of M is ambiguous as `M.V` (E2114); when only one of
                    // them is visible here, `M.V` names that one (`[module.resolution]`).
                    match self.visible_variants(target, module, name).as_slice() {
                        [] => {}
                        [only] => return Some(*only),
                        variants => {
                            let qualifier = self.modules[target].name.last().clone();
                            self.ambiguous_variant(module, range, name, variants, Some(qualifier));
                            return None;
                        }
                    }
                }
                // `M.External` names the External of M unless M defines `External`
                // (`[effect.external]`).
                let found = self.scopes[target]
                    .get(ns, name)
                    .filter(|e| !e.imported)
                    .map(|e| e.target)
                    .or_else(|| {
                        self.scopes[target]
                            .get(ns, name)
                            .is_none()
                            .then(|| self.external_named(target, ns, name))
                            .flatten()
                    })
                    .filter(|&def| !self.program.hides_experimental(module, def));
                let module_name = self.modules[target].name.clone();
                match found {
                    Some(def) => {
                        if target != module && !self.program.defs[def].is_pub {
                            self.error(
                                module,
                                range,
                                DiagnosticKind::Private {
                                    name: name.clone(),
                                    module: module_name,
                                },
                            );
                        }
                        Some(def)
                    }
                    None => {
                        let left = module_name.last().clone();
                        let owner: SmolStr = module_name.to_string().into();
                        if self.variant_of_hidden_enum(module, &left, &owner, ns, name, range) {
                            return None;
                        }
                        let suggestion = best_match(name, self.declared_names(target, ns, module));
                        self.error(
                            module,
                            range,
                            DiagnosticKind::UndefinedMember {
                                name: name.clone(),
                                owner: module_name.to_string().into(),
                                owner_kind: "module",
                                suggestion,
                            },
                        );
                        None
                    }
                }
            }
            ModRef::Builtin(target) => {
                let kind = self.builtins.lookup(target, name);
                let fits = match (kind, ns) {
                    (Some(BuiltinKind::Fn), Ns::Value) => Some(DefKind::Fn),
                    (Some(BuiltinKind::Type), Ns::Type) => Some(DefKind::BuiltinType),
                    _ => None,
                };
                let Some(kind) = fits else {
                    if self.variant_of_hidden_enum(module, target, target, ns, name, range) {
                        return None;
                    }
                    let candidates = self.builtins.names(target);
                    let suggestion = best_match(name, &candidates);
                    self.error(
                        module,
                        range,
                        DiagnosticKind::UndefinedMember {
                            name: name.clone(),
                            owner: target.clone(),
                            owner_kind: "module",
                            suggestion,
                        },
                    );
                    return None;
                };
                let key = (target.clone(), name.clone());
                if let Some(&def) = self.builtin_defs.get(&key) {
                    return Some(def);
                }
                let def = self.program.defs.alloc(DefData {
                    name: name.clone(),
                    kind,
                    module: DefModule::Builtin(target.clone()),
                    parent: None,
                    span: None,
                    is_pub: true,
                    is_opaque: false,
                });
                self.builtin_defs.insert(key, def);
                Some(def)
            }
        }
    }

    /// E2102 for `X.Y` where the module X has no Y and an enum X in scope has a variant Y, with a
    /// help that names the form to write (`[module.resolution]`): qualified by the module of the
    /// enum, or unqualified for an enum of the Prelude or of `module` itself. The module X still
    /// comes first; the help does not change what `X.Y` resolves to. `owner` is the name of the
    /// module X for the message. Returns whether it reported.
    fn variant_of_hidden_enum(
        &mut self,
        module: ModuleId,
        left: &SmolStr,
        owner_name: &SmolStr,
        ns: Ns,
        name: &SmolStr,
        range: TextRange,
    ) -> bool {
        if ns != Ns::Ctor {
            return false;
        }
        let Some(owner) = self
            .lookup(module, Ns::Type, left)
            .filter(|&d| self.program.defs[d].kind == DefKind::Enum)
        else {
            return false;
        };
        if self
            .variant(owner, name)
            .is_none_or(|v| self.program.hides_experimental(module, v))
        {
            return false;
        }
        // An enum not in the scope of the module is one of the Prelude.
        let prelude = self.scopes[module].get(Ns::Type, left).is_none();
        let write = match &self.program.defs[owner].module {
            DefModule::Source(m) if *m != module && !prelude => {
                format!("{}.{left}.{name}", self.modules[*m].name.last()).into()
            }
            _ => name.clone(),
        };
        self.error(
            module,
            range,
            DiagnosticKind::VariantOfHiddenEnum {
                name: name.clone(),
                module: owner_name.clone(),
                enum_name: left.clone(),
                write,
                prelude,
            },
        );
        true
    }

    /// E2114 for `name`, a variant of each enum of `variants` (`[module.resolution]`). The help
    /// writes each with its enum, after `qualifier` when the name was written qualified by its
    /// module.
    pub(crate) fn ambiguous_variant(
        &mut self,
        module: ModuleId,
        range: TextRange,
        name: &SmolStr,
        variants: &[DefId],
        qualifier: Option<SmolStr>,
    ) {
        let enums: Vec<SmolStr> = variants
            .iter()
            .filter_map(|&v| self.enum_of_variant(v))
            .map(|e| self.program.defs[e].name.clone())
            .collect();
        self.error(
            module,
            range,
            DiagnosticKind::AmbiguousVariant {
                name: name.clone(),
                enums,
                qualifier,
            },
        );
    }

    /// If a bundled core module or built-in module `X` has a type `X` of the same name, returns
    /// it (`Map[K, V]`, spec 5.7, 4.6). Used in type positions when the name is not a type
    /// parameter, a module definition or import, or a Prelude name.
    pub(crate) fn builtin_eponymous_type(
        &mut self,
        module: ModuleId,
        name: &SmolStr,
    ) -> Option<DefId> {
        if let Some(core) = self.core_module(name) {
            return self.scopes[core]
                .get(Ns::Type, name)
                .filter(|e| !e.imported && self.program.defs[e.target].is_pub)
                .map(|e| e.target);
        }
        if !self.builtin_modules.contains(name)
            || self.builtins.lookup(name, name) != Some(BuiltinKind::Type)
        {
            return None;
        }
        let target = ModRef::Builtin(name.clone());
        self.module_member(module, &target, Ns::Type, name, TextRange::default())
    }

    /// A single-segment bundled core module. Can be written left of `.` without an import
    /// (spec 4.6).
    fn core_module(&self, name: &SmolStr) -> Option<ModuleId> {
        self.modules
            .lookup(&ModuleName::new([name.clone()]))
            .filter(|&id| self.modules.is_core(id))
    }

    /// If the bundled core has a `Prelude`, its pub definitions override the Prelude names.
    /// Names it does not define stay as in the built-in Prelude ([`build_prelude`]), so the
    /// Prelude can move to the bundled `prelude.emel` a name at a time.
    fn use_core_prelude(&mut self) {
        let Some(prelude) = self.core_module(&SmolStr::new(crate::PRELUDE)) else {
            return;
        };
        for ns in NAMESPACES {
            let defs: Vec<(SmolStr, DefId)> = self.scopes[prelude].names[ns as usize]
                .iter()
                .filter(|(_, e)| !e.imported && self.program.defs[e.target].is_pub)
                .map(|(n, e)| (n.clone(), e.target))
                .collect();
            for (name, def) in defs {
                if let Some(old) = self.prelude[ns as usize].insert(name, def) {
                    self.program.prelude.defs.retain(|&d| d != old);
                }
                if !self.program.prelude.defs.contains(&def) {
                    self.program.prelude.defs.push(def);
                }
            }
        }
    }

    /// The module table.
    pub(crate) fn modules(&self) -> &ModuleMap {
        self.modules
    }

    /// Whether `module` is part of the bundled core.
    pub(crate) fn is_core(&self, module: ModuleId) -> bool {
        self.modules.is_core(module)
    }

    /// The definition or import `name` of `module` in the namespace `ns`.
    pub(crate) fn scope_entry(
        &self,
        module: ModuleId,
        ns: Ns,
        name: &str,
    ) -> Option<&Entry<DefId>> {
        self.scopes[module].get(ns, name)
    }

    /// Whether a module named `name` is in scope in `module`.
    pub(crate) fn module_in_scope(&self, module: ModuleId, name: &str) -> bool {
        self.scopes[module].modules.contains_key(name)
    }

    /// Whether `effect` is declared as a label ([`Resolver::labels`]).
    pub(crate) fn is_label(&self, effect: DefId) -> bool {
        self.labels.contains_key(&effect)
    }

    /// The underlying effect of the label `effect` as written in its declaration (`State[Int]`).
    pub(crate) fn label_base_text(&self, effect: DefId) -> Option<SmolStr> {
        self.labels.get(&effect).cloned()
    }

    /// Whether only the host provides `effect` ([`Program::is_provided_by_host`]), with the kind
    /// that messages call it: `host effect`, `host kind`, or `effect` for External.
    pub(crate) fn host_provided(&self, effect: DefId) -> Option<&'static str> {
        let program = &self.program;
        program.is_provided_by_host(effect).then(|| {
            if program.is_host_kind(effect) {
                "host kind"
            } else if program.is_host_effect(effect) {
                "host effect"
            } else {
                DefKind::Effect.describe()
            }
        })
    }

    /// The inner handlers of `handler` and their constructors ([`Resolver::inner_handlers`]).
    pub(crate) fn inner_handlers(&self, handler: DefId) -> Vec<(DefId, Option<DefId>)> {
        self.inner_handlers
            .get(&handler)
            .cloned()
            .unwrap_or_default()
    }

    /// The trait functions or effect operations of `owner` ([`Resolver::members`]).
    pub(crate) fn members_of(&self, owner: DefId) -> impl Iterator<Item = DefId> + '_ {
        self.members.get(&owner).into_iter().flatten().copied()
    }

    pub(crate) fn member(&self, owner: DefId, name: &str) -> Option<DefId> {
        self.members
            .get(&owner)?
            .iter()
            .copied()
            .find(|&d| self.program.defs[d].name == name)
    }

    pub(crate) fn member_names(&self, owner: DefId) -> Vec<SmolStr> {
        self.members_of(owner)
            .map(|d| self.program.defs[d].name.clone())
            .collect()
    }

    /// For diagnostic messages.
    pub(crate) fn def_module_name(&self, def: DefId) -> ModuleName {
        match &self.program.defs[def].module {
            DefModule::Source(m) => self.modules[*m].name.clone(),
            DefModule::Prelude => ModuleName::new([crate::PRELUDE]),
            DefModule::Builtin(name) => ModuleName::new([name.clone()]),
        }
    }
}

/// The HIR while it is built. The resolver owns it; lowering reads it and adds to it only through
/// these methods.
impl Resolver<'_> {
    pub(crate) fn twin_handler(&self, def: DefId) -> Option<DefId> {
        self.program.twin_handler(def)
    }

    pub(crate) fn label_base(&self, effect: DefId) -> Option<DefId> {
        self.program.label_base(effect)
    }

    /// The entry of [`Program::alias_uses`] for `expr`, if there is one.
    pub(crate) fn alias_use(&self, expr: ExprId) -> Option<LocalId> {
        self.program.alias_uses.get(expr).copied()
    }

    pub(crate) fn def(&self, def: DefId) -> &DefData {
        &self.program.defs[def]
    }

    pub(crate) fn expr(&self, expr: ExprId) -> &Expr {
        &self.program.exprs[expr]
    }

    pub(crate) fn pat(&self, pat: PatId) -> &Pat {
        &self.program.pats[pat]
    }

    pub(crate) fn local(&self, local: LocalId) -> &LocalData {
        &self.program.locals[local]
    }

    /// Whether the type arguments `a` and `b` are the same types as written, name by name
    /// (`[effect.use]`). A clause of a function type that is left out is the empty one, and the
    /// order in a set does not matter.
    pub(crate) fn same_types(&self, a: &[TypeId], b: &[TypeId]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(&a, &b)| self.same_type(a, b))
    }

    fn same_type(&self, a: TypeId, b: TypeId) -> bool {
        let types = &self.program.types;
        let is_unit = |ty: Option<TypeId>| ty.is_none_or(|t| types[t].kind == TypeKind::Unit);
        let same_effects = |a: &[EffectRef], b: &[EffectRef]| {
            let within = |a: &[EffectRef], b: &[EffectRef]| {
                a.iter().all(|x| {
                    b.iter()
                        .any(|y| x.res == y.res && self.same_types(&x.args, &y.args))
                })
            };
            within(a, b) && within(b, a)
        };
        let same_errors = |a: &[(Res, Span)], b: &[(Res, Span)]| {
            let within = |a: &[(Res, Span)], b: &[(Res, Span)]| {
                a.iter().all(|(x, _)| b.iter().any(|(y, _)| x == y))
            };
            within(a, b) && within(b, a)
        };
        fn errors(set: &Option<ErrorSet>) -> &[(Res, Span)] {
            set.as_ref().map_or(&[], |s| &s.items)
        }
        fn effects(set: &Option<EffectSet>) -> &[EffectRef] {
            set.as_ref().map_or(&[], |s| &s.items)
        }
        match (&types[a].kind, &types[b].kind) {
            (TypeKind::Path { res: r, args: x }, TypeKind::Path { res: s, args: y }) => {
                r == s && self.same_types(x, y)
            }
            (TypeKind::SelfType, TypeKind::SelfType) | (TypeKind::Unit, TypeKind::Unit) => true,
            (TypeKind::Tuple(x), TypeKind::Tuple(y)) => self.same_types(x, y),
            (
                TypeKind::Fn {
                    params: p,
                    ret: r,
                    fails: e,
                    uses: u,
                },
                TypeKind::Fn {
                    params: q,
                    ret: s,
                    fails: f,
                    uses: v,
                },
            ) => {
                let same_ret = match (r, s) {
                    (Some(r), Some(s)) => self.same_type(*r, *s),
                    _ => is_unit(*r) && is_unit(*s),
                };
                same_ret
                    && self.same_types(p, q)
                    && same_errors(errors(e), errors(f))
                    && same_effects(effects(u), effects(v))
            }
            (TypeKind::Cap(x), TypeKind::Cap(y)) => same_effects(x, y),
            (TypeKind::ErrorSet(x), TypeKind::ErrorSet(y)) => same_errors(&x.items, &y.items),
            (TypeKind::EffectSet(x), TypeKind::EffectSet(y)) => same_effects(&x.items, &y.items),
            _ => false,
        }
    }

    pub(crate) fn alloc_expr(&mut self, expr: Expr) -> ExprId {
        self.program.exprs.alloc(expr)
    }

    pub(crate) fn alloc_pat(&mut self, pat: Pat) -> PatId {
        self.program.pats.alloc(pat)
    }

    pub(crate) fn alloc_type(&mut self, ty: TypeRef) -> TypeId {
        self.program.types.alloc(ty)
    }

    pub(crate) fn alloc_local(&mut self, local: LocalData) -> LocalId {
        self.program.locals.alloc(local)
    }

    /// The fn of a default value of the fn `owner` ([`Program::param_defaults`]).
    pub(crate) fn alloc_default_fn(
        &mut self,
        module: ModuleId,
        name: SmolStr,
        owner: DefId,
    ) -> DefId {
        let def = self.program.defs.alloc(DefData {
            name,
            kind: DefKind::Fn,
            module: DefModule::Source(module),
            parent: None,
            span: None,
            is_pub: false,
            is_opaque: false,
        });
        self.program.default_owners.insert(def, owner);
        def
    }

    /// Records into [`Program::param_defaults`].
    pub(crate) fn set_param_defaults(&mut self, owner: DefId, defaults: Vec<ParamDefault>) {
        self.program.param_defaults.insert(owner, defaults);
    }

    /// The contents of the declaration `def`, once lowered.
    pub(crate) fn insert_item(&mut self, def: DefId, item: Item) {
        self.program.items.insert(def, item);
    }

    pub(crate) fn set_local_kind(&mut self, local: LocalId, kind: LocalKind) {
        self.program.locals[local].kind = kind;
    }

    /// Records into [`Program::member_labels`].
    pub(crate) fn set_member_label(&mut self, expr: ExprId, label: DefId) {
        self.program.member_labels.insert(expr, label);
    }

    /// Records into [`Program::alias_uses`].
    pub(crate) fn set_alias_use(&mut self, expr: ExprId, alias: LocalId) {
        self.program.alias_uses.insert(expr, alias);
    }

    /// Records into [`Program::effect_aliases`].
    pub(crate) fn add_effect_alias(&mut self, effect: EffectRef) {
        self.program.effect_aliases.push(effect);
    }

    /// Records into [`Program::alias_scopes`].
    pub(crate) fn set_alias_scope(&mut self, alias: LocalId, scope: TextRange) {
        self.program.alias_scopes.insert(alias, scope);
    }

    /// Records into [`Program::instead_pats`].
    pub(crate) fn set_instead_pat(&mut self, pat: PatId) {
        self.program.instead_pats.insert(pat, ());
    }

    /// Records into [`Program::scoped_withs`].
    pub(crate) fn set_scoped_with(&mut self, with: ExprId, stmt: TextRange) {
        self.program.scoped_withs.insert(with, stmt);
    }

    /// Records into [`Program::non_patterns`].
    pub(crate) fn set_non_patterns(&mut self, pat: PatId, exprs: Vec<ExprId>) {
        self.program.non_patterns.insert(pat, exprs);
    }

    /// Puts `stmts` before the statements of `expr` if it is a block; otherwise hands them back.
    pub(crate) fn prepend_to_block(&mut self, expr: ExprId, stmts: Vec<Stmt>) -> Option<Vec<Stmt>> {
        match &mut self.program.exprs[expr].kind {
            ExprKind::Block(block) => {
                block.stmts.splice(0..0, stmts);
                None
            }
            _ => Some(stmts),
        }
    }
}

pub(crate) fn child_token(
    node: &SyntaxNode,
    kind: emela_syntax::SyntaxKind,
) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == kind)
}
