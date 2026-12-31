//! Type inference diagnostics. Unification failures ([`crate::TypeError`]) get a span and land
//! here.
//!
//! The driver decides the wording and error codes; this module only holds the contents.

use emela_resolve::CapabilityExample;
use emela_resolve::hir::{DefId, MemberKind, Program, Span};
use smol_str::SmolStr;

use crate::infer::TypeError;
use crate::ty::{SetKind, Ty};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// `None` for types inside Prelude declarations, which have no source.
    pub span: Option<Span>,
    pub kind: DiagnosticKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagnosticKind {
    /// E5102. An `@export` fn that is not an entry adapter, or an `@entry`, outside the entry
    /// module (`[ext.export]`, `[ext.entry]`). `attr` is `export` or `entry`.
    ExportOutsideEntry { attr: &'static str },
    /// E5104. The argument of `@entry` does not name an entry adapter (`[ext.entry]`). `name` is
    /// the fn it names, `None` when it does not name a fn.
    NotEntryAdapter { name: Option<SmolStr> },
    /// E5103. Two exports with the same name for the same target (`[ext.export]`).
    DuplicateExport { name: SmolStr, target: SmolStr },
    /// E5101. A parameter (`ret` false) or the return value of an `@export` fn is not a boundary
    /// type (`[ext.export]`, `[ext.boundary]`).
    NotBoundary {
        function: SmolStr,
        ty: SmolStr,
        ret: bool,
    },
    /// E5006. A type in the declaration of the external function `function`, or one given to a type
    /// parameter of it, is not a boundary type (`[ext.boundary]`, `[ext.decl]`).
    NotBoundaryExternal {
        function: SmolStr,
        ty: SmolStr,
        place: BoundaryPlace,
        what: NonBoundary,
    },
    /// E4301. An `@export` fn whose E is not empty (`[ext.export]`).
    ExportFails { function: SmolStr, errors: SmolStr },
    /// E5105. The fn with `@entry` cannot be passed as the first argument of the entry adapter
    /// (`[ext.entry]`).
    EntryMismatch { entry: SmolStr, adapter: SmolStr },
    /// A type does not satisfy a trait (E3302, spec 10.1–10.3): a constraint at a call, or a
    /// supertrait at an impl. `ty` is displayed.
    NotImplemented { ty: SmolStr, trait_name: SmolStr },
    /// A `derive` of a trait the compiler has no derivation for (E3302, spec 10.5).
    NotDerivable { trait_name: SmolStr },
    /// `derive Decode` or `derive ObjectKey` on an opaque type (E3308, spec 10.5): the derived
    /// impl would construct the value without the functions of its module that check it.
    OpaqueDerive { trait_name: SmolStr, ty: SmolStr },
    /// `derive Encode`, `Decode`, `ObjectKey` or `Shaped` on an `@external type` without fields
    /// (E3308, spec 10.5): its values are host objects, with no fields to write, read or describe.
    HostDerive { trait_name: SmolStr, ty: SmolStr },
    /// `derive ObjectKey` on a type that is neither an enum whose variants have no contents nor a
    /// type with one field (E3311, spec 10.5). `reason` is `variant `Circle` has contents` or
    /// `it has 2 fields`.
    ObjectKeyForm { ty: SmolStr, reason: SmolStr },
    /// A derived impl of a type that is not `pub`, which nothing requires (W3301, spec 10.5). A
    /// warning.
    UnusedDerive { trait_name: SmolStr, ty: SmolStr },
    /// The entry's `main` returns `ty`, which is none of `()`, `ExitCode` and Never (W3001,
    /// `[dyn.error]`). A warning: the value is discarded.
    MainValueDiscarded { ty: SmolStr },
    /// A type parameter `param` of the fn `function` does not appear in the type of the fn
    /// (W3002, `[fn.decl]`). A warning: no call can determine it.
    UnusedTypeParam { param: SmolStr, function: SmolStr },
    /// A trait is its own supertrait (E3304, spec 10.1). `cycle` starts and ends with the same
    /// trait.
    SupertraitCycle { cycle: Vec<SmolStr> },
    /// A second impl of the same trait for the same type (E3305, spec 10.2). `ty` is the second
    /// impl's head.
    DuplicateImpl { ty: SmolStr, trait_name: SmolStr },
    /// An impl outside the modules of its type and its trait (E3306, spec 10.2).
    OrphanImpl { ty: SmolStr, trait_name: SmolStr },
    /// The `Self` of a trait function that only its result type determines (`Parse.parse(s)`)
    /// is left undetermined in the function (E3307, spec 10.3).
    AmbiguousSelf { trait_name: SmolStr },
    /// An impl function whose parameter count differs from the trait's declaration (E3101).
    ImplFnParamCount {
        name: SmolStr,
        trait_name: SmolStr,
        expected: usize,
        found: usize,
    },
    /// E3101. `List[Int, Int]`, or `Option` with no type arguments.
    WrongTypeArgCount {
        name: SmolStr,
        expected: usize,
        found: usize,
    },
    /// Syntax not supported yet. `what` names the syntax (`Self`, ...).
    Unsupported { what: &'static str },
    /// A unification failure (E3001 type mismatch, E3002 infinite type).
    Mismatch(TypeError),
    /// E3001 at the right operand of `&&` or `||` that is the scrutinee of a `match`, when the
    /// right operand is not Bool (`a && k match { ... }`, `[fn.operator]`). `match` binds more
    /// loosely than the operator, so the scrutinee is the whole operator expression; the driver
    /// adds a note naming it and a help that encloses the right operand and the `match` in
    /// parentheses. `op` is `&&` or `||`, and `scrutinee` is the span of the whole operator
    /// expression.
    MatchOnLogical(Box<MatchOnLogical>),
    /// E3101. `callee` is the name of the function or constructor called, or `None` when calling
    /// a value not referred to by name (a local variable, a lambda).
    WrongArgCount {
        callee: Option<SmolStr>,
        expected: usize,
        found: usize,
    },
    /// E3101. A call of the fn `callee`, some of whose parameters have a default value
    /// (Experimental `default-arguments`, `[fn.args]`): it takes `min` to `max` arguments.
    ArgCountOutOfRange {
        callee: SmolStr,
        min: usize,
        max: usize,
        found: usize,
    },
    /// E3101. A call that leaves out only parameters with a default value, in a module that does not
    /// enable `default-arguments`: every parameter is passed there (`[fn.args]`).
    DefaultsNotEnabled {
        callee: SmolStr,
        expected: usize,
        found: usize,
    },
    /// E3101. As [`Self::ArgCountOutOfRange`], where the number of arguments is one that the fn
    /// takes and `params`, which have no default value, are not passed.
    MissingArgs {
        callee: SmolStr,
        params: Vec<SmolStr>,
    },
    /// E3103.
    UnknownLabel { callee: SmolStr, label: SmolStr },
    /// E3104. Includes naming the same parameter by position and by label.
    DuplicateArg { label: SmolStr },
    /// A named argument in a call of a value without labels (a local variable, a lambda) (E3103).
    LabelOnUnnamedCallee { label: SmolStr },
    /// E3101. Too many fields (`Rect(w, h, d)`), or too few without `..` for a constructor with
    /// positional fields (`Rect(w)`).
    PatternFieldCount {
        ctor: SmolStr,
        expected: usize,
        found: usize,
    },
    /// Fields omitted without `..` in a pattern of a constructor with named fields (E3105, spec
    /// 6.5). `fields` lists all omitted fields in declaration order.
    MissingPatternFields { ctor: SmolStr, fields: Vec<SmolStr> },
    /// E3003. With `integer`, an integer type is required (integer literals); otherwise an
    /// integer type or Float (arithmetic operators, unary minus, `[fn.operator]`).
    NotNumeric { found: Ty, integer: bool },
    /// E3003: unary minus on UInt8, UInt or UInt64 (`[fn.operator]`).
    NegateUnsigned { ty: Ty },
    /// E3004, spec 2.4.
    IntLiteralOutOfRange { literal: SmolStr, ty: Ty },
    /// A field the constructor does not have in an update (E3106, spec 5.3).
    NoField { ty: Ty, field: SmolStr },
    /// No field or function `name` for a field access or a method call (E3106, `[type.rules]`).
    NoFieldOrFunction { ty: Ty, name: SmolStr },
    /// A function found by a method lookup, written without a call (E3106, `[type.rules]`).
    /// `receiver` is the name of x in `x.f`, when it is a variable.
    MethodNotCalled {
        ty: Ty,
        name: SmolStr,
        receiver: Option<SmolStr>,
    },
    /// `self` on the right of `by` in an fn of an impl, outside the receiver of a method reference
    /// (E2108, `[trait.impl]`). `name` is the fn, and `params` the names of the parameters that the
    /// trait declares.
    SelfInDelegation { name: SmolStr, params: Vec<SmolStr> },
    /// A field access or a method call on a type without fields, where no function is found:
    /// enums, primitives, tuples, ... (E3107).
    NoFields { ty: Ty, field: SmolStr },
    /// A field access, or a method call when `call`, on a value whose type is not known yet
    /// (E3005). Needs a type annotation.
    FieldOnUnknownType { field: SmolStr, call: bool },
    /// More than one candidate for a method call (E3110, `[type.rules]`): a field when `field`,
    /// and the functions `qualified` (`User.show`, `Show.show`). `receiver` is the name of x in
    /// `x.f`, when it is a variable.
    AmbiguousMethod {
        ty: Ty,
        name: SmolStr,
        field: bool,
        qualified: Vec<SmolStr>,
        receiver: Option<SmolStr>,
    },
    /// Field access on an opaque type outside its defining module (E2105, spec 4.4).
    OpaqueField { ty: Ty, field: SmolStr },
    /// A top-level fn parameter without a type (E3006, spec 6.1).
    MissingParamType { param: SmolStr },
    /// A local fn parameter without a type (E3006, `[fn.local]`).
    MissingLocalFnParamType { param: SmolStr },
    /// A parameter of a handler's init without a type (E3006, `[effect.handler]`).
    MissingInitParamType { handler: SmolStr, param: SmolStr },
    /// A parameter of a layer without a type (E3006, `[effect.layer]`).
    MissingLayerParamType { layer: SmolStr, param: SmolStr },
    /// E3102, spec 6.5. `missing` holds examples of missing values (`Rect(_, _)`).
    /// `arms` holds those to write as further arms, which have `_` in place of a handler
    /// (`[effect.handler]`).
    NonExhaustiveMatch {
        missing: Vec<SmolStr>,
        arms: Vec<SmolStr>,
    },
    /// A binding pattern that can fail (E3108, spec 6.3). `missing` holds examples of values that
    /// do not match. `ensure` tells whether the module can write an ensure statement instead
    /// (Experimental `ensure`, `[fn.ensure]`), which the help then names.
    RefutableBinding { missing: Vec<SmolStr>, ensure: bool },
    /// A const in a binding pattern that always matches (E3108, `[data.const]`). One in a pattern
    /// that can fail is part of [`DiagnosticKind::RefutableBinding`].
    ConstInBinding { name: SmolStr },
    /// An arm fully covered by the arms above it (W3101, spec 6.5). A warning.
    UnreachableArm,
    /// The instead block of an ensure statement whose pattern always matches and has no guard
    /// (W3101, Experimental `ensure`, `[fn.ensure]`). The span is from `instead` to the end of
    /// the block. A warning.
    UnreachableInstead,
    /// Errors of the body not in the declared E (E3201, spec 7.4). `errors` lists them (tags or
    /// names of set type parameters). `declared` tells whether a `fails` clause was written; if
    /// not, the declaration has no errors and these are unhandled. A const's value cannot fail
    /// either (spec 5.6; `declared` is false).
    UnhandledErrors {
        errors: Vec<SmolStr>,
        declared: bool,
        /// In the arguments of a layer item, which MUST be pure (`[effect.layer]`).
        layer_arg: Option<LayerArg>,
        /// In the default value of a parameter, whose E MUST be empty whatever its fn declares
        /// (Experimental `default-arguments`, `[fn.args]`). `declared` is false.
        default_value: bool,
    },
    /// A non-error value passed to `fail`, or a single-error type parameter instantiated with a
    /// non-error type (E3202, spec 7.2).
    NotAnError { found: Ty },
    /// An `escape` arm pattern that is neither an error constructor nor `_`: a variable (E3203,
    /// `[error.escape]`).
    EscapeArmNotError,
    /// An `escape` arm `_` with a guard (E3203, `[error.escape]`). Reported at the guard.
    EscapeWildcardGuard,
    /// A function value's E not contained in the expected function type's E (E3201, spec 7.4,
    /// 9.2). `expected` and `found` are displayed sets (`Timeout | E`, or `{}` if empty).
    ErrorSetMismatch { expected: SmolStr, found: SmolStr },
    /// An `escape` arm catching an error the expression cannot raise (W3201, spec 7.3). A warning.
    UnraisedError { error: SmolStr },
    /// An `escape` arm `_` on an expression whose E is empty (W3201, `[diag.list]`). A warning.
    NoErrorRaised,
    /// The operand of postfix `!` is not an Option, a Result or Never, or its type is
    /// not determined when inference of the definition finishes (E3204, Experimental
    /// `option-error-operators`, `[type.rules]`).
    DivertOperand { found: Ty },
    /// The E of the operand of postfix `?` does not have `Option.Missing` as a concrete tag
    /// (E3205, Experimental `option-error-operators`). `errors` are its concrete tags, for the
    /// message and the help that suggests `?T?`.
    RejoinNothing { errors: Vec<SmolStr> },
    /// `?T?` on an operand that never raises `T` (W3201, Experimental `option-error-operators`).
    /// A warning.
    RejoinUnraised { error: SmolStr },
    /// The second type argument of `Result` is not a single error type (E3202, Experimental
    /// `option-error-operators`, `[api.result]`).
    ResultNotError { found: Ty },
    /// `Option.Missing` (`error`) in the E of a public declaration `decl` (W3203,
    /// Experimental `option-error-operators`, `[error.fails]`). A warning.
    ///
    /// `returns` is false for a `dyn handler` and a `dyn handler` member, which return no value.
    PublicAbsence {
        error: SmolStr,
        decl: SmolStr,
        returns: bool,
    },
    /// An item `X by S` of a `with` whose X (`effect`) neither the body nor another item uses
    /// (W4201, `[effect.label]`). Only when the body's R is fully known (no hidden set).
    UnusedProvider { effect: SmolStr, is_label: bool },
    /// The capability's effect has no operation of that name (E4401, spec 8.2).
    UnknownOperation { effect: SmolStr, op: SmolStr },
    /// The body's R not contained in the R allowed by the declaration or context (E4301, spec
    /// 8.3, 9.3, 13.3). `effects` lists the effects not contained (tags or names of set type
    /// parameters). `in_task` is true when the effects are required by a task started in a group
    /// or a background, at whose `start` it points; those must be provided outside the `with` of
    /// the group (`[task.group]`).
    /// `hosts` lists the host effects among `effects` (`[effect.host]`), which only the entry
    /// provides. `process` is true when one of `effects` is provided by the layer `Process` of
    /// `Std.Process` and not by `Platform`, and a with on the way to it lists `Platform`.
    UnhandledEffects {
        effects: Vec<SmolStr>,
        context: EffectContext,
        in_task: bool,
        hosts: Vec<SmolStr>,
        process: bool,
        /// A bound item of one of `effects` in a `with` on the way to where it is required
        /// (`[effect.with]`): it provides nothing by name.
        bound: Option<Box<BoundItem>>,
        /// The module whose External is one of `effects` (`[effect.external]`): only the
        /// handlers of that module remove it. Boxed to keep the diagnostic small.
        external: Option<Box<SmolStr>>,
        /// Where Io comes from, when it is one of `effects` (`[effect.host-access]`).
        io: Option<Box<IoSource>>,
    },
    /// A function value's R not contained in the expected function type's R (E4301, spec 9.2).
    /// `expected` and `found` are displayed effect sets (`{ Logger, Clock }`, or `{}` if empty).
    EffectSetMismatch {
        expected: SmolStr,
        found: SmolStr,
        /// Whether a capability in `found` does not fit only because its effect is expected: a
        /// capability is not widened to its effect (`[effect.use]`).
        widened: bool,
        /// The module whose External is in `found` (`[effect.external]`): only the handlers of
        /// that module remove it.
        external: Option<SmolStr>,
    },
    /// E4001, spec 8.4. `ops` lists the missing operations and `members` the missing handler
    /// members (`[effect.handler]`), each in declaration order.
    MissingHandlerOps {
        handler: SmolStr,
        ops: Vec<SmolStr>,
        members: Vec<SmolStr>,
    },
    /// A handler member whose init takes parameters, written as an item of `with` or on the
    /// right of `by` without arguments (E4104, `[effect.with]`, `[effect.label]`). `effect` is
    /// the effect as written: the label for `Audit.Open`. `params` are the parameters' names.
    MissingMemberArgs {
        member: SmolStr,
        effect: SmolStr,
        params: Vec<SmolStr>,
    },
    /// A layer bound to a name in `with` (E4105, `[effect.with]`): it provides more than one
    /// effect.
    BoundLayer { layer: SmolStr },
    /// A handler member opened outside a `with` item and an init (E4106, `[effect.use]`,
    /// `[effect.handler]`).
    /// `kind` is how the member is declared: only one declared with `handler` and parentheses is
    /// opened in an init, and a static one is opened without parentheses (`[effect.dyn-handler]`).
    /// `through` is what it is opened through.
    MemberOutsideInit {
        member: SmolStr,
        effect: SmolStr,
        kind: MemberKind,
        through: OpenedThrough,
    },
    /// A handler member opened as an expression in an init, which is deprecated (W4005,
    /// `[effect.handler]`).
    MemberInInit {
        member: SmolStr,
        effect: SmolStr,
        through: OpenedThrough,
    },
    /// Two effects listed after the `:` of a handler or a handler member have an operation (or
    /// handler member) of the same name (E4012, `[effect.handler]`, `[effect.decl]`).
    SharedOperationName {
        handler: SmolStr,
        op: SmolStr,
        first: SmolStr,
        second: SmolStr,
        is_member: bool,
    },
    /// The same effect listed twice after the `:` of a handler or a handler member (E4012,
    /// `[effect.handler]`, `[effect.decl]`).
    RepeatedHandlerEffect {
        handler: SmolStr,
        effect: SmolStr,
        is_member: bool,
    },
    /// A capability passed as the type of effects it does not have (E4403, `[effect.use]`).
    /// `expected` and `found` are the types as displayed; `missing` the effects it lacks.
    MissingCapabilityEffects {
        expected: SmolStr,
        found: SmolStr,
        missing: Vec<SmolStr>,
    },
    /// An inner handler that does not fit the handler member it implements (E4011,
    /// `[effect.handler]`).
    InnerHandlerMismatch {
        handler: SmolStr,
        member: SmolStr,
        effect: SmolStr,
        reason: Box<InnerHandlerMismatch>,
    },
    /// E4002, spec 8.4.
    DuplicateHandlerOp { op: SmolStr },
    /// A handler operation's parameter count differs from the effect's declaration (E3101,
    /// spec 8.4).
    ///
    /// Or that of the implementation of a `dyn handler` member (`member`).
    HandlerOpArgCount {
        op: SmolStr,
        member: bool,
        expected: usize,
        found: usize,
    },
    /// Handlers in the same `with` or layer depend on each other's effects in a cycle (E4101,
    /// spec 8.3, 8.5, 14.2). `cycle` names the handlers along the cycle, repeating the first one
    /// at the end.
    HandlerCycle { cycle: Vec<SmolStr> },
    /// Consts whose values certainly evaluate each other (E2113, spec 5.6). `cycle` names the
    /// consts along the cycle, repeating the first one at the end.
    ConstCycle { cycle: Vec<SmolStr> },
    /// A handler value's constructor used outside that handler's `init` (E4005, spec 8.4).
    /// `item` is how an item of `with` opens the handler (`Counter(...)`, `[effect.with]`).
    HandlerCtorOutsideInit { handler: SmolStr, item: SmolStr },
    /// A handler with fields but no `init` (E4006, spec 8.4).
    MissingInit { handler: SmolStr },
    /// A handler whose init takes parameters, written without arguments (E4104,
    /// `[effect.handler]`). `params` are the parameters' names.
    MissingInitArgs {
        handler: SmolStr,
        params: Vec<SmolStr>,
    },
    /// A layer with parameters, written without arguments as an item of a `with` or of another
    /// `layer` (E4104, `[effect.layer]`). `params` are the parameters' names.
    MissingLayerArgs {
        layer: SmolStr,
        params: Vec<SmolStr>,
    },
    /// Arguments written for something that takes none (E4104, `[effect.with]`). With `parens`,
    /// an argument is written for a handler whose init takes no parameters or a layer without
    /// parameters, which keep the parentheses. Without, parentheses, also empty, are written
    /// after a handler that has no init, fields or release, a label, or an effect on the right of
    /// `by`. `kind` names what it is (`handler`, `layer`, `label`, `effect`).
    UnexpectedInitArgs {
        name: SmolStr,
        kind: &'static str,
        parens: bool,
    },
    /// An item of a `with` or a layer, or the right of `by`, written without the parentheses it
    /// has to have (E4108, `[effect.with]`). Checking goes on as if it had `()`. `name` is what it
    /// opens (`FakeKv`, `AppBase`, `Files.Scratch`), and `kind` names what that is (`handler`,
    /// `layer`, `handler member`).
    ItemWithoutParens { name: SmolStr, kind: &'static str },
    /// E4007, spec 8.4. `errors` lists the errors the release can raise.
    ReleaseFails {
        handler: SmolStr,
        errors: Vec<SmolStr>,
    },
    /// Yield in the R of the release of `handler` (E4016, `[effect.handler]`).
    ReleaseYields { handler: SmolStr },
    /// Two items (handlers or handler members) in a layer provide the same effect (E4102,
    /// `[effect.layer]`). `first` is the one listed first. If the same handler or handler member
    /// is listed twice, `first` and `second` are the same, and `is_member` distinguishes them.
    DuplicateLayerEffect {
        layer: SmolStr,
        effect: SmolStr,
        first: SmolStr,
        second: SmolStr,
        /// How items of `with` open the layer and `second` (`Loud()`, `Quiet`, `[effect.with]`).
        items: Box<(SmolStr, SmolStr)>,
        is_member: bool,
    },
    /// Layers include each other in a cycle (E4103, spec 8.5). `cycle` names the layers along the
    /// cycle, repeating the first one at the end.
    LayerCycle { cycle: Vec<SmolStr> },
    /// The base of a label cannot be used (E4201, issue #255): another label, or a built-in
    /// effect (Async, Tasks).
    LabelBase {
        label: SmolStr,
        base: SmolStr,
        reason: LabelBaseReason,
    },
    /// The source of an item `X by S` cannot serve X (E4203, `[effect.label]`). `effect` is X, and
    /// `label_of` its underlying effect if it is a label. `source` is S as written, without
    /// arguments.
    SourceMismatch {
        effect: SmolStr,
        label_of: Option<SmolStr>,
        source: SmolStr,
        reason: SourceMismatchReason,
    },
    /// Two items `X by S` for the same X in one `with` (E4204, `[effect.label]`).
    ProvidedTwice { effect: SmolStr, is_label: bool },
    /// A handler or a handler member written for a label (E4003, `[effect.label]`,
    /// `[effect.decl]`). A label takes a handler of its base with `by`. `owner` is `Some` with the
    /// enclosing effect's name for a handler member declaration. `item` is how the right of `by`
    /// opens the handler (`HandlerA`, `Files.OpenAudit(...)`, `[effect.with]`).
    HandlerOfLabel {
        handler: SmolStr,
        item: SmolStr,
        label: SmolStr,
        base: SmolStr,
        owner: Option<SmolStr>,
    },
    /// A handler or a handler member written for a host effect, a host kind or External (E4003,
    /// `[effect.host]`, `[effect.external]`, `[effect.decl]`).
    HostEffectHandler {
        handler: SmolStr,
        effect: SmolStr,
        is_member: bool,
    },
    /// A handler or a handler member written for a built-in effect such as Tasks (E4003,
    /// `[task.group]`, `[effect.decl]`). `provider` names the handler that provides it
    /// (`Tasks`).
    IntrinsicHandler {
        handler: SmolStr,
        effect: SmolStr,
        provider: SmolStr,
        is_member: bool,
    },
    /// Type parameters on an operation of a user effect (E1213, spec 8.1). Only built-in effects
    /// may have them.
    OpTypeParams { op: SmolStr },
    /// `use` of a host effect, a host kind or External, or a named item that binds one (`bound`,
    /// `x = Async`, `[effect.with]`) (E4402, `[effect.host]`, `[effect.external]`). None has
    /// operations; only the host provides them. `host_kind` and `external` tell the last two
    /// apart.
    UseHostEffect {
        effect: SmolStr,
        bound: bool,
        host_kind: bool,
        external: bool,
    },
    /// An effect other than ProcessHost and PageHost in the uses clause of an external function
    /// (E5002, `[ext.call]`), Async and a set type parameter included. At the effect. `added`
    /// is its name when it is External or Io, which are added without being written.
    ExternalUses {
        function: SmolStr,
        added: Option<SmolStr>,
    },
    /// A uses clause on a pure fn (E5002, `[ext.decl]`). At the clause.
    UsesOnPure,
    /// `uses {}` on an external function that is not a `suspend fn`, which declares a pure fn
    /// (W5001, `[ext.decl]`). At the clause.
    ExternalUsesNothing,
    /// An effect declared in source without operations (E4010, `[effect.decl]`). At the name.
    EffectWithoutOps { effect: SmolStr },
    /// The body of an implementation of a non-suspend operation contains a call that may suspend
    /// (E4303, spec 8.1). `op` names the implementation; `call` says why the call may suspend.
    /// Reported once per call.
    SuspendingFnOp { op: SmolStr, call: SuspendingCall },
    /// The init or the release of an inner handler that implements a handler member without
    /// `suspend` contains a call that may suspend, and its R is not Immediate (E4303,
    /// `[effect.decl]`). Reported once per call.
    SuspendingMemberPart {
        /// Whether it is a `dyn handler` member.
        is_dyn: bool,
        member: SmolStr,
        effect: SmolStr,
        call: SuspendingCall,
    },
    /// The right side of a `for` is not a function that takes a capability of `Yield` (E3001,
    /// `[fn.loop]`).
    ForSource { found: Ty },
    /// The implementation of an operation is written `suspend fn` (E4017, `[effect.handler]`):
    /// the form before 0.30. `takes_resume`: with a last parameter `resume`.
    SuspendImpl { op: SmolStr, takes_resume: bool },
    /// `suspend` written on a top-level `dyn handler`, or with `member` on the implementation of a
    /// `dyn handler` member (E4017, `[effect.dyn-handler]`).
    SuspendDynHandler { handler: SmolStr, member: bool },
    /// A provide position of the `dyn handler` that is neither `provide` nor of type Never (E4019,
    /// `[effect.dyn-handler]`). `is_loop` is a loop expression.
    MissingProvide { is_loop: bool },
    /// Effects used by name in a body of a handler where only captured capabilities can be used
    /// (E4301, `[effect.dyn-handler]`), or, with `deprecated`, are to be from the stabilization of
    /// `dyn-handler` (W4003, `[effect.handler]`).
    UsedByName(Box<UsedByName>),
    /// The name of an effect with type parameters where only a capability or a label is to stand
    /// (W4301, `[effect.decl]`). A warning.
    GenericEffectByName(Box<GenericEffectByName>),
    /// An item without a name provides an effect with type parameters by name (W4102,
    /// `[effect.decl]`, `[effect.with]`). A warning.
    GenericEffectProvided(Box<GenericEffectProvided>),
    /// An item opens the test handler `handler` of std without arguments, which takes its states
    /// as arguments from the next minor version (W4103, `[effect.state]`). A warning.
    TestHandlerWithoutStates { handler: SmolStr },
    /// The fn `function` with `@entry(Http.serve)`, which takes the capability of its background
    /// from the next minor version (W5101, `[lib.http-service]`). A warning. `request` is the name
    /// of its first parameter, and `errors` the errors of the tasks that it starts, displayed;
    /// `None` when it starts none.
    ServeWithoutBackground {
        function: SmolStr,
        request: SmolStr,
        errors: Option<SmolStr>,
    },
    /// An effect set required to be `Immediate` contains an effect that may suspend, or a set not
    /// known to be Immediate (E4302, spec 9.5). `effects` lists the effects that may suspend
    /// (those with a suspend fn, or Async); `sets` names set type parameters without an
    /// `Immediate` bound; `required` says what required it.
    NotImmediate {
        effects: Vec<SmolStr>,
        sets: Vec<SmolStr>,
        required: SetBound,
    },
    /// An effect set required to be `Pure` has elements that are not host kinds (E4302,
    /// `[type.effect-bound]`): `effects`, the capabilities `caps`, and `sets`, set type parameters
    /// without a `Pure` bound. `required` says what required it.
    NotPure {
        effects: Vec<SmolStr>,
        caps: Vec<SmolStr>,
        sets: Vec<SmolStr>,
        required: SetBound,
    },
    /// E3002. The solution of the set variable `var` contains the set itself, in a type argument
    /// of one of its elements: `A = fn() -> Bool uses { Sink[A] }` has no finite type. `set` is
    /// the solution, with the inner occurrence left as `var`; `effects` is whether it is an
    /// effect set.
    InfiniteSet {
        var: crate::ty::RowVar,
        set: crate::ty::Row,
        effects: bool,
    },
    /// A capability leaves what made it (E4405, `[effect.escape]`): the value of a `with` body, or
    /// the R of the `with`, contains it, or it goes into a type fixed outside. `cap` is how the
    /// language server names it; `made_at` is where it is made.
    CapabilityLeak {
        cap: SmolStr,
        from: LeakFrom,
        made_at: Option<Span>,
    },
    /// The capability set of a capability type does not fit the set expected there, for a
    /// reason other than a leak (`[type.rules]`): a name of an effect or the set of a parameter
    /// where the result type of a function records other parameters (E3001).
    CapabilitySetMismatch { expected: SmolStr, found: SmolStr },
    /// The result type of an operation contains a capability type, or a capability-bound type of
    /// another effect than the operation's own (E4406, `[effect.handler]`). `ty` is what is
    /// written there (`use Conn`).
    CapabilityInOpResult { op: SmolStr, ty: SmolStr },
    /// The type of a field of an error holds a capability (E4411, `[error.decl]`). `ty` is the
    /// capability type or the capability-bound type (`use Counter`, `Task[Int]`), and `through` the
    /// type or enum that the field holds it through.
    CapabilityInError {
        ty: SmolStr,
        through: Option<SmolStr>,
    },
    /// The operation `op` that waits for a capability-bound value (`join` of Tasks), called through
    /// a capability rather than on the value (E4409, `[task.group]`).
    /// `ty` is the type of the value.
    BoundOpThroughCapability { op: SmolStr, ty: SmolStr },
    /// An operation of the bundled std by its old name (E2115, `[task.queue]`).
    RenamedOperation { old: SmolStr, new: SmolStr },
    /// A value of a capability-bound type is constructed outside a handler of its effect (E4407,
    /// `[type.rules]`).
    BoundTypeOutsideHandler { ty: SmolStr, effect: SmolStr },
    /// `Immediate` or `Pure` (`constraint`) on a type parameter that is not an effect set (E4304,
    /// spec 9.5).
    SetConstraintOnNonEffect {
        constraint: &'static str,
        param: SmolStr,
    },
    /// `Capability` on an error set or effect set type parameter (E4408, `[trait.builtin]`).
    /// `set` is the clause the parameter is used in.
    CapabilityOnSet { param: SmolStr, set: SetKind },
    /// An impl of a built-in trait that is determined automatically, Immediate, Pure or Capability
    /// (E3312, `[trait.builtin]`).
    AutoTraitImpl { trait_name: SmolStr },
    /// A set (`{ Db }`, `A | B`) in a non-set type argument position (E3008, spec 9.2).
    SetAsType,
    /// An effect name in a non-set type argument position (E2110, spec 8.2). Name resolution lets
    /// effect names through in type argument positions, so type inference checks this.
    EffectAsType { name: SmolStr },
    /// Missing type arguments of an effect with type parameters (E4008, spec 8.1): `use State`
    /// and `handler H: State`. `handler` names the handler in the handler case; `params`
    /// names the effect's type parameters. `open` is how an item opens the built-in handler with
    /// the name of the effect (`Queue(capacity: ...)`), for a named item (`x = Queue`,
    /// `[effect.with]`), which may have meant it.
    MissingEffectTypeArgs {
        effect: SmolStr,
        params: Vec<SmolStr>,
        handler: Option<SmolStr>,
        open: Option<SmolStr>,
    },
    /// An effect type parameter used as a set (E4009, spec 8.1). Effect type parameters are
    /// ordinary types only.
    EffectParamNotType { effect: SmolStr, param: SmolStr },
    /// A handler type parameter used as a set (E4009, `[effect.handler]`). At the type
    /// parameter.
    HandlerParamNotType { handler: SmolStr, param: SmolStr },
    /// A handler type parameter that appears neither in the effects after its colon, nor in the
    /// type of a field, nor in the type of a parameter of its init (E4013, `[effect.handler]`).
    /// At the type parameter.
    UnusedHandlerParam { handler: SmolStr, param: SmolStr },
    /// Type parameters on an inner handler (E1213, `[effect.handler]`). At the first one.
    InnerHandlerTypeParams { handler: SmolStr },
    /// The type arguments of a handler with type parameters at an item of a `with`, of a layer
    /// or on the right of `by` are not determined (E4107, `[effect.with]`, `[effect.layer]`,
    /// `[effect.label]`). `handler` is shown with its type parameters (`Memory[S]`).
    HandlerArgsUnknown {
        handler: SmolStr,
        reason: HandlerArgsReason,
    },
    /// Something other than a tag of the right kind or a set type parameter in a set type
    /// argument of a named type (the `E` of `Handler[E, R]`) (E3007, spec 9.2). `effects` is
    /// whether it is an effect-set position; `found` describes what was written.
    SetArgMismatch {
        param: SmolStr,
        ty: SmolStr,
        effects: bool,
        found: SmolStr,
    },
}

/// Why the type arguments of an item are not determined (E4107).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandlerArgsReason {
    /// Nothing determines them, at an item of a `with` or on the right of `by`.
    Unknown,
    /// Nothing determines them at an item of a layer, which infers them only from the arguments
    /// of init (`[effect.layer]`).
    Layer,
    /// Two or more effects of the body, or of the requirements of the other items, fit. The
    /// first two, displayed.
    Several { first: SmolStr, second: SmolStr },
    /// The item may override an effect of another item of the same `with`: the effect, that
    /// item's handler, and where that item is written.
    Overrides {
        effect: SmolStr,
        other: SmolStr,
        at: Span,
    },
}

/// Why a call in the body of an fn operation implementation may suspend
/// ([`DiagnosticKind::SuspendingFnOp`], spec 8.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuspendingCall {
    /// A call of a suspend fn operation.
    Op { effect: SmolStr, op: SmolStr },
    /// A call of an `@external suspend fn`.
    External { callee: SmolStr },
    /// A `for`, which waits in `next` of its generator (`[fn.loop]`).
    For,
    /// Opening a `suspend handler` or `suspend dyn handler` member, as an item of `with` or, for
    /// the former, as a call inside an init (`[effect.decl]`).
    Member {
        effect: SmolStr,
        member: SmolStr,
        is_dyn: bool,
    },
    /// A `with` that opens `handler`, whose release (or otherwise init, or setup of a
    /// `dyn handler`) may suspend.
    Handler {
        handler: SmolStr,
        release: bool,
        is_dyn: bool,
    },
    /// A call of a function or function value whose R is not Immediate. `callee` is the name of
    /// the function or local variable called; `effects` lists the effects in R that may suspend
    /// (those with a suspend fn, or Async).
    Fn {
        callee: Option<SmolStr>,
        effects: Vec<SmolStr>,
    },
}

/// Why the source of an item `X by S` cannot serve X ([`DiagnosticKind::SourceMismatch`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceMismatchReason {
    /// These effects are what the source provides.
    Provides(SmolStr),
    /// The source is a value of this type, not a capability.
    Type(Ty),
    /// The source is X itself.
    Itself,
}

