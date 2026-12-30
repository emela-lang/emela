//! Layers (spec 8.5), and the expansion and initialization order of handlers listed in `with`
//! (spec 8.3, 14.2).
//!
//! - A layer is a bundle of handlers. Its contents are handlers or other layers, flattened in
//!   source order. Layers that include each other are E4103; expansion stops at the second
//!   encounter.
//! - `with H1, ..., Hn` is the list of handlers with layers expanded. For handlers of the same
//!   effect the later one wins, and earlier ones are removed (never initialized).
//! - Initialization order follows dependencies ("deps(H)" in spec 9.4). A handler depending on a
//!   handler in the same `with` that provides another effect is initialized after it. Without
//!   cycles, the order is the first one that preserves source order.
//! - Errors inside a layer (two handlers providing the same effect, E4102; dependency cycles,
//!   E4101; mutual inclusion, E4103) are reported once, at the layer declaration
//!   ([`check_layers`]), and not repeated at `with`.

use emela_resolve::hir::{DefId, DefKind, ExprId, Item, Program, Res, Span, TypeId, WithItem};
use la_arena::ArenaMap;
use rustc_hash::{FxHashMap, FxHashSet};
use smol_str::SmolStr;

use crate::decl::lower::{Omitted, Scope, TyTable};
use crate::decl::signature::{Signatures, is_label};
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::ty::{
    CapId, Row, RowElem, Tag, Ty, TyCons, caps_in, is_quantified, substitute, substitute_bound,
};

/// What provides an effect listed in `with`: a handler, or the provider of an effect already in
/// scope (a label in `with AuditLog`, the right of `by` in `with AuditLog by Console`, issue #255,
/// or the effect or label of a named item, `with log = Console`, `[effect.with]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Supplier {
    Handler(DefId),
    Effect(Tag),
    /// An item that opens a handler member (`Files.Open(p)`, `fs.Open(p)`, `x = Files.Open(p)`,
    /// `[effect.with]`), or the right of `by` that opens one (`Source by Files.Open(p)`,
    /// `[effect.label]`). It provides each effect of effects(M), or the label left of `by`; an
    /// item bound to a name provides them only through that name ([`Entry::named`]).
    Member {
        member: DefId,
        provider: MemberProvider,
        /// The index of the item in the `with`.
        item: usize,
    },
}

/// Whose handler member an item of `with` opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberProvider {
    /// The innermost provider of the effect (`Files.Open(p)`).
    Effect(Tag),
    /// The handler that provides the capability (`fs.Open(p)`).
    Cap(ExprId),
}

/// Where the arguments of a handler's init are written (`[effect.handler]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgsSource {
    /// The item of the `with` with this index (`ProgramTypes::with_args`).
    Item(usize),
    /// The `member`-th item of `layer` (`ProgramTypes::layer_args`).
    Layer { layer: DefId, member: usize },
}

/// One provider listed in a `with` (or layer).
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) supplier: Supplier,
    /// Where the arguments of the handler's init are written.
    pub(crate) args: ArgsSource,
    /// The effect provided and its type arguments. Effects with different type arguments are
    /// different effects (spec 8.1).
    pub(crate) effect: Tag,
    /// Where it was written in the `with` (layer). For handlers expanded from a layer, where the
    /// layer's name was written.
    pub(crate) span: Span,
    /// Index of the name in the `with` (layer) it came from.
    pub(crate) origin: usize,
    /// Whether that name is a layer.
    pub(crate) from_layer: bool,
    /// Whether it provides its effect by name. Only an unbound item does; an item bound
    /// to a name (`x = H`) is initialized for its name and provides nothing by name
    /// (`[effect.with]`).
    pub(crate) named: bool,
    /// The effects whose requirements the supplier leaves to the outside: every effect a handler
    /// implements (`[effect.handler]`, `[effect.with]`), or `effect` alone. A handler of several
    /// effects has one entry for each, which share this.
    pub(crate) own: Vec<Tag>,
    /// The type arguments of a handler with type parameters (`[effect.with]`): `effect` and
    /// `own` are instantiated with them. Empty otherwise.
    pub(crate) ty_args: Vec<Ty>,
    /// For a handler expanded from a layer, the capability-set arguments passed to its `init`
    /// (`Bound(i)`), composed with the capability-set arguments of enclosing layers
    /// (`[effect.layer]`). Empty for direct `with` items (which read `with_cap_rows`).
    pub(crate) cap_rows: Vec<Row>,
    /// For items expanded from a layer, the chain of `(layer, member)` steps down to this item.
    pub(crate) layer_path: Vec<(DefId, usize)>,
    /// For a handler member expanded from a layer, its requirement (`{ E }` or `{ cap }`) after
    /// substituting capability set parameters.
    pub(crate) member_uses: Option<Row>,
    /// For a handler member expanded from a layer, the capabilities in the types of its arguments
    /// ([`LayerMemberOpened::arg_caps`]), after the same substitution.
    pub(crate) member_arg_caps: Option<Row>,
    /// For a handler member expanded from a layer, the E of its init.
    pub(crate) member_fails: Option<Row>,
}

/// A handler member opened as an item of a layer (`Files.Open(path: conf)` or `fs.Scratch()`,
/// `[effect.layer]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerMemberOpened {
    pub member: DefId,
    pub provider: MemberProvider,
    pub effects: Vec<Tag>,
    pub uses: Row,
    /// captures(E.M(a)): the capabilities in the types of the arguments (`[type.rules]`).
    pub arg_caps: Row,
    pub fails: Row,
}

/// The type arguments of the handlers listed in a `with` (`[effect.with]`) and in the layers it
/// lists (`[effect.layer]`). Empty for a handler without type parameters.
#[derive(Clone, Debug, Default)]
pub(crate) struct Insts {
    /// Per item of the `with`, those of the handler that supplies it (the right of `by`, or the
    /// item). Missing items have none.
    pub(crate) items: Vec<Vec<Ty>>,
    /// Per layer, per member.
    pub(crate) layers: FxHashMap<DefId, Vec<Vec<Ty>>>,
    /// Per item of the `with`, the handler member it opens, once type inference has found it
    /// ([`OpenedMember`]). Missing items open none, or one not found yet.
    pub(crate) members: Vec<Option<OpenedMember>>,
    /// Per item of the `with`, the effect or the label whose provider it binds (`x = E`,
    /// `[effect.with]`), with its type arguments. `None` for every other item.
    pub(crate) bound: Vec<Option<Tag>>,
    /// Per layer, per member, the handler member it opens (if it is a handler member item).
    pub(crate) layer_members: FxHashMap<DefId, Vec<Option<LayerMemberOpened>>>,
    /// Per layer, per member, the capability-set arguments passed to a handler or nested layer.
    pub(crate) layer_cap_args: FxHashMap<DefId, Vec<Vec<Row>>>,
    /// Per item of the `with`, the capability-set arguments passed to a parameterized layer.
    pub(crate) with_layer_caps: Vec<Vec<Row>>,
}

/// The handler member that an item of a `with` opens (`[effect.with]`): what type inference
/// found for `Files.Open(p)`, `fs.Open(p)` or the right of `by` that opens one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OpenedMember {
    pub(crate) member: DefId,
    pub(crate) provider: MemberProvider,
    /// effects(M): the effects after the colon of the declaration of M (`[effect.decl]`), in
    /// the order of the capability type that opening it gives (`Ty::cap`). Their type arguments
    /// are those that the arguments of the item and the provider determine, as they resolve when
    /// the item is inferred.
    pub(crate) effects: Vec<Tag>,
}

