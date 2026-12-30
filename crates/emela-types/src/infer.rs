//! Unification, joining with `Never`, generalization and instantiation.
//!
//! Error sets and effect sets of function types are not equated by unification; they are
//! collected as inclusion constraints ([`Subset`]). A function placed where a type is expected
//! only needs its E and R to be contained in the expected E and R (spec 7.4, 9.2). The
//! constraints are solved after the body is inferred (`body/errors.rs`).
//!
//! # Type errors
//!
//! Type mismatch reports ([`TypeError`]) carry no span yet; the caller attaches one when
//! connecting to the syntax tree.

use std::borrow::Cow;

use emela_resolve::hir::{DefId, ExprId, LocalId, Span};
use ena::unify::{InPlace, InPlaceUnificationTable, Snapshot};
use rustc_hash::FxHashMap;
use smol_str::SmolStr;

pub use crate::ty::SetKind;
use crate::ty::{
    CapElem, ParamKind, Row, RowElem, RowVar, Scheme, Tag, Ty, TyConId, TyParam, TyVar, TyVarValue,
    param_name, set_param_name, substitute,
};

/// An inclusion constraint `sub ⊆ sup`.
#[derive(Clone, Debug)]
pub(crate) struct Subset {
    pub(crate) sub: Row,
    pub(crate) sup: Row,
    pub(crate) origin: Origin,
    pub(crate) kind: SetKind,
}

/// Where an inclusion constraint came from; decides the diagnostic when it cannot be solved.
#[derive(Clone, Debug)]
pub(crate) enum Origin {
    /// A function value placed where a function type is expected, or a written type compared with
    /// the declared one (unification). The span is that expression's or type's; `def` is the
    /// definition being inferred. `swapped` marks a constraint whose subset is the set of the
    /// expected side, which only comparing both ways ([`InferCtx::unify_exact`]) marks: a report
    /// names the subset as the expected set.
    Coerce {
        span: Option<Span>,
        def: Option<DefId>,
        swapped: bool,
    },
    /// The sets inside the type arguments of an effect that a body requires fit those of the
    /// declared one. Comparing the two effects adds this while solving. `index` is into
    /// `BodyInfer::inner_sets`, which has the effect; `swapped` is as for `Coerce`.
    InnerSets { index: usize, swapped: bool },
    /// The E (R) of a definition's body is contained in the declared E (R).
    Body(DefId),
    /// The E of the body of a handler's `index`-th operation is contained in the E of the effect's
    /// operation declaration (spec 8.1).
    HandlerOp { handler: DefId, index: usize },
    /// The R of a handler's init and release bodies is contained in its dependencies, and the E
    /// of init in init's E set variable (spec 8.4, 9.4). Both are set variables, so this always
    /// holds.
    HandlerPart,
    /// The E of a handler's release body is empty (spec 8.4).
    Release(DefId),
    /// The E of the init of an inner handler is contained in the `fails` of its handler member
    /// (`[effect.decl]`), and that of the setup of a top-level `dyn handler` in its fails clause
    /// (`[effect.dyn-handler]`).
    MemberInit(DefId),
    /// The R of the body of `main` or a test function is empty (spec 8.3, 13.3).
    Closed(DefId),
    /// The E (R) of a lambda's body is contained in the lambda type's E (R). Always holds.
    Lambda,
    /// The inferred E (R) of a definition of the group, with the arguments of a reference from
    /// another definition placed, is contained in the E (R) of that reference's type. Always
    /// holds.
    Instance,
    /// The E (R) of the body of a local fn is contained in the E (R) of its type
    /// (`[fn.local]`). Always holds when that E (R) is inferred; when it is declared, a missing
    /// error is E3201 and a missing effect E4301, as for a top-level fn.
    LocalFn(LocalId),
    /// The E (R) of an argument `arg` of the `member`-th item of a layer is empty
    /// (`[effect.layer]`).
    LayerArg {
        layer: DefId,
        member: usize,
        arg: ExprId,
    },
}

/// Decides the direction of inclusion for the E of function types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Variance {
    /// The actual side is contained in the expected side.
    Co,
    /// The expected side is contained in the actual side (inside function parameters).
    Contra,
    /// Both directions (inside type arguments of named types).
    Inv,
}

impl Variance {
    fn flip(self) -> Self {
        match self {
            Variance::Co => Variance::Contra,
            Variance::Contra => Variance::Co,
            Variance::Inv => Variance::Inv,
        }
    }
}

/// A quantified function opening cached while solving inclusion constraints, so repeated
/// `same_tag` calls across rounds reuse the same skolems and set variables.
#[derive(Clone)]
struct SolvingQuant {
    expected: Ty,
    actual: Ty,
    variance: Variance,
    opened: (Ty, Ty),
}

/// A function type that quantifies capability sets and what met it: a function that must work for
/// any set. What it returns and its errors are made outside what the sets are of, so they do not
/// have the skolems (`[type.rules]`).
#[derive(Clone)]
pub(crate) struct SkolemizedFn {
    pub(crate) skolems: Vec<u32>,
    pub(crate) ret: Ty,
    pub(crate) fails: Row,
    pub(crate) span: Option<Span>,
}

/// Holds the type variable table and the collected type errors.
#[derive(Clone, Default)]
pub struct InferCtx {
    table: InPlaceUnificationTable<TyVar>,
    errors: Vec<TypeError>,
    /// Type variables of integer literals. They can only be bound to an integer type
    /// ([`Prim::is_integer`], `[lex.literal]`).
    int_vars: Vec<TyVar>,
    next_row_var: u32,
    subsets: Vec<Subset>,
    /// Constraints created during unification, moved to `subsets` once unification succeeds.
    /// The flag is set when the subset is the set of the expected side.
    row_buffer: Vec<(Row, Row, SetKind, bool)>,
    /// The span and definition for constraints collected from now on.
    origin: (Option<Span>, Option<DefId>),
    /// Named error type → tag. Used to turn `RowElem::Of` into tags.
    error_tags: FxHashMap<TyConId, DefId>,
    /// The set variables that receive effect sets (R). The name of an effect in R is the effect,
    /// so a capability of a name there does not leave anything (`[effect.escape]`).
    effect_vars: rustc_hash::FxHashSet<RowVar>,
    /// Solutions of set variables. Present only after solving ([`Self::set_row_solution`]).
    row_solution: Option<FxHashMap<RowVar, Row>>,
    /// Whether the inclusion constraints are being solved ([`Self::start_solving`]).
    solving: bool,
    /// The constraint of each reference's set while solving ([`Self::place_in`]).
    placed: FxHashMap<RowVar, usize>,
    /// Quantified function types already opened while solving, so repeated `same_tag` calls
    /// across rounds reuse the same skolems and set variables instead of adding new constraints
    /// forever.
    solving_quant: Vec<SolvingQuant>,
    /// Quantified openings from a unification not yet committed while solving.
    pending_quant: Vec<SolvingQuant>,
    /// Function types opened with skolems, for [`Self::take_skolemized`].
    skolemized: Vec<SkolemizedFn>,
    /// Where each variable was made (`[effect.escape]`).
    scopes: crate::scopes::Scopes,
    /// Bindings and unions of type variables made by a unification not yet committed; their
    /// scopes are adjusted once it succeeds.
    pending_binds: Vec<(TyVar, Ty)>,
    pending_unions: Vec<(TyVar, TyVar)>,
    /// The spans of the expressions being inferred, innermost last. The innermost is recorded on
    /// new set variables ([`Self::push_hint`]).
    hints: Vec<Span>,
    /// The set variables that [`Self::resolve_row`] is replacing with their solutions, innermost
    /// last.
    resolving_rows: Vec<RowVar>,
    /// The set variables whose solutions contain themselves through the type arguments of their
    /// elements (`Sink[fn() -> Bool uses { ?r }]` in the solution of `?r`). Such a set has no
    /// finite type, so [`Self::resolve_row`] leaves the inner occurrence as the variable and
    /// records it here.
    cyclic_rows: Vec<RowVar>,
}

