//! HIR: a tree in which every name points to a definition or a local. Type inference sees only
//! this.
//!
//! Definitions ([`DefId`]), locals ([`LocalId`]), expressions, patterns and types live in one
//! arena for the whole program, so references across modules are plain IDs. Every node has a
//! position ([`Span`]). Prelude and built-in module definitions have no source, so their position
//! is `None`.

use la_arena::{Arena, ArenaMap, Idx};
use rowan::TextRange;
use smol_str::SmolStr;

use crate::module_name::ModuleName;
use crate::source::ModuleId;

/// The host effects and the host kinds (`[effect.host]`): effects without operations whose only
/// handler is the host.
pub(crate) const HOST_EFFECTS: &[&str] = &["Async", "Io", "ProcessHost", "PageHost"];

pub type DefId = Idx<DefData>;
pub type LocalId = Idx<LocalData>;
pub type ExprId = Idx<Expr>;
pub type PatId = Idx<Pat>;
pub type TypeId = Idx<TypeRef>;

/// A module is one file, so the file is identified by its module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub module: ModuleId,
    pub range: TextRange,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DefModule {
    Source(ModuleId),
    /// Prelude (spec 15.1), visible without an import.
    Prelude,
    /// A built-in module (`String`, `List`, ...), looked up through [`crate::BuiltinModules`].
    Builtin(SmolStr),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DefKind {
    Fn,
    /// `type`. Its same-named constructor is a separate [`DefKind::Ctor`].
    Type,
    Enum,
    /// The constructor of a `type`, an enum variant, or construction of a handler from its
    /// fields.
    Ctor,
    /// `error`. In the type namespace, the error tag; in the constructor namespace, the
    /// constructor that builds its value.
    Error,
    Const,
    Effect,
    /// An effect operation.
    Op,
    /// A handler member of an effect (`handler Open(path: String): ReadFile`, `[effect.decl]`).
    Member,
    Handler,
    Layer,
    Trait,
    /// A trait function.
    TraitFn,
    Impl,
    /// A function of an impl ([`ImplFn`]).
    ImplFn,
    /// An uppercase name (`A`) or a type name (`Item`).
    TypeParam,
    /// `Int`, `String`, `List`, ...
    BuiltinType,
}

impl DefKind {
    /// The English name used in diagnostic messages.
    pub fn describe(self) -> &'static str {
        match self {
            DefKind::Fn => "function",
            DefKind::Type => "type",
            DefKind::Enum => "enum",
            DefKind::Ctor => "constructor",
            DefKind::Error => "error",
            DefKind::Const => "constant",
            DefKind::Effect => "effect",
            DefKind::Op => "effect operation",
            DefKind::Member => "handler member",
            DefKind::Handler => "handler",
            DefKind::Layer => "layer",
            DefKind::Trait => "trait",
            DefKind::TraitFn => "trait function",
            DefKind::Impl => "impl",
            DefKind::ImplFn => "impl function",
            DefKind::TypeParam => "type parameter",
            DefKind::BuiltinType => "type",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefData {
    pub name: SmolStr,
    pub kind: DefKind,
    pub module: DefModule,
    /// The enclosing definition: the enum of a variant, the effect of an operation, the
    /// declaration a type parameter belongs to.
    pub parent: Option<DefId>,
    /// `None` for definitions without source.
    pub span: Option<Span>,
    /// Variants and constructors follow their parent type.
    pub is_pub: bool,
    /// A `pub opaque` type (spec 4.4). Constructors follow their parent type.
    pub is_opaque: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LocalKind {
    /// A parameter of a function (top-level, trait, impl, or handler operation).
    Param,
    /// `self`. Written as a parameter in impls and traits; implicit in handlers.
    SelfParam,
    LambdaParam,
    /// The parameter in place of a pattern of a lambda (`|(a, b)| ...`) or of an fn of an impl
    /// or a handler (`fn insert((key, value), m)`, `[fn.decl]`). It has no name in scope; the
    /// body starts with a binding of the pattern to it. The name is the pattern's text, for
    /// display. Also a parameter of an fn written `by e` ([`Program::delegations`]), named as the
    /// declaration names it.
    PatParam,
    /// What a `for` makes (`[fn.loop]`): the capability that it passes to its right side, which is a
    /// function of it, the input of that function, the generator, and each value taken from the
    /// generator. It is not written and has no name in scope.
    ForSource,
    /// A binding `x = ...` and the variables in its pattern.
    Binding,
    /// The name of a local fn (`[fn.local]`). Its parameters are [`LocalKind::Param`].
    LocalFn,
    /// The name of a loop expression (`[fn.loop]`). The loop is lowered to a block that declares
    /// a local fn of this name and calls it with the initial values as named arguments: `loop
    /// go(i: 0) { body }` is `{ fn go(i) { body }⏎ go(i: 0) }`, with the parameter types left
    /// out ([`Param::ty`] is `None`) and the span of the loop expression on the block and the
    /// call. Its parameters are [`LocalKind::Param`].
    Loop,
    /// The x of an effect alias `x <- E` (`[effect.use]`). It is not a value: each reference is
    /// lowered to its own `use E` ([`Program::alias_uses`]), or, as an argument of a call, to an
    /// [`LocalKind::AliasArgument`].
    EffectAlias,
    /// The h of the `with h = E { f(h) }` that a call `f(x)` with an effect alias x of E is
    /// lowered to (`[effect.use]`, [`Program::aliased_call`]). It has the name of x, for messages,
    /// but it is written nowhere: it has no name in scope, and its range is empty. A reference to
    /// it has the range of the argument, and [`Program::refs`] has the alias there.
    AliasArgument,
    /// Variables in the patterns of match and escape arms.
    ArmBinding,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalData {
    pub name: SmolStr,
    pub kind: LocalKind,
    pub span: Span,
}

impl LocalData {
    /// Whether a `for` makes the local (`[fn.loop]`): a hidden one ([`LocalKind::ForSource`]), or
    /// its loop, which is named with the reserved word.
    pub fn is_made_by_for(&self) -> bool {
        self.kind == LocalKind::ForSource || self.name == "for"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Res {
    Def(DefId),
    Local(LocalId),
    /// Already reported.
    Err,
}

/// A name reference written in source, for LSP go-to-definition and find-references.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NameRef {
    /// The name token's position. `Http.Client.get` gives one reference per segment.
    pub span: Span,
    pub target: RefTarget,
}

/// An attribute in markup ([`Program::markup_attributes`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkupAttribute {
    /// The fn that the tag names: a declared one, or a local one.
    pub callee: RefTarget,
    pub name: SmolStr,
    pub span: Span,
    /// Written without a value: the name is that of a variable too.
    pub punned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefTarget {
    Def(DefId),
    Local(LocalId),
    /// A source module (import paths and the left of `.`).
    Module(ModuleId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeRef {
    pub kind: TypeKind,
    /// `None` only for types inside Prelude declarations (the `A` of `Some(A)`), which have no
    /// source.
    pub span: Option<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeKind {
    /// Named types and type parameters: `List[Int]`, `Email.Email`, `A`. `res` points to a type
    /// (type, enum, error, built-in type) or a type parameter.
    Path {
        res: Res,
        args: Vec<TypeId>,
    },
    /// `Self` (inside traits and impls).
    SelfType,
    Unit,
    Tuple(Vec<TypeId>),
    Fn {
        params: Vec<TypeId>,
        ret: Option<TypeId>,
        fails: Option<ErrorSet>,
        uses: Option<EffectSet>,
    },
    /// The type of a capability `use E1 + ... + En` (`[effect.use]`), the effects in the order
    /// written. Each `res` points to an effect (a label is one too); `args` are its type
    /// arguments.
    Cap(Vec<EffectRef>),
    /// An error set written as a type argument of a named type (`Handler[NotFound | Timeout, R]`,
    /// spec 9.2). Appears only in type argument positions.
    ErrorSet(ErrorSet),
    /// A braced set written as a type argument of a named type (`Handler[E, { Db, Log }]`, `{}`).
    /// Appears only in type argument positions; an empty `{}` may also appear where an error set
    /// goes.
    EffectSet(EffectSet),
    /// A type that could not be parsed.
    Missing,
}

/// The `fails` clause. Elements point to errors or type parameters. `fails {}` is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorSet {
    pub items: Vec<(Res, Span)>,
    pub span: Span,
}

/// The `uses` clause. Elements point to effects or type parameters. `uses {}` is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectSet {
    pub items: Vec<EffectRef>,
    pub span: Span,
}

/// An element of an effect set, pointing to an effect or a type parameter. `args` are the
/// effect's type arguments (the `Int` of `State[Int]`, spec 8.1); empty if none are written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectRef {
    pub res: Res,
    pub args: Vec<TypeId>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pat {
    pub kind: PatKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatKind {
    Wild,
    /// Matches anything and binds it.
    Bind(LocalId),
    Lit(Literal),
    /// Matching against a const; `res` points to the const.
    Const(Res),
    /// `args` is `None` without parentheses (`Empty`).
    Ctor {
        res: Res,
        args: Option<Vec<PatArg>>,
        /// `..` ignores the remaining fields.
        rest: bool,
    },
    Unit,
    Tuple(Vec<PatId>),
    /// `[]`，`[x, ..rest]`，`[x, ..]`．
    List {
        elems: Vec<PatId>,
        rest: Option<ListRest>,
    },
    Missing,
}

/// Named arguments carry a label. `User(name:)` binds `name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatArg {
    pub label: Option<Label>,
    pub pat: PatId,
}

/// `..rest` binds a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListRest {
    pub binding: Option<LocalId>,
    pub span: Span,
}

/// Labels of named arguments and field patterns. Not resolved here, since that needs the callee's
/// signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub name: SmolStr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Literal {
    /// Digits with `_` removed. Range checks are left to type inference. A pattern's literal may
    /// start with `-` (`-1`, `-0x10`, spec 6.5); in expressions `-` is unary minus.
    Int(SmolStr),
    /// May start with `-` in a pattern, like [`Literal::Int`].
    Float(SmolStr),
    /// A string without interpolation, escapes already resolved.
    String(String),
}

/// The value of an integer literal's text (`42`, `0xFF`, `0b1010`, `-0x10`), or `None` if it does
/// not fit `i128`. The `-` and the digits are one value (spec 6.5), so `-2147483648` is Int's
/// minimum.
pub fn int_literal_value(text: &str) -> Option<i128> {
    let (negative, text) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (digits, radix) = if let Some(hex) = text.strip_prefix("0x") {
        (hex, 16)
    } else if let Some(bin) = text.strip_prefix("0b") {
        (bin, 2)
    } else {
        (text, 10)
    };
    let n = i128::from_str_radix(digits, radix).ok()?;
    Some(if negative { -n } else { n })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    /// `|>`. The left side becomes the first argument of the call on the right (spec 6.7).
    Pipe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    Not,
    Neg,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StrPart {
    /// Escapes already resolved.
    Text(String),
    Interp(ExprId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExprKind {
    Missing,
    Lit(Literal),
    Interpolated(Vec<StrPart>),
    /// Locals, functions, consts, constructors, `Trait.f`, `Module.f`.
    Path(Res),
    /// A field or capability operation `x.name`. The name is looked up by type inference.
    Field {
        base: ExprId,
        name: Label,
    },
    Call {
        callee: ExprId,
        args: Vec<Arg>,
    },
    Unary {
        op: UnaryOp,
        operand: ExprId,
    },
    Binary {
        op: BinaryOp,
        lhs: ExprId,
        rhs: ExprId,
    },
    Unit,
    Tuple(Vec<ExprId>),
    List {
        elems: Vec<ExprId>,
        rest: Option<ExprId>,
    },
    Block(Block),
    If {
        cond: ExprId,
        then_branch: ExprId,
        else_branch: Option<ExprId>,
    },
    Match {
        scrutinee: ExprId,
        arms: Vec<Arm>,
    },
    /// `e escape { ... }`. The top-level pattern of each arm is an error constructor.
    Escape {
        expr: ExprId,
        arms: Vec<Arm>,
    },
    Fail(ExprId),
    /// `e!`, the divert operator (Experimental `option-error-operators`, `[error.escape]`): a
    /// match on the value of `e`, an Option or a Result, that fails on its absence.
    Divert(ExprId),
    /// `e?` and `e?T?`, the rejoin operator (Experimental `option-error-operators`,
    /// `[error.escape]`): an escape around `e` that catches one error. `error` is the `T` of
    /// `e?T?` with where it is written, `Res::Err` when it names no error type (E2106); `None`
    /// for `e?`.
    Rejoin {
        expr: ExprId,
        error: Option<(Res, Span)>,
    },
    Assert(ExprId),
    /// A record update `C(f: e, ..base)` (spec 5.3). `ctor` refers to the constructor of
    /// something with a single constructor (a type, an error, or a handler with fields).
    /// `fields` holds only named arguments.
    Update {
        ctor: ExprId,
        fields: Vec<Arg>,
        base: ExprId,
    },
    /// A reference to an effect alias `x <- X` ([`Program::alias_uses`]), or `use X` written as an
    /// expression, which is an error (E4410, `[effect.use]`). `effect` points to the effect;
    /// `args` are its type arguments (`State[Int]`, spec 8.1).
    Use {
        effect: Res,
        args: Vec<TypeId>,
    },
    /// `with H1, H2 { body }`. `handlers` are the listed items: handlers, layers, handler members
    /// and `X by S` (`[effect.with]`, `[effect.label]`).
    With {
        handlers: Vec<WithItem>,
        body: ExprId,
    },
    Lambda {
        params: Vec<Param>,
        body: ExprId,
    },
    /// `provide { ... }` in a provide position of a `dyn handler` (`[effect.dyn-handler]`). Its
    /// operations, members and `release` are a handler of their own, of the kind
    /// [`HandlerKind::Provide`] and in no scope, whose parent is the `dyn handler`. They see the
    /// locals around the expression.
    Provide {
        handler: DefId,
    },
}

/// An item listed in `with`. `res` is a handler, a layer or a handler member, or, for a named item,
/// also an effect or a label; with `by` (`X by S`), `res` is the effect or the label X, and `by`
/// the source S that serves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WithItem {
    /// For a handler member of a capability (`fs.Open(path)`), `Res::Err`; see `cap`.
    pub res: Res,
    pub span: Span,
    /// The name the item is bound to (`src = Files.Open(path)`, `[effect.with]`).
    pub bind: Option<LocalId>,
    /// For a handler member named through a label (`Audit.Open(p)`, `[effect.label]`), the label;
    /// `res` is the member of its base.
    pub label: Option<DefId>,
    /// For a handler member of a capability (`fs.Open(path)`), the capability expression and the
    /// name of the member, which type inference looks up in the capability's effect.
    pub cap: Option<(ExprId, Label)>,
    /// The arguments written after `res` (`WorkerKv(binding: "KV")`). With `by`, they follow X,
    /// which takes none.
    pub args: Option<SupplyArgs>,
    /// The type arguments written after `res` (`Memory[Int]`, `[effect.with]`; `Queue[Int]` left
    /// of `by`). Empty when none are written.
    pub ty_args: Vec<TypeId>,
    /// The right of `by` (`AuditLog by FileLog`, `[effect.label]`), with where it is written.
    /// For a handler member of a capability (`Source by fs.Open(p)`) and for a capability
    /// (`Source by fs`), `Res::Err`; see `by_cap` and `by_value`.
    pub by: Option<(Res, Span)>,
    /// Type arguments of an effect or a handler with type parameters right of `by`
    /// (`Counter by State[Int]`, `Hits by Memory[Int](initial: 0)`).
    pub by_args: Vec<TypeId>,
    /// The arguments written after the right of `by` (`AuditLog by FileLog(path: "a.log")`).
    pub by_init_args: Option<SupplyArgs>,
    /// As `label`, for a handler member named through a label right of `by`
    /// (`Source by Audit.Open(p)`).
    pub by_label: Option<DefId>,
    /// As `cap`, for a handler member of a capability right of `by` (`Source by fs.Open(p)`).
    pub by_cap: Option<(ExprId, Label)>,
    /// The capability right of `by` (`Console by log`, `Console by self.inner`): a variable,
    /// `self`, or a field reached from one of them.
    pub by_value: Option<ExprId>,
    /// The generator that a `for` makes (`[fn.loop]`), not an item that is written. The `for` drops
    /// its result, so the type of the result need not be determined.
    pub of_for: bool,
    /// The item, or the right of its `by`, opens its handler member through an effect alias, where
    /// the effect may not be used by name (E4404, `[effect.use]`). It is read as one that opens the
    /// member through the effect, which tells whether the help can suggest that.
    pub through_alias: Option<ThroughAlias>,
}

/// See [`WithItem::through_alias`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThroughAlias {
    /// The reference to the alias, where E4404 is reported.
    pub alias: ExprId,
    /// The effect or the label that the alias names, with its type arguments.
    pub effect: DefId,
    pub ty_args: Vec<TypeId>,
}

impl WithItem {
    /// An item at `span` that names nothing found.
    pub fn unknown(span: Span) -> Self {
        WithItem {
            res: Res::Err,
            span,
            bind: None,
            label: None,
            cap: None,
            args: None,
            ty_args: Vec::new(),
            by: None,
            by_args: Vec::new(),
            by_init_args: None,
            by_label: None,
            by_cap: None,
            by_value: None,
            of_for: false,
            through_alias: None,
        }
    }

    /// The effect or the label whose provider the item binds to its name (`x = E`, `x = L`,
    /// `[effect.with]`). Such an item opens nothing: it gives the capability that provides the
    /// effect by name another identity.
    pub fn bound_effect(&self, program: &Program) -> Option<DefId> {
        match (self.bind, self.by, self.res) {
            (Some(_), None, Res::Def(def)) if program.defs[def].kind == DefKind::Effect => {
                Some(def)
            }
            _ => None,
        }
    }

    /// The handler or layer that supplies the item (the right of `by`, else `res`), with the
    /// arguments written after it.
    pub fn supplier(&self) -> (Res, Option<&SupplyArgs>) {
        match self.by {
            Some((by, _)) => (by, self.by_init_args.as_ref()),
            None => (self.res, self.args.as_ref()),
        }
    }

    /// The type arguments written after the supplier ([`Self::supplier`]).
    pub fn supplier_ty_args(&self) -> &[TypeId] {
        match self.by {
            Some(_) => &self.by_args,
            None => &self.ty_args,
        }
    }

    /// Where the supplier ([`Self::supplier`]) is written.
    pub fn supplier_span(&self) -> Span {
        self.by.map_or(self.span, |(_, span)| span)
    }

    /// The label through which the supplier names a handler member ([`Self::label`],
    /// [`Self::by_label`]).
    pub fn supplier_label(&self) -> Option<DefId> {
        match self.by {
            Some(_) => self.by_label,
            None => self.label,
        }
    }

    /// The capability whose handler member the supplier opens ([`Self::cap`],
    /// [`Self::by_cap`]).
    pub fn supplier_cap(&self) -> Option<&(ExprId, Label)> {
        match self.by {
            Some(_) => self.by_cap.as_ref(),
            None => self.cap.as_ref(),
        }
    }
}

/// The arguments of a handler's init written on an item of `with` or `layer`, or on the right of
/// `by` (`WorkerKv(binding: "KV")`, `[effect.handler]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplyArgs {
    pub args: Vec<Arg>,
    /// The parenthesized list.
    pub span: Span,
}

/// A call argument. Named arguments (with `label`) are not resolved, since that needs the callee's
/// signature; only the name and position are kept. The shorthand `NotFound(id:)` makes `value` a reference to the local `id` and sets
/// `punned`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arg {
    pub label: Option<Label>,
    pub value: ExprId,
    pub punned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    /// The value of the last statement if it is an expression. A block ending in a binding, or an
    /// empty block, has value `()`.
    pub tail: Option<ExprId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stmt {
    /// `pat: ty = value`
    Let {
        pat: PatId,
        ty: Option<TypeId>,
        value: ExprId,
    },
    /// `fn name(params) -> T fails E uses { R } { body }` (`[fn.local]`).
    LocalFn(Box<LocalFn>),
    Expr(ExprId),
}

/// A local fn (`[fn.local]`). `local` is its name, visible from the declaration to the end of the
/// block and inside `body`. `sig` has no type parameters and is not suspend (E1212 and E1213 are
/// reported by the parser; what was written there is left out).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFn {
    pub local: LocalId,
    pub sig: FnSig,
    pub body: ExprId,
    /// Whether a `break` in the body leaves a `for` around the declaration. False for a
    /// declaration written `fn`, whose body a `break` cannot leave (E3113, `[fn.loop]`). The `fail
    /// Break` that a `break` is lowered to is in the E of the body, but is no error that a
    /// signature could declare.
    pub breaks: bool,
    /// The declaration, from `fn` (or its doc comment) to the end of the body.
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arm {
    pub pat: PatId,
    pub guard: Option<ExprId>,
    pub body: ExprId,
}

/// Types are required in top-level fns and optional in lambdas, handlers and impls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    pub local: LocalId,
    pub ty: Option<TypeId>,
}

/// Shared by top-level fns, trait fns, and impl and handler fns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FnSig {
    pub type_params: Vec<TypeParam>,
    pub params: Vec<Param>,
    pub ret: Option<TypeId>,
    pub fails: Option<ErrorSet>,
    pub uses: Option<EffectSet>,
    pub is_suspend: bool,
}

/// The default value of a parameter of a top-level fn (Experimental `default-arguments`,
/// `[fn.args]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamDefault {
    /// The index of the parameter in [`FnSig::params`].
    pub index: usize,
    /// The fn that gives the value ([`Program::param_defaults`]).
    pub def: DefId,
    /// The expression as written after `=`.
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeParam {
    pub def: DefId,
    /// Constraints. Point to a trait (`Ord`) or a built-in constraint (`Immediate`).
    pub bounds: Vec<(Res, Span)>,
}

/// Used by type, enum variants, error and handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldDef {
    pub name: SmolStr,
    pub ty: TypeId,
    pub span: Span,
    /// The argument of `@key("...")`: the key of the field in a derived Encode, Decode and Shaped
    /// (`[kw.annotation]`, `[trait.derive]`). `None` without the attribute or with an invalid one.
    pub key: Option<SmolStr>,
}

/// The shape of a constructor's fields (spec 5.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fields {
    None,
    Named(Vec<FieldDef>),
    Positional(Vec<TypeId>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FnItem {
    pub sig: FnSig,
    /// Absent for `@external` functions and trait functions without a default implementation.
    pub body: Option<ExprId>,
    pub is_external: bool,
    /// `pure` is written before `fn` (`[ext.decl]`). Read through [`FnItem::pure_form`]: where it
    /// cannot be written, the syntax stage reports it (E5005) and it means nothing.
    pub is_pure: bool,
    /// The arguments of `@external(js, "console.log")`, in source order. An `@external` without
    /// arguments is not included.
    pub externals: Vec<ExternalAttr>,
    /// A built-in function of the bundled core sources.
    pub is_intrinsic: bool,
    /// The arguments of `@export(js, "default", "fetch")` (spec 12.7), in source order, in the
    /// same shape as [`FnItem::externals`]. Malformed ones are left out (E1301).
    pub exports: Vec<ExternalAttr>,
    /// The `@entry(Http.serve)` attributes (spec 12.8), in source order.
    pub entries: Vec<EntryAttr>,
}

/// How an external function is declared to be a pure fn (`[ext.decl]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PureForm {
    /// `pure fn`.
    Keyword,
    /// `uses {}` on an external function that is not a `suspend fn`, which is deprecated (W5001).
    UsesNothing,
}

impl FnItem {
    /// How the function is declared to be a pure fn: an external function without host side
    /// effects, whose calls add nothing to R (`[ext.call]`). `None` for any other function.
    pub fn pure_form(&self) -> Option<PureForm> {
        if !self.is_external || self.sig.is_suspend {
            None
        } else if self.is_pure {
            Some(PureForm::Keyword)
        } else if self.sig.uses.as_ref().is_some_and(|u| u.items.is_empty()) {
            Some(PureForm::UsesNothing)
        } else {
            None
        }
    }
}

/// One `@entry(T)` on a fn (spec 12.8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryAttr {
    /// What `T` names. `None` when the argument is not a single name or path (`@entry`,
    /// `@entry(1)`, `@entry(a, b)`), which is reported as not naming an entry adapter (E5104).
    pub adapter: Option<Res>,
    /// The whole attribute.
    pub span: Span,
}

/// The arguments of `@external(target, "a", "b")` (spec 12.1). `target` is the first argument's
/// name (`js`, `wasm`); `args` are the remaining strings. Malformed arguments (a first argument
/// that is not a name, non-string remaining ones) are left out; the parser reports them
/// (E1301 to E1301).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalAttr {
    pub target: SmolStr,
    pub args: Vec<String>,
    /// The whole attribute.
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeItem {
    pub type_params: Vec<TypeParam>,
    /// The same-named constructor. Absent for an `@external` or `@intrinsic` type without
    /// fields.
    pub ctor: Option<DefId>,
    pub fields: Fields,
    pub derives: Vec<(Res, Span)>,
    /// The effect of `uses E` on a capability-bound type (`[type.rules]`).
    pub bound: Option<EffectRef>,
    /// A built-in type of the bundled sources, marked with `@intrinsic` (`Std.Bytes.Bytes`,
    /// `Std.Array.Array`, `[kw.annotation]`). Its values are represented by the runtime.
    pub is_intrinsic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumItem {
    pub type_params: Vec<TypeParam>,
    /// [`DefKind::Ctor`]s, in declaration order.
    pub variants: Vec<DefId>,
    pub derives: Vec<(Res, Span)>,
    /// The effect of `uses E` on a capability-bound enum (`[type.rules]`).
    pub bound: Option<EffectRef>,
    /// Per variant, in the order of `variants`, the argument of `@tag("...")`: the tag of the
    /// variant in a derived Encode, Decode, Shaped and ObjectKey (`[kw.annotation]`).
    pub tags: Vec<Option<SmolStr>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtorItem {
    /// The type the constructor builds (type, enum or handler).
    pub owner: DefId,
    pub fields: Fields,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorItem {
    pub fields: Fields,
    /// `error DbError(message: String) derive Show` (spec 7.1, 10.5).
    pub derives: Vec<(Res, Span)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstItem {
    pub ty: Option<TypeId>,
    pub value: ExprId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectItem {
    /// Type parameters (the `S` of `effect State[S]`, spec 8.1), usable in operation signatures.
    pub type_params: Vec<TypeParam>,
    pub ops: Vec<DefId>,
    /// The handler members (`[effect.decl]`), in declaration order.
    pub members: Vec<DefId>,
    /// A built-in effect of the bundled sources, marked with `@intrinsic` (`Tasks`, `[task.group]`).
    /// Only built-in effects may have set type parameters and operation type parameters
    /// (spec 8.1).
    pub is_intrinsic: bool,
    /// For a label (`effect AuditLog of Console [default]`), the effect it stands for. A label
    /// has no operations of its own; it has those of `base`.
    pub label: Option<LabelOf>,
}

/// The `of Console` of a label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelOf {
    pub base: Res,
    pub span: Span,
    /// Type arguments of the base (`of State[Int]`).
    pub args: Vec<TypeId>,
}

/// No body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpItem {
    pub sig: FnSig,
}

/// A handler member of an effect (`suspend handler Open(path: String): ReadFile fails E`,
/// `[effect.decl]`). `sig` holds the parameters of the init, its `fails` and whether it is
/// `suspend`; it has no return type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberItem {
    pub sig: FnSig,
    /// The effects that the handler implements, after `:` and joined by `+` (`[grammar.decl]`),
    /// with their type arguments and where each is written.
    pub effects: Vec<EffectRef>,
    pub kind: MemberKind,
}

/// How a handler member is declared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberKind {
    /// `handler M(params): E`, implemented by a `handler` with an optional init.
    Init,
    /// `handler M: E` (`[effect.dyn-handler]`), which has no parameters.
    Static,
    /// `dyn handler M(params) -> E` (`[effect.dyn-handler]`).
    Dyn,
}

/// How a handler is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandlerKind {
    /// `handler H: E { ... }`, at the top level or for a member declared with parentheses.
    Plain,
    /// `handler M { ... }`, the implementation of a static `handler` member
    /// (`[effect.dyn-handler]`). Its effects are those of the member's declaration.
    StaticMember,
    /// A `dyn handler` or the implementation of a `dyn handler` member (`[effect.dyn-handler]`).
    /// `init` is its body and `init_params` are its parameters; it has no operations of its own.
    /// The effects of an implementation are those of the member's declaration.
    Dyn {
        /// The fails clause of a top-level one. `None` leaves E to inference.
        fails: Option<ErrorSet>,
        /// Where `suspend` is written before it (E4017).
        suspend: Option<Span>,
        /// The provide positions of the body, as written. One that is a `provide { ... }` has an
        /// [`ExprKind::Provide`] with its span; any other must be of type Never (E4019).
        positions: Vec<Span>,
    },
    /// `provide { ... }`, with the effects of the `dyn handler` around it.
    Provide,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandlerItem {
    pub kind: HandlerKind,
    /// The type parameters (`[effect.handler]`): the `S` of `handler Memory[S](value: S)`.
    /// [`DefKind::TypeParam`]s whose parent is the handler. Those of an inner handler are E1213.
    pub type_params: Vec<TypeParam>,
    /// The effects after `:`, in the order written (`handler SystemTx: Query + Execute`,
    /// `[effect.handler]`), with their type arguments (the `Int` of `handler H: State[Int]`,
    /// spec 8.1).
    pub effects: Vec<EffectRef>,
    pub fields: Vec<FieldDef>,
    /// The constructor when there are fields, used in `init`.
    pub ctor: Option<DefId>,
    pub init: Option<ExprId>,
    /// The parameters of init (`init(binding: String)`). Empty without them.
    pub init_params: Vec<Param>,
    /// `release` and its implicit `self`.
    pub release: Option<(LocalId, ExprId)>,
    pub ops: Vec<HandlerOp>,
    /// The inner handlers (`[effect.handler]`), which implement the handler members of `effects`.
    pub inner: Vec<DefId>,
    /// For an inner handler, the handler member of the outer handler's effect it implements,
    /// matched by name. `None` for a top-level handler; `Res::Err` when no member has its name.
    pub member: Option<Res>,
    /// A built-in handler of the bundled sources, marked with `@intrinsic` and without a body
    /// (`Queue`, `[kw.annotation]`). The runtime implements its init, release and operations;
    /// the fields declared after its name are the parameters of its init.
    pub is_intrinsic: bool,
}

impl HandlerItem {
    /// Whether it is a `dyn handler` or the implementation of a `dyn handler` member.
    pub fn is_dyn(&self) -> bool {
        matches!(self.kind, HandlerKind::Dyn { .. })
    }
}

/// Parameter types come from the effect declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandlerOp {
    pub name: Label,
    /// The effect operation implemented.
    pub op: Res,
    /// Written `suspend fn`, the form before 0.30 (E4017).
    pub is_suspend: bool,
    /// The implicit `self`.
    pub self_local: LocalId,
    /// For `fn name by e`, the parameters of the declaration ([`Program::delegations`]).
    pub params: Vec<Param>,
    pub body: Option<ExprId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerItem {
    /// The parameters of the layer (`layer AppLive(db_url: String) { ... }`, `[effect.layer]`).
    pub params: Vec<Param>,
    /// Handlers, handler members, or layers.
    pub members: Vec<LayerMember>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerMember {
    pub res: Res,
    pub span: Span,
    /// A handler member of a capability parameter (`fs.Scratch()`, `[effect.layer]`). When set,
    /// `res` is `Res::Err`, and type inference looks the member up in the capability's effect.
    pub cap: Option<(ExprId, Label)>,
    /// The arguments of the handler's init, handler member, or nested layer
    /// (`WorkerKv(binding: "KV")`, `AppLive(db_url: url)`).
    pub args: Option<SupplyArgs>,
    /// The type arguments written (`InMemoryRepo[UserId, User]`, `[effect.layer]`). Empty when
    /// none are written.
    pub ty_args: Vec<TypeId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraitItem {
    pub supertraits: Vec<(Res, Span)>,
    /// [`DefKind::TraitFn`]s.
    pub fns: Vec<DefId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImplItem {
    pub trait_ref: Res,
    /// The type parameters in the head (`K` and `V` of `impl Map[K: Eq, V: Eq]: Eq`, spec 10.2).
    pub type_params: Vec<TypeParam>,
    /// The type before `:`, applied to the type parameters (`Map[K, V]`).
    pub self_ty: Option<TypeId>,
    /// The head is not a type name with distinct type parameters (E3303, reported by name
    /// resolution). Type checking skips the impl's head.
    pub malformed_head: bool,
    pub fns: Vec<ImplFn>,
}

/// The signature comes from the trait declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImplFn {
    /// A [`DefKind::ImplFn`] whose parent is the impl. Not in any namespace: it is called through
    /// the trait function (`Show.show`), and monomorphization picks it (spec 10.3). It is still a
    /// definition so that type checking and lowering handle it per definition, like an fn.
    pub def: DefId,
    pub name: Label,
    /// The trait function implemented.
    pub trait_fn: Res,
    /// For `fn name by e`, the parameters of the declaration ([`Program::delegations`]).
    pub params: Vec<Param>,
    pub body: Option<ExprId>,
}

/// Type parameters and built-in definitions have no item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Fn(FnItem),
    Type(TypeItem),
    Enum(EnumItem),
    Ctor(CtorItem),
    Error(ErrorItem),
    Const(ConstItem),
    Effect(EffectItem),
    Op(OpItem),
    Member(MemberItem),
    Handler(HandlerItem),
    Layer(LayerItem),
    Trait(TraitItem),
    /// With a body, it is the default implementation.
    TraitFn(FnItem),
    Impl(ImplItem),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModuleItems {
    /// The module's name (`Std.Task`). Used to name definitions in diagnostics (`Tasks`).
    pub name: ModuleName,
    /// In source order.
    pub items: Vec<DefId>,
    /// A core module bundled with the compiler (`ModuleMap::is_core`). Its impls of the Prelude's
    /// traits for the Prelude's types are the built-in impls (spec 10.6).
    pub is_core: bool,
    /// The traits that can be written unqualified in the module: its own, those imported by name
    /// in braces, and the Prelude's it does not shadow. A method call looks up the functions of
    /// these traits only (`[type.rules]`). Sorted by definition.
    pub traits: Vec<DefId>,
    /// The experimental features enabled for the module (`[intro.experimental]`). Read through
    /// [`ModuleItems::sees_feature`], since the bundled core sees every feature.
    pub features: Vec<SmolStr>,
}

impl ModuleItems {
    /// Whether the module sees what the experimental feature `name` provides: it enables the
    /// feature, or is part of the bundled core (`[intro.experimental]`).
    pub fn sees_feature(&self, name: &str) -> bool {
        self.is_core || self.features.iter().any(|f| f == name)
    }
}

#[derive(Debug, Default, Clone)]
pub struct Program {
    pub defs: Arena<DefData>,
    pub items: ArenaMap<DefId, Item>,
    pub locals: Arena<LocalData>,
    pub exprs: Arena<Expr>,
    pub pats: Arena<Pat>,
    pub types: Arena<TypeRef>,
    pub modules: ArenaMap<ModuleId, ModuleItems>,
    /// Looked up by name.
    pub prelude: Prelude,
    /// Resolved name references, in source order (not module order). The names of definitions
    /// and the places where locals are bound are not included (they are in [`DefData::span`] and
    /// [`LocalData::span`]). Effect operations (`log.info`) are looked up by type inference, so
    /// they are not here either.
    pub refs: Vec<NameRef>,
    /// The attributes of markup whose tag names a fn (`[fn.markup]`): references of its parameters
    /// (`[lsp.navigation]`), which are only known once that fn is resolved.
    pub markup_attributes: Vec<MarkupAttribute>,
    /// The exports made by `@entry` (spec 12.8), added after name resolution by
    /// `emela_types::add_entry_exports`, which knows the entry module. Empty until then.
    pub entry_exports: Vec<EntryExport>,
    /// Paths to a handler member named through a label (`Audit.Open` inside an init,
    /// `[effect.label]`) → the label. The path resolves to the member of the label's base.
    pub member_labels: ArenaMap<ExprId, DefId>,
    /// The references to effect aliases (`[effect.use]`): each reference `x` of `x <- E` is lowered
    /// to its own [`ExprKind::Use`] and recorded here with x. It is not a capability value: it
    /// makes no root (`[effect.escape]`), and `x.op` without a call resolves E each time it is
    /// called.
    pub alias_uses: ArenaMap<ExprId, LocalId>,
    /// The right side E of each effect alias `x <- E` (`[effect.use]`), used or not: an alias
    /// itself has no expression.
    pub effect_aliases: Vec<EffectRef>,
    /// Where each effect alias is in scope: from after its declaration, which is not a statement
    /// of the HIR, to the end of its block.
    pub alias_scopes: ArenaMap<LocalId, TextRange>,
    /// The `_` patterns that the pattern form of an ensure statement stands for (`[fn.ensure]`):
    /// `ensure P = v instead { b }` and the rest of its block are lowered to `v match { P -> {
    /// rest }⏎ _ -> { b } }`. The span of such a pattern is from `instead` to the end of its
    /// block, so the names of P, which are visible in the rest, are visible after it.
    pub instead_pats: ArenaMap<PatId, ()>,
    /// The `scoped with` statements that a [`ExprKind::With`] was written as (Experimental
    /// `scoped-with`, `[fn.block]`): the expression → the range of the statement, after which its
    /// names are visible. The span of the expression goes on to the end of its body.
    pub scoped_withs: ArenaMap<ExprId, TextRange>,
    /// The left side of a binding, or the pattern of an ensure statement → the expressions in it
    /// that are no patterns (E1111), without those inside another one. A line that is being
    /// written gives such a left side: `dbg(xs.` before a line `n = 1` is the binding
    /// `dbg(xs.n) = 1`.
    ///
    /// They are in no body, and nothing in them is reported ([`Self::is_in_non_pattern`]). Type
    /// inference gives them types for the editor.
    pub non_patterns: ArenaMap<PatId, Vec<ExprId>>,
    /// The bodies of the fns written `fn name by e` (`[trait.impl]`, `[effect.handler]`): each is a
    /// call with e as the callee and every parameter of the declaration as an argument, `self`
    /// included. Its parameters are not in scope in e. The form of the call depends on the type of
    /// e: type inference leaves `self` out of the arguments of a method reference.
    ///
    /// The call and its arguments have the span of e, and the parameters an empty one.
    pub delegations: ArenaMap<ExprId, Delegation>,
    /// Built-in handlers with the name of the one effect they implement (`Queue`, `Semaphore`,
    /// `[module.resolution]`): the effect → the handler. Only the effect is in the
    /// type namespace; the name means the handler at an item of a with or a layer and on the
    /// right of `by`.
    pub twin_handlers: ArenaMap<DefId, DefId>,
    /// The External of each source module (`[effect.external]`): an effect without operations
    /// that the compiler declares for every module. Its definition has the module as
    /// [`DefData::module`], no span and the name `External`; it is not in [`ModuleItems::items`]
    /// nor in the scope of the module, so a definition or an import named `External` shadows it.
    pub externals: ArenaMap<ModuleId, DefId>,
    /// The default values of the parameters of a top-level fn, in the order of the parameters
    /// (Experimental `default-arguments`, `[fn.args]`).
    ///
    /// Each value is the body of a fn of its own without parameters, whose E and R are empty. It
    /// has the type parameters of the fn it belongs to (the same definitions), so a call that
    /// leaves the parameter out calls it with the type arguments of that call. The fn has no span,
    /// and is in no scope nor in [`ModuleItems::items`].
    ///
    /// It is named `connect.port$default`. Lowering makes names by adding `$` and a word to the name
    /// of a fn (a local fn, a copy that suspends), and no fn is named `connect.port`, so none of them
    /// is the same.
    ///
    /// A call has only the arguments written: type inference leaves the place of the others empty,
    /// and lowering calls these fns there.
    pub param_defaults: ArenaMap<DefId, Vec<ParamDefault>>,
    /// The fns of [`Self::param_defaults`] → the fn that the parameter belongs to.
    pub default_owners: ArenaMap<DefId, DefId>,
}

impl Program {
    /// The default values of the parameters of `def` ([`Self::param_defaults`]).
    pub fn defaults_of(&self, def: DefId) -> &[ParamDefault] {
        self.param_defaults.get(def).map_or(&[], Vec::as_slice)
    }

    /// The top-level fn whose type parameters `def` has: the owner of the parameter for a default
    /// value ([`Self::param_defaults`]), and `def` itself for anything else.
    pub fn default_owner(&self, def: DefId) -> DefId {
        self.default_owners.get(def).copied().unwrap_or(def)
    }

    /// Whether `span` is in one of [`Self::non_patterns`].
    pub fn is_in_non_pattern(&self, span: Span) -> bool {
        self.non_patterns
            .iter()
            .flat_map(|(_, exprs)| exprs)
            .map(|&e| self.exprs[e].span)
            .any(|e| e.module == span.module && e.range.contains_range(span.range))
    }

    /// Whether `def` is a definition of the bundled core that only an experimental feature
    /// provides, and `module` does not see that feature (`[intro.experimental]`,
    /// [`crate::experimental_feature`]). For `module`, `def` is as if it were not declared:
    /// name resolution, the lookup of a method call (`[type.rules]`) and completion skip it.
    pub fn hides_experimental(&self, module: ModuleId, def: DefId) -> bool {
        let data = &self.defs[def];
        let feature = match data.module {
            DefModule::Prelude => crate::experimental_feature(None, &data.name),
            DefModule::Source(owner) => self
                .modules
                .get(owner)
                .filter(|owner| owner.is_core)
                .and_then(|owner| {
                    crate::experimental_feature(Some(owner.name.segments()), &data.name)
                }),
            _ => None,
        };
        feature.is_some_and(|feature| self.lacks_feature(module, feature))
    }

    fn lacks_feature(&self, module: ModuleId, feature: &str) -> bool {
        self.modules
            .get(module)
            .is_some_and(|items| !items.sees_feature(feature))
    }

    /// The built-in handler with the name of `effect`, if it has one (`[module.resolution]`).
    pub fn twin_handler(&self, effect: DefId) -> Option<DefId> {
        self.twin_handlers.get(effect).copied()
    }

    /// The External of `module` (`[effect.external]`).
    pub fn external_effect(&self, module: ModuleId) -> Option<DefId> {
        self.externals.get(module).copied()
    }

    /// The module whose External `def` is (`[effect.external]`). `None` for any other definition.
    pub fn external_module(&self, def: DefId) -> Option<ModuleId> {
        match self.defs[def].module {
            DefModule::Source(m) if self.externals.get(m) == Some(&def) => Some(m),
            _ => None,
        }
    }

    /// Whether `def` is the External of a module (`[effect.external]`).
    pub fn is_external_effect(&self, def: DefId) -> bool {
        self.external_module(def).is_some()
    }

    /// Whether only the host provides the effect `def`: a host effect (`[effect.host]`) or the
    /// External of a module (`[effect.external]`). No handler of the program provides it, so it
    /// has no evidence at run time.
    pub fn is_provided_by_host(&self, def: DefId) -> bool {
        self.is_host_effect(def) || self.is_external_effect(def)
    }
}

/// How the body of an fn written `fn name by e` ([`Program::delegations`]) treats `self`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Delegation {
    /// The `self` that e refers to in an fn of an impl, also when the trait function takes none:
    /// where e can use it depends on the form of the call (E2108), which type inference decides.
    /// `None` in a handler, where `self` is [`HandlerOp::self_local`].
    pub self_local: Option<LocalId>,
    /// Whether the first argument is `self`: the trait function takes it.
    pub takes_self: bool,
}

/// The fn that `@entry(T)` on `f` exposes for each `@export` of `T` (spec 12.8): a top-level fn
/// [`EntryExport::def`] in the entry module, with the parameters of `T` after the first and the
/// body `T(f, ...)`. It has no name in scope and no span. Its expressions and parameters have an
/// empty range at the end of the attribute, and a type error in it is reported at the attribute
/// (E5105).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryExport {
    pub def: DefId,
    /// `f`.
    pub entry: DefId,
    /// `T`, an entry adapter.
    pub adapter: DefId,
    /// The `@entry(T)` attribute.
    pub span: Span,
}

/// Used by type inference to look up built-in types and constructors.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prelude {
    /// The names of spec 15.1, plus the built-in trait (`Immediate`) and effect (`Async`).
    pub defs: Vec<DefId>,
}

impl Program {
    /// The definition `name` of the bundled core module `module` (`Option.Missing`). `None` when
    /// the core was not read.
    pub fn core_def(&self, module: &str, name: &str) -> Option<DefId> {
        self.def_in(&[module], name)
    }

    /// The definition `name` of the bundled module `Std.<module>`.
    pub fn std_def(&self, module: &str, name: &str) -> Option<DefId> {
        self.def_in(&[crate::STD, module], name)
    }

    fn def_in(&self, module: &[&str], name: &str) -> Option<DefId> {
        self.modules
            .values()
            .find(|m| m.is_core && m.name.segments() == module)?
            .items
            .iter()
            .copied()
            .find(|&def| self.defs[def].name == name)
    }

    /// `Option.Missing`, the error that postfix `!` raises on `None` and that postfix `?`
    /// catches (Experimental `option-error-operators`, `[error.escape]`).
    pub fn option_missing(&self) -> Option<DefId> {
        self.core_def("Option", "Missing")
    }

    /// Constructors such as `Some` can be looked up too.
    pub fn prelude_def(&self, name: &str) -> Option<DefId> {
        self.prelude
            .defs
            .iter()
            .copied()
            .find(|&def| self.defs[def].name == name)
    }

    /// Whether `def` is a host kind (`ProcessHost`, `PageHost`, `[effect.host-kind]`).
    pub fn is_host_kind(&self, def: DefId) -> bool {
        self.is_host_effect(def) && !matches!(self.defs[def].name.as_str(), "Async" | "Io")
    }

    /// Whether `def` is a host effect (`Async`, `Io`, `ProcessHost` or `PageHost`, `[effect.host]`):
    /// an effect of the Prelude that only the entry of a launch provides.
    pub fn is_host_effect(&self, def: DefId) -> bool {
        self.defs[def].module == DefModule::Prelude
            && self.defs[def].kind == DefKind::Effect
            && HOST_EFFECTS.contains(&self.defs[def].name.as_str())
    }

    pub fn item(&self, def: DefId) -> Option<&Item> {
        self.items.get(def)
    }

    /// The impl of a [`DefKind::ImplFn`] and the function. `None` for other definitions.
    pub fn impl_fn(&self, def: DefId) -> Option<(DefId, &ImplFn)> {
        if self.defs[def].kind != DefKind::ImplFn {
            return None;
        }
        let parent = self.defs[def].parent?;
        let Some(Item::Impl(item)) = self.item(parent) else {
            return None;
        };
        item.fns.iter().find(|f| f.def == def).map(|f| (parent, f))
    }

    /// The effect a label stands for (`Console` for `effect AuditLog of Console`). `None` for
    /// effects that are not labels, and for labels whose base did not resolve.
    pub fn label_base(&self, effect: DefId) -> Option<DefId> {
        match self.item(effect) {
            Some(Item::Effect(EffectItem {
                label:
                    Some(LabelOf {
                        base: Res::Def(base),
                        ..
                    }),
                ..
            })) => Some(*base),
            _ => None,
        }
    }

    /// The expressions directly inside `expr`, in source order: operands, arguments, statements,
    /// arm guards and bodies, the arguments of `with` items, and the bodies of lambdas, of local
    /// fns, and of the operations and the `release` of a `provide`. The members implemented in a
    /// `provide` are handlers of their own ([`HandlerItem::inner`]).
    pub fn child_exprs(&self, expr: ExprId) -> Vec<ExprId> {
        let mut out = Vec::new();
        match &self.exprs[expr].kind {
            ExprKind::Missing
            | ExprKind::Lit(_)
            | ExprKind::Path(_)
            | ExprKind::Unit
            | ExprKind::Use { .. } => {}
            ExprKind::Interpolated(parts) => {
                for part in parts {
                    if let StrPart::Interp(e) = part {
                        out.push(*e);
                    }
                }
            }
            ExprKind::Field { base, .. } => out.push(*base),
            ExprKind::Call { callee, args } => {
                out.push(*callee);
                out.extend(args.iter().map(|a| a.value));
            }
            ExprKind::Unary { operand, .. } => out.push(*operand),
            ExprKind::Binary { lhs, rhs, .. } => out.extend([*lhs, *rhs]),
            ExprKind::Tuple(elems) => out.extend(elems),
            ExprKind::List { elems, rest } => {
                out.extend(elems);
                out.extend(rest);
            }
            ExprKind::Block(block) => {
                for stmt in &block.stmts {
                    match stmt {
                        Stmt::Let { value, .. } => out.push(*value),
                        Stmt::LocalFn(f) => out.push(f.body),
                        Stmt::Expr(e) => out.push(*e),
                    }
                }
                out.extend(block.tail);
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                out.extend([*cond, *then_branch]);
                out.extend(else_branch);
            }
            ExprKind::Match {
                scrutinee: inner,
                arms,
            }
            | ExprKind::Escape { expr: inner, arms } => {
                out.push(*inner);
                for arm in arms {
                    out.extend(arm.guard);
                    out.push(arm.body);
                }
            }
            ExprKind::Fail(e)
            | ExprKind::Assert(e)
            | ExprKind::Divert(e)
            | ExprKind::Rejoin { expr: e, .. } => out.push(*e),
            ExprKind::Update { ctor, fields, base } => {
                out.push(*ctor);
                out.extend(fields.iter().map(|f| f.value));
                out.push(*base);
            }
            ExprKind::With { handlers, body } => {
                for item in handlers {
                    out.extend(item.cap.as_ref().map(|(cap, _)| *cap));
                    out.extend(item.by_cap.as_ref().map(|(cap, _)| *cap));
                    out.extend(item.by_value);
                    for args in [&item.args, &item.by_init_args].into_iter().flatten() {
                        out.extend(args.args.iter().map(|a| a.value));
                    }
                }
                out.push(*body);
            }
            ExprKind::Lambda { body, .. } => out.push(*body),
            ExprKind::Provide { handler } => {
                if let Some(Item::Handler(h)) = self.item(*handler) {
                    out.extend(h.ops.iter().filter_map(|op| op.body));
                    out.extend(h.release.map(|(_, body)| body));
                }
            }
        }
        out
    }

    /// The call that `expr` is lowered around, if `expr` is not a `with` that is written but the
    /// one of a call with an effect alias as an argument (`[effect.use]`). A call here is a call
    /// or a pipe.
    pub fn aliased_call(&self, expr: ExprId) -> Option<ExprId> {
        match &self.exprs[expr].kind {
            ExprKind::With { handlers, body } if self.alias_argument(handlers).is_some() => {
                Some(*body)
            }
            _ => None,
        }
    }

    /// The first effect alias written as an argument, if `items` are those of the `with` of
    /// [`Self::aliased_call`]: its name, with the item, whose span is the argument.
    pub fn alias_argument<'a>(&'a self, items: &'a [WithItem]) -> Option<(&'a str, &'a WithItem)> {
        let item = items.first()?;
        let local = &self.locals[item.bind?];
        (local.kind == LocalKind::AliasArgument).then_some((local.name.as_str(), item))
    }

    /// The operations of an effect. A label has those of its base (one level: the base of a
    /// label is not a label, E4201).
    pub fn effect_ops(&self, effect: DefId) -> &[DefId] {
        let effect = self.label_base(effect).unwrap_or(effect);
        match self.item(effect) {
            // A label declares no operations of its own.
            Some(Item::Effect(e)) => &e.ops,
            _ => &[],
        }
    }

    /// The handler members of an effect (`[effect.decl]`). A label has those of its base
    /// (`[effect.label]`).
    pub fn effect_members(&self, effect: DefId) -> &[DefId] {
        let effect = self.label_base(effect).unwrap_or(effect);
        match self.item(effect) {
            Some(Item::Effect(e)) => &e.members,
            _ => &[],
        }
    }

    /// The handler member of `effect` named `name`.
    pub fn effect_member(&self, effect: DefId, name: &str) -> Option<DefId> {
        self.effect_members(effect)
            .iter()
            .copied()
            .find(|&m| self.defs[m].name == name)
    }

    /// Whether `def` is the handler that a `provide { ... }` makes (`[effect.dyn-handler]`), which
    /// has no name: its span is the word `provide`.
    pub fn is_provide(&self, def: DefId) -> bool {
        matches!(self.item(def), Some(Item::Handler(h)) if h.kind == HandlerKind::Provide)
    }

    /// The top-level handler that an inner handler is inside, or the handler itself.
    pub fn outermost_handler(&self, mut handler: DefId) -> DefId {
        while let Some(parent) = self.defs[handler].parent
            && self.defs[parent].kind == DefKind::Handler
        {
            handler = parent;
        }
        handler
    }

    /// The `dyn handler` whose parameters the body of `handler` and what is in it can use
    /// (`[effect.dyn-handler]`): the top-level one, or the member of a `handler` that `handler` is
    /// or is in. `None` for the bodies of a `handler`, which use its fields.
    pub fn sets_owner(&self, mut handler: DefId) -> Option<DefId> {
        let mut found = None;
        loop {
            match self.item(handler) {
                Some(Item::Handler(h)) if h.is_dyn() => found = Some(handler),
                Some(Item::Handler(_)) => {}
                _ => return found,
            }
            match self.defs[handler].parent {
                Some(parent) => handler = parent,
                None => return found,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 整数リテラルの値() {
        assert_eq!(int_literal_value("42"), Some(42));
        assert_eq!(int_literal_value("0xFF"), Some(255));
        assert_eq!(int_literal_value("0b1010"), Some(10));
        assert_eq!(int_literal_value("-0x10"), Some(-16));
        assert_eq!(int_literal_value("-2147483648"), Some(-2_147_483_648));
    }

    #[test]
    fn i128_に収まらない整数リテラルは値がない() {
        assert_eq!(int_literal_value(&format!("0x{}", "F".repeat(33))), None);
    }
}
