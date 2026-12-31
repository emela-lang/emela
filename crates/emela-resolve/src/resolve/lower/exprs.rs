//! Expressions and patterns. They contain each other: a pattern may be written as an expression
//! (`x = Some(y)`), and expressions hold patterns in bindings, arms and parameters.

use emela_syntax::SyntaxKind::{self, *};
use emela_syntax::ast::{self, AstNode};
use emela_syntax::{SyntaxNode, SyntaxToken, has_pattern_shape};
use rowan::{TextRange, TextSize};
use smol_str::SmolStr;

use super::strings::string_text;
use super::{Binder, Lower, UseBind, UseExpr, UseForm, alias_name};
use crate::diagnostic::{DiagnosticKind, Expected, UseRewrite};
use crate::hir::*;
use crate::resolve::{Ns, child_token, token_name};
use crate::suggest::best_match;

impl Lower<'_, '_> {
    pub(super) fn opt_expr(&mut self, expr: Option<ast::Expr>, range: TextRange) -> ExprId {
        match expr {
            Some(e) => self.expr(e.syntax()),
            None => self.alloc_expr(ExprKind::Missing, range),
        }
    }

    /// `Missing` if absent.
    pub(super) fn child_expr(&mut self, node: &SyntaxNode, nth: usize) -> ExprId {
        match node.children().filter(|c| is_expr(c.kind())).nth(nth) {
            Some(c) => self.expr(&c),
            None => self.alloc_expr(ExprKind::Missing, node.text_range()),
        }
    }

    /// Reports postfix `op` (its token `kind`) in a module that does not enable the experimental
    /// feature `option-error-operators` (`[intro.experimental]`). The operator is still lowered,
    /// so that the rest is checked as if the feature were enabled.
    fn check_operator_enabled(&mut self, node: &SyntaxNode, kind: SyntaxKind, op: &'static str) {
        if self.r.is_core(self.module)
            || self
                .r
                .modules()
                .has_feature(self.module, crate::OPTION_ERROR_OPERATORS)
        {
            return;
        }
        if let Some(token) = child_token(node, kind) {
            self.error(token.text_range(), DiagnosticKind::DisabledOperator { op });
        }
    }

    /// The `T` of `e?T?` (`[error.escape]`), resolved as an error of a fails clause. A type
    /// parameter is not an error type there (E2106): which error it stands for is not known
    /// where the escape runs. `None` for `e?`.
    fn rejoin_error(&mut self, node: &SyntaxNode) -> Option<(Res, Span)> {
        let name = node
            .children()
            .find(|c| matches!(c.kind(), PATH | TYPE_VAR))?;
        let range = name.text_range();
        let count = self.r.diagnostic_count();
        let res = match name.kind() {
            PATH => match ast::Path::cast(name.clone()) {
                Some(path) => self.resolve_type_ns(&path, Expected::Error),
                None => Res::Err,
            },
            _ => self.type_var(&name),
        };
        // A name of another kind is reported as the name of `?T?`, which belongs to the
        // experimental feature.
        for d in self.r.diagnostics_since(count) {
            if let DiagnosticKind::WrongKind { name, found, .. } = &d.kind {
                d.kind = DiagnosticKind::RejoinNotError {
                    name: name.clone(),
                    found,
                };
            }
        }
        let res = match res {
            Res::Def(def) if self.r.def(def).kind == DefKind::TypeParam => {
                let text = name.text().to_string();
                self.error(
                    range,
                    DiagnosticKind::RejoinNotError {
                        name: text.into(),
                        found: DefKind::TypeParam.describe(),
                    },
                );
                Res::Err
            }
            res => res,
        };
        Some((res, self.span(range)))
    }

    pub(super) fn block(&mut self, block: &ast::BlockExpr) -> ExprId {
        self.expr(block.syntax())
    }

    /// The body of an fn of an impl or a handler, which starts with the bindings of its parameter
    /// patterns (`lets`, from [`Self::pattern_params`]): `fn f(p) body` is `fn f(t) { p = t; body }`
    /// (`[fn.decl]`).
    pub(super) fn fn_body(&mut self, block: &ast::BlockExpr, lets: Vec<Stmt>) -> ExprId {
        let body = self.block(block);
        if !lets.is_empty() {
            let rest = self.r.prepend_to_block(body, lets);
            debug_assert!(rest.is_none(), "the body of an fn is a block");
        }
        body
    }

    pub(super) fn expr(&mut self, node: &SyntaxNode) -> ExprId {
        let range = node.text_range();
        let kind = match node.kind() {
            LITERAL => match node.first_token() {
                Some(t) if t.kind() == INT => {
                    ExprKind::Lit(Literal::Int(t.text().replace('_', "").into()))
                }
                Some(t) if t.kind() == FLOAT => {
                    ExprKind::Lit(Literal::Float(t.text().replace('_', "").into()))
                }
                _ => ExprKind::Missing,
            },
            STRING => self.string(node),
            BREAK_EXPR => return self.break_expr(range),
            NAME_REF => {
                let receiver = std::mem::take(&mut self.alias_receiver);
                let res = self.name_ref(node);
                if let Res::Local(local) = res {
                    if let Some(id) = self.alias_use(local, range, receiver) {
                        return id;
                    }
                    self.note_use_bound(local, receiver);
                }
                ExprKind::Path(res)
            }
            PATH_EXPR => match node.children().find_map(ast::Path::cast) {
                Some(path) => {
                    self.member_label = None;
                    let res = self.ctor_path(&path, false);
                    if let Res::Def(def) = res {
                        self.handler_name_as_value(def, &path, range);
                    }
                    let id = self.alloc_expr(ExprKind::Path(res), range);
                    if let Some(label) = self.member_label.take() {
                        self.r.set_member_label(id, label);
                    }
                    return id;
                }
                None => ExprKind::Missing,
            },
            UNIT_EXPR => ExprKind::Unit,
            PAREN_EXPR => {
                return match node.children().find(|c| is_expr(c.kind())) {
                    Some(inner) => self.expr(&inner),
                    None => self.alloc_expr(ExprKind::Missing, range),
                };
            }
            TUPLE_EXPR => ExprKind::Tuple(
                node.children()
                    .filter(|c| is_expr(c.kind()))
                    .map(|c| self.expr(&c))
                    .collect(),
            ),
            LIST_EXPR => {
                let mut elems = Vec::new();
                let mut rest = None;
                for child in node.children() {
                    if child.kind() == REST_EXPR {
                        rest = child
                            .children()
                            .find(|c| is_expr(c.kind()))
                            .map(|c| self.expr(&c));
                    } else if is_expr(child.kind()) {
                        elems.push(self.expr(&child));
                    }
                }
                ExprKind::List { elems, rest }
            }
            CALL_EXPR => {
                let mut bound = Vec::new();
                let call = self.call(node, &mut bound);
                self.call_with(bound, call, range)
            }
            MARKUP_ELEMENT | MARKUP_FRAGMENT => return self.markup(node),
            FIELD_EXPR => self.field(node),
            PREFIX_EXPR => {
                let op = match node.first_token().map(|t| t.kind()) {
                    Some(BANG) => UnaryOp::Not,
                    _ => UnaryOp::Neg,
                };
                let operand = self.child_expr(node, 0);
                ExprKind::Unary { op, operand }
            }
            BIN_EXPR => {
                let mut bound = Vec::new();
                let kind = self.binary(node, &mut bound);
                self.call_with(bound, kind, range)
            }
            USE_EXPR => {
                let effect = match node.children().find_map(ast::Path::cast) {
                    Some(path) => self.resolve_type_ns(&path, Expected::Effect),
                    None => Res::Err,
                };
                let args = self.type_arg_list(node.children().find(|n| n.kind() == TYPE_ARG_LIST));
                let id = self.alloc_expr(ExprKind::Use { effect, args }, range);
                let effect = node
                    .text()
                    .to_string()
                    .trim_start_matches("use")
                    .trim()
                    .into();
                self.uses.push(UseExpr {
                    expr: id,
                    range,
                    effect,
                    form: UseForm::Value,
                });
                return id;
            }
            FAIL_EXPR => {
                // The `e` of `fail e` is an ordinary expression (a value of the error type); type
                // inference checks its type (spec 7.2).
                ExprKind::Fail(self.child_expr(node, 0))
            }
            ASSERT_EXPR => ExprKind::Assert(self.child_expr(node, 0)),
            FOR_EXPR => {
                let pat = node.children().find(|c| is_pat(c.kind()));
                let mut exprs = node.children().filter(|c| is_expr(c.kind()));
                let (seq, body) = (exprs.next(), exprs.next());
                return self.for_expr(node, pat, seq, body);
            }
            DIVERT_EXPR => {
                self.check_operator_enabled(node, BANG, "!");
                ExprKind::Divert(self.child_expr(node, 0))
            }
            REJOIN_EXPR => {
                self.check_operator_enabled(node, QUESTION, "?");
                let expr = self.child_expr(node, 0);
                let error = self.rejoin_error(node);
                ExprKind::Rejoin { expr, error }
            }
            BLOCK_EXPR => {
                self.push_scope();
                let block = self.block_body(node);
                self.pop_scope();
                ExprKind::Block(block)
            }
            IF_EXPR => {
                let mut children = node.children().filter(|c| is_expr(c.kind()));
                let cond = children.next();
                let then_branch = children.next();
                let else_branch = children.next();
                let cond = match cond {
                    Some(c) => self.expr(&c),
                    None => self.alloc_expr(ExprKind::Missing, range),
                };
                let then_branch = match then_branch {
                    Some(c) => self.expr(&c),
                    None => self.alloc_expr(ExprKind::Missing, range),
                };
                let else_branch = else_branch.map(|c| self.expr(&c));
                ExprKind::If {
                    cond,
                    then_branch,
                    else_branch,
                }
            }
            MATCH_EXPR => {
                let scrutinee = self.child_expr(node, 0);
                let arms = self.arms(node, false);
                ExprKind::Match { scrutinee, arms }
            }
            ESCAPE_EXPR => {
                let (expr, breaks) = self.with_breaks(|cx| cx.child_expr(node, 0));
                let mut arms = self.arms(node, true);
                if breaks {
                    let word = node
                        .children_with_tokens()
                        .find(|c| c.kind() == ESCAPE_KW)
                        .map_or(range, |t| t.text_range());
                    self.pass_break(&mut arms, word);
                }
                ExprKind::Escape { expr, arms }
            }
            WITH_EXPR => self.with(node, |cx| cx.child_expr(node, 0)),
            PROVIDE_EXPR => self.provide(node),
            LOOP_EXPR => {
                let lp = ast::LoopExpr::cast(node.clone()).expect("LOOP_EXPR");
                return self.loop_expr(&lp);
            }
            LAMBDA_EXPR => {
                self.push_scope();
                let (params, lets) = self.pattern_params(
                    node.children().find_map(ast::ParamList::cast),
                    LocalKind::LambdaParam,
                );
                let region = self.enter_region();
                let mut body = self.in_function(|cx| cx.child_expr(node, 0));
                self.region = region;
                self.pop_scope();
                // `|p| body` is `|t| { p = t; body }` (`[fn.decl]`). A body that is not a block
                // (`|(a, b)| a + b`) is put in one, spanning the body.
                if !lets.is_empty()
                    && let Some(lets) = self.r.prepend_to_block(body, lets)
                {
                    let range = self.r.expr(body).span.range;
                    let block = Block {
                        stmts: lets,
                        tail: Some(body),
                    };
                    body = self.alloc_expr(ExprKind::Block(block), range);
                }
                ExprKind::Lambda { params, body }
            }
            _ => ExprKind::Missing,
        };
        self.alloc_expr(kind, range)
    }

