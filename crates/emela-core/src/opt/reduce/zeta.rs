//! ζ reduction: substituting a let-bound value, and removing a dead trivial let.
//!
//! `let x = y in body` where `y` is a variable bound in the same lambda or a scalar literal
//! becomes `body` with every read of `x` replaced by `y`: reading a variable or a literal again
//! has no effect, so the binding bought nothing. `let x = v in body` where `x` is never read and
//! `v` is trivial is dropped: making the value is at most an allocation, and nothing reads it.
//!
//! The two rules are the glue between lowering, inlining and the fusions. Lowering binds every
//! source binding to a local and inlining binds every argument to a fresh local, so the IR arrives
//! at this pass as chains of `let` bindings around the work; removing them is what lets the later
//! passes see the shapes inside (a constructor next to its consumer, a `match` on a call the
//! source wrote) and what lets the escape analysis see that an aggregate does not leave its
//! function.
//!
//! # Contract
//!
//! ```text
//! Rule ID: zeta
//! Theory: let calculus (copy propagation) and weakening
//! Equation: let x = v in e → e[x := v]        when v is a variable or a scalar literal
//!           let x = v in e → e                when x is unused and v is trivial
//! Preconditions: for the first form, v is an `Expr::Var` or a scalar literal (an integer,
//!                `Lit::Bool`, `Lit::Unit`, `Lit::Float`). A variable's top-level
//!                type carries no finalizer (see `has_finalizer`), and the variable is bound in
//!                the same lambda as the `let` (see "Captures and closures"; a variable bound
//!                outside that lambda is a free variable of it). For the second form, x has no
//!                read in e and v is trivial (subst::is_trivial), so evaluating it neither has an
//!                effect nor can fail, suspend or diverge.
//! Postconditions: the `let` is gone. Every read of the copied variable is the variable or the
//!                 literal it was bound to; the body of a dropped binding is the whole expression.
//!                 A `let` whose value is a `Var` bound outside its lambda stays as it is. The
//!                 module stays well typed, and a second run of the pipeline changes nothing.
//! Preserves: evaluation order, effects, failures, suspension points, drop points, and the order
//!            and count of the releases of `with`. A copied variable's type is one without a
//!            finalizer, which is what keeps its last drop where it was; a dropped trivial value
//!            at most allocates, so its memory use may change (`[dyn.memory]`).
//! Deopt: a value that is not a variable or a scalar literal (a call, builtin, constructor,
//!        lambda, operator, string literal, …) is not copied; an unused binding whose value is
//!        not trivial (a division or remainder that may raise a defect, `fail`, `assert`, a call
//!        that may have an effect or fail, …) stays. A variable whose top-level type is
//!        `Handler`, `Evidence`, `Cell` or `Any` is not copied, because copying it
//!        would move its last drop and so when its finalizer runs; that site is counted in
//!        `RuleStats::deopt`. A variable bound outside the `let`'s lambda is not copied either,
//!        because its reads would become reads of a free variable; that site is counted in
//!        `RuleStats::deopt` too. A string literal is left alone: copying it would repeat its
//!        text at every read.
//! Budget: non-increasing. A copy replaces one read with one variable or literal, and the two
//!         nodes of the removed `let` (`Let` and its value) disappear, so the expression strictly
//!         shrinks; a removed dead binding shrinks it too. Debug builds assert it for the body of
//!         each function. The pass is one walk over a body, and reads a value it removes once
//!         more.
//! Measures: [`crate::opt::Stats::zeta`].
//! ```
//!
//! # Finalizer-bearing variables
//!
//! A variable read has no effect, but it is not always free to move: a value with a finalizer
//! runs that finalizer when its last reference is dropped. `let x = v in e` reads `v` once and
//! reads `x` where `e` does; through `x`, the value's last drop happens at the end of `x`'s
//! scope. Replacing every read of `x` by `v` drops it at the end of `v`'s scope instead, which
//! is a different time. Plan §3.1 preserves drop points, so a `Var` of a top-level type from the
//! finalizer set stays bound. Copying an aggregate is not inspected here: its own drop is a
//! deallocation and the elements' drops are the aggregate's, so a later restriction (or the
//! author's reading of §3.1) decides whether an aggregate whose elements carry a finalizer is a
//! copy value.
//!
//! # Captures and closures
//!
//! A `let` inside a lambda may copy a variable bound outside it: `let hi = n in e`, with `n` a
//! parameter of the enclosing function. That copy is sound, because `n` is already a free
//! variable of the lambda – the value side of the `let` reads it when the body starts – but it
//! changes what every read of `hi` costs. A read of a local of the lambda becomes a read of a
//! free variable. On the JavaScript target a free variable lives in a context object of the
//! enclosing function, so a loop that compares its index against the copied variable loads it
//! from that context on every iteration, while a local of the lambda stays in a register or on
//! the stack. The rule therefore copies `Expr::Var(w)` only when `w` is bound in the same lambda
//! as the `let`, or when neither is inside a lambda (the top level of a function).
//!
//! The effects benchmark ran 1.06x slower on JavaScript to exactly one such rewrite: the range
//! fusion writes `let hi = n` inside the lambda `State.run` receives, and ζ turned the loop bound
//! into a capture. matmul keeps the copies ζ has to remove, the argument bindings of an inlined
//! `get`, because they are in the same function as the `let`; without ζ it is 1.25x slower on
//! JavaScript, 1.63x on wasm and 1.32x on C. The C and wasm targets materialise every capture
//! into a local at closure entry, so the restriction changes their output only where it is
//! neutral.
//!
//! The restriction only refuses a rewrite. Where the rule fired before, it still fires unless
//! the value is a `Var` bound in an outer lambda, and in that case the `let` stays with its
//! original scope, evaluation order and drop points, so the soundness of the unrestrained rule
//! carries over. The dead-binding half is not restricted: it removes a binding nothing reads,
//! which cannot turn a read of a local into a read of a free variable. A refused copy is counted
//! in `RuleStats::deopt`, as a finalizer refusal is.
//!
//! # Status
//!
//! A2/PR-011 implements both rules. The rule runs only when `Rules::zeta` is set; A10/PR-019 turns
//! it on in `Rules::default`. R1 adds the capture-scoped precondition of "Captures and closures"; it
//! refuses copies only.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::ir::{Expr, Lit, Local, Module, Pat, Type, TypeId};
use crate::opt::{RuleStats, each_body};