impl Insts {
    /// The type arguments of `items` (per item) and of the members of the layers they list,
    /// nested ones included, looked up with `layer`.
    pub(crate) fn new(
        program: &Program,
        items: &[WithItem],
        item_args: Vec<Vec<Ty>>,
        mut layer: impl FnMut(DefId) -> Option<Vec<Vec<Ty>>>,
    ) -> Self {
        let mut layers = FxHashMap::default();
        let mut todo: Vec<DefId> = items
            .iter()
            .filter_map(|i| match i.res {
                Res::Def(d) if matches!(program.item(d), Some(Item::Layer(_))) => Some(d),
                _ => None,
            })
            .collect();
        while let Some(l) = todo.pop() {
            if layers.contains_key(&l) {
                continue;
            }
            if let Some(Item::Layer(item)) = program.item(l) {
                todo.extend(item.members.iter().filter_map(|m| match m.res {
                    Res::Def(d) if matches!(program.item(d), Some(Item::Layer(_))) => Some(d),
                    _ => None,
                }));
            }
            layers.insert(l, layer(l).unwrap_or_default());
        }
        Insts {
            items: item_args,
            layers,
            members: Vec::new(),
            bound: Vec::new(),
            layer_members: FxHashMap::default(),
            layer_cap_args: FxHashMap::default(),
            with_layer_caps: Vec::new(),
        }
    }

    /// The handler member that the `origin`-th item of the `with` opens.
    pub(crate) fn member(&self, origin: usize) -> Option<&OpenedMember> {
        self.members.get(origin).and_then(Option::as_ref)
    }

    fn of(&self, source: ArgsSource) -> &[Ty] {
        match source {
            ArgsSource::Item(i) => self.items.get(i).map_or(&[], Vec::as_slice),
            ArgsSource::Layer { layer, member } => self
                .layers
                .get(&layer)
                .and_then(|m| m.get(member))
                .map_or(&[], Vec::as_slice),
        }
    }
}

/// The effects of `handler` (provides(H), `[type.rules]`) instantiated with `args`. For a handler
/// with type parameters whose type arguments are not known (an error elsewhere), the type
/// parameters become broken types.
pub(crate) fn handler_tags(
    sigs: &Signatures,
    ty_table: &TyTable,
    handler: DefId,
    args: &[Ty],
) -> Vec<Tag> {
    let own = sigs.handler_effects(handler);
    let n = handler_arity(ty_table, handler);
    if n == 0 {
        return own.to_vec();
    }
    let errors;
    let args = if args.len() == n {
        args
    } else {
        errors = vec![Ty::Error; n];
        &errors
    };
    own.iter()
        .map(|t| t.map_args(|a| substitute_bound(a, args)))
        .collect()
}

/// The number of type parameters of a handler (`[effect.handler]`). Zero for an inner handler,
/// whose type arguments are those of its outer handler.
pub(crate) fn handler_arity(ty_table: &TyTable, handler: DefId) -> usize {
    ty_table.handler_params(handler).len()
}

/// A provider of a `with`, as lowering needs it (issue #255).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WithBind {
    /// The effect provided.
    pub effect: Tag,
    pub supplier: Supplier,
    /// The type arguments of a handler with type parameters (`[effect.with]`). Empty otherwise.
    pub ty_args: Vec<Ty>,
    /// Where the arguments of the handler's init are written.
    pub args: ArgsSource,
    /// Whether it provides `effect` by name ([`Entry::named`]). False for a bound item,
    /// including one that opens a handler member.
    pub named: bool,
    /// Index of the `with` item this bind came from.
    pub origin: usize,
    /// For items expanded from a layer, the chain of `(layer, member)` steps from the `with`
    /// item down to this leaf item. Empty for direct `with` items.
    pub layer_path: Vec<(DefId, usize)>,
}

/// The providers of a `with`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WithInfo {
    /// In initialization order (spec 14.2). Layers are expanded, and providers overridden by
    /// later ones in the same `with` are removed.
    pub binds: Vec<WithBind>,
    /// Labels declared `default` that the `with` provides, with the index in `binds` of the
    /// provider of their base. Only labels in the body's R.
    pub defaults: Vec<(Tag, usize)>,
    /// Whether each item of the `with`, in source order, initializes a handler
    /// ([`item_initialized`]). Only the arguments of those items are evaluated
    /// (`[effect.with]`).
    pub initialized: Vec<bool>,
}

/// A `with` whose initialization order and default labels are decided after sets are solved.
pub(crate) struct PendingWith {
    pub(crate) expr: ExprId,
    pub(crate) body: ExprId,
    pub(crate) entries: Vec<Entry>,
    pub(crate) deps: Vec<Row>,
    pub(crate) defaults: Vec<(Tag, usize)>,
    pub(crate) initialized: Vec<bool>,
}

impl Entry {
    pub(crate) fn handler(&self) -> Option<DefId> {
        match self.supplier {
            Supplier::Handler(h) => Some(h),
            Supplier::Effect(_) | Supplier::Member { .. } => None,
        }
    }

    /// The supplier's name in diagnostics.
    fn name(&self, program: &Program) -> SmolStr {
        match &self.supplier {
            Supplier::Handler(h) => program.defs[*h].name.clone(),
            Supplier::Effect(t) => program.defs[t.def].name.clone(),
            Supplier::Member { member, .. } => match self.args {
                ArgsSource::Layer { layer, member: idx } => {
                    layer_member_as_written(program, layer, idx)
                }
                ArgsSource::Item(_) => program.defs[*member].name.clone(),
            },
        }
    }
}

/// The item of a layer as written without its arguments, for diagnostics and hover
/// (`[effect.layer]`, `[lsp.hover]`): `Files.Open`, `fs.Scratch`, or the handler/layer name.
pub fn layer_member_as_written(program: &Program, layer: DefId, member_idx: usize) -> SmolStr {
    let Some(Item::Layer(item)) = program.item(layer) else {
        return SmolStr::default();
    };
    let Some(m) = item.members.get(member_idx) else {
        return SmolStr::default();
    };
    if let Some((cap, label)) = &m.cap {
        let cap = match program.exprs[*cap].kind {
            emela_resolve::hir::ExprKind::Path(Res::Local(local)) => {
                program.locals[local].name.clone()
            }
            _ => SmolStr::default(),
        };
        return SmolStr::new(format!("{cap}.{}", label.name));
    }
    let Res::Def(def) = m.res else {
        return SmolStr::default();
    };
    if program.defs[def].kind == DefKind::Member
        && let Some(owner) = program.defs[def].parent
    {
        return SmolStr::new(format!(
            "{}.{}",
            program.defs[owner].name, program.defs[def].name
        ));
    }
    program.defs[def].name.clone()
}

/// Whether an item that names the handler `def` has parentheses (`[effect.with]`): something is
/// made or run for a handler with an init, fields or a release, and for a built-in handler.
/// Decided by the declaration alone, and not by whether the declaration has parentheses.
pub(crate) fn handler_has_parens(program: &Program, def: DefId) -> bool {
    matches!(program.item(def), Some(Item::Handler(h))
        if h.is_intrinsic || h.init.is_some() || !h.fields.is_empty() || h.release.is_some())
}

