//! Inference of fn and const bodies: assigns types to expressions and patterns.
//!
//! A [`BodyInfer`] is created per group of mutually referring definitions (a strongly connected
//! component of the call graph), and expressions are inferred bottom-up. On a type mismatch, a
//! diagnostic with the expression's span is pushed and inference continues. Definitions without
//! a declared type (fns without a return type or `uses` clause, consts without a type) are
//! referred to monomorphically within the group and generalized once the group is inferred
//! ([`crate::check`]). Handlers are definitions in the group too: their operation bodies are
//! inferred and their dependencies (the R of the operation bodies) computed.

use crate::sparse::SparseMap;
use crate::ty::{
    CapElem, ParamKind, Prim, Row, RowElem, RowVar, Tag, Ty, TyParam, TyVar, substitute,
};
use emela_resolve::hir::{
    Arg, Arm, BinaryOp, Block, DefId, DefKind, DefModule, ExprId, ExprKind, FnSig, Item, Label,
    Literal, LocalId, Param, PatId, PatKind, Program, Res, Span, Stmt, StrPart, TypeId, UnaryOp,
    int_literal_value,
};
use la_arena::{ArenaMap, Idx};
use rustc_hash::{FxHashMap, FxHashSet};
use smol_str::SmolStr;

use crate::decl::builtin::Builtins;
use crate::decl::lower::{Omitted, Scope, TyTable, has_omitted_fails, is_intrinsic_effect};
use crate::decl::signature::{FnParams, Signature, Signatures, param_labels};
use crate::decl::traits::Traits;
use crate::diagnostic::{Diagnostic, DiagnosticKind, EffectContext, MatchOnLogical};
use crate::exhaustiveness::coverage::Shapes;
use crate::exhaustiveness::{Witness, check_match};
use crate::infer::{InferCtx, Origin, SetKind, TypeError, TypeErrorKind};

mod args;
mod boundary;
mod by_name;
mod calls;
mod capabilities;
mod delegations;
mod effects;
mod errors;
mod growth;
mod handlers;
pub(crate) use handlers::in_provide;
mod items;
mod lambdas;
mod members;
mod methods;
mod nested;
mod non_patterns;
mod operators;
mod patterns;
mod pure;
mod refs;
pub(crate) use refs::without_sets;
mod suspend;
mod with;
pub(crate) use with::item_with_params;

/// The result of inferring one group of definitions. Types have unification bindings followed.
#[derive(Default)]
pub(crate) struct BodyTypes {
    pub(crate) exprs: SparseMap<ExprId, Ty>,
    pub(crate) pats: SparseMap<PatId, Ty>,
    pub(crate) locals: SparseMap<LocalId, Ty>,
    /// The definition whose body a local variable belongs to.
    pub(crate) local_owner: SparseMap<LocalId, DefId>,
    pub(crate) fields: SparseMap<ExprId, usize>,
    pub(crate) calls: SparseMap<ExprId, Vec<Option<ExprId>>>,
    pub(crate) type_args: SparseMap<ExprId, Vec<Ty>>,
    /// References to generic definitions → the sets instantiating set type parameters.
    pub(crate) type_rows: SparseMap<ExprId, Vec<Row>>,
    /// For definitions without a declared type: generalized set variables and the indices of
    /// their type parameters.
    pub(crate) generalized_rows: Vec<(DefId, Vec<(RowVar, u32)>)>,
    /// For definitions without a declared type: generalized type variables and the indices of
    /// their type parameters.
    pub(crate) generalized_tys: Vec<(DefId, Vec<(TyVar, u32)>)>,
    pub(crate) pat_fields: SparseMap<PatId, Vec<Option<PatId>>>,
    pub(crate) diags: Vec<Diagnostic>,
    /// The generalized declared types of definitions that had none.
    pub(crate) inferred: Vec<(DefId, Signature)>,
    /// The error set E of each expression (spec 9.4).
    pub(crate) errors: SparseMap<ExprId, Row>,
    /// The effect set R of each expression (spec 9.4).
    pub(crate) effects: SparseMap<ExprId, Row>,
    /// References to capability operations (the `Field` expression of `log.info`) → the effect
    /// operation's definition.
    pub(crate) ops: SparseMap<ExprId, DefId>,
    /// Openings of handler members (`[effect.handler]`, `[effect.with]`) → the member: the callee
    /// of `Files.Open(p)` or `fs.Open(p)` in an init, and the capability of an item `x = fs.Open(p)`.
    pub(crate) members: SparseMap<ExprId, DefId>,
    /// Handler members opened inside an init through a handler that a `with` inside the init
    /// provides → that `with`: they are released at its end (`[effect.handler]`).
    pub(crate) member_open_withs: SparseMap<ExprId, ExprId>,
    /// Method calls (the `Field` callee of `x.f(a)`) → the function they call.
    pub(crate) methods: SparseMap<ExprId, DefId>,
    /// Dependencies of the group's handlers (the union of the R of init, release and the
    /// operation bodies).
    pub(crate) handler_uses: Vec<(DefId, Row)>,
    /// The init E of the group's handlers.
    pub(crate) handler_fails: Vec<(DefId, Row)>,
    /// `with` expressions → handlers in initialization order (layers expanded, later handlers
    /// overriding earlier ones).
    pub(crate) with_handlers: SparseMap<ExprId, crate::decl::layer::WithInfo>,
    /// `with` expressions → per item, the arguments of init reordered by parameter.
    pub(crate) with_args: SparseMap<ExprId, Vec<Vec<Option<ExprId>>>>,
    /// Arguments whose capability is passed as fewer effects (`[effect.use]`) → the effects of
    /// the parameter.
    pub(crate) narrowings: SparseMap<ExprId, Vec<Tag>>,
    /// `self` passed as the capability of its handler ([`BodyInfer::self_as_capability`]).
    pub(crate) self_caps: FxHashSet<ExprId>,
    /// Layers → per member, the arguments of init reordered by parameter.
    pub(crate) layer_args: Vec<(DefId, Vec<Vec<Option<ExprId>>>)>,
    /// `with` expressions → per item, the type arguments of the handler with type parameters
    /// that supplies it (`[effect.with]`). Empty for other items.
    pub(crate) with_ty_args: SparseMap<ExprId, Vec<Vec<Ty>>>,
    /// Layers → per member, the type arguments of a handler with type parameters
    /// (`[effect.layer]`).
    pub(crate) layer_ty_args: Vec<(DefId, Vec<Vec<Ty>>)>,
    /// Layers → per member, the opened handler member if it is a handler member item.
    pub(crate) layer_members: Vec<(DefId, Vec<Option<crate::decl::layer::LayerMemberOpened>>)>,
    /// Layers → per member, the capability-set arguments passed to a nested layer.
    pub(crate) layer_cap_args: Vec<(DefId, Vec<Vec<Row>>)>,
    pub(crate) waiting_parts: Vec<WaitingPart>,
    /// See [`crate::ProgramTypes::by_name`].
    pub(crate) by_name: Vec<Span>,
    pub(crate) non_suspending_bodies: Vec<NonSuspendingBody>,
    /// See [`BodyInfer::non_patterns`].
    pub(crate) non_patterns: Vec<(DefId, ExprId)>,
}

/// An init or a release whose R is not Immediate, for [`crate::check::waiting_handlers`].
pub(crate) struct WaitingPart {
    pub(crate) handler: DefId,
    /// Otherwise init.
    pub(crate) release: bool,
    /// Whether its body contains a call that may suspend.
    pub(crate) waits: bool,
    /// The `with` expressions in its body, outside anonymous functions.
    pub(crate) withs: Vec<ExprId>,
}

/// A body that must not suspend (E4303) and whose R is not Immediate, for
/// [`crate::check::waiting_handlers`].
pub(crate) struct NonSuspendingBody {
    /// The `with` expressions in it, outside anonymous functions.
    pub(crate) withs: Vec<ExprId>,
    /// E4303 for the body, without the call.
    pub(crate) kind: DiagnosticKind,
}

/// A handler operation body ([`BodyInfer::infer_handler`]), used when computing E and R.
struct HandlerBody {
    handler: DefId,
    /// The operation's index within the handler (`HandlerItem::ops`).
    index: usize,
    body: ExprId,
    /// The E of the effect operation's declaration.
    fails: Row,
    /// Whether it implements a suspend fn. fn operation bodies cannot suspend (E4303).
    suspend: bool,
}

/// A handler's init or release body, used when computing E and R.
struct HandlerPart {
    handler: DefId,
    body: ExprId,
    /// Otherwise init. release's E must be empty (spec 8.4).
    release: bool,
}

/// A local fn of a body being inferred (`[fn.local]`), for computing E and R once the types are
/// settled.
struct LocalFnInfo {
    /// The parameter names, the labels of its named arguments (`[fn.args]`).
    labels: Vec<Option<SmolStr>>,
    body: ExprId,
    /// The E and R of its type. The E and R of the body are contained in them.
    fails: Row,
    uses: Row,
    /// Whether its E is declared (`-> T` is written, with or without `fails`). Then the E of the
    /// body is checked against it (E3201); otherwise it is a set variable.
    fails_declared: bool,
    /// Whether `fails` is written, for the message of E3201.
    fails_written: bool,
    /// Whether `uses` is written. Then the R of the body is checked against it (E4301).
    uses_written: bool,
}

/// Handler facts computed in earlier groups.
pub(crate) struct HandlerFacts<'a> {
    /// Dependencies (the union of the R of init, release and the operation bodies).
    pub(crate) uses: &'a ArenaMap<DefId, Row>,
    /// init's E, which goes into the E of `with` (spec 9.4).
    pub(crate) fails: &'a ArenaMap<DefId, Row>,
    /// The type arguments of the members of layers (`[effect.layer]`).
    pub(crate) layer_ty_args: &'a ArenaMap<DefId, Vec<Vec<Ty>>>,
    /// Opened handler members of layers inferred in earlier groups.
    pub(crate) layer_members:
        &'a ArenaMap<DefId, Vec<Option<crate::decl::layer::LayerMemberOpened>>>,
    /// Capability-set arguments passed to nested layers inferred in earlier groups.
    pub(crate) layer_cap_args: &'a ArenaMap<DefId, Vec<Vec<Row>>>,
}