impl InferCtx {
    pub fn new() -> Self {
        InferCtx {
            scopes: crate::scopes::Scopes::new(),
            ..Self::default()
        }
    }

    pub fn fresh_var(&mut self) -> TyVar {
        let v = self.table.new_key(TyVarValue(None));
        self.scopes.new_ty_var(v);
        v
    }

    /// With the error type → tag table that turns `RowElem::Of` into tags.
    pub(crate) fn with_error_tags(error_tags: FxHashMap<TyConId, DefId>) -> Self {
        InferCtx {
            error_tags,
            ..Self::new()
        }
    }

    /// Starts inferring the expression at `span`: set variables made until [`Self::pop_hint`]
    /// record it.
    pub(crate) fn push_hint(&mut self, span: Span) {
        self.hints.push(span);
    }

    /// Ends the expression of the last [`Self::push_hint`].
    pub(crate) fn pop_hint(&mut self) {
        self.hints.pop();
    }

    /// The span of the innermost expression being inferred.
    fn hint(&self) -> Option<Span> {
        self.hints.last().copied()
    }

    /// Opens the scope of `owner` (a `with`, a lambda or an operation body) for the variables
    /// made until [`Self::exit_scope`] (`[effect.escape]`).
    pub(crate) fn enter_scope(&mut self, owner: ExprId) {
        self.scopes.enter(owner);
    }

    pub(crate) fn exit_scope(&mut self) {
        self.scopes.exit();
    }

    /// Back to the outermost scope, for the next definition.
    pub(crate) fn reset_scopes(&mut self) {
        self.scopes.reset();
    }

    /// The capabilities that a binding put into a type variable made outside their scope, each
    /// with where it happened. Empties the list.
    pub(crate) fn take_escapes(&mut self) -> Vec<(CapElem, Option<Span>)> {
        self.scopes.take_escapes()
    }

    /// Whether the set variable `v` may hold the capability `cap`: it was made inside the scope
    /// of `cap` (`[effect.escape]`).
    pub(crate) fn may_hold(&self, v: RowVar, cap: &CapElem) -> bool {
        self.scopes.fits(cap, self.scopes.row_var(v))
    }

    /// The span of the function that the skolem `i` was made for.
    pub(crate) fn skolem_span(&self, i: u32) -> Option<Span> {
        self.scopes.skolem_span(i)
    }

    /// Where the set variable `v` was made.
    pub(crate) fn row_var_span(&self, v: RowVar) -> Option<Span> {
        self.scopes.row_span(v)
    }

    /// Applies the scopes of the bindings and unions of a unification that succeeded
    /// ([`crate::scopes`]).
    fn commit_scopes(&mut self) {
        for (x, y) in std::mem::take(&mut self.pending_unions) {
            let s = self
                .scopes
                .common(self.scopes.ty_var(x), self.scopes.ty_var(y));
            self.scopes.lower_ty_var(x, s);
            self.scopes.lower_ty_var(y, s);
            let root = self.table.find(x);
            self.scopes.lower_ty_var(root, s);
        }
        for (v, ty) in std::mem::take(&mut self.pending_binds) {
            let root = self.table.find(v);
            let scope = self
                .scopes
                .common(self.scopes.ty_var(v), self.scopes.ty_var(root));
            self.lower_into(&ty, scope);
        }
    }

    /// Moves the variables of `ty` out to `scope`, and records the capabilities in it that
    /// cannot be there.
    fn lower_into(&mut self, ty: &Ty, scope: crate::scopes::ScopeId) {
        let lower_row = |this: &mut Self, row: &Row| {
            for e in row.elems() {
                match e {
                    RowElem::Var(v) => this.scopes.lower_row_var(*v, scope),
                    RowElem::Cap(c) if !this.scopes.fits(c, scope) => {
                        let span = this.origin.0.or(this.hint());
                        this.scopes.escape(c.clone(), span);
                    }
                    _ => {}
                }
            }
        };
        match &*self.shallow_resolve(ty) {
            Ty::Var(w) => self.scopes.lower_ty_var(*w, scope),
            Ty::Fn(f) => {
                lower_row(self, &f.fails);
                lower_row(self, &f.uses);
                for p in &f.params {
                    self.lower_into(p, scope);
                }
                self.lower_into(&f.ret, scope);
            }
            Ty::Set(_, row) => lower_row(self, row),
            Ty::Cap(tags, caps) => {
                lower_row(self, caps);
                for a in tags.iter().flat_map(|t| &t.args) {
                    self.lower_into(a, scope);
                }
            }
            ty => ty.for_each_child(|child| self.lower_into(child, scope)),
        }
    }

    pub fn new_var(&mut self) -> Ty {
        Ty::Var(self.fresh_var())
    }

    pub fn new_row_var(&mut self) -> RowVar {
        let v = RowVar(self.next_row_var);
        self.next_row_var += 1;
        self.scopes.new_row_var(v, self.origin.0.or(self.hint()));
        v
    }

    /// A new set variable in the same scope as `other`, used for set differences (`without_tags`)
    /// created after expression inference when the active scope has returned to the root.
    pub(crate) fn new_row_var_in_scope_of(&mut self, other: RowVar) -> RowVar {
        let v = RowVar(self.next_row_var);
        self.next_row_var += 1;
        let scope = self.scopes.row_var(other);
        let span = self
            .origin
            .0
            .or(self.hint())
            .or_else(|| self.scopes.row_span(other));
        self.scopes.new_row_var_in(v, scope, span);
        v
    }

    /// A new set variable that records `span`, where a capability it cannot have is reported.
    pub(crate) fn new_row_var_at(&mut self, span: Span) -> RowVar {
        let v = self.new_row_var();
        self.scopes.set_row_span(v, span);
        v
    }

    /// A new set variable that receives an effect set (R). The name of an effect in R is the
    /// effect, so a capability of a name there does not leave anything (`[effect.escape]`).
    pub(crate) fn new_effect_row_var(&mut self) -> RowVar {
        let v = self.new_row_var();
        self.effect_vars.insert(v);
        v
    }

    /// Whether the set variable `v` receives an effect set ([`Self::new_effect_row_var`]).
    pub(crate) fn is_effect_var(&self, v: RowVar) -> bool {
        self.effect_vars.contains(&v)
    }

    pub(crate) fn error_tag(&self, con: TyConId) -> Option<DefId> {
        self.error_tags.get(&con).copied()
    }

    /// The span and definition that [`Self::set_origin`] set last.
    pub(crate) fn origin(&self) -> (Option<Span>, Option<DefId>) {
        self.origin
    }

    /// The span for inclusion constraints that unification collects from now on.
    pub(crate) fn set_origin(&mut self, span: Option<Span>, def: Option<DefId>) {
        self.origin = (span, def);
    }

    /// Adds an inclusion constraint on error sets.
    pub(crate) fn add_subset(&mut self, sub: Row, sup: Row, origin: Origin) {
        self.add_subset_of(SetKind::Errors, sub, sup, origin);
    }

