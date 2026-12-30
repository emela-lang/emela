//! Name navigation (LSP go to definition, find references, document symbols).
//!
//! Go to definition and find references look up the resolver's reference table
//! (`Program::refs`) and the type checker's tables of operations, method calls and handler
//! members (`ProgramTypes::ops`, `ProgramTypes::methods`, `ProgramTypes::members`). Document
//! symbols come from the syntax tree alone.

use std::collections::{HashMap, HashSet};

use emela_resolve::ModuleId;
use emela_resolve::hir::{
    Arg, DefId, DefKind, ExprId, ExprKind, HandlerItem, Item, Label, LocalId, LocalKind, Param,
    PatKind, Program, RefTarget, Res, Span, Stmt, SupplyArgs,
};
use emela_syntax::ast::{self, AstNode};
use emela_syntax::{SyntaxFeatures, SyntaxKind, SyntaxNode, SyntaxToken};
use emela_types::Ty;
use line_index::{TextRange, TextSize};

use crate::check::analysis::Analysis;
use crate::check::program::TypedProgram;
use crate::ide::complete::visible_locals;
use crate::source::FileId;

/// A position in source: a navigation target or a reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NavTarget {
    pub file: FileId,
    pub range: TextRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Symbol {
    Def(DefId),
    Local(LocalId),
    Module(ModuleId),
}

/// A name written in source. The word of the shorthand `x:` of a named argument is two: the
/// label, and the variable that it passes.
#[derive(Debug, Clone, Copy)]
struct Name {
    span: Span,
    symbol: Symbol,
    place: Place,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Use,
    /// The label of a named argument, which names a parameter (`[fn.args]`).
    Label,
    /// Where the name is declared: for a parameter of a loop expression, the label in the header
    /// (`[fn.loop]`).
    Declaration,
}

/// A definition in the bundled core or std is a target in its module's file, which the language
/// server maps to its copy (`[lsp.bundled-source]`). Definitions without source (builtin module
/// functions and types, the builtin Prelude) have no target, so `None`. A module's target is the
/// top of its file.
pub(crate) fn definition(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    offset: TextSize,
) -> Option<NavTarget> {
    let module = module_of(analysis, file)?;
    match Names::new(program).at(module, offset)? {
        Symbol::Def(def) => destination(analysis, program.hir.defs[def].span?),
        Symbol::Local(local) => destination(analysis, program.hir.locals[local].span),
        Symbol::Module(m) => destination(
            analysis,
            Span {
                module: m,
                range: TextRange::empty(0.into()),
            },
        ),
    }
}

/// With `declaration`, the definition's name is included. References inside the bundled core are
/// excluded. Sorted by file and position.
pub(crate) fn references(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    offset: TextSize,
    declaration: bool,
) -> Vec<NavTarget> {
    let Some(module) = module_of(analysis, file) else {
        return Vec::new();
    };
    let names = Names::new(program);
    let Some(symbol) = names.at(module, offset) else {
        return Vec::new();
    };
    let mut targets: Vec<NavTarget> = names
        .of(symbol)
        .filter(|name| declaration || name.place != Place::Declaration)
        .filter_map(|name| target(analysis, name.span))
        .collect();
    targets.sort_by_key(|t| (t.file, t.range.start(), t.range.end()));
    targets.dedup();
    targets
}

/// Same-file references, including declarations. Bindings are immutable (spec 6.3), so all
/// occurrences are text highlights rather than reads and writes.
pub(crate) fn document_highlights(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    offset: TextSize,
) -> Vec<TextRange> {
    references(program, analysis, file, offset, true)
        .into_iter()
        .filter(|t| t.file == file)
        .map(|t| t.range)
        .collect()
}

/// The outer nominal type of the name or smallest expression. No target for structural,
/// primitive, unknown or function types, or definitions without source. A type in the bundled
/// core or std is a target in its module's file, as for [`definition`].
pub(crate) fn type_definition(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    offset: TextSize,
) -> Option<NavTarget> {
    let module = module_of(analysis, file)?;
    let types = &program.types;
    let symbol = Names::new(program).at(module, offset);
    let ty = match symbol {
        Some(Symbol::Local(local)) => types
            .locals
            .get(local)
            .or_else(|| declared_ty(program, local)),
        Some(Symbol::Def(def))
            if matches!(
                program.hir.defs[def].kind,
                DefKind::Type
                    | DefKind::Enum
                    | DefKind::Trait
                    | DefKind::Error
                    | DefKind::Handler
                    | DefKind::Effect
            ) =>
        {
            return destination(analysis, program.hir.defs[def].span?);
        }
        _ => None,
    };
    let ty = ty
        .or_else(|| {
            program
                .hir
                .exprs
                .iter()
                .filter(|(_, e)| e.span.module == module && e.span.range.contains(offset))
                .min_by_key(|(_, e)| e.span.range.len())
                .and_then(|(expr, _)| types.exprs.get(expr))
        })
        .or_else(|| match symbol? {
            Symbol::Def(def) => Some(&types.sigs.get(def)?.scheme.ty),
            _ => None,
        })?;
    let def = match ty {
        Ty::Named(con, _) => types.ty_table.def(*con),
        // The first effect of a capability of several effects.
        Ty::Cap(tags, _) => tags.first()?.def,
        _ => return None,
    };
    destination(analysis, program.hir.defs[def].span?)
}