    fn block_body(&mut self, node: &SyntaxNode) -> Block {
        let children: Vec<SyntaxNode> = node
            .children()
            .filter(|c| {
                matches!(
                    c.kind(),
                    BINDING | LOCAL_FN | EFFECT_ALIAS | ENSURE_STMT | SCOPED_WITH
                ) || is_expr(c.kind())
            })
            .collect();
        let end = child_token(node, R_BRACE)
            .map_or(node.text_range().end(), |brace| brace.text_range().start());
        self.stmts(&children, end)
    }

    /// The statements of a block that ends at `end`, or those after an ensure statement or a
    /// `scoped with` in it.
    fn stmts(&mut self, children: &[SyntaxNode], end: TextSize) -> Block {
        let mut stmts = Vec::new();
        let mut tail = None;
        for (i, child) in children.iter().enumerate() {
            let last = i + 1 == children.len();
            if child.kind() == BINDING {
                stmts.push(self.binding(child));
            } else if let Some(alias) = ast::EffectAlias::cast(child.clone()) {
                self.effect_alias(&alias, end);
            } else if let Some(f) = ast::LocalFn::cast(child.clone()) {
                stmts.push(self.local_fn(&f));
            } else if let Some(ensure) = ast::EnsureStmt::cast(child.clone()) {
                tail = Some(self.ensure(&ensure, &children[i + 1..], end));
                break;
            } else if let Some(with) = ast::ScopedWith::cast(child.clone()) {
                tail = Some(self.scoped_with(&with, &children[i + 1..], end));
                break;
            } else {
                let e = self.expr(child);
                if last {
                    tail = Some(e);
                } else {
                    stmts.push(Stmt::Expr(e));
                }
            }
        }
        Block { stmts, tail }
    }

    /// A with whose items are children of `node`, and whose body `body` lowers.
    fn with(&mut self, node: &SyntaxNode, body: impl FnOnce(&mut Self) -> ExprId) -> ExprKind {
        let outer = self.item_names.len();
        self.item_names.extend(
            node.children()
                .filter(|c| c.kind() == WITH_BIND)
                .filter_map(|c| child_token(&c, LOWER_NAME))
                .map(|t| token_name(&t).0),
        );
        let items: Vec<(WithItem, Option<(SmolStr, TextRange)>)> =
            node.children().filter_map(|c| self.with_item(&c)).collect();
        self.item_names.truncate(outer);
        // A bound name (`src = Files.Open(path)`, `[effect.with]`) is in scope in the body only; the
        // arguments of the items are evaluated outside the `with`.
        self.push_scope();
        let mut binder = Binder::default();
        let handlers = items
            .into_iter()
            .map(|(mut item, bind)| {
                if let Some((name, range)) = bind {
                    item.bind = Some(self.bind(&mut binder, name, LocalKind::Binding, range));
                }
                item
            })
            .collect();
        self.bind_all(binder);
        let region = self.enter_region();
        let body = body(self);
        self.region = region;
        self.pop_scope();
        ExprKind::With { handlers, body }
    }

    /// A `scoped with` and `rest`, the statements after it in its block, which ends at `end`
    /// (`[fn.block]`): `with items { rest }`. As that of a with, the
    /// span of the expression has its body in it: the type checker tells by the spans whether a
    /// with is inside another expression. One without a rest is reported by syntax validation
    /// (E1117).
    fn scoped_with(
        &mut self,
        with: &ast::ScopedWith,
        rest: &[SyntaxNode],
        end: TextSize,
    ) -> ExprId {
        let stmt = with.syntax().text_range();
        let kind = self.with(with.syntax(), |cx| cx.rest_block(rest, stmt, end));
        let last = rest.last().map_or(stmt, |last| last.text_range());
        let expr = self.alloc_expr(kind, stmt.cover(last));
        self.r.set_scoped_with(expr, stmt);
        expr
    }

    /// An ensure statement and `rest`, the statements after it in its block, which ends at `end`
    /// (Experimental `ensure`, `[fn.ensure]`). `ensure c instead { b }` is `if c { rest } else {
    /// b }`, and `ensure P = v where g instead { b }` is `v match { P where g -> { rest }⏎ _ -> {
    /// b } }`. The span of the if or the match is the statement, which diagnostics point at, and
    /// not its rest. A part that is missing is reported by the parser, and an ensure statement
    /// without a rest by syntax validation (E1116).
    fn ensure(&mut self, ensure: &ast::EnsureStmt, rest: &[SyntaxNode], end: TextSize) -> ExprId {
        let stmt = ensure.syntax().text_range();
        let value = self.opt_expr(ensure.value(), stmt);
        if !ensure.is_pattern_form() {
            let instead = self.opt_expr(ensure.instead(), stmt);
            let then_branch = self.rest_block(rest, stmt, end);
            let kind = ExprKind::If {
                cond: value,
                then_branch,
                else_branch: Some(instead),
            };
            return self.alloc_expr(kind, stmt);
        }
        self.push_scope();
        let mut binder = Binder::default();
        let pat = match ensure.pattern() {
            Some(pattern) => self.expr_pat(pattern.syntax(), &mut binder),
            None => self.alloc_pat(PatKind::Missing, stmt),
        };
        self.keep_non_patterns(pat, &mut binder);
        for (_, local) in &binder.names {
            self.r.set_local_kind(*local, LocalKind::ArmBinding);
        }
        self.bind_all(binder);
        let guard = ensure.guard().map(|g| self.child_expr(&g, 0));
        // The names of the pattern are visible in the guard and in the rest, not in the instead
        // block written between them.
        let names = self.locals.pop().expect("the scope of the pattern");
        let instead = self.opt_expr(ensure.instead(), stmt);
        self.locals.push(names);
        let instead_range = ensure
            .instead_token()
            .map_or(TextRange::empty(stmt.end()), |t| {
                TextRange::new(t.text_range().start(), stmt.end())
            });
        let wild = self.alloc_pat(PatKind::Wild, instead_range);
        self.r.set_instead_pat(wild);
        let body = self.rest_block(rest, stmt, end);
        self.pop_scope();
        let arms = vec![
            Arm { pat, guard, body },
            Arm {
                pat: wild,
                guard: None,
                body: instead,
            },
        ];
        let kind = ExprKind::Match {
            scrutinee: value,
            arms,
        };
        self.alloc_expr(kind, stmt)
    }

    /// The block of the statements after the ensure statement or the `scoped with` at `stmt`, up to
    /// `end`. `Missing`, with the range where they would be, if there are none.
    fn rest_block(&mut self, rest: &[SyntaxNode], stmt: TextRange, end: TextSize) -> ExprId {
        let Some(first) = rest.first() else {
            return self.alloc_expr(ExprKind::Missing, TextRange::new(stmt.end(), end));
        };
        self.push_scope();
        let block = self.stmts(rest, end);
        self.pop_scope();
        let range = TextRange::new(first.text_range().start(), end);
        self.alloc_expr(ExprKind::Block(block), range)
    }

    /// `x <- E[args]` (`[effect.use]`). Binds x for the rest of the block, which ends at `end`. It
    /// adds no statement: each reference to x becomes its own `use E` ([`Program::alias_uses`]).
    fn effect_alias(&mut self, alias: &ast::EffectAlias, end: TextSize) {
        let node = alias.syntax();
        // A right side that is not an effect name is reported by syntax validation (E1113);
        // name resolution does not report it again.
        let effect = match alias.path() {
            Some(path) if !alias.is_malformed() => self.resolve_type_ns(&path, Expected::Effect),
            _ => Res::Err,
        };
        let list = node.children().find(|n| n.kind() == TYPE_ARG_LIST);
        let written: SmolStr = alias
            .path()
            .map(|p| p.syntax().text().to_string())
            .into_iter()
            .chain(list.as_ref().map(|l| l.text().to_string()))
            .collect();
        let args = self.type_arg_list(list);
        if let Some(path) = alias.path() {
            let span = self.span(path.syntax().text_range());
            self.r.add_effect_alias(EffectRef {
                res: effect,
                args: args.clone(),
                span,
            });
        }
        let Some(token) = alias.name() else {
            return;
        };
        let (name, range) = token_name(&token);
        let mut binder = Binder::default();
        let local = self.bind(&mut binder, name, LocalKind::EffectAlias, range);
        self.bind_all(binder);
        self.effect_aliases.insert(local, (effect, args, written));
        let scope = TextRange::new(node.text_range().end(), end);
        self.r.set_alias_scope(local, scope);
    }