    pub(crate) fn add_subset_of(&mut self, kind: SetKind, sub: Row, sup: Row, origin: Origin) {
        if sub.is_empty() || sub == sup {
            return;
        }
        if kind == SetKind::Effects {
            self.effect_vars.extend(sup.vars());
        }
        // While solving, comparing tags with set type arguments adds the same constraints again
        // on every round (`body/errors.rs`); keep one of each so the rounds end.
        if self.solving
            && self
                .subsets
                .iter()
                .any(|c| c.kind == kind && c.sub == sub && c.sup == sup)
        {
            return;
        }
        self.subsets.push(Subset {
            sub,
            sup,
            origin,
            kind,
        });
    }

    /// Adds the constraint that `sub` is contained in `instance`, the set of a reference
    /// ([`Origin::Instance`]), to the one that the earlier rounds of solving made: a round adds what
    /// these did and more. Returns whether it has an element that they did not add.
    pub(crate) fn place_in(&mut self, kind: SetKind, sub: Row, instance: RowVar) -> bool {
        if sub.is_empty() {
            return false;
        }
        if kind == SetKind::Effects {
            self.effect_vars.insert(instance);
        }
        let index = *self.placed.entry(instance).or_insert_with(|| {
            self.subsets.push(Subset {
                sub: Row::empty(),
                sup: Row::var(instance),
                origin: Origin::Instance,
                kind,
            });
            self.subsets.len() - 1
        });
        let placed = &mut self.subsets[index].sub;
        let before = placed.elems().len();
        placed.extend(&sub);
        placed.elems().len() > before
    }

    /// The set variables with a solution, and their solutions.
    pub(crate) fn solution_entries(&self) -> Vec<(RowVar, Row)> {
        self.row_solution
            .as_ref()
            .map(|s| s.iter().map(|(v, r)| (*v, r.clone())).collect())
            .unwrap_or_default()
    }

    /// Starts solving the inclusion constraints: until [`Self::finish_solving`], constraints that
    /// are already recorded are not added again.
    pub(crate) fn start_solving(&mut self) {
        self.solving = true;
        self.placed.clear();
        self.solving_quant.clear();
        self.pending_quant.clear();
    }

    /// Ends solving, and returns the constraints to check against the solution.
    pub(crate) fn finish_solving(&mut self) -> Vec<Subset> {
        self.solving = false;
        self.solving_quant.clear();
        self.pending_quant.clear();
        self.subsets.clone()
    }

    /// Starts a round of solving: forgets the solution of the previous round, and returns the
    /// constraints collected so far.
    pub(crate) fn start_round(&mut self) -> Vec<Subset> {
        self.row_solution = None;
        self.subsets.clone()
    }

    /// Solves again from the first `count` constraints, those collected before solving.
    pub(crate) fn restart_solving(&mut self, count: usize) {
        self.subsets.truncate(count);
        self.start_solving();
    }

    /// The elements of the solution of `row`, with the set variables inside their types as they
    /// are. [`Self::resolve_row`] replaces those with their solutions too.
    pub(crate) fn open_row(&mut self, row: &Row) -> Row {
        let solution = self.row_solution.take().unwrap_or_default();
        let elems = row.flat_map(|e| match e {
            RowElem::Var(v) => solution.get(v).cloned().unwrap_or_default(),
            e => Row::from_elems([e.clone()]),
        });
        // Without a solution, only the type variables are followed.
        let elems = self.resolve_row(&elems);
        self.row_solution = Some(solution);
        elems
    }

    /// What `f` returns with `solution` as the solution of the set variables. The set variables
    /// that it does not have are empty.
    pub(crate) fn with_row_solution<T>(
        &mut self,
        solution: &mut FxHashMap<RowVar, Row>,
        f: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let own = self.row_solution.replace(std::mem::take(solution));
        let result = f(self);
        *solution = std::mem::replace(&mut self.row_solution, own).unwrap_or_default();
        result
    }

    /// The first `count` constraints.
    pub(crate) fn first_subsets(&self, count: usize) -> &[Subset] {
        &self.subsets[..count]
    }

    /// How many inclusion constraints there are. Solving repeats until a round adds none.
    pub(crate) fn subset_count(&self) -> usize {
        self.subsets.len()
    }

    /// Gives the constraints after the first `count`, which [`Self::same_tag`] added, the origin
    /// that `origin` makes of whether they are swapped ([`Origin::Coerce`]).
    pub(crate) fn set_origins_after(&mut self, count: usize, origin: impl Fn(bool) -> Origin) {
        for c in &mut self.subsets[count..] {
            c.origin = origin(matches!(c.origin, Origin::Coerce { swapped: true, .. }));
        }
    }

    #[cfg(test)]
    pub(crate) fn subsets(&self) -> &[Subset] {
        &self.subsets
    }

    /// After this, [`Self::resolve`] replaces set variables with their solutions. Set variables
    /// without a solution become empty.
    pub(crate) fn set_row_solution(&mut self, solution: FxHashMap<RowVar, Row>) {
        self.row_solution = Some(solution);
    }

    /// Takes the set variables found so far whose solutions contain themselves
    /// ([`Self::resolve_row`]).
    pub(crate) fn take_cyclic_rows(&mut self) -> Vec<RowVar> {
        std::mem::take(&mut self.cyclic_rows)
    }

    /// A type variable for an integer literal, bindable only to an integer type
    /// ([`Prim::is_integer`]). Type variables unified with it inherit the same constraint.
    pub fn new_int_var(&mut self) -> Ty {
        let v = self.fresh_var();
        self.int_vars.push(v);
        Ty::Var(v)
    }

    /// Whether `v` is an integer-literal type variable (or unified with one).
    pub fn is_int_var(&mut self, v: TyVar) -> bool {
        let int_vars = std::mem::take(&mut self.int_vars);
        let found = int_vars.iter().any(|&w| self.table.unioned(v, w));
        self.int_vars = int_vars;
        found
    }

