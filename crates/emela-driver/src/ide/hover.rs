//! Hover information (LSP hover). Looks up the type of the name or expression under the cursor in
//! the type checking results.
//!
//! E (error sets) and R (effect sets) do not normally appear in source, so they are shown here
//! (spec 9.3).

use emela_resolve::ModuleId;
use emela_resolve::hir::{
    DefId, DefKind, ExprId, ExprKind, Item, LocalKind, Program, RefTarget, Res,
};
use emela_types::{
    CapElem, CapId, ProgramTypes, Row, RowElem, SetKind, Supplier, Tag, Ty, TyParam,
};
use line_index::{TextRange, TextSize};

use crate::check::analysis::Analysis;
use crate::check::program::TypedProgram;
use crate::source::FileId;

/// `contents` is Markdown. `range` is the position of the hovered name or expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverInfo {
    pub range: TextRange,
    pub contents: String,
}

/// Information at `offset` in `file`.
///
/// - A definition name (fn, const, constructor): `name: type`, the declared type (generalized if
///   inferred). Suspend fns (effect operations and external functions) get `suspend` before the
///   type.
/// - A handler name: `handler H(fields): E` (`E[Int]` with type arguments), plus
///   `init(params) fails E` if init has parameters or an E, and `uses { R }` if it has dependencies
///   (shows whether Async remains).
/// - A layer name: `layer L { handlers in initialization order }`, plus `uses { R }` for dependencies
///   unmet inside the layer.
/// - A label name: its declaration, `effect Debug of Log default`.
/// - A name that refers to a definition, wherever it is written (an import, a pattern, an item of
///   a `with`): as the name of that definition.
/// - A local, or a reference to one: likewise `name: type`.
/// - Any other expression: its type, plus `fails E` if E is not empty and `uses { R }` if R is not
///   empty.
/// - A function, a local variable or an expression that may hold capabilities: a line
///   `holds: ...` with the roots it may hold, each with the `with` or scope that provides it
///   (`[lsp.hover]`).
///
/// The innermost (shortest) one is chosen.
pub(crate) fn hover(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    offset: TextSize,
) -> Option<HoverInfo> {
    let mut info = hover_type(program, analysis, file, offset);
    let module = analysis.files.iter().find(|(_, f)| **f == file)?.0;
    let hir = &program.hir;
    let docs = crate::ide::documentation::Documentation::default();
    let mut doc = None;
    if let Some((def, range)) =
        declared_at(program, module, offset).or_else(|| referred_at(program, module, offset))
    {
        if matches!(hir.item(def), Some(Item::Fn(_) | Item::TraitFn(_)))
            && program.types.sigs.get(def).is_none()
            && let Some(span) = hir.defs[def].span
            && let Some(text) = crate::ide::documentation::written_signature(analysis, span)
        {
            info = Some(HoverInfo {
                range,
                contents: code(&text),
            });
        }
        doc = docs.definition(program, analysis, def);
    }
    // Handler and trait implementations have name spans but no definition IDs of their own.
    for (def, _) in hir.defs.iter() {
        let span = match hir.item(def) {
            Some(Item::Handler(h)) => h
                .ops
                .iter()
                .map(|op| op.name.span)
                .find(|s| s.module == module && s.range.contains(offset)),
            Some(Item::Impl(i)) => i
                .fns
                .iter()
                .map(|f| f.name.span)
                .find(|s| s.module == module && s.range.contains(offset)),
            _ => None,
        };
        if let Some(span) = span {
            if let Some(text) = crate::ide::documentation::written_signature(analysis, span) {
                info = Some(HoverInfo {
                    range: span.range,
                    contents: code(&text),
                });
            }
            doc = docs.at(analysis, span);
            break;
        }
    }
    // Field declarations have no definition ID.
    for (def, _) in hir.defs.iter() {
        let Some(fields) = hir.item(def).and_then(crate::ide::documentation::fields) else {
            continue;
        };
        if let Some(field) = fields
            .iter()
            .find(|f| f.span.module == module && f.span.range.contains(offset))
        {
            if let Some(span) = hir.types[field.ty].span
                && let Some(&source) = analysis.files.get(span.module)
                && let Some(ty) = analysis.sources[source]
                    .text()
                    .get(usize::from(span.range.start())..usize::from(span.range.end()))
            {
                info = Some(HoverInfo {
                    range: field.span.range,
                    contents: code(&format!("{}: {ty}", field.name)),
                });
            }
            doc = docs.at(analysis, field.span);
            break;
        }
    }
    // Capability operations and record projections are resolved by the type checker.
    if let Some((expr, _, base, name)) = hir
        .exprs
        .iter()
        .filter_map(|(id, e)| {
            let ExprKind::Field { base, name } = &e.kind else {
                return None;
            };
            (name.span.module == module && name.span.range.contains(offset))
                .then_some((id, e, *base, name))
        })
        .min_by_key(|(_, e, _, _)| e.span.range.len())
    {
        let types = &program.types;
        if let Some(&def) = types.ops.get(expr).or_else(|| types.methods.get(expr)) {
            doc = docs.definition(program, analysis, def);
        } else if let Some(Ty::Named(con, _)) = program.types.exprs.get(base) {
            let owner = program.types.ty_table.def(*con);
            doc = docs.field(program, analysis, owner, &name.name);
        }
    }
    // A local fn, at its name or a reference to it (`[fn.local]`).
    let local = hir
        .refs
        .iter()
        .find_map(|r| match r.target {
            RefTarget::Local(l) if r.span.module == module && r.span.range.contains(offset) => {
                Some(l)
            }
            _ => None,
        })
        .or_else(|| {
            hir.locals.iter().find_map(|(l, data)| {
                (data.span.module == module && data.span.range.contains(offset)).then_some(l)
            })
        });
    if let Some(l) = local
        && hir.locals[l].kind == LocalKind::LocalFn
    {
        doc = crate::ide::documentation::local_fn_doc(analysis, hir.locals[l].span);
    }
    if info.is_none()
        && let Some((range, text, comment)) =
            crate::ide::documentation::unnamed_doc(analysis, module, offset)
    {
        info = Some(HoverInfo {
            range,
            contents: code(&text),
        });
        doc = Some(comment);
    }
    let mut info = info?;
    if let Some(doc) = doc {
        info.contents.push_str("\n\n---\n\n");
        info.contents.push_str(&doc);
    }
    Some(info)
}