/// State while inferring one group of definitions.
pub(crate) struct BodyInfer<'a> {
    program: &'a Program,
    ty_table: &'a TyTable,
    sigs: &'a Signatures,
    /// Handler dependencies and init E computed in earlier groups.
    handler_facts: HandlerFacts<'a>,
    /// Definitions whose R must be empty (`main` and test functions).
    closed: &'a FxHashMap<DefId, EffectContext>,
    /// Built-in effects and scope functions (spec chapter 11).
    builtins: &'a Builtins,
    current: Option<DefId>,
    /// The module of the definition being inferred, for deciding whether opaque fields are
    /// accessible.
    module: DefModule,
    /// Type parameters of the fn being inferred.
    type_params: Vec<DefId>,
    /// Kinds of the fn's type parameters, in the same order as `type_params`.
    param_kinds: Vec<ParamKind>,
    /// What `Self` stands for in the definition being inferred: the impl's type in an impl's
    /// function, `Bound(0)` in a trait's default implementation.
    self_ty: Option<Ty>,
    /// Supertraits and impls.
    traits: &'a Traits,
    ctx: InferCtx,
    /// Monomorphic types and type parameters (written and invisible set ones) of the group's
    /// definitions without declared types. Generalized once the group is inferred.
    pending: Vec<(DefId, Ty, Vec<TyParam>)>,
    /// Inferred definitions (fns with bodies and consts), in inference order.
    defs: Vec<DefId>,
    /// Lambdas checked against a function type that quantifies capability sets (`[type.rules]`):
    /// their unknown sets ([`CapId::Rigid`]) are removed from the R of the body, since the R of
    /// such a type has them.
    quantified_lambdas: FxHashMap<ExprId, Vec<CapElem>>,
    /// The bodies of fns written `by e` → the type of the declaration, from when the fn is
    /// inferred until its body is (`body/delegations.rs`).
    delegated: FxHashMap<ExprId, crate::FnTy>,
    /// Lambda expressions → the set variables of their type's error and effect sets, which
    /// include the body's E and R (`body/errors.rs`, `body/effects.rs`).
    lambda_rows: SparseMap<ExprId, (RowVar, RowVar)>,
    /// Local fns (`[fn.local]`), by the local that names them.
    local_fns: SparseMap<LocalId, LocalFnInfo>,
    /// Set variables for the dependencies and the init E of the group's handlers.
    pending_handlers: Vec<(DefId, RowVar, RowVar)>,
    handler_bodies: Vec<HandlerBody>,
    handler_parts: Vec<HandlerPart>,
    waiting_parts: Vec<WaitingPart>,
    /// The references to effect aliases through which an item opens a handler member
    /// ([`emela_resolve::hir::WithItem::through_alias`]).
    through_aliases: Vec<ExprId>,
    /// Those whose effect is in a written set ([`Self::note_written_sets`]), with the effect.
    written_aliases: Vec<(ExprId, Tag)>,
    /// See [`crate::ProgramTypes::by_name`].
    by_name: Vec<Span>,
    non_suspending_bodies: Vec<NonSuspendingBody>,
    /// The handler whose init is being inferred. A handler value's constructor can only be used
    /// in its own init (E4005).
    in_init: Option<DefId>,
    /// Whether the body of a `dyn handler` is being inferred, what is in its `provide` included
    /// (`[effect.dyn-handler]`). [`Self::in_init`] is then the top-level one, whose parameters the
    /// whole body can use; a member is opened only as an item of `with`.
    in_dyn: bool,
    /// The handler whose `self` can be used in the expression being inferred, or, in the init of a
    /// `handler`, the handler itself. `None` in the setup of a `dyn handler`.
    self_handler: Option<DefId>,
    /// The implicit `self` locals, with the handler that each is the value of.
    self_owner: SparseMap<LocalId, DefId>,
    /// The `dyn handler`s of the group, for E4019 ([`Self::check_provide_positions`]).
    dyn_handlers: Vec<DefId>,
    /// References from other definitions in the group to `pending` definitions with written type
    /// parameters. Checked against the definitions' final types once the group is inferred
    /// ([`Self::finish`]).
    ///
    /// Such a reference replaces the written type parameters, and the parts not yet known, with
    /// fresh type variables. Unifying with the definition's type directly would leak its type
    /// parameters into the other definitions. An inferred E or R of the referenced fn goes
    /// through `instance_sets` instead.
    deferred: Vec<DeferredRef>,
    /// The inferred E and R of the definitions that `deferred` references refer to, placed at
    /// each reference once solved (`body/errors.rs`).
    instance_sets: Vec<InstanceSet>,
    locals: SparseMap<LocalId, Ty>,
    local_owner: SparseMap<LocalId, DefId>,
    /// The anonymous function or local fn whose body is being inferred: the lambda expression, or
    /// the body of the local fn. `None` in the body of the definition itself.
    binder: Option<ExprId>,
    /// The binder each local variable is bound in ([`Self::binder`]). A local used inside another
    /// binder is captured (`[effect.use]`).
    local_binder: SparseMap<LocalId, Option<ExprId>>,
    /// While computing R: the `with` expressions enclosing the expression, innermost last, with
    /// the effects they provide (`body/effects.rs`).
    with_stack: Vec<(ExprId, Vec<Tag>)>,
    /// While computing R: the callees of calls and pipes, so that an operation of an effect alias
    /// that is called is told from one taken as a function value (`body/effects.rs`).
    called: rustc_hash::FxHashSet<ExprId>,
    /// Field access expressions → field indices.
    fields: SparseMap<ExprId, usize>,
    /// Call, pipe and update expressions → the arguments reordered by position.
    calls: SparseMap<ExprId, Vec<Option<ExprId>>>,
    /// References to generic definitions → instantiated type arguments.
    type_args: SparseMap<ExprId, Vec<Ty>>,
    /// References to generic definitions → the sets instantiating set type parameters.
    type_rows: SparseMap<ExprId, Vec<Row>>,
    /// Constructor patterns → the patterns reordered by field position.
    pat_fields: SparseMap<PatId, Vec<Option<PatId>>>,
    exprs: SparseMap<ExprId, Ty>,
    pats: SparseMap<PatId, Ty>,
    diags: Vec<Diagnostic>,
    /// Numeric type constraints, checked when the body is done ([`Self::check_numbers`]).
    numbers: Vec<NumConstraint>,
    /// Matches and bindings to check for coverage once types are settled
    /// ([`Self::check_coverage`]), each with its module.
    coverage: Vec<(DefModule, CoverageSite)>,
    /// Each expression's error set, computed after body inference (`body/errors.rs`).
    expr_rows: SparseMap<ExprId, Row>,
    /// Set variables that remove elements from a set variable's solution (`δ ⊇ v ∖ elems`): the
    /// tags caught by `escape` or provided by `with`, the capabilities whose root or binding ends
    /// (`[effect.use]`), and quantified/skolem capabilities inside a captured function type's
    /// parameters. A tag removes only the same tag, not a capability of that effect.
    row_diffs: Vec<RowDiff>,
    /// The elements whose inner sets were compared with those of a declared set
    /// (`InferCtx::same_tag`, [`crate::infer::Origin::InnerSets`]).
    inner_sets: Vec<errors::InnerSets>,
    /// Capabilities that leave what made them through a set that does not fit, with where. E4405
    /// for them comes after the others, which may know a better place ([`Self::check_leaks`]).
    leaving: Vec<(CapElem, Option<Span>)>,
    /// Where each capability first entered each set variable, for E4405 (`[effect.escape]`): as
    /// an element of the set, or recorded by an error tag in the set (`[type.rules]`).
    cap_provenance: FxHashMap<(RowVar, crate::ty::CapId), Option<Span>>,
    /// The sets of different definitions of the group that contain themselves through one another
    /// (`body/nested.rs`).
    infinite_sets: Vec<(RowVar, Row)>,
    /// The skolems that reached the R of a definition or of an expression outside the call that
    /// made them, with the place to report when the function that received one has no span, and
    /// those reported as leaving through a value ([`Self::report_reused`]).
    reused_skolems: Vec<(u32, crate::ty::CapElem, Option<Span>)>,
    leaked_skolems: Vec<u32>,
    /// The skolems in the types of the definitions referred to, and in the R of the handlers that
    /// a `with` opens, with the first reference or item. They were made when those definitions were
    /// inferred, so their numbers mean nothing here.
    foreign_skolems: FxHashMap<u32, Span>,
    /// `escape` inner expressions, the errors their arms catch and their arm `_`, for the W3201
    /// check.
    escapes: Vec<errors::Escape>,
    /// Postfix `!` whose operand's type was not known where it was inferred
    /// ([`Self::finish_diverts`]).
    pending_diverts: Vec<operators::PendingDivert>,
    /// Postfix `?`, whose operand's E is checked once the error sets are solved
    /// ([`Self::check_rejoins`]).
    rejoins: Vec<operators::Rejoin>,
    /// `?T?`: the operand, where `T` is written and `T`, for the W3201 check.
    named_rejoins: Vec<(ExprId, Span, DefId)>,
    /// The call on the right side of a pipe `x |> f(a)` → the pipe expression, where its
    /// arguments are recorded (`body/effects.rs`).
    piped_calls: SparseMap<ExprId, ExprId>,
    /// Each expression's effect set, computed after body inference (`body/effects.rs`).
    expr_effects: SparseMap<ExprId, Row>,
    /// References to capability operations → effect operations.
    ops: SparseMap<ExprId, DefId>,
    /// Openings of handler members → the member ([`BodyTypes::members`]).
    member_opens: SparseMap<ExprId, DefId>,
    /// See [`BodyResult::member_open_withs`].
    member_open_withs: SparseMap<ExprId, ExprId>,
    /// Openings of handler members inside a `with` inside an init ([`Self::finish_opens`]).
    open_sites: Vec<OpenSite>,
    /// The `with`s inside the init being inferred, outermost first.
    init_withs: Vec<ExprId>,
    /// See [`BodyResult::narrowings`].
    narrowings: SparseMap<ExprId, Vec<Tag>>,
    /// See [`BodyResult::self_caps`].
    self_caps: FxHashSet<ExprId>,
    /// Callees of calls, where a handler member may be opened inside an init.
    member_callees: FxHashSet<ExprId>,
    /// Variables bound to the capability a handler member item of `with` opens. Its operations
    /// add the variable to R, which the `with` removes (`[effect.with]`).
    member_bound: FxHashSet<LocalId>,
    /// While inferring types: the `with` expressions around the expression, innermost last, with
    /// the effects they provide by name. `None` marks the body of an anonymous function or a local
    /// fn, whose R the withs around it do not provide (`[effect.with]`).
    name_providers: Vec<Option<(ExprId, Vec<Tag>)>>,
    /// The function being called, for the arguments checked next ([`Self::check_args`]).
    callee: Option<args::Callee>,
    /// The effects that the function being called provides by name to the lambda checked next
    /// (`[effect.escape]`).
    provided_to_lambda: Option<Vec<Tag>>,
    /// The arguments that a function may provide an effect to by name, for E4405 about their
    /// result types once the sets are solved ([`Self::check_provided_results`]).
    provisions: Vec<args::Provision>,
    /// `with` expressions → the items that open handler members, with the types of opening them.
    with_members: SparseMap<ExprId, Vec<(usize, crate::ty::FnTy)>>,
    /// Method calls (the `Field` callee) → the fn or trait function called (`[type.rules]`).
    methods: SparseMap<ExprId, DefId>,
    /// `with` expressions with their listed handlers (layers expanded) and dependencies. The
    /// initialization order and dependency cycles are decided after sets are solved
    /// (`body/effects.rs`).
    withs: Vec<crate::decl::layer::PendingWith>,
    /// `with` expressions → providers in initialization order.
    with_handlers: SparseMap<ExprId, crate::decl::layer::WithInfo>,
    /// `with` expressions → per item, the arguments of init reordered by parameter
    /// ([`Self::infer_supply_args`]). Empty for an item without them.
    with_args: SparseMap<ExprId, Vec<Vec<Option<ExprId>>>>,
    /// `with` expressions → per item, the capability sets that the item gives the parameters of
    /// the init it runs ([`Self::infer_supply_args`]): requires(H) names them as `Bound(i)`.
    /// Empty for an item without them.
    with_cap_rows: SparseMap<ExprId, Vec<Vec<Row>>>,
    /// Layers → per member, the arguments of init reordered by parameter.
    layer_args: Vec<(DefId, Vec<Vec<Option<ExprId>>>)>,
    /// `with` expressions → per item, the type arguments it gives a handler with type
    /// parameters (`body/items.rs`).
    item_insts: SparseMap<ExprId, Vec<items::ItemInst>>,
    /// The set variables that are the set type arguments of a built-in handler at an item
    /// (`Group[E, R]`), with the `with` and the index of the item. Such a set may have the
    /// capabilities of the items before it in the same `with` (`[task.group]`).
    item_set_vars: rustc_hash::FxHashMap<crate::ty::RowVar, (ExprId, u32)>,
    /// Those of them that have the name of the effect their own item provides, reported as E4405.
    leaked_items: rustc_hash::FxHashSet<crate::ty::RowVar>,
    /// Layers of this group → per member, the type arguments it gives a handler with type
    /// parameters.
    layer_insts: Vec<(DefId, Vec<items::ItemInst>)>,
    /// Layers of this group → per member, the opened handler member if it is a handler member item.
    layer_members: Vec<(DefId, Vec<Option<crate::decl::layer::LayerMemberOpened>>)>,
    /// Layers of this group → per member, the capability-set arguments passed to a nested layer.
    layer_cap_args: Vec<(DefId, Vec<Vec<Row>>)>,
    /// `with` expressions → per item, the capability-set arguments passed to a parameterized layer.
    with_layer_caps: SparseMap<ExprId, Vec<Vec<Row>>>,
    /// Effect sets required to be `Immediate` (`body/suspend.rs`).
    immediates: Vec<SetObligation>,
    /// Types required to satisfy a trait by the constraints of instantiated type parameters,
    /// checked once the group's types are settled ([`Self::check_traits`]).
    trait_obligations: Vec<TraitObligation>,
    /// The trait constraints of the type parameters of handlers instantiated at items
    /// (`body/items.rs`), checked once the effects of the group are inferred.
    item_obligations: Vec<TraitObligation>,
    /// The `Self` of referenced trait functions that only the result type determines, checked
    /// to be known once the group's types are settled ([`Self::check_known_selves`]).
    self_obligations: Vec<SelfObligation>,
    /// Set variables that get an `Immediate` bound when generalized.
    immediate_vars: rustc_hash::FxHashSet<RowVar>,
    /// Effect sets required to be `Pure` (`body/pure.rs`).
    pures: Vec<SetObligation>,
    /// The types given to the type parameters of external functions (`body/boundary.rs`).
    boundaries: Vec<boundary::BoundaryObligation>,
    /// Set variables that get a `Pure` bound when generalized.
    pure_vars: rustc_hash::FxHashSet<RowVar>,
    /// The expressions of the left sides of bindings that are no patterns, each with the
    /// definition it is in (`body/non_patterns.rs`).
    non_patterns: Vec<(DefId, ExprId)>,
}