/// The type written for a parameter of a declaration without a body (an effect operation, a
/// handler member), whose variables inference does not type.
fn declared_ty(program: &TypedProgram, local: LocalId) -> Option<&Ty> {
    let hir = &program.hir;
    let (def, at) = hir.items.iter().find_map(|(def, _)| {
        let mut params = params(hir, def).iter();
        Some((def, params.position(|p| p.local == local)?))
    })?;
    match &program.types.sigs.get(def)?.scheme.ty {
        Ty::Fn(f) => f.params.get(at),
        _ => None,
    }
}

/// Explicit impls of a trait, or the matching methods for a trait method. An omitted default
/// method points at the impl block. Generated/builtin impls have no source target.
pub(crate) fn implementations(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    offset: TextSize,
) -> Vec<NavTarget> {
    let Some(module) = module_of(analysis, file) else {
        return Vec::new();
    };
    let Some(Symbol::Def(def)) = Names::new(program).at(module, offset) else {
        return Vec::new();
    };
    let data = &program.hir.defs[def];
    let (trait_def, method) = match data.kind {
        DefKind::Trait => (def, None),
        DefKind::TraitFn => {
            let Some(parent) = data.parent else {
                return Vec::new();
            };
            (parent, Some(def))
        }
        _ => return Vec::new(),
    };
    let mut targets: Vec<_> = program
        .hir
        .items
        .iter()
        .filter_map(|(def, item)| {
            let Item::Impl(item) = item else {
                return None;
            };
            if item.trait_ref != Res::Def(trait_def) {
                return None;
            }
            let span = method
                .and_then(|method| {
                    item.fns
                        .iter()
                        .find(|f| f.trait_fn == Res::Def(method))
                        .map(|f| f.name.span)
                })
                .or(program.hir.defs[def].span)?;
            target(analysis, span)
        })
        .collect();
    targets.sort_by_key(|t| (t.file, t.range.start(), t.range.end()));
    targets.dedup();
    targets
}

/// Every name written in the program: the resolver's references, the names that type inference
/// looks up, the labels of named arguments, and the declarations. A request makes it once.
struct Names<'a> {
    hir: &'a Program,
    names: Vec<Name>,
    puns: HashMap<Span, Pun>,
}

impl<'a> Names<'a> {
    fn new(program: &'a TypedProgram) -> Self {
        let hir = &program.hir;
        let name = |span, symbol, place| Name {
            span,
            symbol,
            place,
        };
        let refs = hir.refs.iter().map(|r| (r.span, to_symbol(r.target)));
        let inferred = inferred_names(program).map(|(span, def)| (span, Symbol::Def(def)));
        let labels = labels(program).into_iter();
        // An impl's span covers the whole block, not a definition name.
        let defs = hir
            .defs
            .iter()
            .filter(|&(def, data)| data.kind != DefKind::Impl && !hir.is_provide(def))
            .filter_map(|(def, data)| Some((data.span?, Symbol::Def(def))));
        // A pattern in place of a parameter is not a name, nor are the `self` of a handler, which
        // has the span of the handler's name, the parameters of an fn written `by e`, whose span is
        // empty (`[trait.impl]`), and the parameter and the loop that a `for` makes; the loop has the
        // reserved word as its name.
        let implicit_self: HashSet<LocalId> = hir
            .items
            .iter()
            .filter_map(|(_, item)| match item {
                Item::Handler(handler) => Some(handler),
                _ => None,
            })
            .flat_map(|handler| {
                let ops = handler.ops.iter().map(|op| op.self_local);
                ops.chain(handler.release.map(|(local, _)| local))
            })
            .collect();
        let locals = hir
            .locals
            .iter()
            .filter(|(local, data)| {
                !matches!(data.kind, LocalKind::PatParam | LocalKind::ForSource)
                    && !implicit_self.contains(local)
                    && !data.span.range.is_empty()
                    && data.name != "for"
            })
            .map(|(local, data)| (data.span, Symbol::Local(local)));
        let names = refs
            .chain(inferred)
            .map(|(span, symbol)| name(span, symbol, Place::Use))
            .chain(labels.map(|(span, param)| name(span, Symbol::Local(param), Place::Label)))
            .chain(
                defs.chain(locals)
                    .map(|(span, symbol)| name(span, symbol, Place::Declaration)),
            )
            .collect();
        Names {
            hir,
            names,
            puns: puns(program),
        }
    }

