//! `for` and `break` (`[fn.loop]`): each is lowered to what it means in terms of `Std.Generator`, so
//! the passes after name resolution do not see them. Type inference has one rule for the effect
//! `Yield`: E4016 (`body/errors.rs` of emela-types).
//!
//! ```text
//! for p <- e { body }    ⇒ with g = Generator(|out, _: ()| e(out)) {
//!                            loop for() {
//!                              g.next(()) match {
//!                                Yielded(x) -> { p = x; body; for() }
//!                                Done(_)    -> ()
//!                              }
//!                            }
//!                          }
//! break                  ⇒ fail Break
//! ```
//!
//! A `for` whose body has a `break` catches `Break` around the `with`. `Break` is an error that no
//! program can name, so leaving by it is leaving by a failure of the body: the releases on the way
//! run, and the generator is closed. `break` is not an error of the program (`[fn.loop]`), so an
//! arm `_` around it does not catch it: an escape with that arm and a `break` in its expression gets
//! the arm `Break -> fail Break` above it. `p` is bound by a binding, so a pattern that can fail to
//! match is reported as it is in a binding.

use emela_syntax::ast::{self, AstNode};
use emela_syntax::{EmelaLanguage, SyntaxKind, SyntaxNode};
use rowan::{GreenNodeData, Language, NodeOrToken, TextRange};
use smol_str::SmolStr;

use super::Lower;
use crate::diagnostic::DiagnosticKind;
use crate::hir::*;
use crate::module_name::ModuleName;
use crate::resolve::Ns;

/// What `break` finds around it ([`Lower::fors`]).
#[derive(Clone)]
pub(super) enum ForScope {
    /// The body of a `for`, and whether a `break` leaves it.
    Body { breaks: bool },
    /// The body of an anonymous function or a local fn, or the right side of `<-`, which is the
    /// body of a generator. A `break` in it does not reach the `for` outside.
    Function,
}

/// The module of the definitions that `for` and `break` are lowered to.
fn generator_module() -> ModuleName {
    ModuleName::new([crate::STD, "Generator"])
}

/// The bundled module that `file` uses without importing it, which [`crate::imports`] does not
/// list: `Std.Generator`, for a `for`. A program is resolved with it, or the `for` is lowered to a
/// missing expression.
pub fn implicit_import(file: &ast::SourceFile) -> Option<ModuleName> {
    // Every module read is searched, so this walks the green tree, without its positions.
    let for_expr = EmelaLanguage::kind_to_raw(SyntaxKind::FOR_EXPR);
    let root = file.syntax().green();
    let mut nodes: Vec<&GreenNodeData> = vec![&root];
    while let Some(node) = nodes.pop() {
        if node.kind() == for_expr {
            return Some(generator_module());
        }
        nodes.extend(node.children().filter_map(NodeOrToken::into_node));
    }
    None
}

impl Lower<'_, '_> {
    /// The definition `name` of `Std.Generator`. `None` without the bundled sources.
    fn generator_def(&self, ns: Ns, name: &str) -> Option<DefId> {
        let module = self.r.modules().lookup(&generator_module())?;
        self.r.scope_entry(module, ns, name).map(|e| e.target)
    }

    /// Runs `lower` where a `break` does not reach the `for` outside.
    pub(super) fn in_function<T>(&mut self, lower: impl FnOnce(&mut Self) -> T) -> T {
        self.fors.push(ForScope::Function);
        let out = lower(self);
        self.fors.pop();
        out
    }

    fn call_expr(&mut self, callee: ExprId, args: Vec<ExprId>, range: TextRange) -> ExprId {
        let args = args
            .into_iter()
            .map(|value| Arg {
                label: None,
                value,
                punned: false,
            })
            .collect();
        self.alloc_expr(ExprKind::Call { callee, args }, range)
    }

    fn op_expr(&mut self, base: ExprId, name: &str, range: TextRange) -> ExprId {
        let name = Label {
            name: name.into(),
            span: self.span(range),
        };
        self.alloc_expr(ExprKind::Field { base, name }, range)
    }

    /// `break`.
    pub(super) fn break_expr(&mut self, range: TextRange) -> ExprId {
        let target = self.fors.last_mut();
        let Some(ForScope::Body { breaks }) = target else {
            let in_function = self.fors.iter().any(|f| matches!(f, ForScope::Body { .. }));
            self.error(range, DiagnosticKind::BreakOutsideFor { in_function });
            return self.alloc_expr(ExprKind::Missing, range);
        };
        *breaks = true;
        self.fail_break(range)
    }

