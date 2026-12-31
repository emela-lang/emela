//! Name-resolution diagnostics. Resolution does not stop at the first one; all are collected and
//! returned together.

use std::fmt;
use std::path::{Path, PathBuf};

use rowan::TextRange;
use smol_str::SmolStr;

use crate::ModuleName;
use crate::naming::NameError;

/// A path as the compiler and tools show it: a relative path (a file in the project, relative to
/// the project directory) has its components separated by `/` on every OS, so the output of a
/// project is the same on Windows (#812). An absolute path is written with `/` as the separator
/// too, and without the `\\?\` prefix that `std::fs::canonicalize` adds on Windows
/// (`[module.name]`, #1612).
pub fn shown_path(path: &Path) -> String {
    if path.is_absolute() || path.has_root() {
        let shown = path.display().to_string();
        #[cfg(windows)]
        return windows_shown(&shown);
        #[cfg(not(windows))]
        return shown;
    }
    let mut shown = String::new();
    for component in path.components() {
        if !shown.is_empty() {
            shown.push('/');
        }
        shown.push_str(&component.as_os_str().to_string_lossy());
    }
    shown
}

/// A Windows absolute path as shown in a diagnostic: the verbatim prefix `\\?\` that
/// canonicalization adds is dropped (`\\?\UNC\server\share` becomes `//server/share`), and
/// every separator becomes `/`.
#[cfg(any(windows, test))]
fn windows_shown(shown: &str) -> String {
    let shown = shown
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| shown.strip_prefix(r"\\?\").map(str::to_owned))
        .unwrap_or_else(|| shown.to_owned());
    shown.replace('\\', "/")
}

/// `range` is the range within `file`, when known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub file: PathBuf,
    pub range: Option<TextRange>,
    pub kind: DiagnosticKind,
}

/// Why a position in the body of a loop expression is not a tail position (`[fn.loop]`), for the
/// label of E3111.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotTail {
    /// An operator is applied to the result (`+`, `!`).
    Operator(SmolStr),
    /// The result is an argument of another call, or the value piped into one.
    Argument,
    /// The result is an initial value of another loop expression.
    LoopInit,
    /// The result is bound by a binding.
    Binding,
    /// A later statement of the block runs after it.
    LaterStatement,
    /// The target of an `escape`, whose arms can run after it.
    EscapeTarget,
    /// The operand of postfix `!`, whose match runs after it (Experimental
    /// `option-error-operators`).
    Divert,
    /// The operand of postfix `?` (`?T?` when `named`), inside the target of the escape it stands
    /// for (Experimental `option-error-operators`).
    Rejoin { named: bool },
    /// The body of a `with`, whether or not its handlers have a release.
    WithBody,
    /// The call itself takes the effect alias of this name as an argument, which puts it in the
    /// body of a `with` (`[effect.use]`). The construct is the argument.
    AliasArgument(SmolStr),
    /// The body of an anonymous function.
    Lambda,
    /// The body of a local fn.
    LocalFn,
    /// The body of another loop expression, named.
    Loop(SmolStr),
    /// The result is used by the enclosing expression in any other way (a condition, a field
    /// access, an element of a list).
    Used,
}