/// The line `capabilities: ...` (`[lsp.hover]`): the capabilities the type `ty` records, each by
/// the variable of its named item, the handler of an item without a name (the handler member as
/// written without its arguments, for an item that opens one), the parameter that received it,
/// or `any` for a parameter of a quantified function type. Empty when it records none.
fn capabilities_line(program: &TypedProgram, ty: &Ty, params: &[TyParam]) -> String {
    let hir = &program.hir;
    let types = &program.types;
    let mut names: Vec<String> = Vec::new();
    let mut push = |name: String| {
        if !names.contains(&name) {
            names.push(name);
        }
    };
    ty.visit(&mut |t| {
        let (Ty::Cap(_, row) | Ty::Set(SetKind::Caps, row)) = t else {
            return;
        };
        for e in row.elems() {
            match e {
                RowElem::Cap(c) => match c.id {
                    CapId::Named { provider, effect } => {
                        // The handler of the item that provides the effect by name; for an item
                        // that opens a handler member, the member as written (`Files.Open`).
                        let handler = types.with_handlers.get(provider).and_then(|info| {
                            info.binds.iter().find_map(|b| match b.supplier {
                                Supplier::Handler(h) if b.named && b.effect.def == effect => {
                                    Some(hir.defs[h].name.to_string())
                                }
                                Supplier::Member { item, .. }
                                    if b.named && b.effect.def == effect =>
                                {
                                    match b.args {
                                        emela_types::ArgsSource::Layer { layer, member } => Some(
                                            emela_types::layer_member_as_written(
                                                hir, layer, member,
                                            )
                                            .to_string(),
                                        ),
                                        emela_types::ArgsSource::Item(_) => {
                                            let ExprKind::With { handlers, .. } =
                                                &hir.exprs[provider].kind
                                            else {
                                                return None;
                                            };
                                            let item = handlers.get(item)?;
                                            Some(
                                                emela_types::member_as_written(hir, item)
                                                    .to_string(),
                                            )
                                        }
                                    }
                                }
                                _ => None,
                            })
                        });
                        push(handler.unwrap_or_else(|| c.name.to_string()));
                    }
                    _ => push(c.name.to_string()),
                },
                RowElem::Tag(tag) => push(hir.defs[tag.def].name.to_string()),
                RowElem::Bound(i) => {
                    if let Some(p) = params.get(*i as usize) {
                        let name = p.name.as_str();
                        let name = name
                            .strip_prefix("C(")
                            .and_then(|n| n.strip_suffix(')'))
                            .map_or(name, |n| n.split(',').next().unwrap_or(n));
                        push(name.to_owned());
                    }
                }
                _ => {}
            }
        }
    });
    if names.is_empty() {
        String::new()
    } else {
        format!("\ncapabilities: {}", names.join(", "))
    }
}