    fn fail_break(&mut self, range: TextRange) -> ExprId {
        let Some(ctor) = self.generator_def(Ns::Ctor, "Break") else {
            return self.alloc_expr(ExprKind::Missing, range);
        };
        let error = self.alloc_expr(ExprKind::Path(Res::Def(ctor)), range);
        self.alloc_expr(ExprKind::Fail(error), range)
    }

    /// Runs `lower`, and returns whether a `break` in what it lowered leaves the innermost `for`.
    pub(super) fn with_breaks<T>(&mut self, lower: impl FnOnce(&mut Self) -> T) -> (T, bool) {
        let outer = match self.fors.last_mut() {
            Some(ForScope::Body { breaks }) => std::mem::take(breaks),
            _ => false,
        };
        let out = lower(self);
        let Some(ForScope::Body { breaks }) = self.fors.last_mut() else {
            return (out, false);
        };
        let inner = *breaks;
        *breaks |= outer;
        (out, inner)
    }

    /// Adds `Break -> fail Break` above the arm `_` of an escape around a `break`. `word` is the
    /// word `escape`.
    pub(super) fn pass_break(&mut self, arms: &mut Vec<Arm>, word: TextRange) {
        let wild = arms
            .iter()
            .position(|arm| matches!(self.r.pat(arm.pat).kind, PatKind::Wild));
        let (Some(at), Some(ctor)) = (wild, self.generator_def(Ns::Ctor, "Break")) else {
            return;
        };
        let pat = self.alloc_pat(
            PatKind::Ctor {
                res: Res::Def(ctor),
                args: None,
                rest: false,
            },
            word,
        );
        let body = self.fail_break(word);
        arms.insert(
            at,
            Arm {
                pat,
                guard: None,
                body,
            },
        );
    }

