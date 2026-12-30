//! Typed AST for declarations (spec 17.3).

use super::{AstNode, BlockExpr, Expr, FnDecl, ParamList, child, children, token};
use crate::SyntaxKind::*;
use crate::{SyntaxNode, SyntaxToken};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Item {
    Import(Import),
    Fn(FnDecl),
    Type(TypeDecl),
    Enum(EnumDecl),
    Error(ErrorDecl),
    Const(ConstDecl),
    Effect(EffectDecl),
    Handler(HandlerDecl),
    Layer(LayerDecl),
    Trait(TraitDecl),
    Impl(ImplDecl),
}

impl Item {
    pub fn cast(node: SyntaxNode) -> Option<Self> {
        Some(match node.kind() {
            IMPORT => Item::Import(Import(node)),
            FN_DECL => Item::Fn(FnDecl::cast(node)?),
            TYPE_DECL => Item::Type(TypeDecl(node)),
            ENUM_DECL => Item::Enum(EnumDecl(node)),
            ERROR_DECL => Item::Error(ErrorDecl(node)),
            CONST_DECL => Item::Const(ConstDecl(node)),
            EFFECT_DECL => Item::Effect(EffectDecl(node)),
            HANDLER_DECL => Item::Handler(HandlerDecl(node)),
            LAYER_DECL => Item::Layer(LayerDecl(node)),
            TRAIT_DECL => Item::Trait(TraitDecl(node)),
            IMPL_DECL => Item::Impl(ImplDecl(node)),
            _ => return None,
        })
    }

    pub fn syntax(&self) -> &SyntaxNode {
        match self {
            Item::Import(it) => it.syntax(),
            Item::Fn(it) => it.syntax(),
            Item::Type(it) => it.syntax(),
            Item::Enum(it) => it.syntax(),
            Item::Error(it) => it.syntax(),
            Item::Const(it) => it.syntax(),
            Item::Effect(it) => it.syntax(),
            Item::Handler(it) => it.syntax(),
            Item::Layer(it) => it.syntax(),
            Item::Trait(it) => it.syntax(),
            Item::Impl(it) => it.syntax(),
        }
    }
}

/// A declaration with annotations, doc comments and `pub`.
pub trait HasAttrs: AstNode {
    fn annotations(&self) -> impl Iterator<Item = Annotation> {
        children(self.syntax())
    }
    /// One token per line, with the `##` still included.
    fn doc_comments(&self) -> impl Iterator<Item = SyntaxToken> {
        self.syntax()
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| t.kind() == DOC_COMMENT)
    }
    fn is_pub(&self) -> bool {
        token(self.syntax(), PUB_KW).is_some()
    }
    fn is_opaque(&self) -> bool {
        token(self.syntax(), OPAQUE_KW).is_some()
    }
    fn has_annotation(&self, name: &str) -> bool {
        self.annotations()
            .any(|a| a.name().is_some_and(|n| n.text() == name))
    }
}

macro_rules! has_attrs {
    ($($name:ident),*) => { $(impl HasAttrs for $name {})* };
}

has_attrs!(
    FnDecl,
    TypeDecl,
    EnumDecl,
    ErrorDecl,
    ConstDecl,
    EffectDecl,
    HandlerDecl,
    LayerDecl,
    TraitDecl,
    ImplDecl,
    OpSig,
    MemberSig,
    Field,
    Variant
);

/// The first name token after the keyword.
fn name(node: &SyntaxNode) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| matches!(t.kind(), LOWER_NAME | TYPE_NAME | UPPER_NAME))
}

fn paths(node: &SyntaxNode) -> impl Iterator<Item = Path> {
    children(node)
}

ast_node!(
    /// `import Data.Json.{Json, decode}`
    Import,
    IMPORT
);

impl Import {
    pub fn path(&self) -> Option<Path> {
        child(&self.0)
    }
    /// The names imported with `.{...}`; empty without `.{...}`.
    pub fn names(&self) -> impl Iterator<Item = SyntaxToken> {
        self.0
            .children()
            .find(|n| n.kind() == IMPORT_LIST)
            .into_iter()
            .flat_map(|list| list.children_with_tokens())
            .filter_map(|e| e.into_token())
            .filter(|t| matches!(t.kind(), LOWER_NAME | TYPE_NAME | UPPER_NAME))
    }
}

ast_node!(
    /// `Http.Client`
    Path,
    PATH
);

impl Path {
    pub fn segments(&self) -> impl Iterator<Item = SyntaxToken> {
        self.0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| t.kind() == TYPE_NAME)
    }
}

ast_node!(
    /// `@external(js, "Math.sin")`
    Annotation,
    ANNOTATION
);

