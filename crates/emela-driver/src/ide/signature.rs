//! Call signatures (LSP `textDocument/signatureHelp`).
//!
//! Shows the callee type and labels of the innermost call containing the cursor. The active
//! argument is found by counting commas among the tokens before the cursor, so that strings and
//! comments do not count. A parameter that is filled from outside the parentheses is not shown:
//! the first one of a method (`x.f(a)`, `[type.rules]`), by its receiver, and of a call on the
//! right of a pipe (`x |> f(a)`, spec 6.7), by the left side.

use std::ops::Range;

use emela_resolve::hir::{
    BinaryOp, DefId, ExprId, ExprKind, LocalId, LocalKind, Program, Res, Stmt,
};
use emela_syntax::{SyntaxKind, Token};
use emela_types::{Ty, TyParam};
use line_index::TextSize;
use smol_str::SmolStr;

use crate::check::analysis::Analysis;
use crate::check::program::TypedProgram;
use crate::ide::hover::DisplayScope;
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
    let mut defaults = default_texts(program, analysis, call.callee, f.params.len());
    defaults.drain(..call.filled.min(defaults.len()));
    let labels = without_filled(call.filled, &mut f.params, labels);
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
        if let Some(Some(value)) = defaults.get(i) {
            label.push_str(&format!(" = {value}"));
        }
        ranges.push(start..label.len());
    }
    label.push_str(&format!(") -> {}", f.ret.display_with(cons, &params)));
    if !f.fails.is_empty() {
        label.push_str(&format!(" fails {}", f.fails.display_with(cons, &params)));
    }
    if !f.uses.is_empty() {
        label.push_str(&format!(" uses {}", f.uses.display_uses(cons, &params)));
    }
    let active = call.active_param(&labels, ranges.len());
    Some(SignatureInfo {
        label,
        params: ranges,
        documentation: callee_def(program, call.callee).and_then(|def| {
            crate::ide::documentation::Documentation::default().definition(program, analysis, def)
        }),
        active,
    })
}

/// The default value of each of the `count` parameters of the fn that `callee` names, as it is
/// written (Experimental `default-arguments`, `[lsp.completion]`). None in a module that does not
/// enable the feature, where a call passes every parameter (`[fn.args]`).
fn default_texts<'a>(
    program: &TypedProgram,
    analysis: &'a Analysis,
    callee: ExprId,
    count: usize,
) -> Vec<Option<&'a str>> {
    let mut texts = vec![None; count];
    let hir = &program.hir;
    let caller = hir.modules.get(hir.exprs[callee].span.module);
    if !caller.is_some_and(|m| m.sees_feature(emela_syntax::DEFAULT_ARGUMENTS)) {
        return texts;
    }
    let defaults = callee_def(program, callee).map(|def| program.hir.defaults_of(def));
    for default in defaults.into_iter().flatten() {
        let text = (analysis.files.get(default.span.module)).and_then(|&file| {
            analysis.sources[file]
                .text()
                .get(Range::<usize>::from(default.span.range))
        });
        if let (Some(slot), Some(text)) = (texts.get_mut(default.index), text) {
            *slot = Some(text);
        }
    }
    texts
}

/// A call whose parentheses contain the cursor. An update of a record (`User(age: 1, ..user)`) is a
/// call of its constructor (`[data.type]`).
pub(crate) struct CallAt<'a> {
    pub callee: ExprId,
    /// The arguments up to the cursor. The last one is the argument being written.
    pub args: Vec<Arg<'a>>,
    /// How many of the first parameters are filled from outside the parentheses: by the receiver of
    /// a method, then by the left side of a pipe.
    pub filled: usize,
}