    /// `for pattern <- e { body }`. `seq` and `body` are the two expressions of the node.
    pub(super) fn for_expr(
        &mut self,
        node: &SyntaxNode,
        pat: Option<SyntaxNode>,
        seq: Option<SyntaxNode>,
        body: Option<SyntaxNode>,
    ) -> ExprId {
        let range = node.text_range();
        let seq_range = seq.as_ref().map_or(range, SyntaxNode::text_range);
        // `|_: ()| e`: another region, as for the body of any anonymous function.
        let region = self.enter_region();
        let seq = self.in_function(|cx| cx.child_or_missing(seq, range));
        self.region = region;
        let unit = self.alloc_type(TypeKind::Unit, seq_range);
        let input = self.alloc_local("_".into(), LocalKind::ForSource, seq_range);
        let input = Param {
            local: input,
            ty: Some(unit),
            borrowed: None,
        };
        // `for x <- |out| e`: the function itself, with the input added. Otherwise `|out, _| f(out)`.
        let written = match &self.r.expr(seq).kind {
            ExprKind::Lambda { params, body } if params.len() == 1 => Some((params.clone(), *body)),
            _ => None,
        };
        let (mut params, body_) = written.unwrap_or_else(|| {
            let out = self.alloc_local("out".into(), LocalKind::ForSource, seq_range);
            let arg = self.alloc_expr(ExprKind::Path(Res::Local(out)), seq_range);
            let call = self.call_expr(seq, vec![arg], seq_range);
            let out = Param {
                local: out,
                ty: None,
                borrowed: None,
            };
            (vec![out], call)
        });
        params.push(input);
        let generator = self.alloc_expr(
            ExprKind::Lambda {
                params,
                body: body_,
            },
            seq_range,
        );

        let region = self.enter_region();
        self.push_scope();
        let mut binder = super::Binder::default();
        let pat = match pat {
            Some(p) => self.pat(&p, &mut binder),
            None => self.alloc_pat(PatKind::Missing, range),
        };
        self.bind_all(binder);
        self.fors.push(ForScope::Body { breaks: false });
        let body = self.child_or_missing(body, range);
        let breaks = matches!(self.fors.pop(), Some(ForScope::Body { breaks: true }));
        self.pop_scope();
        self.region = region;

        let defs = (
            self.generator_def(Ns::Type, "Generator"),
            self.generator_def(Ns::Ctor, "Yielded"),
            self.generator_def(Ns::Ctor, "Done"),
            self.generator_def(Ns::Ctor, "Break"),
        );
        let (Some(effect), Some(yielded), Some(done), Some(break_)) = defs else {
            return self.alloc_expr(ExprKind::Missing, range);
        };
        let Some(handler) = self.r.twin_handler(effect) else {
            return self.alloc_expr(ExprKind::Missing, range);
        };

        let word = node.first_token().map_or(range, |t| t.text_range());
        let g = self.alloc_local("_".into(), LocalKind::ForSource, word);
        let step = self.alloc_local(SmolStr::new("for"), LocalKind::Loop, word);
        let next = {
            let g = self.alloc_expr(ExprKind::Path(Res::Local(g)), seq_range);
            let next = self.op_expr(g, "next", seq_range);
            let unit = self.alloc_expr(ExprKind::Unit, seq_range);
            self.call_expr(next, vec![unit], seq_range)
        };
        let call_step = |cx: &mut Self| {
            let step = cx.alloc_expr(ExprKind::Path(Res::Local(step)), word);
            cx.call_expr(step, Vec::new(), word)
        };

        let x = self.alloc_local("_".into(), LocalKind::ForSource, seq_range);
        let bind_x = self.alloc_pat(PatKind::Bind(x), seq_range);
        let value = self.alloc_expr(ExprKind::Path(Res::Local(x)), seq_range);
        let again = call_step(self);
        let on_yield = Block {
            stmts: vec![
                Stmt::Let {
                    pat,
                    ty: None,
                    value,
                },
                Stmt::Expr(body),
            ],
            tail: Some(again),
        };
        let on_yield = self.alloc_expr(ExprKind::Block(on_yield), range);
        let wild = self.alloc_pat(PatKind::Wild, word);
        let on_done = self.alloc_expr(ExprKind::Unit, word);
        let step_pat = |cx: &mut Self, ctor: DefId, arg: PatId| {
            cx.alloc_pat(
                PatKind::Ctor {
                    res: Res::Def(ctor),
                    args: Some(vec![PatArg {
                        label: None,
                        pat: arg,
                    }]),
                    rest: false,
                },
                word,
            )
        };
        let arms = vec![
            Arm {
                pat: step_pat(self, yielded, bind_x),
                guard: None,
                body: on_yield,
            },
            Arm {
                pat: step_pat(self, done, wild),
                guard: None,
                body: on_done,
            },
        ];
        let step_body = self.alloc_expr(
            ExprKind::Match {
                scrutinee: next,
                arms,
            },
            range,
        );
        let start = call_step(self);
        let f = LocalFn {
            local: step,
            sig: FnSig {
                type_params: Vec::new(),
                params: Vec::new(),
                ret: None,
                fails: None,
                uses: None,
                is_suspend: false,
            },
            body: step_body,
            breaks,
            span: self.span(range),
        };
        let walk = self.alloc_expr(
            ExprKind::Block(Block {
                stmts: vec![Stmt::LocalFn(Box::new(f))],
                tail: Some(start),
            }),
            range,
        );
        let item = WithItem {
            res: Res::Def(handler),
            span: self.span(seq_range),
            bind: Some(g),
            label: None,
            cap: None,
            args: Some(SupplyArgs {
                args: vec![Arg {
                    label: None,
                    value: generator,
                    punned: false,
                }],
                span: self.span(seq_range),
            }),
            ty_args: Vec::new(),
            by: None,
            by_args: Vec::new(),
            by_init_args: None,
            by_label: None,
            by_value: None,
            by_cap: None,
            of_for: true,
            through_alias: None,
        };
        let with = self.alloc_expr(
            ExprKind::With {
                handlers: vec![item],
                body: walk,
            },
            range,
        );
        if !breaks {
            return with;
        }
        let pat = self.alloc_pat(
            PatKind::Ctor {
                res: Res::Def(break_),
                args: None,
                rest: false,
            },
            word,
        );
        let unit = self.alloc_expr(ExprKind::Unit, word);
        self.alloc_expr(
            ExprKind::Escape {
                expr: with,
                arms: vec![Arm {
                    pat,
                    guard: None,
                    body: unit,
                }],
            },
            range,
        )
    }

    fn child_or_missing(&mut self, node: Option<SyntaxNode>, range: TextRange) -> ExprId {
        match node {
            Some(n) => self.expr(&n),
            None => self.alloc_expr(ExprKind::Missing, range),
        }
    }
}