    /// A reference to `local`, if it is an effect alias: its own `use E`, recorded in
    /// [`Program::alias_uses`]. Anywhere but the receiver of `x.op(...)` or `x.op` it is E4404;
    /// it is still lowered to `use E`, so that type checking goes on. An argument of a call is
    /// lowered by [`Self::alias_argument`] instead.
    fn alias_use(&mut self, local: LocalId, range: TextRange, receiver: bool) -> Option<ExprId> {
        let (effect, args, written) = self.effect_aliases.get(&local)?.clone();
        if !receiver {
            let name = self.r.local(local).name.clone();
            let effect = written;
            self.error(range, DiagnosticKind::EffectAliasAsValue { name, effect });
        }
        let id = self.alloc_expr(ExprKind::Use { effect, args }, range);
        self.r.set_alias_use(id, local);
        Some(id)
    }

    /// The effect alias that `name` refers to, if it does.
    fn alias_named(&self, name: &str) -> Option<LocalId> {
        self.lookup_local(name)
            .filter(|local| self.effect_aliases.contains_key(local))
    }

    /// The effect alias `local` written at `range` as an argument of a call (`[effect.use]`): the
    /// name bound by an item `h = E` of the `with` that [`Self::call_with`] puts around the call.
    /// `bound` has the items made for the call so far; the aliases of one effect, with the same
    /// type arguments, or of one label share an item, which has the name of the first of them.
    fn alias_argument(
        &mut self,
        local: LocalId,
        range: TextRange,
        bound: &mut Vec<WithItem>,
    ) -> Option<ExprId> {
        let (effect, args, _) = self.effect_aliases.get(&local)?.clone();
        // The right side of the alias is already reported.
        if effect == Res::Err {
            return self.alias_use(local, range, true);
        }
        let shared = bound
            .iter()
            .find(|item| item.res == effect && self.r.same_types(&item.ty_args, &args))
            .and_then(|item| item.bind);
        let h = shared.unwrap_or_else(|| {
            let name = self.r.local(local).name.clone();
            // The range is empty, since h is written nowhere.
            let h = self.alloc_local(
                name,
                LocalKind::AliasArgument,
                TextRange::empty(range.start()),
            );
            bound.push(WithItem {
                res: effect,
                bind: Some(h),
                ty_args: args,
                ..WithItem::unknown(self.span(range))
            });
            h
        });
        Some(self.alloc_expr(ExprKind::Path(Res::Local(h)), range))
    }

    /// The call `call` at `range`, in the body of a `with` of the items that its arguments made
    /// ([`Self::alias_argument`]): `f(a, x)` with an effect alias x of E is `with h = E { f(a, h)
    /// }` (`[effect.use]`). Both have the range of the call.
    fn call_with(&mut self, bound: Vec<WithItem>, call: ExprKind, range: TextRange) -> ExprKind {
        if bound.is_empty() {
            return call;
        }
        let body = self.alloc_expr(call, range);
        ExprKind::With {
            handlers: bound,
            body,
        }
    }

    /// An argument of a call, or the value piped into one. The name of an effect alias adds to the
    /// items `bound` of the call; in parentheses it is a value, as it is for the receiver of an
    /// operation.
    fn argument(&mut self, node: &SyntaxNode, bound: &mut Vec<WithItem>) -> ExprId {
        if node.kind() == NAME_REF
            && let Some(token) = node.first_token()
            && let Some(local) = self.alias_named(token.text())
        {
            self.name_ref(node);
            if let Some(id) = self.alias_argument(local, node.text_range(), bound) {
                return id;
            }
        }
        let id = self.expr(node);
        if node.kind() == USE_EXPR {
            self.set_use_form(id, UseForm::Argument);
        }
        id
    }

    /// Starts a new region ([`Lower::region`]) and returns the one to go back to.
    pub(super) fn enter_region(&mut self) -> u32 {
        self.regions += 1;
        std::mem::replace(&mut self.region, self.regions)
    }

    /// A reference to `local`: if it is bound to `use E`, whether it is still only a receiver in
    /// the region of its binding ([`UseBind`]).
    fn note_use_bound(&mut self, local: LocalId, receiver: bool) {
        let region = self.region;
        if let Some(bind) = self.use_binds.get_mut(&local)
            && (!receiver || bind.region != region)
        {
            bind.receiver_only = false;
        }
    }

    fn set_use_form(&mut self, expr: ExprId, form: UseForm) {
        if let Some(u) = self.uses.iter_mut().rev().find(|u| u.expr == expr) {
            u.form = form;
        }
    }

    /// E4410 for each `use E` written as an expression in the item (`[effect.use]`), with the
    /// replacement in the help: an effect alias where it means the same, and otherwise an effect
    /// alias or a named item that binds the capability (`with x = E`, `[effect.with]`). For an
    /// effect that only the host provides, type checking reports E4402 instead.
    pub(super) fn report_use_exprs(&mut self) {
        for u in std::mem::take(&mut self.uses) {
            if let ExprKind::Use {
                effect: Res::Def(effect),
                ..
            } = self.r.expr(u.expr).kind
                && self.r.host_provided(effect).is_some()
            {
                continue;
            }
            let rewrite = match &u.form {
                UseForm::InPlace { op } => UseRewrite::InPlace {
                    alias: alias_name(&u.effect),
                    op: op.clone(),
                },
                UseForm::Binding(local) if self.use_binds[local].receiver_only => {
                    UseRewrite::Binding {
                        alias: self.r.local(*local).name.clone(),
                    }
                }
                UseForm::Binding(local) | UseForm::Annotated(local) => UseRewrite::Named {
                    name: self.r.local(*local).name.clone(),
                },
                UseForm::Argument => UseRewrite::Argument,
                UseForm::Value => UseRewrite::Named {
                    name: SmolStr::new_static("x"),
                },
            };
            // Whether the effect has type parameters is known once every item is lowered
            // ([`Resolver::help_generic_effects`](crate::resolve::Resolver)).
            self.r.use_exprs.push((self.r.diagnostics.len(), u.expr));
            self.error(
                u.range,
                DiagnosticKind::UseExpression {
                    effect: u.effect,
                    rewrite,
                },
            );
        }
    }

    /// The handler member `member` opened through `local`, if it is an effect alias (E4404).
    fn member_through_alias(&mut self, local: LocalId, range: TextRange, member: &SmolStr) -> bool {
        let Some((effect, _, written)) = self.effect_aliases.get(&local) else {
            return false;
        };
        let written = written.clone();
        let effect = match effect {
            Res::Def(d) => self.r.def(*d).name.clone(),
            _ => SmolStr::new_static("E"),
        };
        let alias = self.r.local(local).name.clone();
        self.error(
            range,
            DiagnosticKind::MemberThroughEffectAlias {
                alias,
                effect,
                written,
                member: member.clone(),
                bind_in: self.bind_in.clone(),
            },
        );
        true
    }

    /// `pat: ty = value`. The right side is resolved first and the pattern's names are bound
    /// after, so `count = count + 1` works.
    fn binding(&mut self, node: &SyntaxNode) -> Stmt {
        let binding = ast::Binding::cast(node.clone()).expect("BINDING");
        let ty = binding.ty().map(|t| self.lower_type(&t));
        let value = self.opt_expr(binding.value(), node.text_range());
        let mut binder = Binder::default();
        let pat = match binding.lhs() {
            Some(lhs) => self.expr_pat(lhs.syntax(), &mut binder),
            None => self.alloc_pat(PatKind::Missing, node.text_range()),
        };
        self.keep_non_patterns(pat, &mut binder);
        self.bind_all(binder);
        if let PatKind::Bind(local) = self.r.pat(pat).kind
            && binding
                .value()
                .is_some_and(|v| v.syntax().kind() == USE_EXPR)
        {
            if ty.is_some() {
                self.set_use_form(value, UseForm::Annotated(local));
                return Stmt::Let { pat, ty, value };
            }
            self.set_use_form(value, UseForm::Binding(local));
            self.use_binds.insert(
                local,
                UseBind {
                    region: self.region,
                    receiver_only: true,
                },
            );
        }
        Stmt::Let { pat, ty, value }
    }