impl Annotation {
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, LOWER_NAME)
    }
    /// The argument nodes (ANNOT_ARG).
    pub fn args(&self) -> impl Iterator<Item = SyntaxNode> {
        self.0
            .children()
            .find(|n| n.kind() == ANNOT_ARG_LIST)
            .into_iter()
            .flat_map(|list| list.children())
    }
}

ast_node!(
    /// `type User(id: Int) derive Eq`
    TypeDecl,
    TYPE_DECL
);

impl TypeDecl {
    pub fn name(&self) -> Option<SyntaxToken> {
        name(&self.0)
    }
    /// `None` for an `@external` type.
    pub fn field_list(&self) -> Option<FieldList> {
        child(&self.0)
    }
    pub fn derive(&self) -> Option<DeriveClause> {
        child(&self.0)
    }
}

ast_node!(
    /// `error NotFound(id: Int)`
    ErrorDecl,
    ERROR_DECL
);

impl ErrorDecl {
    pub fn name(&self) -> Option<SyntaxToken> {
        name(&self.0)
    }
    pub fn field_list(&self) -> Option<FieldList> {
        child(&self.0)
    }
    pub fn derive(&self) -> Option<DeriveClause> {
        child(&self.0)
    }
}

ast_node!(
    /// `enum Shape { ... }`
    EnumDecl,
    ENUM_DECL
);

impl EnumDecl {
    pub fn name(&self) -> Option<SyntaxToken> {
        name(&self.0)
    }
    pub fn variants(&self) -> impl Iterator<Item = Variant> {
        self.0
            .children()
            .find(|n| n.kind() == VARIANT_LIST)
            .into_iter()
            .flat_map(|list| children(&list).collect::<Vec<_>>())
    }
    pub fn derive(&self) -> Option<DeriveClause> {
        child(&self.0)
    }
}

ast_node!(
    /// `Circle(radius: Float)` `Rect(Float, Float)` `Empty`
    Variant,
    VARIANT
);

impl Variant {
    pub fn name(&self) -> Option<SyntaxToken> {
        name(&self.0)
    }
    pub fn field_list(&self) -> Option<FieldList> {
        child(&self.0)
    }
    /// The type nodes of unnamed fields.
    pub fn tuple_fields(&self) -> impl Iterator<Item = SyntaxNode> {
        self.0
            .children()
            .find(|n| n.kind() == TUPLE_FIELD_LIST)
            .into_iter()
            .flat_map(|list| list.children())
    }
}

ast_node!(
    /// `(id: Int, name: String)`
    FieldList,
    FIELD_LIST
);

impl FieldList {
    pub fn fields(&self) -> impl Iterator<Item = Field> {
        children(&self.0)
    }
}

ast_node!(
    /// `@json("n") name: String`
    Field,
    FIELD
);

impl Field {
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, LOWER_NAME)
    }
    pub fn ty(&self) -> Option<SyntaxNode> {
        self.0
            .children_with_tokens()
            .take_while(|e| e.kind() != EQ)
            .filter_map(|e| e.into_node())
            .find(|n| n.kind() != ANNOTATION)
    }
}

ast_node!(
    /// `derive Eq, Show`
    DeriveClause,
    DERIVE_CLAUSE
);

impl DeriveClause {
    pub fn traits(&self) -> impl Iterator<Item = Path> {
        paths(&self.0)
    }
}

ast_node!(
    /// `const MAX_RETRY: Int = 3`
    ConstDecl,
    CONST_DECL
);

impl ConstDecl {
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, UPPER_NAME)
    }
    pub fn ty(&self) -> Option<SyntaxNode> {
        token(&self.0, COLON)?;
        self.0.children().find(|n| n.kind() != ANNOTATION)
    }
    pub fn value(&self) -> Option<Expr> {
        self.0.children().filter_map(Expr::cast).last()
    }
}

ast_node!(
    /// `effect Clock { ... }`
    EffectDecl,
    EFFECT_DECL
);

impl EffectDecl {
    pub fn name(&self) -> Option<SyntaxToken> {
        name(&self.0)
    }
    /// The type parameter list (`[S]` in `effect State[S]`, spec 8.1).
    pub fn type_params(&self) -> Option<SyntaxNode> {
        self.0.children().find(|n| n.kind() == TYPE_PARAM_LIST)
    }
    pub fn ops(&self) -> impl Iterator<Item = OpSig> {
        items(&self.0)
    }
    /// The handler members (`handler Open(path: String): ReadFile`, `[effect.decl]`).
    pub fn members(&self) -> impl Iterator<Item = MemberSig> {
        items(&self.0)
    }
    /// `of Console` of a label (an effect declared `of` another).
    pub fn label(&self) -> Option<EffectLabel> {
        child(&self.0)
    }
}