/// A set variable `dst` that receives the solution of `src` minus `minus`, of the elements that
/// `keep` keeps or gives in place of them. For the requirements of an item of a `with`, `own` has
/// the effects of the item: `minus`, what the other items provide, does not remove those
/// (`[effect.with]`).
#[derive(Clone)]
struct RowDiff {
    dst: RowVar,
    src: RowVar,
    minus: Vec<RowElem>,
    own: Vec<Tag>,
    keep: Keep,
}

/// The elements that a [`RowDiff`] takes from a solution.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
    All,
    /// Not the quantified sets and skolems (`CapId::Quant`, `CapId::Skolem`): for the capability
    /// sets inside the parameters of a function type in the type of a captured value.
    NotQuantified,
    /// For the capability of a handler member opened at an [`OpenSite`], by its index: in place of
    /// each capability of the provider, what [`OpenSite::opened`] gives for it.
    Opened(usize),
    /// Only the host effects and host kinds: what the operations and the members in a `provide`
    /// add to requires(H) (`[effect.dyn-handler]`).
    Hosts,
}

/// The opening of a handler member as an expression inside a `with` inside an init
/// (`[effect.handler]`).
struct OpenSite {
    /// The callee of the opening ([`BodyTypes::members`]).
    expr: ExprId,
    /// The `with`s inside the init that it is in, outermost first.
    withs: Vec<ExprId>,
    /// The capabilities that may be its provider. Of an opening by name, a set variable that
    /// [`BodyInfer::resolve_opens`] gives them.
    providers: Row,
    /// For an opening by the name of an effect or a label.
    by_name: Option<OpenByName>,
    /// The name of the member, and the first effect it opens.
    name: SmolStr,
    tag: Tag,
}

/// What an [`OpenSite`] by name (`Files.Open(p)`, `Alt.Open(p)`) needs to find its provider.
struct OpenByName {
    /// The effect or the label, with its type arguments.
    effect: Tag,
    /// [`BodyInfer::name_providers`] at the opening.
    around: Vec<Option<(ExprId, Vec<Tag>)>>,
    /// How many of [`OpenSite::withs`], the innermost ones, are in the same function as the
    /// opening. `None` if that is the init itself, not a closure or a local fn in it.
    own_withs: Option<usize>,
    /// The innermost `with` of that function that provides the effect that declares the member.
    /// Where the provider is known only at run time, what is opened ends with this one at the
    /// latest.
    nearest: Option<ExprId>,
}

/// The parameters and body of a function definition: a top-level fn, a trait's function or an
/// impl's function.
pub(crate) struct FnParts<'p> {
    pub(crate) params: &'p [Param],
    pub(crate) body: Option<ExprId>,
    /// The declaration the type comes from: the trait function's for an impl function. `None`
    /// for the Prelude's traits, which have no source.
    pub(crate) sig: Option<&'p FnSig>,
}

pub(crate) fn fn_parts(program: &Program, def: DefId) -> Option<FnParts<'_>> {
    match program.item(def) {
        Some(Item::Fn(item) | Item::TraitFn(item)) => Some(FnParts {
            params: &item.sig.params,
            body: item.body,
            sig: Some(&item.sig),
        }),
        Some(_) => None,
        None => {
            let (_, f) = program.impl_fn(def)?;
            let sig = match f.trait_fn {
                Res::Def(t) => match program.item(t) {
                    Some(Item::TraitFn(item)) => Some(&item.sig),
                    _ => None,
                },
                _ => None,
            };
            Some(FnParts {
                params: &f.params,
                body: f.body,
                sig,
            })
        }
    }
}

impl<'a> BodyInfer<'a> {
    pub(crate) fn new(
        program: &'a Program,
        ty_table: &'a TyTable,
        sigs: &'a Signatures,
        handler_facts: HandlerFacts<'a>,
        closed: &'a FxHashMap<DefId, EffectContext>,
        builtins: &'a Builtins,
        traits: &'a Traits,
    ) -> Self {
        let ctx = InferCtx::with_error_tags(ty_table.error_tags());
        BodyInfer {
            program,
            ty_table,
            sigs,
            handler_facts,
            closed,
            builtins,
            current: None,
            module: DefModule::Prelude,
            type_params: Vec::new(),
            param_kinds: Vec::new(),
            self_ty: None,
            traits,
            ctx,
            pending: Vec::new(),
            defs: Vec::new(),
            lambda_rows: SparseMap::new(),
            quantified_lambdas: FxHashMap::default(),
            delegated: FxHashMap::default(),
            local_fns: SparseMap::new(),
            pending_handlers: Vec::new(),
            handler_bodies: Vec::new(),
            handler_parts: Vec::new(),
            waiting_parts: Vec::new(),
            through_aliases: Vec::new(),
            written_aliases: Vec::new(),
            by_name: Vec::new(),
            non_suspending_bodies: Vec::new(),
            in_init: None,
            in_dyn: false,
            self_handler: None,
            self_owner: Default::default(),
            dyn_handlers: Vec::new(),
            deferred: Vec::new(),
            instance_sets: Vec::new(),
            locals: SparseMap::new(),
            local_owner: SparseMap::new(),
            fields: SparseMap::new(),
            calls: SparseMap::new(),
            type_args: SparseMap::new(),
            type_rows: SparseMap::new(),
            pat_fields: SparseMap::new(),
            exprs: SparseMap::new(),
            pats: SparseMap::new(),
            diags: Vec::new(),
            numbers: Vec::new(),
            coverage: Vec::new(),
            expr_rows: SparseMap::new(),
            row_diffs: Vec::new(),
            inner_sets: Vec::new(),
            leaving: Vec::new(),
            called: Default::default(),
            piped_calls: SparseMap::default(),
            binder: None,
            local_binder: SparseMap::default(),
            with_stack: Vec::new(),
            escapes: Vec::new(),
            pending_diverts: Vec::new(),
            rejoins: Vec::new(),
            named_rejoins: Vec::new(),
            cap_provenance: FxHashMap::default(),
            infinite_sets: Vec::new(),
            reused_skolems: Vec::new(),
            leaked_skolems: Vec::new(),
            foreign_skolems: FxHashMap::default(),
            expr_effects: SparseMap::new(),
            ops: SparseMap::new(),
            member_opens: SparseMap::new(),
            member_open_withs: SparseMap::new(),
            open_sites: Vec::new(),
            init_withs: Vec::new(),
            narrowings: SparseMap::new(),
            self_caps: FxHashSet::default(),
            member_callees: FxHashSet::default(),
            member_bound: FxHashSet::default(),
            name_providers: Vec::new(),
            callee: None,
            provided_to_lambda: None,
            provisions: Vec::new(),
            with_members: SparseMap::new(),
            methods: SparseMap::new(),
            withs: Vec::new(),
            with_handlers: SparseMap::new(),
            with_args: SparseMap::new(),
            with_cap_rows: SparseMap::new(),
            layer_args: Vec::new(),
            item_insts: SparseMap::new(),
            item_set_vars: Default::default(),
            leaked_items: Default::default(),
            layer_insts: Vec::new(),
            layer_members: Vec::new(),
            layer_cap_args: Vec::new(),
            with_layer_caps: SparseMap::new(),
            immediates: Vec::new(),
            trait_obligations: Vec::new(),
            item_obligations: Vec::new(),
            self_obligations: Vec::new(),
            immediate_vars: Default::default(),
            pures: Vec::new(),
            boundaries: Vec::new(),
            pure_vars: Default::default(),
            non_patterns: Vec::new(),
        }
    }

    /// Switches to the definition about to be inferred, taking its module and type parameters.
    fn enter(&mut self, def: DefId) {
        self.current = Some(def);
        self.ctx.reset_scopes();
        self.binder = None;
        self.module = self.program.defs[def].module.clone();
        self.self_ty = None;
        self.self_handler = None;
        (self.type_params, self.param_kinds) = match self.program.item(def) {
            // The handler's type parameters (`[effect.handler]`), or for an inner handler those
            // of its outer handler.
            Some(Item::Handler(_)) => {
                let defs = crate::decl::lower::type_param_defs(self.program, def);
                let kinds = vec![ParamKind::Type; defs.len()];
                (defs, kinds)
            }
            Some(Item::Fn(item)) => {
                // A default value has the type parameters of the fn that its parameter belongs to,
                // whose kinds the whole declaration decides.
                let item = match self.program.item(self.program.default_owner(def)) {
                    Some(Item::Fn(owner)) => owner,
                    _ => item,
                };
                let params = FnParams::new(self.program, self.ty_table, item);
                (params.defs, params.kinds)
            }
            Some(Item::TraitFn(item)) => {
                let trait_def = self.program.defs[def].parent;
                let params = FnParams::with_self(self.program, self.ty_table, item, trait_def);
                self.self_ty = params.self_ty.clone();
                (params.defs, params.kinds)
            }
            // The impl's type parameters can be named in its functions; the trait function's own
            // cannot.
            _ => match self.program.impl_fn(def) {
                Some((impl_def, _)) => {
                    self.self_ty = self.traits.head(impl_def).map(|h| h.self_ty.clone());
                    match self.program.item(impl_def) {
                        Some(Item::Impl(i)) => (
                            i.type_params.iter().map(|tp| tp.def).collect(),
                            self.ty_table.impl_param_kinds(self.program, i),
                        ),
                        _ => (Vec::new(), Vec::new()),
                    }
                }
                None => (Vec::new(), Vec::new()),
            },
        };
    }