/// How an item that opens the handler, layer or handler member `def` is written
/// (`[effect.with]`), as the helps of diagnostics show it: `Quiet`, `Loud()`, or `Remote(...)`
/// when it takes arguments. `name` is how `def` is named (`Files.Open` for a handler member).
pub(crate) fn item_as_opened(program: &Program, def: DefId, name: &str) -> SmolStr {
    let takes_args = match program.item(def) {
        // The fields of a built-in handler without a written init are the parameters of its init.
        Some(Item::Handler(h)) if h.is_intrinsic && h.init_params.is_empty() => {
            !h.fields.is_empty()
        }
        Some(Item::Handler(h)) => !h.init_params.is_empty(),
        Some(Item::Layer(l)) => !l.params.is_empty(),
        Some(Item::Member(m)) => !m.sig.params.is_empty(),
        _ => false,
    };
    if takes_args {
        SmolStr::new(format!("{name}(...)"))
    } else if program.defs[def].kind == DefKind::Handler && !handler_has_parens(program, def) {
        SmolStr::new(name)
    } else {
        SmolStr::new(format!("{name}()"))
    }
}

/// What a flattened layer item provides ([`flatten_items`]).
#[derive(Clone, Debug)]
pub(crate) enum FlatKind {
    Handler(DefId),
    Member(LayerMemberOpened),
}

/// A handler or handler member in a layer, flattened ([`flatten_items`]).
pub(crate) struct Flat {
    pub(crate) kind: FlatKind,
    /// The index of the name in the layer it came from.
    pub(crate) origin: usize,
    /// The layer item that names the handler or handler member, which holds the arguments of its
    /// init: an item of a nested layer for one that a nested layer brings in.
    pub(crate) args: ArgsSource,
    /// Chain of `(layer, member)` steps from the outermost layer down to this leaf item.
    pub(crate) path: Vec<(DefId, usize)>,
    /// Capability-set substitution mapping the leaf layer's `Bound(i)` into the caller's scope
    /// (`None` means identity — the leaf layer is the outermost layer itself).
    pub(crate) cap_subst: Option<Vec<Row>>,
}

/// All handlers and nested layers reachable from `layer`, for dependency ordering in `check.rs`.
pub(crate) fn flatten_defs(program: &Program, layer: DefId) -> Vec<DefId> {
    fn go(program: &Program, layer: DefId, visiting: &mut Vec<DefId>, out: &mut Vec<DefId>) {
        if visiting.contains(&layer) {
            return;
        }
        let Some(Item::Layer(item)) = program.item(layer) else {
            return;
        };
        visiting.push(layer);
        out.push(layer);
        for m in &item.members {
            let Res::Def(d) = m.res else {
                continue;
            };
            match program.item(d) {
                Some(Item::Handler(_)) => out.push(d),
                Some(Item::Layer(_)) => go(program, d, visiting, out),
                _ => {}
            }
        }
        visiting.pop();
    }
    let mut out = Vec::new();
    go(program, layer, &mut Vec::new(), &mut out);
    out
}

/// Composes `outer_subst` with the capability-set arguments `args` passed to a handler or nested
/// layer.
fn compose_cap_subst(outer_subst: Option<&[Row]>, args: &[Row]) -> Option<Vec<Row>> {
    match outer_subst {
        None => Some(args.to_vec()),
        Some(subst) => Some(
            args.iter()
                .map(|r| crate::ty::substitute_row(r, &[], subst))
                .collect(),
        ),
    }
}

/// Applies an optional capability-set substitution to `row`. Any `Bound(i)` beyond `subst`
/// (which only happens when a layer's arguments were missing and E4104 was already reported) is
/// dropped instead of leaking an unbound `'i` into the enclosing `R`.
fn apply_cap_subst(row: &Row, subst: Option<&[Row]>) -> Row {
    let Some(s) = subst else {
        return row.clone();
    };
    let mut out = Row::empty();
    for elem in row.elems() {
        match elem {
            RowElem::Bound(i) => {
                if let Some(r) = s.get(*i as usize) {
                    out.extend(r);
                }
            }
            other => out.insert(other.clone()),
        }
    }
    out
}

/// The handlers and handler members in a layer, flattened in source order. Stops at the second
/// encounter of layers that include each other.
pub(crate) fn flatten_items<'a>(
    program: &Program,
    layer: DefId,
    initial_caps: Option<&[Row]>,
    layer_members: &impl Fn(DefId, usize) -> Option<&'a LayerMemberOpened>,
    layer_cap_args: &impl Fn(DefId, usize) -> &'a [Row],
) -> Vec<Flat> {
    #[allow(clippy::too_many_arguments)]
    fn go<'a>(
        program: &Program,
        layer: DefId,
        origin: usize,
        visiting: &mut Vec<DefId>,
        path: &mut Vec<(DefId, usize)>,
        cap_subst: Option<&[Row]>,
        layer_members: &impl Fn(DefId, usize) -> Option<&'a LayerMemberOpened>,
        layer_cap_args: &impl Fn(DefId, usize) -> &'a [Row],
        out: &mut Vec<Flat>,
    ) {
        if visiting.contains(&layer) {
            return;
        }
        let Some(Item::Layer(item)) = program.item(layer) else {
            return;
        };
        visiting.push(layer);
        for (member, m) in item.members.iter().enumerate() {
            path.push((layer, member));
            if let Some(opened) = layer_members(layer, member) {
                out.push(Flat {
                    kind: FlatKind::Member(opened.clone()),
                    origin,
                    args: ArgsSource::Layer { layer, member },
                    path: path.clone(),
                    cap_subst: cap_subst.map(|s| s.to_vec()),
                });
                path.pop();
                continue;
            }
            if let Res::Def(d) = m.res {
                match program.item(d) {
                    Some(Item::Handler(_)) => out.push(Flat {
                        kind: FlatKind::Handler(d),
                        origin,
                        args: ArgsSource::Layer { layer, member },
                        path: path.clone(),
                        cap_subst: cap_subst.map(|s| s.to_vec()),
                    }),
                    Some(Item::Layer(_)) => {
                        let args = layer_cap_args(layer, member);
                        let next_subst = compose_cap_subst(cap_subst, args);
                        go(
                            program,
                            d,
                            origin,
                            visiting,
                            path,
                            next_subst.as_deref(),
                            layer_members,
                            layer_cap_args,
                            out,
                        );
                    }
                    _ => {}
                }
            }
            path.pop();
        }
        visiting.pop();
    }
    let Some(Item::Layer(item)) = program.item(layer) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut visiting = vec![layer];
    for (i, m) in item.members.iter().enumerate() {
        if let Some(opened) = layer_members(layer, i) {
            out.push(Flat {
                kind: FlatKind::Member(opened.clone()),
                origin: i,
                args: ArgsSource::Layer { layer, member: i },
                path: vec![(layer, i)],
                cap_subst: initial_caps.map(|s| s.to_vec()),
            });
            continue;
        }
        let Res::Def(d) = m.res else {
            continue;
        };
        match program.item(d) {
            Some(Item::Handler(_)) => out.push(Flat {
                kind: FlatKind::Handler(d),
                origin: i,
                args: ArgsSource::Layer { layer, member: i },
                path: vec![(layer, i)],
                cap_subst: initial_caps.map(|s| s.to_vec()),
            }),
            Some(Item::Layer(_)) => {
                let args = layer_cap_args(layer, i);
                let next_subst = compose_cap_subst(initial_caps, args);
                let mut path = vec![(layer, i)];
                go(
                    program,
                    d,
                    i,
                    &mut visiting,
                    &mut path,
                    next_subst.as_deref(),
                    layer_members,
                    layer_cap_args,
                    &mut out,
                );
            }
            _ => {}
        }
    }
    out
}