/// Why a label's base cannot be used (E4201).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LabelBaseReason {
    /// The base is a label itself, of the effect named. A label's base is always an effect with
    /// operations.
    Label(SmolStr),
    /// The base is a built-in effect that only the runtime or a scope function provides.
    BuiltIn,
}

/// What a handler member is opened through ([`DiagnosticKind::MemberOutsideInit`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenedThrough {
    /// The name of its effect (`Files.Open(p)`).
    Effect,
    /// The capability in the variable of this name (`fs.Open(p)`).
    Variable(SmolStr),
    /// Another expression that makes a capability (`box.files.Open(p)`), which an item of `with`
    /// cannot write.
    Expr,
}

/// A bound item that provides an effect only through its capability ([`DiagnosticKind::UnhandledEffects`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundItem {
    /// The item, as written in the `with`.
    pub span: Span,
    /// The name it is bound to.
    pub name: SmolStr,
    /// The effect it would provide by name without the name.
    pub effect: SmolStr,
    /// Whether an item without the name would be W4102 (`[effect.decl]`). False for State, which a
    /// test handler of std finds only by name.
    pub keep_name: bool,
}

/// Where the set that R must be contained in came from ([`DiagnosticKind::UnhandledEffects`]).
/// How an inner handler does not fit its handler member (E4011).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InnerHandlerMismatch {
    /// Its init does not take the parameters of the member (`params` as declared, displayed);
    /// `found` is what the init takes, or `None` without an init.
    Params {
        params: SmolStr,
        found: Option<SmolStr>,
    },
    /// It implements another effect than the member declares.
    Effect { expected: SmolStr, found: SmolStr },
    /// It is written in another form than the member is declared with (`[effect.dyn-handler]`).
    Form { member: MemberKind },
}