    /// Gives a definition without a declared type the monomorphic type used within the group: for
    /// a fn, the written parameter types, the return type (a type variable if not written), and E
    /// and R (set variables if not written); for a const, a type variable; for a handler, set
    /// variables for its dependencies and init E.
    pub(crate) fn declare(&mut self, def: DefId) {
        self.enter(def);
        let program = self.program;
        // A layer has no type; only the arguments of its members are inferred.
        if let Some(Item::Layer(_)) = program.item(def) {
            return;
        }
        if let Some(Item::Handler(_)) = program.item(def) {
            let uses = self.ctx.new_row_var();
            let fails = self.ctx.new_row_var();
            self.pending_handlers.push((def, uses, fails));
            return;
        }
        let (ty, params) = match program.item(def) {
            Some(Item::Fn(item)) => {
                let mut fn_params = FnParams::new(program, self.ty_table, item);
                let params = fn_params.lower_params(
                    program,
                    self.ty_table,
                    &item.sig.params,
                    &mut self.diags,
                );
                let (ret, fails) = match item.sig.ret {
                    Some(ret_ref) => {
                        let mut scope = fn_params.result_scope(Omitted::Fresh(&mut self.ctx));
                        let ret = self.ty_table.lower_in(
                            program,
                            &mut scope,
                            ret_ref,
                            true,
                            &mut self.diags,
                        );
                        let declared = fn_params.declared_fails(
                            program,
                            self.ty_table,
                            &item.sig,
                            &mut self.diags,
                        );
                        if has_omitted_fails(program, ret_ref) {
                            // E is inferred from the body and checked to be contained in the
                            // declared E (the written fails clause and invisible sets). If the
                            // returned function only calls a parameter function, this fn itself
                            // does not fail (compose in spec 9.2).
                            let fails = Row::var(self.ctx.new_row_var());
                            self.ctx
                                .add_subset(fails.clone(), declared, Origin::Body(def));
                            (ret, fails)
                        } else {
                            // Return type and E as declared; only R is inferred.
                            (ret, declared)
                        }
                    }
                    None => (self.ctx.new_var(), Row::var(self.ctx.new_row_var())),
                };
                // Without a `uses` clause, R is inferred from the body (spec 9.3).
                let uses = match item.sig.uses {
                    Some(_) => {
                        fn_params.declared_uses(program, self.ty_table, &item.sig, &mut self.diags)
                    }
                    None => Row::var(self.ctx.new_row_var()),
                };
                (
                    Ty::func_sets(params, ret, fails, uses),
                    fn_params.all_params(),
                )
            }
            _ => (self.ctx.new_var(), Vec::new()),
        };
        self.pending.push((def, ty, params));
    }

    /// Places the body at the declared type (or the type given by [`Self::declare`]).
    pub(crate) fn infer_def(&mut self, def: DefId) {
        self.enter(def);
        self.defs.push(def);
        let program = self.program;
        if let Some(Item::Handler(item)) = program.item(def) {
            self.infer_handler(def, item);
            return;
        }
        if let Some(Item::Layer(item)) = program.item(def) {
            if let Some(params) = self.sigs.layer_params(def) {
                let tys = params.tys.clone();
                for (i, p) in item.params.iter().enumerate() {
                    let ty = tys.get(i).cloned().unwrap_or(Ty::Error);
                    self.set_local(p.local, ty);
                }
            }
            let mut insts = Vec::new();
            let mut members = Vec::new();
            let mut cap_args = Vec::new();
            let args = item
                .members
                .iter()
                .map(|m| {
                    if let Some((opened, args)) = self.infer_layer_member(m) {
                        insts.push(items::ItemInst::default());
                        members.push(opened);
                        cap_args.push(Vec::new());
                        return args;
                    }
                    let mut inst = self.instantiate_item(m.res, &m.ty_args, m.span, true);
                    let (args, caps) =
                        self.infer_supply_args(m.res, m.args.as_ref(), m.span, &inst.args);
                    self.freeze(&mut inst);
                    insts.push(inst);
                    members.push(None);
                    cap_args.push(caps);
                    args
                })
                .collect();
            self.layer_args.push((def, args));
            self.layer_insts.push((def, insts));
            self.layer_members.push((def, members));
            self.layer_cap_args.push((def, cap_args));
            return;
        }
        let declared = match self.sigs.get(def) {
            Some(sig) => sig.scheme.ty.clone(),
            None => match self.pending_ty(def) {
                Some((ty, _)) => ty,
                None => return,
            },
        };
        match program.item(def) {
            Some(Item::Const(item)) => self.check_expr(item.value, &declared),
            _ => {
                if let Some(parts) = fn_parts(program, def) {
                    let in_impl = program.defs[def].kind == DefKind::ImplFn;
                    self.infer_fn(parts.params, parts.body, &declared, in_impl);
                }
            }
        }
    }

    /// `declared` is the fn's type. An impl's function (`in_impl`) may write parameter types; they
    /// must be the trait's (`[trait.impl]`). A parameter beyond the declared ones has a broken type
    /// (E3101 is reported with the impl).
    fn infer_fn(&mut self, params: &[Param], body: Option<ExprId>, declared: &Ty, in_impl: bool) {
        let Ty::Fn(f) = declared else {
            return;
        };
        for (i, p) in params.iter().enumerate() {
            let ty = f.params.get(i).cloned().unwrap_or(Ty::Error);
            if in_impl && let Some(written) = p.ty {
                let written_ty = self.lower_type(written);
                let span = self.program.types[written]
                    .span
                    .unwrap_or(self.program.locals[p.local].span);
                self.expect_written_at(span, &ty, &written_ty);
            }
            self.set_local(p.local, ty);
        }
        if let Some(body) = body {
            if self.program.delegations.contains_idx(body) {
                self.delegated.insert(body, crate::FnTy::clone(f));
            }
            self.check_expr(body, &f.ret);
        }
    }

    /// Checks that `written`, a type written on a parameter of an fn of an impl or a handler, is
    /// `declared`, the type the declaration gives (`[trait.impl]`, `[effect.handler]`). Unlike a
    /// value placed at an expected type, a written type is not a value: `Never` is not a special
    /// case, and the sets of a function type are equal both ways rather than included one way.
    fn expect_written_at(&mut self, span: Span, declared: &Ty, written: &Ty) {
        self.ctx.set_origin(Some(span), self.current);
        let result = self.ctx.unify_exact(declared, written);
        self.ctx.set_origin(None, self.current);
        if let Err(e) = result {
            self.diags.push(Diagnostic {
                span: Some(span),
                kind: DiagnosticKind::Mismatch(e),
            });
        }
    }

    /// For an inner handler, the E its init may have: the `fails` of its handler member. For a
    /// top-level `dyn handler` with a fails clause, the set written.
    pub(super) fn inner_init_fails(&mut self, handler: DefId) -> Option<Row> {
        let Some(Item::Handler(item)) = self.program.item(handler) else {
            return None;
        };
        let Some(Res::Def(member)) = item.member else {
            return self.sigs.dyn_fails(handler).cloned();
        };
        self.inner_member_ty(handler, member).map(|f| f.fails)
    }

    /// A handler's init E, which goes into the E of `with` (spec 9.4).
    ///
    /// That of a `dyn handler` with a fails clause is the set written (`[effect.dyn-handler]`).
    fn handler_init_fails(&self, handler: DefId) -> Row {
        if let Some(row) = self.sigs.dyn_fails(handler) {
            return row.clone();
        }
        if let Some(row) = self.handler_facts.fails.get(handler) {
            return row.clone();
        }
        match self.pending_handlers.iter().find(|(h, _, _)| *h == handler) {
            Some(&(_, _, v)) => Row::var(v),
            None => Row::empty(),
        }
    }

    /// The monomorphic type and type parameters of a definition without a declared type in this
    /// group.
    fn pending_ty(&self, def: DefId) -> Option<(Ty, Vec<TyParam>)> {
        self.pending
            .iter()
            .find(|(d, _, _)| *d == def)
            .map(|(_, ty, params)| (ty.clone(), params.clone()))
    }

    /// Whether the definition being inferred is in the bundled sources.
    fn in_core(&self) -> bool {
        match &self.module {
            DefModule::Source(module) => {
                (self.program.modules.get(*module)).is_none_or(|items| items.is_core)
            }
            _ => true,
        }
    }

    /// Whether the module of the definition being inferred sees what the experimental feature
    /// `name` provides (`[intro.experimental]`).
    fn sees_feature(&self, name: &str) -> bool {
        match &self.module {
            DefModule::Source(module) => self
                .program
                .modules
                .get(*module)
                .is_none_or(|items| items.sees_feature(name)),
            _ => true,
        }
    }

    /// Leaves `site`, of the definition being inferred, to [`Self::check_coverage`].
    fn cover(&mut self, site: CoverageSite) {
        self.coverage.push((self.module.clone(), site));
    }

    /// Checks match exhaustiveness, redundant arms, and that binding patterns always succeed
    /// (spec 6.3, 6.5). Skipped when the scrutinee type is `Ty::Error`, since another error has
    /// been reported.
    fn check_coverage(&mut self) {
        // The definitions inferred together can be of several modules.
        for (module, site) in std::mem::take(&mut self.coverage) {
            self.module = module;
            let shapes = Shapes {
                program: self.program,
                ty_table: self.ty_table,
                sigs: self.sigs,
                module: &self.module,
                hide_handlers: false,
            };
            match site {
                CoverageSite::Match {
                    scrutinee,
                    ty,
                    arms,
                } => {
                    let ty = self.ctx.resolve(&ty);
                    if ty == Ty::Error {
                        continue;
                    }
                    let result = shapes.check_arms(&ty, &arms);
                    if !result.missing.is_empty() {
                        let writable = Shapes {
                            hide_handlers: true,
                            ..shapes
                        };
                        self.diags.push(Diagnostic {
                            span: Some(self.program.exprs[scrutinee].span),
                            kind: DiagnosticKind::NonExhaustiveMatch {
                                missing: witnesses(&result.missing),
                                arms: witnesses(&writable.check_arms(&ty, &arms).missing),
                            },
                        });
                    }
                    for i in result.redundant {
                        let pat = arms[i].pat;
                        let instead = self.program.instead_pats.get(pat).is_some();
                        // Nothing is said of an ensure statement that is an error as a whole
                        // (E1109, without the feature), that has no instead block (E1101), or
                        // whose pattern has an error: whether that matches is not known.
                        if instead
                            && (!self.sees_feature(emela_resolve::ENSURE)
                                || !matches!(
                                    self.program.exprs[arms[i].body].kind,
                                    ExprKind::Block(_)
                                )
                                || !shapes.fits(arms[0].pat, &ty))
                        {
                            continue;
                        }
                        self.diags.push(Diagnostic {
                            span: Some(self.program.pats[pat].span),
                            kind: if instead {
                                DiagnosticKind::UnreachableInstead
                            } else {
                                DiagnosticKind::UnreachableArm
                            },
                        });
                    }
                }
                CoverageSite::Escape { groups } => {
                    for (ty, arms) in groups {
                        for i in shapes.check_arms(&ty, &arms).redundant {
                            self.diags.push(Diagnostic {
                                span: Some(self.program.pats[arms[i].pat].span),
                                kind: DiagnosticKind::UnreachableArm,
                            });
                        }
                    }
                }
                CoverageSite::Binding { pat, ty } => {
                    let ty = self.ctx.resolve(&ty);
                    if ty == Ty::Error {
                        continue;
                    }
                    let arm = shapes.arm(pat, &ty, false);
                    let result = check_match(&shapes, &ty, &[arm]);
                    if !result.missing.is_empty() {
                        self.diags.push(Diagnostic {
                            span: Some(self.program.pats[pat].span),
                            kind: DiagnosticKind::RefutableBinding {
                                missing: witnesses(&result.missing),
                                ensure: self.sees_feature(emela_resolve::ENSURE),
                            },
                        });
                        continue;
                    }
                    // A binding compares nothing, so it has no const either (`[data.const]`).
                    for (def, span) in crate::check::pat_consts(self.program, pat) {
                        self.diags.push(Diagnostic {
                            span: Some(span),
                            kind: DiagnosticKind::ConstInBinding {
                                name: self.program.defs[def].name.clone(),
                            },
                        });
                    }
                }
            }
        }
    }