/// What makes a declaration of a handler or a handler member deprecated (W4004,
/// `[effect.handler]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeprecatedForm {
    /// A handler with an init, and with a release or not.
    Init { release: bool },
    /// A handler with fields and no init, which is E4006 too.
    Fields { release: bool },
    /// A handler with a release only.
    Release,
    /// `handler H(): E`, with no init or release.
    EmptyParens,
    /// A handler member declared with `handler` and parentheses.
    Member,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagnosticKind {
    /// The file name (without extension) cannot be converted to a type name.
    InvalidFileName { name: String, error: NameError },
    /// The directory name cannot be converted to a type name. Files under it do not become
    /// modules.
    InvalidDirName { name: String, error: NameError },
    /// A file claims a reserved module name (`Prelude`).
    ReservedModuleName { name: ModuleName },
    /// Two files map to the same module name. `first` is the one kept in the module map.
    DuplicateModule { name: ModuleName, first: PathBuf },
    /// The imported module does not exist.
    UndefinedModule {
        name: ModuleName,
        /// The experimental feature `markup`, which is not enabled, would give it: there is a
        /// `.emelx` file of that name.
        needs_markup: bool,
    },
    /// E2010. A module of the source root imports a module of the test root or a
    /// `[dev-dependencies]` Pome, which only the test root may import (spec 4.7, 13.1).
    TestOnlyModule { name: ModuleName },
    /// `modules` goes around the cycle once (the edge back to the first module is omitted).
    ImportCycle { modules: Vec<ModuleName> },
    /// A directory could not be read.
    Io { message: SmolStr },
    /// E2101. `expected` is the position the name was looked up in.
    UndefinedName {
        name: SmolStr,
        expected: Expected,
        suggestion: Option<SmolStr>,
    },
    /// A value that is not defined, written in an item of a `with` that binds a name `name`
    /// (`with log = H, Audit by log`, E2101): the items are evaluated outside the `with`
    /// (`[effect.with]`).
    ItemNameInItems { name: SmolStr },
    /// An effect or a label written as an item of a `with` on its own (E2106, `[effect.label]`).
    /// `found` is its kind for the message.
    EffectAsItem {
        name: SmolStr,
        found: &'static str,
        help: EffectItemHelp,
    },
    /// The X of an item `X by S` is a host effect, a host kind or External, which only the host
    /// provides (E2106, `[effect.label]`). `found` is its kind for the message.
    HostEffectProvided { name: SmolStr, found: &'static str },
    /// A label written in a capability type (`use AuditLog`, E2106, `[effect.label]`). `base` is
    /// its underlying effect as written in its declaration.
    LabelAsCapability { name: SmolStr, base: SmolStr },
    /// A module, trait or effect has no item with that name (E2102). Used for import lists,
    /// `Module.f`, `Trait.f`, handler operations and impl functions.
    UndefinedMember {
        name: SmolStr,
        owner: SmolStr,
        owner_kind: &'static str,
        suggestion: Option<SmolStr>,
    },
    /// `X.Y` where the module X (`module`, by its full name) has no Y and the enum X in scope
    /// (`enum_name`) has a variant Y (E2102, `[module.resolution]`). `write` is the form to write: qualified by the module of the
    /// enum, or the unqualified name for an enum of the Prelude (`prelude`) or of the module
    /// itself.
    VariantOfHiddenEnum {
        name: SmolStr,
        module: SmolStr,
        enum_name: SmolStr,
        write: SmolStr,
        prelude: bool,
    },
    /// A variant written unqualified or qualified by its module (`qualifier`), whose name is a
    /// variant of each of `enums` of that module (E2114, `[module.resolution]`).
    AmbiguousVariant {
        name: SmolStr,
        enums: Vec<SmolStr>,
        qualifier: Option<SmolStr>,
    },
    /// A duplicate in the same namespace (E2103). `first` is the earlier definition or import in
    /// the same file.
    Duplicate {
        name: SmolStr,
        first: Option<TextRange>,
    },
    /// A non-pub definition imported or referenced qualified from another module (E2104).
    Private { name: SmolStr, module: ModuleName },
    /// An opaque type constructed outside its defining module (E2105).
    OpaqueConstruction { name: SmolStr, module: ModuleName },
    /// An opaque type used in a pattern outside its defining module (E2105).
    OpaquePattern { name: SmolStr, module: ModuleName },
    /// A type name written as the initial value of the parameter `param` of a loop expression
    /// (`loop go(i: Int)`, E2106, `[fn.loop]`).
    TypeAsLoopInit {
        name: SmolStr,
        found: &'static str,
        param: SmolStr,
    },
    /// A call to the name of a loop expression that is not in tail position of its body (E3111,
    /// `[fn.loop]`). `at` is the construct that makes the position not a tail position.
    LoopCallNotTail {
        name: SmolStr,
        reason: NotTail,
        at: TextRange,
    },
    /// The name of a loop expression written as a value, not called (E3112, `[fn.loop]`).
    LoopAsValue { name: SmolStr },
    /// The name was found, but its kind cannot be written in that position (E2106).
    WrongKind {
        name: SmolStr,
        expected: Expected,
        found: &'static str,
    },
    /// The name left of `.` refers to both a module and a trait (E2107).
    Ambiguous { name: SmolStr },
    /// `self` or `Self` where it cannot be used (E2108).
    SelfOutside { self_type: bool },
    /// `provide` outside a provide position of a `dyn handler` (E4018, `[effect.dyn-handler]`).
    MisplacedProvide,
    /// A `release` after the first of a `provide` (E4020, `[effect.dyn-handler]`).
    SecondRelease,
    /// The name of a `dyn handler` as an expression (E4106, `[effect.dyn-handler]`).
    DynHandlerValue { handler: SmolStr },
    /// A deprecated form of a declaration (W4004, `[effect.handler]`): a top-level handler or a
    /// handler member. `head` is the declaration that replaces it.
    DeprecatedHandler {
        handler: SmolStr,
        form: DeprecatedForm,
        head: String,
    },
    /// `Self` as an expression outside a handler (E2108, `[grammar.expr]`). Inside a handler it
    /// names the handler's constructor, and outside its init that is E4005.
    SelfValueOutside,
    /// `Self` as an expression in a handler that has no init (E4005, `[effect.handler]`). `setup`
    /// is whether it is in the setup of a `dyn handler`, where `provide` makes the value. `parens`
    /// is whether an item of `with` that opens the handler has parentheses. `member` is whether it
    /// implements a member, and `owner` the effect that declares that member, if it is known here.
    /// In a handler with an init, type inference reports it.
    SelfOutsideInit {
        handler: SmolStr,
        setup: bool,
        parens: bool,
        member: bool,
        owner: Option<SmolStr>,
    },
    /// `use E` written as an expression (E4410, `[effect.use]`). `rewrite` is what replaces it.
    UseExpression {
        effect: SmolStr,
        rewrite: UseRewrite,
    },
    /// A name of the bundled std that was renamed, used by its old name (E2115).
    Renamed { old: SmolStr, new: SmolStr },
    /// An effect alias written other than as the receiver of `x.op(...)` or `x.op` or as an
    /// argument of a call (E4404, `[effect.use]`). `effect` is the effect it names, with its type
    /// arguments as written.
    EffectAliasAsValue { name: SmolStr, effect: SmolStr },
    /// A handler member opened through an effect alias (`fs.Temporary()`, E4404,
    /// `[effect.use]`). `effect` is the name of the effect, and `written` the effect with its type
    /// arguments as written. `bind_in` is set where the effect cannot be used by name
    /// unless a `with` provides it there, which type inference finds
    /// ([`Diagnostic::open_by_name`]).
    MemberThroughEffectAlias {
        alias: SmolStr,
        effect: SmolStr,
        written: SmolStr,
        member: SmolStr,
        bind_in: Option<BindIn>,
    },
    /// `Self` as the target of a record update `Self(f: e, ..r)` (E2111, `[grammar.expr]`).
    SelfUpdate,
    /// The name of a handler written for its value inside its own init, as a constructor or a
    /// record update (E4014, `[effect.handler]`). `update` is the `Self(...)` that a
    /// record update is rewritten to, with every field.
    HandlerNameAsValue {
        handler: SmolStr,
        update: Option<String>,
    },
    /// A constructor pattern that names a handler (E4015, `[effect.handler]`). `field` is the
    /// field the help reads with `.`.
    HandlerNamePattern { handler: SmolStr, field: SmolStr },
    /// An effect name in a type position (E2110, spec 8.2). The type of a capability of the effect
    /// is written `use E`, which the help suggests.
    /// `capability` is what to write after `use`: the effect, or the underlying effect of a
    /// label.
    EffectAsType { name: SmolStr, capability: SmolStr },
    /// The same name bound twice in one pattern or parameter list (E2109).
    DuplicateBinding {
        name: SmolStr,
        first: Option<TextRange>,
    },
    /// The target of a record update `C(f: e, ..r)` is not something with a single constructor
    /// (a type, an error, or a handler with fields) (E2111, spec 5.3). `found` is the kind of
    /// name that was found.
    InvalidUpdateTarget {
        name: Option<SmolStr>,
        found: &'static str,
    },
    /// A record update gives a changed field by position (E2112, spec 5.3).
    PositionalInUpdate,
    /// `@intrinsic` used outside the core sources bundled with the compiler (E2201).
    IntrinsicOutsideCore,
    /// `@intrinsic` on something other than an fn without a body (E2202).
    MisplacedIntrinsic,
    /// A type parameter hides an outer type of the same name (W2101, spec 2.3).
    ShadowedByTypeParam { name: SmolStr },
    /// A module definition or import hides a Prelude name of the same name (W2102).
    ShadowsPrelude { name: SmolStr },
    /// Postfix `!` or `?` (`op`) in a module that does not enable the experimental feature
    /// `option-error-operators` (`[intro.experimental]`). Without it the grammar has no such
    /// operator, so the driver reports it as the end of a statement that was expected (E1109).
    DisabledOperator { op: &'static str },
    /// `break` outside a `for` (`[fn.loop]`). `in_function`: a `for`
    /// encloses it, but an anonymous function, a local fn or the right side of `<-` lies between.
    BreakOutsideFor { in_function: bool },
    /// The name between the two `?` of `?T?` is not an error type: a type parameter, or a name
    /// of another kind (E2106, Experimental `option-error-operators`, `[error.escape]`).
    RejoinNotError { name: SmolStr, found: &'static str },
    /// An impl head that is not a type name with distinct type parameters (E3303, spec 10.2):
    /// `impl List[Int]: Show`, `impl Pair[A, A]: Eq`. `head` is the head as written.
    ImplHead { head: SmolStr },
    /// In the module of a type, an fn whose first parameter has that type at its head has the
    /// name of one of its fields (E3109, `[data.type]`). A method call would find both.
    FnNamedLikeField { name: SmolStr, ty: SmolStr },
}

/// Where a name was looked up. Used in the diagnostic message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Expected {
    /// Lowercase and uppercase names in expressions (variables, functions, consts).
    Value,
    /// Type names in expressions and patterns (constructors).
    Constructor,
    Type,
    /// Uppercase names in type positions.
    TypeParam,
    /// Left of `.`.
    ModuleOrTrait,
    /// `use X`, `handler H: X`, the `uses` clause.
    Effect,
    /// The contents of a layer.
    HandlerOrLayer,
    /// `with X`: a handler or a layer, or a handler member, which is not named in the message. An
    /// effect or a label has a help of its own ([`DiagnosticKind::EffectAsItem`]).
    WithItem,
    /// `with x = X`: a handler, a layer (E4105, left to type checking), an effect or a label, which
    /// binds the capability that provides it by name (`[effect.with]`), or a handler member, which
    /// is not named in the message, as for `WithItem`.
    BoundItem,
    /// The X of an item `X by S`.
    Provided,
    /// The source S of an item `X by S`: a handler, an effect, or a handler member
    /// (`[effect.label]`). A handler member is not named in the message, as for `WithItem`.
    HandlerOrEffect,
    /// `fail e`, escape arms, the `fails` clause.
    Error,
    /// Constraints, derive, impl.
    Trait,
    /// Uppercase names in patterns.
    Const,
}

impl Expected {
    pub fn describe(self) -> &'static str {
        match self {
            Expected::Value => "value",
            Expected::Constructor => "constructor",
            Expected::Type => "type",
            Expected::TypeParam => "type parameter",
            Expected::ModuleOrTrait => "module or trait",
            Expected::Effect => "effect",
            Expected::HandlerOrLayer => "handler or layer",
            Expected::WithItem => "handler or layer",
            Expected::BoundItem => "handler, effect or label",
            Expected::Provided => "an effect or a label",
            Expected::HandlerOrEffect => "handler or effect",
            Expected::Error => "error",
            Expected::Trait => "trait",
            Expected::Const => "constant",
        }
    }
}

/// What to write for an effect or a label listed on its own ([`DiagnosticKind::EffectAsItem`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectItemHelp {
    /// An effect: a handler of it, or an item that provides it.
    Handler,
    /// A label of this effect, as written in its declaration: an item in which it is the source.
    Label(SmolStr),
    /// Only the host provides it.
    Host,
}