/// See [`DiagnosticKind::GenericEffectByName`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenericEffectByName {
    /// The effect with its type arguments, if they are known.
    pub effect: SmolStr,
    pub example: CapabilityExample,
    /// How an item opens the built-in handler with the name of the effect (`Queue(capacity:
    /// ...)`), for a named item (`q = Queue`), which may have meant it.
    pub open: Option<SmolStr>,
    pub note: Option<RewrittenLater>,
}

/// Std provides or requires the effect by name until the next minor version, so a use of it may
/// have to wait for that version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RewrittenLater {
    /// A State that a test handler requires (W4103).
    State,
    /// The Spawn that `Http.serve` provides (W5101).
    Spawn,
}

/// See [`DiagnosticKind::GenericEffectProvided`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenericEffectProvided {
    /// The effect with its type arguments, if they are known.
    pub effect: SmolStr,
    pub instead: ProvidedInstead,
    /// Whether the effect is State of std ([`RewrittenLater::State`]).
    pub is_state: bool,
}

/// What to write instead of an item that provides an effect with type parameters by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvidedInstead {
    /// `name = item`, for a handler or a handler member in a with.
    Named { name: SmolStr, item: SmolStr },
    /// The capability itself, for an item `X by S`, or a label of `label`, which is `None` for a
    /// built-in effect ([`CapabilityExample::label`]).
    Capability { label: Option<SmolStr> },
    /// A parameter of the layer.
    LayerParameter,
}

