//! Typed AST. Wraps syntax nodes in per-kind types so children can be fetched by name.
//!
//! The wrappers are the syntax tree itself, with no copying or validation. The tree may be
//! broken, so every child accessor returns an `Option` or a possibly empty iterator. Every
//! declaration has a type; only the main expressions do, the rest come back as `Expr::Other`.
//! Types and patterns are not typed yet.

use crate::SyntaxKind::{self, *};
use crate::{SyntaxNode, SyntaxToken};

pub trait AstNode: Sized {
    fn can_cast(kind: SyntaxKind) -> bool;
    fn cast(node: SyntaxNode) -> Option<Self>;
    fn syntax(&self) -> &SyntaxNode;
}

macro_rules! ast_node {
    ($(#[$meta:meta])* $name:ident, $kind:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub struct $name($crate::SyntaxNode);

        impl $crate::ast::AstNode for $name {
            fn can_cast(kind: $crate::SyntaxKind) -> bool {
                kind == $crate::SyntaxKind::$kind
            }
            fn cast(node: $crate::SyntaxNode) -> Option<Self> {
                Self::can_cast(node.kind()).then(|| Self(node))
            }
            fn syntax(&self) -> &$crate::SyntaxNode {
                &self.0
            }
        }
    };
}

mod items;

pub use items::{
    Annotation, ConstDecl, DeriveClause, EffectDecl, EffectLabel, EnumDecl, ErrorDecl, Field,
    FieldList, HandlerDecl, HandlerEffect, HasAttrs, ImplDecl, Import, Item, LayerDecl, MemberSig,
    OpSig, Path, ProvideExpr, Supply, TraitDecl, TypeDecl, Variant,
};

fn child<N: AstNode>(node: &SyntaxNode) -> Option<N> {
    node.children().find_map(N::cast)
}

fn children<N: AstNode>(node: &SyntaxNode) -> impl Iterator<Item = N> {
    node.children().filter_map(N::cast)
}

fn token(node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == kind)
}

ast_node!(SourceFile, ROOT);

impl SourceFile {
    pub fn items(&self) -> impl Iterator<Item = Item> {
        self.0.children().filter_map(Item::cast)
    }
    pub fn imports(&self) -> impl Iterator<Item = Import> {
        children(&self.0)
    }
    pub fn fn_decls(&self) -> impl Iterator<Item = FnDecl> {
        children(&self.0)
    }
}

ast_node!(
    /// `pub fn name[A](x: Int) -> T fails E uses { R } { ... }`
    FnDecl,
    FN_DECL
);

impl FnDecl {
    /// Whether `pure` is written (`[ext.decl]`).
    pub fn is_pure(&self) -> bool {
        self.0.children().any(|n| n.kind() == PURE_MARK)
    }
    pub fn is_suspend(&self) -> bool {
        token(&self.0, SUSPEND_KW).is_some()
    }
    /// The `by e` of `fn name by e` (`[trait.impl]`, `[effect.handler]`).
    pub fn delegation(&self) -> Option<Delegation> {
        child(&self.0)
    }
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, LOWER_NAME)
    }
    pub fn type_params(&self) -> Option<SyntaxNode> {
        self.0.children().find(|n| n.kind() == TYPE_PARAM_LIST)
    }
    pub fn param_list(&self) -> Option<ParamList> {
        child(&self.0)
    }
    /// The `T` of `-> T`, as an untyped node.
    pub fn ret_type(&self) -> Option<SyntaxNode> {
        self.0
            .children()
            .find(|n| n.kind() == RET_TYPE)?
            .first_child()
    }
    /// `None` for an `@external` declaration, and for a [`Self::delegation`].
    pub fn body(&self) -> Option<BlockExpr> {
        child(&self.0)
    }
}

ast_node!(
    /// `by e` in `fn name by e`, an fn of an impl or a handler (`[trait.impl]`,
    /// `[effect.handler]`).
    Delegation,
    DELEGATION
);

impl Delegation {
    /// The e. `None` when it is not written, which the parser reports.
    pub fn callee(&self) -> Option<Expr> {
        self.0.children().find_map(Expr::cast)
    }
}

ast_node!(
    /// `fn onto(to: Int, acc: List[Int]) -> List[Int] { ... }`, a statement of a block
    /// (`[fn.local]`). Its children are laid out as in [`FnDecl`].
    LocalFn,
    LOCAL_FN
);