ast_node!(
    /// `of Console`: the effect a label stands for.
    EffectLabel,
    EFFECT_LABEL
);

impl EffectLabel {
    /// The effect after `of`.
    pub fn base(&self) -> Option<Path> {
        child(&self.0)
    }
    /// The type argument list of the base (`[Int]` in `of State[Int]`).
    pub fn base_type_args(&self) -> Option<SyntaxNode> {
        self.0.children().find(|n| n.kind() == TYPE_ARG_LIST)
    }
}

ast_node!(
    /// An effect operation. `suspend fn sleep(ms: Int) -> ()`
    OpSig,
    OP_SIG
);

impl OpSig {
    pub fn is_suspend(&self) -> bool {
        token(&self.0, SUSPEND_KW).is_some()
    }
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, LOWER_NAME)
    }
    /// The type parameter list (`[A]` in `fn fork[A](...)`, spec 8.1, 17.3).
    pub fn type_params(&self) -> Option<SyntaxNode> {
        self.0.children().find(|n| n.kind() == TYPE_PARAM_LIST)
    }
    pub fn param_list(&self) -> Option<ParamList> {
        child(&self.0)
    }
    pub fn ret_type(&self) -> Option<SyntaxNode> {
        self.0
            .children()
            .find(|n| n.kind() == RET_TYPE)?
            .first_child()
    }
}

ast_node!(
    /// A handler member of an effect. `suspend handler Open(path: String): ReadFile fails E`
    MemberSig,
    MEMBER_SIG
);

impl MemberSig {
    pub fn is_suspend(&self) -> bool {
        token(&self.0, SUSPEND_KW).is_some()
    }
    /// Whether it is a `dyn handler` member (Experimental `dyn-handler`, `[effect.dyn-handler]`).
    pub fn is_dyn(&self) -> bool {
        has_dyn_mark(&self.0)
    }
    /// Whether it is a static `handler` member (Experimental `dyn-handler`): no parentheses.
    pub fn is_static(&self) -> bool {
        !self.is_dyn() && !self.is_suspend() && self.param_list().is_none()
    }
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, TYPE_NAME)
    }
    pub fn param_list(&self) -> Option<ParamList> {
        child(&self.0)
    }
    /// The effects after `:`, which the handler implements, joined by `+`
    /// (`ReadFile + WriteFile`, `[grammar.decl]`).
    pub fn effects(&self) -> impl Iterator<Item = HandlerEffect> {
        self.0.children().filter_map(HandlerEffect::cast)
    }
}

ast_node!(
    /// One effect after the `:` of a handler or a handler member. `State[Int]`
    HandlerEffect,
    HANDLER_EFFECT
);

impl HandlerEffect {
    pub fn path(&self) -> Option<Path> {
        child(&self.0)
    }
    /// The type argument list (`[Int]` in `State[Int]`, spec 8.1).
    pub fn type_args(&self) -> Option<SyntaxNode> {
        self.0.children().find(|n| n.kind() == TYPE_ARG_LIST)
    }
}

ast_node!(
    /// `handler PostgresUsers(conn: Connection): Users { ... }`
    HandlerDecl,
    HANDLER_DECL
);