use super::subst::{is_trivial, size};

/// Propagates copies and removes dead bindings in every function body.
///
/// See the module docs for the contract. The pass allocates no locals: a copy reuses the value's
/// variable or literal, so the passes of the same sweep see the names lowering and inlining made.
pub(in crate::opt) fn zeta(m: &mut Module) -> RuleStats {
    let mut stats = RuleStats::default();
    each_body(m, &mut |m, body| {
        let before = cfg!(debug_assertions).then(|| size(body));
        let mut walk = Walk {
            m,
            owners: &Owners::of(body),
            bound: FxHashMap::default(),
            stats: RuleStats::default(),
        };
        walk.rewrite(body, 0);
        let done = walk.stats;
        // A binding that goes takes its `let` and its value with it.
        debug_assert!(
            before.is_none_or(|before| size(body) + 2 * done.applied <= before),
            "removing bindings did not shrink the expression (a compiler bug)"
        );
        stats.applied += done.applied;
        stats.deopt += done.deopt;
    });
    stats
}

/// The lambda that binds each local of one function body.
///
/// A local is bound by one binder, and the binder is either inside some lambda of the body or at
/// its top level (a parameter of the function, or a `let`, pattern, loop or `with` binding outside
/// every lambda). The map records the nesting depth of the innermost lambda containing the binder;
/// a local that is not in the map is bound outside every lambda, which reads as depth 0.
///
/// One depth identifies one lambda: a local read at depth `d` is bound either by a binder of the
/// lambda at depth `d` (or by a `let` etc. in its body), or at a smaller depth, and two different
/// lambdas on the same path have different depths.
pub(in crate::opt) struct Owners {
    depth: FxHashMap<Local, u32>,
}

impl Owners {
    /// Collects the binder depth of every local that some lambda of `body` binds.
    pub(in crate::opt) fn of(body: &Expr) -> Owners {
        let mut depth = FxHashMap::default();
        collect_binders(body, 0, &mut depth);
        Owners { depth }
    }

    /// The depth of the lambda that binds `l`; 0 for a local bound outside every lambda.
    pub(in crate::opt) fn of_local(&self, l: Local) -> u32 {
        self.depth.get(&l).copied().unwrap_or(0)
    }
}

