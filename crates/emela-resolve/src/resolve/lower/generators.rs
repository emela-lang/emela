//! `yield`, `for` and `break` (Experimental `generator`, `[fn.for]`, `[api.std.generator]`): each is
//! lowered to what it means in terms of `Std.Generator`, so type inference and the passes after
//! it have no rules of their own for them.
//!
//! ```text
//! yield x                ⇒ Yield.yield_(x)
//! for p <- e { body }    ⇒ with g = Generator(|_: ()| e) {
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
//! run, and the generator is closed. No other escape can catch it, since an escape names the
//! errors it catches. `p` is bound by a binding, so a pattern that can fail to match is reported as
//! it is in a binding.

use emela_syntax::SyntaxNode;
use rowan::TextRange;
use smol_str::SmolStr;

use super::Lower;
use crate::diagnostic::DiagnosticKind;
use crate::hir::*;
use crate::module_name::ModuleName;
use crate::resolve::Ns;

/// What `break` finds around it ([`Lower::fors`]).
pub(super) enum ForScope {
    /// The body of a `for`, and whether a `break` leaves it.
    Body { breaks: bool },
    /// The body of an anonymous function or a local fn, or the right side of `<-`, which is the
    /// body of a generator. A `break` in it does not reach the `for` outside.
    Function,
}

impl Lower<'_, '_> {
    /// Whether the module has the syntax of the experimental feature `generator`.
    pub(super) fn has_generators(&self) -> bool {
        self.r.is_core(self.module) || self.r.modules().has_feature(self.module, crate::GENERATOR)
    }

    /// Reports `word`, `yield` or `for`, in a module without the feature, and returns False. The
    /// expression then has no meaning, so that it causes no other diagnostic; its parts are still
    /// resolved.
    fn check_generators(&mut self, node: &SyntaxNode, word: &'static str) -> bool {
        let enabled = self.has_generators();
        if !enabled && let Some(token) = node.first_token() {
            self.error(
                token.text_range(),
                DiagnosticKind::DisabledGenerator { word },
            );
        }
        enabled
    }

    /// The definition `name` of `Std.Generator`. `None` without the bundled sources.
    fn generator_def(&self, ns: Ns, name: &str) -> Option<DefId> {
        let module = self
            .r
            .modules()
            .lookup(&ModuleName::new([crate::STD, "Generator"]))?;
        self.r.scope_entry(module, ns, name).map(|e| e.target)
    }

    /// `List.each(xs)`, which yields the elements of `xs`. The function of the same name with a
    /// callback, `List.each(xs, f)`, stays, and a module cannot have two functions of one name, so
    /// a call with one positional argument means the `each` of `Std.Seq`.
    pub(super) fn list_each(&mut self, call: ExprKind) -> ExprKind {
        let ExprKind::Call { callee, args } = call else {
            return call;
        };
        let is_each = |cx: &Self| {
            let list = cx.r.modules().lookup(&ModuleName::new(["List"]))?;
            let each = cx.r.scope_entry(list, Ns::Value, "each")?.target;
            let expr = cx.r.expr(callee);
            (expr.kind == ExprKind::Path(Res::Def(each))).then_some(expr.span.range)
        };
        if let [Arg { label: None, .. }] = args.as_slice()
            && self.has_generators()
            && let Some(range) = is_each(self)
            && let Some(each) = self.seq_each()
        {
            let callee = self.alloc_expr(ExprKind::Path(Res::Def(each)), range);
            return ExprKind::Call { callee, args };
        }
        ExprKind::Call { callee, args }
    }

    fn seq_each(&self) -> Option<DefId> {
        let module = self
            .r
            .modules()
            .lookup(&ModuleName::new([crate::STD, "Seq"]))?;
        self.r
            .scope_entry(module, Ns::Value, "each")
            .map(|e| e.target)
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

    pub(super) fn yield_expr(&mut self, node: &SyntaxNode, value: ExprId) -> ExprId {
        let range = node.text_range();
        if !self.check_generators(node, "yield") {
            return self.alloc_expr(ExprKind::Missing, range);
        }
        let word = node.first_token().map_or(range, |t| t.text_range());
        let Some(effect) = self.generator_def(Ns::Type, "Yield") else {
            return self.alloc_expr(ExprKind::Missing, range);
        };
        let effect = ExprKind::Use {
            effect: Res::Def(effect),
            args: Vec::new(),
        };
        let base = self.alloc_expr(effect, word);
        self.r.set_alias_use(base, None);
        let op = self.op_expr(base, "yield_", word);
        self.call_expr(op, vec![value], range)
    }

    /// `break`, written as the name `break` until 0.30 (`[kw.future]`).
    pub(super) fn break_expr(&mut self, range: TextRange) -> ExprId {
        let target = self.fors.last_mut();
        let Some(ForScope::Body { breaks }) = target else {
            let in_function = self.fors.iter().any(|f| matches!(f, ForScope::Body { .. }));
            self.error(range, DiagnosticKind::BreakOutsideFor { in_function });
            return self.alloc_expr(ExprKind::Missing, range);
        };
        *breaks = true;
        let Some(ctor) = self.generator_def(Ns::Ctor, "Break") else {
            return self.alloc_expr(ExprKind::Missing, range);
        };
        let error = self.alloc_expr(ExprKind::Path(Res::Def(ctor)), range);
        self.alloc_expr(ExprKind::Fail(error), range)
    }

    /// `for pattern <- e { body }`. `seq` and `body` are the two expressions of the node.
    pub(super) fn for_expr(
        &mut self,
        node: &SyntaxNode,
        pat: Option<SyntaxNode>,
        seq: Option<SyntaxNode>,
        body: Option<SyntaxNode>,
    ) -> ExprId {
        let enabled = self.check_generators(node, "for");
        let range = node.text_range();
        let seq_range = seq.as_ref().map_or(range, SyntaxNode::text_range);
        // `|_: ()| e`: another region, as for the body of any anonymous function.
        let region = self.enter_region();
        let seq = self.in_function(|cx| cx.child_or_missing(seq, range));
        self.region = region;
        let unit = self.alloc_type(TypeKind::Unit, seq_range);
        let input = self.alloc_local("_".into(), LocalKind::PatParam, seq_range);
        let generator = self.alloc_expr(
            ExprKind::Lambda {
                params: vec![Param {
                    local: input,
                    ty: Some(unit),
                    borrowed: None,
                }],
                body: seq,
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

        if !enabled {
            return self.alloc_expr(ExprKind::Missing, range);
        }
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
        let g = self.alloc_local("_".into(), LocalKind::PatParam, word);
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

        let x = self.alloc_local("_".into(), LocalKind::PatParam, seq_range);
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
            by_cap: None,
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