/// What replaces a `use E` written as an expression ([`DiagnosticKind::UseExpression`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UseRewrite {
    /// `(use E).op(...)` and `use E.op(...)`: `alias <- E` before the statement, and
    /// `alias.op(...)` in place.
    InPlace { alias: SmolStr, op: SmolStr },
    /// `x = use E`, where x is only a receiver: `x <- E`.
    Binding { alias: SmolStr },
    /// `f(use E)`: `x <- E` before the call, and `f(x)`.
    Argument,
    /// Anywhere else, `name <- E` for its operations, or `with name = E { ... }` for the value
    /// (`[effect.with]`). `name` is the variable bound to `use E`, or `x`.
    Named { name: SmolStr },
    /// For an effect with type parameters, wherever it is written: it is not to be used by name
    /// (`[effect.decl]`), so nothing in place of `use E` gives its capability.
    Capability(crate::CapabilityExample),
}

impl DiagnosticKind {
    /// Errors otherwise.
    pub fn is_warning(&self) -> bool {
        matches!(
            self,
            DiagnosticKind::ShadowedByTypeParam { .. }
                | DiagnosticKind::ShadowsPrelude { .. }
                | DiagnosticKind::DeprecatedHandler { .. }
        )
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.kind.fmt(f)
    }
}

fn suggest(f: &mut fmt::Formatter<'_>, suggestion: &Option<SmolStr>) -> fmt::Result {
    match suggestion {
        Some(s) => write!(f, " (did you mean `{s}`?)"),
        None => Ok(()),
    }
}