    /// What the shortest name at the position refers to or declares. The end of a name (a cursor
    /// right after it) counts too, but names that contain the position are preferred. The word of
    /// a shorthand is the variable that it passes, and nothing if there is no such variable; an
    /// attribute of markup is the parameter (`[lsp.navigation]`).
    fn at(&self, module: ModuleId, offset: TextSize) -> Option<Symbol> {
        let name = self
            .names
            .iter()
            .filter(|name| name.span.module == module && name.span.range.contains_inclusive(offset))
            .min_by_key(|name| {
                let other_place = match self.puns.get(&name.span) {
                    Some(Pun::Attribute) => !self.is_label_of_pun(name),
                    _ => self.is_label_of_pun(name),
                };
                let range = name.span.range;
                (!range.contains(offset), range.len(), other_place)
            })?;
        let is_label = self.is_label_of_pun(name);
        (!is_label || self.puns.get(&name.span) == Some(&Pun::Attribute)).then_some(name.symbol)
    }

    /// Whether the name is the label, and not the variable, of a shorthand argument.
    fn is_label_of_pun(&self, name: &Name) -> bool {
        let pun = self.puns.get(&name.span);
        name.place != Place::Use && matches!(pun, Some(Pun::Arg | Pun::Attribute))
    }

    /// Every place where the symbol is written.
    fn of(&self, symbol: Symbol) -> impl Iterator<Item = &Name> {
        let locals = match symbol {
            Symbol::Local(local) => same_locals(self.hir, local),
            _ => HashSet::new(),
        };
        self.names
            .iter()
            .filter(move |name| match (symbol, name.symbol) {
                (Symbol::Def(a), Symbol::Def(b)) => same_def(self.hir, a, b),
                (Symbol::Local(_), Symbol::Local(local)) => locals.contains(&local),
                (a, b) => a == b,
            })
    }
}

/// The names that type inference looks up: effect operations (the `info` of `log.info`), the
/// functions of method calls (the `map` of `xs.map(f)`, `[lsp.navigation]`), and the handler
/// members of a capability (the `Open` of `fs.Open(p)`).
fn inferred_names(program: &TypedProgram) -> impl Iterator<Item = (Span, DefId)> + '_ {
    let hir = &program.hir;
    let types = &program.types;
    // The member that an item of a `with` or a `layer` opens is recorded for its capability,
    // which may be a field itself.
    let caps: HashMap<ExprId, &Label> = supplied(hir)
        .filter_map(|item| item.cap)
        .map(|(cap, name)| (*cap, name))
        .collect();
    types
        .ops
        .iter()
        .chain(types.methods.iter())
        .chain(types.members.iter())
        .filter_map(move |(expr, &def)| {
            let span = match (caps.get(&expr), &hir.exprs[expr].kind) {
                (Some(name), _) => name.span,
                (None, ExprKind::Field { name, .. }) => name.span,
                _ => return None,
            };
            // The `next` that a `for` calls is not written: it has the span of its expression.
            (span != hir.exprs[expr].span).then_some((span, def))
        })
}

/// An item of a `with` or a `layer`; for `L by H(...)`, the right of `by`.
struct Supplied<'a> {
    res: Res,
    args: Option<&'a SupplyArgs>,
    /// The capability and the name of the handler member that is opened through it.
    cap: Option<&'a (ExprId, Label)>,
}

fn supplied(hir: &Program) -> impl Iterator<Item = Supplied<'_>> {
    let withs = hir.exprs.iter().filter_map(|(_, expr)| match &expr.kind {
        ExprKind::With { handlers, .. } => Some(handlers),
        _ => None,
    });
    let layers = hir.items.iter().filter_map(|(_, item)| match item {
        Item::Layer(layer) => Some(&layer.members),
        _ => None,
    });
    let with_items = withs.flatten().map(|item| {
        let (res, args) = item.supplier();
        let cap = item.supplier_cap();
        Supplied { res, args, cap }
    });
    with_items.chain(layers.flatten().map(|member| Supplied {
        res: member.res,
        args: member.args.as_ref(),
        cap: member.cap.as_ref(),
    }))
}