/// Expands the items listed in `with` into providers. Layers are expanded into their handlers;
/// a label `L` provides its base from `L`; `L by P` provides `L` from `P` (issue #255). An item
/// `x = E` (`[effect.with]`) has one entry, which provides nothing by name and has no effect of
/// its own: what provides E in the same `with` satisfies its requirement. Items that do not fit are skipped ([`check_with_items`] reports them). For providers of the same
/// effect, the later one is kept (spec 8.3).
pub(crate) fn with_entries(
    program: &Program,
    sigs: &Signatures,
    ty_table: &TyTable,
    items: &[WithItem],
    insts: &Insts,
) -> Vec<Entry> {
    let mut all = Vec::new();
    for (origin, item) in items.iter().enumerate() {
        if item.bound_effect(program).is_some() {
            if let Some(tag) = insts.bound.get(origin).and_then(Option::as_ref) {
                all.push(Entry {
                    supplier: Supplier::Effect(tag.clone()),
                    args: ArgsSource::Item(origin),
                    effect: sigs.base_of(tag).clone(),
                    span: item.span,
                    origin,
                    from_layer: false,
                    named: false,
                    own: Vec::new(),
                    ty_args: Vec::new(),
                    cap_rows: Vec::new(),
                    layer_path: Vec::new(),
                    member_uses: None,
                    member_arg_caps: None,
                    member_fails: None,
                });
            }
            continue;
        }
        // An item that opens a handler member provides each effect of effects(M) as a handler of
        // several effects does; `L by F.M(a)` provides L alone, through the effect of effects(M)
        // that is the base of L (`[effect.with]`, `[effect.label]`).
        if let Some(opened) = insts.member(origin) {
            let supplier = Supplier::Member {
                member: opened.member,
                provider: opened.provider.clone(),
                item: origin,
            };
            let own = match item.by {
                Some(_) => match item.res {
                    Res::Def(label)
                        if sigs
                            .label_base(label)
                            .is_some_and(|base| opened.effects.contains(base)) =>
                    {
                        vec![Tag::new(label)]
                    }
                    // Not a label, or one that effects(M) does not serve (E4202, E4203).
                    _ => continue,
                },
                None => opened.effects.clone(),
            };
            for effect in &own {
                all.push(Entry {
                    supplier: supplier.clone(),
                    args: ArgsSource::Item(origin),
                    effect: effect.clone(),
                    span: item.span,
                    origin,
                    from_layer: false,
                    named: true,
                    own: own.clone(),
                    ty_args: Vec::new(),
                    cap_rows: Vec::new(),
                    layer_path: Vec::new(),
                    member_uses: None,
                    member_arg_caps: None,
                    member_fails: None,
                });
            }
            continue;
        }
        let Res::Def(def) = item.res else {
            continue;
        };
        let span = item.span;
        if let Some((by, _)) = item.by {
            let Some(base) = sigs.label_base(def) else {
                continue;
            };
            let ty_args = insts.of(ArgsSource::Item(origin));
            let by = by_tag(
                program,
                sigs,
                ty_table,
                by,
                &item.by_args,
                ty_args,
                &mut Vec::new(),
            );
            let Some(supplier) = by
                .filter(|(_, provided)| provided.contains(base))
                .map(|(s, _)| s)
            else {
                continue;
            };
            let ty_args = match supplier {
                Supplier::Handler(_) => ty_args.to_vec(),
                _ => Vec::new(),
            };
            all.push(Entry {
                supplier,
                args: ArgsSource::Item(origin),
                effect: Tag::new(def),
                span,
                origin,
                from_layer: false,
                named: true,
                own: vec![Tag::new(def)],
                ty_args,
                cap_rows: Vec::new(),
                layer_path: Vec::new(),
                member_uses: None,
                member_arg_caps: None,
                member_fails: None,
            });
            continue;
        }
        match program.item(def) {
            Some(Item::Handler(_)) => {
                let args = ArgsSource::Item(origin);
                let ty_args = insts.of(args);
                let own = handler_tags(sigs, ty_table, def, ty_args);
                for effect in &own {
                    all.push(Entry {
                        supplier: Supplier::Handler(def),
                        args,
                        effect: effect.clone(),
                        span,
                        origin,
                        from_layer: false,
                        named: true,
                        own: own.clone(),
                        ty_args: ty_args.to_vec(),
                        cap_rows: Vec::new(),
                        layer_path: Vec::new(),
                        member_uses: None,
                        member_arg_caps: None,
                        member_fails: None,
                    });
                }
            }
            Some(Item::Layer(_)) => {
                let initial_caps = insts
                    .with_layer_caps
                    .get(origin)
                    .map_or(&[][..], Vec::as_slice);
                let flat = flatten_items(
                    program,
                    def,
                    Some(initial_caps),
                    &|l, m| {
                        insts
                            .layer_members
                            .get(&l)
                            .and_then(|v| v.get(m))
                            .and_then(Option::as_ref)
                    },
                    &|l, m| {
                        insts
                            .layer_cap_args
                            .get(&l)
                            .and_then(|v| v.get(m))
                            .map_or(&[], Vec::as_slice)
                    },
                );
                for f in flat {
                    match f.kind {
                        FlatKind::Handler(handler) => {
                            let ty_args = insts.of(f.args);
                            let cap_rows = match f.args {
                                ArgsSource::Layer { layer, member } => {
                                    let args = insts
                                        .layer_cap_args
                                        .get(&layer)
                                        .and_then(|v| v.get(member))
                                        .map_or(&[][..], Vec::as_slice);
                                    compose_cap_subst(f.cap_subst.as_deref(), args)
                                        .unwrap_or_default()
                                }
                                ArgsSource::Item(_) => Vec::new(),
                            };
                            let own = handler_tags(sigs, ty_table, handler, ty_args);
                            for effect in &own {
                                all.push(Entry {
                                    supplier: Supplier::Handler(handler),
                                    args: f.args,
                                    effect: effect.clone(),
                                    span,
                                    origin,
                                    from_layer: true,
                                    named: true,
                                    own: own.clone(),
                                    ty_args: ty_args.to_vec(),
                                    cap_rows: cap_rows.clone(),
                                    layer_path: f.path.clone(),
                                    member_uses: None,
                                    member_arg_caps: None,
                                    member_fails: None,
                                });
                            }
                        }
                        FlatKind::Member(opened) => {
                            let supplier = Supplier::Member {
                                member: opened.member,
                                provider: opened.provider,
                                item: origin,
                            };
                            let uses = apply_cap_subst(&opened.uses, f.cap_subst.as_deref());
                            let arg_caps =
                                apply_cap_subst(&opened.arg_caps, f.cap_subst.as_deref());
                            let fails = f.cap_subst.as_deref().map_or_else(
                                || opened.fails.clone(),
                                |s| crate::ty::substitute_row(&opened.fails, &[], s),
                            );
                            let own = opened.effects;
                            for effect in &own {
                                all.push(Entry {
                                    supplier: supplier.clone(),
                                    args: f.args,
                                    effect: effect.clone(),
                                    span,
                                    origin,
                                    from_layer: true,
                                    named: true,
                                    own: own.clone(),
                                    ty_args: Vec::new(),
                                    cap_rows: Vec::new(),
                                    layer_path: f.path.clone(),
                                    member_uses: Some(uses.clone()),
                                    member_arg_caps: Some(arg_caps.clone()),
                                    member_fails: Some(fails.clone()),
                                });
                            }
                        }
                    }
                }
            }
            Some(Item::Effect(_)) => {
                if let Some(base) = sigs.label_base(def) {
                    all.push(Entry {
                        supplier: Supplier::Effect(Tag::new(def)),
                        args: ArgsSource::Item(origin),
                        effect: base.clone(),
                        span,
                        origin,
                        from_layer: false,
                        named: true,
                        own: vec![base.clone()],
                        ty_args: Vec::new(),
                        cap_rows: Vec::new(),
                        layer_path: Vec::new(),
                        member_uses: None,
                        member_arg_caps: None,
                        member_fails: None,
                    });
                }
            }
            _ => {}
        }
    }
    keep_last(all, |origin| items[origin].bind.is_some())
}

