//! Call signatures (LSP `textDocument/signatureHelp`).
//!
//! Shows the callee type and labels of the innermost call containing the cursor. The active
//! argument is found by counting commas among the tokens before the cursor, so that strings and
//! comments do not count. For a call on the right of a pipe (`x |> f(a)`), the left side fills
//! the first argument (spec 6.7), so it is shown without the first parameter.

use std::ops::Range;

use emela_resolve::hir::{BinaryOp, DefId, ExprId, ExprKind, Item, Res};
use emela_syntax::{SyntaxFeatures, SyntaxKind};
use emela_types::{Ty, TyParam};
use line_index::TextSize;

use crate::check::analysis::Analysis;
use crate::check::program::TypedProgram;
use crate::source::FileId;

/// `label` looks like `find(id: Int) -> User fails NotFound`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureInfo {
    pub label: String,
    /// The callee's `##` comment, as Markdown.
    pub documentation: Option<String>,
    /// The byte range of each parameter within `label` (`id: Int`).
    pub params: Vec<Range<usize>>,
    /// The argument under the cursor; `None` past the last parameter.
    pub active: Option<usize>,
}

pub(crate) fn signature_help(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    offset: TextSize,
) -> Option<SignatureInfo> {
    let call = call_at(program, analysis, file, offset)?;
    let (name, ty, params, labels) = callee_type(program, call.callee)?;
    let Ty::Fn(mut f) = ty else {
        return None;
    };
    let labels = without_piped(call.piped, &mut f.params, labels);
    let cons = &program.types.ty_table.cons;
    let mut label = format!("{name}(");
    let mut ranges = Vec::new();
    for (i, param) in f.params.iter().enumerate() {
        if i > 0 {
            label.push_str(", ");
        }
        let start = label.len();
        if let Some(Some(l)) = labels.get(i) {
            label.push_str(&format!("{l}: "));
        }
        label.push_str(&param.display_with(cons, &params).to_string());
        ranges.push(start..label.len());
    }
    label.push_str(&format!(") -> {}", f.ret.display_with(cons, &params)));
    if !f.fails.is_empty() {
        label.push_str(&format!(" fails {}", f.fails.display_with(cons, &params)));
    }
    if !f.uses.is_empty() {
        label.push_str(&format!(" uses {}", f.uses.display_uses(cons, &params)));
    }
    let active = active_param(&call.args, &labels, ranges.len());
    Some(SignatureInfo {
        label,
        params: ranges,
        documentation: callee_def(program, call.callee).and_then(|def| {
            crate::ide::documentation::Documentation::default().definition(program, analysis, def)
        }),
        active,
    })
}

/// A call whose parentheses contain the cursor.
pub(crate) struct CallAt<'a> {
    pub callee: ExprId,
    /// The arguments up to the cursor. The last one is the argument being written.
    pub args: Vec<Arg<'a>>,
    /// Whether the call is on the right of a pipe, in which case the left value fills the first
    /// argument (spec 6.7).
    pub piped: bool,
}

/// The innermost call whose parentheses contain the cursor. For an unclosed call, the end of its
/// range also counts as inside.
pub(crate) fn call_at<'a>(
    program: &TypedProgram,
    analysis: &'a Analysis,
    file: FileId,
    offset: TextSize,
) -> Option<CallAt<'a>> {
    let module = analysis
        .files
        .iter()
        .find(|(_, f)| **f == file)
        .map(|(m, _)| m)?;
    let hir = &program.hir;
    let text = analysis.sources[file].text();
    let features = analysis.modules.syntax_features(module);
    hir.exprs
        .iter()
        .filter_map(|(id, e)| {
            let ExprKind::Call { callee, .. } = &e.kind else {
                return None;
            };
            let range = e.span.range;
            if e.span.module != module || !range.contains_inclusive(offset) {
                return None;
            }
            let callee_range = hir.exprs[*callee].span.range;
            // The call of `fragment` that `<>` stands for has no parentheses: a `(` after it is
            // text (`[fn.markup]`).
            if text.get(std::ops::Range::<usize>::from(callee_range)) == Some("<>") {
                return None;
            }
            let after = usize::from(callee_range.end());
            let args = open_args(text.get(after..usize::from(offset))?, features)?;
            Some((id, *callee, args, range.len()))
        })
        .min_by_key(|&(_, _, _, len)| len)
        .map(|(call, callee, args, _)| CallAt {
            callee,
            args,
            piped: is_piped(program, call),
        })
}