    /// Follows bound type variables until the head is not a bound type variable. Unbound type
    /// variables are normalized to their representative.
    ///
    /// Only a type variable leads to another type, so any other type is borrowed as it is: a copy
    /// would be of the whole type.
    pub fn shallow_resolve<'t>(&mut self, ty: &'t Ty) -> Cow<'t, Ty> {
        match ty {
            Ty::Var(v) => Cow::Owned(self.follow(*v)),
            ty => Cow::Borrowed(ty),
        }
    }

    /// [`Self::shallow_resolve`] of a type that the caller does not need afterwards.
    pub fn shallow_resolved(&mut self, ty: Ty) -> Ty {
        match ty {
            Ty::Var(v) => self.follow(v),
            ty => ty,
        }
    }

    fn follow(&mut self, mut v: TyVar) -> Ty {
        loop {
            match self.table.probe_value(v).0 {
                Some(Ty::Var(bound)) => v = bound,
                Some(bound) => return bound,
                None => return Ty::Var(self.table.find(v)),
            }
        }
    }

    /// Follows every bound type variable in the type.
    ///
    /// Error types inside error sets (`RowElem::Of`) become tags if they are named error types;
    /// anything other than type parameters and type variables is dropped (reported separately).
    /// After set variables are solved, they are replaced by their solutions.
    pub fn resolve(&mut self, ty: &Ty) -> Ty {
        match &*self.shallow_resolve(ty) {
            Ty::Fn(f) => Ty::func_sets(
                f.params.iter().map(|p| self.resolve(p)).collect::<Vec<_>>(),
                self.resolve(&f.ret),
                self.resolve_row(&f.fails),
                self.resolve_row(&f.uses),
            ),
            Ty::Set(kind, row) => Ty::Set(*kind, self.resolve_row(row)),
            Ty::Cap(tags, caps) => Ty::Cap(
                tags.iter()
                    .map(|t| t.map_args(|a| self.resolve(a)))
                    .collect(),
                self.resolve_row(caps),
            ),
            ty => ty.map_children(|child| self.resolve(child)),
        }
    }

    /// [`Self::resolve`] of a type that is not needed as it was: only the parts that have
    /// something to follow are rebuilt.
    pub(crate) fn resolve_in_place(&mut self, ty: &mut Ty) {
        match ty {
            // What the variable is bound to stays in the table for its other uses.
            Ty::Var(_) => *ty = self.resolve(ty),
            Ty::Prim(_) | Ty::Never | Ty::Bound(_) | Ty::Error => {}
            Ty::Fn(f) => {
                for p in &mut f.params {
                    self.resolve_in_place(p);
                }
                self.resolve_in_place(&mut f.ret);
                self.resolve_row_in_place(&mut f.fails);
                self.resolve_row_in_place(&mut f.uses);
            }
            Ty::List(elem) => self.resolve_in_place(elem),
            Ty::Tuple(tys) | Ty::Named(_, tys) => {
                for ty in tys {
                    self.resolve_in_place(ty);
                }
            }
            Ty::Set(_, row) => self.resolve_row_in_place(row),
            Ty::Cap(tags, caps) => {
                for arg in tags.iter_mut().flat_map(|t| &mut t.args) {
                    self.resolve_in_place(arg);
                }
                self.resolve_row_in_place(caps);
            }
        }
    }

    /// [`Self::resolve_row`] of a set that is not needed as it was.
    pub(crate) fn resolve_row_in_place(&mut self, row: &mut Row) {
        // An element without a type inside, other than a set variable, is its own resolution.
        let resolved = row.elems().iter().all(|e| match e {
            RowElem::Tag(tag) | RowElem::Cap(CapElem { tag, .. }) => tag.args.is_empty(),
            RowElem::Bound(_) => true,
            RowElem::Of(_) | RowElem::Var(_) => false,
        });
        if !resolved {
            *row = self.resolve_row(row);
        }
    }

    /// Normalizes the types inside a set like [`Self::resolve`].
    pub fn resolve_row(&mut self, row: &Row) -> Row {
        row.flat_map(|e| match e {
            RowElem::Of(ty) => match self.resolve(ty) {
                // An error whose fields record capabilities keeps their sets in its tag
                // (`[type.rules]`), so that it cannot leave the with that made them.
                Ty::Named(con, args) => match self.error_tag(con) {
                    Some(def) if args.is_empty() => Row::tag(def),
                    Some(def) => Row::of_tag(Tag::with_args(def, args)),
                    None => Row::empty(),
                },
                ty @ (Ty::Bound(_) | Ty::Var(_)) => Row::from_elems([RowElem::Of(ty)]),
                _ => Row::empty(),
            },
            // Type arguments of tags in a solution may have been fixed by unification after
            // solving, so follow them (spec 8.1).
            RowElem::Var(v) => match &self.row_solution {
                Some(_) if self.resolving_rows.contains(v) => {
                    if !self.cyclic_rows.contains(v) {
                        self.cyclic_rows.push(*v);
                    }
                    Row::var(*v)
                }
                Some(solution) => {
                    let row = solution.get(v).cloned().unwrap_or_default();
                    self.resolving_rows.push(*v);
                    // As below, the set arguments of the effect of a capability are not
                    // followed.
                    let row = Row::from_elems(row.elems().iter().map(|e| match e {
                        RowElem::Cap(c) => RowElem::Cap(crate::ty::CapElem {
                            tag: c.tag.map_args(|a| match a {
                                Ty::Set(..) => a.clone(),
                                a => self.resolve(a),
                            }),
                            ..c.clone()
                        }),
                        RowElem::Of(ty) => RowElem::Of(self.resolve(ty)),
                        RowElem::Tag(t) => RowElem::Tag(t.map_args(|a| self.resolve(a))),
                        e => e.clone(),
                    }));
                    self.resolving_rows.pop();
                    row
                }
                None => Row::var(*v),
            },
            RowElem::Tag(t) => Row::of_tag(t.map_args(|a| self.resolve(a))),
            // The set arguments of the effect of a capability are not followed: the R of a task
            // may hold the capability of its group (E4405, `[task.group]`), whose effect has that R
            // as an argument.
            RowElem::Cap(c) => Row::from_elems([RowElem::Cap(crate::ty::CapElem {
                tag: c.tag.map_args(|a| match a {
                    Ty::Set(..) => a.clone(),
                    a => self.resolve(a),
                }),
                ..c.clone()
            })]),
            e => Row::from_elems([e.clone()]),
        })
    }

    /// Whether two tags are the same effect (or error) (spec 8.1). Effects with different type
    /// arguments are different tags, so the definitions and type arguments are compared. If the
    /// type arguments are not determined yet, tries unification and treats them as the same if it
    /// succeeds, binding the type variables (deciding the `S` of `State[S]` in
    /// `State.run(initial, body)` from the body's R). Otherwise changes nothing and returns false.
    ///
    /// `a` is on the containing side (the declared or provided set) and `b` on the contained side
    /// (the required one). Set type arguments (the `E` and `R` of `Tasks[E, R]`, spec 11.2) only
    /// need `b`'s sets to be contained in `a`'s: a scope whose children may fail with more errors
    /// or use more effects serves code that forks fewer. The constraints are recorded and solved
    /// with the others.
    pub(crate) fn same_tag(&mut self, a: &Tag, b: &Tag) -> bool {
        if a.def != b.def {
            return false;
        }
        let snapshot = self.table.snapshot();
        let ok = self.unify_args(a, b);
        if ok {
            self.table.commit(snapshot);
            self.commit_scopes();
            self.solving_quant.append(&mut self.pending_quant);
            let (span, def) = self.origin;
            for (sub, sup, kind, swapped) in std::mem::take(&mut self.row_buffer) {
                let origin = Origin::Coerce { span, def, swapped };
                self.add_subset_of(kind, sub, sup, origin);
            }
        } else {
            self.undo_unify(snapshot);
        }
        ok
    }

    /// What [`Self::same_tag`] would relate, each set with the one that contains it, or `None` if
    /// it would not hold. Unifies nothing.
    pub(crate) fn tag_inclusions(&mut self, a: &Tag, b: &Tag) -> Option<Vec<(Row, Row)>> {
        if a.def != b.def {
            return None;
        }
        let snapshot = self.table.snapshot();
        let ok = self.unify_args(a, b);
        let rows = std::mem::take(&mut self.row_buffer);
        self.undo_unify(snapshot);
        ok.then(|| rows.into_iter().map(|(sub, sup, ..)| (sub, sup)).collect())
    }

    /// Unifies the type arguments of two tags of the same effect for [`Self::same_tag`], which
    /// leaves the constraints in `row_buffer`.
    fn unify_args(&mut self, a: &Tag, b: &Tag) -> bool {
        self.row_buffer.clear();
        // The name of an effect recorded by a capability-bound type has no type arguments
        // (`Task[A]` records the name Tasks, `[type.rules]`): it is that effect with any.
        if a.args.is_empty() || b.args.is_empty() {
            return true;
        }
        a.args.len() == b.args.len()
            && a.args.iter().zip(&b.args).all(|(x, y)| {
                let variance = match (x, y) {
                    (Ty::Set(..), Ty::Set(..)) => Variance::Co,
                    _ => Variance::Inv,
                };
                self.unify_inner(x, y, variance).is_ok()
            })
    }

    /// Whether [`Self::same_tag`] would hold, without unifying anything.
    pub(crate) fn could_be_same_tag(&mut self, a: &Tag, b: &Tag) -> bool {
        debug_assert!(!self.solving);
        if a.def != b.def || a.args.len() != b.args.len() {
            return false;
        }
        let snapshot = self.table.snapshot();
        let ok = a
            .args
            .iter()
            .zip(&b.args)
            .all(|(x, y)| self.unify_inner(x, y, Variance::Inv).is_ok());
        self.undo_unify(snapshot);
        ok
    }

    /// Restores the state before [`Self::unify_inner`], which `snapshot` is of.
    fn undo_unify(&mut self, snapshot: Snapshot<InPlace<TyVar>>) {
        self.row_buffer.clear();
        self.pending_binds.clear();
        self.pending_unions.clear();
        self.pending_quant.clear();
        self.table.rollback_to(snapshot);
    }

    /// Whether `row` has a tag that is the same as `tag` ([`Self::same_tag`]). If `row` has
    /// several tags of the same effect, the first one that unifies is taken (an approximation).
    pub(crate) fn row_has_tag(&mut self, row: &Row, tag: &Tag) -> bool {
        let tags: Vec<Tag> = row.tags().cloned().collect();
        tags.iter().any(|t| t == tag) || tags.iter().any(|t| self.same_tag(t, tag))
    }

    /// On failure, the table is restored to its state before the call.
    ///
    /// Error sets of function types become constraints that the actual side is contained in the
    /// expected side (reversed inside parameters, both directions inside type arguments of named
    /// types). Constraints are kept only if unification succeeds.
    pub fn unify(&mut self, expected: &Ty, actual: &Ty) -> Result<(), TypeError> {
        self.unify_at(expected, actual, Variance::Co)
    }

    /// [`Self::unify`] with the sets of function types related both ways at every depth: the two
    /// types are the same type, not one placed where the other is expected.
    pub fn unify_exact(&mut self, expected: &Ty, actual: &Ty) -> Result<(), TypeError> {
        self.unify_at(expected, actual, Variance::Inv)
    }

    /// [`Self::unify`] with the direction of set inclusion reversed (for a parameter of a function
    /// type, `[type.rules]`): the expected side's sets are contained in the actual side's.
    pub fn unify_contra(&mut self, expected: &Ty, actual: &Ty) -> Result<(), TypeError> {
        self.unify_at(expected, actual, Variance::Contra)
    }

    fn unify_at(
        &mut self,
        expected: &Ty,
        actual: &Ty,
        variance: Variance,
    ) -> Result<(), TypeError> {
        let snapshot = self.table.snapshot();
        self.row_buffer.clear();
        match self.unify_inner(expected, actual, variance) {
            Ok(()) => {
                self.table.commit(snapshot);
                self.commit_scopes();
                self.solving_quant.append(&mut self.pending_quant);
                for (sub, sup, kind, expected_sub) in std::mem::take(&mut self.row_buffer) {
                    let origin = Origin::Coerce {
                        span: self.origin.0,
                        def: self.origin.1,
                        swapped: variance == Variance::Inv && expected_sub,
                    };
                    self.add_subset_of(kind, sub, sup, origin);
                }
                Ok(())
            }
            Err(kind) => {
                // Roll back before resolving so partially bound type variables do not garble the
                // display.
                self.undo_unify(snapshot);
                let kind = match kind {
                    TypeErrorKind::Mismatch { expected, actual } => TypeErrorKind::Mismatch {
                        expected: self.resolve_for_report(&expected),
                        actual: self.resolve_for_report(&actual),
                    },
                    TypeErrorKind::InfiniteType { var, ty } => TypeErrorKind::InfiniteType {
                        var,
                        ty: self.resolve_for_report(&ty),
                    },
                };
                Err(TypeError {
                    expected: self.resolve_for_report(expected),
                    actual: self.resolve_for_report(actual),
                    kind: Box::new(kind),
                })
            }
        }
    }

    /// The form for error reports. Undetermined integer-literal type variables are shown as
    /// `Int`, since that is what they default to. Unsolved set variables are omitted, since they
    /// play no part in explaining a type mismatch.
    pub(crate) fn resolve_for_report(&mut self, ty: &Ty) -> Ty {
        match &*self.shallow_resolve(ty) {
            Ty::Var(v) if self.is_int_var(*v) => Ty::INT,
            Ty::Fn(f) => {
                let known = |row: &Row| {
                    Row::from_elems(
                        row.elems()
                            .iter()
                            .filter(|e| !matches!(e, RowElem::Var(_)))
                            .cloned(),
                    )
                };
                let fails = known(&f.fails);
                let uses = known(&f.uses).map_tys(|t| self.resolve_for_report(t));
                Ty::func_sets(
                    f.params
                        .iter()
                        .map(|p| self.resolve_for_report(p))
                        .collect::<Vec<_>>(),
                    self.resolve_for_report(&f.ret),
                    fails.map_tys(|t| self.resolve_for_report(t)),
                    uses,
                )
            }
            Ty::Set(kind, row) => Ty::Set(
                *kind,
                Row::from_elems(
                    row.elems()
                        .iter()
                        .filter(|e| !matches!(e, RowElem::Var(_)))
                        .cloned(),
                )
                .map_tys(|t| self.resolve_for_report(t)),
            ),
            // The capability set is not shown in the type.
            Ty::Cap(tags, _) => Ty::Cap(
                tags.iter()
                    .map(|t| t.map_args(|a| self.resolve_for_report(a)))
                    .collect(),
                Row::empty(),
            ),
            ty => ty.map_children(|child| self.resolve_for_report(child)),
        }
    }

    /// Records a `unify` failure as an error and continues. Returns `true` if unification
    /// succeeded.
    pub fn expect(&mut self, expected: &Ty, actual: &Ty) -> bool {
        self.unify(expected, actual)
            .map_err(|e| self.errors.push(e))
            .is_ok()
    }

    /// Places `actual` where `expected` is expected. A `Never` fits any type.
    pub fn coerce(&mut self, expected: &Ty, actual: &Ty) -> Result<(), TypeError> {
        if *self.shallow_resolve(actual) == Ty::Never {
            return Ok(());
        }
        self.unify(expected, actual)
    }

    /// The common type of two branches. If one side is `Never`, the other's type. An unbound type
    /// variable joined with `Never` stays unbound rather than being bound to `Never`: `Never`
    /// unifies only with `Never`, so binding it would reject the type a later branch gives it.
    ///
    /// On failure, reports `a` as the expected type and `b` as the actual type.
    ///
    /// If both are function types, the error and effect sets become fresh set variables that
    /// contain both E and both R. The common type quantifies capability sets (`[type.rules]`) if both
    /// do.
    pub fn join(&mut self, a: &Ty, b: &Ty) -> Result<Ty, TypeError> {
        let a = self.shallow_resolve(a).into_owned();
        let b = self.shallow_resolve(b).into_owned();
        match (&a, &b) {
            (Ty::Never, _) => Ok(b),
            (_, Ty::Never) => Ok(a),
            (Ty::Fn(f), Ty::Fn(g)) if f.params.len() == g.params.len() => {
                let (f, a, b) = match (f.quantifies(), g.quantifies()) {
                    // The two take one of the capabilities that the other takes.
                    (true, false) => match self.instantiate_quant(&a) {
                        Ty::Fn(f) => (f.clone(), Ty::Fn(f), b.clone()),
                        _ => unreachable!("a function type stays one"),
                    },
                    (false, true) => (f.clone(), a.clone(), self.instantiate_quant(&b)),
                    _ => (f.clone(), a.clone(), b.clone()),
                };
                let e = self.new_row_var();
                let mut uses = Row::var(self.new_row_var());
                // What quantifies the sets in the parameters is that R has them.
                for c in f.uses.caps() {
                    if matches!(c.id, crate::ty::CapId::Quant(_)) {
                        uses.insert(RowElem::Cap(c.clone()));
                    }
                }
                let joined = Ty::func_sets(f.params.clone(), f.ret.clone(), Row::var(e), uses);
                self.unify(&joined, &a)?;
                self.unify(&joined, &b).map_err(|mut e| {
                    e.expected = self.resolve_for_report(&a);
                    e
                })?;
                Ok(joined)
            }
            _ => {
                self.unify(&a, &b)?;
                Ok(a)
            }
        }
    }

    /// `ty`, a function type that quantifies capability sets, with a fresh set variable in place
    /// of each.
    fn instantiate_quant(&mut self, ty: &Ty) -> Ty {
        ty.open_quant(&mut |_, _| Row::var(self.new_row_var()))
    }

    /// Records a `join` failure as an error, taking `a` as the overall type.
    pub fn join_or_report(&mut self, a: &Ty, b: &Ty) -> Ty {
        match self.join(a, b) {
            Ok(ty) => ty,
            Err(e) => {
                self.errors.push(e);
                a.clone()
            }
        }
    }

    pub fn report(&mut self, error: TypeError) {
        self.errors.push(error);
    }

    pub fn errors(&self) -> &[TypeError] {
        &self.errors
    }

    pub fn take_errors(&mut self) -> Vec<TypeError> {
        std::mem::take(&mut self.errors)
    }

    fn unify_inner(
        &mut self,
        expected: &Ty,
        actual: &Ty,
        variance: Variance,
    ) -> Result<(), TypeErrorKind> {
        let e = self.shallow_resolve(expected);
        let a = self.shallow_resolve(actual);
        let mismatch = |e: &Ty, a: &Ty| TypeErrorKind::Mismatch {
            expected: e.clone(),
            actual: a.clone(),
        };
        match (&*e, &*a) {
            (Ty::Var(x), Ty::Var(y)) => {
                let int = self.is_int_var(*x) || self.is_int_var(*y);
                self.table.union(*x, *y);
                self.pending_unions.push((*x, *y));
                if int {
                    let root = self.table.find(*x);
                    self.int_vars.push(root);
                }
                Ok(())
            }
            (Ty::Var(v), t) | (t, Ty::Var(v)) => {
                if self.is_int_var(*v)
                    && !matches!(t, Ty::Prim(p) if p.is_integer())
                    && !matches!(t, Ty::Error)
                {
                    return Err(mismatch(&e, &a));
                }
                self.bind(*v, t)
            }
            (Ty::Error, _) | (_, Ty::Error) => Ok(()),
            (Ty::Prim(p), Ty::Prim(q)) if p == q => Ok(()),
            (Ty::Never, Ty::Never) => Ok(()),
            (Ty::Bound(i), Ty::Bound(j)) if i == j => Ok(()),
            // Capability values match only with the same effects and type arguments (spec 8.1).
            // Passing one as fewer effects (`[effect.use]`) is decided before unifying, where an
            // argument is checked (`BodyInfer::narrow_capability`).
            // The capability sets are included as for R (`[type.rules]`).
            (Ty::Cap(x, xc), Ty::Cap(y, yc))
                if x.len() == y.len()
                    && x.iter()
                        .zip(y)
                        .all(|(a, b)| a.def == b.def && a.args.len() == b.args.len()) =>
            {
                for (a, b) in x.iter().zip(y) {
                    self.unify_all(&a.args, &b.args, Variance::Inv)?;
                }
                self.buffer_rows(SetKind::Caps, xc, yc, variance);
                Ok(())
            }
            // Set type arguments of a named type. Being inside type arguments, inclusion is
            // usually both ways.
            (Ty::Set(k, x), Ty::Set(l, y)) if k == l => {
                self.buffer_rows(*k, x, y, variance);
                Ok(())
            }
            // A function placed at a quantified function type must work for any set: its sets
            // meet unknown ones (skolems). A function of a quantified type placed where one is
            // not quantified is instantiated (`[type.rules]`). In a contravariant position the
            // roles swap, and in an invariant position the quantified side is always skolemized.
            (Ty::Fn(f), Ty::Fn(g))
                if f.params.len() == g.params.len() && f.quantifies() != g.quantifies() =>
            {
                let (expected, actual) = if let Some(opened) =
                    self.cached_solving_quant(&e, &a, variance)
                {
                    opened
                } else {
                    let open = |this: &mut Self, ty: &Ty, skolem: bool| {
                        if skolem {
                            let mut skolems = Vec::new();
                            let opened = ty.open_quant(&mut |_: u32, c: &crate::ty::CapElem| {
                                let skolem = this.scopes.new_skolem(this.origin.0);
                                skolems.push(skolem);
                                Row::from_elems([RowElem::Cap(crate::ty::CapElem {
                                    id: crate::ty::CapId::Skolem(skolem),
                                    ..c.clone()
                                })])
                            });
                            this.note_skolemized(&opened, skolems);
                            opened
                        } else {
                            ty.open_quant(&mut |_: u32, _: &crate::ty::CapElem| {
                                Row::var(this.new_row_var())
                            })
                        }
                    };
                    let opened = if f.quantifies() {
                        let skolem = matches!(variance, Variance::Co | Variance::Inv);
                        (open(self, &e, skolem), Ty::clone(&a))
                    } else {
                        let skolem = matches!(variance, Variance::Contra | Variance::Inv);
                        (Ty::clone(&e), open(self, &a, skolem))
                    };
                    if self.solving {
                        self.pending_quant.push(SolvingQuant {
                            expected: Ty::clone(&e),
                            actual: Ty::clone(&a),
                            variance,
                            opened: opened.clone(),
                        });
                    }
                    opened
                };
                self.unify_inner(&expected, &actual, variance)
            }
            (Ty::Fn(f), Ty::Fn(g)) if f.params.len() == g.params.len() => {
                for (p, q) in f.params.iter().zip(&g.params) {
                    self.unify_inner(p, q, variance.flip())?;
                }
                self.unify_inner(&f.ret, &g.ret, variance)?;
                self.buffer_rows(SetKind::Errors, &f.fails, &g.fails, variance);
                self.buffer_rows(SetKind::Effects, &f.uses, &g.uses, variance);
                Ok(())
            }
            (Ty::Tuple(xs), Ty::Tuple(ys)) if xs.len() == ys.len() => {
                self.unify_all(xs, ys, variance)
            }
            // Where a type argument is used is not tracked, so both directions.
            (Ty::Named(c, xs), Ty::Named(d, ys)) if c == d && xs.len() == ys.len() => {
                self.unify_all(xs, ys, Variance::Inv)
            }
            // Values are immutable, so list and tuple elements keep the outer direction.
            (Ty::List(x), Ty::List(y)) => self.unify_inner(x, y, variance),
            _ => Err(mismatch(&e, &a)),
        }
    }

    /// Records `opened`, a function type opened with `skolems`, unless what it returns says that it
    /// has the sets (`use` alone, experimental).
    fn note_skolemized(&mut self, opened: &Ty, skolems: Vec<u32>) {
        let Ty::Fn(f) = opened else {
            return;
        };
        let mut said = false;
        f.ret.visit(&mut |t| {
            let row = match t {
                Ty::Cap(_, row) | Ty::Set(SetKind::Caps, row) => row,
                Ty::Fn(f) => &f.uses,
                _ => return,
            };
            said |= row
                .caps()
                .any(|c| matches!(c.id, crate::ty::CapId::Skolem(i) if skolems.contains(&i)));
        });
        if !said {
            self.skolemized.push(SkolemizedFn {
                skolems,
                ret: f.ret.clone(),
                fails: f.fails.clone(),
                span: self.origin.0,
            });
        }
    }

    /// The function types opened with skolems so far. Empties the list.
    pub(crate) fn take_skolemized(&mut self) -> Vec<SkolemizedFn> {
        std::mem::take(&mut self.skolemized)
    }

    /// Reuses an opening made earlier while solving for the same pair of function types and
    /// variance, comparing after following bound type variables.
    fn cached_solving_quant(&mut self, e: &Ty, a: &Ty, variance: Variance) -> Option<(Ty, Ty)> {
        if !self.solving {
            return None;
        }
        let e_res = self.resolve(e);
        let a_res = self.resolve(a);
        self.find_solving_quant(&e_res, &a_res, variance, false)
            .or_else(|| self.find_solving_quant(&e_res, &a_res, variance, true))
    }

    fn find_solving_quant(
        &mut self,
        e_res: &Ty,
        a_res: &Ty,
        variance: Variance,
        pending: bool,
    ) -> Option<(Ty, Ty)> {
        let len = if pending {
            self.pending_quant.len()
        } else {
            self.solving_quant.len()
        };
        for i in 0..len {
            let entry = if pending {
                &self.pending_quant[i]
            } else {
                &self.solving_quant[i]
            };
            if entry.variance != variance {
                continue;
            }
            let (se, sa) = (entry.expected.clone(), entry.actual.clone());
            if self.resolve(&se) == *e_res && self.resolve(&sa) == *a_res {
                let entry = if pending {
                    &self.pending_quant[i]
                } else {
                    &self.solving_quant[i]
                };
                return Some(entry.opened.clone());
            }
        }
        None
    }

    /// Collects inclusion constraints on a function type's sets. `expected` is the expected side.
    fn buffer_rows(&mut self, kind: SetKind, expected: &Row, actual: &Row, variance: Variance) {
        if expected == actual {
            return;
        }
        let (e, a) = (expected.clone(), actual.clone());
        match variance {
            Variance::Co => self.row_buffer.push((a, e, kind, false)),
            Variance::Contra => self.row_buffer.push((e, a, kind, true)),
            Variance::Inv => {
                self.row_buffer.push((a.clone(), e.clone(), kind, false));
                self.row_buffer.push((e, a, kind, true));
            }
        }
    }

    fn unify_all(&mut self, xs: &[Ty], ys: &[Ty], variance: Variance) -> Result<(), TypeErrorKind> {
        for (x, y) in xs.iter().zip(ys) {
            self.unify_inner(x, y, variance)?;
        }
        Ok(())
    }

    /// Binds the unbound type variable `v` to `ty`, rejecting an infinite type if `v` occurs in
    /// `ty`.
    fn bind(&mut self, v: TyVar, ty: &Ty) -> Result<(), TypeErrorKind> {
        if self.occurs(v, ty) {
            return Err(TypeErrorKind::InfiniteType {
                var: v,
                ty: ty.clone(),
            });
        }
        self.table.union_value(v, TyVarValue(Some(ty.clone())));
        self.pending_binds.push((v, ty.clone()));
        Ok(())
    }

    fn occurs(&mut self, v: TyVar, ty: &Ty) -> bool {
        match &*self.shallow_resolve(ty) {
            Ty::Var(w) => self.table.unioned(v, *w),
            ty => {
                let mut found = false;
                ty.for_each_child(|child| found = found || self.occurs(v, child));
                found
            }
        }
    }

    /// The unbound type variables (representatives) in the type, in order of first occurrence,
    /// without duplicates.
    pub fn free_vars(&mut self, ty: &Ty) -> Vec<TyVar> {
        let mut out = Vec::new();
        self.collect_free_vars(ty, &mut out);
        out
    }

    fn collect_free_vars(&mut self, ty: &Ty, out: &mut Vec<TyVar>) {
        match &*self.shallow_resolve(ty) {
            Ty::Var(v) => {
                if !out.contains(v) {
                    out.push(*v);
                }
            }
            ty => ty.for_each_child(|child| self.collect_free_vars(child, out)),
        }
    }

    /// Quantifies the type variables of `ty` not in `env_vars` (those occurring in the
    /// environment).
    ///
    /// The caller passes the environment's variables instead of the context tracking levels:
    /// only top-level definitions are generalized, so level-based generalization would buy
    /// nothing.
    ///
    /// Type parameters are named `A`, `B`, ... in order of occurrence, without constraints.
    pub fn generalize(&mut self, ty: &Ty, env_vars: &[TyVar]) -> Scheme {
        self.generalize_with(ty, Vec::new(), env_vars)
    }

    /// Quantifies like [`Self::generalize`], appending the quantified variables after `existing`
    /// (the type parameters written in the declaration, `Ty::Bound(i)` inside `ty`). Names are
    /// chosen not to clash with the written ones.
    ///
    /// Set variables left in the type (after [`Self::resolve`]) are also quantified, as set type
    /// parameters named `E`, `E1`, `E2`, ... for error sets and `R`, `R1`, ... for effect sets,
    /// placed after the type variables.
    pub fn generalize_with(
        &mut self,
        ty: &Ty,
        existing: Vec<TyParam>,
        env_vars: &[TyVar],
    ) -> Scheme {
        self.generalize_bounded(
            ty,
            existing,
            env_vars,
            &Default::default(),
            &Default::default(),
        )
        .0
    }

    /// Quantifies like [`Self::generalize_with`], adding an `Immediate` bound to the parameters
    /// that replace set variables in `immediate` (spec 9.5), and a `Pure` bound to those that
    /// replace set variables in `pure`. Also returns the quantified set
    /// variables and the indices of the parameters replacing them.
    pub(crate) fn generalize_bounded(
        &mut self,
        ty: &Ty,
        existing: Vec<TyParam>,
        env_vars: &[TyVar],
        immediate: &rustc_hash::FxHashSet<RowVar>,
        pure: &rustc_hash::FxHashSet<RowVar>,
    ) -> (Scheme, Indices<RowVar>, Indices<TyVar>) {
        // If an environment type variable is bound, the type variables it reaches also belong to
        // the environment.
        let mut env = Vec::new();
        for v in env_vars {
            self.collect_free_vars(&Ty::Var(*v), &mut env);
        }
        let mut map = FxHashMap::default();
        let mut params = existing;
        let mut next_name = 0;
        // Resolved first, so that a type variable reached only through a solved set variable
        // (`State[?1]` in the R of `fn nothing() { with Pass { () } }`) is quantified too
        // (`[effect.decl]`: type variables left in R are generalized).
        let ty = self.resolve(ty);
        for v in self.free_vars(&ty) {
            if !env.contains(&v) {
                map.insert(v, params.len() as u32);
                let name = loop {
                    let name = param_name(next_name);
                    next_name += 1;
                    if !params.iter().any(|p| p.name == name) {
                        break name;
                    }
                };
                params.push(TyParam::new(SmolStr::new(name)));
            }
        }
        let mut row_map = FxHashMap::default();
        let mut generalized = Vec::new();
        let mut next_name = [0, 0, 0];
        for (v, kind) in free_row_vars(&ty) {
            row_map.insert(v, params.len() as u32);
            generalized.push((v, params.len() as u32));
            let (prefix, next_name) = match kind {
                SetKind::Errors => ("E", &mut next_name[0]),
                SetKind::Effects => ("R", &mut next_name[1]),
                SetKind::Caps => ("C", &mut next_name[2]),
            };
            let name = loop {
                let name = set_param_name(prefix, *next_name);
                *next_name += 1;
                if !params.iter().any(|p| p.name == name) {
                    break name;
                }
            };
            let mut param = TyParam::set(SmolStr::new(name));
            // A Pure set is Immediate, so one bound says both.
            if pure.contains(&v) {
                param.bounds.push(SmolStr::new(crate::ty::PURE));
            } else if immediate.contains(&v) {
                param.bounds.push(SmolStr::new(crate::ty::IMMEDIATE));
            }
            params.push(param);
        }
        let mut tys: Vec<(TyVar, u32)> = map.iter().map(|(&v, &i)| (v, i)).collect();
        tys.sort_by_key(|&(_, i)| i);
        (
            Scheme::new(params, replace_vars(&ty, &map, &row_map)),
            generalized,
            tys,
        )
    }

    /// Replaces each type parameter of the scheme with a fresh type variable (a fresh set
    /// variable for set type parameters).
    pub fn instantiate(&mut self, scheme: &Scheme) -> Ty {
        self.instantiate_with_args(scheme).0
    }

    /// Instantiates like [`Self::instantiate`], also returning the type variables used as type
    /// arguments. Set type parameter positions get an unused type variable, so the list lines up
    /// with the declaration's type parameters.
    pub fn instantiate_with_args(&mut self, scheme: &Scheme) -> (Ty, Vec<Ty>) {
        let (tys, rows) = self.fresh_args(&scheme.params);
        (substitute(&scheme.ty, &tys, &rows), tys)
    }

    /// A fresh type variable and set variable per type parameter. Type parameters get an empty
    /// set; set type parameters get an unused type variable.
    pub(crate) fn fresh_args(&mut self, params: &[TyParam]) -> (Vec<Ty>, Vec<Row>) {
        let mut tys = Vec::new();
        let mut rows = Vec::new();
        for p in params {
            tys.push(self.new_var());
            rows.push(match p.kind {
                ParamKind::Type => Row::empty(),
                ParamKind::Set => Row::var(self.new_row_var()),
            });
        }
        (tys, rows)
    }
}