/// The labels of named arguments and the attributes of markup, with the parameters they name
/// (`[fn.args]`, `[fn.markup]`). The label of an argument of a constructor names a field, and that of
/// an initial value of a loop expression declares the parameter (`[fn.loop]`); both are left out.
fn labels(program: &TypedProgram) -> Vec<(Span, LocalId)> {
    let hir = &program.hir;
    let types = &program.types;
    let local_fns: HashMap<LocalId, &[Param]> = hir
        .exprs
        .iter()
        .filter_map(|(_, expr)| match &expr.kind {
            ExprKind::Block(block) => Some(&block.stmts),
            _ => None,
        })
        .flatten()
        .filter_map(|stmt| match stmt {
            Stmt::LocalFn(f) => Some((f.local, f.sig.params.as_slice())),
            _ => None,
        })
        .collect();
    let resolved = |res: Res| match res {
        Res::Local(local) => local_fns.get(&local).copied().unwrap_or_default(),
        Res::Def(def) => params(hir, def),
        Res::Err => &[],
    };
    let inferred = |expr: ExprId| {
        // The receiver of a method call is the first argument (`[type.rules]`).
        let method = types.methods.get(expr);
        method
            .and_then(|&def| params(hir, def).get(1..))
            .or_else(|| {
                let def = types.ops.get(expr).or_else(|| types.members.get(expr));
                def.map(|&def| params(hir, def))
            })
            .unwrap_or_default()
    };
    let calls = hir.exprs.iter().filter_map(|(_, expr)| match &expr.kind {
        ExprKind::Call { callee, args } if args.iter().any(|a| a.label.is_some()) => {
            let params = match hir.exprs[*callee].kind {
                ExprKind::Path(res) => resolved(res),
                _ => inferred(*callee),
            };
            Some((params, args.as_slice()))
        }
        _ => None,
    });
    let items = supplied(hir).filter_map(|item| {
        let params = match item.cap {
            Some((cap, _)) => inferred(*cap),
            None => resolved(item.res),
        };
        Some((params, item.args?.args.as_slice()))
    });
    let attributes: HashSet<Span> = hir.markup_attributes.iter().map(|a| a.span).collect();
    // The `children` that markup passes have a label that is not written, with the span of the list.
    let is_written = |arg: &&Arg| {
        let label = arg.label.as_ref().map(|label| label.span);
        arg.punned
            || label != Some(hir.exprs[arg.value].span)
            || label.is_some_and(|span| attributes.contains(&span))
    };
    let mut labels = Vec::new();
    for (params, args) in calls.chain(items) {
        let by_name: HashMap<&str, LocalId> = params
            .iter()
            .map(|p| (hir.locals[p.local].name.as_str(), p.local))
            .collect();
        let args = args.iter().filter(is_written);
        for label in args.filter_map(|arg| arg.label.as_ref()) {
            if let Some(&param) = by_name.get(label.name.as_str())
                && hir.locals[param].span != label.span
            {
                labels.push((label.span, param));
            }
        }
    }
    labels
}

/// The parameters that the labels of a call of `def` name.
fn params(hir: &Program, def: DefId) -> &[Param] {
    match hir.item(def) {
        Some(Item::Fn(f) | Item::TraitFn(f)) => &f.sig.params,
        Some(Item::Op(op)) => &op.sig.params,
        Some(Item::Member(member)) => &member.sig.params,
        Some(Item::Handler(handler)) => &handler.init_params,
        Some(Item::Layer(layer)) => &layer.params,
        _ => &[],
    }
}

fn param_named(hir: &Program, params: &[Param], name: &str) -> Option<LocalId> {
    let mut params = params.iter().map(|p| p.local);
    params.find(|&p| hir.locals[p].name == name)
}

/// The locals that are one name with `local`, itself included. The init of an inner handler takes
/// the parameters of its handler member, with the same names (E4011, `[effect.handler]`).
fn same_locals(hir: &Program, local: LocalId) -> HashSet<LocalId> {
    let name = &hir.locals[local].name;
    let of_members = || {
        hir.items.iter().filter_map(|(def, item)| {
            let member = match item {
                Item::Member(_) => def,
                Item::Handler(handler) => match handler.member? {
                    Res::Def(member) => member,
                    _ => return None,
                },
                _ => return None,
            };
            Some((member, param_named(hir, params(hir, def), name)?))
        })
    };
    match of_members().find(|&(_, param)| param == local) {
        Some((of, _)) => of_members()
            .filter(|&(member, _)| member == of)
            .map(|(_, param)| param)
            .collect(),
        None => HashSet::from([local]),
    }
}

// ---------------------------------------------------------------------------

/// The range of the name to rename. `None` for names that cannot be renamed (modules, `self`, `Self`,
/// the bundled core, and definitions without source).
pub(crate) fn prepare_rename(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    offset: TextSize,
) -> Option<TextRange> {
    let module = module_of(analysis, file)?;
    let names = Names::new(program);
    let symbol = names.at(module, offset)?;
    renamable(program, analysis, symbol)?;
    // The range of the name at the position, whether a reference or a definition.
    names
        .of(symbol)
        .map(|name| name.span)
        .find(|span| span.module == module && span.range.contains_inclusive(offset))
        .filter(|&span| !is_self_keyword(analysis, span))
        .map(|span| span.range)
}

/// Whether the occurrence is the keyword `Self`, which names a handler inside it
/// (`[effect.handler]`). It is not the handler's name, so renaming neither starts from it nor
/// rewrites it.
fn is_self_keyword(analysis: &Analysis, span: Span) -> bool {
    written(analysis, span).and_then(|text| lex_one(text, SyntaxFeatures::default()))
        == Some(SyntaxKind::SELF_TYPE_KW)
}

/// The text at `span`.
fn written(analysis: &Analysis, span: Span) -> Option<&str> {
    let file = *analysis.files.get(span.module)?;
    let text = analysis.sources[file].text();
    text.get(std::ops::Range::<usize>::from(span.range))
}

