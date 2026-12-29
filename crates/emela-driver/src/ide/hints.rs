//! Inlay hints (LSP `textDocument/inlayHint`).
//!
//! Shows types, E (error sets) and R (effect sets) that are not written in source, inline
//! (spec 9.3).

use emela_resolve::ModuleId;
use emela_resolve::hir::{
    BinaryOp, Block, DefKind, Expr, ExprId, ExprKind, FnSig, Item, LocalId, LocalKind, PatKind,
    Program, Res, Stmt,
};
use emela_syntax::ast::{self, AstNode};
use emela_syntax::{SyntaxKind, SyntaxNode};
use emela_types::{FnTy, Row, Ty, TyParam};
use line_index::{TextRange, TextSize};

use crate::check::analysis::Analysis;
use crate::check::program::TypedProgram;
use crate::ide::hover::DisplayScope;
use crate::source::FileId;

/// Shows `label` after `offset`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlayHint {
    pub offset: TextSize,
    pub label: String,
    pub kind: HintKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HintKind {
    /// Types of bindings and parameters (`: Int`).
    Type,
    /// E and R of calls (`fails NotFound uses { Logger }`).
    Effect,
    /// Omitted annotations of fns (`-> Int fails NotFound`).
    Signature,
}

/// Hints within `range` of `file`, in position order.
pub(crate) fn inlay_hints(
    program: &TypedProgram,
    analysis: &Analysis,
    file: FileId,
    range: TextRange,
) -> Vec<InlayHint> {
    let Some(module) = analysis
        .files
        .iter()
        .find(|(_, f)| **f == file)
        .map(|(m, _)| m)
    else {
        return Vec::new();
    };
    let mut cx = Hints {
        program,
        module,
        hints: Vec::new(),
    };
    cx.signatures(analysis.sources[file].path(), analysis.sources[file].text());
    cx.bodies();
    cx.item_type_args();
    let mut hints = cx.hints;
    hints.retain(|h| range.contains_inclusive(h.offset));
    hints.sort_by_key(|h| h.offset);
    hints
}

struct Hints<'a> {
    program: &'a TypedProgram,
    module: ModuleId,
    hints: Vec<InlayHint>,
}