impl CallAt<'_> {
    /// The parameter under the cursor: if the argument being written starts with `label:`, the
    /// one with that label, unless there is none or an argument before gives it; otherwise the
    /// number of commas before.
    fn active_param(&self, labels: &[Option<SmolStr>], count: usize) -> Option<usize> {
        let (current, before) = self.args.split_last()?;
        if current.is_base() {
            return None;
        }
        if !labels.is_empty()
            && let Some(name) = current.label()
        {
            let at = labels.iter().position(|l| l.as_deref() == Some(name))?;
            return (!self.is_given(at, name)).then_some(at);
        }
        (before.len() < count).then_some(before.len())
    }

    /// Whether this is the head of a loop expression (`loop go(i: 0)`), where a label is the name of
    /// a parameter that it declares (`[fn.loop]`).
    pub(crate) fn is_loop_head(&self, hir: &Program) -> bool {
        let callee = &hir.exprs[self.callee];
        matches!(callee.kind, ExprKind::Path(Res::Local(local))
            if hir.locals[local].span == callee.span)
    }

    /// Whether an argument before the one being written gives the parameter `at`, which has the
    /// label `label`: by its position or by the label.
    pub(crate) fn is_given(&self, at: usize, label: &str) -> bool {
        let before = self.args.split_last().map_or(&[][..], |(_, before)| before);
        before.iter().enumerate().any(|(i, arg)| match arg.label() {
            Some(name) => name == label,
            None => i == at && !arg.is_empty(),
        })
    }
}

/// The innermost call whose parentheses contain the cursor. An unclosed call ends with its last
/// token, and what comes after it up to the cursor, if it is only space, line breaks and comments,
/// is inside its parentheses too.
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
    let tokens: Vec<Token> = emela_syntax::lex_with(text.get(..usize::from(offset))?, features)
        .tokens
        .into_iter()
        .filter(|t| !t.kind.is_trivia() && !matches!(t.kind, SyntaxKind::NEWLINE | SyntaxKind::EOF))
        .collect();
    let last = tokens.last()?.range.end();
    let mut calls: Vec<_> = hir
        .exprs
        .iter()
        .filter(|(_, e)| e.span.module == module && e.span.range.contains_inclusive(last))
        .filter_map(|(id, e)| match &e.kind {
            ExprKind::Call { callee, .. } => Some((e.span.range, id, *callee)),
            ExprKind::Update { ctor, .. } => Some((e.span.range, id, *ctor)),
            _ => None,
        })
        .collect();
    calls.sort_by_key(|(range, ..)| range.len());
    calls.into_iter().find_map(|(_, call, callee)| {
        let end = hir.exprs[callee].span.range.end();
        let start = tokens.partition_point(|t| t.range.start() < end);
        Some(CallAt {
            callee,
            args: open_args(text, &tokens[start..])?,
            filled: usize::from(program.types.methods.get(callee).is_some())
                + usize::from(is_piped(program, call)),
        })
    })
}

fn is_piped(program: &TypedProgram, call: ExprId) -> bool {
    program.hir.exprs.iter().any(
        |(_, e)| matches!(e.kind, ExprKind::Binary { op: BinaryOp::Pipe, rhs, .. } if rhs == call),
    )
}

/// Drops the first `filled` parameters, which are filled from outside the parentheses
/// ([`CallAt::filled`]), from the parameter types and labels. The type checker puts the receiver
/// and the left side of a pipe before the positional arguments, so they fill the first parameters
/// however named arguments are written (spec 6.2, 6.7). Returns the remaining labels; callees
/// without labels (function values) stay empty.
pub(crate) fn without_filled<T>(
    filled: usize,
    params: &mut Vec<T>,
    mut labels: Vec<Option<SmolStr>>,
) -> Vec<Option<SmolStr>> {
    params.drain(..filled.min(params.len()));
    labels.drain(..filled.min(labels.len()));
    labels
}

/// The callee's name, type, type parameters and labels. Looks at handler members opened through
/// a capability, definitions (functions, constructors, methods), effect operations, then the type
/// of any other expression.
pub(crate) type Callee = (String, Ty, Vec<TyParam>, Vec<Option<SmolStr>>);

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
    let (name, labels) = match &hir.exprs[callee].kind {
        ExprKind::Path(Res::Local(local)) => (
            hir.locals[*local].name.to_string(),
            local_labels(hir, *local),
        ),
        _ => ("fn".to_owned(), Vec::new()),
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
    Some((name, ty, params, labels))
}