/// See [`DiagnosticKind::UsedByName`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsedByName {
    pub part: HandlerBodyPart,
    pub effects: Vec<SmolStr>,
    /// The first of `effects` with its type arguments, as the help writes it in a with.
    pub provide: SmolStr,
    /// Whether that effect has type parameters, so that the help does not use it by name
    /// (`[effect.decl]`).
    pub is_generic: bool,
    /// The top-level handler.
    pub handler: SmolStr,
    /// Whether the top-level handler is a `dyn handler`.
    pub is_dyn: bool,
    /// Whether the effect comes from a function that is called or a handler that is opened.
    pub through: bool,
    pub deprecated: bool,
}

/// A body of a handler, with the name of the operation or the handler member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandlerBodyPart {
    Operation(SmolStr),
    Init(SmolStr),
    Setup(SmolStr),
    Release(SmolStr),
}

/// Where the host effect Io in a body comes from, for the note of E4301 (`[effect.host-access]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IoSource {
    /// The item of a with whose handler requires it, or the function whose call adds it.
    Named(SmolStr),
    /// A call of a callee without a name.
    Call,
}

/// The set type parameter `param` of `callee`, whose bound, written or inferred, requires an
/// effect set to be `Immediate` or `Pure` ([`DiagnosticKind::NotImmediate`],
/// [`DiagnosticKind::NotPure`], `[type.effect-bound]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetBound {
    pub param: SmolStr,
    pub callee: SmolStr,
}