fn hover_type(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    offset: TextSize,
) -> Option<HoverInfo> {
    let module = analysis
        .files
        .iter()
        .find(|(_, f)| **f == file)
        .map(|(m, _)| m)?;
    let hir = &program.hir;
    let types = &program.types;
    let cons = &types.ty_table.cons;
    let contains = |range: TextRange| range.contains(offset);

    if let Some((def, range)) = declared_at(program, module, offset)
        && let Some(text) = definition_text(program, def)
    {
        return Some(HoverInfo {
            range,
            contents: code(&text),
        });
    }
    // A handler with type parameters named at an item of a `with`, of a layer or on the right
    // of `by`: with the type arguments of that item (`[lsp.hover]`).
    if let Some((range, text)) = item_handler(program, module, offset) {
        return Some(HoverInfo {
            range,
            contents: code(&text),
        });
    }

    // Type parameters of the enclosing definition (names of `Bound(i)` in body types): those of
    // a handler in its bodies (`self: Memory[S]`, `[lsp.hover]`). Inside `init`, `RowElem::Bound`
    // numbers `init`'s capability sets from 0 separately from the handler's type parameters.
    let owner = enclosing_def(program, module, offset);
    let scope = match owner.and_then(|def| types.sigs.get(def)) {
        Some(sig) => DisplayScope::from_params(sig.scheme.params.clone()),
        None => match enclosing_handler(program, module, offset) {
            Some((h, true)) => DisplayScope::for_init(program, h),
            Some((h, false)) => DisplayScope::for_handler(program, h),
            None => DisplayScope::empty(),
        },
    };

    // Local binding sites (parameters, binding patterns).
    let local = hir
        .locals
        .iter()
        .filter(|(_, data)| data.span.module == module && contains(data.span.range))
        .min_by_key(|(_, data)| data.span.range.len());
    let expr = hir
        .exprs
        .iter()
        .filter(|(_, e)| e.span.module == module && contains(e.span.range))
        // The `with` that a call with an effect alias as an argument is lowered to has the range of
        // the call, and the E and R of what is written.
        .min_by_key(|&(id, e)| (e.span.range.len(), hir.aliased_call(id).is_none()));

    // A name that refers to a definition is no expression in an import, a pattern, a type or an
    // item of a `with`, and is then inside the expression or the local found above, if any.
    // `Color.Red` is an expression that names `Red`, and the name `Color` is inside it.
    if let Some((def, range)) = referred_at(program, module, offset)
        && local.is_none_or(|(_, data)| range.len() < data.span.range.len())
        && expr.is_none_or(|(_, e)| {
            range.len() < e.span.range.len() && e.kind != ExprKind::Path(Res::Def(def))
        })
        && let Some(text) = definition_text(program, def)
    {
        return Some(HoverInfo {
            range,
            contents: code(&text),
        });
    }

    match (local, expr) {
        (Some((local, data)), e)
            if e.is_none_or(|(_, e)| data.span.range.len() <= e.span.range.len()) =>
        {
            let ty = types.locals.get(local)?;
            // A parameter's binding site is outside the body: the type parameters are those of
            // its function or handler.
            let scope = if scope.params.is_empty() {
                param_binding_scope(program, local).unwrap_or(scope)
            } else {
                scope
            };
            let ty = scope.shift_ty(&shown_ty(hir, ty));
            Some(HoverInfo {
                range: data.span.range,
                contents: code(&format!(
                    "{}: {}{}",
                    data.name,
                    ty.display_with(cons, &scope.params),
                    capabilities_line(program, &ty, &scope.params),
                )),
            })
        }
        (_, Some((expr, e))) => {
            let text = match &e.kind {
                ExprKind::Path(Res::Def(def)) => {
                    let sig = types.sigs.get(*def)?;
                    format!(
                        "{}: {}{}",
                        hir.defs[*def].name,
                        suspend_prefix(hir, *def),
                        sig.scheme.display(cons),
                    )
                }
                ExprKind::Path(Res::Local(local))
                    if hir.locals[*local].kind != LocalKind::AliasArgument =>
                {
                    let ty = scope.shift_ty(&shown_ty(hir, types.locals.get(*local)?));
                    format!(
                        "{}: {}{}",
                        hir.locals[*local].name,
                        ty.display_with(cons, &scope.params),
                        capabilities_line(program, &ty, &scope.params),
                    )
                }
                _ => {
                    let alias = alias_at(hir, types, expr);
                    let ty = match &alias {
                        Some((ty, _)) => ty.clone(),
                        None => shown_ty(hir, types.exprs.get(expr)?),
                    };
                    let ty = scope.shift_ty(&ty);
                    // Suspend operations on capability values (`clock.sleep`).
                    let prefix = types
                        .ops
                        .get(expr)
                        .map_or("", |&op| suspend_prefix(hir, op));
                    let mut text = format!(
                        "{prefix}{}{}",
                        ty.display_with(cons, &scope.params),
                        capabilities_line(program, &ty, &scope.params)
                    );
                    let errors = types.errors.get(expr).cloned().unwrap_or_else(Row::empty);
                    if !errors.is_empty() {
                        let errors = scope.shift_row(&errors);
                        text.push_str(&format!(
                            "\nfails {}",
                            errors.display_with(cons, &scope.params)
                        ));
                    }
                    let effects = match alias {
                        Some((_, effects)) => effects,
                        None => types
                            .effects
                            .get(expr)
                            .map_or_else(Row::empty, |row| shown_row(hir, row)),
                    };
                    if !effects.is_empty() {
                        let effects = scope.shift_row(&effects);
                        text.push_str(&format!(
                            "\nuses {}",
                            effects.display_uses(cons, &scope.params)
                        ));
                    }
                    text
                }
            };
            Some(HoverInfo {
                range: e.span.range,
                contents: code(&text),
            })
        }
        _ => None,
    }
}