/// The message is shown in the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameError {
    /// A name that cannot be renamed (modules, `self`, `Self`, the bundled core, definitions without
    /// source), or no name at the position.
    NotRenamable,
    /// The new name is not in the same lexical class as the old one (spec 2.3: lowercase name,
    /// type name, uppercase name).
    InvalidName { name: String, class: &'static str },
    /// The new name has a meaning in an init that is renamed along with its handler member, and
    /// the init would come to do something else. `init` is the handler of the init, as displayed.
    Taken { name: String, init: String },
}

impl std::fmt::Display for RenameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RenameError::NotRenamable => write!(f, "this name cannot be renamed"),
            RenameError::InvalidName { name, class } => {
                write!(f, "`{name}` is not a valid {class}")
            }
            RenameError::Taken { name, init } => {
                write!(
                    f,
                    "`{name}` already means something else in the init of {init}"
                )
            }
        }
    }
}

/// Replacement text for each definition and reference. Punned named arguments and field patterns
/// (`NotFound(id:)`, `User(name:)`), and attributes of markup without a value (`id`), stand for a
/// label and a variable. When one of the two is renamed, both are written: `id: new_name`, or
/// `new_name: id` for the label; `id={new_name}`, or `new_name={id}` for the attribute.
pub(crate) fn rename(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    offset: TextSize,
    new_name: &str,
) -> Result<Vec<(NavTarget, String)>, RenameError> {
    let module = module_of(analysis, file).ok_or(RenameError::NotRenamable)?;
    let names = Names::new(program);
    let symbol = names.at(module, offset).ok_or(RenameError::NotRenamable)?;
    let kind = renamable(program, analysis, symbol).ok_or(RenameError::NotRenamable)?;
    let places: Vec<&Name> = names.of(symbol).collect();
    let at_self = places.iter().any(|&&Name { span, .. }| {
        span.module == module
            && span.range.contains_inclusive(offset)
            && is_self_keyword(analysis, span)
    });
    if at_self {
        return Err(RenameError::NotRenamable);
    }
    // The new name has to be a name in every module that would write it: which words are reserved
    // may depend on the features of the module.
    let is_name = places.iter().all(|name| {
        let features = analysis.modules.syntax_features(name.span.module);
        lex_one(new_name, features) == Some(kind)
    });
    if !is_name {
        let class = match kind {
            SyntaxKind::TYPE_NAME => "type name",
            SyntaxKind::UPPER_NAME => "uppercase name",
            _ => "lowercase name",
        };
        return Err(RenameError::InvalidName {
            name: new_name.to_owned(),
            class,
        });
    }
    if let Symbol::Local(local) = symbol
        && let Some(init) = misread_init(&program.hir, analysis, local, &places, new_name)
    {
        return Err(RenameError::Taken {
            name: new_name.to_owned(),
            init,
        });
    }
    // Of the two names that the word of a shorthand stands for, those that are renamed.
    #[derive(Default)]
    struct Renamed {
        label: bool,
        variable: bool,
    }
    let mut words: HashMap<Span, Renamed> = HashMap::new();
    for name in places {
        let word = words.entry(name.span).or_default();
        if names.is_label_of_pun(name) {
            word.label = true;
        } else {
            word.variable = true;
        }
    }
    let mut edits: Vec<(NavTarget, String)> = Vec::new();
    for (span, word) in words {
        let Some(mut at) = target(analysis, span) else {
            continue;
        };
        if is_self_keyword(analysis, span) {
            continue;
        }
        let text = analysis.sources[at.file].text();
        let old = &text[std::ops::Range::<usize>::from(at.range)];
        if names.puns.get(&span) == Some(&Pun::Attribute) && word.label != word.variable {
            let (label, variable) = match word.label {
                true => (new_name, old),
                false => (old, new_name),
            };
            edits.push((at, format!("{label}={{{variable}}}")));
            continue;
        }
        let after = names
            .puns
            .contains_key(&span)
            .then(|| after_colon(text, at.range.end()))
            .flatten();
        if after.is_none() || word.label {
            edits.push((at, new_name.to_owned()));
        }
        if let Some(after) = after
            && word.label != word.variable
        {
            at.range = TextRange::empty(after);
            let variable = if word.variable { new_name } else { old };
            edits.push((at, format!(" {variable}")));
        }
    }
    edits.sort_by_key(|(t, _)| (t.file, t.range.start()));
    Ok(edits)
}