impl HandlerDecl {
    pub fn name(&self) -> Option<SyntaxToken> {
        name(&self.0)
    }
    /// The type parameters (`[K: Eq, V]` of `handler InMemoryRepo[K: Eq, V]`,
    /// `[effect.handler]`).
    pub fn type_param_list(&self) -> Option<SyntaxNode> {
        self.0.children().find(|n| n.kind() == TYPE_PARAM_LIST)
    }
    pub fn field_list(&self) -> Option<FieldList> {
        child(&self.0)
    }
    /// Whether it is a `dyn handler`, or the implementation of a `dyn handler` member
    /// (Experimental `dyn-handler`, `[effect.dyn-handler]`).
    pub fn is_dyn(&self) -> bool {
        has_dyn_mark(&self.0)
    }
    /// `suspend` before a `dyn handler` (E4017).
    pub fn suspend_token(&self) -> Option<SyntaxToken> {
        token(&self.0, SUSPEND_KW)
    }
    /// The parameters of a `dyn handler`.
    pub fn dyn_params(&self) -> Option<ParamList> {
        child(&self.0)
    }
    /// The body of a `dyn handler`.
    pub fn dyn_body(&self) -> Option<BlockExpr> {
        child(&self.0)
    }
    /// The error set of the fails clause of a `dyn handler`.
    pub fn fails(&self) -> Option<SyntaxNode> {
        self.0.children().find(|n| n.kind() == FAILS_CLAUSE)
    }
    /// Whether it is the implementation of a static `handler` member (Experimental
    /// `dyn-handler`): `handler M { ... }` inside a handler or `provide`.
    pub fn is_static_member(&self) -> bool {
        !self.is_dyn()
            && self.0.parent().is_some_and(|p| p.kind() == ITEM_LIST)
            && token(&self.0, COLON).is_none()
            && self.effects().next().is_none()
            && self.has_body()
    }
    /// The effects after `:`, joined by `+` (`Query + Execute`, `[effect.handler]`).
    pub fn effects(&self) -> impl Iterator<Item = HandlerEffect> {
        self.0.children().filter_map(HandlerEffect::cast)
    }
    /// Whether it has a body. Only a built-in handler (`@intrinsic`) has none
    /// (`[kw.annotation]`).
    pub fn has_body(&self) -> bool {
        self.0.children().any(|n| n.kind() == ITEM_LIST)
    }
    /// Whether it implements nothing: it has no body, or its body is only an init without a
    /// block, which declares the parameters of the init. Only a built-in handler is written so
    /// (`Task.Background`, `[kw.annotation]`).
    pub fn declares_only(&self) -> bool {
        if self.is_dyn() {
            return self.dyn_body().is_none();
        }
        let Some(list) = self.0.children().find(|n| n.kind() == ITEM_LIST) else {
            return true;
        };
        list.children()
            .all(|n| n.kind() == HANDLER_INIT && item_block(&self.0, HANDLER_INIT).is_none())
    }
    pub fn init(&self) -> Option<BlockExpr> {
        item_block(&self.0, HANDLER_INIT)
    }
    /// The parameters of init (`init(binding: String) { ... }`). `None` without parentheses.
    pub fn init_params(&self) -> Option<ParamList> {
        let list = self.0.children().find(|n| n.kind() == ITEM_LIST)?;
        child(&list.children().find(|n| n.kind() == HANDLER_INIT)?)
    }
    pub fn release(&self) -> Option<BlockExpr> {
        item_block(&self.0, HANDLER_RELEASE)
    }
    /// The operation implementations.
    pub fn fns(&self) -> impl Iterator<Item = FnDecl> {
        items(&self.0)
    }
    /// The inner handlers, which implement handler members (`[effect.handler]`).
    pub fn inner_handlers(&self) -> impl Iterator<Item = HandlerDecl> {
        items(&self.0)
    }
}

ast_node!(
    /// `provide { fn now() { at }⏎ release { () } }` (Experimental `dyn-handler`,
    /// `[effect.dyn-handler]`).
    ProvideExpr,
    PROVIDE_EXPR
);

impl ProvideExpr {
    /// The word `provide`.
    pub fn provide_token(&self) -> Option<SyntaxToken> {
        self.0.first_token()
    }
    /// The operation implementations.
    pub fn fns(&self) -> impl Iterator<Item = FnDecl> {
        items(&self.0)
    }
    /// The implementations of handler members.
    pub fn inner_handlers(&self) -> impl Iterator<Item = HandlerDecl> {
        items(&self.0)
    }
    /// The HANDLER_RELEASE nodes. More than one is E4020.
    pub fn releases(&self) -> impl Iterator<Item = SyntaxNode> {
        let list = self.0.children().find(|n| n.kind() == ITEM_LIST);
        let items = list.into_iter().flat_map(|l| l.children());
        items.filter(|n| n.kind() == HANDLER_RELEASE)
    }
    pub fn release(&self) -> Option<BlockExpr> {
        item_block(&self.0, HANDLER_RELEASE)
    }
}

fn has_dyn_mark(node: &SyntaxNode) -> bool {
    node.children().any(|n| n.kind() == DYN_MARK)
}

ast_node!(
    /// `layer AppLive { EnvConfig⏎ ConsoleLogger }`
    LayerDecl,
    LAYER_DECL
);

impl LayerDecl {
    pub fn name(&self) -> Option<SyntaxToken> {
        name(&self.0)
    }
    /// The parameters of the layer (`(db_url: String, kv: String)`, `[effect.layer]`).
    pub fn param_list(&self) -> Option<ParamList> {
        child(&self.0)
    }
    /// The handlers, handler members, and layers listed, with their arguments.
    pub fn members(&self) -> impl Iterator<Item = Supply> {
        items(&self.0)
    }
}