    /// Replaces undetermined type variables in the type with fresh ones, consistently.
    fn freshen(&mut self, ty: &Ty, fresh: &mut FxHashMap<TyVar, Ty>) -> Ty {
        match &*self.ctx.shallow_resolve(ty) {
            Ty::Var(v) => fresh
                .entry(*v)
                .or_insert_with(|| self.ctx.new_var())
                .clone(),
            ty => ty.map_children(|child| self.freshen(child, fresh)),
        }
    }

    /// Also records which definition's body the local belongs to.
    fn set_local(&mut self, local: LocalId, ty: Ty) {
        self.locals.insert(local, ty);
        self.local_binder.insert(local, self.binder);
        if let Some(def) = self.current {
            self.local_owner.insert(local, def);
        }
    }

    /// Finishes inference: checks numeric types, generalizes definitions without declared types,
    /// and returns the types with bindings followed.
    ///
    /// Trait constraints and undetermined `Self` (E3302, E3307) are checked after numeric types,
    /// so an integer literal left open counts as Int, and before generalization, so a `Self`
    /// still open is reported rather than quantified.
    pub(crate) fn finish(mut self) -> BodyTypes {
        for r in std::mem::take(&mut self.deferred) {
            if let Some((ty, _)) = self.pending_ty(r.def) {
                let ty = self.ctx.resolve(&ty);
                let actual = keep_instance_sets(substitute(&ty, &r.args, &r.rows), &r.instance);
                self.coerce_at(r.span, &r.instance, &actual);
            }
        }
        self.check_numbers();
        // After the literals take their default types: `0!` is an Int.
        self.finish_diverts();
        self.check_known_selves();
        self.check_traits();
        // Compute and solve the error and effect sets (`body/errors.rs`, `body/effects.rs`).
        self.infer_errors();
        self.infer_effects();
        self.trait_obligations = std::mem::take(&mut self.item_obligations);
        self.check_traits();
        self.resolve_opens();
        self.solve_errors();
        self.finish_opens();
        self.check_rejoins();
        self.check_result_errors();
        self.check_leaks();
        self.report_reused();
        self.check_infinite_sets();
        self.check_immediates();
        self.check_pures();
        self.check_fn_op_bodies();
        self.check_handler_cycles();
        self.check_coverage();
        self.check_provide_positions();
        self.check_used_by_name();
        self.check_provided_by_name();

        let program = self.program;
        let mut inferred = Vec::new();
        let mut generalized_rows = Vec::new();
        let mut generalized_tys = Vec::new();
        for (def, ty, params) in std::mem::take(&mut self.pending) {
            let labels = match program.item(def) {
                Some(Item::Fn(item)) => param_labels(program, &item.sig.params),
                _ => Vec::new(),
            };
            // Top level, so no environment type variables.
            let (scheme, rows, tys) = self.ctx.generalize_bounded(
                &ty,
                params,
                &[],
                &self.immediate_vars,
                &self.pure_vars,
            );
            inferred.push((def, Signature { scheme, labels }));
            generalized_rows.push((def, rows));
            generalized_tys.push((def, tys));
        }
        self.check_items_determined(&generalized_tys);
        self.check_boundaries(&inferred, &generalized_tys);
        let mut with_ty_args = SparseMap::default();
        for (expr, insts) in std::mem::take(&mut self.item_insts) {
            let args = insts
                .iter()
                .map(|i| i.args.iter().map(|t| self.ctx.resolve(t)).collect())
                .collect();
            with_ty_args.insert(expr, args);
        }
        let layer_ty_args = std::mem::take(&mut self.layer_insts)
            .into_iter()
            .map(|(layer, insts)| {
                // The groups after this one read them, and a variable of this group means nothing
                // there. Those left are already E4107 (`Self::check_items_determined`).
                let args = insts
                    .iter()
                    .map(|i| {
                        let args = i.args.iter().map(|t| self.ctx.resolve(t));
                        args.map(|t| t.vars_to_error()).collect()
                    })
                    .collect();
                (layer, args)
            })
            .collect();
        let layer_members = std::mem::take(&mut self.layer_members)
            .into_iter()
            .map(|(layer, members)| {
                let members = members
                    .into_iter()
                    .map(|m| {
                        m.map(|m| crate::decl::layer::LayerMemberOpened {
                            member: m.member,
                            provider: match m.provider {
                                crate::decl::layer::MemberProvider::Effect(tag) => {
                                    crate::decl::layer::MemberProvider::Effect(
                                        tag.map_args(|a| self.ctx.resolve(a)),
                                    )
                                }
                                p => p,
                            },
                            effects: m
                                .effects
                                .into_iter()
                                .map(|t| t.map_args(|a| self.ctx.resolve(a)))
                                .collect(),
                            uses: self.ctx.resolve_row(&m.uses),
                            arg_caps: self.ctx.resolve_row(&m.arg_caps),
                            fails: self.ctx.resolve_row(&m.fails),
                        })
                    })
                    .collect();
                (layer, members)
            })
            .collect();
        let layer_cap_args = std::mem::take(&mut self.layer_cap_args)
            .into_iter()
            .map(|(layer, members)| {
                let members = members
                    .into_iter()
                    .map(|rows| rows.iter().map(|r| self.ctx.resolve_row(r)).collect())
                    .collect();
                (layer, members)
            })
            .collect();

        resolve_all(&mut self.ctx, &mut self.exprs);
        for row in self.expr_rows.values_mut() {
            self.ctx.resolve_row_in_place(row);
        }
        for row in self.expr_effects.values_mut() {
            self.ctx.resolve_row_in_place(row);
        }
        let pending_handlers = std::mem::take(&mut self.pending_handlers);
        let handler_uses = pending_handlers
            .iter()
            .map(|&(h, v, _)| (h, self.ctx.resolve_row(&Row::var(v))))
            .collect();
        let handler_fails = pending_handlers
            .iter()
            .map(|&(h, _, v)| match self.sigs.dyn_fails(h) {
                Some(row) => (h, row.clone()),
                None => (h, self.ctx.resolve_row(&Row::var(v))),
            })
            .collect();
        resolve_all(&mut self.ctx, &mut self.pats);
        resolve_all(&mut self.ctx, &mut self.locals);
        for ty in self.type_args.values_mut().flatten() {
            self.ctx.resolve_in_place(ty);
        }
        for row in self.type_rows.values_mut().flatten() {
            self.ctx.resolve_row_in_place(row);
        }
        BodyTypes {
            exprs: self.exprs,
            pats: self.pats,
            locals: self.locals,
            local_owner: self.local_owner,
            fields: self.fields,
            calls: self.calls,
            type_args: self.type_args,
            type_rows: self.type_rows,
            generalized_rows,
            generalized_tys,
            pat_fields: self.pat_fields,
            diags: self.diags,
            inferred,
            errors: self.expr_rows,
            effects: self.expr_effects,
            ops: self.ops,
            members: self.member_opens,
            member_open_withs: self.member_open_withs,
            methods: self.methods,
            handler_uses,
            handler_fails,
            with_handlers: self.with_handlers,
            with_args: self.with_args,
            narrowings: self.narrowings,
            self_caps: self.self_caps,
            layer_args: self.layer_args,
            with_ty_args,
            layer_ty_args,
            layer_members,
            layer_cap_args,
            waiting_parts: self.waiting_parts,
            by_name: self.by_name,
            non_suspending_bodies: self.non_suspending_bodies,
            non_patterns: self.non_patterns,
        }
    }

    /// Places `actual` where `expected` is expected; pushes a diagnostic at `span` on mismatch.
    fn coerce_at(&mut self, span: Span, expected: &Ty, actual: &Ty) {
        self.ctx.set_origin(Some(span), self.current);
        let result = self.ctx.coerce(expected, actual);
        self.ctx.set_origin(None, self.current);
        if let Err(e) = result {
            self.diags.push(Diagnostic {
                span: Some(span),
                kind: DiagnosticKind::Mismatch(e),
            });
        }
    }

    /// Unifies a written parameter type `actual` against the expected parameter type `expected`
    /// in the contravariant direction (`[type.rules]`); pushes a diagnostic at `span` on mismatch.
    fn unify_contra_at(&mut self, span: Span, expected: &Ty, actual: &Ty) {
        self.ctx.set_origin(Some(span), self.current);
        let result = self.ctx.unify_contra(expected, actual);
        self.ctx.set_origin(None, self.current);
        if let Err(e) = result {
            self.diags.push(Diagnostic {
                span: Some(span),
                kind: DiagnosticKind::Mismatch(e),
            });
        }
    }

    /// Infers, records and returns the expression's type.
    fn infer_expr(&mut self, expr: ExprId) -> Ty {
        self.ctx.push_hint(self.program.exprs[expr].span);
        let ty = self.infer_expr_kind(expr, None);
        self.ctx.pop_hint();
        self.exprs.insert(expr, ty.clone());
        ty
    }