    /// A local fn (`[fn.local]`). Its name is bound in the block's scope before the body is
    /// resolved, so the body can call it, and stays bound to the end of the block. The parameters
    /// are in a scope of their own, inside it, so a parameter of the same name hides it. Type
    /// names resolve in the scope of the enclosing declaration, its type parameters included.
    fn local_fn(&mut self, f: &ast::LocalFn) -> Stmt {
        let node = f.syntax();
        let (name, range) = match f.name() {
            Some(token) => token_name(&token),
            None => (SmolStr::default(), node.text_range()),
        };
        let local = self.alloc_local(name.clone(), LocalKind::LocalFn, range);
        if !name.is_empty() {
            let mut binder = Binder::default();
            binder.names.push((name, local));
            self.bind_all(binder);
        }
        let ignored = self.ignored_type_params.len();
        let written = node
            .children()
            .filter(|n| n.kind() == TYPE_PARAM_LIST)
            .flat_map(|list| list.descendants_with_tokens())
            .filter_map(|e| e.into_token())
            .filter(|t| t.kind() == UPPER_NAME)
            .map(|t| SmolStr::new(t.text()));
        self.ignored_type_params.extend(written);
        self.push_scope();
        let params = self.params(f.param_list(), LocalKind::Param);
        let sig = self.signature(node, Vec::new(), params, false);
        let region = self.enter_region();
        let body = match f.body() {
            Some(b) => self.in_function(|cx| cx.block(&b)),
            None => self.alloc_expr(ExprKind::Missing, node.text_range()),
        };
        self.region = region;
        self.pop_scope();
        self.ignored_type_params.truncate(ignored);
        Stmt::LocalFn(Box::new(LocalFn {
            local,
            sig,
            body,
            breaks: false,
            span: self.span(node.text_range()),
        }))
    }

    /// Arms of match and escape. Each arm pushes a scope; pattern names are visible in the guard
    /// and body.
    fn arms(&mut self, node: &SyntaxNode, escape: bool) -> Vec<Arm> {
        let Some(list) = node.children().find(|c| c.kind() == MATCH_ARM_LIST) else {
            return Vec::new();
        };
        list.children()
            .filter(|c| c.kind() == MATCH_ARM)
            .map(|arm| {
                self.push_scope();
                let mut binder = Binder::default();
                let pat = match arm.children().find(|c| is_pat(c.kind())) {
                    Some(p) => {
                        let pat = self.pat(&p, &mut binder);
                        if escape {
                            self.check_escape_pat(pat);
                        }
                        pat
                    }
                    None => self.alloc_pat(PatKind::Missing, arm.text_range()),
                };
                for (_, local) in &binder.names {
                    self.r.set_local_kind(*local, LocalKind::ArmBinding);
                }
                self.bind_all(binder);
                let guard = arm
                    .children()
                    .find(|c| c.kind() == MATCH_GUARD)
                    .map(|g| self.child_expr(&g, 0));
                let body = self.child_expr(&arm, 0);
                self.pop_scope();
                Arm { pat, guard, body }
            })
            .collect()
    }

    fn string(&mut self, node: &SyntaxNode) -> ExprKind {
        let mut parts: Vec<StrPart> = Vec::new();
        for element in node.children_with_tokens() {
            match element {
                rowan::NodeOrToken::Token(t) if t.kind() == STRING_TEXT => {
                    let text = string_text(&t);
                    match parts.last_mut() {
                        Some(StrPart::Text(prev)) => prev.push_str(&text),
                        _ => parts.push(StrPart::Text(text)),
                    }
                }
                rowan::NodeOrToken::Node(n) if n.kind() == INTERP => {
                    let e = self.child_expr(&n, 0);
                    parts.push(StrPart::Interp(e));
                }
                _ => {}
            }
        }
        match parts.as_slice() {
            [] => ExprKind::Lit(Literal::String(String::new())),
            [StrPart::Text(text)] => ExprKind::Lit(Literal::String(text.clone())),
            _ => ExprKind::Interpolated(parts),
        }
    }

    /// Lowercase and uppercase names in expressions, and `self`.
    fn name_ref(&mut self, node: &SyntaxNode) -> Res {
        let Some(token) = node.first_token() else {
            return Res::Err;
        };
        let (name, range) = token_name(&token);
        self.value(&name, range, token.kind())
    }

    pub(super) fn value(&mut self, name: &SmolStr, range: TextRange, kind: SyntaxKind) -> Res {
        if kind == SELF_KW {
            return match self.lookup_local("self").filter(|_| !self.no_self) {
                Some(local) => {
                    self.refer(range, RefTarget::Local(local));
                    Res::Local(local)
                }
                None => {
                    self.error(range, DiagnosticKind::SelfOutside { self_type: false });
                    Res::Err
                }
            };
        }
        // `Self` as an expression is the constructor of the enclosing handler. It is not a
        // rename of the handler: the reference lets navigation reach the handler, and renaming
        // leaves the keyword as written.
        if kind == SELF_TYPE_KW {
            return match self.handler {
                Some((_, Some(ctor))) => {
                    self.refer(range, RefTarget::Def(ctor));
                    Res::Def(ctor)
                }
                // A handler without an init has no constructor: a static one, and a `dyn handler`,
                // whose value is what `provide` makes.
                Some((def, None)) => {
                    let handler = self.r.def(def).name.clone();
                    let kind = DiagnosticKind::SelfOutsideInit {
                        handler,
                        setup: self.in_setup,
                        parens: self.handler_parens,
                        member: self.handler_member,
                        owner: self.handler_owner.map(|e| self.r.def(e).name.clone()),
                    };
                    self.error(range, kind);
                    Res::Err
                }
                None => {
                    self.error(range, DiagnosticKind::SelfValueOutside);
                    Res::Err
                }
            };
        }
        if let Some(local) = self.lookup_local(name) {
            self.refer(range, RefTarget::Local(local));
            return Res::Local(local);
        }
        if let Some(def) = self.r.lookup(self.module, Ns::Value, name) {
            self.refer(range, RefTarget::Def(def));
            return Res::Def(def);
        }
        // Uppercase-name type parameters are usable only in type positions (spec 2.3).
        if let Some(def) = self.lookup_type_param(name) {
            let found = self.r.def(def).kind.describe();
            self.error(
                range,
                DiagnosticKind::WrongKind {
                    name: name.clone(),
                    expected: Expected::Value,
                    found,
                },
            );
            return Res::Err;
        }
        if self.item_names.contains(name) {
            let name = name.clone();
            self.error(range, DiagnosticKind::ItemNameInItems { name });
            return Res::Err;
        }
        let mut candidates: Vec<SmolStr> =
            self.locals.iter().flat_map(|s| s.keys().cloned()).collect();
        candidates.extend(self.r.candidates(self.module, Ns::Value));
        let suggestion = best_match(name, &candidates);
        self.error(
            range,
            DiagnosticKind::UndefinedName {
                name: name.clone(),
                expected: Expected::Value,
                suggestion,
            },
        );
        Res::Err
    }

    /// A type-name path in an expression or pattern; looks up a constructor. `Email.Email` is the
    /// module's constructor. Using an opaque type's constructor outside its defining module is
    /// reported.
    fn ctor_path(&mut self, path: &ast::Path, in_pattern: bool) -> Res {
        let segments: Vec<SyntaxToken> = path.segments().collect();
        let Some((last, prefix)) = segments.split_last() else {
            return Res::Err;
        };
        let (name, range) = token_name(last);
        let def = if prefix.is_empty() {
            match self.r.lookup(self.module, Ns::Ctor, &name) {
                Some(def) => {
                    // A variant of two enums of this module is ambiguous unqualified (E2114,
                    // `[module.resolution]`); one imported by name is the one imported.
                    let variants = match self.r.scope_entry(self.module, Ns::Ctor, &name) {
                        Some(entry) if !entry.imported => {
                            self.r.visible_variants(self.module, self.module, &name)
                        }
                        _ => Vec::new(),
                    };
                    if variants.len() > 1 {
                        self.r
                            .ambiguous_variant(self.module, range, &name, &variants, None);
                        return Res::Err;
                    }
                    def
                }
                None => {
                    if let Some(res) = self.inner_handler_name(path, &name, range, in_pattern) {
                        return res;
                    }
                    self.undefined_ctor(path, &name, range, in_pattern);
                    return Res::Err;
                }
            }
        } else {
            let Some(left) = self.resolve_prefix(prefix) else {
                return Res::Err;
            };
            match self.member_of_left(&left, Ns::Ctor, &name, range) {
                Some(def) => def,
                None => return Res::Err,
            }
        };
        let data = &self.r.def(def);
        if data.is_opaque && data.module != DefModule::Source(self.module) {
            let module = self.r.def_module_name(def);
            let kind = if in_pattern {
                DiagnosticKind::OpaquePattern {
                    name: name.clone(),
                    module,
                }
            } else {
                DiagnosticKind::OpaqueConstruction {
                    name: name.clone(),
                    module,
                }
            };
            self.error(range, kind);
        }
        if in_pattern && self.handler_of_ctor(def).is_some() {
            self.error(
                range,
                DiagnosticKind::HandlerNamePattern {
                    handler: name,
                    field: pattern_field(path),
                },
            );
        }
        self.refer(range, RefTarget::Def(def));
        Res::Def(def)
    }

    /// The handler whose constructor `def` is.
    fn handler_of_ctor(&self, def: DefId) -> Option<DefId> {
        let data = self.r.def(def);
        let owner = data.parent.filter(|_| data.kind == DefKind::Ctor)?;
        (self.r.def(owner).kind == DefKind::Handler).then_some(owner)
    }

    /// The name of an inner handler, which is in no scope (`[effect.handler]`). Inside its own
    /// init, as a constructor, it is E4014 and resolves to its constructor, as `Self` does, so
    /// that the rest of the init is checked; that is reported by [`Self::handler_name_as_value`].
    /// As a constructor pattern inside the outer handler it is E4015.
    fn inner_handler_name(
        &mut self,
        path: &ast::Path,
        name: &SmolStr,
        range: TextRange,
        in_pattern: bool,
    ) -> Option<Res> {
        if in_pattern {
            if !self.inner_names.contains(name) {
                return None;
            }
            self.error(
                range,
                DiagnosticKind::HandlerNamePattern {
                    handler: name.clone(),
                    field: pattern_field(path),
                },
            );
            return Some(Res::Err);
        }
        let init = self.init_of.as_ref().filter(|i| i.inner)?;
        if self.r.def(init.handler).name != *name {
            return None;
        }
        let ctor = init.ctor;
        self.refer(range, RefTarget::Def(ctor));
        Some(Res::Def(ctor))
    }