/// The right of `by` as a supplier, with the effects it provides (with type arguments): a
/// handler provides every effect it implements, one of which serves the label
/// (`[effect.label]`), instantiated with `ty_args` if it has type parameters; an effect `X` (or
/// `X[Int]`) provides itself, or its base if it is a label. `None` for anything else.
fn by_tag(
    program: &Program,
    sigs: &Signatures,
    ty_table: &TyTable,
    by: Res,
    args: &[TypeId],
    ty_args: &[Ty],
    diags: &mut Vec<Diagnostic>,
) -> Option<(Supplier, Vec<Tag>)> {
    let Res::Def(by) = by else {
        return None;
    };
    if !sigs.handler_effects(by).is_empty() {
        let effects = handler_tags(sigs, ty_table, by, ty_args);
        return Some((Supplier::Handler(by), effects));
    }
    if program.defs[by].kind != DefKind::Effect {
        return None;
    }
    let scope = Scope {
        params: &[],
        kinds: &[],
        omitted: Omitted::Empty,
        sets: false,
        self_ty: None,
        result_caps: None,
        quant: None,
    };
    let tag = ty_table.effect_tag(program, &scope, by, args, None, None, diags)?;
    let provided = sigs.base_of(&tag).clone();
    Some((Supplier::Effect(tag), vec![provided]))
}

/// Reports the items in `with` that do not fit (issue #255): an effect that is not a label
/// listed alone or left of `by` (E4202), a provider of another effect right of `by` (E4203), and
/// the same label given a provider twice (E4204).
pub(crate) fn check_with_items(
    program: &Program,
    sigs: &Signatures,
    ty_table: &TyTable,
    items: &[WithItem],
    insts: &Insts,
    diags: &mut Vec<Diagnostic>,
) {
    let name = |def: DefId| program.defs[def].name.clone();
    let mut plugged: Vec<DefId> = Vec::new();
    for (origin, item) in items.iter().enumerate() {
        let Res::Def(def) = item.res else {
            continue;
        };
        // `x = E` and `x = L` bind the capability that provides the effect or the label by name.
        if program.defs[def].kind != DefKind::Effect || item.bound_effect(program).is_some() {
            continue;
        }
        // A label whose base cannot be used is reported at its declaration (E4201).
        if !is_label(program, def) {
            diags.push(Diagnostic {
                span: Some(item.span),
                kind: DiagnosticKind::NotALabel {
                    name: name(def),
                    by: item.by.is_some(),
                },
            });
            continue;
        }
        if let Some(local) = item.bind
            && let Some((Res::Def(by), _)) = item.by
            && let Some((Supplier::Effect(_), _)) = by_tag(
                program,
                sigs,
                ty_table,
                Res::Def(by),
                &item.by_args,
                insts.of(ArgsSource::Item(origin)),
                &mut Vec::new(),
            )
        {
            let item_text = format!("{} by {}", name(def), name(by));
            diags.push(Diagnostic {
                span: Some(item.span),
                kind: DiagnosticKind::BoundLabelItem {
                    item: SmolStr::new(item_text),
                    name: program.locals[local].name.clone(),
                    effect: name(def),
                },
            });
        }
        let Some((by, by_span)) = item.by else {
            continue;
        };
        // Only the unbound items provide the label by name, so only they can provide it
        // twice (`[effect.label]`).
        if item.bind.is_none() {
            if plugged.contains(&def) {
                diags.push(Diagnostic {
                    span: Some(item.span),
                    kind: DiagnosticKind::LabelProvidedTwice { label: name(def) },
                });
            }
            plugged.push(def);
        }
        let Some(base) = sigs.label_base(def) else {
            continue;
        };
        // The right of `by` that opens a handler member serves the label through effects(M)
        // (`[effect.label]`).
        if let Some(opened) = insts.member(origin) {
            if !opened.effects.contains(base) {
                let provided: Vec<SmolStr> = opened
                    .effects
                    .iter()
                    .map(|t| effect_name(&ty_table.cons, t))
                    .collect();
                diags.push(Diagnostic {
                    span: Some(by_span),
                    kind: DiagnosticKind::LabelMismatch {
                        label: name(def),
                        base: effect_name(&ty_table.cons, base),
                        provider: member_as_written(program, item),
                        provided: SmolStr::new(provided.join(" + ")),
                    },
                });
            }
            continue;
        }
        let mut arg_diags = Vec::new();
        let by_res = by;
        let Some((_, provided)) = by_tag(
            program,
            sigs,
            ty_table,
            by,
            &item.by_args,
            insts.of(ArgsSource::Item(origin)),
            &mut arg_diags,
        ) else {
            continue;
        };
        // Missing or wrong type arguments are reported once (E4008, E3101).
        if !arg_diags.is_empty() {
            for mut d in arg_diags {
                d.span = Some(by_span);
                diags.push(d);
            }
            continue;
        }
        if !provided.contains(base) {
            let Res::Def(by) = by_res else { continue };
            let provided: Vec<SmolStr> = provided
                .iter()
                .map(|t| effect_name(&ty_table.cons, t))
                .collect();
            diags.push(Diagnostic {
                span: Some(by_span),
                kind: DiagnosticKind::LabelMismatch {
                    label: name(def),
                    base: effect_name(&ty_table.cons, base),
                    provider: name(by),
                    provided: SmolStr::new(provided.join(" + ")),
                },
            });
        }
    }
}

/// Whether the `origin`-th item of a `with` initializes a handler or opens a handler member
/// (directly or through a layer), and is not completely overridden by later items. The arguments
/// of other items are not evaluated, and their E and R are not those of the `with`
/// (`[effect.with]`, `[effect.layer]`).
pub(crate) fn item_initialized(entries: &[Entry], origin: usize) -> bool {
    entries.iter().any(|e| {
        e.origin == origin && matches!(e.supplier, Supplier::Handler(_) | Supplier::Member { .. })
    })
}

/// Whether an item of `with` opens a handler member (`Files.Open(p)`, `x = fs.Open(p)`,
/// `[effect.with]`), also on the right of `by` (`Source by Files.Open(p)`, `[effect.label]`).
pub(crate) fn is_member_item(program: &Program, item: &WithItem) -> bool {
    item.supplier_cap().is_some()
        || matches!(item.supplier().0, Res::Def(def) if program.defs[def].kind == DefKind::Member)
}