    /// `expected` is the expected type. Blocks, if, match and with pass it down to their last
    /// expression or each branch (the body for with); lambdas and lists pass it to their
    /// parameters or elements first ([`Self::check_expr`]). Other expressions ignore it.
    fn infer_expr_kind(&mut self, expr: ExprId, expected: Option<&Ty>) -> Ty {
        let program = self.program;
        let e = &program.exprs[expr];
        match &e.kind {
            ExprKind::Missing => Ty::Error,
            ExprKind::Lit(lit) => self.lit_ty(lit, e.span),
            ExprKind::Unit => Ty::UNIT,
            ExprKind::Tuple(elems) => Ty::tuple(elems.iter().map(|&e| self.infer_expr(e))),
            ExprKind::Path(Res::Local(local)) => match self.locals.get(*local) {
                Some(ty) => {
                    let ty = ty.clone();
                    let ty = self.open_fails(ty);
                    self.fresh_caps(&ty)
                }
                None => Ty::Error,
            },
            ExprKind::Path(Res::Def(def)) => {
                self.check_handler_ctor(*def, e.span);
                let made_by = self.check_bound_ctor(*def, e.span);
                if program.defs[*def].kind == DefKind::Member {
                    self.check_member_open(expr, *def, None, e.span);
                }
                let (ty, args, rows) = self.instantiate_def(*def, e.span);
                if let Some(cap) = made_by {
                    self.record_maker(&ty, cap);
                }
                let ty = match program.member_labels.get(expr) {
                    Some(&label) => through_label(ty, label),
                    None => ty,
                };
                let ty = if program.defs[*def].kind == DefKind::Member {
                    self.opened_in_init(expr, *def, None, ty)
                } else {
                    ty
                };
                if !args.is_empty() {
                    self.type_args.insert(expr, args);
                }
                if !rows.is_empty() {
                    self.type_rows.insert(expr, rows);
                }
                self.open_fails(ty)
            }
            ExprKind::Path(Res::Err) => Ty::Error,
            ExprKind::Block(block) => self.infer_block(block, e.span, expected),
            ExprKind::Call { callee, args } => {
                let ty = match program.delegations.get(expr) {
                    Some(&by) => self.infer_delegation(expr, by, *callee, args, e.span),
                    None => self.infer_call(expr, *callee, args, e.span),
                };
                self.open_fails(ty)
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => self.infer_if(*cond, *then_branch, *else_branch, e.span, expected),
            ExprKind::Match { scrutinee, arms } => self.infer_match(*scrutinee, arms, expected),
            ExprKind::Binary { op, lhs, rhs } => self.infer_binary(expr, *op, *lhs, *rhs, e.span),
            ExprKind::Unary { op, operand } => self.infer_unary(*op, *operand, e.span),
            ExprKind::Divert(operand) => {
                let ty = self.infer_divert(expr, *operand);
                self.open_fails(ty)
            }
            ExprKind::Rejoin {
                expr: operand,
                error,
            } => self.infer_rejoin(expr, *operand, error.as_ref()),
            ExprKind::Lambda { params, body } => {
                self.infer_lambda(expr, params, *body, e.span, expected)
            }
            ExprKind::List { elems, rest } => self.infer_list(elems, *rest, e.span, expected),
            ExprKind::Field { base, name } => {
                let ty = self.infer_field(expr, *base, name);
                self.open_fails(ty)
            }
            ExprKind::Interpolated(parts) => {
                for part in parts {
                    if let StrPart::Interp(expr) = part {
                        let ty = self.infer_expr(*expr);
                        let span = program.exprs[*expr].span;
                        self.require_prelude_trait(&ty, "Show", span);
                    }
                }
                Ty::STRING
            }
            ExprKind::Assert(cond) => {
                self.check_expr(*cond, &Ty::BOOL);
                Ty::UNIT
            }
            ExprKind::Update { ctor, fields, base } => {
                self.infer_update(expr, *ctor, fields, *base)
            }
            // `fail e` is Never. The tag of e's type is added to E when the body's E is computed
            // (spec 7.2).
            ExprKind::Fail(inner) => {
                self.infer_expr(*inner);
                Ty::Never
            }
            ExprKind::Escape { expr: inner, arms } => self.infer_escape(*inner, arms),
            // A reference to an effect alias of X, or `use X` written as an expression, which name
            // resolution reports (E4410, `[effect.use]`). X is added to R when the body's R is
            // computed. A host effect and External have no operations; only the host provides
            // them (`[effect.host]`, `[effect.external]`). An effect alias is reported where it
            // is declared (`check/host_use.rs`).
            ExprKind::Use {
                effect: Res::Def(effect),
                ..
            } if program.is_provided_by_host(*effect) => {
                if program.alias_uses.get(expr).is_none() {
                    self.diags.push(Diagnostic {
                        span: Some(e.span),
                        kind: DiagnosticKind::use_host_effect(program, *effect, false),
                    });
                }
                Ty::Error
            }
            // A built-in effect's type arguments may be omitted (`t <- Tasks`, `[task.group]`); they
            // are inferred.
            ExprKind::Use {
                effect: Res::Def(effect),
                args,
            } if args.is_empty() && is_intrinsic_effect(program, *effect) => {
                let tag = self.effect_tag_omitted(*effect);
                let caps = self.use_caps(expr, &tag);
                Ty::cap([tag], caps)
            }
            // Effects with type parameters need their type arguments (`s <- State[Int]`, spec 8.1);
            // omitting them is E4008. `use State` written as an expression is only E4410: writing
            // them would not make it valid.
            ExprKind::Use {
                effect: Res::Def(effect),
                args,
            } => {
                let reported = self.diags.len();
                let tag = self.effect_tag_written(*effect, args, e.span);
                let is_alias = program.alias_uses.get(expr).is_some();
                if args.is_empty() && !is_alias {
                    self.diags.truncate(reported);
                }
                let Some(tag) = tag else {
                    return Ty::Error;
                };
                let caps = self.use_caps(expr, &tag);
                // An effect alias keeps a label (`[effect.label]`). A capability has the type of
                // the label's underlying effect.
                let tag = if is_alias {
                    tag
                } else {
                    self.sigs.base_of(&tag).clone()
                };
                Ty::cap([tag], caps)
            }
            ExprKind::Use { .. } => Ty::Error,
            ExprKind::Provide { handler } => {
                self.name_providers.push(None);
                self.infer_in_provide(*handler);
                self.name_providers.pop();
                Ty::Never
            }
            ExprKind::With { handlers, body } => {
                self.infer_with_args(expr, handlers);
                let insts = self.item_insts(expr, handlers);
                let provides = crate::decl::layer::with_entries(
                    program,
                    self.sigs,
                    self.ty_table,
                    handlers,
                    &insts,
                )
                .into_iter()
                .filter(|e| e.named)
                .map(|e| e.effect)
                .collect();
                self.name_providers.push(Some((expr, provides)));
                self.ctx.enter_scope(expr);
                let in_init = self.in_init.is_some() && !self.in_dyn;
                if in_init {
                    self.init_withs.push(expr);
                }
                let ty = match expected {
                    Some(expected) => {
                        self.check_expr(*body, expected);
                        expected.clone()
                    }
                    None => self.infer_expr(*body),
                };
                if in_init {
                    self.init_withs.pop();
                }
                self.ctx.exit_scope();
                self.name_providers.pop();
                ty
            }
        }
    }

    /// `()` if the block ends with a binding or is empty. With an expected type, it is passed to
    /// the last expression and becomes the block's type.
    fn infer_block(&mut self, block: &Block, span: Span, expected: Option<&Ty>) -> Ty {
        if let [Stmt::LocalFn(f)] = block.stmts.as_slice()
            && self.program.locals[f.local].kind == emela_resolve::hir::LocalKind::Loop
            && let Some(call) = block.tail
        {
            return self.infer_loop(f, call, expected);
        }
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let { pat, ty, value } => {
                    let bound_ty = match ty {
                        Some(ty) => {
                            let expected = self.lower_type(*ty);
                            self.check_expr(*value, &expected);
                            expected
                        }
                        None => self.infer_expr(*value),
                    };
                    self.bind_pat(*pat, &bound_ty);
                    self.cover(CoverageSite::Binding {
                        pat: *pat,
                        ty: bound_ty,
                    });
                }
                Stmt::LocalFn(f) => self.infer_local_fn(f),
                Stmt::Expr(expr) => {
                    self.infer_expr(*expr);
                }
            }
        }
        match (block.tail, expected) {
            (Some(expr), Some(expected)) => {
                self.check_expr(expr, expected);
                expected.clone()
            }
            (Some(expr), None) => self.infer_expr(expr),
            (None, expected) => self.unit_at(span, expected),
        }
    }

    /// The type of one use of a value (a reference, the result of a call, a field), where the
    /// functions in it can get a larger E and R. A function with a smaller E (R) may be used as one
    /// with a larger E (R), also as an element of a list or a tuple and as the result of a function
    /// (`[type.rules]`), so functions with different E can be combined in merged branches or list
    /// elements, or given to the same type parameter. The value itself and its other uses keep
    /// their sets.
    fn open_fails(&mut self, ty: Ty) -> Ty {
        match self.ctx.shallow_resolved(ty) {
            Ty::Fn(mut f) => {
                f.fails = self.widened(SetKind::Errors, f.fails);
                f.uses = self.widened(SetKind::Effects, f.uses);
                f.ret = self.open_fails(f.ret);
                Ty::Fn(f)
            }
            Ty::Tuple(elems) => Ty::Tuple(elems.into_iter().map(|e| self.open_fails(e)).collect()),
            Ty::List(elem) => Ty::List(Box::new(self.open_fails(*elem))),
            ty => ty,
        }
    }

    /// `row` with one fresh set variable, which contains those in it, in place of them.
    fn widened(&mut self, kind: SetKind, row: Row) -> Row {
        let is_var = |e: &RowElem| matches!(e, RowElem::Var(_));
        let (vars, known): (Vec<_>, Vec<_>) = row.elems().iter().cloned().partition(is_var);
        let wider = self.ctx.new_row_var();
        self.ctx.add_subset_of(
            kind,
            Row::from_elems(vars),
            Row::var(wider),
            Origin::Instance,
        );
        Row::from_elems(known.into_iter().chain([RowElem::Var(wider)]))
    }

    /// With an expected type, `()` is placed at it.
    fn unit_at(&mut self, span: Span, expected: Option<&Ty>) -> Ty {
        if let Some(expected) = expected {
            self.coerce_at(span, expected, &Ty::UNIT);
        }
        Ty::UNIT
    }

    /// Types like [`Self::infer_def_ref`], also returning the instantiated type arguments and sets
    /// (both in the declaration's type parameter order; sets are empty at positions that are not
    /// set parameters). References without written type parameters (including monomorphic ones)
    /// and a definition's references to itself are not instantiated (both empty).
    fn instantiate_def(&mut self, def: DefId, span: Span) -> (Ty, Vec<Ty>, Vec<Row>) {
        let sigs = self.sigs;
        if let Some(sig) = sigs.get(def) {
            let (tys, rows) = self.ctx.fresh_args(&sig.scheme.params);
            self.require_immediate(def, &sig.scheme.params, &rows, span);
            self.require_boundary(def, &sig.scheme, &tys, span);
            self.require_traits(&sig.scheme.params, &tys, span);
            self.require_known_self(def, &sig.scheme, &tys, span);
            sig.scheme.ty.visit(&mut |t| {
                if let Ty::Fn(f) = t {
                    for c in f.uses.caps() {
                        if let crate::ty::CapId::Skolem(i) = c.id {
                            self.foreign_skolems.entry(i).or_insert(span);
                        }
                    }
                }
            });
            let ty = substitute(&sig.scheme.ty, &tys, &rows);
            return (self.anchor_names(&ty), tys, rows);
        }
        if let Some((ty, params)) = self.pending_ty(def) {
            if self.current == Some(def) || params.is_empty() {
                return (ty, Vec::new(), Vec::new());
            }
            // Written type parameters (`Ty::Bound(i)`) and invisible set type parameters only mean
            // something inside their definition, so references from other definitions replace
            // them with fresh type and set variables. Undetermined parts (such as the return type)
            // may later turn out to be that definition's type parameters, so they get fresh type
            // variables here and are checked once the group is inferred.
            let ty = self.ctx.resolve(&ty);
            let (args, rows) = self.ctx.fresh_args(&params);
            self.require_immediate(def, &params, &rows, span);
            self.require_traits(&params, &args, span);
            let mut fresh = FxHashMap::default();
            let instance = self.freshen(&substitute(&ty, &args, &rows), &mut fresh);
            let instance = self.instance_sets((def, span), &ty, instance, &args, &rows);
            self.deferred.push(DeferredRef {
                def,
                args: args.clone(),
                rows: rows.clone(),
                instance: instance.clone(),
                span,
            });
            return (instance, args, rows);
        }
        // Kinds of definitions not typed yet (effect operations referred to by name, ...).
        self.diags.push(Diagnostic {
            span: Some(span),
            kind: DiagnosticKind::Unsupported {
                what: "reference to this kind of definition",
            },
        });
        (Ty::Error, Vec::new(), Vec::new())
    }

    /// Remembers the trait constraints of the type parameters `params` instantiated with `tys`
    /// at `span`, to check once types are settled.
    fn require_traits(&mut self, params: &[TyParam], tys: &[Ty], span: Span) {
        for (p, ty) in params.iter().zip(tys) {
            for &trait_def in &p.traits {
                self.trait_obligations.push(TraitObligation {
                    ty: ty.clone(),
                    trait_def,
                    span,
                    owner: self.current,
                    float_ok: false,
                });
            }
        }
    }

    /// Without else, the body is `()` or `Never` and the whole is `()` (spec 6.4). With an
    /// expected type and an else, both branches get the expected type.
    fn infer_if(
        &mut self,
        cond: ExprId,
        then_branch: ExprId,
        else_branch: Option<ExprId>,
        span: Span,
        expected: Option<&Ty>,
    ) -> Ty {
        self.check_expr(cond, &Ty::BOOL);

        match (else_branch, expected) {
            (Some(else_branch), Some(expected)) => {
                self.check_expr(then_branch, expected);
                self.check_expr(else_branch, expected);
                expected.clone()
            }
            (Some(else_branch), None) => {
                let then_ty = self.infer_expr(then_branch);
                let else_ty = self.infer_expr(else_branch);
                let span = self.program.exprs[else_branch].span;
                self.join_at(span, &then_ty, &else_ty)
            }
            (None, expected) => {
                self.check_expr(then_branch, &Ty::UNIT);
                self.unit_at(span, expected)
            }
        }
    }

    /// Binary operators (spec 6.6). Pipes are read as calls (spec 6.7).
    fn infer_binary(
        &mut self,
        expr: ExprId,
        op: BinaryOp,
        lhs: ExprId,
        rhs: ExprId,
        span: Span,
    ) -> Ty {
        match op {
            // Arithmetic: both sides have the same numeric type.
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => {
                let ty = self.infer_expr(lhs);
                self.check_expr(rhs, &ty);
                self.require_numeric(&ty, span, false);
                ty
            }
            // Comparison: both sides have the same type, which satisfies Eq (`==`, `!=`) or Ord
            // (spec 10.3). Float's ordering operators are built in (spec 10.6).
            BinaryOp::Eq
            | BinaryOp::Ne
            | BinaryOp::Lt
            | BinaryOp::Le
            | BinaryOp::Gt
            | BinaryOp::Ge => {
                let ty = self.infer_expr(lhs);
                self.check_expr(rhs, &ty);
                let name = if matches!(op, BinaryOp::Eq | BinaryOp::Ne) {
                    "Eq"
                } else {
                    "Ord"
                };
                self.require_prelude_trait(&ty, name, span);
                Ty::BOOL
            }
            // Logical: both sides are Bool.
            BinaryOp::And | BinaryOp::Or => {
                self.check_expr(lhs, &Ty::BOOL);
                self.check_expr(rhs, &Ty::BOOL);
                Ty::BOOL
            }
            BinaryOp::Pipe => self.infer_pipe(expr, lhs, rhs, span),
        }
    }

    /// Infers `x |> f(a)` as `f(x, a)` and `x |> f` as `f(x)` (spec 6.7). The reordered arguments
    /// (including the left side) are recorded on the pipe expression `expr`. The callee is the
    /// right side's callee if it is a call, otherwise the right side itself.
    fn infer_pipe(&mut self, expr: ExprId, lhs: ExprId, rhs: ExprId, span: Span) -> Ty {
        let program = self.program;
        let piped = Arg {
            label: None,
            value: lhs,
            punned: false,
        };
        let ty = match &program.exprs[rhs].kind {
            ExprKind::Call { callee, args } => {
                let args: Vec<Arg> = std::iter::once(piped).chain(args.iter().cloned()).collect();
                self.infer_call(expr, *callee, &args, span)
            }
            _ => self.infer_call(expr, rhs, &[piped], span),
        };
        // Also record the rewritten call's type on the right side's call expression.
        if matches!(program.exprs[rhs].kind, ExprKind::Call { .. }) {
            self.exprs.insert(rhs, ty.clone());
        }
        ty
    }

    /// All elements have the same type, and `..rest` is a list of that type (spec 2.4, 17.5). If
    /// the expected type is a list, its element type is passed to each element first.
    fn infer_list(
        &mut self,
        elems: &[ExprId],
        rest: Option<ExprId>,
        span: Span,
        expected: Option<&Ty>,
    ) -> Ty {
        let from_context = match expected.map(|ty| self.ctx.shallow_resolve(ty)).as_deref() {
            Some(Ty::List(elem)) => Some(Ty::clone(elem)),
            _ => None,
        };
        let elem_ty = match &from_context {
            Some(elem) => elem.clone(),
            None => self.ctx.new_var(),
        };
        for &elem in elems {
            self.check_expr(elem, &elem_ty);
        }
        let ty = Ty::list(elem_ty);
        if let Some(rest) = rest {
            self.check_expr(rest, &ty);
        }
        if let (Some(expected), None) = (expected, &from_context) {
            self.coerce_at(span, expected, &ty);
        }
        ty
    }

    /// The type of `x.name` when it is not called: a field, looked up in the declaration of the
    /// base type (type or error), or an operation of a capability value. The base type must be
    /// known by now; it is not inferred backwards from the name.
    fn infer_field(&mut self, expr: ExprId, base: ExprId, name: &Label) -> Ty {
        let base_ty = self.infer_expr(base);
        match self.infer_dot(expr, base, &base_ty, name, false) {
            methods::Dot::Value(ty) => ty,
            methods::Dot::Method(_) => unreachable!("a method is found only for a call"),
        }
    }

    /// `!` takes Bool, `-` a numeric type (spec 6.6).
    fn infer_unary(&mut self, op: UnaryOp, operand: ExprId, span: Span) -> Ty {
        match op {
            UnaryOp::Not => {
                self.check_expr(operand, &Ty::BOOL);
                Ty::BOOL
            }
            UnaryOp::Neg => {
                let ty = self.infer_expr(operand);
                self.require_numeric(&ty, span, true);
                ty
            }
        }
    }

    /// Each arm's pattern gets the scrutinee type and the arm bodies' types are joined, starting
    /// from `Never`; a match without arms is `Never`. With an expected type, it is passed to each
    /// arm body.
    fn infer_match(&mut self, scrutinee: ExprId, arms: &[Arm], expected: Option<&Ty>) -> Ty {
        let (scrutinee_ty, coverage_ty) = match self.infer_logical_scrutinee(scrutinee) {
            // The arm patterns are checked against the right operand, which is what they were
            // written for, so they do not repeat the mismatch. Coverage is skipped: the arms were
            // not written for Bool, and the mismatch has been reported.
            Some(rhs_ty) => (rhs_ty, Ty::Error),
            None => {
                let ty = self.infer_expr(scrutinee);
                (ty.clone(), ty)
            }
        };
        self.cover(CoverageSite::Match {
            scrutinee,
            ty: coverage_ty,
            arms: arms.to_vec(),
        });

        let mut result = Ty::Never;

        for arm in arms {
            self.bind_pat(arm.pat, &scrutinee_ty);

            if let Some(guard) = arm.guard {
                self.check_expr(guard, &Ty::BOOL);
            }

            match expected {
                Some(expected) => {
                    self.check_expr(arm.body, expected);
                    result = expected.clone();
                }
                None => {
                    let body_ty = self.infer_expr(arm.body);
                    let span = self.program.exprs[arm.body].span;
                    result = self.join_at(span, &result, &body_ty);
                }
            }
        }

        result
    }

    /// A scrutinee `l && r` or `l || r` whose right operand is not Bool (`[fn.operator]`). `match`
    /// binds more loosely than `&&` and `||`, so `a && k match { ... }` matches on `a && k`; such a
    /// right operand is usually the value the arms were written for. Reports one E3001 at the
    /// right operand ([`DiagnosticKind::MatchOnLogical`]), records the operator expression as
    /// Bool, and returns the right operand's type for the arm patterns.
    ///
    /// `None` when the scrutinee is not such an expression, and also when the right operand is a
    /// block, `if`, `match`, lambda, list or `with`, which take the expected type inside
    /// ([`Self::check_expr`]): those are inferred as usual so that a mismatch points inside them.
    fn infer_logical_scrutinee(&mut self, scrutinee: ExprId) -> Option<Ty> {
        let program = self.program;
        let e = &program.exprs[scrutinee];
        let ExprKind::Binary { op, lhs, rhs } = e.kind else {
            return None;
        };
        let op = match op {
            BinaryOp::And => "&&",
            BinaryOp::Or => "||",
            _ => return None,
        };
        let r = &program.exprs[rhs];
        if matches!(
            r.kind,
            ExprKind::Block(_)
                | ExprKind::If { .. }
                | ExprKind::Match { .. }
                | ExprKind::Lambda { .. }
                | ExprKind::List { .. }
                | ExprKind::With { .. }
        ) && program.aliased_call(rhs).is_none()
        {
            return None;
        }
        self.ctx.push_hint(e.span);
        self.check_expr(lhs, &Ty::BOOL);
        let rhs_ty = self.infer_expr(rhs);
        let resolved = self.ctx.resolve(&rhs_ty);
        let misread = !matches!(
            resolved,
            Ty::Prim(Prim::Bool) | Ty::Var(_) | Ty::Never | Ty::Error | Ty::Bound(_)
        );
        let arm_ty = if misread {
            self.diags.push(Diagnostic {
                span: Some(r.span),
                kind: DiagnosticKind::MatchOnLogical(Box::new(MatchOnLogical {
                    error: TypeError {
                        expected: Ty::BOOL,
                        actual: resolved.clone(),
                        kind: Box::new(TypeErrorKind::Mismatch {
                            expected: Ty::BOOL,
                            actual: resolved,
                        }),
                    },
                    op,
                    scrutinee: e.span,
                })),
            });
            rhs_ty
        } else {
            self.coerce_at(r.span, &Ty::BOOL, &rhs_ty);
            Ty::BOOL
        };
        self.ctx.pop_hint();
        self.exprs.insert(scrutinee, Ty::BOOL);
        Some(arm_ty)
    }

    /// The type of `escape` (`[error.escape]`). Arm patterns are error constructors matched against
    /// values of that type, or `_`. Arm results have the inner expression's type or Never, and the
    /// whole has the inner expression's type. Caught tags and E are handled when the body's E is
    /// computed (`body/errors.rs`). Arms need not be exhaustive.
    ///
    /// Every arm below an arm `_` without a guard is unreachable (W3101), whatever the E of the
    /// inner expression. Such arms are reported here and left out of the per-error groups, so an arm
    /// both below `_` and covered by an arm of its error is reported once.
    fn infer_escape(&mut self, inner: ExprId, arms: &[Arm]) -> Ty {
        let program = self.program;
        let inner_ty = self.infer_expr(inner);
        let mut groups: Vec<(DefId, Ty, Vec<Arm>)> = Vec::new();
        let mut result = inner_ty;
        let mut below_wildcard = false;
        for arm in arms {
            let p = &program.pats[arm.pat];
            if below_wildcard {
                self.diags.push(Diagnostic {
                    span: Some(p.span),
                    kind: DiagnosticKind::UnreachableArm,
                });
            }
            match &p.kind {
                PatKind::Ctor {
                    res: Res::Def(def), ..
                } if program.defs[*def].kind == DefKind::Error => {
                    // The sets of the error's fields come from the tag in E (`body/errors.rs`).
                    let ty = self.ty_table.self_ty(*def).unwrap_or(Ty::Error);
                    let ty = self.fresh_hidden_caps(*def, &ty);
                    self.bind_pat(arm.pat, &ty);
                    if !below_wildcard {
                        match groups.iter_mut().find(|(d, _, _)| d == def) {
                            Some((_, _, group)) => group.push(arm.clone()),
                            None => groups.push((*def, ty, vec![arm.clone()])),
                        }
                    }
                }
                // `_` binds nothing, so its type is never read.
                PatKind::Wild => {
                    self.bind_pat(arm.pat, &Ty::Error);
                    match arm.guard {
                        Some(guard) => self.diags.push(Diagnostic {
                            span: Some(program.exprs[guard].span),
                            kind: DiagnosticKind::EscapeWildcardGuard,
                        }),
                        None => below_wildcard = true,
                    }
                }
                // Name resolution has reported non-error constructors.
                PatKind::Ctor { .. } | PatKind::Missing => self.bind_pat(arm.pat, &Ty::Error),
                _ => {
                    self.diags.push(Diagnostic {
                        span: Some(p.span),
                        kind: DiagnosticKind::EscapeArmNotError,
                    });
                    self.bind_pat(arm.pat, &Ty::Error);
                }
            }
            if let Some(guard) = arm.guard {
                self.check_expr(guard, &Ty::BOOL);
            }
            let body_ty = self.infer_expr(arm.body);
            let span = program.exprs[arm.body].span;
            result = self.join_at(span, &result, &body_ty);
        }
        self.cover(CoverageSite::Escape {
            groups: groups.into_iter().map(|(_, ty, arms)| (ty, arms)).collect(),
        });
        result
    }

    /// Infers the expression and places it at the expected type.
    ///
    /// Blocks, if, match and with pass the expected type down to their last expression or each
    /// branch, so a mismatch points at the innermost differing expression. Lambdas and lists pass
    /// it to their parameters or elements first. Other expressions are inferred, then checked.
    fn check_expr(&mut self, expr: ExprId, expected: &Ty) {
        let program = self.program;
        let e = &program.exprs[expr];
        match e.kind {
            ExprKind::Block(_)
            | ExprKind::If { .. }
            | ExprKind::Match { .. }
            | ExprKind::Lambda { .. }
            | ExprKind::List { .. }
            | ExprKind::With { .. } => {
                let ty = self.infer_expr_kind(expr, Some(expected));
                self.exprs.insert(expr, ty);
            }
            _ => {
                let actual = self.infer_expr(expr);
                self.coerce_at(e.span, expected, &actual);
            }
        }
    }

    /// The set written as the type argument `i` of the item of `def` (`Tasks[E, { Http }]`).
    fn lower_item_set(&mut self, def: DefId, i: usize, kind: crate::ty::SetKind, ty: TypeId) -> Ty {
        let scope = Scope {
            params: &self.type_params,
            kinds: &self.param_kinds,
            omitted: Omitted::Empty,
            sets: true,
            self_ty: self.self_ty.as_ref(),
            result_caps: None,
            quant: None,
        };
        self.ty_table
            .lower_set_arg(self.program, &scope, def, i, kind, ty, &mut self.diags)
    }

    /// Converts a type annotation inside a body.
    ///
    /// An omitted `fails` on function types in binding annotations and lambda parameter types is
    /// inferred from the body (spec 9.2).
    fn lower_type(&mut self, ty: TypeId) -> Ty {
        let mut scope = Scope {
            params: &self.type_params,
            kinds: &self.param_kinds,
            omitted: Omitted::Fresh(&mut self.ctx),
            sets: true,
            self_ty: self.self_ty.as_ref(),
            result_caps: None,
            quant: None,
        };
        self.ty_table
            .lower_in(self.program, &mut scope, ty, true, &mut self.diags)
    }

    /// The common type of two branches. On mismatch, pushes a diagnostic at `span` and takes `a`
    /// as the overall type.
    fn join_at(&mut self, span: Span, a: &Ty, b: &Ty) -> Ty {
        self.ctx.set_origin(Some(span), self.current);
        let result = self.ctx.join(a, b);
        self.ctx.set_origin(None, self.current);
        match result {
            Ok(ty) => ty,
            Err(e) => {
                self.diags.push(Diagnostic {
                    span: Some(span),
                    kind: DiagnosticKind::Mismatch(e),
                });
                a.clone()
            }
        }
    }

    /// Integers get a type variable bindable only to an integer type, decided by context
    /// (`[lex.literal]`).
    fn lit_ty(&mut self, lit: &Literal, span: Span) -> Ty {
        match lit {
            Literal::Int(text) => {
                let ty = self.ctx.new_int_var();
                self.numbers.push(NumConstraint {
                    ty: ty.clone(),
                    span,
                    kind: NumKind::Integer,
                    literal: Some(text.clone()),
                });
                ty
            }
            Literal::Float(_) => Ty::FLOAT,
            Literal::String(_) => Ty::STRING,
        }
    }

    /// Requires `ty` to be an integer type or Float (arithmetic operators), or with `negate`, a
    /// signed one (unary minus, `[fn.operator]`). Checked once the body is inferred.
    fn require_numeric(&mut self, ty: &Ty, span: Span, negate: bool) {
        self.numbers.push(NumConstraint {
            ty: ty.clone(),
            span,
            kind: if negate {
                NumKind::Negate
            } else {
                NumKind::Numeric
            },
            literal: None,
        });
    }

    /// Checks numeric type constraints. Undetermined type variables become Int (spec 2.4). Integer
    /// literals are also checked to fit the decided type.
    fn check_numbers(&mut self) {
        for c in std::mem::take(&mut self.numbers) {
            let ty = match self.ctx.shallow_resolve(&c.ty).into_owned() {
                Ty::Var(_) => {
                    // A number constrained to nothing is Int; unification always succeeds.
                    let _ = self.ctx.unify(&Ty::INT, &c.ty);
                    Ty::INT
                }
                ty => ty,
            };
            let ok = match (&ty, c.kind) {
                (Ty::Error | Ty::Never, _) => continue,
                (Ty::Prim(p), NumKind::Negate) if p.is_unsigned() => {
                    self.diags.push(Diagnostic {
                        span: Some(c.span),
                        kind: DiagnosticKind::NegateUnsigned { ty: ty.clone() },
                    });
                    continue;
                }
                (Ty::Prim(p), _) if p.is_integer() => true,
                (Ty::Prim(Prim::Float), NumKind::Numeric | NumKind::Negate) => true,
                _ => false,
            };
            if !ok {
                self.diags.push(Diagnostic {
                    span: Some(c.span),
                    kind: DiagnosticKind::NotNumeric {
                        found: self.ctx.resolve(&ty),
                        integer: c.kind == NumKind::Integer,
                    },
                });
                continue;
            }
            if let Some(literal) = c.literal
                && !int_literal_fits(&literal, &ty)
            {
                self.diags.push(Diagnostic {
                    span: Some(c.span),
                    kind: DiagnosticKind::IntLiteralOutOfRange { literal, ty },
                });
            }
        }
    }
}