impl LocalFn {
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, LOWER_NAME)
    }
    pub fn param_list(&self) -> Option<ParamList> {
        child(&self.0)
    }
    /// The `T` of `-> T`, as an untyped node.
    pub fn ret_type(&self) -> Option<SyntaxNode> {
        self.0
            .children()
            .find(|n| n.kind() == RET_TYPE)?
            .first_child()
    }
    pub fn body(&self) -> Option<BlockExpr> {
        child(&self.0)
    }
}

ast_node!(
    /// `loop onto(to:, acc: []) -> List[Int] { ... }` (`[fn.loop]`). The signature is laid out
    /// as in [`FnDecl`].
    LoopExpr,
    LOOP_EXPR
);

impl LoopExpr {
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, LOWER_NAME)
    }
    /// The elements in the parentheses, in the order written.
    pub fn params(&self) -> impl Iterator<Item = LoopParam> {
        self.0
            .children()
            .find(|n| n.kind() == LOOP_PARAM_LIST)
            .into_iter()
            .flat_map(|list| list.children().filter_map(LoopParam::cast))
    }
    /// The `T` of `-> T`, as an untyped node.
    pub fn ret_type(&self) -> Option<SyntaxNode> {
        self.0
            .children()
            .find(|n| n.kind() == RET_TYPE)?
            .first_child()
    }
    pub fn body(&self) -> Option<BlockExpr> {
        child(&self.0)
    }
}

ast_node!(
    /// `acc: []` `to:`, an element of the parentheses of a loop expression. Without a name, an
    /// element that is not one (E1101, reported by validation).
    LoopParam,
    LOOP_PARAM
);

impl LoopParam {
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, LOWER_NAME)
    }
    /// The initial value written after `:`. `None` for the shorthand `p:`, which starts `p`
    /// from the value of `p`.
    pub fn value(&self) -> Option<Expr> {
        self.0
            .children_with_tokens()
            .take_while(|e| e.kind() != EQ)
            .find_map(|e| Expr::cast(e.into_node()?))
    }
}

ast_node!(
    /// `(x: Int, f)`
    ParamList,
    PARAM_LIST
);

impl ParamList {
    pub fn params(&self) -> impl Iterator<Item = Param> {
        children(&self.0)
    }
}

/// The expression after the `=` directly under `node`.
fn after_eq(node: &SyntaxNode) -> Option<Expr> {
    node.children_with_tokens()
        .skip_while(|e| e.kind() != EQ)
        .find_map(|e| Expr::cast(e.into_node()?))
}

ast_node!(
    /// `x: Int` `x: Int = 1` `self` `(a, b): (Int, Int)`
    Param,
    PARAM
);

impl Param {
    pub fn is_self(&self) -> bool {
        token(&self.0, SELF_KW).is_some()
    }
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, LOWER_NAME)
    }
    /// A pattern written in place of the name: in an anonymous function and in an fn of an impl
    /// or a handler (`[fn.decl]`). An untyped node.
    pub fn pattern(&self) -> Option<SyntaxNode> {
        if self.name().is_some() || self.is_self() {
            return None;
        }
        self.0
            .children_with_tokens()
            .take_while(|e| !matches!(e.kind(), COLON | EQ))
            .find_map(|e| e.into_node())
    }
    /// An untyped node.
    pub fn ty(&self) -> Option<SyntaxNode> {
        self.0
            .children_with_tokens()
            .take_while(|e| e.kind() != EQ)
            .skip_while(|e| e.kind() != COLON)
            .find_map(|e| e.into_node())
    }
    /// The default value written after `=` (Experimental `default-arguments`, `[fn.args]`).
    pub fn default_value(&self) -> Option<Expr> {
        after_eq(&self.0)
    }
}

ast_node!(
    /// `{ a = 1⏎ a + 1 }`
    BlockExpr,
    BLOCK_EXPR
);