/// Where a type that is not a boundary type is ([`DiagnosticKind::NotBoundaryExternal`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoundaryPlace {
    /// The type of a parameter in the declaration.
    Param,
    /// The return type in the declaration.
    Return,
    /// Given to the type parameter named, at a reference.
    TypeParam(SmolStr),
}

/// What a type that is not a boundary type is, which decides the message and the help
/// ([`DiagnosticKind::NotBoundaryExternal`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NonBoundary {
    Function,
    /// A type parameter written in the definition with the reference.
    TypeParam,
    /// A type parameter that generalization made of the definition with the reference. Nothing in
    /// the source has its name.
    GeneralizedParam,
    /// `Self` in a trait.
    SelfParam,
    /// A type that inference does not determine, or an Array of one.
    Undetermined,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectContext {
    /// A `uses` clause written on the fn (spec 9.3).
    Declared,
    /// A const's value, which cannot have effects (spec 5.6).
    Const,
    /// The default value of a parameter, whose R MUST be empty whatever its fn declares
    /// (Experimental `default-arguments`, `[fn.args]`).
    DefaultValue,
    /// `main`, whose R must be empty except for Async, Io and ProcessHost (spec 8.3,
    /// `[effect.host]`).
    Main,
    /// A test function, whose R must be empty except for Async, Io and ProcessHost (spec 13.3).
    Test { name: SmolStr },
    /// An `@export` fn, whose R must be empty except for Async and Io (`[ext.export]`) and, for an entry
    /// adapter and a fn made by `@entry`, the host kinds that the adapter declares
    /// (`[ext.entry]`), which `hosts` lists.
    Export { name: SmolStr, hosts: Vec<SmolStr> },
    /// The arguments of a layer item, which MUST be pure (`[effect.layer]`).
    LayerArg(Box<LayerArg>),
}