/// Generalized variables and the indices of the type parameters that replaced them.
pub(crate) type Indices<V> = Vec<(V, u32)>;

/// The set variables in the type and their kinds, in order of first occurrence, without
/// duplicates.
pub(crate) fn free_row_vars(ty: &Ty) -> Vec<(RowVar, SetKind)> {
    let mut out = Vec::new();
    collect_row_vars(ty, &mut out);
    out
}

/// The set variables inside the types of the elements of `row`, where [`InferCtx::resolve_row`]
/// follows them.
pub(crate) fn inner_row_vars(row: &Row) -> Vec<RowVar> {
    let mut out = Vec::new();
    for e in row.elems() {
        match e {
            RowElem::Of(ty) => collect_row_vars(ty, &mut out),
            RowElem::Tag(t) => (t.args.iter()).for_each(|a| collect_row_vars(a, &mut out)),
            RowElem::Cap(c) => (c.tag.args.iter())
                .filter(|a| !matches!(a, Ty::Set(..)))
                .for_each(|a| collect_row_vars(a, &mut out)),
            RowElem::Var(_) | RowElem::Bound(_) => {}
        }
    }
    out.into_iter().map(|(v, _)| v).collect()
}

fn collect_row_vars(ty: &Ty, out: &mut Vec<(RowVar, SetKind)>) {
    let rows: Vec<(&Row, SetKind)> = match ty {
        Ty::Fn(f) => vec![(&f.fails, SetKind::Errors), (&f.uses, SetKind::Effects)],
        Ty::Set(kind, row) => vec![(row, *kind)],
        Ty::Cap(_, caps) => vec![(caps, SetKind::Caps)],
        _ => Vec::new(),
    };
    for (row, kind) in rows {
        for v in row.vars() {
            if !out.iter().any(|(w, _)| *w == v) {
                out.push((v, kind));
            }
        }
    }
    ty.for_each_child(|child| collect_row_vars(child, out));
}