/// The labels of a call of `local` by its name: the parameter names of a local fn or of a loop
/// expression. None for any other local, whose value has no parameter names (`[fn.args]`).
fn local_labels(hir: &Program, local: LocalId) -> Vec<Option<SmolStr>> {
    if !matches!(hir.locals[local].kind, LocalKind::LocalFn | LocalKind::Loop) {
        return Vec::new();
    }
    let blocks = hir.exprs.iter().filter_map(|(_, e)| match &e.kind {
        ExprKind::Block(block) => Some(block),
        _ => None,
    });
    blocks
        .flat_map(|block| &block.stmts)
        .find_map(|stmt| match stmt {
            Stmt::LocalFn(f) if f.local == local => Some(&f.sig.params),
            _ => None,
        })
        .into_iter()
        .flatten()
        .map(|param| Some(hir.locals[param.local].name.clone()))
        .collect()
}

/// The type `ty` of the expression `expr`, and the names of its `Bound(i)`, as hover names them
/// (`[lsp.hover]`).
fn display_scope(program: &TypedProgram, expr: ExprId, ty: Ty) -> (Ty, Vec<TyParam>) {
    let span = program.hir.exprs[expr].span;
    let scope = DisplayScope::at(program, span.module, span.range.start());
    (scope.shift_ty(&ty), scope.params)
}

/// The definition of a named callee, including methods (`x.f(a)`), capability operations and
/// handler members opened through a capability inside an init (`fs.Open(p)`).
pub(crate) fn callee_def(program: &TypedProgram, callee: ExprId) -> Option<DefId> {
    let types = &program.types;
    match &program.hir.exprs[callee].kind {
        ExprKind::Path(Res::Def(def)) => Some(*def),
        ExprKind::Field { .. } => types
            .ops
            .get(callee)
            .or_else(|| types.members.get(callee))
            .or_else(|| types.methods.get(callee))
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

    /// Whether this is not an argument but the base of an update (`..user`).
    fn is_base(&self) -> bool {
        matches!(self.0[..], [(SyntaxKind::DOT2, _), ..])
    }
}

/// The arguments in `tokens` (of `text`), which come after the callee of a call: split at the
/// commas outside nested brackets and outside the parameters of a lambda (`|a, b|`). `None` when
/// the end of `tokens` is not inside the parentheses of the call.
fn open_args<'a>(text: &'a str, tokens: &[Token]) -> Option<Vec<Arg<'a>>> {
    use SyntaxKind as K;
    let mut tokens = tokens.iter();
    // A callee in parentheses (`(f)(x)`) ends before their `)`.
    if tokens.find(|t| t.kind != K::R_PAREN)?.kind != K::L_PAREN {
        return None;
    }
    let mut args = vec![Arg::default()];
    let mut depth = 0usize;
    // Outside nested brackets, an argument has `|` only around the parameters of a lambda: a set
    // of errors in the type of a parameter is written in parentheses (`[grammar.expr]`).
    let mut in_params = false;
    for token in tokens {
        match token.kind {
            K::COMMA if depth == 0 && !in_params => {
                args.push(Arg::default());
                continue;
            }
            K::PIPE if depth == 0 => in_params = !in_params,
            K::L_PAREN | K::L_BRACK | K::L_BRACE | K::INTERP_START | K::MARKUP_HOLE_START => {
                depth += 1;
            }
            K::R_PAREN | K::R_BRACK | K::R_BRACE | K::INTERP_END | K::MARKUP_HOLE_END => {
                depth = depth.checked_sub(1)?;
            }
            _ => {}
        }
        let text = &text[Range::<usize>::from(token.range)];
        args.last_mut()?.0.push((token.kind, text));
    }
    Some(args)
}