/// The init of an inner handler, as displayed, that would come to do something else if its parameter,
/// one name with `local`, took the new name along with the handler member: a use of the parameter would
/// read a variable that the init binds, or a use of a function would read the parameter. The person who
/// renames sees one of the places, and the names would match again (E4011), so nothing shows it.
fn misread_init(
    hir: &Program,
    analysis: &Analysis,
    local: LocalId,
    places: &[&Name],
    new_name: &str,
) -> Option<String> {
    let renamed = same_locals(hir, local);
    hir.items.iter().find_map(|(def, item)| {
        let Item::Handler(HandlerItem {
            member: Some(_),
            init: Some(body),
            init_params,
            ..
        }) = item
        else {
            return None;
        };
        if !init_params.iter().any(|p| renamed.contains(&p.local)) {
            return None;
        }
        let body = hir.exprs[*body].span;
        let text = analysis.sources[*analysis.files.get(body.module)?].text();
        let inside =
            |span: Span| span.module == body.module && body.range.contains_range(span.range);
        let binds = |local: LocalId| {
            let data = &hir.locals[local];
            data.name == new_name && inside(data.span)
        };
        let mut uses = places
            .iter()
            .filter(|name| name.place == Place::Use && inside(name.span));
        let is_misread = (hir.locals.iter().any(|(local, _)| binds(local))
            && uses.any(|name| {
                visible_locals(hir, body.module, text, name.span.range.start())
                    .into_iter()
                    .any(binds)
            }))
            || hir.exprs.iter().any(|(_, expr)| {
                matches!(expr.kind, ExprKind::Path(Res::Def(_)))
                    && inside(expr.span)
                    && written(analysis, expr.span) == Some(new_name)
            });
        is_misread.then(|| {
            let name = &hir.defs[def].name;
            match hir.defs[def].parent {
                Some(outer) => format!("`{name}` in `{}`", hir.defs[outer].name),
                None => format!("`{name}`"),
            }
        })
    })
}

/// If renamable, the lexical kind of the old name.
fn renamable(program: &TypedProgram, analysis: &Analysis, symbol: Symbol) -> Option<SyntaxKind> {
    let hir = &program.hir;
    let span = match symbol {
        Symbol::Def(def) => {
            let data = &hir.defs[def];
            if matches!(data.kind, DefKind::Impl | DefKind::BuiltinType) {
                return None;
            }
            data.span?
        }
        Symbol::Local(local) => {
            // The `self` of a handler has the span of the handler's name.
            let data = &hir.locals[local];
            let mut same = same_locals(hir, local).into_iter();
            if data.kind == LocalKind::SelfParam
                || same.any(|local| analysis.modules.is_core(hir.locals[local].span.module))
            {
                return None;
            }
            data.span
        }
        Symbol::Module(_) => return None,
    };
    if analysis.modules.is_core(span.module) {
        return None;
    }
    let name = written(analysis, span)?;
    let kind = lex_one(name, analysis.modules.syntax_features(span.module))?;
    matches!(
        kind,
        SyntaxKind::LOWER_NAME | SyntaxKind::TYPE_NAME | SyntaxKind::UPPER_NAME
    )
    .then_some(kind)
}

/// The kind of the token, if the text is exactly one token.
fn lex_one(text: &str, features: SyntaxFeatures) -> Option<SyntaxKind> {
    let lexed = emela_syntax::lex_with(text, features);
    if !lexed.diagnostics.is_empty() {
        return None;
    }
    let mut tokens = lexed
        .tokens
        .iter()
        .filter(|t| !t.kind.is_trivia() && t.kind != SyntaxKind::EOF);
    let token = tokens.next()?;
    (tokens.next().is_none() && token.range.len() == TextSize::of(text)).then_some(token.kind)
}

/// What the word of a shorthand is besides a label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pun {
    /// `NotFound(id:)`: the variable that is passed.
    Arg,
    /// `<Item id />` in markup: the variable that is passed.
    Attribute,
    /// `User(name:)` in a pattern: the variable that is bound.
    Pat,
}

/// Name positions of punned named arguments, attributes and field patterns.
fn puns(program: &TypedProgram) -> HashMap<Span, Pun> {
    let hir = &program.hir;
    let calls = hir.exprs.iter().filter_map(|(_, expr)| match &expr.kind {
        ExprKind::Call { args, .. } => Some(args),
        ExprKind::Update { fields, .. } => Some(fields),
        _ => None,
    });
    let mut puns: HashMap<Span, Pun> = calls
        .chain(supplied(hir).filter_map(|item| Some(&item.args?.args)))
        .flatten()
        .filter(|arg| arg.punned)
        .map(|arg| (hir.exprs[arg.value].span, Pun::Arg))
        .collect();
    let attributes = hir.markup_attributes.iter().filter(|a| a.punned);
    puns.extend(attributes.map(|a| (a.span, Pun::Attribute)));
    for (_, pat) in hir.pats.iter() {
        if let PatKind::Ctor {
            args: Some(args), ..
        } = &pat.kind
        {
            for arg in args {
                if let Some(label) = &arg.label
                    && matches!(hir.pats[arg.pat].kind, PatKind::Bind(_))
                    && hir.pats[arg.pat].span == label.span
                {
                    puns.insert(label.span, Pun::Pat);
                }
            }
        }
    }
    puns
}

/// The place after the `:` of a shorthand `x:`, whose name ends at `name_end`.
fn after_colon(text: &str, name_end: TextSize) -> Option<TextSize> {
    let mut rest = text[usize::from(name_end)..].trim_start();
    while let Some(comment) = rest.strip_prefix('#') {
        let next_line = comment.split_once('\n').map_or("", |(_, next)| next);
        rest = next_line.trim_start();
    }
    let after = rest.strip_prefix(':')?;
    Some(TextSize::of(text) - TextSize::of(after))
}

