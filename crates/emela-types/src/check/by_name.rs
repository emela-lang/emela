//! What becomes an error in the next minor version, in which an effect with type parameters is used
//! only through capabilities and labels (`[effect.decl]`, `[open.next]`), and which can be told
//! from the names that are resolved:
//!
//! - W4301: the name of such an effect where only a capability or a label is to stand, and a result
//!   type in which a capability set is that name (`[type.rules]`);
//! - W4103: an item that opens a test handler of std without the capabilities of its states;
//! - W5101: an fn with `@entry(Http.serve)`, which takes no capability of its background.
//!
//! W4102, the items without a name that provide such an effect, is in `body/by_name.rs`.
//!
//! The bundled sources are left out: they keep the names that the test handlers and `Http.serve`
//! have until that version, and what they do is not the program's.

use emela_resolve::hir::{
    DefId, DefKind, DefModule, EffectRef, ExprKind, Item, Program, RefTarget, Res, Span, Stmt,
    SupplyArgs, TypeId, TypeKind,
};
use rustc_hash::FxHashSet;
use smol_str::SmolStr;

use crate::body::item_with_params;
use crate::check::export::is_http_serve;
use crate::decl::lower::TyTable;
use crate::decl::signature::Signatures;
use crate::decl::traits::in_core;
use crate::diagnostic::{Diagnostic, DiagnosticKind, GenericEffectByName, RewrittenLater};
use crate::ty::{Row, RowElem, SetKind, Tag, Ty, TyParam};

/// The test handlers of std that take their states as arguments from the next minor version, with
/// their modules.
const TEST_HANDLERS: [(&str, &str); 8] = [
    ("Console", "TestConsole"),
    ("Clock", "TestClock"),
    ("Process", "TestStdin"),
    ("Process", "TestStdout"),
    ("Process", "TestStderr"),
    ("FileSystem", "TestFileSystem"),
    ("Http", "TestHttp"),
    ("Command", "TestCommand"),
];

pub(crate) fn check(
    program: &Program,
    ty_table: &TyTable,
    sigs: &Signatures,
    diags: &mut Vec<Diagnostic>,
) {
    let mut names = Names {
        program,
        spawn: program.std_def("Task", "Spawn"),
        seen: FxHashSet::default(),
        found: Vec::new(),
    };
    names.types();
    names.definitions();
    names.expressions(diags);
    names.result_types(ty_table, sigs);
    diags.extend(names.found);
    test_handlers(program, diags);
    services(program, ty_table, sigs, diags);
}

fn is_bundled(program: &Program, span: Span) -> bool {
    in_core(program, &DefModule::Source(span.module))
}

/// Collects W4301.
struct Names<'a> {
    program: &'a Program,
    spawn: Option<DefId>,
    /// A signature that the compiler makes (`@entry`) has the types of a written one.
    seen: FxHashSet<(Span, DefId)>,
    found: Vec<Diagnostic>,
}