    /// E4014 (`[effect.handler]`) for the name of a handler written for its value inside its own
    /// init. `def` is what `path` resolves to; `range` is the expression, which is the callee of
    /// [`Self::call_update`] for a record update. Outside the init, a constructor of a handler is
    /// E4005, reported by type inference.
    fn handler_name_as_value(&mut self, def: DefId, path: &ast::Path, range: TextRange) {
        let Some(init) = self.init_of.as_ref().filter(|i| i.ctor == def) else {
            return;
        };
        let update = self
            .call_update
            .take_if(|(callee, _)| *callee == range)
            .map(|(_, update)| {
                let mut args: Vec<String> = update
                    .written
                    .iter()
                    .map(|(_, text)| text.clone())
                    .collect();
                args.extend(
                    init.fields
                        .iter()
                        .filter(|f| !update.written.iter().any(|(l, _)| l.as_ref() == Some(*f)))
                        .map(|f| format!("{f}: {}.{f}", update.base)),
                );
                format!("Self({})", args.join(", "))
            });
        let Some(last) = path.segments().last() else {
            return;
        };
        let (handler, name_range) = token_name(&last);
        self.error(
            name_range,
            DiagnosticKind::HandlerNameAsValue { handler, update },
        );
    }

    fn undefined_ctor(
        &mut self,
        path: &ast::Path,
        name: &SmolStr,
        range: TextRange,
        in_pattern: bool,
    ) {
        let handler = self
            .r
            .lookup(self.module, Ns::Type, name)
            .filter(|def| self.r.def(*def).kind == DefKind::Handler);
        // A handler without a constructor: without parentheses and without init.
        if in_pattern && handler.is_some() {
            self.error(
                range,
                DiagnosticKind::HandlerNamePattern {
                    handler: name.clone(),
                    field: pattern_field(path),
                },
            );
            return;
        }
        if let Some(def) = handler
            && self.r.dyn_handlers.contains(&def)
        {
            let handler = name.clone();
            self.error(range, DiagnosticKind::DynHandlerValue { handler });
            return;
        }
        // A type, effect or module name written as a value.
        let found = if let Some(def) = self.r.lookup(self.module, Ns::Type, name) {
            Some(self.r.def(def).kind.describe())
        } else if self.lookup_type_param(name).is_some() {
            Some(DefKind::TypeParam.describe())
        } else if self.r.module_in_scope(self.module, name) {
            Some("module")
        } else {
            None
        };
        if let Some(found) = found {
            self.error(
                range,
                DiagnosticKind::WrongKind {
                    name: name.clone(),
                    expected: Expected::Constructor,
                    found,
                },
            );
            return;
        }
        let candidates = self.r.candidates(self.module, Ns::Ctor);
        let suggestion = best_match(name, &candidates);
        self.error(
            range,
            DiagnosticKind::UndefinedName {
                name: name.clone(),
                expected: Expected::Constructor,
                suggestion,
            },
        );
    }

    /// A call, or a record update. `bound` gets the items for the arguments that are effect
    /// aliases ([`Self::alias_argument`]), of which the caller makes the `with` around the call. A
    /// record update is not a call, and takes none.
    fn call(&mut self, node: &SyntaxNode, bound: &mut Vec<WithItem>) -> ExprKind {
        let outer = self.call_update.take();
        if self.init_of.is_some() {
            self.call_update = call_update(node);
        }
        let callee = self.child_expr(node, 0);
        self.call_update = outer;
        let (args, spread) = match node.children().find(|c| c.kind() == ARG_LIST) {
            Some(list) => {
                let is_update = list.children().any(|arg| arg.kind() == SPREAD_ARG);
                self.arg_list(&list, (!is_update).then_some(bound))
            }
            None => (Vec::new(), None),
        };
        self.uses_in_constructor(callee, args.iter().map(|arg| arg.value));
        match spread {
            Some(base) => {
                // `Self` constructs a handler with its fields only (`[grammar.expr]`). Outside a
                // handler it is already reported (E2108).
                let callee_node = node.children().find(|c| is_expr(c.kind()));
                if self.handler.is_some()
                    && callee_node.is_some_and(|c| {
                        c.kind() == NAME_REF
                            && c.first_token().is_some_and(|t| t.kind() == SELF_TYPE_KW)
                    })
                {
                    let range = self.r.expr(callee).span.range;
                    self.error(range, DiagnosticKind::SelfUpdate);
                }
                self.update(callee, args, base)
            }
            None => ExprKind::Call { callee, args },
        }
    }

    /// The result of a constructor holds its arguments, so it never takes an effect alias (E4405).
    /// If `callee` is one, the help of E4410 for a `use E` among `args` does not name an alias.
    fn uses_in_constructor(&mut self, callee: ExprId, args: impl Iterator<Item = ExprId>) {
        if let ExprKind::Path(Res::Def(def)) = self.r.expr(callee).kind
            && matches!(self.r.def(def).kind, DefKind::Ctor | DefKind::Error)
        {
            for arg in args {
                self.set_use_form(arg, UseForm::Value);
            }
        }
    }

    /// The shorthand `name:` of a named argument of a call, as [`Self::argument`] for `name`.
    fn punned_argument(
        &mut self,
        name: &SmolStr,
        range: TextRange,
        bound: Option<&mut Vec<WithItem>>,
    ) -> ExprId {
        if let Some(bound) = bound
            && let Some(local) = self.alias_named(name)
        {
            self.value(name, range, LOWER_NAME);
            if let Some(id) = self.alias_argument(local, range, bound) {
                return id;
            }
        }
        self.punned_value(name, range)
    }

    /// The value of the shorthand `name:` of a named argument, short for `name: name`.
    pub(super) fn punned_value(&mut self, name: &SmolStr, range: TextRange) -> ExprId {
        self.name_expr(name, range).1
    }

    /// The lower name `name` as an expression, and what it names.
    pub(super) fn name_expr(&mut self, name: &SmolStr, range: TextRange) -> (Res, ExprId) {
        let res = self.value(name, range, LOWER_NAME);
        let value = match res {
            Res::Local(local) => {
                self.note_use_bound(local, false);
                self.alias_use(local, range, false)
            }
            _ => None,
        };
        let value = value.unwrap_or_else(|| self.alloc_expr(ExprKind::Path(res), range));
        (res, value)
    }

    /// The arguments in an ARG_LIST, and the expression after a trailing `..`. `bound` is that of
    /// [`Self::call`] for the arguments of a call. It is `None` for those of an item of a `with` or
    /// a layer and of a record update, where an effect alias cannot be written (E4404).
    fn arg_list(
        &mut self,
        list: &SyntaxNode,
        mut bound: Option<&mut Vec<WithItem>>,
    ) -> (Vec<Arg>, Option<ExprId>) {
        let mut args = Vec::new();
        let mut spread = None;
        for arg in list.children() {
            if arg.kind() == SPREAD_ARG {
                // A `..` without an expression is already reported by the syntax checks.
                if let Some(e) = arg.children().find(|c| is_expr(c.kind())) {
                    spread = Some(self.expr(&e));
                }
                continue;
            }
            if arg.kind() == NAMED_ARG {
                let Some(token) = child_token(&arg, LOWER_NAME) else {
                    continue;
                };
                let (name, range) = token_name(&token);
                let label = Label {
                    name: name.clone(),
                    span: self.span(range),
                };
                // `NotFound(id:)` is short for `id: id`.
                let (value, punned) = match arg.children().find(|c| is_expr(c.kind())) {
                    Some(e) => match bound.as_deref_mut() {
                        Some(bound) => (self.argument(&e, bound), false),
                        None => (self.expr(&e), false),
                    },
                    None => (
                        self.punned_argument(&name, range, bound.as_deref_mut()),
                        true,
                    ),
                };
                args.push(Arg {
                    label: Some(label),
                    value,
                    punned,
                });
            } else if is_expr(arg.kind()) {
                let value = match bound.as_deref_mut() {
                    Some(bound) => self.argument(&arg, bound),
                    None => self.expr(&arg),
                };
                args.push(Arg {
                    label: None,
                    value,
                    punned: false,
                });
            }
        }
        (args, spread)
    }

    /// An item of `with`, with the name it is bound to (`[effect.with]`).
    fn with_item(&mut self, c: &SyntaxNode) -> Option<(WithItem, Option<(SmolStr, TextRange)>)> {
        if c.kind() == WITH_BIND {
            let name = c
                .children_with_tokens()
                .filter_map(|e| e.into_token())
                .find(|t| t.kind() == LOWER_NAME)
                .map(|t| token_name(&t));
            let inner = c
                .children()
                .find(|n| n.kind() == WITH_BY || ast::Supply::can_cast(n.kind()))?;
            // `x = X by S` is a syntax error (E1101). It is read as `x = S`, as its help says, so
            // that x is bound and the body is checked.
            let supply = match inner.kind() {
                WITH_BY => inner.children().skip(1).find_map(ast::Supply::cast),
                _ => ast::Supply::cast(inner.clone()),
            };
            let item = match supply {
                Some(s) => self.supply_item(&s, Expected::BoundItem)?,
                None => WithItem::unknown(self.span(inner.text_range())),
            };
            return Some((item, name));
        }
        if c.kind() == WITH_BY {
            let mut sides = c.children();
            let provided = sides.next().and_then(ast::Supply::cast)?;
            let res = match provided.path() {
                Some(p) => self.resolve_type_ns(&p, Expected::Provided),
                None => Res::Err,
            };
            let span = self.span(c.text_range());
            let mut item = WithItem {
                res,
                args: self.supply_args(&provided, res),
                ty_args: self.type_arg_list(provided.type_args()),
                by: Some((Res::Err, span)),
                ..WithItem::unknown(span)
            };
            // The source is read as an item is (`[grammar.expr]`): a handler, an effect, or a
            // handler member (`Source by Files.Open(p)`, `Source by fs.Open(p)`); or it is a
            // capability (`Source by fs`, `Source by self.inner`).
            let source = sides.next();
            if let Some(s) = source.clone().and_then(ast::Supply::cast) {
                if let Some(s) = self.supplied(&s, Expected::HandlerOrEffect) {
                    item.by = Some((s.res, s.name_span));
                    item.by_args = s.ty_args;
                    item.by_init_args = s.args;
                    item.by_label = s.label;
                    item.by_cap = s.cap;
                    item.through_alias = s.through_alias;
                }
            } else if let Some(s) = source.filter(|s| is_expr(s.kind())) {
                item.by = Some((Res::Err, self.span(s.text_range())));
                item.by_value = Some(self.expr(&s));
            }
            return Some((item, None));
        }
        let s = ast::Supply::cast(c.clone())?;
        Some((self.supply_item(&s, Expected::WithItem)?, None))
    }