impl Hints<'_> {
    /// Omitted annotations of top-level fns and local fns ([`Self::signature`]). Hidden sets are
    /// shown as is (as in hover).
    fn signatures(&mut self, path: &std::path::Path, text: &str) {
        let hir = &self.program.hir;
        let types = &self.program.types;
        let tree = emela_syntax::parse_file(path, text).tree();
        for item in tree.items() {
            let ast::Item::Fn(f) = item else { continue };
            if f.body().is_none() {
                continue;
            }
            let Some(name) = f.name() else { continue };
            let Some(def) = hir.defs.iter().find_map(|(def, data)| {
                (data.kind == DefKind::Fn
                    && data
                        .span
                        .is_some_and(|s| s.module == self.module && s.range == name.text_range()))
                .then_some(def)
            }) else {
                continue;
            };
            let (Some(Item::Fn(item)), Some(sig)) = (hir.item(def), types.sigs.get(def)) else {
                continue;
            };
            let Ty::Fn(fn_ty) = &sig.scheme.ty else {
                continue;
            };
            let params = sig.scheme.params.clone();
            self.signature(f.syntax(), &item.sig, fn_ty, &params);
        }
        self.local_fn_signatures(&tree);
    }

    /// Omitted annotations of local fns (`[fn.local]`), as for top-level fns. Their types use the
    /// type parameters of the enclosing definition.
    fn local_fn_signatures(&mut self, tree: &ast::SourceFile) {
        let hir = &self.program.hir;
        let types = &self.program.types;
        let mut sigs: Vec<(TextRange, &FnSig, LocalId)> = Vec::new();
        for (_, expr) in hir.exprs.iter() {
            if expr.span.module != self.module {
                continue;
            }
            if let ExprKind::Block(block) = &expr.kind {
                for stmt in &block.stmts {
                    if let Stmt::LocalFn(f) = stmt {
                        sigs.push((hir.locals[f.local].span.range, &f.sig, f.local));
                    }
                }
            }
        }
        for f in tree.syntax().descendants().filter_map(ast::LocalFn::cast) {
            let Some(name) = f.name() else { continue };
            let Some(&(_, sig, local)) = sigs.iter().find(|(r, _, _)| *r == name.text_range())
            else {
                continue;
            };
            let Some(Ty::Fn(fn_ty)) = types.locals.get(local) else {
                continue;
            };
            let scope = self.scope(name.text_range().start());
            let Ty::Fn(fn_ty) = scope.shift_ty(&Ty::Fn(fn_ty.clone())) else {
                continue;
            };
            self.signature(f.syntax(), sig, &fn_ty, &scope.params);
        }
    }

    /// `-> T fails E uses { R }` after the parameters of `node` (a FN_DECL or LOCAL_FN) if its
    /// return type is omitted (E and R only when not empty), or `uses { R }` if only the uses
    /// clause is omitted.
    fn signature(&mut self, node: &SyntaxNode, sig: &FnSig, fn_ty: &FnTy, params: &[TyParam]) {
        let cons = &self.program.types.ty_table.cons;
        let end_of = |kind: SyntaxKind| {
            node.children()
                .find(|n| n.kind() == kind)
                .map(|n| n.text_range().end())
        };
        let Some(after_params) = end_of(SyntaxKind::PARAM_LIST) else {
            return;
        };
        let uses = (sig.uses.is_none() && !fn_ty.uses.is_empty())
            .then(|| format!("uses {}", fn_ty.uses.display_uses(cons, params)));
        if sig.ret.is_none() {
            let mut label = format!("-> {}", fn_ty.ret.display_with(cons, params));
            if !fn_ty.fails.is_empty() {
                label.push_str(&format!(
                    " fails {}",
                    fn_ty.fails.display_with(cons, params)
                ));
            }
            if let Some(uses) = uses {
                label.push_str(&format!(" {uses}"));
            }
            self.push(after_params, label, HintKind::Signature);
        } else if let Some(uses) = uses {
            let at = end_of(SyntaxKind::FAILS_CLAUSE)
                .or_else(|| end_of(SyntaxKind::RET_TYPE))
                .unwrap_or(after_params);
            self.push(at, uses, HintKind::Signature);
        }
    }

    /// Inside bodies: types of unannotated bindings, lambda parameters, and parameters of handler
    /// operations and impl functions; and E and R of calls in statement position (statements,
    /// right-hand sides of bindings, block tails).
    fn bodies(&mut self) {
        let hir = &self.program.hir;
        let mut locals: Vec<LocalId> = Vec::new();
        let mut calls: Vec<ExprId> = Vec::new();
        for (_, expr) in hir.exprs.iter() {
            // The fns `@entry` makes have empty spans and no source to show hints in.
            if expr.span.module != self.module || expr.span.range.is_empty() {
                continue;
            }
            match &expr.kind {
                ExprKind::Block(block) => {
                    for stmt in &block.stmts {
                        match stmt {
                            Stmt::Let { pat, ty, value } => {
                                if ty.is_none()
                                    && let PatKind::Bind(local) = hir.pats[*pat].kind
                                {
                                    locals.push(local);
                                }
                                calls.push(*value);
                            }
                            // Its signature is shown by `local_fn_signatures`.
                            Stmt::LocalFn(_) => {}
                            Stmt::Expr(e) => calls.push(*e),
                        }
                    }
                    calls.extend(
                        block
                            .tail
                            .filter(|&tail| !is_made_tail(hir, expr, block, tail)),
                    );
                }
                ExprKind::Lambda { params, .. } => {
                    locals.extend(params.iter().filter(|p| p.ty.is_none()).map(|p| p.local));
                }
                _ => {}
            }
        }
        // Parameters of handler operations and impl functions may omit types (the declaration
        // determines them).
        for (_, item) in hir.items.iter() {
            let params = match item {
                Item::Handler(h) => h.ops.iter().flat_map(|op| &op.params).collect::<Vec<_>>(),
                Item::Impl(i) => i.fns.iter().flat_map(|f| &f.params).collect(),
                _ => continue,
            };
            locals.extend(
                params
                    .into_iter()
                    .filter(|p| {
                        // Those of an fn written `by e` are not written (`[trait.impl]`).
                        let span = hir.locals[p.local].span;
                        p.ty.is_none() && span.module == self.module && !span.range.is_empty()
                    })
                    .map(|p| p.local),
            );
        }
        for local in locals {
            self.local_type(local);
        }
        for expr in calls {
            self.call_effects(expr);
        }
    }

    /// Capability values (values of `use X`) and unknown types are not shown.
    fn local_type(&mut self, local: LocalId) {
        let data = &self.program.hir.locals[local];
        let Some(ty) = self.program.types.locals.get(local) else {
            return;
        };
        if !shows(ty) || data.is_made_by_for() {
            return;
        }
        let scope = DisplayScope::of_local(self.program, local);
        let ty = scope.shift_ty(&crate::ide::hover::shown_ty(&self.program.hir, ty));
        let label = format!(
            ": {}",
            ty.display_with(&self.program.types.ty_table.cons, &scope.params)
        );
        self.push(data.span.range.end(), label, HintKind::Type);
    }

    /// Calls including pipes. Nothing is shown if both are empty. A call with an effect alias as an
    /// argument is the body of a `with` (`[effect.use]`), whose E and R are shown.
    fn call_effects(&mut self, expr: ExprId) {
        let hir = &self.program.hir;
        let e = &hir.exprs[expr];
        let call = hir.aliased_call(expr).unwrap_or(expr);
        let is_call = matches!(
            hir.exprs[call].kind,
            ExprKind::Call { .. }
                | ExprKind::Binary {
                    op: BinaryOp::Pipe,
                    ..
                }
        );
        if !is_call {
            return;
        }
        let types = &self.program.types;
        let empty = Row::empty();
        let errors = types.errors.get(expr).unwrap_or(&empty);
        let effects = types.effects.get(expr).unwrap_or(&empty);
        let effects = crate::ide::hover::shown_row(hir, effects);
        if errors.is_empty() && effects.is_empty() {
            return;
        }
        let scope = self.scope(e.span.range.start());
        let cons = &types.ty_table.cons;
        let mut parts = Vec::new();
        if !errors.is_empty() {
            let errors = scope.shift_row(errors);
            parts.push(format!(
                "fails {}",
                errors.display_with(cons, &scope.params)
            ));
        }
        if !effects.is_empty() {
            let effects = scope.shift_row(&effects);
            parts.push(format!(
                "uses {}",
                effects.display_uses(cons, &scope.params)
            ));
        }
        self.push(e.span.range.end(), parts.join(" "), HintKind::Effect);
    }

    /// The type arguments of a handler with type parameters at an item of a `with`, of a layer or
    /// on the right of `by`, when they are not written (`[UserId, User]` after `InMemoryRepo`,
    /// `[lsp.inlay-hint]`). Not shown when they contain undetermined or broken types; those
    /// generalized into the enclosing definition are its type parameters.
    fn item_type_args(&mut self) {
        let types = &self.program.types;
        for item in crate::ide::hover::item_args_in(self.program, self.module) {
            if item.written {
                continue;
            }
            let args = crate::ide::hover::generalized_args(self.program, item.owner, &item.args);
            if !args.iter().all(determined) {
                continue;
            }
            let scope = self.scope(item.range.start());
            let shown: Vec<String> = args
                .iter()
                .map(|t| scope.shift_ty(t))
                .map(|t| {
                    t.display_with(&types.ty_table.cons, &scope.params)
                        .to_string()
                })
                .collect();
            self.push(
                item.range.end(),
                format!("[{}]", shown.join(", ")),
                HintKind::Type,
            );
        }
    }

    /// The names of the type parameters in the types of the bodies at `offset`.
    fn scope(&self, offset: TextSize) -> DisplayScope {
        DisplayScope::at(self.program, self.module, offset)
    }

    fn push(&mut self, offset: TextSize, label: String, kind: HintKind) {
        self.hints.push(InlayHint {
            offset,
            label,
            kind,
        });
    }
}