fn collect_binders(e: &Expr, depth: u32, owners: &mut FxHashMap<Local, u32>) {
    match e {
        Expr::Let { var, .. } => {
            owners.insert(*var, depth);
        }
        Expr::Lambda { params, .. } => {
            // The parameters are bound by the lambda, so they belong to the depth inside it.
            let inner = depth + 1;
            for &p in params {
                owners.insert(p, inner);
            }
            e.for_each_child(&mut |child| collect_binders(child, inner, owners));
            return;
        }
        Expr::Loop { vars, .. } => {
            for &v in vars {
                owners.insert(v, depth);
            }
        }
        Expr::With { binds, .. } => {
            for b in binds {
                owners.insert(b.var, depth);
            }
        }
        Expr::Match { arms, .. } | Expr::Escape { arms, .. } => {
            for arm in arms {
                collect_pat_binders(&arm.pat, depth, owners);
            }
        }
        _ => {}
    }
    e.for_each_child(&mut |child| collect_binders(child, depth, owners));
}

fn collect_pat_binders(p: &Pat, depth: u32, owners: &mut FxHashMap<Local, u32>) {
    match p {
        Pat::Bind(l) => {
            owners.insert(*l, depth);
        }
        Pat::Ctor { fields, .. } => {
            for f in fields {
                collect_pat_binders(f, depth, owners);
            }
        }
        Pat::Tuple(ps) => {
            for p in ps {
                collect_pat_binders(p, depth, owners);
            }
        }
        Pat::List { elems, rest } => {
            for p in elems {
                collect_pat_binders(p, depth, owners);
            }
            if let Some(rest) = rest {
                collect_pat_binders(rest, depth, owners);
            }
        }
        Pat::Wild | Pat::Lit(_) => {}
    }
}

/// What the walk knows of a `let` while it is in the body.
enum Bound {
    /// The binding goes, and a read of it becomes this variable or literal.
    Copy(Expr),
    /// The binding goes if nothing reads it: the reads of it so far.
    Reads(u32),
}

/// One walk over a function body, which decides every `let` and replaces every read of a copy.
///
/// Whether a `let` is a copy depends on its value only, so it is known before the walk enters the
/// body, and a read is replaced where the walk meets it. Whether a binding is dead is known after
/// the body: the walk counts the reads of it that are left, without those in the bindings that have
/// gone.
struct Walk<'a> {
    m: &'a Module,
    owners: &'a Owners,
    /// The `let`s whose body the walk is in, except those that stay whatever reads them.
    bound: FxHashMap<Local, Bound>,
    stats: RuleStats,
}