    /// An item of `with` without `by`. `expected` is `Expected::BoundItem` when it is bound to a
    /// name, which the caller adds, and `Expected::WithItem` otherwise.
    fn supply_item(&mut self, s: &ast::Supply, expected: Expected) -> Option<WithItem> {
        let item = self.supplied(s, expected)?;
        Some(WithItem {
            res: item.res,
            label: item.label,
            cap: item.cap,
            args: item.args,
            ty_args: item.ty_args,
            through_alias: item.through_alias,
            ..WithItem::unknown(item.span)
        })
    }

    /// What a supply names, as the left of an item of `with` (`expected` is
    /// `Expected::WithItem`, or `Expected::BoundItem` for a named item) or as the right of `by`
    /// (`Expected::HandlerOrEffect`): a handler, a
    /// layer, an effect, or a handler member of an effect, of a label or of a capability
    /// (`[effect.with]`, `[effect.label]`). `None` for a handler member of a capability without
    /// the name of the member.
    pub(super) fn supplied(&mut self, s: &ast::Supply, expected: Expected) -> Option<Supplied> {
        // `fs.Open(path)`: the member is looked up in the effect of the capability by type
        // inference.
        if let Some((cap, member)) = s.cap_member() {
            let (name, range) = token_name(&cap);
            let mut res = self.value(&name, range, LOWER_NAME);
            if let Res::Local(local) = res {
                self.note_use_bound(local, false);
            }
            // A handler member cannot be opened through an effect alias (`[effect.use]`). The
            // item is kept, so that its name is still bound.
            if let Res::Local(local) = res
                && let Some(m) = &member
                && self.member_through_alias(local, range, &token_name(m).0)
            {
                if let Some(item) = self.opened_by_name(s, local, range, &token_name(m).0) {
                    return Some(item);
                }
                res = Res::Err;
            }
            let cap_expr = self.alloc_expr(ExprKind::Path(res), range);
            let label = member.map(|m| {
                let (name, range) = token_name(&m);
                Label {
                    name,
                    span: self.span(range),
                }
            })?;
            let args = self.supply_args(s, Res::Err);
            let name_span = TextRange::new(cap.text_range().start(), label.span.range.end());
            return Some(Supplied {
                res: Res::Err,
                span: self.span(s.syntax().text_range()),
                name_span: self.span(name_span),
                label: None,
                cap: Some((cap_expr, label)),
                args,
                ty_args: Vec::new(),
                through_alias: None,
            });
        }
        let p = s.path()?;
        self.member_label = None;
        let res = self.resolve_type_ns(&p, expected);
        let label = self.member_label.take();
        let args = self.supply_args(s, res);
        let ty_args = self.type_arg_list(s.type_args());
        let span = self.span(p.syntax().text_range());
        Some(Supplied {
            res,
            span,
            name_span: span,
            label,
            cap: None,
            args,
            ty_args,
            through_alias: None,
        })
    }

    /// The supply `s`, which opens `member` through the effect alias `local` written at `range`,
    /// read as one that opens it through the effect ([`WithItem::through_alias`]). `None` where the
    /// effect can be used by name anyway, and when it has no such member.
    fn opened_by_name(
        &mut self,
        s: &ast::Supply,
        local: LocalId,
        range: TextRange,
        member: &SmolStr,
    ) -> Option<Supplied> {
        self.bind_in.as_ref()?;
        let (Res::Def(effect), ty_args, _) = self.effect_aliases.get(&local)?.clone() else {
            return None;
        };
        // A label has the handler members of its base (`[effect.label]`).
        let owner = self.r.label_base(effect).unwrap_or(effect);
        let member =
            (self.r.member(owner, member)).filter(|&d| self.r.def(d).kind == DefKind::Member)?;
        let alias = self.alloc_expr(ExprKind::Path(Res::Err), range);
        let res = Res::Def(member);
        let args = self.supply_args(s, res);
        let span = self.span(s.syntax().text_range());
        let end = args
            .as_ref()
            .map_or(span.range.end(), |a| a.span.range.start());
        Some(Supplied {
            res,
            span,
            name_span: self.span(TextRange::new(range.start(), end)),
            label: (owner != effect).then_some(effect),
            cap: None,
            args,
            ty_args: Vec::new(),
            through_alias: Some(ThroughAlias {
                alias,
                effect,
                ty_args,
            }),
        })
    }

    /// The arguments of init written on an item of `with` or `layer` (`WorkerKv(binding: "KV")`,
    /// `[effect.handler]`). `res` is what the item names. They are a call of init, not a
    /// construction of the handler value, so a trailing `..` (a record update, spec 5.3) is
    /// E2111.
    pub(super) fn supply_args(&mut self, supply: &ast::Supply, res: Res) -> Option<SupplyArgs> {
        let list = supply.arg_list()?;
        let (args, spread) = self.arg_list(&list, None);
        if let Some(base) = spread {
            let range = self.r.expr(base).span.range;
            let (name, found) = match res {
                Res::Def(def) => {
                    let data = &self.r.def(def);
                    (Some(data.name.clone()), data.kind.describe())
                }
                _ => (None, "expression"),
            };
            self.error(range, DiagnosticKind::InvalidUpdateTarget { name, found });
        }
        Some(SupplyArgs {
            args,
            span: self.span(list.text_range()),
        })
    }

    /// A record update `C(f: e, ..base)` (spec 5.3). `C` must have a single constructor (a type,
    /// an error, or a handler with fields), and changed fields are given by name.
    fn update(&mut self, ctor: ExprId, args: Vec<Arg>, base: ExprId) -> ExprKind {
        let Expr { kind, span } = &self.r.expr(ctor);
        let range = span.range;
        let target = match kind {
            ExprKind::Path(Res::Def(def)) => Some(*def),
            // Unresolved names are already reported.
            ExprKind::Path(Res::Err) | ExprKind::Missing => None,
            ExprKind::Path(Res::Local(local)) => {
                let name = self.r.local(*local).name.clone();
                self.error(
                    range,
                    DiagnosticKind::InvalidUpdateTarget {
                        name: Some(name),
                        found: "local variable",
                    },
                );
                None
            }
            _ => {
                self.error(
                    range,
                    DiagnosticKind::InvalidUpdateTarget {
                        name: None,
                        found: "expression",
                    },
                );
                None
            }
        };
        if let Some(def) = target {
            let data = &self.r.def(def);
            let single = match data.kind {
                DefKind::Error => true,
                DefKind::Ctor => data.parent.is_some_and(|p| {
                    matches!(self.r.def(p).kind, DefKind::Type | DefKind::Handler)
                }),
                _ => false,
            };
            if !single {
                let found = match (data.kind, data.parent) {
                    (DefKind::Ctor, Some(p)) if self.r.def(p).kind == DefKind::Enum => {
                        "enum variant"
                    }
                    (kind, _) => kind.describe(),
                };
                let name = Some(data.name.clone());
                self.error(range, DiagnosticKind::InvalidUpdateTarget { name, found });
            }
        }
        for arg in args.iter().filter(|a| a.label.is_none()) {
            let range = self.r.expr(arg.value).span.range;
            self.error(range, DiagnosticKind::PositionalInUpdate);
        }
        let fields = args.into_iter().filter(|a| a.label.is_some()).collect();
        ExprKind::Update { ctor, fields, base }
    }