impl BlockExpr {
    pub fn stmts(&self) -> impl Iterator<Item = Stmt> {
        self.0.children().filter_map(Stmt::cast)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Stmt {
    Binding(Binding),
    EffectAlias(EffectAlias),
    LocalFn(LocalFn),
    Ensure(EnsureStmt),
    ScopedWith(ScopedWith),
    Expr(Expr),
}

impl Stmt {
    fn cast(node: SyntaxNode) -> Option<Self> {
        match node.kind() {
            BINDING => return Some(Stmt::Binding(Binding(node))),
            EFFECT_ALIAS => return Some(Stmt::EffectAlias(EffectAlias(node))),
            LOCAL_FN => return Some(Stmt::LocalFn(LocalFn(node))),
            ENSURE_STMT => return Some(Stmt::Ensure(EnsureStmt(node))),
            SCOPED_WITH => return Some(Stmt::ScopedWith(ScopedWith(node))),
            _ => {}
        }
        Expr::cast(node).map(Stmt::Expr)
    }
}

ast_node!(
    /// `pairs: List[(String, Int)] = Map.to_list(scores)`
    Binding,
    BINDING
);

impl Binding {
    /// Parsed as an expression; its shape as a pattern has already been checked.
    pub fn lhs(&self) -> Option<Expr> {
        self.0.children().next().and_then(Expr::cast)
    }
    pub fn ty(&self) -> Option<SyntaxNode> {
        let mut children = self.0.children().skip(1);
        token(&self.0, COLON).and_then(|_| children.next())
    }
    pub fn value(&self) -> Option<Expr> {
        let skip = if token(&self.0, COLON).is_some() {
            2
        } else {
            1
        };
        self.0.children().nth(skip).and_then(Expr::cast)
    }
}

ast_node!(
    /// `log <- Logger` (an effect alias, `[effect.use]`)
    EffectAlias,
    EFFECT_ALIAS
);

impl EffectAlias {
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, LOWER_NAME)
    }
    /// The effect, when the right side is one.
    pub fn path(&self) -> Option<Path> {
        child(&self.0)
    }
    /// Whether the right side is not an effect name (E1113, reported by validation).
    pub fn is_malformed(&self) -> bool {
        self.path().is_none() || self.0.children().any(|c| c.kind() == ERROR)
    }
}

ast_node!(
    /// `ensure c instead { b }` `ensure p = v where g instead { b }` (Experimental `ensure`,
    /// `[fn.ensure]`).
    EnsureStmt,
    ENSURE_STMT
);

impl EnsureStmt {
    /// Whether it is written with a pattern. A `:` after the pattern (E1101) counts too.
    pub fn is_pattern_form(&self) -> bool {
        token(&self.0, EQ).is_some() || self.type_error().is_some()
    }
    /// The pattern of the pattern form, parsed as an expression as [`Binding::lhs`] is. `None`
    /// when nothing is written before the `=` or the `:` (`ensure = v instead { b }`, E1102).
    pub fn pattern(&self) -> Option<Expr> {
        let end = match self.type_error() {
            Some(ty) => ty.text_range().start(),
            None => token(&self.0, EQ)?.text_range().start(),
        };
        self.0
            .children()
            .take_while(|n| n.text_range().end() <= end)
            .find_map(Expr::cast)
    }
    /// The condition of the Bool form, or the value of the pattern form.
    pub fn value(&self) -> Option<Expr> {
        let start = if self.is_pattern_form() {
            token(&self.0, EQ)?.text_range().end()
        } else {
            self.0.text_range().start()
        };
        let end = self
            .instead_token()
            .map_or(self.0.text_range().end(), |t| t.text_range().start());
        self.0
            .children()
            .filter(|n| n.text_range().start() >= start && n.text_range().end() <= end)
            .find_map(Expr::cast)
    }
    /// `where g`, the guard of the pattern form.
    pub fn guard(&self) -> Option<SyntaxNode> {
        self.0.children().find(|n| n.kind() == MATCH_GUARD)
    }
    /// The word `instead`. A RESERVED_KW without the feature `ensure`.
    pub fn instead_token(&self) -> Option<SyntaxToken> {
        self.0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.text() == "instead")
    }
    /// The block after `instead`, or what was read in its place. `None` without the word
    /// `instead` (E1101), also when a block is written (`ensure c { b }`).
    pub fn instead(&self) -> Option<Expr> {
        let start = self.instead_token()?.text_range().end();
        self.0
            .children()
            .filter(|n| n.text_range().start() >= start)
            .find_map(Expr::cast)
    }
    /// The type written after the pattern, with its `:` (E1101).
    fn type_error(&self) -> Option<SyntaxNode> {
        self.0
            .children()
            .find(|n| n.kind() == ERROR && n.first_token().is_some_and(|t| t.kind() == COLON))
    }
}

ast_node!(
    /// `scoped with hits = State(0)` (Experimental `scoped-with`, `[fn.block]`).
    ScopedWith,
    SCOPED_WITH
);

/// Only the main expressions are typed; the rest go in `Other`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Expr {
    Literal(Literal),
    NameRef(NameRef),
    BinExpr(BinExpr),
    CallExpr(CallExpr),
    BlockExpr(BlockExpr),
    IfExpr(IfExpr),
    Other(SyntaxNode),
}