impl Names<'_> {
    /// The R of the function types, and the effect sets written as type arguments.
    fn types(&mut self) {
        let program = self.program;
        for (_, ty) in program.types.iter() {
            match &ty.kind {
                TypeKind::Fn {
                    uses: Some(uses), ..
                }
                | TypeKind::EffectSet(uses) => self.refs(&uses.items),
                _ => {}
            }
        }
    }

    /// The uses clauses, and the items of the layers that open a handler member.
    fn definitions(&mut self) {
        for (_, item) in self.program.items.iter() {
            match item {
                Item::Fn(f) | Item::TraitFn(f) => {
                    self.refs(f.sig.uses.iter().flat_map(|u| &u.items));
                }
                Item::Layer(layer) => {
                    for m in &layer.members {
                        self.opened(m.res, m.span);
                    }
                }
                _ => {}
            }
        }
    }

    /// The effect aliases, the uses clauses of the local fns, the items of the `with`s, and the
    /// handler members opened in an init.
    fn expressions(&mut self, diags: &[Diagnostic]) {
        let program = self.program;
        self.refs(&program.effect_aliases);
        for (id, e) in program.exprs.iter() {
            match &e.kind {
                ExprKind::Block(block) => {
                    for stmt in &block.stmts {
                        if let Stmt::LocalFn(f) = stmt {
                            self.refs(f.sig.uses.iter().flat_map(|u| &u.items));
                        }
                    }
                }
                // The `with` that a call with an effect alias as an argument stands for: the alias
                // is reported.
                ExprKind::With { handlers, .. } if program.alias_argument(handlers).is_some() => {}
                ExprKind::With { handlers, .. } => {
                    // What is opened through an effect alias is E4404.
                    for item in handlers.iter().filter(|i| i.through_alias.is_none()) {
                        if let Some(effect) = item.bound_effect(program)
                            && program.is_generic_effect(effect)
                        {
                            let open = program.twin_handler(effect);
                            let open = open.map(|h| item_with_params(program, h));
                            let span = self.name_in(item.span, effect);
                            self.written(effect, &item.ty_args, span, open);
                        }
                        if item.label.is_none() {
                            self.opened(item.res, item.span);
                        }
                        let Some((Res::Def(by), span)) = item.by else {
                            continue;
                        };
                        if program.is_generic_effect(by) {
                            self.written(by, &item.by_args, span, None);
                        } else if item.by_label.is_none() {
                            self.opened(Res::Def(by), span);
                        }
                    }
                }
                // Anywhere but in an init, it is E4106.
                ExprKind::Path(res @ Res::Def(_))
                    if program.member_labels.get(id).is_none()
                        && !diags.iter().any(|d| {
                            matches!(d.kind, DiagnosticKind::MemberOutsideInit { .. })
                                && d.span.is_some_and(|s| {
                                    s.module == e.span.module
                                        && s.range.intersect(e.span.range).is_some()
                                })
                        }) =>
                {
                    self.opened(*res, e.span);
                }
                _ => {}
            }
        }
    }

    /// The result types in which a capability set is the name of the effect, as no parameter has a
    /// capability of it (`[type.rules]`).
    fn result_types(&mut self, ty_table: &TyTable, sigs: &Signatures) {
        let program = self.program;
        for (def, item) in program.items.iter() {
            // The fn of a default value has the types of the fn that it belongs to.
            if program.default_owners.contains_idx(def) {
                continue;
            }
            let (Item::Fn(f) | Item::TraitFn(f)) = item else {
                continue;
            };
            let Some(span) = f.sig.ret.and_then(|ty| program.types[ty].span) else {
                continue;
            };
            let Some(sig) = sigs.get(def) else {
                continue;
            };
            let Ty::Fn(ty) = &sig.scheme.ty else {
                continue;
            };
            let mut found: Vec<(Tag, bool)> = Vec::new();
            ty.ret.visit(&mut |t| {
                // The effect of a declaration with hidden sets has the type parameters of that
                // declaration.
                let (row, is_written) = match t {
                    Ty::Cap(_, row) => (row, true),
                    Ty::Set(SetKind::Caps, row) => (row, false),
                    _ => return,
                };
                for elem in row.elems() {
                    if let RowElem::Tag(tag) = elem
                        && program.is_generic_effect(tag.def)
                    {
                        found.push((tag.clone(), is_written));
                    }
                }
            });
            for (tag, is_written) in found {
                let written = shown(ty_table, &sig.scheme.params, &tag, is_written);
                let example = program.capability_example(tag.def, written.clone());
                let effect = written.map_or_else(|| program.defs[tag.def].name.clone(), |w| w.0);
                self.push(tag.def, effect, example, span, None);
            }
        }
    }

    fn refs<'r>(&mut self, refs: impl IntoIterator<Item = &'r EffectRef>) {
        for e in refs {
            if let Res::Def(def) = e.res
                && self.program.is_generic_effect(def)
            {
                self.written(def, &e.args, e.span, None);
            }
        }
    }

    /// A handler member opened through the name of its effect (`E.M(...)`), when `res` is one. At
    /// the name of the effect.
    fn opened(&mut self, res: Res, span: Span) {
        let program = self.program;
        if let Res::Def(member) = res
            && program.defs[member].kind == DefKind::Member
            && let Some(effect) = program.defs[member].parent
            && program.is_generic_effect(effect)
        {
            let span = self.name_in(span, effect);
            self.written(effect, &[], span, None);
        }
    }

    /// Where the name of `effect` is written in `within`.
    fn name_in(&self, within: Span, effect: DefId) -> Span {
        (self.program.refs.iter())
            .find(|r| {
                r.target == RefTarget::Def(effect)
                    && r.span.module == within.module
                    && within.range.contains_range(r.span.range)
            })
            .map_or(within, |r| r.span)
    }

    fn written(&mut self, effect: DefId, args: &[TypeId], span: Span, open: Option<SmolStr>) {
        let name = self.program.effect_as_written(effect, args);
        let example = self.program.written_capability_example(effect, args);
        self.push(effect, name, example, span, open);
    }

    fn push(
        &mut self,
        def: DefId,
        effect: SmolStr,
        example: emela_resolve::CapabilityExample,
        span: Span,
        open: Option<SmolStr>,
    ) {
        if is_bundled(self.program, span)
            || self.program.is_in_non_pattern(span)
            || !self.seen.insert((span, def))
        {
            return;
        }
        let note = if self.program.is_std_state(def) {
            Some(RewrittenLater::State)
        } else if self.spawn == Some(def) {
            Some(RewrittenLater::Spawn)
        } else {
            None
        };
        self.found.push(Diagnostic {
            span: Some(span),
            kind: DiagnosticKind::GenericEffectByName(Box::new(GenericEffectByName {
                effect,
                example,
                open,
                note,
            })),
        });
    }
}