    /// `x.name` is a field or a capability operation; `Module.f` and `Trait.f` are static
    /// references (spec 2.3).
    fn field(&mut self, node: &SyntaxNode) -> ExprKind {
        // A type name after `.` is a handler member of a capability (`fs.Open`, `[effect.use]`).
        let name_token = node
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| matches!(t.kind(), LOWER_NAME | TYPE_NAME));
        let base = node.children().find(|c| is_expr(c.kind()));
        let Some(token) = name_token else {
            // `x.` without a name. The syntax diagnostic is already out.
            let Some(left) = base else {
                return ExprKind::Missing;
            };
            self.alias_receiver = left.kind() == NAME_REF;
            let base = self.expr(&left);
            self.alias_receiver = false;
            if left.kind() == PATH_EXPR {
                return ExprKind::Missing;
            }
            // The empty name keeps x in the program: completion after the `.` needs its type.
            let dot = child_token(node, DOT).map_or(node.text_range(), |dot| dot.text_range());
            return ExprKind::Field {
                base,
                name: Label {
                    name: SmolStr::default(),
                    span: self.span(TextRange::empty(dot.end())),
                },
            };
        };
        let (name, range) = token_name(&token);
        if let Some(base) = &base
            && base.kind() == PATH_EXPR
            && let Some(path) = base.children().find_map(ast::Path::cast)
        {
            let segments: Vec<SyntaxToken> = path.segments().collect();
            let res = match self.resolve_prefix(&segments) {
                Some(left) => match self.member_of_left(&left, Ns::Value, &name, range) {
                    Some(def) => {
                        self.refer(range, RefTarget::Def(def));
                        Res::Def(def)
                    }
                    None => Res::Err,
                },
                None => Res::Err,
            };
            return ExprKind::Path(res);
        }
        let op = token.kind() == LOWER_NAME;
        let base = match base {
            Some(b) => {
                // `x.op` with an effect alias x; `x.M` that opens a handler member is E4404.
                self.alias_receiver = b.kind() == NAME_REF;
                let e = self.expr(&b);
                self.alias_receiver = false;
                if let ExprKind::Use { .. } = self.r.expr(e).kind {
                    match self.r.alias_use(e) {
                        Some(local) if !op => {
                            let span = self.r.expr(e).span.range;
                            self.member_through_alias(local, span, &name);
                        }
                        // An effect alias cannot open a handler member (E4404), so it does not
                        // replace `(use E).M(...)`.
                        None if op => {
                            self.set_use_form(e, UseForm::InPlace { op: name.clone() });
                        }
                        _ => {}
                    }
                }
                e
            }
            None => self.alloc_expr(ExprKind::Missing, node.text_range()),
        };
        ExprKind::Field {
            base,
            name: Label {
                name,
                span: self.span(range),
            },
        }
    }

    /// `bound` is that of [`Self::call`], for a pipe: `x |> f(a)` is the call `f(x, a)`
    /// (`[fn.pipe]`), so the effect aliases among x and the arguments of `f(a)` are arguments of
    /// that one call. Parentheses around `f(a)` do not change that.
    fn binary(&mut self, node: &SyntaxNode, bound: &mut Vec<WithItem>) -> ExprKind {
        let op = node
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find_map(|t| {
                Some(match t.kind() {
                    PLUS => BinaryOp::Add,
                    MINUS => BinaryOp::Sub,
                    STAR => BinaryOp::Mul,
                    SLASH => BinaryOp::Div,
                    PERCENT => BinaryOp::Rem,
                    EQ2 => BinaryOp::Eq,
                    NEQ => BinaryOp::Ne,
                    LT => BinaryOp::Lt,
                    LTEQ => BinaryOp::Le,
                    GT => BinaryOp::Gt,
                    GTEQ => BinaryOp::Ge,
                    AMP2 => BinaryOp::And,
                    PIPE2 => BinaryOp::Or,
                    PIPE_GT => BinaryOp::Pipe,
                    _ => return None,
                })
            })
            .unwrap_or(BinaryOp::Add);
        if op != BinaryOp::Pipe {
            let lhs = self.child_expr(node, 0);
            let rhs = self.child_expr(node, 1);
            return ExprKind::Binary { op, lhs, rhs };
        }
        let mut operands = node.children().filter(|c| is_expr(c.kind()));
        let lhs = match operands.next() {
            Some(lhs) => self.argument(&lhs, bound),
            None => self.alloc_expr(ExprKind::Missing, node.text_range()),
        };
        let mut rhs = operands.next();
        while let Some(paren) = rhs.as_ref().filter(|n| n.kind() == PAREN_EXPR) {
            rhs = paren.children().find(|c| is_expr(c.kind()));
        }
        let rhs = match rhs {
            Some(rhs) if rhs.kind() == CALL_EXPR => {
                let call = self.call(&rhs, bound);
                self.alloc_expr(call, rhs.text_range())
            }
            Some(rhs) => self.expr(&rhs),
            None => self.alloc_expr(ExprKind::Missing, node.text_range()),
        };
        let callee = match self.r.expr(rhs).kind {
            ExprKind::Call { callee, .. } => callee,
            _ => rhs,
        };
        self.uses_in_constructor(callee, std::iter::once(lhs));
        ExprKind::Binary { op, lhs, rhs }
    }

    /// The top-level pattern of an escape arm is an error constructor (spec 7.3).
    fn check_escape_pat(&mut self, pat: PatId) {
        let Pat { kind, span } = &self.r.pat(pat);
        let PatKind::Ctor {
            res: Res::Def(def), ..
        } = kind
        else {
            return;
        };
        let data = &self.r.def(*def);
        if data.kind != DefKind::Error {
            let (name, found) = (data.name.clone(), data.kind.describe());
            let range = span.range;
            self.error(
                range,
                DiagnosticKind::WrongKind {
                    name,
                    expected: Expected::Error,
                    found,
                },
            );
        }
    }

    pub(super) fn pat(&mut self, node: &SyntaxNode, binder: &mut Binder) -> PatId {
        let range = node.text_range();
        let kind = match node.kind() {
            WILDCARD_PAT => PatKind::Wild,
            IDENT_PAT => match child_token(node, LOWER_NAME) {
                Some(token) => {
                    let (name, range) = token_name(&token);
                    PatKind::Bind(self.bind(binder, name, LocalKind::Binding, range))
                }
                None => PatKind::Missing,
            },
            CONST_PAT => match child_token(node, UPPER_NAME) {
                Some(token) => PatKind::Const(self.const_ref(&token)),
                None => PatKind::Missing,
            },
            LITERAL_PAT => pat_literal(node),
            VARIANT_PAT => {
                let res = match node.children().find_map(ast::Path::cast) {
                    Some(path) => self.ctor_path(&path, true),
                    None => Res::Err,
                };
                let (args, rest) = match node.children().find(|c| c.kind() == PAT_ARG_LIST) {
                    Some(list) => {
                        let mut args = Vec::new();
                        let mut rest = false;
                        for arg in list.children() {
                            match arg.kind() {
                                REST_PAT => rest = true,
                                FIELD_PAT => {
                                    let Some(token) = child_token(&arg, LOWER_NAME) else {
                                        continue;
                                    };
                                    let inner = arg.children().find(|c| is_pat(c.kind()));
                                    args.push(self.field_pat(&token, inner.as_ref(), binder));
                                }
                                k if is_pat(k) => {
                                    let pat = self.pat(&arg, binder);
                                    args.push(PatArg { label: None, pat });
                                }
                                _ => {}
                            }
                        }
                        (Some(args), rest)
                    }
                    None => (None, false),
                };
                PatKind::Ctor { res, args, rest }
            }
            UNIT_PAT => PatKind::Unit,
            TUPLE_PAT => PatKind::Tuple(
                node.children()
                    .filter(|c| is_pat(c.kind()))
                    .map(|c| self.pat(&c, binder))
                    .collect(),
            ),
            LIST_PAT => {
                let mut elems = Vec::new();
                let mut rest = None;
                for child in node.children() {
                    if child.kind() == REST_PAT {
                        let binding = child_token(&child, LOWER_NAME).map(|t| {
                            let (name, range) = token_name(&t);
                            self.bind(binder, name, LocalKind::Binding, range)
                        });
                        rest = Some(ListRest {
                            binding,
                            span: self.span(child.text_range()),
                        });
                    } else if is_pat(child.kind()) {
                        elems.push(self.pat(&child, binder));
                    }
                }
                PatKind::List { elems, rest }
            }
            _ => PatKind::Missing,
        };
        self.alloc_pat(kind, range)
    }

    /// `name: pat`, or `name:` (which binds `name`).
    fn field_pat(
        &mut self,
        label: &SyntaxToken,
        inner: Option<&SyntaxNode>,
        binder: &mut Binder,
    ) -> PatArg {
        let (name, range) = token_name(label);
        let pat = match inner {
            Some(p) => self.pat(p, binder),
            None => self.punned_pat(&name, range, binder),
        };
        PatArg {
            label: Some(Label {
                name,
                span: self.span(range),
            }),
            pat,
        }
    }

    fn punned_pat(&mut self, name: &SmolStr, range: TextRange, binder: &mut Binder) -> PatId {
        let local = self.bind(binder, name.clone(), LocalKind::Binding, range);
        self.alloc_pat(PatKind::Bind(local), range)
    }

    fn const_ref(&mut self, token: &SyntaxToken) -> Res {
        let (name, range) = token_name(token);
        let res = self.value(&name, range, UPPER_NAME);
        if let Res::Def(def) = res
            && self.r.def(def).kind != DefKind::Const
        {
            let found = self.r.def(def).kind.describe();
            self.error(
                range,
                DiagnosticKind::WrongKind {
                    name,
                    expected: Expected::Const,
                    found,
                },
            );
            return Res::Err;
        }
        res
    }

    /// The left side of a binding was parsed as an expression, so it is reinterpreted as a
    /// pattern (spec 17.6). Shapes that are not patterns are already reported by the syntax checks.
    ///
    /// Names are bound also in parentheses and in the arguments of a call that is no pattern, so
    /// that where they are used is not reported too.
    fn expr_pat(&mut self, node: &SyntaxNode, binder: &mut Binder) -> PatId {
        let range = node.text_range();
        let in_non_pattern = binder.in_non_pattern;
        let reported = self.r.diagnostics.len();
        if node.kind() != PAREN_EXPR && !has_pattern_shape(node) {
            self.non_pattern(node, binder);
            if node.kind() != CALL_EXPR {
                return self.alloc_pat(PatKind::Missing, range);
            }
            binder.in_non_pattern = true;
        }
        let kind = match node.kind() {
            UNDERSCORE_EXPR => PatKind::Wild,
            NAME_REF => match node.first_token() {
                Some(t) if t.kind() == LOWER_NAME => {
                    let (name, range) = token_name(&t);
                    PatKind::Bind(self.bind(binder, name, LocalKind::Binding, range))
                }
                Some(t) if t.kind() == UPPER_NAME => PatKind::Const(self.const_ref(&t)),
                _ => PatKind::Missing,
            },
            LITERAL | STRING => {
                let e = self.expr(node);
                match &self.r.expr(e).kind {
                    ExprKind::Lit(lit) => PatKind::Lit(lit.clone()),
                    _ => PatKind::Missing,
                }
            }
            // `-1`: the syntax checks accept only `-` before a number literal (E1111).
            PREFIX_EXPR => pat_literal(node),
            UNIT_EXPR => PatKind::Unit,
            PAREN_EXPR => {
                return match node.children().find(|c| is_expr(c.kind())) {
                    Some(inner) => self.expr_pat(&inner, binder),
                    None => self.alloc_pat(PatKind::Missing, range),
                };
            }
            PATH_EXPR => match node.children().find_map(ast::Path::cast) {
                Some(path) => PatKind::Ctor {
                    res: self.ctor_path(&path, true),
                    args: None,
                    rest: false,
                },
                None => PatKind::Missing,
            },
            CALL_EXPR => {
                let callee = node.children().find(|c| is_expr(c.kind()));
                let res = match callee
                    .filter(|c| c.kind() == PATH_EXPR)
                    .and_then(|c| c.children().find_map(ast::Path::cast))
                {
                    Some(path) => self.ctor_path(&path, true),
                    None => Res::Err,
                };
                let mut args = Vec::new();
                let mut rest = false;
                if let Some(list) = node.children().find(|c| c.kind() == ARG_LIST) {
                    for arg in list.children() {
                        match arg.kind() {
                            // The `..` of `User(name:, ..)` on the left is parsed as a
                            // SPREAD_ARG without an expression.
                            SPREAD_ARG => {
                                rest = true;
                                if let Some(base) = arg.children().find(|c| is_expr(c.kind())) {
                                    self.non_pattern(&base, binder);
                                }
                            }
                            NAMED_ARG => {
                                let Some(token) = child_token(&arg, LOWER_NAME) else {
                                    continue;
                                };
                                let (name, label_range) = token_name(&token);
                                let pat = match arg.children().find(|c| is_expr(c.kind())) {
                                    Some(inner) => self.expr_pat(&inner, binder),
                                    None => self.punned_pat(&name, label_range, binder),
                                };
                                args.push(PatArg {
                                    label: Some(Label {
                                        name,
                                        span: self.span(label_range),
                                    }),
                                    pat,
                                });
                            }
                            k if is_expr(k) => {
                                let pat = self.expr_pat(&arg, binder);
                                args.push(PatArg { label: None, pat });
                            }
                            _ => {}
                        }
                    }
                }
                PatKind::Ctor {
                    res,
                    args: Some(args),
                    rest,
                }
            }
            TUPLE_EXPR => PatKind::Tuple(
                node.children()
                    .filter(|c| is_expr(c.kind()))
                    .map(|c| self.expr_pat(&c, binder))
                    .collect(),
            ),
            LIST_EXPR => {
                let mut elems = Vec::new();
                let mut rest = None;
                for child in node.children() {
                    if child.kind() == REST_EXPR {
                        let written = child.children().find(|c| is_expr(c.kind()));
                        if let Some(written) = &written
                            && !has_pattern_shape(&child)
                        {
                            self.non_pattern(written, binder);
                        }
                        let binding = written
                            .filter(|c| c.kind() == NAME_REF)
                            .and_then(|c| c.first_token())
                            .filter(|t| t.kind() == LOWER_NAME)
                            .map(|t| {
                                let (name, range) = token_name(&t);
                                self.bind(binder, name, LocalKind::Binding, range)
                            });
                        rest = Some(ListRest {
                            binding,
                            span: self.span(child.text_range()),
                        });
                    } else if is_expr(child.kind()) {
                        elems.push(self.expr_pat(&child, binder));
                    }
                }
                PatKind::List { elems, rest }
            }
            _ => PatKind::Missing,
        };
        if binder.in_non_pattern && !in_non_pattern {
            self.r.diagnostics.truncate(reported);
            binder.in_non_pattern = false;
        }
        self.alloc_pat(kind, range)
    }

    /// An expression in the left side of a binding that is no pattern ([`Program::non_patterns`]).
    /// It is E1111 as a whole, so nothing in it is reported, and it changes nothing of what is
    /// reported outside it.
    fn non_pattern(&mut self, node: &SyntaxNode, binder: &mut Binder) {
        if binder.in_non_pattern {
            return;
        }
        let (reported, uses) = (self.r.diagnostics.len(), self.uses.len());
        let (use_binds, fors) = (self.use_binds.clone(), self.fors.clone());
        binder.non_patterns.push(self.expr(node));
        self.r.diagnostics.truncate(reported);
        self.uses.truncate(uses);
        (self.use_binds, self.fors) = (use_binds, fors);
    }

    /// Records those that `binder` has from the left side `pat`.
    fn keep_non_patterns(&mut self, pat: PatId, binder: &mut Binder) {
        let exprs = std::mem::take(&mut binder.non_patterns);
        if !exprs.is_empty() {
            self.r.set_non_patterns(pat, exprs);
        }
    }
}