/// A handler, a layer, an effect, a label or a handler member named as an item of `with` or `layer`, or on
/// the right of `by`: a PATH, or a SUPPLY when the arguments of init are written
/// (`WorkerKv(binding: "KV")`) or it opens a handler member of a capability (`fs.Open(path)`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Supply(SyntaxNode);

impl AstNode for Supply {
    fn can_cast(kind: crate::SyntaxKind) -> bool {
        matches!(kind, PATH | SUPPLY)
    }
    fn cast(node: SyntaxNode) -> Option<Self> {
        Self::can_cast(node.kind()).then(|| Self(node))
    }
    fn syntax(&self) -> &SyntaxNode {
        &self.0
    }
}

impl Supply {
    pub fn path(&self) -> Option<Path> {
        match self.0.kind() {
            PATH => Path::cast(self.0.clone()),
            _ => child(&self.0),
        }
    }
    /// For a handler member of a capability (`fs.Open(path)`, `[effect.with]`), the name of the
    /// capability variable and of the member.
    pub fn cap_member(&self) -> Option<(SyntaxToken, Option<SyntaxToken>)> {
        let node = self.0.children().find(|n| n.kind() == CAP_MEMBER)?;
        Some((token(&node, LOWER_NAME)?, token(&node, TYPE_NAME)))
    }
    /// The ARG_LIST of the arguments of init. `None` without parentheses.
    pub fn arg_list(&self) -> Option<SyntaxNode> {
        self.0.children().find(|n| n.kind() == ARG_LIST)
    }
    /// The TYPE_ARG_LIST of the type arguments (`Memory[Int]`, `State[Int]` right of `by`).
    /// `None` without brackets.
    pub fn type_args(&self) -> Option<SyntaxNode> {
        self.0.children().find(|n| n.kind() == TYPE_ARG_LIST)
    }
}

ast_node!(
    /// `trait Ord: Eq { ... }`
    TraitDecl,
    TRAIT_DECL
);

impl TraitDecl {
    pub fn name(&self) -> Option<SyntaxToken> {
        name(&self.0)
    }
    /// The `Eq` in `trait Ord: Eq`.
    pub fn supertraits(&self) -> impl Iterator<Item = Path> {
        paths(&self.0)
    }
    pub fn fns(&self) -> impl Iterator<Item = FnDecl> {
        items(&self.0)
    }
}

ast_node!(
    /// `impl User: Show { ... }`
    ImplDecl,
    IMPL_DECL
);

impl ImplDecl {
    /// The trait after `:`.
    pub fn trait_ref(&self) -> Option<Path> {
        child(&self.0)
    }
    /// The IMPL_TYPE before `:`, with its type parameters (`Map[K: Eq, V: Eq]`).
    pub fn self_ty(&self) -> Option<SyntaxNode> {
        self.0.children().find(|n| n.kind() == IMPL_TYPE)
    }
    /// The type name of [`Self::self_ty`] (`Map`).
    pub fn self_path(&self) -> Option<Path> {
        child(&self.self_ty()?)
    }
    /// The type parameters of [`Self::self_ty`] (`[K: Eq, V: Eq]`).
    pub fn type_params(&self) -> Option<SyntaxNode> {
        self.self_ty()?
            .children()
            .find(|n| n.kind() == TYPE_PARAM_LIST)
    }
    pub fn fns(&self) -> impl Iterator<Item = FnDecl> {
        items(&self.0)
    }
}

/// Items inside a declaration body (ITEM_LIST).
fn items<N: AstNode>(node: &SyntaxNode) -> impl Iterator<Item = N> {
    node.children()
        .find(|n| n.kind() == ITEM_LIST)
        .into_iter()
        .flat_map(|list| children(&list).collect::<Vec<_>>())
}