pub(crate) fn replace_vars(
    ty: &Ty,
    map: &FxHashMap<TyVar, u32>,
    rows: &FxHashMap<RowVar, u32>,
) -> Ty {
    let replace_row = |row: &Row| {
        row.flat_map(|e| match e {
            RowElem::Var(v) => match rows.get(v) {
                Some(i) => Row::from_elems([RowElem::Bound(*i)]),
                None => Row::var(*v),
            },
            RowElem::Of(t) => Row::from_elems([RowElem::Of(replace_vars(t, map, rows))]),
            RowElem::Tag(t) => Row::of_tag(t.map_args(|a| replace_vars(a, map, rows))),
            RowElem::Cap(c) => Row::from_elems([RowElem::Cap(crate::ty::CapElem {
                tag: c.tag.map_args(|a| replace_vars(a, map, rows)),
                ..c.clone()
            })]),
            e => Row::from_elems([e.clone()]),
        })
    };
    match ty {
        Ty::Var(v) => map.get(v).map_or_else(|| ty.clone(), |i| Ty::Bound(*i)),
        Ty::Set(kind, row) => Ty::Set(*kind, replace_row(row)),
        Ty::Cap(tags, caps) => Ty::Cap(
            tags.iter()
                .map(|t| t.map_args(|a| replace_vars(a, map, rows)))
                .collect(),
            replace_row(caps),
        ),
        Ty::Fn(f) => Ty::func_sets(
            f.params
                .iter()
                .map(|p| replace_vars(p, map, rows))
                .collect::<Vec<_>>(),
            replace_vars(&f.ret, map, rows),
            replace_row(&f.fails),
            replace_row(&f.uses),
        ),
        _ => ty.map_children(|child| replace_vars(child, map, rows)),
    }
}

/// A unification failure. `expected` and `actual` are the types passed to unification, with
/// bindings followed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeError {
    pub expected: Ty,
    pub actual: Ty,
    /// Boxed to keep the `Err` of a `Result` small.
    pub kind: Box<TypeErrorKind>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeErrorKind {
    /// The part that differs. Same as the `TypeError`'s `expected` and `actual` when the whole
    /// type differs.
    Mismatch { expected: Ty, actual: Ty },
    /// Binding `var` to `ty` would create an infinite type (occurs check).
    InfiniteType { var: TyVar, ty: Ty },
}