/// Definitions sharing a name position (a type and its constructor, an error tag and its
/// constructor) count as the same.
fn same_def(hir: &Program, a: DefId, b: DefId) -> bool {
    a == b || (hir.defs[a].span.is_some() && hir.defs[a].span == hir.defs[b].span)
}

fn to_symbol(target: RefTarget) -> Symbol {
    match target {
        RefTarget::Def(def) => Symbol::Def(def),
        RefTarget::Local(local) => Symbol::Local(local),
        RefTarget::Module(module) => Symbol::Module(module),
    }
}

/// The target of a definition to go to: in the bundled core and std too
/// (`[lsp.bundled-source]`). `None` for modules that were not read.
fn destination(analysis: &Analysis, span: Span) -> Option<NavTarget> {
    let file = *analysis.files.get(span.module)?;
    Some(NavTarget {
        file,
        range: span.range,
    })
}

/// The target of an occurrence to list (references, implementations, rename): `None` for the
/// bundled core and std, which these leave out (`[lsp.navigation]`), and for modules that were
/// not read.
fn target(analysis: &Analysis, span: Span) -> Option<NavTarget> {
    if analysis.modules.is_core(span.module) {
        return None;
    }
    let file = *analysis.files.get(span.module)?;
    Some(NavTarget {
        file,
        range: span.range,
    })
}

fn module_of(analysis: &Analysis, file: FileId) -> Option<ModuleId> {
    analysis
        .files
        .iter()
        .find(|(_, f)| **f == file)
        .map(|(m, _)| m)
}

// ---------------------------------------------------------------------------

/// A declaration in the file. `range` covers the whole declaration (including doc comments and
/// annotations); `selection` is the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentSymbol {
    pub name: String,
    pub kind: SymbolKind,
    pub range: TextRange,
    pub selection: TextRange,
    pub children: Vec<DocumentSymbol>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SymbolKind {
    Fn,
    Type,
    Enum,
    Variant,
    Error,
    Const,
    Effect,
    /// An effect operation.
    Op,
    Handler,
    Layer,
    Trait,
    Impl,
    /// A fn inside a trait, impl or handler.
    Method,
    Field,
    /// A local fn (`[fn.local]`), a child of the function it is in. Not a workspace symbol,
    /// since nothing outside its block can refer to it.
    LocalFn,
}

/// Declarations in source order. Declarations that parsed are returned even with syntax errors;
/// those whose name cannot be read are skipped.
pub fn document_symbols(path: &std::path::Path, text: &str) -> Vec<DocumentSymbol> {
    let parse = emela_syntax::parse_file(path, text);
    parse
        .tree()
        .items()
        .filter_map(|item| item_symbol(&item))
        .collect()
}

/// A flat workspace symbol with its containing declaration or module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceSymbol {
    pub name: String,
    pub kind: SymbolKind,
    pub target: NavTarget,
    pub container: String,
}

/// All project modules, excluding dependencies and bundled core/std. Matching is a
/// case-insensitive substring of the declaration's name.
pub fn workspace_symbols(analysis: &Analysis, query: &str) -> Vec<WorkspaceSymbol> {
    fn flatten(
        symbols: Vec<DocumentSymbol>,
        file: FileId,
        container: &str,
        query: &str,
        out: &mut Vec<WorkspaceSymbol>,
    ) {
        for symbol in symbols {
            if symbol.kind == SymbolKind::LocalFn {
                continue;
            }
            if symbol.name.to_lowercase().contains(query) {
                out.push(WorkspaceSymbol {
                    name: symbol.name.clone(),
                    kind: symbol.kind,
                    target: NavTarget {
                        file,
                        range: symbol.selection,
                    },
                    container: container.to_owned(),
                });
            }
            flatten(symbol.children, file, &symbol.name, query, out);
        }
    }
    let query = query.to_lowercase();
    let mut out = Vec::new();
    for (module, &file) in analysis.files.iter() {
        if analysis.modules.is_core(module) || analysis.modules.is_dependency(module) {
            continue;
        }
        flatten(
            document_symbols(analysis.sources[file].path(), analysis.sources[file].text()),
            file,
            &analysis.module(module).name.to_string(),
            &query,
            &mut out,
        );
    }
    out
}

