//! Lints (`[diag]`): warnings about how a correct program is written. `emela lint` and the language
//! server report them, through [`crate::lint`]; `check`, `build`, `run` and `test` do not.

use emela_resolve::hir::{
    BinaryOp, Block, DefId, ExprId, ExprKind, HandlerKind, Item, LocalKind, Res, Stmt,
};
use emela_resolve::{ModuleId, NotTail};
use emela_types::Ty;
use line_index::TextRange;

use crate::check::analysis::Analysis;
use crate::check::program::TypedProgram;
use crate::diagnostic::code;
use crate::diagnostic::{Diagnostic, Span, why_not_tail};
use crate::ide::actions::visible;

/// The lints of the files that were read, in the order of the module table and of their positions,
/// but not of the dependencies, core and std. In single-file mode these are the file given and the
/// files it reaches through imports, whose warnings are reported as well.
pub(crate) fn lints(program: &TypedProgram, analysis: &Analysis) -> Vec<Diagnostic> {
    let mut lints = Vec::new();
    for (module, _) in analysis.files.iter() {
        if !analysis.is_bundled_or_dependency(module) {
            omitted_annotations(program, analysis, module, &mut lints);
        }
    }
    self_calls_not_guaranteed(program, analysis, &mut lints);
    // The sort is stable, and `ModuleId`s are in the order of the module table.
    lints.sort_by_key(|lint| (lint.module, lint.at.start()));
    lints.into_iter().map(|lint| lint.diagnostic).collect()
}

/// A lint with its place, by which the lints of all kinds are ordered.
struct Lint {
    module: ModuleId,
    at: TextRange,
    diagnostic: Diagnostic,
}

/// W3003 (`[module.pub-signature]`): a top-level `pub fn` with a body that omits its return type,
/// or its uses clause when the inferred R is not empty, and a `pub dyn handler`
/// ([`omitted_fails`]).
///
/// The message shows the clauses that are omitted. Hidden sets are left out of E and R, since no
/// clause can name them; in the return type they are shown.
fn omitted_annotations(
    program: &TypedProgram,
    analysis: &Analysis,
    module: ModuleId,
    lints: &mut Vec<Lint>,
) {
    let hir = &program.hir;
    let cons = &program.types.ty_table.cons;
    let (Some(items), Some(&file)) = (hir.modules.get(module), analysis.files.get(module)) else {
        return;
    };
    for &def in &items.items {
        let data = &hir.defs[def];
        if let Some(fails) = omitted_fails(program, def)
            && let Some(span) = data.span
        {
            lints.push(Lint {
                module,
                at: span.range,
                diagnostic: Diagnostic::warning(format!(
                    "public dyn handler `{}` omits `{fails}`",
                    data.name
                ))
                .with_code(code::OMITTED_ANNOTATIONS)
                .with_note(crate::diagnostic::DYN_HANDLER_NOTE)
                .with_span(Span::new(file, span.range)),
            });
        }
        let (Some(Item::Fn(item)), Some(span), Some(sig)) =
            (hir.item(def), data.span, program.types.sigs.get(def))
        else {
            continue;
        };
        let Ty::Fn(ty) = &sig.scheme.ty else {
            continue;
        };
        if !data.is_pub || item.body.is_none() {
            continue;
        }
        let params = &sig.scheme.params;
        let declared = item.sig.type_params.len() as u32;
        let mut omitted = Vec::new();
        if item.sig.ret.is_none() {
            omitted.push(format!("-> {}", ty.ret.display_with(cons, params)));
            let fails = visible(&ty.fails, declared);
            if !fails.is_empty() {
                omitted.push(format!("fails {}", fails.display_with(cons, params)));
            }
        }
        if item.sig.uses.is_none() {
            let uses = visible(&ty.uses, declared);
            if !uses.is_empty() {
                omitted.push(format!("uses {}", uses.display_uses(cons, params)));
            }
        }
        if omitted.is_empty() {
            continue;
        }
        lints.push(Lint {
            module,
            at: span.range,
            diagnostic: Diagnostic::warning(format!(
                "public function `{}` omits `{}`",
                data.name,
                omitted.join(" ")
            ))
            .with_code(code::OMITTED_ANNOTATIONS)
            .with_span(Span::new(file, span.range)),
        });
    }
}

/// The fails clause that the `pub dyn handler` `def` omits, when the E of its setup is not empty
/// (`[effect.dyn-handler]`).
pub(crate) fn omitted_fails(program: &TypedProgram, def: DefId) -> Option<String> {
    let hir = &program.hir;
    let Some(Item::Handler(item)) = hir.item(def) else {
        return None;
    };
    if !hir.defs[def].is_pub
        || item.init.is_none()
        || !matches!(item.kind, HandlerKind::Dyn { fails: None, .. })
    {
        return None;
    }
    let table = &program.types.ty_table;
    let params = table.con(def).map_or(&[][..], |c| &table.cons[c].params);
    let fails = visible(
        program.types.handler_fails.get(def)?,
        item.type_params.len() as u32,
    );
    (!fails.is_empty()).then(|| format!("fails {}", fails.display_with(&table.cons, params)))
}