/// `a`, `a and b`, `a, b and c`.
fn and_list(items: impl IntoIterator<Item = String>) -> String {
    let items: Vec<String> = items.into_iter().collect();
    match items.split_last() {
        None => String::new(),
        Some((only, [])) => only.clone(),
        Some((last, init)) => format!("{} and {last}", init.join(", ")),
    }
}

impl fmt::Display for DiagnosticKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DiagnosticKind::InvalidFileName { name, error } => {
                write!(f, "file name `{name}` cannot be a module name: {error}")
            }
            DiagnosticKind::InvalidDirName { name, error } => {
                write!(
                    f,
                    "directory name `{name}` cannot be a module name: {error}"
                )
            }
            DiagnosticKind::ReservedModuleName { name } => {
                write!(f, "module name `{name}` is reserved")
            }
            DiagnosticKind::DuplicateModule { name, first } => write!(
                f,
                "duplicate module `{name}` (already defined by `{}`)",
                shown_path(first)
            ),
            DiagnosticKind::UndefinedModule { name, .. } => {
                write!(f, "undefined module `{name}`")
            }
            DiagnosticKind::TestOnlyModule { name } => {
                write!(f, "module `{name}` can only be imported under `test/`")
            }
            DiagnosticKind::ImportCycle { modules } => {
                if let [only] = modules.as_slice() {
                    return write!(f, "module `{only}` imports itself");
                }
                f.write_str("import cycle: ")?;
                for module in modules {
                    write!(f, "{module} → ")?;
                }
                write!(f, "{}", modules[0])
            }
            DiagnosticKind::Io { message } => write!(f, "cannot read directory: {message}"),
            DiagnosticKind::UndefinedName {
                name,
                expected,
                suggestion,
            } => {
                write!(f, "undefined {} `{name}`", expected.describe())?;
                suggest(f, suggestion)
            }
            DiagnosticKind::ItemNameInItems { name } => write!(f, "undefined value `{name}`"),
            DiagnosticKind::EffectAsItem { name, found, .. } => write!(
                f,
                "expected {}, found {found} `{name}`",
                Expected::WithItem.describe()
            ),
            DiagnosticKind::HostEffectProvided { name, found } => write!(
                f,
                "expected {}, found {found} `{name}`",
                Expected::Provided.describe()
            ),
            DiagnosticKind::LabelAsCapability { name, .. } => {
                write!(f, "expected an effect, found label `{name}`")
            }
            DiagnosticKind::UndefinedMember {
                name,
                owner,
                suggestion,
                ..
            } => {
                write!(f, "`{owner}` has no `{name}`")?;
                suggest(f, suggestion)
            }
            DiagnosticKind::VariantOfHiddenEnum { name, module, .. } => {
                write!(f, "`{module}` has no `{name}`")
            }
            DiagnosticKind::AmbiguousVariant { name, enums, .. } => {
                write!(
                    f,
                    "ambiguous variant `{name}`: a variant of {}",
                    and_list(enums.iter().map(|e| format!("`{e}`")))
                )
            }
            DiagnosticKind::Duplicate { name, .. } => write!(f, "duplicate `{name}`"),
            DiagnosticKind::Private { name, module } => {
                write!(f, "`{name}` is private to module `{module}`")
            }
            DiagnosticKind::OpaqueConstruction { name, module } => {
                write!(
                    f,
                    "cannot construct opaque `{name}` outside module `{module}`"
                )
            }
            DiagnosticKind::OpaquePattern { name, module } => write!(
                f,
                "cannot match on opaque `{name}` outside module `{module}`"
            ),
            DiagnosticKind::WrongKind {
                name,
                expected,
                found,
            } => write!(
                f,
                "expected {}, found {found} `{name}`",
                expected.describe()
            ),
            DiagnosticKind::Ambiguous { name } => {
                write!(f, "`{name}` refers to both a module and a trait")
            }
            DiagnosticKind::SelfOutside { self_type: false } => {
                f.write_str("`self` can only be used in handlers, impls, and traits")
            }
            DiagnosticKind::SelfOutside { self_type: true } => {
                f.write_str("`Self` can only be used in traits and impls")
            }
            DiagnosticKind::MisplacedProvide => f.write_str(MISPLACED_PROVIDE),
            DiagnosticKind::DynHandlerValue { handler } => {
                write!(f, "`dyn handler` `{handler}` can only be opened in `with`")
            }
            DiagnosticKind::SecondRelease => f.write_str(SECOND_RELEASE),
            DiagnosticKind::DeprecatedHandler { handler, form, .. } => {
                let (what, with) = match form {
                    DeprecatedForm::Init { .. } => ("handler", "an `init`"),
                    DeprecatedForm::Fields { .. } => ("handler", "fields"),
                    DeprecatedForm::Release => ("handler", "a `release`"),
                    DeprecatedForm::EmptyParens => ("handler", "empty parentheses"),
                    DeprecatedForm::Member => ("handler member", "parentheses"),
                };
                write!(f, "{what} `{handler}` with {with} is deprecated")
            }
            DiagnosticKind::SelfValueOutside => {
                f.write_str("`Self` can only be used as a value in the `init` of a handler")
            }
            DiagnosticKind::SelfOutsideInit { handler, .. } => {
                write!(
                    f,
                    "handler `{handler}` can only be constructed in its own `init`"
                )
            }
            DiagnosticKind::SelfUpdate => f.write_str("cannot update `Self` with `..`"),
            DiagnosticKind::HandlerNameAsValue { handler, .. } => {
                write!(f, "the value of `{handler}` is made with `Self`")
            }
            DiagnosticKind::HandlerNamePattern { handler, .. } => {
                write!(f, "handler `{handler}` cannot be matched by its name")
            }
            DiagnosticKind::UseExpression { effect, .. } => {
                write!(f, "`use {effect}` cannot be written as an expression")
            }
            DiagnosticKind::Renamed { old, new } => write!(f, "`{old}` was renamed `{new}`"),
            DiagnosticKind::EffectAliasAsValue { name, .. } => write!(
                f,
                "`{name}` is an effect alias, not a value: only `{name}.op(...)`, `{name}.op` and an argument `f({name})` can be written"
            ),
            DiagnosticKind::MemberThroughEffectAlias { alias, member, .. } => write!(
                f,
                "handler member `{member}` cannot be opened through effect alias `{alias}`"
            ),
            DiagnosticKind::EffectAsType { name, .. } => {
                write!(f, "effect `{name}` cannot be used as a type")
            }
            DiagnosticKind::DuplicateBinding { name, .. } => {
                write!(f, "`{name}` is bound twice")
            }
            DiagnosticKind::TypeAsLoopInit { name, found, .. } => {
                write!(f, "expected constructor, found {found} `{name}`")
            }
            DiagnosticKind::LoopCallNotTail { name, .. } => {
                write!(f, "call to `{name}` is not in tail position")
            }
            DiagnosticKind::LoopAsValue { name } => {
                write!(f, "loop `{name}` can only be called")
            }
            DiagnosticKind::InvalidUpdateTarget { name, found } => match name {
                Some(name) => write!(f, "{found} `{name}` cannot be updated"),
                None => write!(f, "{found} cannot be updated"),
            },
            DiagnosticKind::PositionalInUpdate => f.write_str("fields to update must be named"),
            DiagnosticKind::IntrinsicOutsideCore => {
                f.write_str("`@intrinsic` can only be used in the bundled core sources")
            }
            DiagnosticKind::MisplacedIntrinsic => {
                f.write_str("`@intrinsic` can only be used on a function without a body")
            }
            DiagnosticKind::ShadowedByTypeParam { name } => {
                write!(f, "type parameter `{name}` shadows an outer definition")
            }
            DiagnosticKind::ShadowsPrelude { name } => {
                write!(f, "`{name}` shadows the prelude's `{name}`")
            }
            DiagnosticKind::DisabledOperator { op } => {
                write!(f, "postfix `{op}` is an experimental operator")
            }
            DiagnosticKind::BreakOutsideFor { .. } => {
                f.write_str("`break` is only allowed inside `for`")
            }
            DiagnosticKind::RejoinNotError { name, found } => {
                write!(f, "expected an error, found {found} `{name}`")
            }
            DiagnosticKind::ImplHead { head } => write!(
                f,
                "impl head must be a type with distinct type parameters: `{head}`"
            ),
            DiagnosticKind::FnNamedLikeField { name, ty } => write!(
                f,
                "function `{name}` has the same name as a field of `{ty}`"
            ),
        }
    }
}