/// The `init` or `release` block of a handler.
fn item_block(node: &SyntaxNode, kind: crate::SyntaxKind) -> Option<BlockExpr> {
    let list = node.children().find(|n| n.kind() == ITEM_LIST)?;
    child(&list.children().find(|n| n.kind() == kind)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn items(src: &str) -> Vec<Item> {
        let parse = parse(src);
        assert!(parse.diagnostics().is_empty(), "{}", parse.debug_dump());
        parse.tree().items().collect()
    }

    fn text(t: Option<SyntaxToken>) -> String {
        t.map(|t| t.text().to_owned()).unwrap_or_default()
    }

    #[test]
    fn import_と注釈とドキュメントコメント() {
        let items = items(
            "import Data.Json.{Json, decode}\n## 足す\n## 2行目\n@external(js, \"add\")\npub fn add(x: Int) -> Int",
        );
        let Item::Import(import) = &items[0] else {
            panic!("expected `import`")
        };
        let segments: Vec<_> = import
            .path()
            .unwrap()
            .segments()
            .map(|t| t.to_string())
            .collect();
        assert_eq!(segments, ["Data", "Json"]);
        let names: Vec<_> = import.names().map(|t| t.to_string()).collect();
        assert_eq!(names, ["Json", "decode"]);

        let Item::Fn(add) = &items[1] else {
            panic!("expected `fn`")
        };
        assert!(add.is_pub() && add.has_annotation("external"));
        assert_eq!(add.annotations().next().unwrap().args().count(), 2);
        let docs: Vec<_> = add.doc_comments().map(|t| t.to_string()).collect();
        assert_eq!(docs, ["## 足す", "## 2行目"]);
    }

    #[test]
    fn データの宣言() {
        let items = items(
            "pub opaque type User(id: Int, name: String)\n  derive Eq, Show\nenum Shape {\n  Circle(radius: Float)\n  Rect(Float, Float)\n  Empty\n}\nerror NotFound(id: Int) derive Eq, Show\nconst MAX: Int = 3",
        );
        let Item::Type(user) = &items[0] else {
            panic!("expected `type`")
        };
        assert!(user.is_pub() && user.is_opaque());
        assert_eq!(text(user.name()), "User");
        let fields: Vec<_> = user.field_list().unwrap().fields().collect();
        assert_eq!(text(fields[1].name()), "name");
        assert_eq!(fields[1].ty().unwrap().text().to_string(), "String");
        assert_eq!(user.derive().unwrap().traits().count(), 2);

        let Item::Enum(shape) = &items[1] else {
            panic!("expected `enum`")
        };
        let variants: Vec<_> = shape.variants().collect();
        assert_eq!(variants.len(), 3);
        assert_eq!(variants[0].field_list().unwrap().fields().count(), 1);
        assert_eq!(variants[1].tuple_fields().count(), 2);
        assert!(variants[2].field_list().is_none());

        let Item::Error(not_found) = &items[2] else {
            panic!("expected `error`")
        };
        assert_eq!(text(not_found.name()), "NotFound");
        assert_eq!(not_found.derive().unwrap().traits().count(), 2);

        let Item::Const(max) = &items[3] else {
            panic!("expected `const`")
        };
        assert_eq!(text(max.name()), "MAX");
        assert_eq!(max.ty().unwrap().text().to_string(), "Int");
        assert!(matches!(max.value(), Some(Expr::Literal(_))));
    }

    #[test]
    fn derive_の前のドキュメントコメントは型に付かない() {
        let items = items(
            "## 利用者\ntype User(id: Int)\n  # 比較\n\n  ## 導出\n  derive Eq, Show\nenum Color {\n  Red\n}\n  # 表示\n  derive Show\nerror Down(message: String)\n  derive Show",
        );
        let Item::Type(user) = &items[0] else {
            panic!("expected `type`")
        };
        let docs: Vec<_> = user.doc_comments().map(|t| t.to_string()).collect();
        assert_eq!(docs, ["## 利用者"]);
        assert_eq!(user.derive().unwrap().traits().count(), 2);

        let Item::Enum(e) = &items[1] else {
            panic!("expected `enum`")
        };
        assert_eq!(e.derive().unwrap().traits().count(), 1);

        let Item::Error(down) = &items[2] else {
            panic!("expected `error`")
        };
        assert_eq!(down.derive().unwrap().traits().count(), 1);
    }

    #[test]
    fn 効果とハンドラ() {
        let items = items(
            "effect Clock {\n  suspend fn sleep(ms: Int) -> ()\n  fn now() -> Instant\n}\nhandler Pg(conn: Conn): Users {\n  init { Self(conn: open()) }\n  release { close(self.conn) }\n  fn find(id) { 1 }\n}\nlayer App { Env, Pg }",
        );
        let Item::Effect(clock) = &items[0] else {
            panic!("expected `effect`")
        };
        let ops: Vec<_> = clock.ops().collect();
        assert!(ops[0].is_suspend() && !ops[1].is_suspend());
        assert_eq!(ops[1].ret_type().unwrap().text().to_string(), "Instant");

        let Item::Handler(pg) = &items[1] else {
            panic!("expected `handler`")
        };
        let effects: Vec<_> = pg.effects().collect();
        assert_eq!(effects.len(), 1);
        assert_eq!(
            effects[0].path().unwrap().syntax().text().to_string(),
            "Users"
        );
        assert!(pg.init().is_some() && pg.release().is_some());
        assert_eq!(text(pg.fns().next().unwrap().name()), "find");

        let Item::Layer(app) = &items[2] else {
            panic!("expected `layer`")
        };
        assert_eq!(app.members().count(), 2);
    }

    #[test]
    fn トレイトと実装() {
        let items = items(
            "trait Ord: Eq + Show {\n  fn compare(self, other: Self) -> Ordering\n  fn max(self, other: Self) -> Self { self }\n}\nimpl List[A]: Show {\n  fn show(self) { \"\" }\n}",
        );
        let Item::Trait(ord) = &items[0] else {
            panic!("expected `trait`")
        };
        assert_eq!(ord.supertraits().count(), 2);
        let fns: Vec<_> = ord.fns().collect();
        assert!(fns[0].body().is_none() && fns[1].body().is_some());

        let Item::Impl(show) = &items[1] else {
            panic!("expected `impl`")
        };
        assert_eq!(
            show.trait_ref().unwrap().syntax().text().to_string(),
            "Show"
        );
        assert_eq!(show.self_ty().unwrap().text().to_string(), "List[A]");
        assert_eq!(show.fns().count(), 1);
    }

    #[test]
    fn 宣言の名前() {
        let items = items(
            "error Down(message: String)\nenum Shape {\n  Circle\n}\neffect Clock {\n  fn now() -> Int\n}\nhandler Fixed: Clock {\n  fn now() { 0 }\n}\nlayer App { Fixed }\ntrait Ord {\n  fn compare(self) -> Int\n}",
        );
        let names: Vec<String> = items
            .iter()
            .map(|item| match item {
                Item::Error(d) => text(d.name()),
                Item::Enum(d) => text(d.name()),
                Item::Effect(d) => text(d.name()),
                Item::Handler(d) => text(d.name()),
                Item::Layer(d) => text(d.name()),
                Item::Trait(d) => text(d.name()),
                _ => panic!("unexpected item"),
            })
            .collect();
        assert_eq!(names, ["Down", "Shape", "Clock", "Fixed", "App", "Ord"]);

        let Item::Error(down) = &items[0] else {
            unreachable!()
        };
        assert_eq!(
            text(down.field_list().unwrap().fields().next().unwrap().name()),
            "message"
        );
        let Item::Enum(shape) = &items[1] else {
            unreachable!()
        };
        assert_eq!(text(shape.variants().next().unwrap().name()), "Circle");
        let Item::Effect(clock) = &items[2] else {
            unreachable!()
        };
        let now = clock.ops().next().unwrap();
        assert_eq!(text(now.name()), "now");
        assert_eq!(now.param_list().unwrap().params().count(), 0);
        assert!(now.type_params().is_none());
        assert!(clock.type_params().is_none() && clock.label().is_none());
        let Item::Handler(fixed) = &items[3] else {
            unreachable!()
        };
        assert!(fixed.field_list().is_none());
        assert!(fixed.effects().all(|e| e.type_args().is_none()));
    }

    #[test]
    fn 複数の効果を実装するハンドラ() {
        let items = items(
            "handler Tx(conn: Int): Query + State[Int] {\n  fn query(sql) { sql }\n}\neffect Files {\n  handler Lock(path: String): ReadFile + WriteFile\n}",
        );
        let Item::Handler(tx) = &items[0] else {
            unreachable!()
        };
        let effects: Vec<_> = tx.effects().collect();
        assert_eq!(effects.len(), 2);
        assert_eq!(
            effects[0].path().unwrap().syntax().text().to_string(),
            "Query"
        );
        assert!(effects[0].type_args().is_none());
        assert_eq!(
            effects[1].path().unwrap().syntax().text().to_string(),
            "State"
        );
        assert_eq!(effects[1].type_args().unwrap().text().to_string(), "[Int]");
        let Item::Effect(files) = &items[1] else {
            unreachable!()
        };
        let lock = files.members().next().unwrap();
        let names: Vec<_> = lock
            .effects()
            .map(|e| e.path().unwrap().syntax().text().to_string())
            .collect();
        assert_eq!(names, ["ReadFile", "WriteFile"]);
    }

    #[test]
    fn 注釈と_opaque_を書かない宣言() {
        let items = items("type User(id: Int)");
        let Item::Type(user) = &items[0] else {
            unreachable!()
        };
        assert!(!user.is_opaque() && !user.is_pub());
        assert!(!user.has_annotation("external"));
    }

    #[test]
    fn 型引数のある効果とハンドラ() {
        let items = items(
            "effect State[S] {\n  fn get() -> S\n  fn fork[A](f: A) -> A\n}\nhandler Counter(start: Int): State[Int] {\n  init(start: Int) { Self(start:) }\n  release { () }\n  fn get() { self.start }\n  fn fork(f) { f }\n}",
        );
        let Item::Effect(state) = &items[0] else {
            unreachable!()
        };
        assert_eq!(state.type_params().unwrap().text().to_string(), "[S]");
        let ops: Vec<_> = state.ops().collect();
        assert!(ops[0].type_params().is_none());
        assert_eq!(ops[1].type_params().unwrap().text().to_string(), "[A]");

        let Item::Handler(counter) = &items[1] else {
            unreachable!()
        };
        assert_eq!(
            text(
                counter
                    .field_list()
                    .unwrap()
                    .fields()
                    .next()
                    .unwrap()
                    .name()
            ),
            "start"
        );
        assert_eq!(
            counter
                .effects()
                .next()
                .unwrap()
                .type_args()
                .unwrap()
                .text()
                .to_string(),
            "[Int]"
        );
        let init_params: Vec<_> = counter.init_params().unwrap().params().collect();
        assert_eq!(text(init_params[0].name()), "start");
        assert_eq!(
            counter.init().unwrap().syntax().text().to_string(),
            "{ Self(start:) }"
        );
        assert_eq!(
            counter.release().unwrap().syntax().text().to_string(),
            "{ () }"
        );
    }

    #[test]
    fn init_に括弧がなければ引数はない() {
        let items = items("handler Hd: Ev {\n  init { Self }\n}");
        let Item::Handler(h) = &items[0] else {
            unreachable!()
        };
        assert!(h.init().is_some() && h.init_params().is_none());
    }

    #[test]
    fn 効果のラベル() {
        let items = items("effect Audit of State[Int]\neffect Debug of Console");
        let Item::Effect(audit) = &items[0] else {
            unreachable!()
        };
        let label = audit.label().unwrap();
        assert_eq!(label.base().unwrap().syntax().text().to_string(), "State");
        assert_eq!(label.base_type_args().unwrap().text().to_string(), "[Int]");

        let Item::Effect(debug) = &items[1] else {
            unreachable!()
        };
        let label = debug.label().unwrap();
        assert!(label.base_type_args().is_none());
    }

    #[test]
    fn layer_の要素と_init_の引数() {
        let items = items("layer App { Env, Kv(binding: \"KV\") }");
        let Item::Layer(app) = &items[0] else {
            unreachable!()
        };
        let members: Vec<_> = app.members().collect();
        let paths: Vec<_> = members
            .iter()
            .map(|m| m.path().unwrap().syntax().text().to_string())
            .collect();
        assert_eq!(paths, ["Env", "Kv"]);
        assert!(members[0].arg_list().is_none());
        assert_eq!(
            members[1].arg_list().unwrap().text().to_string(),
            "(binding: \"KV\")"
        );
        assert!(app.param_list().is_none());
        assert!(Supply::cast(app.syntax().clone()).is_none());
    }

    #[test]
    fn layer_parameters_and_member_items() {
        let items = items(
            "layer AppBase() { Env }\nlayer AppFiles(conf: String, fs: use Files) {\n  MemFiles\n  Files.Open(path: conf)\n  fs.Scratch()\n}",
        );
        let Item::Layer(base) = &items[0] else {
            unreachable!()
        };
        assert_eq!(base.param_list().unwrap().params().count(), 0);
        let Item::Layer(files) = &items[1] else {
            unreachable!()
        };
        let params: Vec<_> = files
            .param_list()
            .unwrap()
            .params()
            .map(|p| p.name().unwrap().text().to_string())
            .collect();
        assert_eq!(params, ["conf", "fs"]);
        let members: Vec<_> = files.members().collect();
        assert_eq!(members.len(), 3);
        assert_eq!(
            members[1].path().unwrap().syntax().text().to_string(),
            "Files.Open"
        );
        let (cap, member) = members[2].cap_member().unwrap();
        assert_eq!(cap.text(), "fs");
        assert_eq!(member.unwrap().text(), "Scratch");
        assert_eq!(members[2].arg_list().unwrap().text().to_string(), "()");
    }

    #[test]
    fn 実装の型名と型引数() {
        let items = items(
            "impl Map[K: Eq, V]: Show {\n  fn show(self) { \"\" }\n}\nimpl User: Show {\n  fn show(self) { \"\" }\n}",
        );
        let Item::Impl(map) = &items[0] else {
            unreachable!()
        };
        assert_eq!(map.self_path().unwrap().syntax().text().to_string(), "Map");
        assert_eq!(map.type_params().unwrap().text().to_string(), "[K: Eq, V]");
        let Item::Impl(user) = &items[1] else {
            unreachable!()
        };
        assert!(user.type_params().is_none());
    }
}