/// `tag` with its type arguments, and whether they are concrete. `None` when they are not known.
fn shown(
    ty_table: &TyTable,
    params: &[TyParam],
    tag: &Tag,
    has_params: bool,
) -> Option<(SmolStr, bool)> {
    let mut is_known = !tag.args.is_empty();
    let mut is_concrete = true;
    for arg in &tag.args {
        arg.visit(&mut |t| match t {
            Ty::Error | Ty::Var(_) => is_known = false,
            Ty::Bound(_) => is_concrete = false,
            Ty::Set(_, row) => {
                is_concrete &= !(row.elems().iter()).any(|e| matches!(e, RowElem::Bound(_)));
            }
            _ => {}
        });
    }
    let row = Row::of_tag(tag.clone());
    (is_known && (has_params || is_concrete)).then(|| {
        let shown = row.display_effects(&ty_table.cons, params).to_string();
        (shown.into(), is_concrete)
    })
}

/// W4103.
fn test_handlers(program: &Program, diags: &mut Vec<Diagnostic>) {
    let handlers = TEST_HANDLERS.map(|(module, name)| program.std_def(module, name));
    let mut opens = |res: Res, args: Option<&SupplyArgs>, span: Span| {
        if let Res::Def(def) = res
            && handlers.contains(&Some(def))
            && args.is_none_or(|a| a.args.is_empty())
            && !is_bundled(program, span)
        {
            diags.push(Diagnostic {
                span: Some(span),
                kind: DiagnosticKind::TestHandlerWithoutStates {
                    handler: program.defs[def].name.clone(),
                },
            });
        }
    };
    for (_, e) in program.exprs.iter() {
        if let ExprKind::With { handlers, .. } = &e.kind {
            for item in handlers {
                let (res, args) = item.supplier();
                opens(res, args, item.supplier_span());
            }
        }
    }
    for (_, item) in program.items.iter() {
        if let Item::Layer(layer) = item {
            for m in &layer.members {
                opens(m.res, m.args.as_ref(), m.span);
            }
        }
    }
}

/// W5101.
fn services(program: &Program, ty_table: &TyTable, sigs: &Signatures, diags: &mut Vec<Diagnostic>) {
    let spawn = program.std_def("Task", "Spawn");
    for (def, item) in program.items.iter() {
        let Item::Fn(f) = item else {
            continue;
        };
        let serves = |r: Option<Res>| matches!(r, Some(Res::Def(d)) if is_http_serve(program, d));
        if !f.entries.iter().any(|e| serves(e.adapter)) {
            continue;
        }
        let errors = sigs.get(def).and_then(|sig| {
            let Ty::Fn(ty) = &sig.scheme.ty else {
                return None;
            };
            let tag = ty.uses.tags().find(|t| Some(t.def) == spawn)?;
            Some(match tag.args.first() {
                Some(Ty::Set(SetKind::Errors, row)) if row.tags().count() == row.elems().len() => {
                    SmolStr::new(row.display(&ty_table.cons).to_string())
                }
                _ => SmolStr::new_static("{}"),
            })
        });
        let request = f.sig.params.first();
        diags.push(Diagnostic {
            span: program.defs[def].span,
            kind: DiagnosticKind::ServeWithoutBackground {
                function: program.defs[def].name.clone(),
                request: request.map_or("request".into(), |p| program.locals[p.local].name.clone()),
                errors,
            },
        });
    }
}