/// The result of reordering arguments by parameter position ([`BodyInfer::assign_args`]).
struct Assigned<T> {
    /// Arguments per position; `None` if unfilled.
    slots: Vec<Option<T>>,
    /// Arguments that could not be placed. Inferred only to record their types, not checked.
    extra: Vec<T>,
    /// Whether a label error was reported; if so, count errors are not reported on top.
    reported: bool,
    /// Whether there were more positional arguments than parameters.
    too_many: bool,
}

impl<T> Assigned<T> {
    fn has_missing(&self) -> bool {
        self.slots.iter().any(Option::is_none)
    }
}

/// Follows unification bindings for every type in the table.
fn resolve_all<T>(ctx: &mut InferCtx, map: &mut SparseMap<Idx<T>, Ty>) {
    for ty in map.values_mut() {
        ctx.resolve_in_place(ty);
    }
}

struct NumConstraint {
    ty: Ty,
    /// The diagnostic span: the literal or the operator expression.
    span: Span,
    kind: NumKind,
    /// For integer literals, the digits (without `_`; a `0x` or `0b` prefix is kept).
    literal: Option<SmolStr>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NumKind {
    /// An integer type, for integer literals.
    Integer,
    /// An integer type or Float, for arithmetic operators.
    Numeric,
    /// Int, Int64 or Float, for unary minus (`[fn.operator]`).
    Negate,
}

/// Whether an integer literal fits the type. In expressions negative numbers are unary minus, so
/// only a pattern's literal can be negative (spec 6.5). Not reinterpreted as two's complement
/// (`0xFFFF_FFFF` does not fit Int, spec 2.4).
fn int_literal_fits(literal: &str, ty: &Ty) -> bool {
    let range = match ty {
        Ty::Prim(Prim::Int) => i32::MIN as i128..=i32::MAX as i128,
        Ty::Prim(Prim::Int64) => i64::MIN as i128..=i64::MAX as i128,
        Ty::Prim(Prim::UInt8) => 0..=u8::MAX as i128,
        Ty::Prim(Prim::UInt) => 0..=u32::MAX as i128,
        Ty::Prim(Prim::UInt64) => 0..=u64::MAX as i128,
        _ => return true,
    };
    int_literal_value(literal).is_some_and(|n| range.contains(&n))
}

enum FieldTy {
    /// The field index and type.
    Found(usize, Ty),
    /// The type has fields, but none with that name.
    NoSuchField,
    /// A type without fields (an enum, or an `@external` type without fields).
    NotARecord,
}

/// An effect set required to be `Immediate` or `Pure` (`[type.effect-bound]`), checked after sets
/// are solved (`body/suspend.rs`, `body/pure.rs`).
struct SetObligation {
    /// The instantiated set.
    row: Row,
    /// The span of the reference.
    span: Span,
    /// The definition being inferred (`RowElem::Bound` in `row` refers to its type parameters).
    owner: Option<DefId>,
    /// Whether the reference is in the init of the handler `owner`, where `RowElem::Bound` in
    /// `row` refers to the sets of init's parameters.
    in_init: bool,
    required: crate::diagnostic::SetBound,
}

/// A type that must satisfy a trait: the instantiation of a constrained type parameter at a
/// reference (`[A: Ord]`, spec 10.3).
/// `ty` with the set variables left out of its function types' E and R, for messages.
/// The type of opening a handler member through the label `label` (`Audit.Open`,
/// `[effect.label]`): it requires the label, not its base.
fn through_label(ty: Ty, label: DefId) -> Ty {
    match ty {
        Ty::Fn(f) => Ty::func_sets(f.params, f.ret, f.fails, Row::of_tag(Tag::new(label))),
        ty => ty,
    }
}

struct TraitObligation {
    ty: Ty,
    trait_def: DefId,
    /// The span of the reference.
    span: Span,
    /// The definition whose body has the reference; `Ty::Bound(i)` in `ty` is its type
    /// parameter.
    owner: Option<DefId>,
    /// A Float passes: the operand of a comparison, which is the built-in IEEE 754 operator on
    /// Float rather than Ord (spec 10.6).
    float_ok: bool,
}

/// The `Self` of a trait function determined only by its result type (E3307).
struct SelfObligation {
    ty: Ty,
    trait_def: DefId,
    /// The span of the reference.
    span: Span,
}

/// A reference within the group to a definition without a declared type but with written type
/// parameters.
struct DeferredRef {
    def: DefId,
    /// Type variables placed for the type parameters.
    args: Vec<Ty>,
    /// Set variables placed for the set type parameters.
    rows: Vec<Row>,
    /// The type given to the reference expression.
    instance: Ty,
    span: Span,
}

/// The inferred E or R (`inferred`) of a definition of the group referred to from another
/// definition, and the set variable (`instance`) that stands for it in the reference's type. Once
/// solved, `inferred` with `args` and `rows` placed is contained in `instance`
/// (`body/errors.rs`).
#[derive(Clone)]
pub(crate) struct InstanceSet {
    /// The definition referred to.
    pub(crate) of: DefId,
    /// The definition that has the reference.
    pub(crate) by: Option<DefId>,
    /// The reference.
    pub(crate) span: Span,
    pub(crate) inferred: Row,
    pub(crate) instance: RowVar,
    pub(crate) kind: SetKind,
    pub(crate) args: Vec<Ty>,
    pub(crate) rows: Vec<Row>,
}

/// `actual` with the E and R that [`BodyInfer::instance_sets`] replaced in `instance` taken from
/// `instance`: those are related through [`InstanceSet`] instead, once solved.
fn keep_instance_sets(actual: Ty, instance: &Ty) -> Ty {
    let (Ty::Fn(a), Ty::Fn(i)) = (&actual, instance) else {
        return actual;
    };
    let pick = |a: &Row, i: &Row| {
        if a.vars().next().is_some() {
            i.clone()
        } else {
            a.clone()
        }
    };
    Ty::func_sets(
        a.params.clone(),
        a.ret.clone(),
        pick(&a.fails, &i.fails),
        pick(&a.uses, &i.uses),
    )
}

/// Places where coverage is checked.
enum CoverageSite {
    Match {
        scrutinee: ExprId,
        ty: Ty,
        arms: Vec<Arm>,
    },
    /// A binding `pat = value`, whose pattern must always succeed (spec 6.3).
    Binding { pat: PatId, ty: Ty },
    /// `escape` arms. Grouped by the caught error type; only redundant arms are checked
    /// (exhaustiveness is not required).
    Escape { groups: Vec<(Ty, Vec<Arm>)> },
}

/// Turns missing-value examples into strings.
fn witnesses(missing: &[Witness]) -> Vec<SmolStr> {
    missing
        .iter()
        .map(|w| SmolStr::new(w.to_string()))
        .collect()
}

/// The effects of a capability type as named in a diagnostic: `Query + Execute`.
pub(crate) fn cap_effects_name(program: &Program, tags: &[Tag]) -> SmolStr {
    let names: Vec<&str> = tags
        .iter()
        .map(|t| program.defs[t.def].name.as_str())
        .collect();
    SmolStr::new(names.join(" + "))
}