/// Whether the tail of `block`, whose expression is `expr`, is not in statement position as
/// written.
fn is_made_tail(hir: &Program, expr: &Expr, block: &Block, tail: ExprId) -> bool {
    match block.stmts.as_slice() {
        // The call that starts a loop expression (`[fn.loop]`).
        [Stmt::LocalFn(f)] => hir.locals[f.local].kind == LocalKind::Loop,
        [Stmt::Let { value, .. }, ..] => {
            let ExprKind::Path(Res::Local(value)) = hir.exprs[*value].kind else {
                return false;
            };
            match hir.locals[value].kind {
                // The next round of a `for`.
                LocalKind::ForSource => true,
                // The pattern of a parameter is bound at the head of the body. Around a body that
                // is not a block (`|(a, b)| f(a)`), a block is made with its span.
                LocalKind::PatParam => hir.exprs[tail].span == expr.span,
                _ => false,
            }
        }
        _ => false,
    }
}

/// No inference variable or broken type in `ty`.
fn determined(ty: &Ty) -> bool {
    match ty {
        Ty::Var(_) | Ty::Error => false,
        ty => {
            let mut ok = true;
            ty.for_each_child(|c| ok = ok && determined(c));
            ok
        }
    }
}

/// Capability values, inference variables and broken types are not shown.
fn shows(ty: &Ty) -> bool {
    match ty {
        Ty::Cap(..) | Ty::Var(_) | Ty::Error => false,
        Ty::Fn(f) => f.params.iter().all(shows) && shows(&f.ret),
        Ty::Tuple(tys) | Ty::Named(_, tys) => tys.iter().all(shows),
        Ty::List(t) => shows(t),
        // Sets passed as type arguments to named types (`Handler[E, R]`).
        Ty::Set(..) => true,
        Ty::Prim(_) | Ty::Never | Ty::Bound(_) => true,
    }
}