impl EffectContext {
    /// The host effects that the entry of this context provides (`[effect.host]`), Async and Io first.
    /// Empty for a context that is not an entry.
    pub fn provided_hosts(&self) -> Vec<SmolStr> {
        match self {
            EffectContext::Main | EffectContext::Test { .. } => {
                vec!["Async".into(), "Io".into(), "ProcessHost".into()]
            }
            EffectContext::Export { hosts, .. } => {
                let mut all = vec![SmolStr::new("Async"), SmolStr::new("Io")];
                all.extend(hosts.iter().cloned());
                all
            }
            EffectContext::Declared
            | EffectContext::Const
            | EffectContext::DefaultValue
            | EffectContext::LayerArg(_) => Vec::new(),
        }
    }
}

/// An item of a layer with arguments (`WorkerKv(binding: "KV")` in `layer AppLive`), where E and
/// R MUST be empty (`[effect.layer]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerArg {
    pub layer: SmolStr,
    /// How an item of `with` opens the layer (`AppLive()`, `[effect.with]`).
    pub layer_item: SmolStr,
    pub handler: SmolStr,
}

impl DiagnosticKind {
    /// E4402 for `effect`, which only the host provides. `bound` tells a named item from `use`.
    pub(crate) fn use_host_effect(program: &Program, effect: DefId, bound: bool) -> Self {
        DiagnosticKind::UseHostEffect {
            bound,
            effect: program.defs[effect].name.clone(),
            host_kind: program.is_host_kind(effect),
            external: program.is_external_effect(effect),
        }
    }