fn item_symbol(item: &ast::Item) -> Option<DocumentSymbol> {
    use ast::Item;
    Some(match item {
        Item::Import(_) => return None,
        Item::Fn(f) => symbol(f.syntax(), f.name()?, SymbolKind::Fn, local_fns(f.syntax())),
        Item::Type(t) => symbol(
            t.syntax(),
            t.name()?,
            SymbolKind::Type,
            fields(t.field_list()),
        ),
        Item::Error(e) => symbol(
            e.syntax(),
            e.name()?,
            SymbolKind::Error,
            fields(e.field_list()),
        ),
        Item::Enum(e) => {
            let variants = e
                .variants()
                .filter_map(|v| {
                    Some(symbol(
                        v.syntax(),
                        v.name()?,
                        SymbolKind::Variant,
                        fields(v.field_list()),
                    ))
                })
                .collect();
            symbol(e.syntax(), e.name()?, SymbolKind::Enum, variants)
        }
        Item::Const(c) => symbol(c.syntax(), c.name()?, SymbolKind::Const, Vec::new()),
        Item::Effect(e) => {
            let mut ops: Vec<DocumentSymbol> = e
                .ops()
                .filter_map(|op| Some(symbol(op.syntax(), op.name()?, SymbolKind::Op, Vec::new())))
                .collect();
            // Handler members (`[effect.decl]`).
            ops.extend(e.members().filter_map(|m| {
                Some(symbol(
                    m.syntax(),
                    m.name()?,
                    SymbolKind::Handler,
                    Vec::new(),
                ))
            }));
            symbol(e.syntax(), e.name()?, SymbolKind::Effect, ops)
        }
        Item::Handler(h) => handler_symbol(h)?,
        Item::Layer(l) => symbol(l.syntax(), l.name()?, SymbolKind::Layer, Vec::new()),
        Item::Trait(t) => symbol(t.syntax(), t.name()?, SymbolKind::Trait, methods(t.fns())),
        Item::Impl(i) => {
            // There is no name token, so the heading `impl User: Show` is the name and the
            // trait name is the selection.
            let trait_ref = i.trait_ref()?;
            let name = match i.self_ty() {
                Some(ty) => format!("impl {}: {}", ty.text(), trait_ref.syntax().text()),
                None => format!("impl {}", trait_ref.syntax().text()),
            };
            DocumentSymbol {
                name,
                kind: SymbolKind::Impl,
                range: i.syntax().text_range(),
                selection: trait_ref.syntax().text_range(),
                children: methods(i.fns()),
            }
        }
    })
}

/// A handler with its fields, operations and inner handlers (`[effect.handler]`). Those of a
/// `dyn handler` are in the `provide { ... }` of its body (`[effect.dyn-handler]`).
fn handler_symbol(h: &ast::HandlerDecl) -> Option<DocumentSymbol> {
    let mut children = fields(h.field_list());
    children.extend(methods(h.fns()));
    children.extend(
        h.inner_handlers()
            .filter_map(|inner| handler_symbol(&inner)),
    );
    if let Some(body) = h.dyn_body() {
        children.extend(provided(body.syntax()));
    }
    Some(symbol(h.syntax(), h.name()?, SymbolKind::Handler, children))
}

/// The operations and inner handlers of each `provide { ... }` in the body `node` of a
/// `dyn handler`, and its local fns, in source order.
fn provided(node: &SyntaxNode) -> Vec<DocumentSymbol> {
    let mut out = Vec::new();
    for child in node.children() {
        if let Some(provide) = ast::ProvideExpr::cast(child.clone()) {
            out.extend(methods(provide.fns()));
            let inner = provide.inner_handlers();
            out.extend(inner.filter_map(|inner| handler_symbol(&inner)));
        } else if let Some(f) = ast::LocalFn::cast(child.clone()) {
            let locals = local_fns(f.syntax());
            out.extend(
                f.name()
                    .map(|name| symbol(f.syntax(), name, SymbolKind::LocalFn, locals)),
            );
        } else {
            out.extend(provided(&child));
        }
    }
    out
}

fn symbol(
    node: &SyntaxNode,
    name: SyntaxToken,
    kind: SymbolKind,
    children: Vec<DocumentSymbol>,
) -> DocumentSymbol {
    DocumentSymbol {
        name: name.text().to_owned(),
        kind,
        range: node.text_range(),
        selection: name.text_range(),
        children,
    }
}

fn fields(list: Option<ast::FieldList>) -> Vec<DocumentSymbol> {
    let Some(list) = list else {
        return Vec::new();
    };
    list.fields()
        .filter_map(|f| Some(symbol(f.syntax(), f.name()?, SymbolKind::Field, Vec::new())))
        .collect()
}

fn methods(fns: impl Iterator<Item = ast::FnDecl>) -> Vec<DocumentSymbol> {
    fns.filter_map(|f| {
        Some(symbol(
            f.syntax(),
            f.name()?,
            SymbolKind::Method,
            local_fns(f.syntax()),
        ))
    })
    .collect()
}

/// The local fns inside `node` that no other local fn inside it encloses, in source order, each
/// with the local fns inside it as children.
fn local_fns(node: &SyntaxNode) -> Vec<DocumentSymbol> {
    let mut out = Vec::new();
    for child in node.children() {
        match ast::LocalFn::cast(child.clone()) {
            Some(f) => {
                if let Some(name) = f.name() {
                    out.push(symbol(
                        f.syntax(),
                        name,
                        SymbolKind::LocalFn,
                        local_fns(f.syntax()),
                    ));
                }
            }
            None => out.extend(local_fns(&child)),
        }
    }
    out
}