fn is_piped(program: &TypedProgram, call: ExprId) -> bool {
    program.hir.exprs.iter().any(
        |(_, e)| matches!(e.kind, ExprKind::Binary { op: BinaryOp::Pipe, rhs, .. } if rhs == call),
    )
}

/// For a call on the right of a pipe, drops the first parameter (filled by the left value) from
/// the parameter types and labels. The type checker prepends the left side to the positional
/// arguments, so it fills the first parameter however named arguments are written (spec 6.2,
/// 6.7). Returns the remaining labels; callees without labels (function values) stay empty.
pub(crate) fn without_piped<T>(
    piped: bool,
    params: &mut Vec<T>,
    mut labels: Vec<Option<smol_str::SmolStr>>,
) -> Vec<Option<smol_str::SmolStr>> {
    if piped && !params.is_empty() {
        params.remove(0);
        if !labels.is_empty() {
            labels.remove(0);
        }
    }
    labels
}

/// The callee's name, type, type parameters and labels. Looks at handler members opened through
/// a capability, definitions (functions, constructors), effect operations, then the type of any
/// other expression.
pub(crate) type Callee = (String, Ty, Vec<TyParam>, Vec<Option<smol_str::SmolStr>>);

pub(crate) fn callee_type(program: &TypedProgram, callee: ExprId) -> Option<Callee> {
    let hir = &program.hir;
    let types = &program.types;
    // A handler member opened through a capability (`fs.Open(p)`) requires the capability, not
    // its effect by name (`[effect.with]`): the type is that of the expression, whose R is the
    // set of the capability, with the member's name and parameter names.
    if let ExprKind::Field { .. } = hir.exprs[callee].kind
        && let Some(&member) = types.members.get(callee)
        && let Some(ty) = types.exprs.get(callee)
    {
        let labels = types
            .sigs
            .get(member)
            .map(|sig| sig.labels.clone())
            .unwrap_or_default();
        let (ty, params) = display_scope(program, callee, ty.clone());
        return Some((hir.defs[member].name.to_string(), ty, params, labels));
    }
    let def = callee_def(program, callee);
    if let Some(def) = def
        && let Some(sig) = types.sigs.get(def)
    {
        return Some((
            hir.defs[def].name.to_string(),
            sig.scheme.ty.clone(),
            sig.scheme.params.clone(),
            sig.labels.clone(),
        ));
    }
    let name = match &hir.exprs[callee].kind {
        ExprKind::Path(Res::Local(local)) => hir.locals[*local].name.to_string(),
        _ => "fn".to_owned(),
    };
    let ty = types
        .exprs
        .get(callee)
        .cloned()
        .or_else(|| match &hir.exprs[callee].kind {
            ExprKind::Path(Res::Local(local)) => types.locals.get(*local).cloned(),
            _ => None,
        })?;
    let ty = crate::ide::hover::shown_ty(hir, &ty);
    let (ty, params) = display_scope(program, callee, ty);
    Some((name, ty, params, Vec::new()))
}

/// The type `ty` of the expression `expr`, and the names of its `Bound(i)`.
///
/// In the body of an init, `Ty::Bound(i)` is a type parameter of the handler, or of its outer
/// handler for an inner handler, and `RowElem::Bound(k)` is the set of a capability parameter of
/// the init ([`emela_types::InitParams`]). The two are numbered apart, so the type parameters are
/// moved after the sets to be named as declared, and each set is named by its parameter
/// (`uses { fs }`), as hover names it (`[lsp.hover]`). Elsewhere, the names are the type
/// parameters of the enclosing fn or const.
fn display_scope(program: &TypedProgram, expr: ExprId, ty: Ty) -> (Ty, Vec<TyParam>) {
    let hir = &program.hir;
    let types = &program.types;
    let span = hir.exprs[expr].span;
    let inside = |body: ExprId| {
        let b = hir.exprs[body].span;
        b.module == span.module && b.range.contains_range(span.range)
    };
    let init_of = hir
        .defs
        .iter()
        .filter(|&(def, _)| {
            matches!(hir.item(def), Some(Item::Handler(h)) if h.init.is_some_and(inside))
        })
        .min_by_key(|(_, data)| data.span.map_or(u32::MAX.into(), |s| s.range.len()))
        .map(|(def, _)| def);
    if let Some(handler) = init_of {
        let own = types.ty_table.handler_params(handler);
        // An inner handler is read with the type parameters of its outer handler.
        let params = match hir.defs[handler].parent {
            Some(outer) if own.is_empty() && matches!(hir.item(outer), Some(Item::Handler(_))) => {
                types.ty_table.handler_params(outer)
            }
            _ => own,
        };
        let cap_names = types
            .sigs
            .init_params(handler)
            .map_or(&[][..], |p| p.cap_names.as_slice());
        if params.is_empty() && cap_names.is_empty() {
            return (ty, Vec::new());
        }
        let sets = cap_names.len();
        let moved: Vec<Ty> = (0..params.len())
            .map(|i| Ty::Bound((sets + i) as u32))
            .collect();
        let names = cap_names
            .iter()
            .map(|name| TyParam::set(name.clone()))
            .chain(params.iter().cloned())
            .collect();
        return (emela_types::substitute_bound(&ty, &moved), names);
    }
    let params = crate::ide::hover::enclosing_def(program, span.module, span.range.start())
        .and_then(|def| types.sigs.get(def))
        .map(|sig| sig.scheme.params.clone())
        .unwrap_or_default();
    (ty, params)
}