/// W3102 (`[fn.loop]`): a call of a top-level fn or a local fn to itself that looks like a tail
/// call, but is inside the target of an `escape` or the body of a `with`.
///
/// The fns of impls and handlers are left out: a call there names the trait function or the
/// operation, not the fn itself. Loop expressions are left out too, since name resolution reports
/// such a call to their name as E3111.
fn self_calls_not_guaranteed(program: &TypedProgram, analysis: &Analysis, lints: &mut Vec<Lint>) {
    let hir = &program.hir;
    let linted = |module: ModuleId| !analysis.is_bundled_or_dependency(module);
    let top_level = analysis
        .files
        .iter()
        .filter(|&(module, _)| linted(module))
        .filter_map(|(module, _)| hir.modules.get(module))
        .flat_map(|items| &items.items)
        .filter_map(|&def| match hir.item(def) {
            Some(Item::Fn(item)) => Some((Res::Def(def), hir.defs[def].name.as_str(), item.body?)),
            _ => None,
        });
    let local = hir
        .exprs
        .iter()
        .filter(|(_, expr)| linted(expr.span.module))
        .filter_map(|(_, expr)| match &expr.kind {
            ExprKind::Block(block) => Some(&block.stmts),
            _ => None,
        })
        .flatten()
        .filter_map(|stmt| match stmt {
            Stmt::LocalFn(f) if hir.locals[f.local].kind == LocalKind::LocalFn => Some((
                Res::Local(f.local),
                hir.locals[f.local].name.as_str(),
                f.body,
            )),
            _ => None,
        });
    for (callee, name, body) in top_level.chain(local) {
        let mut calls = SelfCalls {
            program,
            callee,
            found: Vec::new(),
        };
        calls.expr(body, None);
        for (call, (reason, at)) in calls.found {
            let span = hir.exprs[call].span;
            let Some(&file) = analysis.files.get(span.module) else {
                continue;
            };
            let construct = match reason {
                NotTail::WithBody | NotTail::AliasArgument(_) => "with",
                _ => "escape",
            };
            lints.push(Lint {
                module: span.module,
                at: span.range,
                diagnostic: Diagnostic::warning(format!(
                    "self call to `{name}` is not guaranteed to run in constant stack space"
                ))
                .with_code(code::SELF_CALL_NOT_GUARANTEED)
                .with_span(Span::new(file, span.range))
                .with_label(Span::new(file, at), why_not_tail(&reason))
                .with_help(format!(
                    "write the `{construct}` outside the recursion, or bind the result of the \
                     call to a name if the recursion is not meant as a loop"
                )),
            });
        }
    }
}

/// Finds the calls of a fn to itself that look like tail calls and are not (`[fn.loop]`).
struct SelfCalls<'a> {
    program: &'a TypedProgram,
    /// The fn.
    callee: Res,
    /// The calls, each with the innermost `escape` or `with` around it. For the `with` of an
    /// effect alias written as an argument, the range is that of the argument.
    found: Vec<(ExprId, (NotTail, TextRange))>,
}

impl SelfCalls<'_> {
    /// Whether `expr`, the callee of a call, is the fn: its name, or the method of a method call
    /// that is found to be the fn (`[type.rules]`).
    fn is_callee(&self, expr: ExprId) -> bool {
        match self.program.hir.exprs[expr].kind {
            ExprKind::Path(res) => res == self.callee,
            ExprKind::Field { .. } => {
                (self.program.types.methods.get(expr)).is_some_and(|&f| Res::Def(f) == self.callee)
            }
            _ => false,
        }
    }

    /// Visits `expr`, whose value is that of the body of the fn as it is. `around` is the innermost
    /// `escape` or `with` that has it in its target or body; without one, `expr` is in tail
    /// position.
    fn expr(&mut self, expr: ExprId, around: Option<(NotTail, TextRange)>) {
        let e = &self.program.hir.exprs[expr];
        let range = e.span.range;
        match &e.kind {
            ExprKind::Call { callee, .. } => {
                if let Some(around) = around
                    && self.is_callee(*callee)
                {
                    self.found.push((expr, around));
                }
            }
            // `x |> f` and `x |> f(a)` are calls of f (`[fn.pipe]`).
            ExprKind::Binary {
                op: BinaryOp::Pipe,
                rhs,
                ..
            } => {
                if let ExprKind::Call { .. } = self.program.hir.exprs[*rhs].kind {
                    self.expr(*rhs, around);
                } else if let Some(around) = around
                    && self.is_callee(*rhs)
                {
                    self.found.push((expr, around));
                }
            }
            ExprKind::Binary {
                op: BinaryOp::And | BinaryOp::Or,
                rhs,
                ..
            } => self.expr(*rhs, around),
            ExprKind::Block(Block {
                tail: Some(tail), ..
            }) => self.expr(*tail, around),
            ExprKind::If {
                then_branch,
                else_branch,
                ..
            } => {
                self.expr(*then_branch, around.clone());
                if let Some(else_branch) = else_branch {
                    self.expr(*else_branch, around);
                }
            }
            ExprKind::Match { arms, .. } => {
                for arm in arms {
                    self.expr(arm.body, around.clone());
                }
            }
            ExprKind::Escape { expr: target, arms } => {
                self.expr(*target, Some((NotTail::EscapeTarget, range)));
                for arm in arms {
                    self.expr(arm.body, around.clone());
                }
            }
            // A call that takes an effect alias as an argument is in the body of a `with`, which is
            // not written (`[effect.use]`): the label is at the argument.
            ExprKind::With { handlers, body } => {
                let around = match self.program.hir.alias_argument(handlers) {
                    Some((alias, item)) => (NotTail::AliasArgument(alias.into()), item.span.range),
                    None => (NotTail::WithBody, range),
                };
                self.expr(*body, Some(around));
            }
            // The value of any other expression is not that of an expression inside it. This
            // includes postfix `!`, which matches on the value of its operand, and postfix `?`,
            // whose value has another type than its operand.
            _ => {}
        }
    }
}