/// The effect that the capability `cap` stands for, if it is that of an effect alias written as an
/// argument: E of the `with h = E { f(h) }` that the call `f(x)` means (`[effect.use]`). h is
/// written nowhere, so the types and sets that the language server shows name E in its place, as
/// they do where the alias is the receiver of an operation.
fn aliased_effect(hir: &Program, cap: &CapElem) -> Option<Tag> {
    let CapId::Item { with, item } = cap.id else {
        return None;
    };
    hir.aliased_call(with)?;
    let ExprKind::With { handlers, .. } = &hir.exprs[with].kind else {
        return None;
    };
    match handlers.get(item as usize)?.res {
        Res::Def(label) if hir.label_base(label).is_some() => Some(Tag::new(label)),
        _ => Some(cap.tag.clone()),
    }
}

/// `row` as it is shown, with the effects of [`aliased_effect`].
pub(crate) fn shown_row(hir: &Program, row: &Row) -> Row {
    Row::from_elems(row.elems().iter().map(|e| match e {
        RowElem::Cap(cap) => aliased_effect(hir, cap).map_or_else(|| e.clone(), RowElem::Tag),
        e => e.clone(),
    }))
    .map_tys(|ty| shown_ty(hir, ty))
}

/// `ty` as it is shown, with the effects of [`aliased_effect`].
pub(crate) fn shown_ty(hir: &Program, ty: &Ty) -> Ty {
    match ty {
        Ty::Cap(tags, caps) => Ty::Cap(
            tags.iter()
                .map(|t| t.map_args(|a| shown_ty(hir, a)))
                .collect(),
            shown_row(hir, caps),
        ),
        Ty::Set(kind, row) => Ty::Set(*kind, shown_row(hir, row)),
        Ty::Fn(f) => Ty::func_sets(
            f.params.iter().map(|p| shown_ty(hir, p)),
            shown_ty(hir, &f.ret),
            shown_row(hir, &f.fails),
            shown_row(hir, &f.uses),
        ),
        ty => ty.map_children(|child| shown_ty(hir, child)),
    }
}

/// The type of an effect alias at the reference `expr` to it as an argument, and its R: those of
/// the alias as the receiver of an operation. `None` for any other expression.
fn alias_at(hir: &Program, types: &ProgramTypes, expr: ExprId) -> Option<(Ty, Row)> {
    let ExprKind::Path(Res::Local(local)) = hir.exprs[expr].kind else {
        return None;
    };
    if hir.locals[local].kind != LocalKind::AliasArgument {
        return None;
    }
    let Ty::Cap(_, caps) = types.locals.get(local)? else {
        return None;
    };
    let effect = caps.caps().find_map(|cap| aliased_effect(hir, cap))?;
    let row = Row::of_tag(effect.clone());
    Some((Ty::cap([effect], row.clone()), row))
}

/// The definition whose name is at `offset`, with the range of the name. That of an inner handler
/// also refers to the handler member it implements ([`referred_at`]).
fn declared_at(
    program: &TypedProgram,
    module: ModuleId,
    offset: TextSize,
) -> Option<(DefId, TextRange)> {
    program.hir.defs.iter().find_map(|(def, data)| {
        // An impl's span covers the whole block, not a definition name.
        let span = data.span.filter(|_| data.kind != DefKind::Impl)?;
        (span.module == module && span.range.contains(offset)).then_some((def, span.range))
    })
}

/// The definition that the name at `offset` refers to, with the range of the name: a name that
/// name resolution found, or a handler member opened through a capability (the `Open` of
/// `with fs.Open(p)`, `[effect.with]`), which type inference looks up.
fn referred_at(
    program: &TypedProgram,
    module: ModuleId,
    offset: TextSize,
) -> Option<(DefId, TextRange)> {
    let hir = &program.hir;
    let resolved = hir.refs.iter().find_map(|r| match r.target {
        RefTarget::Def(def) if r.span.module == module && r.span.range.contains(offset) => {
            Some((def, r.span.range))
        }
        _ => None,
    });
    resolved.or_else(|| {
        let withs = hir.exprs.iter().filter_map(|(_, e)| match &e.kind {
            ExprKind::With { handlers, .. } => Some(handlers),
            _ => None,
        });
        let layers = hir.items.iter().filter_map(|(_, item)| match item {
            Item::Layer(layer) => Some(&layer.members),
            _ => None,
        });
        let (cap, name) = withs
            .flatten()
            .filter_map(|item| item.supplier_cap())
            .chain(layers.flatten().filter_map(|m| m.cap.as_ref()))
            .find(|(_, name)| name.span.module == module && name.span.range.contains(offset))?;
        Some((*program.types.members.get(*cap)?, name.span.range))
    })
}