impl Expr {
    pub fn cast(node: SyntaxNode) -> Option<Self> {
        Some(match node.kind() {
            LITERAL | STRING => Expr::Literal(Literal(node)),
            NAME_REF => Expr::NameRef(NameRef(node)),
            BIN_EXPR => Expr::BinExpr(BinExpr(node)),
            CALL_EXPR => Expr::CallExpr(CallExpr(node)),
            BLOCK_EXPR => Expr::BlockExpr(BlockExpr(node)),
            IF_EXPR => Expr::IfExpr(IfExpr(node)),
            PATH_EXPR | UNDERSCORE_EXPR | UNIT_EXPR | PAREN_EXPR | TUPLE_EXPR | LIST_EXPR
            | REST_EXPR | FIELD_EXPR | PREFIX_EXPR | DIVERT_EXPR | REJOIN_EXPR | USE_EXPR
            | FAIL_EXPR | ASSERT_EXPR | MATCH_EXPR | WITH_EXPR | ESCAPE_EXPR | LAMBDA_EXPR
            | LOOP_EXPR | FOR_EXPR | BREAK_EXPR | PROVIDE_EXPR | MARKUP_ELEMENT
            | MARKUP_FRAGMENT => Expr::Other(node),
            _ => return None,
        })
    }

    pub fn syntax(&self) -> &SyntaxNode {
        match self {
            Expr::Literal(e) => e.syntax(),
            Expr::NameRef(e) => e.syntax(),
            Expr::BinExpr(e) => e.syntax(),
            Expr::CallExpr(e) => e.syntax(),
            Expr::BlockExpr(e) => e.syntax(),
            Expr::IfExpr(e) => e.syntax(),
            Expr::Other(node) => node,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Literal(SyntaxNode);

impl Literal {
    pub fn is_string(&self) -> bool {
        self.0.kind() == STRING
    }
    /// `None` for a string.
    pub fn number(&self) -> Option<SyntaxToken> {
        self.0
            .first_token()
            .filter(|t| matches!(t.kind(), INT | FLOAT))
    }
    pub fn syntax(&self) -> &SyntaxNode {
        &self.0
    }
}

ast_node!(
    /// `count` `MAX_SIZE` `self`
    NameRef,
    NAME_REF
);

impl NameRef {
    pub fn token(&self) -> Option<SyntaxToken> {
        self.0.first_token()
    }
}

ast_node!(
    /// `a + b`
    BinExpr,
    BIN_EXPR
);

impl BinExpr {
    pub fn lhs(&self) -> Option<Expr> {
        self.0.children().next().and_then(Expr::cast)
    }
    pub fn rhs(&self) -> Option<Expr> {
        self.0.children().nth(1).and_then(Expr::cast)
    }
    pub fn op(&self) -> Option<SyntaxToken> {
        self.0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| !t.kind().is_trivia())
    }
}

ast_node!(
    /// `f(x, port: 5432)`
    CallExpr,
    CALL_EXPR
);

impl CallExpr {
    pub fn callee(&self) -> Option<Expr> {
        self.0.children().next().and_then(Expr::cast)
    }
    /// The `user` of `User(name: "b", ..user)`.
    pub fn spread(&self) -> Option<Expr> {
        self.0
            .children()
            .find(|n| n.kind() == ARG_LIST)?
            .children()
            .find(|n| n.kind() == SPREAD_ARG)?
            .first_child()
            .and_then(Expr::cast)
    }

    /// Positional arguments are expressions, named ones NAMED_ARG, and a trailing `..expr`
    /// SPREAD_ARG.
    pub fn args(&self) -> impl Iterator<Item = SyntaxNode> {
        self.0
            .children()
            .find(|n| n.kind() == ARG_LIST)
            .into_iter()
            .flat_map(|list| list.children())
    }
}

ast_node!(
    /// `if c { a } else { b }`
    IfExpr,
    IF_EXPR
);

impl IfExpr {
    pub fn condition(&self) -> Option<Expr> {
        self.0.children().next().and_then(Expr::cast)
    }
    pub fn then_branch(&self) -> Option<BlockExpr> {
        child(&self.0)
    }
    /// A block, or the IfExpr of `else if`.
    pub fn else_branch(&self) -> Option<Expr> {
        token(&self.0, ELSE_KW)?;
        self.0.children().skip(2).find_map(Expr::cast)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn source_file(src: &str) -> SourceFile {
        let parse = parse(src);
        assert!(parse.diagnostics().is_empty(), "{}", parse.debug_dump());
        parse.tree()
    }

    #[test]
    fn fn_宣言の名前と引数と本体() {
        let file = source_file(
            "pub fn find(id: Int, self) -> User fails NotFound uses { Users } { todo() }\n@external(js, \"tick\")\nsuspend fn tick()",
        );
        let fns: Vec<_> = file.fn_decls().collect();
        assert_eq!(fns.len(), 2);

        let find = &fns[0];
        assert!(find.is_pub() && !find.is_suspend());
        assert_eq!(find.name().unwrap().text(), "find");
        let params: Vec<_> = find.param_list().unwrap().params().collect();
        assert_eq!(params[0].name().unwrap().text(), "id");
        assert_eq!(params[0].ty().unwrap().text().to_string(), "Int");
        assert!(params[1].is_self());
        assert_eq!(find.ret_type().unwrap().text().to_string(), "User");
        assert!(find.body().is_some());

        let tick = &fns[1];
        assert!(tick.is_suspend() && !tick.is_pub());
        assert!(tick.body().is_none());
    }

    #[test]
    fn 文と式() {
        let file = source_file(
            "fn f() {\n  pairs: List[Int] = g(x, port: 1)\n  if a > 0 { 1 } else if b { 2 }\n  count + 1\n}",
        );
        let body = file.fn_decls().next().unwrap().body().unwrap();
        let stmts: Vec<_> = body.stmts().collect();
        assert_eq!(stmts.len(), 3);

        let Stmt::Binding(binding) = &stmts[0] else {
            panic!("expected a binding")
        };
        assert!(matches!(binding.lhs(), Some(Expr::NameRef(_))));
        assert_eq!(binding.ty().unwrap().text().to_string(), "List[Int]");
        let Some(Expr::CallExpr(call)) = binding.value() else {
            panic!("expected a call")
        };
        assert_eq!(call.callee().unwrap().syntax().text().to_string(), "g");
        assert_eq!(call.args().count(), 2);

        let Stmt::Expr(Expr::IfExpr(if_expr)) = &stmts[1] else {
            panic!("expected `if`")
        };
        assert!(matches!(if_expr.condition(), Some(Expr::BinExpr(_))));
        assert!(if_expr.then_branch().is_some());
        assert!(matches!(if_expr.else_branch(), Some(Expr::IfExpr(_))));

        let Stmt::Expr(Expr::BinExpr(bin)) = &stmts[2] else {
            panic!("expected a binary expression")
        };
        assert_eq!(bin.op().unwrap().text(), "+");
        assert!(matches!(bin.lhs(), Some(Expr::NameRef(_))));
        let Some(Expr::Literal(one)) = bin.rhs() else {
            panic!("expected a literal")
        };
        assert_eq!(one.number().unwrap().text(), "1");
    }

    #[test]
    fn import_と型引数と式の種類() {
        let file = source_file(
            "import Data.Json\nfn id[A](x: A) -> A {\n  { x }\n  \"s\"\n  [x]\n}\nfn g() { 1 }",
        );
        let imports: Vec<_> = file.imports().collect();
        assert_eq!(imports.len(), 1);

        let fns: Vec<_> = file.fn_decls().collect();
        assert_eq!(fns[0].type_params().unwrap().text().to_string(), "[A]");
        assert!(fns[1].type_params().is_none());

        let stmts: Vec<_> = fns[0].body().unwrap().stmts().collect();
        assert!(matches!(&stmts[0], Stmt::Expr(Expr::BlockExpr(_))));
        let Stmt::Expr(Expr::Literal(string)) = &stmts[1] else {
            panic!("expected a string literal")
        };
        assert!(string.is_string());
        let Stmt::Expr(Expr::Other(list)) = &stmts[2] else {
            panic!("expected a list as an untyped expression")
        };
        assert_eq!(list.kind(), LIST_EXPR);

        let Some(Stmt::Expr(Expr::Literal(one))) = fns[1].body().unwrap().stmts().next() else {
            panic!("expected a number literal")
        };
        assert!(!one.is_string());
    }

    #[test]
    fn 名前の参照はその名前のトークンを返す() {
        let file = source_file("fn f() { count }");
        let Some(Stmt::Expr(Expr::NameRef(name))) = file
            .fn_decls()
            .next()
            .unwrap()
            .body()
            .unwrap()
            .stmts()
            .next()
        else {
            panic!("expected a name")
        };
        assert_eq!(name.token().unwrap().text(), "count");
    }
}