    /// Otherwise an error.
    pub fn is_warning(&self) -> bool {
        matches!(
            self,
            DiagnosticKind::UnreachableArm
                | DiagnosticKind::UnreachableInstead
                | DiagnosticKind::UnraisedError { .. }
                | DiagnosticKind::NoErrorRaised
                | DiagnosticKind::RejoinUnraised { .. }
                | DiagnosticKind::PublicAbsence { .. }
                | DiagnosticKind::UnusedProvider { .. }
                | DiagnosticKind::UnusedDerive { .. }
                | DiagnosticKind::MainValueDiscarded { .. }
                | DiagnosticKind::UnusedTypeParam { .. }
                | DiagnosticKind::ExternalUsesNothing
                | DiagnosticKind::MemberInInit { .. }
                | DiagnosticKind::GenericEffectByName(_)
                | DiagnosticKind::GenericEffectProvided(_)
                | DiagnosticKind::TestHandlerWithoutStates { .. }
                | DiagnosticKind::ServeWithoutBackground { .. }
        )
    }
}

/// The contents of [`DiagnosticKind::MatchOnLogical`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchOnLogical {
    pub error: TypeError,
    /// `&&` or `||`.
    pub op: &'static str,
    /// The whole operator expression.
    pub scrutinee: Span,
}

/// What a leaking capability leaves (E4405, [`DiagnosticKind::CapabilityLeak`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeakFrom {
    /// The `with` that made it.
    With,
    /// The call that an effect alias was passed to as an argument, which is the body of a `with`
    /// that is not written (`[effect.use]`).
    AliasedCall,
    /// A function that provides its effect, or the capability, to the function passed to it
    /// (`Tasks`).
    Call(SmolStr),
    /// An operation, the init or the release of the handler whose `self` it is.
    Handler(SmolStr),
    /// A function placed at a quantified function type, which receives the capability and returns
    /// it.
    Quantified,
    /// The same, when the capability goes into a type fixed outside the function: the function puts
    /// it in a value outside, or the function is bound to a name outside, and its parameter has the
    /// one type of that name.
    QuantifiedKept,
    /// The same, when the function neither returns the capability nor keeps it: it is bound to a
    /// name and used elsewhere too, and its type is not generalized over the capability that it
    /// takes (`[fn.block]`), so the other use has the capability in its R.
    QuantifiedReuse,
}