/// What the name of `def` shows, at its declaration and where it is referred to
/// (`[lsp.hover]`): `name: type`, the text of a handler, a layer or a label, or for a definition
/// without a type the form of its declaration (`type Point`). `None` for a type parameter, and
/// for a function that type checking has given no type.
fn definition_text(program: &TypedProgram, def: DefId) -> Option<String> {
    let hir = &program.hir;
    let types = &program.types;
    let name = &hir.defs[def].name;
    if let Some(sig) = types.sigs.get(def) {
        return Some(format!(
            "{name}: {}{}",
            suspend_prefix(hir, def),
            sig.scheme.display(&types.ty_table.cons),
        ));
    }
    handler_text(program, def, None)
        .or_else(|| layer_text(program, def))
        .or_else(|| label_text(program, def))
        .or_else(|| {
            let kind = match hir.item(def)? {
                Item::Type(_) => "type",
                Item::Enum(_) => "enum",
                Item::Trait(_) => "trait",
                Item::Effect(_) => "effect",
                _ => return None,
            };
            Some(format!("{kind} {name}"))
        })
}

/// `handler H(fields): E` (`E[Int]` with type arguments), plus `init(params) fails E` if init
/// has parameters (`[effect.handler]`) or an E (part of the with's E, spec 9.4), and `uses { R }` if
/// it has dependencies (shows whether Async remains, spec 8.7). `None` if `def` is not a
/// handler.
///
/// A handler with type parameters is `handler Memory[S](value: S): State[S]`, or with the type
/// arguments of an item (`item`, already displayable) substituted,
/// `handler Memory[Int](value: Int): State[Int]` (`[lsp.hover]`).
pub(crate) fn handler_text(
    program: &TypedProgram,
    def: DefId,
    item_args: Option<&[emela_types::Ty]>,
) -> Option<String> {
    let hir = &program.hir;
    let types = &program.types;
    let cons = &types.ty_table.cons;
    let Some(Item::Handler(item)) = hir.item(def) else {
        return None;
    };
    let own = types.ty_table.handler_params(def);
    let bound: &[TyParam] = types
        .ty_table
        .con(def)
        .map_or(&[], |c| types.ty_table.cons[c].params.as_slice());
    let mut text = format!("handler {}", hir.defs[def].name);
    let inst = |ty: &emela_types::Ty| match item_args {
        Some(args) => emela_types::substitute_bound(ty, args),
        None => ty.clone(),
    };
    if !own.is_empty() {
        let names: Vec<String> = match item_args {
            Some(args) => args.iter().map(|t| t.display(cons).to_string()).collect(),
            None => own.iter().map(|p| p.name.to_string()).collect(),
        };
        text.push_str(&format!("[{}]", names.join(", ")));
    }
    let ctor_ty = item
        .ctor
        .and_then(|ctor| types.sigs.get(ctor))
        .map(|sig| &sig.scheme.ty);
    if let (Some(ctor), Some(emela_types::Ty::Fn(f))) = (item.ctor, ctor_ty) {
        let labels = &types.sigs.get(ctor)?.labels;
        let fields: Vec<String> = labels
            .iter()
            .zip(&f.params)
            .map(|(l, ty)| {
                let ty = inst(ty);
                format!(
                    "{}: {}",
                    l.as_deref().unwrap_or("_"),
                    ty.display_with(cons, bound)
                )
            })
            .collect();
        text.push_str(&format!("({})", fields.join(", ")));
    }
    // An effect with type arguments is shown as `handler H: State[Int]` (spec 8.1), and the
    // effects of a handler of several effects joined by `+` (`[effect.handler]`).
    let effects: Vec<String> = item
        .effects
        .iter()
        .filter_map(|e| {
            let Res::Def(effect) = e.res else {
                return None;
            };
            let tag = types
                .sigs
                .handler_effects(def)
                .iter()
                .find(|t| t.def == effect);
            Some(match tag {
                Some(tag) => Row::of_tag(tag.map_args(inst))
                    .display_effects(cons, bound)
                    .to_string(),
                None => hir.defs[effect].name.to_string(),
            })
        })
        .collect();
    if !effects.is_empty() {
        text.push_str(&format!(": {}", effects.join(" + ")));
    }
    // The parameters of init, which a `with` passes arguments to (`[effect.handler]`).
    let params = types.sigs.init_params(def).map(|p| {
        let params: Vec<String> = p
            .labels
            .iter()
            .zip(&p.tys)
            .map(|(l, ty)| {
                let ty = inst(ty);
                format!(
                    "{}: {}",
                    l.as_deref().unwrap_or("_"),
                    ty.display_with(cons, bound)
                )
            })
            .collect();
        format!("({})", params.join(", "))
    });
    let fails = types
        .handler_fails
        .get(def)
        .filter(|f| !f.is_empty())
        .map(|f| format!(" fails {}", f.display(cons)));
    if params.is_some() || fails.is_some() {
        text.push_str(&format!(
            "\ninit{}{}",
            params.unwrap_or_default(),
            fails.unwrap_or_default()
        ));
    }
    // requires(H) and captures(H) (`[type.rules]`, `[lsp.hover]`). The captured capabilities are
    // shown by the parameters of init that give them, also where a type argument of the item has
    // them.
    let mut deps = types
        .handler_uses
        .get(def)
        .cloned()
        .unwrap_or_default()
        .union(&types.sigs.init_captures(def))
        .map_tys(inst);
    let init = types.sigs.init_params(def);
    let mut cap_names = init.map_or_else(Vec::new, |p| p.cap_names.clone());
    if let (Some(params), Some(args)) = (init, item_args) {
        for i in types.sigs.init_captures_by_args(def, args) {
            if let Some(Some(name)) = params.labels.get(i)
                && !cap_names.contains(name)
            {
                deps.insert(RowElem::Bound(cap_names.len() as u32));
                cap_names.push(name.clone());
            }
        }
    }
    if !deps.is_empty() {
        let scope = DisplayScope::with_caps(&cap_names, bound);
        let deps = scope.shift_row(&deps);
        text.push_str(&format!(
            "\nuses {}",
            deps.display_uses(cons, &scope.params)
        ));
    }
    Some(text)
}