/// The definition of a named callee, including capability operations and handler members opened
/// through a capability inside an init (`fs.Open(p)`).
pub(crate) fn callee_def(program: &TypedProgram, callee: ExprId) -> Option<DefId> {
    let types = &program.types;
    match &program.hir.exprs[callee].kind {
        ExprKind::Path(Res::Def(def)) => Some(*def),
        ExprKind::Field { .. } => types
            .ops
            .get(callee)
            .or_else(|| types.members.get(callee))
            .copied(),
        _ => None,
    }
}

/// An argument of a call, as far as it is written: its tokens, without trivia and newlines.
#[derive(Default)]
pub(crate) struct Arg<'a>(Vec<(SyntaxKind, &'a str)>);

impl<'a> Arg<'a> {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The label if the argument starts with `label:`.
    pub(crate) fn label(&self) -> Option<&'a str> {
        match self.0[..] {
            [(SyntaxKind::LOWER_NAME, name), (SyntaxKind::COLON, _), ..] => Some(name),
            _ => None,
        }
    }
}

/// The arguments in `text`, which starts after the callee of a call: split at the commas outside
/// nested brackets. `None` when the end of `text` is not inside the parentheses of the call.
/// `features` are those of the file: a comma in the text of markup divides no arguments.
fn open_args(text: &str, features: SyntaxFeatures) -> Option<Vec<Arg<'_>>> {
    use SyntaxKind as K;
    let mut tokens = emela_syntax::lex_with(text, features)
        .tokens
        .into_iter()
        .filter(|t| !t.kind.is_trivia() && !matches!(t.kind, K::NEWLINE | K::EOF));
    // A callee in parentheses (`(f)(x)`) ends before their `)`.
    if tokens.find(|t| t.kind != K::R_PAREN)?.kind != K::L_PAREN {
        return None;
    }
    let mut args = vec![Arg::default()];
    let mut depth = 0usize;
    for token in tokens {
        match token.kind {
            K::COMMA if depth == 0 => {
                args.push(Arg::default());
                continue;
            }
            K::L_PAREN | K::L_BRACK | K::L_BRACE | K::INTERP_START | K::MARKUP_HOLE_START => {
                depth += 1;
            }
            K::R_PAREN | K::R_BRACK | K::R_BRACE | K::INTERP_END | K::MARKUP_HOLE_END => {
                depth = depth.checked_sub(1)?;
            }
            _ => {}
        }
        let text = &text[std::ops::Range::<usize>::from(token.range)];
        args.last_mut()?.0.push((token.kind, text));
    }
    Some(args)
}

/// The argument under the cursor: if the argument being written starts with `label:`, the
/// parameter with that label (none if no such label); otherwise the number of commas outside
/// nested brackets.
fn active_param(
    args: &[Arg<'_>],
    labels: &[Option<smol_str::SmolStr>],
    count: usize,
) -> Option<usize> {
    let (current, before) = args.split_last()?;
    if !labels.is_empty()
        && let Some(name) = current.label()
    {
        return labels.iter().position(|l| l.as_deref() == Some(name));
    }
    (before.len() < count).then_some(before.len())
}