impl Walk<'_> {
    /// Rewrites `e`. If `e` is a read once the `let`s in it are decided, returns the local it reads,
    /// by the name it has before the copies around `e` replace it.
    ///
    /// That name decides whether a `let` of the value `e` is a copy: the rule looks at the value as
    /// it is inside the `let`s around it. `let x = 1 in λ. let y = x in e` keeps `y` in this run,
    /// because `x` is a free variable of the lambda; the next run finds `let y = 1`.
    ///
    /// `depth` is the number of lambdas enclosing `e` (see [`Owners`]).
    fn rewrite(&mut self, e: &mut Expr, depth: u32) -> Option<Local> {
        match e {
            Expr::Var(x) => {
                let x = *x;
                if let Some(Bound::Copy(value)) = self.bound.get(&x) {
                    *e = value.clone();
                }
                if let Some(reads) = self.reads_of(e) {
                    *reads += 1;
                }
                return Some(x);
            }
            Expr::Let { .. } => return self.rewrite_let(e, depth),
            // `()` is no table to extend (see `subst::replace`).
            Expr::Provide { base, .. } => {
                if let Some(Expr::Var(x)) = base.as_deref()
                    && let Some(Bound::Copy(Expr::Lit(Lit::Unit))) = self.bound.get(x)
                {
                    *base = None;
                }
            }
            _ => {}
        }
        let depth = depth + u32::from(matches!(e, Expr::Lambda { .. }));
        crate::tail::for_each_child_mut(e, &mut |child| {
            self.rewrite(child, depth);
        });
        None
    }

    /// [`Walk::rewrite`] of a `let`: rewrites its value and its body, and removes it if it is a copy
    /// or dead.
    fn rewrite_let(&mut self, e: &mut Expr, depth: u32) -> Option<Local> {
        let Expr::Let { var, value, body } = e else {
            unreachable!("the caller matched a `let`");
        };
        let var = *var;
        let value_read = self.rewrite(value, depth);
        let copy = self.is_copy_value(value, value_read, depth);
        if copy {
            self.bound.insert(var, Bound::Copy((**value).clone()));
        } else if is_trivial(value) {
            self.bound.insert(var, Bound::Reads(0));
        }
        let body_read = self.rewrite(body, depth);
        let bound = self.bound.remove(&var);
        if !matches!(bound, Some(Bound::Copy(_) | Bound::Reads(0))) {
            // A copy the rule had to refuse is a deopt the reader should see; a value that is simply
            // not a copy (`let point = Point(…)`) is not a candidate at all.
            self.stats.deopt += u32::from(value_read.is_some());
            return None;
        }
        // `let x = value; body` evaluated `value` and then `body`. Both rules have established that
        // what `value` did is unobservable: the expression is `body`, wherever the `let` was.
        self.forget_reads(value);
        *e = std::mem::replace(body.as_mut(), Expr::Lit(Lit::Unit));
        self.stats.applied += 1;
        if copy && body_read == Some(var) {
            value_read
        } else {
            body_read
        }
    }

    /// Whether `let x = value` may become `value` in place of every read of `x`. `read` is what
    /// [`Walk::rewrite`] returned for `value`.
    ///
    /// A scalar literal evaluation has no effect, cannot fail, cannot suspend and cannot raise a
    /// defect, so repeating one where a read of `x` was is unobservable. A variable read has the
    /// same properties, but it is not always a local read: a variable bound outside the `let`'s
    /// lambda is a free variable there, and copying it would make every read of `x` a read of that
    /// free variable instead of a read of a local (see "Captures and closures"). It may also move
    /// the value's last drop, so a variable whose type carries a finalizer is not a copy value
    /// ([`has_finalizer`]). A string literal is excluded: copying it would repeat the text at every
    /// read, and the duplication is what substitution does.
    fn is_copy_value(&self, value: &Expr, read: Option<Local>, depth: u32) -> bool {
        if let Some(v) = read {
            return !has_finalizer(self.m, self.m.locals[v].ty) && self.owners.of_local(v) == depth;
        }
        matches!(
            value,
            Expr::Lit(
                Lit::Int(_)
                    | Lit::Int64(_)
                    | Lit::UInt8(_)
                    | Lit::UInt(_)
                    | Lit::UInt64(_)
                    | Lit::Bool(_)
                    | Lit::Unit
                    | Lit::Float(_),
            )
        )
    }

    /// Takes the reads in `e`, which the walk has rewritten, out of the counts: `e` goes.
    fn forget_reads(&mut self, e: &Expr) {
        if let Some(reads) = self.reads_of(e) {
            *reads -= 1;
        }
        e.for_each_child(&mut |child| self.forget_reads(child));
    }

    /// The count of the local that `e` reads, if `e` is a read of a local whose reads are counted.
    fn reads_of(&mut self, e: &Expr) -> Option<&mut u32> {
        let Expr::Var(x) = e else {
            return None;
        };
        match self.bound.get_mut(x) {
            Some(Bound::Reads(reads)) => Some(reads),
            Some(Bound::Copy(_)) | None => None,
        }
    }
}

/// Whether a value of `ty` owns a finalizer, or an untracked representation, which the pass must
/// not move.
///
/// `Handler` owns the handler value, `Evidence` the table it points at, `Cell` its contents,
/// `Any` is not tracked by a type at all. Dropping one of
/// them runs that finalizer, so the last drop of such a value is a point the pass keeps where it
/// is (plan §3.1). The check reads the top-level type only; an aggregate's elements are not
/// inspected (see the module docs).
pub(in crate::opt) fn has_finalizer(m: &Module, ty: TypeId) -> bool {
    matches!(
        m.ty(ty),
        Type::Handler(..) | Type::Evidence | Type::Cell(_) | Type::Any
    )
}