/// The handler with type parameters named at an item of a `with`, of a layer or on the right of
/// `by` under `offset`, with the range of its name and [`handler_text`] for the type arguments of
/// that item. A type argument generalized into the enclosing definition is shown as its type
/// parameter (`[effect.with]`).
fn item_handler(
    program: &TypedProgram,
    module: emela_resolve::ModuleId,
    offset: TextSize,
) -> Option<(TextRange, String)> {
    let item = item_args_in(program, module)
        .into_iter()
        .find(|i| i.range.contains(offset))?;
    let args = generalized_args(program, item.owner, &item.args);
    Some((
        item.range,
        handler_text(program, item.handler, Some(&args))?,
    ))
}

/// The type arguments `args` of an item in the body of `owner`, with the type variables
/// generalized into `owner` replaced by its type parameters (`Ty::Bound`).
pub(crate) fn generalized_args(
    program: &TypedProgram,
    owner: Option<DefId>,
    args: &[emela_types::Ty],
) -> Vec<emela_types::Ty> {
    let vars = owner.and_then(|d| program.types.generalized_tys.get(d));
    args.iter()
        .map(|t| replace_vars(t, vars.map_or(&[][..], Vec::as_slice)))
        .collect()
}

fn replace_vars(ty: &emela_types::Ty, vars: &[(emela_types::TyVar, u32)]) -> emela_types::Ty {
    match ty {
        emela_types::Ty::Var(v) => vars
            .iter()
            .find(|(w, _)| w == v)
            .map_or_else(|| ty.clone(), |&(_, i)| emela_types::Ty::Bound(i)),
        _ => ty.map_children(|c| replace_vars(c, vars)),
    }
}

/// An item of a `with`, of a layer or the right of `by` that names a handler with type parameters
/// (`[effect.with]`).
pub(crate) struct ItemArgs {
    pub(crate) handler: DefId,
    /// The handler's name at the item.
    pub(crate) range: TextRange,
    /// The type arguments of the item (`ProgramTypes::with_ty_args`, `layer_ty_args`).
    pub(crate) args: Vec<emela_types::Ty>,
    /// The definition whose body has the item; `None` in a layer.
    pub(crate) owner: Option<DefId>,
    /// Whether the type arguments are written.
    pub(crate) written: bool,
}

/// Every item of a `with`, of a layer or the right of `by` in `module` that names a handler with
/// type parameters.
pub(crate) fn item_args_in(
    program: &TypedProgram,
    module: emela_resolve::ModuleId,
) -> Vec<ItemArgs> {
    let hir = &program.hir;
    let types = &program.types;
    let mut out = Vec::new();
    let generic = |res: Res| match res {
        Res::Def(d) if !types.ty_table.handler_params(d).is_empty() => Some(d),
        _ => None,
    };
    for (expr, items) in types.with_ty_args.iter() {
        let e = &hir.exprs[expr];
        if e.span.module != module {
            continue;
        }
        let emela_resolve::hir::ExprKind::With { handlers, .. } = &e.kind else {
            continue;
        };
        let owner = enclosing_def(program, module, e.span.range.start());
        for (item, args) in handlers.iter().zip(items) {
            let (res, span) = match item.by {
                Some((by, span)) => (by, span),
                None => (item.res, item.span),
            };
            if let Some(def) = generic(res)
                && !args.is_empty()
            {
                let range = TextRange::at(
                    span.range.start(),
                    TextSize::of(hir.defs[def].name.as_str()),
                );
                out.push(ItemArgs {
                    handler: def,
                    range,
                    args: args.clone(),
                    owner,
                    written: !item.supplier_ty_args().is_empty(),
                });
            }
        }
    }
    for (layer, members) in types.layer_ty_args.iter() {
        let Some(Item::Layer(l)) = hir.item(layer) else {
            continue;
        };
        for (m, args) in l.members.iter().zip(members) {
            if m.span.module != module {
                continue;
            }
            if let Some(def) = generic(m.res)
                && !args.is_empty()
            {
                out.push(ItemArgs {
                    handler: def,
                    range: m.span.range,
                    args: args.clone(),
                    owner: None,
                    written: !m.ty_args.is_empty(),
                });
            }
        }
    }
    out
}