/// The handler member that an item of `with` opens, as written without its arguments, for
/// diagnostics and the hover (`[lsp.hover]`): `Files.Open`, `Audit.Open` through a label, and
/// `fs.Open` through a capability.
pub fn member_as_written(program: &Program, item: &WithItem) -> SmolStr {
    if let Some((cap, member)) = item.supplier_cap() {
        let cap = match program.exprs[*cap].kind {
            emela_resolve::hir::ExprKind::Path(Res::Local(local)) => {
                program.locals[local].name.clone()
            }
            _ => SmolStr::default(),
        };
        return SmolStr::new(format!("{cap}.{}", member.name));
    }
    let Res::Def(member) = item.supplier().0 else {
        return SmolStr::default();
    };
    let owner = item.supplier_label().or(program.defs[member].parent);
    match owner {
        Some(owner) => SmolStr::new(format!(
            "{}.{}",
            program.defs[owner].name, program.defs[member].name
        )),
        None => program.defs[member].name.clone(),
    }
}

/// Whether the arguments of the `origin`-th item of a `with` are evaluated: it initializes a
/// handler or opens a handler member ([`item_initialized`]). An item that opens a handler member
/// that type inference has not found (an error elsewhere) counts as evaluated, so that its
/// arguments are still checked.
pub(crate) fn item_evaluated(
    program: &Program,
    entries: &[Entry],
    items: &[WithItem],
    insts: &Insts,
    origin: usize,
) -> bool {
    item_initialized(entries, origin)
        || (is_member_item(program, &items[origin]) && insts.member(origin).is_none())
}

/// The arguments written on an item of a `with`, after the item and after the right of `by`.
pub(crate) fn item_args(item: &WithItem) -> impl Iterator<Item = ExprId> + '_ {
    [&item.args, &item.by_init_args]
        .into_iter()
        .flatten()
        .flat_map(|a| a.args.iter().map(|arg| arg.value))
}

/// The arguments written on the items of a `with` that are evaluated: those of the items that
/// initialize a handler ([`item_initialized`]), in source order.
pub(crate) fn evaluated_args(
    program: &Program,
    sigs: &Signatures,
    ty_table: &TyTable,
    items: &[WithItem],
    insts: &Insts,
) -> Vec<ExprId> {
    let entries = with_entries(program, sigs, ty_table, items, insts);
    items
        .iter()
        .enumerate()
        .filter(|&(i, _)| item_evaluated(program, &entries, items, insts, i))
        .flat_map(|(_, item)| item_args(item))
        .collect()
}

/// For handlers of the same effect, only the later unbound item is kept. An item bound
/// to a name (`bound`) is always kept for its name, but provides nothing by name
/// ([`Entry::named`], `[effect.with]`): it is never overridden, and it does not override an
/// earlier item.
fn keep_last(entries: Vec<Entry>, bound: impl Fn(usize) -> bool) -> Vec<Entry> {
    let by_name = |e: &Entry| e.from_layer || !bound(e.origin);
    let mut out: Vec<Entry> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        if !by_name(e) {
            out.push(Entry {
                named: false,
                ..e.clone()
            });
            continue;
        }
        let overridden = entries[i + 1..]
            .iter()
            .any(|later| by_name(later) && later.effect == e.effect);
        if !overridden {
            out.push(e.clone());
        }
    }
    out
}

/// Whether a requirement `req` is met by a provider of `provided`, as the type checker has matched
/// them: the same effect with type arguments of the same shape ([`same_shape`]). The sets in them
/// are not compared: a group meets a requirement whose sets are included in its own
/// (`[task.group]`, `[task.background]`), the E and R of a function type are matched by inclusion
/// both ways (`[type.rules]`), and the type checker relates them by constraints. The evidence of
/// the Core IR is keyed the same way, so that the item ordered first is the one the Core IR binds.
pub(crate) fn meets(req: &Tag, provided: &Tag) -> bool {
    req.def == provided.def && all_same_shape(&req.args, &provided.args)
}

/// `a` and `b` are the same type apart from the sets in it: set type arguments, the E and R of
/// function types, and the capability sets of capability types. Sets are rows, whose equality
/// also depends on the order their elements were added in.
fn same_shape(a: &Ty, b: &Ty) -> bool {
    match (a, b) {
        (Ty::Set(..), Ty::Set(..)) => true,
        (Ty::Fn(f), Ty::Fn(g)) => {
            all_same_shape(&f.params, &g.params) && same_shape(&f.ret, &g.ret)
        }
        (Ty::Tuple(x), Ty::Tuple(y)) => all_same_shape(x, y),
        (Ty::List(x), Ty::List(y)) => same_shape(x, y),
        (Ty::Named(c, x), Ty::Named(d, y)) => c == d && all_same_shape(x, y),
        (Ty::Cap(x, _), Ty::Cap(y, _)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(s, t)| meets(s, t))
        }
        _ => a == b,
    }
}

fn all_same_shape(a: &[Ty], b: &[Ty]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_shape(x, y))
}

/// `i` depends on `j` when `j` provides by name an effect among `i`'s dependencies that is not one
/// of `i`'s own effects ([`Entry::own`], `[effect.with]`; an item `x = E` has none), or when `i`'s dependencies include the
/// capability of the item `j` comes from in the `with` expression `with`, written before `i`'s:
/// the tasks of `Tasks` and `Task.Background` may use the named items written before them,
/// which then have to be released after the tasks end (`[effect.with]`, `[dyn.with]`). The
/// capability of an item written after them is E4405 already (`check_task_items`), and is not
/// counted, so that it is not reported again as a cycle. The type arguments of `entries` and
/// `deps` are resolved.
fn depends(entries: &[Entry], deps: &[Row], with: Option<ExprId>, i: usize, j: usize) -> bool {
    if j == i {
        return false;
    }
    let provider = &entries[j];
    if provider.named
        && !entries[i].own.iter().any(|t| meets(t, &provider.effect))
        && deps[i].tags().any(|t| meets(t, &provider.effect))
    {
        return true;
    }
    match with {
        Some(with) if !provider.from_layer && provider.origin < entries[i].origin => {
            let item = CapId::Item {
                with,
                item: provider.origin as u32,
            };
            deps[i].caps().any(|c| c.id == item)
        }
        _ => false,
    }
}

/// Initialization order, as indices into `entries`; dependencies come first. On a dependency
/// cycle, returns the indices along the cycle as `Err`. `with` is the `with` expression the
/// entries are the items of, and `None` for the items of a layer declaration, which has no named
/// items.
pub(crate) fn init_order(
    entries: &[Entry],
    deps: &[Row],
    with: Option<ExprId>,
) -> Result<Vec<usize>, Vec<usize>> {
    let depends = |i, j| depends(entries, deps, with, i, j);
    if let Some(cycle) = find_cycle(entries.len(), |i| {
        (0..entries.len()).filter(|&j| depends(i, j)).collect()
    }) {
        return Err(cycle);
    }
    // Among those whose dependencies are all placed, pick the first in source order.
    let mut done = vec![false; entries.len()];
    let mut order = Vec::new();
    while order.len() < entries.len() {
        let next = (0..entries.len())
            .find(|&i| !done[i] && (0..entries.len()).all(|j| done[j] || !depends(i, j)))
            .expect("acyclic, so an order exists");
        done[next] = true;
        order.push(next);
    }
    Ok(order)
}