fn pat_literal(node: &SyntaxNode) -> PatKind {
    let negative = child_token(node, MINUS).is_some();
    if let Some(token) = node
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| matches!(t.kind(), INT | FLOAT))
    {
        let mut text = token.text().replace('_', "");
        if negative {
            text.insert(0, '-');
        }
        return PatKind::Lit(if token.kind() == INT {
            Literal::Int(text.into())
        } else {
            Literal::Float(text.into())
        });
    }
    let text: String = node
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == STRING_TEXT)
        .map(|t| string_text(&t))
        .collect();
    PatKind::Lit(Literal::String(text))
}

pub(super) fn is_expr(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        LITERAL
            | STRING
            | NAME_REF
            | PATH_EXPR
            | UNDERSCORE_EXPR
            | UNIT_EXPR
            | PAREN_EXPR
            | TUPLE_EXPR
            | LIST_EXPR
            | CALL_EXPR
            | FIELD_EXPR
            | PREFIX_EXPR
            | DIVERT_EXPR
            | REJOIN_EXPR
            | BIN_EXPR
            | USE_EXPR
            | FAIL_EXPR
            | ASSERT_EXPR
            | BLOCK_EXPR
            | IF_EXPR
            | MATCH_EXPR
            | WITH_EXPR
            | ESCAPE_EXPR
            | LAMBDA_EXPR
            | LOOP_EXPR
            | PROVIDE_EXPR
            | FOR_EXPR
            | BREAK_EXPR
            | MARKUP_ELEMENT
            | MARKUP_FRAGMENT
    )
}

fn is_pat(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        WILDCARD_PAT
            | IDENT_PAT
            | LITERAL_PAT
            | CONST_PAT
            | VARIANT_PAT
            | UNIT_PAT
            | TUPLE_PAT
            | LIST_PAT
    )
}

/// The record update `H(n: 2, ..a)` at `node`, a call, with the range of its callee
/// ([`Lower::call_update`]).
fn call_update(node: &SyntaxNode) -> Option<(TextRange, super::CallUpdate)> {
    let callee = node.children().find(|c| is_expr(c.kind()))?;
    let list = node.children().find(|c| c.kind() == ARG_LIST)?;
    let mut written = Vec::new();
    let mut base = None;
    for arg in list.children() {
        match arg.kind() {
            SPREAD_ARG => base = arg.children().find(|c| is_expr(c.kind())),
            NAMED_ARG => written.push((
                child_token(&arg, LOWER_NAME).map(|t| token_name(&t).0),
                arg.text().to_string(),
            )),
            k if is_expr(k) => written.push((None, arg.text().to_string())),
            _ => {}
        }
    }
    let base = base?;
    let text = base.text().to_string();
    let base = if base.kind() == NAME_REF {
        text
    } else {
        format!("({text})")
    };
    Some((callee.text_range(), super::CallUpdate { written, base }))
}

/// The field that the help of E4015 reads with `.`: the first one the pattern at `path`
/// names, or `n`, as in the help that the specification gives (`[diag.list]`).
fn pattern_field(path: &ast::Path) -> SmolStr {
    let node = path.syntax().parent();
    // `Counter(n:)` on the left of `=` is a call whose callee is the path.
    let node = match node {
        Some(n) if n.kind() == PATH_EXPR => n.parent(),
        n => n,
    };
    node.into_iter()
        .flat_map(|n| n.children())
        .filter(|c| matches!(c.kind(), PAT_ARG_LIST | ARG_LIST))
        .flat_map(|list| list.children())
        .filter(|a| matches!(a.kind(), FIELD_PAT | NAMED_ARG))
        .find_map(|a| child_token(&a, LOWER_NAME))
        .map_or_else(|| SmolStr::new("n"), |t| token_name(&t).0)
}

/// What a supply names ([`Lower::supplied`]): the fields of [`WithItem`] for one side of `by`.
pub(super) struct Supplied {
    pub(super) res: Res,
    /// Where the item is written: the whole of `fs.Open(p)` for a handler member of a
    /// capability, and the path otherwise.
    pub(super) span: Span,
    /// Where what it names is written, without the arguments: `fs.Open` and the path. The right
    /// of `by` is reported here.
    pub(super) name_span: Span,
    /// For a handler member named through a label (`Audit.Open(p)`), the label.
    pub(super) label: Option<DefId>,
    /// For a handler member of a capability (`fs.Open(p)`), the capability expression and the
    /// name of the member.
    pub(super) cap: Option<(ExprId, Label)>,
    pub(super) args: Option<SupplyArgs>,
    pub(super) ty_args: Vec<TypeId>,
    /// See [`WithItem::through_alias`].
    pub(super) through_alias: Option<ThroughAlias>,
}