/// The handler whose init, release or operation bodies contain `offset`, and whether `offset` is
/// inside its `init`; the innermost one for an inner handler.
fn enclosing_handler(
    program: &TypedProgram,
    module: emela_resolve::ModuleId,
    offset: TextSize,
) -> Option<(DefId, bool)> {
    let hir = &program.hir;
    let inside = |e: emela_resolve::hir::ExprId| {
        let span = hir.exprs[e].span;
        span.module == module && span.range.contains(offset)
    };
    hir.defs
        .iter()
        .filter_map(|(def, _)| match hir.item(def) {
            Some(Item::Handler(h)) => {
                if h.init.is_some_and(inside) {
                    Some((def, true))
                } else if h.release.is_some_and(|(_, b)| inside(b))
                    || h.ops.iter().filter_map(|o| o.body).any(inside)
                {
                    Some((def, false))
                } else {
                    None
                }
            }
            _ => None,
        })
        .min_by_key(|&(def, _)| {
            hir.defs[def]
                .span
                .map_or(u32::MAX.into(), |s| s.range.len())
        })
}

/// How `Ty::Bound(i)` and `RowElem::Bound(k)` are named when displaying a type or set.
///
/// Inside a handler's `init` (and in `handler_uses`), `RowElem::Bound(k)` numbers `init`'s
/// capability sets from 0 while `Ty::Bound(i)` numbers the handler's type parameters from 0
/// independently. Placing the capability set names first and shifting `Ty::Bound(i)` by
/// `ty_offset` keeps the two index spaces separate in [`Ty::display_with`] and
/// [`Row::display_uses`].
struct DisplayScope {
    params: Vec<TyParam>,
    ty_offset: u32,
}

impl DisplayScope {
    fn empty() -> Self {
        DisplayScope {
            params: Vec::new(),
            ty_offset: 0,
        }
    }

    fn from_params(params: Vec<TyParam>) -> Self {
        DisplayScope {
            params,
            ty_offset: 0,
        }
    }

    fn with_caps(cap_names: &[smol_str::SmolStr], ty_params: &[TyParam]) -> Self {
        let mut params: Vec<TyParam> = cap_names
            .iter()
            .map(|name| TyParam::set(name.clone()))
            .collect();
        params.extend(ty_params.iter().cloned());
        DisplayScope {
            params,
            ty_offset: cap_names.len() as u32,
        }
    }

    /// In an operation body and in `release`, the sets are those of the type of `self`: the type
    /// parameters of the handler, then the capability sets of its fields, named by the fields.
    fn for_handler(program: &TypedProgram, handler: DefId) -> Self {
        let table = &program.types.ty_table;
        let params = table.con(handler).map(|con| table.cons[con].params.clone());
        Self::from_params(params.unwrap_or_default())
    }

    fn for_init(program: &TypedProgram, handler: DefId) -> Self {
        let outer = program.hir.outermost_handler(handler);
        let ty_params = program.types.ty_table.handler_params(outer);
        let cap_names = program
            .types
            .sigs
            .init_params(handler)
            .map_or(&[][..], |p| p.cap_names.as_slice());
        Self::with_caps(cap_names, ty_params)
    }

    fn shift_ty(&self, ty: &Ty) -> Ty {
        shift_ty_bound(ty, self.ty_offset)
    }

    fn shift_row(&self, row: &Row) -> Row {
        if self.ty_offset == 0 {
            row.clone()
        } else {
            row.map_tys(|t| shift_ty_bound(t, self.ty_offset))
        }
    }
}

fn shift_ty_bound(ty: &Ty, offset: u32) -> Ty {
    if offset == 0 {
        return ty.clone();
    }
    match ty {
        Ty::Bound(i) => Ty::Bound(i + offset),
        _ => ty.map_children(|c| shift_ty_bound(c, offset)),
    }
}

/// The display scope for a parameter's binding site (outside the body of its fn or handler), and
/// for a name bound by a pattern parameter of an operation of a handler.
fn param_binding_scope(
    program: &TypedProgram,
    local: emela_resolve::hir::LocalId,
) -> Option<DisplayScope> {
    let hir = &program.hir;
    // A name bound by a pattern parameter of an operation is not a parameter itself: the hidden
    // parameter of the pattern holds it, and lies before the body, as the parameters do.
    let span = hir.locals[local].span;
    let holds = |p: &emela_resolve::hir::Param| {
        let hidden = &hir.locals[p.local];
        p.local == local
            || (hidden.kind == LocalKind::PatParam
                && hidden.span.module == span.module
                && hidden.span.range.contains_range(span.range))
    };
    for (def, _) in hir.defs.iter() {
        match hir.item(def) {
            Some(Item::Fn(f)) if f.sig.params.iter().any(|p| p.local == local) => {
                let sig = program.types.sigs.get(def)?;
                return Some(DisplayScope::from_params(sig.scheme.params.clone()));
            }
            Some(Item::Handler(h)) if h.init_params.iter().any(|p| p.local == local) => {
                return Some(DisplayScope::for_init(program, def));
            }
            Some(Item::Handler(h)) if h.ops.iter().any(|op| op.params.iter().any(holds)) => {
                return Some(DisplayScope::for_handler(program, def));
            }
            _ => {}
        }
    }
    None
}