/// The dependency-cycle diagnostic (E4101).
pub(crate) fn cycle_diagnostic(
    program: &Program,
    entries: &[Entry],
    cycle: &[usize],
) -> Diagnostic {
    let mut names: Vec<SmolStr> = cycle.iter().map(|&i| entries[i].name(program)).collect();
    names.push(names[0].clone());
    Diagnostic {
        span: Some(entries[cycle[0]].span),
        kind: DiagnosticKind::HandlerCycle { cycle: names },
    }
}

/// One item in a layer's initialization order, for hover (`[lsp.hover]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayerHoverItem {
    Handler(DefId),
    /// A handler member as written without its arguments (`Files.Open`, `fs.Scratch`).
    Member(SmolStr),
}

/// An expanded layer.
#[derive(Clone, Debug, Default)]
pub struct LayerInfo {
    /// Items (handlers and handler members) in initialization order. Release runs in reverse.
    pub items: Vec<LayerHoverItem>,
    /// Handlers in initialization order.
    pub handlers: Vec<DefId>,
    /// Union of the Es of the inits of the layer's items (`[lsp.hover]`).
    pub fails: Row,
    /// Dependencies the layer leaves unmet. They remain in the R of `with` (spec 8.5).
    pub uses: Row,
}

/// Checks layer declarations and returns their expansions. `handler_uses` and `handler_fails`
/// hold the dependencies and init errors of handlers already inferred, `layer_ty_args` the type
/// arguments of the members of each layer (`[effect.layer]`), `layer_members` the opened handler
/// member items, and `layer_cap_args` the capability-set arguments passed to handlers or nested
/// layers.
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_layers(
    program: &Program,
    sigs: &Signatures,
    ty_table: &TyTable,
    handler_uses: &ArenaMap<DefId, Row>,
    handler_fails: &ArenaMap<DefId, Row>,
    layer_ty_args: &ArenaMap<DefId, Vec<Vec<Ty>>>,
    layer_members: &ArenaMap<DefId, Vec<Option<LayerMemberOpened>>>,
    layer_cap_args: &ArenaMap<DefId, Vec<Vec<Row>>>,
    diags: &mut Vec<Diagnostic>,
) -> ArenaMap<DefId, LayerInfo> {
    let cons = &ty_table.cons;
    let mut out = ArenaMap::default();
    let mut reported_cycles: FxHashSet<Vec<DefId>> = FxHashSet::default();
    for (layer, data) in program.defs.iter() {
        let Some(Item::Layer(item)) = program.item(layer) else {
            continue;
        };
        // Layers that include each other (E4103). Each cycle is reported once.
        if let Some(cycle) = layer_cycle(program, layer) {
            let mut key = cycle.clone();
            key.sort_by_key(|d| d.into_raw());
            if reported_cycles.insert(key) {
                let mut names: Vec<SmolStr> = cycle
                    .iter()
                    .map(|&l| program.defs[l].name.clone())
                    .collect();
                names.push(names[0].clone());
                diags.push(Diagnostic {
                    span: data.span,
                    kind: DiagnosticKind::LayerCycle { cycle: names },
                });
            }
        }

        let flat = flatten_items(
            program,
            layer,
            None,
            &|l, m| {
                layer_members
                    .get(l)
                    .and_then(|v| v.get(m))
                    .and_then(Option::as_ref)
            },
            &|l, m| {
                layer_cap_args
                    .get(l)
                    .and_then(|v| v.get(m))
                    .map_or(&[], Vec::as_slice)
            },
        );
        let mut entries: Vec<Entry> = Vec::new();
        for f in flat {
            let member = item.members[f.origin].res;
            let span = item.members[f.origin].span;
            let from_layer =
                matches!(member, Res::Def(m) if matches!(program.item(m), Some(Item::Layer(_))));
            match f.kind {
                FlatKind::Handler(handler) => {
                    let ty_args = match f.args {
                        ArgsSource::Layer { layer, member } => layer_ty_args
                            .get(layer)
                            .and_then(|m| m.get(member))
                            .map_or(&[][..], Vec::as_slice),
                        ArgsSource::Item(_) => &[],
                    };
                    let cap_rows = match f.args {
                        ArgsSource::Layer { layer, member } => {
                            let args = layer_cap_args
                                .get(layer)
                                .and_then(|v| v.get(member))
                                .map_or(&[][..], Vec::as_slice);
                            compose_cap_subst(f.cap_subst.as_deref(), args).unwrap_or_default()
                        }
                        ArgsSource::Item(_) => Vec::new(),
                    };
                    let own = handler_tags(sigs, ty_table, handler, ty_args);
                    // A handler of several effects counts as providing each of them (E4102,
                    // `[effect.layer]`).
                    for effect in own.iter().cloned() {
                        if let Some(first) = entries.iter().find(|e| e.effect == effect) {
                            if !(from_layer && first.from_layer && first.origin == f.origin) {
                                diags.push(Diagnostic {
                                    span: Some(span),
                                    kind: DiagnosticKind::DuplicateLayerEffect {
                                        layer: data.name.clone(),
                                        effect: effect_name(cons, &effect),
                                        first: first.name(program),
                                        second: program.defs[handler].name.clone(),
                                        items: Box::new((
                                            item_as_opened(program, layer, &data.name),
                                            item_as_opened(
                                                program,
                                                handler,
                                                &program.defs[handler].name,
                                            ),
                                        )),
                                        is_member: false,
                                    },
                                });
                            }
                            continue;
                        }
                        entries.push(Entry {
                            supplier: Supplier::Handler(handler),
                            args: f.args,
                            effect,
                            span,
                            origin: f.origin,
                            from_layer,
                            named: true,
                            own: own.clone(),
                            ty_args: ty_args.to_vec(),
                            cap_rows: cap_rows.clone(),
                            layer_path: f.path.clone(),
                            member_uses: None,
                            member_arg_caps: None,
                            member_fails: None,
                        });
                    }
                }
                FlatKind::Member(opened) => {
                    let second_name = match f.args {
                        ArgsSource::Layer { layer, member } => {
                            layer_member_as_written(program, layer, member)
                        }
                        ArgsSource::Item(_) => program.defs[opened.member].name.clone(),
                    };
                    let supplier = Supplier::Member {
                        member: opened.member,
                        provider: opened.provider,
                        item: f.origin,
                    };
                    let uses = apply_cap_subst(&opened.uses, f.cap_subst.as_deref());
                    let arg_caps = apply_cap_subst(&opened.arg_caps, f.cap_subst.as_deref());
                    let fails = f.cap_subst.as_deref().map_or_else(
                        || opened.fails.clone(),
                        |s| crate::ty::substitute_row(&opened.fails, &[], s),
                    );
                    let own = opened.effects;
                    for effect in own.iter().cloned() {
                        if let Some(first) = entries.iter().find(|e| e.effect == effect) {
                            if !(from_layer && first.from_layer && first.origin == f.origin) {
                                diags.push(Diagnostic {
                                    span: Some(span),
                                    kind: DiagnosticKind::DuplicateLayerEffect {
                                        layer: data.name.clone(),
                                        effect: effect_name(cons, &effect),
                                        first: first.name(program),
                                        second: second_name.clone(),
                                        items: Box::new((
                                            item_as_opened(program, layer, &data.name),
                                            item_as_opened(program, opened.member, &second_name),
                                        )),
                                        is_member: true,
                                    },
                                });
                            }
                            continue;
                        }
                        entries.push(Entry {
                            supplier: supplier.clone(),
                            args: f.args,
                            effect,
                            span,
                            origin: f.origin,
                            from_layer,
                            named: true,
                            own: own.clone(),
                            ty_args: Vec::new(),
                            cap_rows: Vec::new(),
                            layer_path: f.path.clone(),
                            member_uses: Some(uses.clone()),
                            member_arg_caps: Some(arg_caps.clone()),
                            member_fails: Some(fails.clone()),
                        });
                    }
                }
            }
        }

        let deps: Vec<Row> = entries
            .iter()
            .map(|e| match &e.supplier {
                Supplier::Handler(h) => handler_uses
                    .get(*h)
                    .map(|r| instantiate_row(r, &e.ty_args, &e.cap_rows))
                    .unwrap_or_default(),
                Supplier::Member { .. } => e.member_uses.clone().unwrap_or_default(),
                Supplier::Effect(t) => Row::of_tag(t.clone()),
            })
            .collect();
        let order = match init_order(&entries, &deps, None) {
            Ok(order) => order,
            Err(cycle) => {
                // A cycle only inside a nested layer is reported at that layer.
                if !same_inner_layer(&entries, &cycle) {
                    diags.push(cycle_diagnostic(program, &entries, &cycle));
                }
                (0..entries.len()).collect()
            }
        };
        let provided: Vec<Tag> = entries.iter().map(|e| e.effect.clone()).collect();
        let mut uses = Row::empty();
        let mut fails = Row::empty();
        for (e, d) in entries.iter().zip(&deps) {
            // Dependencies on the item's own effect are met from outside (spec 8.3).
            for elem in d.elems() {
                match elem {
                    RowElem::Tag(t)
                        if !e.own.iter().any(|o| meets(t, o))
                            && provided.iter().any(|p| meets(t, p)) => {}
                    elem => uses.insert(elem.clone()),
                }
            }
            match &e.supplier {
                Supplier::Handler(h) => {
                    if let Some(f) = handler_fails.get(*h) {
                        let f = instantiate_row(f, &e.ty_args, &e.cap_rows);
                        fails.extend(&f);
                    }
                    // The capabilities it captures (`[type.rules]`): no item of the layer
                    // provides them, since they come from its arguments.
                    let (mut caps, mut in_fn_params) = (Row::empty(), Row::empty());
                    for ty in init_param_types(sigs, *h, &e.ty_args, &e.cap_rows) {
                        caps_in(&ty, false, &mut caps, &mut in_fn_params);
                    }
                    uses.extend(&caps);
                    for c in in_fn_params.elems().iter().filter(|c| !is_quantified(c)) {
                        uses.insert(c.clone());
                    }
                }
                Supplier::Member { .. } => {
                    if let Some(f) = &e.member_fails {
                        fails.extend(f);
                    }
                    if let Some(caps) = &e.member_arg_caps {
                        uses.extend(caps);
                    }
                }
                Supplier::Effect(_) => {}
            }
        }
        let mut hover_items: Vec<LayerHoverItem> = Vec::new();
        let mut handlers: Vec<DefId> = Vec::new();
        let mut seen_args: Vec<ArgsSource> = Vec::new();
        for &i in &order {
            let e = &entries[i];
            if seen_args.contains(&e.args) {
                continue;
            }
            seen_args.push(e.args);
            match &e.supplier {
                Supplier::Handler(h) => {
                    hover_items.push(LayerHoverItem::Handler(*h));
                    handlers.push(*h);
                }
                Supplier::Member { .. } => {
                    hover_items.push(LayerHoverItem::Member(e.name(program)));
                }
                Supplier::Effect(_) => {}
            }
        }
        out.insert(
            layer,
            LayerInfo {
                items: hover_items,
                handlers,
                fails,
                uses,
            },
        );
    }
    out
}