/// Whether a value of `ty` may hold something whose release a program can observe: a handler, an
/// evidence table, a cell, a fiber scope, a value of the host, or a value whose type does not say
/// what it holds (`Any`, a type parameter of the function, and a function, which may have captured
/// one of these).
///
/// [`has_finalizer`] looks at the type itself only. A pass that takes values apart, or moves the
/// end of their scope, asks about the fields and elements too.
pub(in crate::opt) fn may_hold_finalizer(m: &Module, ty: TypeId) -> bool {
    // Whether the type is written in the definition of an enum, where a type parameter stands for
    // an argument that is looked at where the enum is applied.
    let mut open = vec![(ty, false)];
    let mut seen = FxHashSet::default();
    while let Some((ty, in_def)) = open.pop() {
        if !seen.insert((ty, in_def)) {
            continue;
        }
        match m.ty(ty) {
            Type::Int
            | Type::Int64
            | Type::UInt8
            | Type::UInt
            | Type::UInt64
            | Type::Float
            | Type::Bool
            | Type::String
            | Type::Bytes
            | Type::Unit
            | Type::Never
            | Type::Set(_) => {}
            Type::Param(_) if in_def => {}
            Type::Array(element) | Type::List(element) => open.push((*element, in_def)),
            Type::Tuple(elements) => open.extend(elements.iter().map(|&ty| (ty, in_def))),
            Type::Enum(id, args) => {
                let def = &m.enums[*id];
                if def.external {
                    return true;
                }
                open.extend(args.iter().map(|&ty| (ty, in_def)));
                let fields = def.variants.iter().flat_map(|variant| &variant.tys);
                open.extend(fields.map(|&ty| (ty, true)));
            }
            Type::Param(_)
            | Type::Fn(_)
            | Type::Handler(..)
            | Type::Evidence
            | Type::Cell(_)
            | Type::Any => return true,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{may_hold_finalizer, zeta};
    use crate::build::*;
    use crate::ir::{EnumDef, Expr, Local, Module, Type, TypeId, VariantDef};
    use crate::opt::RuleStats;

    /// Runs the pass once on `fn f(p) -> ret { body }`, and returns the body it leaves.
    fn rewritten(m: &mut Module, p: Local, ret: TypeId, body: Expr) -> (Expr, RuleStats) {
        let f = m.declare("f", false);
        m.define(f, vec![p], ret, body);
        let stats = zeta(m);
        if let Err(errors) = crate::ir::verify(m) {
            panic!("ill-typed IR: {errors:?}");
        }
        (m.functions[f].body.clone(), stats)
    }

    /// `let a = (let b = p in b); let c = a in (c, c)` is `(p, p)`: a copy of a copy, in the body
    /// and in the value of a `let`.
    #[test]
    fn a_copy_of_a_copy_is_the_first_value() {
        let mut m = Module::new();
        let [p, a, b, c] = ["p", "a", "b", "c"].map(|name| m.local(name, TypeId::INT));
        let ret = m.tuple(vec![TypeId::INT, TypeId::INT]);
        let rest = let_(c, var(a), Expr::Tuple(vec![var(c), var(c)]));
        let body = let_(a, let_(b, var(p), var(b)), rest);
        let (body, stats) = rewritten(&mut m, p, ret, body);
        assert_eq!(body, Expr::Tuple(vec![var(p), var(p)]));
        assert_eq!(stats, RuleStats::applied(3));
    }

    /// The reads in a binding that goes do not keep another binding: with `c` unread,
    /// `let a = (p, 1); let b = a; let c = λ. b in p` is `p`.
    #[test]
    fn a_binding_that_only_a_dead_binding_reads_is_dead() {
        let mut m = Module::new();
        let pair = m.tuple(vec![TypeId::INT, TypeId::INT]);
        let p = m.local("p", TypeId::INT);
        let [a, b] = ["a", "b"].map(|name| m.local(name, pair));
        let thunk = m.fn_type(Vec::new(), pair);
        let c = m.local("c", thunk);
        let value = Expr::Tuple(vec![var(p), int(1)]);
        let rest = let_(c, lambda(Vec::new(), thunk, var(b)), var(p));
        let body = let_(a, value, let_(b, var(a), rest));
        let (body, stats) = rewritten(&mut m, p, TypeId::INT, body);
        assert_eq!(body, var(p));
        assert_eq!(stats, RuleStats::applied(3));
    }

    /// The branches of a loop the unswitch has copied bind the same locals. A binding goes, and is
    /// read, in its own branch: `x` is a copy of `p` in one and a dead pair in the other, and `y` is
    /// a literal in one and is read in the other.
    #[test]
    fn branches_that_share_a_binder_are_apart() {
        let mut m = Module::new();
        let [p, x, y] = ["p", "x", "y"].map(|name| m.local(name, TypeId::INT));
        let sum = |a, b| bin(crate::ir::BinOp::Add, crate::ir::OpTy::Int, a, b);
        let of = |vx, vy| let_(x, vx, let_(y, vy, sum(var(x), var(y))));
        let left = of(var(p), int(1));
        let right = of(int(2), sum(var(p), var(p)));
        let body = if_(bool(true), left, right);
        let (body, stats) = rewritten(&mut m, p, TypeId::INT, body);
        let left = sum(var(p), int(1));
        let right = let_(y, sum(var(p), var(p)), sum(int(2), var(y)));
        assert_eq!(body, if_(bool(true), left, right));
        assert_eq!(stats, RuleStats::applied(3));
    }

    /// `let x = 1 in λ. let y = x in (y, y)`: `x` is a free variable of the lambda, so `y` is no copy
    /// of it. The run leaves `let y = 1`, which the next one propagates.
    #[test]
    fn a_free_variable_that_becomes_a_literal_is_a_copy_in_the_next_run() {
        let mut m = Module::new();
        let [p, x, y] = ["p", "x", "y"].map(|name| m.local(name, TypeId::INT));
        let pair = m.tuple(vec![TypeId::INT, TypeId::INT]);
        let thunk = m.fn_type(Vec::new(), pair);
        let pair = |e: Expr| Expr::Tuple(vec![e.clone(), e]);
        let inner = lambda(Vec::new(), thunk, let_(y, var(x), pair(var(y))));
        let (body, stats) = rewritten(&mut m, p, thunk, let_(x, int(1), inner));
        let left = lambda(Vec::new(), thunk, let_(y, int(1), pair(var(y))));
        assert_eq!(body, left);
        let deopt = 1;
        assert_eq!(stats, RuleStats { applied: 1, deopt });

        assert_eq!(zeta(&mut m), RuleStats::applied(1));
        let f = m.functions.iter().next().unwrap().1;
        assert_eq!(f.body, lambda(Vec::new(), thunk, pair(int(1))));
    }

    /// `()` passed for an evidence table is no table to extend: `let ev = () in provide(ev; )`
    /// becomes `provide(; )`, which has no base.
    #[test]
    fn a_unit_table_is_no_base_of_a_provide() {
        let mut m = Module::new();
        let p = m.local("p", TypeId::INT);
        let ev = m.local("ev", TypeId::EVIDENCE);
        let provide = |base: Option<Expr>| Expr::Provide {
            base: base.map(Box::new),
            bindings: Vec::new(),
        };
        let body = let_(ev, unit(), provide(Some(var(ev))));
        let (body, _) = rewritten(&mut m, p, TypeId::EVIDENCE, body);
        assert_eq!(body, provide(None));
    }

    /// `enum Name[P0, …] { A(fields…), B }`.
    fn enum_(m: &mut Module, name: &str, params: usize, fields: Vec<TypeId>) -> crate::ir::EnumId {
        m.add_enum(EnumDef {
            name: name.to_owned(),
            params,
            variants: vec![VariantDef::positional("A", fields), VariantDef::unit("B")],
            error: false,
            external: false,
        })
    }

    #[test]
    fn a_finalizer_is_looked_for_in_fields_elements_and_arguments() {
        let mut m = Module::new();
        let param = m.intern(Type::Param(0));
        let cell = m.intern(Type::Cell(TypeId::INT));
        let option = enum_(&mut m, "Option", 1, vec![param]);
        let holder = enum_(&mut m, "Holder", 0, vec![cell]);
        let holder = m.enum_type(holder, vec![]);

        let plain = m.enum_type(option, vec![TypeId::STRING]);
        let plain = m.list(plain);
        let plain = m.tuple(vec![plain, TypeId::INT]);
        assert!(!may_hold_finalizer(&m, plain));

        // The parameter of the enum is its argument, and the parameter of the function is unknown.
        let of_cell = m.enum_type(option, vec![cell]);
        let of_param = m.enum_type(option, vec![param]);
        let held = m.intern(Type::Array(holder));
        for ty in [of_cell, of_param, held, param] {
            assert!(may_hold_finalizer(&m, ty), "{:?}", m.ty(ty));
        }
    }

    /// `enum Rose[A] { A(A, List[Rose[(A, A)]]), B }`: the type it holds is larger at every step.
    #[test]
    fn a_recursive_type_ends_the_search() {
        let mut m = Module::new();
        let param = m.intern(Type::Param(0));
        let rose = enum_(&mut m, "Rose", 1, vec![param]);
        let pair = m.tuple(vec![param, param]);
        let next = m.enum_type(rose, vec![pair]);
        let next = m.list(next);
        m.enums[rose].variants[0] = VariantDef::positional("A", vec![param, next]);
        let of_int = m.enum_type(rose, vec![TypeId::INT]);
        assert!(!may_hold_finalizer(&m, of_int));
        let of_param = m.enum_type(rose, vec![param]);
        assert!(may_hold_finalizer(&m, of_param));
    }
}