/// `layer L(p: T) { items in initialization order }`, plus `init fails E` when any item's init
/// can fail, and `uses { R }` for dependencies unmet inside the layer (`[lsp.hover]`, spec 8.5).
/// `None` if `def` is not a layer.
pub(crate) fn layer_text(program: &TypedProgram, def: DefId) -> Option<String> {
    let hir = &program.hir;
    let types = &program.types;
    let cons = &types.ty_table.cons;
    let layer = types.layers.get(def)?;
    let params = types.sigs.layer_params(def).map(|p| {
        let ps: Vec<String> = p
            .labels
            .iter()
            .zip(&p.tys)
            .map(|(l, ty)| {
                format!(
                    "{}: {}",
                    l.as_deref().unwrap_or("_"),
                    ty.display_with(cons, &[])
                )
            })
            .collect();
        format!("({})", ps.join(", "))
    });
    let names: Vec<&str> = layer
        .items
        .iter()
        .map(|item| match item {
            emela_types::LayerHoverItem::Handler(h) => hir.defs[*h].name.as_str(),
            emela_types::LayerHoverItem::Member(name) => name.as_str(),
        })
        .collect();
    let mut text = format!(
        "layer {}{} {{ {} }}",
        hir.defs[def].name,
        params.unwrap_or_default(),
        names.join(", ")
    );
    if !layer.fails.is_empty() {
        text.push_str(&format!("\ninit fails {}", layer.fails.display(cons)));
    }
    if !layer.uses.is_empty() {
        let cap_names: Vec<emela_types::TyParam> = types
            .sigs
            .layer_params(def)
            .map(|p| {
                p.cap_names
                    .iter()
                    .map(|name| emela_types::TyParam {
                        name: name.clone(),
                        bounds: Vec::new(),
                        traits: Vec::new(),
                        kind: emela_types::ParamKind::Set,
                        caps: None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        text.push_str(&format!(
            "\nuses {}",
            layer.uses.display_uses(cons, &cap_names)
        ));
    }
    Some(text)
}

/// The declaration of a label as written: `effect Debug of Log default` (issue #255). Whether
/// it falls back to its base is read from the declaration; types keep showing the label itself.
/// `None` if `def` is not a label.
pub(crate) fn label_text(program: &TypedProgram, def: DefId) -> Option<String> {
    let hir = &program.hir;
    let Some(Item::Effect(effect)) = hir.item(def) else {
        return None;
    };
    let label = effect.label.as_ref()?;
    // With its type arguments (`State[Int]`).
    let base = match (program.types.sigs.label_base(def), label.base) {
        (Some(tag), _) => Row::of_tag(tag.clone())
            .display_effects(&program.types.ty_table.cons, &[])
            .to_string(),
        (None, Res::Def(base)) => hir.defs[base].name.to_string(),
        (None, _) => "?".to_owned(),
    };
    let default = if label.default { " default" } else { "" };
    Some(format!("effect {} of {base}{default}", hir.defs[def].name))
}

/// The top-level definition (fn or const) whose body contains `offset`.
pub(crate) fn enclosing_def(
    program: &TypedProgram,
    module: emela_resolve::ModuleId,
    offset: TextSize,
) -> Option<DefId> {
    let hir = &program.hir;
    hir.defs.iter().map(|(def, _)| def).find(|&def| {
        let body = match hir.item(def) {
            Some(Item::Fn(item)) => item.body,
            Some(Item::Const(item)) => Some(item.value),
            _ => None,
        };
        body.is_some_and(|body| {
            let span = hir.exprs[body].span;
            span.module == module && span.range.contains(offset)
        })
    })
}

/// The marker placed before the type of a suspend fn (effect operations and
/// `@external suspend fn`) and of a pure fn (`[ext.decl]`).
fn suspend_prefix(hir: &emela_resolve::hir::Program, def: DefId) -> &'static str {
    let suspend = match hir.item(def) {
        Some(Item::Op(op)) => op.sig.is_suspend,
        Some(Item::Fn(f)) if f.pure_form().is_some() => return "pure ",
        Some(Item::Fn(f)) => f.sig.is_suspend,
        _ => false,
    };
    if suspend { "suspend " } else { "" }
}

/// A block of Emela code.
fn code(text: &str) -> String {
    format!("```emela\n{text}\n```")
}