impl Diagnostic {
    /// For E4404 of a handler member ([`DiagnosticKind::MemberThroughEffectAlias`]) where a `with`
    /// provides the effect by name: the help opens the member through the effect.
    pub fn open_by_name(&mut self) {
        if let DiagnosticKind::MemberThroughEffectAlias { bind_in, .. } = &mut self.kind {
            *bind_in = None;
        }
    }
}

/// The top-level handler that binds an effect before its `provide`, for code that cannot use the
/// effect by name (`[effect.dyn-handler]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindIn {
    pub handler: SmolStr,
    /// Whether it is a `dyn handler`. A `handler` has no `provide`, and has to become one first.
    pub is_dyn: bool,
}

/// The message of [`DiagnosticKind::MisplacedProvide`].
pub const MISPLACED_PROVIDE: &str =
    "`provide` cannot be written here: it must be in a provide position of a `dyn handler`";

/// The message of [`DiagnosticKind::SecondRelease`].
pub const SECOND_RELEASE: &str = "`release` is written more than once in `provide`";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shown_path_separates_relative_paths_with_slash() {
        let nested = Path::new("src").join("http").join("client.emel");
        assert_eq!(shown_path(&nested), "src/http/client.emel");
        assert_eq!(shown_path(Path::new("main.emel")), "main.emel");
        assert_eq!(
            shown_path(&Path::new("..").join("src").join("a.emel")),
            "../src/a.emel"
        );
    }

    #[cfg(windows)]
    #[test]
    fn shown_path_replaces_the_windows_separator() {
        assert_eq!(
            shown_path(Path::new(r"src\http\client.emel")),
            "src/http/client.emel"
        );
        // An absolute path outside the project is also written with `/` (`[module.name]`).
        assert_eq!(shown_path(Path::new(r"C:\p\src\a.emel")), "C:/p/src/a.emel");
        assert_eq!(
            shown_path(Path::new(r"\\?\C:\p\src\a.emel")),
            "C:/p/src/a.emel"
        );
    }

    #[test]
    fn windows_shown_strips_the_verbatim_prefix() {
        assert_eq!(windows_shown(r"C:\p\src\a.emel"), "C:/p/src/a.emel");
        assert_eq!(windows_shown(r"\\?\C:\p\src\a.emel"), "C:/p/src/a.emel");
        assert_eq!(
            windows_shown(r"\\?\UNC\server\share\a.emel"),
            "//server/share/a.emel"
        );
        assert_eq!(windows_shown(r"\src\a.emel"), "/src/a.emel");
    }
}