/// requires(H) or init E of a handler, instantiated with the type arguments and capability-set
/// arguments of an item (`[type.rules]`). As is without them.
pub(crate) fn instantiate_row(row: &Row, ty_args: &[Ty], cap_rows: &[Row]) -> Row {
    if ty_args.is_empty() && cap_rows.is_empty() {
        return row.clone();
    }
    crate::ty::substitute_row(row, ty_args, cap_rows)
}

/// The types of the parameters of the init of `handler` at an item with the type arguments
/// `ty_args`, whose arguments give their capability sets `cap_rows`. The capabilities in them are
/// captures(H) (`[type.rules]`).
pub(crate) fn init_param_types(
    sigs: &Signatures,
    handler: DefId,
    ty_args: &[Ty],
    cap_rows: &[Row],
) -> Vec<Ty> {
    let tys = sigs.init_params(handler).map_or(&[][..], |p| &p.tys);
    tys.iter()
        .map(|ty| substitute(ty, ty_args, cap_rows))
        .collect()
}

/// The effect name for diagnostics; `State[Int]` if it has type arguments.
fn effect_name(cons: &TyCons, effect: &Tag) -> SmolStr {
    Row::of_tag(effect.clone())
        .display_effects(cons, &[])
        .to_string()
        .into()
}

/// Whether every handler along the cycle came from the same nested layer (already reported
/// there).
pub(crate) fn same_inner_layer(entries: &[Entry], cycle: &[usize]) -> bool {
    let first = &entries[cycle[0]];
    first.from_layer && cycle.iter().all(|&i| entries[i].origin == first.origin)
}

/// A cycle in the layer inclusion relation leading from `layer` back to itself.
fn layer_cycle(program: &Program, layer: DefId) -> Option<Vec<DefId>> {
    fn go(program: &Program, target: DefId, at: DefId, path: &mut Vec<DefId>) -> bool {
        let Some(Item::Layer(item)) = program.item(at) else {
            return false;
        };
        for member in &item.members {
            let Res::Def(m) = member.res else {
                continue;
            };
            if !matches!(program.item(m), Some(Item::Layer(_))) {
                continue;
            }
            if m == target {
                return true;
            }
            if path.contains(&m) {
                continue;
            }
            path.push(m);
            if go(program, target, m, path) {
                return true;
            }
            path.pop();
        }
        false
    }
    let mut path = vec![layer];
    go(program, layer, layer, &mut path).then_some(path)
}

/// Finds one cycle in a directed graph, as the vertices along it (the first vertex appears once).
pub(crate) fn find_cycle(n: usize, edges: impl Fn(usize) -> Vec<usize>) -> Option<Vec<usize>> {
    // 0: unvisited, 1: in progress, 2: done.
    fn visit(
        v: usize,
        edges: &dyn Fn(usize) -> Vec<usize>,
        state: &mut [u8],
        path: &mut Vec<usize>,
    ) -> Option<Vec<usize>> {
        state[v] = 1;
        path.push(v);
        for w in edges(v) {
            if state[w] == 1 {
                let start = path
                    .iter()
                    .position(|&p| p == w)
                    .expect("an in-progress vertex is on the path");
                return Some(path[start..].to_vec());
            }
            if state[w] == 0
                && let Some(cycle) = visit(w, edges, state, path)
            {
                return Some(cycle);
            }
        }
        path.pop();
        state[v] = 2;
        None
    }
    let mut state = vec![0u8; n];
    for v in 0..n {
        if state[v] == 0
            && let Some(cycle) = visit(v, &edges, &mut state, &mut Vec::new())
        {
            return Some(cycle);
        }
    }
    None
}
