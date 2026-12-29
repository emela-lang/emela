//! Higher-order recursive function specialization (`spec_ho`).
//!
//! When a monomorphic module calls a recursive or loop-bearing higher-order function (such as
//! `Std.Map.update`, `Std.Map.fold`, `List.fold`, `List.filter`, or a user's recursive traversal)
//! with a known pure lambda argument, this pass clones (or specializes in place when no other
//! callers remain) the callee for that lambda:
//!
//! - The function-typed parameter is replaced by fresh parameters for the lambda's free captures.
//! - Every indirect call through that parameter (or a loop-invariant loop-variable alias of it)
//!   is replaced by a freshened copy of the lambda body.
//! - Every direct self-recursive call forwards the capture parameters instead of the closure.
//! - At the call site, the lambda argument is replaced by the captured locals.
//!
//! Eliminating the closure allocation and indirect call lets subsequent `delta`, `zeta`, `iota`,
//! `fold`, and `licm` passes collapse intermediate `Some`/`None` wrappers (notably in
//! `Std.Map.update`) and optimize the resulting loop body directly.
//!
//! # Contract
//!
//! ```text
//! Rule ID: spec_ho
//! Theory: static argument / higher-order function specialization (defunctionalization by cloning)
//! Equation: f(…, λp. e, …) → f$ho(…, caps, …)
//!           where f$ho replaces indirect calls to its fn parameter with e[caps := cap_params]
//!           and redirects self-calls f(…, fn_param, …) → f$ho(…, cap_params, …)
//! Preconditions: monomorphic module; f is private, non-external, non-constant, non-suspending,
//!                unreserved, has self-recursion or an `Expr::Loop`, body <= MAX_CALLEE_NODES;
//!                parameter k is only used as the callee of non-failing, non-suspending indirect
//!                calls, as arg k of direct self-calls, or as a loop-invariant loop variable;
//!                the call argument is a pure non-suspending lambda (inline or let-bound) with
//!                body <= MAX_LAM_NODES, <= MAX_CAPTURES free locals none of which may hold a
//!                finalizer, and total specialized params <= MAX_SPEC_PARAMS.
//! Postconditions: the specialized call passes capture locals directly with no closure allocation;
//!                 every local in the module remains uniquely bound and well typed.
//! Preserves: evaluation order, effects, failures, suspension points, drop points, and evidence.
//! Deopt: leaves any ineligible call site or function untouched.
//! Budget: at most MAX_SPECIALIZATIONS specialized functions per module.
//! Measures: [`crate::opt::Stats::spec_ho`].
//! ```

use rustc_hash::{FxHashMap, FxHashSet};

use crate::ir::{
    Arm, Assert, AssertCond, Callee, ErrorDisplay, Expr, FnId, Lit, Local, Module, Pat, StrPart,
    Type, TypeId,
};
use crate::opt::reduce::{may_hold_finalizer, subst};
use crate::tail::for_each_child_mut;

/// Maximum AST nodes in a higher-order callee eligible for specialization.
const MAX_CALLEE_NODES: usize = 256;

/// Maximum AST nodes in a lambda body eligible to be specialized into a callee.
const MAX_LAM_NODES: usize = 96;

/// Maximum number of free variables a specialized lambda may capture.
const MAX_CAPTURES: usize = 6;

/// Maximum total parameters a specialized function may have.
const MAX_SPEC_PARAMS: usize = 10;

/// Maximum indirect call sites of the specialized parameter within one callee body.
const MAX_INDIRECT_SITES: usize = 4;

/// Maximum number of specialized functions created per module.
const MAX_SPECIALIZATIONS: usize = 32;

/// Runs higher-order recursive function specialization on a monomorphic module `m`.
///
/// Returns the number of call sites specialized.
pub(in crate::opt) fn run(m: &mut Module) -> u32 {
    let mut pass = Pass::new(m);
    let order = postorder_fns(pass.m);
    for caller in order {
        if pass.created >= MAX_SPECIALIZATIONS {
            break;
        }
        if pass.m.functions[caller].external.is_some() {
            continue;
        }
        let mut body = std::mem::replace(&mut pass.m.functions[caller].body, Expr::Lit(Lit::Unit));
        let mut env = FxHashMap::default();
        let mut used_lets = FxHashSet::default();
        pass.rewrite_expr(caller, &mut body, &mut env, &mut used_lets);
        pass.m.functions[caller].body = body;
    }
    pass.applied
}

struct CachedSpec {
    target_f: FnId,
    lam: LambdaBinding,
    captures: Vec<Local>,
}

struct Pass<'m> {
    m: &'m mut Module,
    reserved: FxHashSet<FnId>,
    names: FxHashSet<String>,
    /// Number of direct calls `Callee::Direct { f }` outside `f` itself.
    ext_calls: Vec<usize>,
    /// Number of `Expr::Fn { f }` references across the module.
    as_value: Vec<usize>,
    /// Functions specialized in-place (must not be re-specialized or reused again).
    specialized_in_place: FxHashSet<FnId>,
    /// Previously built specialized functions per `(orig_f, k)` for alpha-equivalent reuse.
    spec_cache: FxHashMap<(FnId, usize), Vec<CachedSpec>>,
    /// Number of specialized functions created so far (against [`MAX_SPECIALIZATIONS`]).
    created: usize,
    /// Number of call sites rewritten.
    applied: u32,
}

#[derive(Clone)]
struct LambdaBinding {
    params: Vec<Local>,
    ty: TypeId,
    body: Expr,
    suspends: bool,
    /// Original `FnId` if this binding was synthesized from `Expr::Fn { f, ty_args: [] }`.
    fn_ref: Option<FnId>,
}

/// Synthesizes a 0-capture [`LambdaBinding`] calling a monomorphic pure function `target_fn`
/// (unwrapping trivial forwarding wrappers such as `$ev` thunks straight to their target).
fn fn_to_lambda(m: &mut Module, target_fn: FnId, fn_ty: TypeId) -> Option<LambdaBinding> {
    let Type::Fn(ft) = m.ty(fn_ty).clone() else {
        return None;
    };
    if ft.fails || ft.suspends || ft.sets.is_some() {
        return None;
    }
    let expected_arity = ft.params.len() + usize::from(ft.ev);
    let (callee_f, arg_indices, orig_params) = {
        let func = &m.functions[target_fn];
        if func.fails
            || func.suspends
            || !func.set_params.is_empty()
            || func.type_params != 0
            || func.sets.is_some()
            || func.params.len() != expected_arity
            || func.ret != ft.ret
        {
            return None;
        }
        let param_tys: Vec<TypeId> = func.params.iter().map(|&p| m.locals[p].ty).collect();
        if param_tys
            .iter()
            .zip(&ft.params)
            .any(|(&got, &want)| got != want)
        {
            return None;
        }
        if ft.ev && param_tys.last().copied() != Some(TypeId::EVIDENCE) {
            return None;
        }
        // Unwrap trivial forwarding wrappers (such as `foo$ev(a, b, ev) = foo(a, b)`).
        let unwrapped = if let Expr::Call {
            callee: Callee::Direct { f: inner, ty_args },
            args,
            fails: false,
            suspends: false,
        } = &func.body
            && ty_args.is_empty()
            && *inner != target_fn
        {
            let indices: Option<Vec<usize>> = args
                .iter()
                .map(|a| match a {
                    Expr::Var(v) => func.params.iter().position(|p| p == v),
                    _ => None,
                })
                .collect();
            indices.map(|idxs| (*inner, idxs))
        } else {
            None
        };
        let orig_params = func.params.clone();
        match unwrapped {
            Some((inner, idxs)) => (inner, idxs, orig_params),
            None => (target_fn, (0..expected_arity).collect(), orig_params),
        }
    };
    let fresh_params: Vec<Local> = orig_params
        .into_iter()
        .map(|p| subst::fresh_like(m, p))
        .collect();
    let call_args: Vec<Expr> = arg_indices
        .into_iter()
        .map(|i| Expr::Var(fresh_params[i]))
        .collect();
    Some(LambdaBinding {
        params: fresh_params,
        ty: fn_ty,
        body: Expr::Call {
            callee: Callee::Direct {
                f: callee_f,
                ty_args: Vec::new(),
            },
            args: call_args,
            fails: false,
            suspends: false,
        },
        suspends: false,
        fn_ref: Some(target_fn),
    })
}

struct ParamUseInfo {
    expected_arity: usize,
    ev: bool,
    declared_params: usize,
    loop_alias_vars: FxHashSet<Local>,
}

impl<'m> Pass<'m> {
    fn new(m: &'m mut Module) -> Self {
        let reserved = reserved_fns(m);
        let names = m.functions.iter().map(|(_, f)| f.name.clone()).collect();
        let n = m.functions.len();
        let mut ext_calls = vec![0usize; n];
        let mut as_value = vec![0usize; n];
        for (owner, func) in m.functions.iter() {
            if func.external.is_none() {
                update_refs(&func.body, owner, &mut ext_calls, &mut as_value, 1);
            }
        }
        Self {
            m,
            reserved,
            names,
            ext_calls,
            as_value,
            specialized_in_place: FxHashSet::default(),
            spec_cache: FxHashMap::default(),
            created: 0,
            applied: 0,
        }
    }

    fn rewrite_expr(
        &mut self,
        caller: FnId,
        e: &mut Expr,
        env: &mut FxHashMap<Local, LambdaBinding>,
        used_lets: &mut FxHashSet<Local>,
    ) {
        if let Expr::Let { var, value, body } = e {
            let var = *var;
            self.rewrite_expr(caller, value, env, used_lets);
            let bound_lambda = match &**value {
                Expr::Lambda {
                    params,
                    ty,
                    body: lam_body,
                    suspends,
                } => Some(LambdaBinding {
                    params: params.clone(),
                    ty: *ty,
                    body: (**lam_body).clone(),
                    suspends: *suspends,
                    fn_ref: None,
                }),
                Expr::Fn {
                    f: target_fn,
                    ty_args,
                } if ty_args.is_empty() => fn_to_lambda(self.m, *target_fn, self.m.locals[var].ty),
                _ => None,
            };
            if let Some(binding) = bound_lambda {
                env.insert(var, binding);
                self.rewrite_expr(caller, body, env, used_lets);
                env.remove(&var);
                if used_lets.remove(&var) && subst::use_count(body, var) == 0 {
                    // The lambda was consumed by specialization and is now dead; its captures
                    // were verified finalizer-free, so removing the trivial binding is sound.
                    update_refs(value, caller, &mut self.ext_calls, &mut self.as_value, -1);
                    *e = std::mem::replace(body.as_mut(), Expr::Lit(Lit::Unit));
                }
                return;
            }
            self.rewrite_expr(caller, body, env, used_lets);
            return;
        }

        // Children first (bottom-up) so inner HOF calls specialize before outer ones.
        for_each_child_mut(e, &mut |child| {
            self.rewrite_expr(caller, child, env, used_lets);
        });

        self.try_specialize_call(caller, e, env, used_lets);
    }

    fn try_specialize_call(
        &mut self,
        caller: FnId,
        e: &mut Expr,
        env: &FxHashMap<Local, LambdaBinding>,
        used_lets: &mut FxHashSet<Local>,
    ) {
        let Expr::Call {
            callee: Callee::Direct { f, ty_args },
            args,
            fails: false,
            suspends: false,
        } = e
        else {
            return;
        };
        let callee_f = *f;
        if !ty_args.is_empty() || callee_f == caller {
            return;
        }
        if !self.is_eligible_fn(callee_f) {
            return;
        }
        let func_param_count = self.m.functions[callee_f].params.len();
        if args.len() != func_param_count {
            return;
        }

        // Look for an eligible function-typed parameter whose argument is a known pure lambda or
        // named monomorphic function reference (`Expr::Fn`).
        for k in 0..func_param_count {
            let (lam_binding, let_local) = match &args[k] {
                Expr::Lambda {
                    params,
                    ty,
                    body,
                    suspends,
                } => (
                    LambdaBinding {
                        params: params.clone(),
                        ty: *ty,
                        body: (**body).clone(),
                        suspends: *suspends,
                        fn_ref: None,
                    },
                    None,
                ),
                Expr::Fn {
                    f: target_fn,
                    ty_args,
                } if ty_args.is_empty() && *target_fn != callee_f => {
                    let param_ty = self.m.locals[self.m.functions[callee_f].params[k]].ty;
                    match fn_to_lambda(self.m, *target_fn, param_ty) {
                        Some(binding) => (binding, None),
                        None => continue,
                    }
                }
                Expr::Var(c) => match env.get(c) {
                    Some(binding) if binding.fn_ref != Some(callee_f) => {
                        (binding.clone(), Some(*c))
                    }
                    _ => continue,
                },
                _ => continue,
            };

            let Some(param_info) = analyze_param_uses(self.m, callee_f, k) else {
                continue;
            };
            let Some(free_captures) = check_lambda(
                self.m,
                &lam_binding,
                &param_info,
                func_param_count,
                let_local,
            ) else {
                continue;
            };

            // Deduplicate: reuse an existing specialized copy if an alpha-equivalent lambda was
            // already specialized for `(callee_f, k)`.
            if let Some(cached) = self.spec_cache.get(&(callee_f, k)).and_then(|list| {
                list.iter().find(|c| {
                    alpha_eq_lambda(self.m, &c.lam, &c.captures, &lam_binding, &free_captures)
                })
            }) {
                let spec_f = cached.target_f;
                let Expr::Call {
                    callee: Callee::Direct { f, .. },
                    args,
                    ..
                } = e
                else {
                    unreachable!()
                };
                *f = spec_f;
                if let_local.is_none() {
                    if let Some(orig_fn) = lam_binding.fn_ref {
                        self.as_value[index(orig_fn)] -= 1;
                    } else {
                        update_refs(
                            &lam_binding.body,
                            caller,
                            &mut self.ext_calls,
                            &mut self.as_value,
                            -1,
                        );
                    }
                } else if let Some(c) = let_local {
                    used_lets.insert(c);
                }
                splice_captures(args, k, &free_captures);
                self.ext_calls[index(callee_f)] -= 1;
                self.ext_calls[index(spec_f)] += 1;
                self.applied += 1;
                return;
            }

            if self.created >= MAX_SPECIALIZATIONS {
                return;
            }

            let (target_f, reused) =
                self.build_specialized(callee_f, k, &param_info, &lam_binding, &free_captures);

            // Rewrite the call site: replace arg `k` with the captured locals.
            let Expr::Call {
                callee: Callee::Direct { f, .. },
                args,
                ..
            } = e
            else {
                unreachable!()
            };
            *f = target_f;
            if let_local.is_none() {
                // Inline lambda or `Expr::Fn` removed from `caller`.
                if let Some(orig_fn) = lam_binding.fn_ref {
                    self.as_value[index(orig_fn)] -= 1;
                } else {
                    update_refs(
                        &lam_binding.body,
                        caller,
                        &mut self.ext_calls,
                        &mut self.as_value,
                        -1,
                    );
                }
            } else if let Some(c) = let_local {
                used_lets.insert(c);
            }
            if !reused {
                self.spec_cache
                    .entry((callee_f, k))
                    .or_default()
                    .push(CachedSpec {
                        target_f,
                        lam: lam_binding,
                        captures: free_captures.clone(),
                    });
            }
            splice_captures(args, k, &free_captures);
            self.created += 1;
            self.applied += 1;
            return;
        }
    }

    fn is_eligible_fn(&self, f: FnId) -> bool {
        if self.reserved.contains(&f)
            || self.specialized_in_place.contains(&f)
            || self.m.dispatch.contains_key(&f)
        {
            return false;
        }
        let func = &self.m.functions[f];
        if func.exported
            || !func.host_exports.is_empty()
            || func.external.is_some()
            || func.constant
            || func.suspends
            || !func.set_params.is_empty()
            || func.type_params != 0
            || func.sets.is_some()
        {
            return false;
        }
        node_count(&func.body) <= MAX_CALLEE_NODES
    }

    /// Creates (or specializes in place when no other callers exist) the specialized function for
    /// `(orig_f, k, lam)`. Returns `(target_f, reused_in_place)`.
    fn build_specialized(
        &mut self,
        orig_f: FnId,
        k: usize,
        param_info: &ParamUseInfo,
        lam: &LambdaBinding,
        free_captures: &[Local],
    ) -> (FnId, bool) {
        let orig = self.m.functions[orig_f].clone();
        let reuse_in_place =
            self.ext_calls[index(orig_f)] == 1 && self.as_value[index(orig_f)] == 0;
        let spec_name = unique_name(&orig.name, &mut self.names);
        let target_f = if reuse_in_place {
            orig_f
        } else {
            self.m.declare(&spec_name, false)
        };

        // Allocate fresh capture parameters and freshen the callee's own parameters and body so
        // every local in the module stays uniquely bound.
        let spec_cap_params: Vec<Local> = free_captures
            .iter()
            .map(|&cap| subst::fresh_like(self.m, cap))
            .collect();
        let mut f_map: FxHashMap<Local, Local> = FxHashMap::default();
        let mut new_params = Vec::with_capacity(orig.params.len() - 1 + spec_cap_params.len());
        let mut fresh_fn_param = None;
        for (i, &p) in orig.params.iter().enumerate() {
            if i == k {
                let fp = subst::fresh_like(self.m, p);
                f_map.insert(p, fp);
                fresh_fn_param = Some(fp);
                new_params.extend(spec_cap_params.iter().copied());
            } else {
                let fp = subst::fresh_like(self.m, p);
                f_map.insert(p, fp);
                new_params.push(fp);
            }
        }
        let fresh_fn_param = fresh_fn_param.expect("parameter index k in bounds");

        let mut spec_body = orig.body.clone();
        subst::freshen_with(self.m, &mut spec_body, &mut f_map);

        let mut fresh_loop_aliases = FxHashSet::default();
        let mut fresh_aliases = FxHashSet::default();
        fresh_aliases.insert(fresh_fn_param);
        for &v in &param_info.loop_alias_vars {
            if let Some(&fv) = f_map.get(&v) {
                fresh_loop_aliases.insert(fv);
                fresh_aliases.insert(fv);
            }
        }

        // Step 1: redirect self-recursive calls (`orig_f` -> `target_f`) and drop loop-invariant
        // alias slots from `Loop` / `Recur` BEFORE splicing `lam.body` (so any call inside
        // `lam.body` cannot be confused with `orig_f`'s own recursion).
        rewrite_self_calls_and_loops(
            &mut spec_body,
            orig_f,
            target_f,
            k,
            &spec_cap_params,
            &fresh_loop_aliases,
        );

        // Step 2: replace every indirect call through `fresh_aliases` with a freshened copy of
        // `lam.body`, mapping captures to `spec_cap_params`.
        replace_indirect_calls(
            self.m,
            &mut spec_body,
            &fresh_aliases,
            lam,
            free_captures,
            &spec_cap_params,
        );

        debug_assert_eq!(
            subst::use_count(&spec_body, fresh_fn_param),
            0,
            "specialized function still references the eliminated fn parameter"
        );
        for &v in &fresh_loop_aliases {
            debug_assert_eq!(
                subst::use_count(&spec_body, v),
                0,
                "specialized function still references an eliminated loop alias"
            );
        }

        if reuse_in_place {
            update_refs(
                &orig.body,
                orig_f,
                &mut self.ext_calls,
                &mut self.as_value,
                -1,
            );
            update_refs(
                &spec_body,
                orig_f,
                &mut self.ext_calls,
                &mut self.as_value,
                1,
            );
            let func = &mut self.m.functions[orig_f];
            func.name = spec_name;
            func.params = new_params;
            func.body = spec_body;
            self.specialized_in_place.insert(orig_f);
        } else {
            self.m.functions[target_f].origin = orig.origin;
            self.m.functions[target_f].fails = orig.fails;
            self.m.define(target_f, new_params, orig.ret, spec_body);
            self.ext_calls[index(orig_f)] -= 1;
            self.ext_calls.push(1);
            self.as_value.push(0);
            let body = self.m.functions[target_f].body.clone();
            update_refs(&body, target_f, &mut self.ext_calls, &mut self.as_value, 1);
        }

        (target_f, reuse_in_place)
    }
}

/// Replaces `args[k]` in place with `Expr::Var(cap)` for each capture in `captures`.
fn splice_captures(args: &mut Vec<Expr>, k: usize, captures: &[Local]) {
    args.splice(k..=k, captures.iter().map(|&c| Expr::Var(c)));
}

/// Picks a unique function name `format!("{base}$ho{idx}")` and registers it in `names`.
fn unique_name(base: &str, names: &mut FxHashSet<String>) -> String {
    let mut idx = 0usize;
    loop {
        let candidate = format!("{base}$ho{idx}");
        if names.insert(candidate.clone()) {
            return candidate;
        }
        idx += 1;
    }
}

/// Functions that must never be specialized or modified.
fn reserved_fns(m: &Module) -> FxHashSet<FnId> {
    let mut out = FxHashSet::default();
    if let Some(sched) = &m.scheduler {
        out.extend(sched.functions());
    }
    for d in m.error_display.values() {
        if let ErrorDisplay::Impl(f) = *d {
            out.insert(f);
        }
    }
    for f in [m.traits.eq, m.traits.compare, m.traits.show]
        .into_iter()
        .flatten()
    {
        out.insert(f);
    }
    out
}

/// Analyzes how `m.functions[f].params[k]` is used in `m.functions[f].body`.
///
/// Returns `Some(ParamUseInfo)` iff `f` contains self-recursion or an `Expr::Loop` and parameter
/// `k` is ONLY used as:
/// 1. The callee of non-failing, non-suspending indirect calls matching its arity.
/// 2. Argument `k` of direct self-recursive calls to `f` (and every self-recursive call passes it).
/// 3. Loop-invariant loop variables initialized from it (or another alias) and recurred unchanged.
fn analyze_param_uses(m: &Module, f: FnId, k: usize) -> Option<ParamUseInfo> {
    let func = &m.functions[f];
    let fn_param = *func.params.get(k)?;
    let Type::Fn(ft) = m.ty(m.locals[fn_param].ty) else {
        return None;
    };
    if ft.fails || ft.suspends || ft.sets.is_some() {
        return None;
    }
    let declared_params = ft.params.len();
    let ev = ft.ev;
    let expected_arity = declared_params + usize::from(ev);

    struct Analyzer<'a> {
        m: &'a Module,
        f: FnId,
        k: usize,
        param_count: usize,
        fn_fails: bool,
        expected_arity: usize,
        aliases: FxHashSet<Local>,
        loop_alias_vars: FxHashSet<Local>,
        current_loop_slots: FxHashSet<usize>,
        in_lambda: bool,
        indirect_calls: usize,
        self_calls: usize,
        has_loop: bool,
        valid: bool,
    }

    impl Analyzer<'_> {
        fn walk(&mut self, e: &Expr) {
            if !self.valid {
                return;
            }
            match e {
                Expr::Var(l) => {
                    if self.aliases.contains(l) {
                        self.valid = false;
                    }
                    return;
                }
                Expr::Fn { f: g, .. } => {
                    if *g == self.f {
                        self.valid = false;
                    }
                    return;
                }
                Expr::Call {
                    callee,
                    args,
                    fails,
                    suspends,
                } => match callee {
                    Callee::Indirect(callee_e) if matches!(callee_e.as_ref(), Expr::Var(v) if self.aliases.contains(v)) =>
                    {
                        if self.in_lambda
                            || *fails
                            || *suspends
                            || args.len() != self.expected_arity
                        {
                            self.valid = false;
                            return;
                        }
                        self.indirect_calls += 1;
                        for arg in args {
                            self.walk(arg);
                        }
                        return;
                    }
                    Callee::Direct { f: g, ty_args } if *g == self.f => {
                        if self.in_lambda
                            || !ty_args.is_empty()
                            || args.len() != self.param_count
                            || *fails != self.fn_fails
                            || *suspends
                        {
                            self.valid = false;
                            return;
                        }
                        if !matches!(args.get(self.k), Some(Expr::Var(v)) if self.aliases.contains(v))
                        {
                            self.valid = false;
                            return;
                        }
                        self.self_calls += 1;
                        for (i, arg) in args.iter().enumerate() {
                            if i != self.k {
                                self.walk(arg);
                            }
                        }
                        return;
                    }
                    _ => {}
                },
                Expr::Loop { vars, inits, body } => {
                    self.has_loop = true;
                    if vars.len() != inits.len() {
                        self.valid = false;
                        return;
                    }
                    let mut recurs = Vec::new();
                    own_recurs(body, &mut recurs);

                    let mut added_vars = Vec::new();
                    let mut new_slots = FxHashSet::default();
                    for (slot, (&var, init)) in vars.iter().zip(inits.iter()).enumerate() {
                        if matches!(init, Expr::Var(v) if self.aliases.contains(v)) {
                            if self.in_lambda {
                                self.valid = false;
                                return;
                            }
                            let invariant = recurs.iter().all(|r_args| {
                                r_args.len() == vars.len()
                                    && matches!(
                                        r_args.get(slot),
                                        Some(Expr::Var(a)) if *a == var || self.aliases.contains(a)
                                    )
                            });
                            if !invariant {
                                self.valid = false;
                                return;
                            }
                            added_vars.push(var);
                            new_slots.insert(slot);
                        } else {
                            self.walk(init);
                        }
                    }

                    for &v in &added_vars {
                        self.aliases.insert(v);
                        self.loop_alias_vars.insert(v);
                    }
                    let prev_slots = std::mem::replace(&mut self.current_loop_slots, new_slots);
                    self.walk(body);
                    self.current_loop_slots = prev_slots;
                    for v in added_vars {
                        self.aliases.remove(&v);
                    }
                    return;
                }
                Expr::Recur(args) => {
                    for (slot, arg) in args.iter().enumerate() {
                        if self.current_loop_slots.contains(&slot) {
                            if !matches!(arg, Expr::Var(a) if self.aliases.contains(a)) {
                                self.valid = false;
                                return;
                            }
                        } else {
                            self.walk(arg);
                        }
                    }
                    return;
                }
                Expr::Lambda { body, .. } => {
                    let prev_in_lambda = self.in_lambda;
                    let prev_slots = std::mem::take(&mut self.current_loop_slots);
                    self.in_lambda = true;
                    self.walk(body);
                    self.in_lambda = prev_in_lambda;
                    self.current_loop_slots = prev_slots;
                    return;
                }
                _ => {}
            }
            let _ = self.m;
            e.for_each_child(&mut |c| self.walk(c));
        }
    }

    let mut aliases = FxHashSet::default();
    aliases.insert(fn_param);
    let mut analyzer = Analyzer {
        m,
        f,
        k,
        param_count: func.params.len(),
        fn_fails: func.fails,
        expected_arity,
        aliases,
        loop_alias_vars: FxHashSet::default(),
        current_loop_slots: FxHashSet::default(),
        in_lambda: false,
        indirect_calls: 0,
        self_calls: 0,
        has_loop: false,
        valid: true,
    };
    analyzer.walk(&func.body);

    if !analyzer.valid
        || analyzer.indirect_calls == 0
        || analyzer.indirect_calls > MAX_INDIRECT_SITES
        || (analyzer.self_calls == 0 && !analyzer.has_loop)
    {
        return None;
    }

    Some(ParamUseInfo {
        expected_arity,
        ev,
        declared_params,
        loop_alias_vars: analyzer.loop_alias_vars,
    })
}

/// Validates a lambda argument for specialization and returns its deterministic list of free
/// captures if eligible.
fn check_lambda(
    m: &Module,
    lam: &LambdaBinding,
    param_info: &ParamUseInfo,
    func_param_count: usize,
    let_local: Option<Local>,
) -> Option<Vec<Local>> {
    if lam.suspends {
        return None;
    }
    let Type::Fn(ft) = m.ty(lam.ty) else {
        return None;
    };
    if ft.fails || ft.suspends || ft.sets.is_some() {
        return None;
    }
    if ft.ev != param_info.ev || ft.params.len() != param_info.declared_params {
        return None;
    }
    if lam.params.len() != param_info.expected_arity {
        return None;
    }
    if lam
        .params
        .iter()
        .zip(&ft.params)
        .any(|(&p, &t)| m.locals[p].ty != t)
    {
        return None;
    }
    if ft.ev
        && lam
            .params
            .last()
            .is_none_or(|&p| m.locals[p].ty != TypeId::EVIDENCE)
    {
        return None;
    }
    if node_count(&lam.body) > MAX_LAM_NODES {
        return None;
    }
    if has_forbidden_in_lambda(&lam.body) {
        return None;
    }

    let free_captures = free_locals(&lam.params, &lam.body);
    if free_captures.len() > MAX_CAPTURES {
        return None;
    }
    if let Some(c) = let_local
        && free_captures.contains(&c)
    {
        return None;
    }
    if free_captures
        .iter()
        .any(|&cap| may_hold_finalizer(m, m.locals[cap].ty))
    {
        return None;
    }
    if func_param_count - 1 + free_captures.len() > MAX_SPEC_PARAMS {
        return None;
    }

    Some(free_captures)
}

/// Whether `e` contains any construct disallowed inside a specialized lambda body.
fn has_forbidden_in_lambda(e: &Expr) -> bool {
    match e {
        Expr::Provide {
            base: None,
            bindings,
        } if bindings.is_empty() => return false,
        Expr::Fail(_)
        | Expr::Escape { .. }
        | Expr::With { .. }
        | Expr::Handler { .. }
        | Expr::Provide { .. }
        | Expr::Use { .. }
        | Expr::Fiber { .. } => return true,
        Expr::Call {
            callee: Callee::Op { .. },
            ..
        } => return true,
        Expr::Call { fails: true, .. } | Expr::Call { suspends: true, .. } => return true,
        _ => {}
    }
    let mut found = false;
    e.for_each_child(&mut |c| found |= has_forbidden_in_lambda(c));
    found
}

/// Collects the free locals of `body` (excluding `params` and binders inside `body`) in
/// deterministic pre-order.
fn free_locals(params: &[Local], body: &Expr) -> Vec<Local> {
    let mut bound: FxHashSet<Local> = params.iter().copied().collect();
    collect_bound(body, &mut bound);
    let mut seen = FxHashSet::default();
    let mut free = Vec::new();
    collect_free(body, &bound, &mut seen, &mut free);
    free
}

fn collect_bound(e: &Expr, bound: &mut FxHashSet<Local>) {
    match e {
        Expr::Let { var, .. } => {
            bound.insert(*var);
        }
        Expr::Lambda { params, .. } => bound.extend(params.iter().copied()),
        Expr::Loop { vars, .. } => bound.extend(vars.iter().copied()),
        Expr::With { binds, .. } => bound.extend(binds.iter().map(|b| b.var)),
        Expr::Match { arms, .. } | Expr::Escape { arms, .. } => {
            for arm in arms {
                collect_bound_pat(&arm.pat, bound);
            }
        }
        _ => {}
    }
    e.for_each_child(&mut |c| collect_bound(c, bound));
}

fn collect_bound_pat(p: &Pat, bound: &mut FxHashSet<Local>) {
    match p {
        Pat::Bind(l) => {
            bound.insert(*l);
        }
        Pat::Ctor { fields, .. } => fields.iter().for_each(|f| collect_bound_pat(f, bound)),
        Pat::Tuple(ps) => ps.iter().for_each(|p| collect_bound_pat(p, bound)),
        Pat::List { elems, rest } => {
            elems.iter().for_each(|p| collect_bound_pat(p, bound));
            if let Some(rest) = rest {
                collect_bound_pat(rest, bound);
            }
        }
        Pat::Wild | Pat::Lit(_) => {}
    }
}

fn collect_free(
    e: &Expr,
    bound: &FxHashSet<Local>,
    seen: &mut FxHashSet<Local>,
    out: &mut Vec<Local>,
) {
    if let Expr::Var(l) = e {
        if !bound.contains(l) && seen.insert(*l) {
            out.push(*l);
        }
        return;
    }
    e.for_each_child(&mut |c| collect_free(c, bound, seen, out));
}

/// Rewrites direct self-recursive calls `orig_f` → `target_f` (replacing arg `k` with
/// `spec_cap_params`) and drops loop-invariant alias slots from `Loop` / `Recur`.
fn rewrite_self_calls_and_loops(
    e: &mut Expr,
    orig_f: FnId,
    target_f: FnId,
    k: usize,
    spec_cap_params: &[Local],
    loop_aliases: &FxHashSet<Local>,
) {
    if let Expr::Loop { vars, inits, body } = e {
        for init in inits.iter_mut() {
            rewrite_self_calls_and_loops(init, orig_f, target_f, k, spec_cap_params, loop_aliases);
        }
        rewrite_self_calls_and_loops(body, orig_f, target_f, k, spec_cap_params, loop_aliases);
        let drop_mask: Vec<bool> = vars.iter().map(|v| loop_aliases.contains(v)).collect();
        if drop_mask.contains(&true) {
            remove_recur_args(body, &drop_mask);
            let mut keep_v = drop_mask.iter().map(|d| !d);
            vars.retain(|_| keep_v.next().unwrap_or(true));
            let mut keep_i = drop_mask.iter().map(|d| !d);
            inits.retain(|_| keep_i.next().unwrap_or(true));
        }
        return;
    }

    for_each_child_mut(e, &mut |child| {
        rewrite_self_calls_and_loops(child, orig_f, target_f, k, spec_cap_params, loop_aliases);
    });

    if let Expr::Call {
        callee: Callee::Direct { f, ty_args },
        args,
        ..
    } = e
        && *f == orig_f
        && ty_args.is_empty()
    {
        *f = target_f;
        splice_captures(args, k, spec_cap_params);
    }
}

/// Replaces indirect calls through `aliases` (bottom-up) with freshened copies of `lam.body`.
fn replace_indirect_calls(
    m: &mut Module,
    e: &mut Expr,
    aliases: &FxHashSet<Local>,
    lam: &LambdaBinding,
    free_captures: &[Local],
    spec_cap_params: &[Local],
) {
    for_each_child_mut(e, &mut |child| {
        replace_indirect_calls(m, child, aliases, lam, free_captures, spec_cap_params);
    });

    let is_target = matches!(
        e,
        Expr::Call {
            callee: Callee::Indirect(callee_e),
            fails: false,
            suspends: false,
            ..
        } if matches!(callee_e.as_ref(), Expr::Var(v) if aliases.contains(v))
    );
    if !is_target {
        return;
    }
    let Expr::Call { args, .. } = std::mem::replace(e, Expr::Lit(Lit::Unit)) else {
        unreachable!()
    };
    *e = expand_lambda_call(m, lam, free_captures, spec_cap_params, args);
}

/// Builds a fresh expansion of `lam` applied to `call_args`, substituting captures with
/// `spec_cap_params`.
fn expand_lambda_call(
    m: &mut Module,
    lam: &LambdaBinding,
    free_captures: &[Local],
    spec_cap_params: &[Local],
    call_args: Vec<Expr>,
) -> Expr {
    let mut map: FxHashMap<Local, Local> = FxHashMap::default();
    for (&cap, &spec_cap) in free_captures.iter().zip(spec_cap_params) {
        map.insert(cap, spec_cap);
    }
    let mut fresh_params = Vec::with_capacity(lam.params.len());
    for &p in &lam.params {
        let fp = subst::fresh_like(m, p);
        map.insert(p, fp);
        fresh_params.push(fp);
    }
    let mut expanded = lam.body.clone();
    subst::freshen_with(m, &mut expanded, &mut map);

    // Substitute pure single-use constructor/tuple arguments (such as `None` / `Some(v)` in
    // `Std.Map.update`) directly so `iota` collapses `match` on them immediately, and drop
    // unused trivial evidence arguments. Bind all remaining arguments left-to-right via `let`.
    let mut lets = Vec::with_capacity(fresh_params.len());
    for (fp, arg) in fresh_params.into_iter().zip(call_args) {
        if m.locals[fp].ty == TypeId::EVIDENCE
            && subst::use_count(&expanded, fp) == 0
            && is_trivial_evidence(&arg)
        {
            continue;
        }
        if !may_hold_finalizer(m, m.locals[fp].ty)
            && is_pure_ctor_or_tuple_of_atoms(m, &arg)
            && single_use_outside_loop_and_lambda(&expanded, fp)
        {
            subst::replace(&mut expanded, fp, &arg);
            continue;
        }
        lets.push((fp, arg));
    }
    for (var, value) in lets.into_iter().rev() {
        expanded = Expr::Let {
            var,
            value: Box::new(value),
            body: Box::new(expanded),
        };
    }
    expanded
}

/// Whether `e` is an effect-free evidence argument (`Var`, `Lit`, or empty `Provide`).
fn is_trivial_evidence(e: &Expr) -> bool {
    match e {
        Expr::Var(_) | Expr::Lit(_) => true,
        Expr::Provide {
            base: None,
            bindings,
        } => bindings.is_empty(),
        _ => false,
    }
}

/// Whether `e` is a constructor or tuple built purely from finalizer-free variables, scalar
/// literals, and nested constructors/tuples of the same.
fn is_pure_ctor_or_tuple_of_atoms(m: &Module, e: &Expr) -> bool {
    match e {
        Expr::Ctor { args, .. } | Expr::Tuple(args) => {
            args.iter().all(|a| is_pure_atom_or_ctor(m, a))
        }
        _ => false,
    }
}

fn is_pure_atom_or_ctor(m: &Module, e: &Expr) -> bool {
    match e {
        Expr::Var(l) => !may_hold_finalizer(m, m.locals[*l].ty),
        Expr::Lit(
            Lit::Int(_)
            | Lit::Int64(_)
            | Lit::UInt8(_)
            | Lit::UInt(_)
            | Lit::UInt64(_)
            | Lit::Float(_)
            | Lit::Bool(_)
            | Lit::Unit,
        ) => true,
        Expr::Ctor { args, .. } | Expr::Tuple(args) => {
            args.iter().all(|a| is_pure_atom_or_ctor(m, a))
        }
        _ => false,
    }
}

/// Whether `var` is read at most once in `e`, and never inside a `Loop` body or `Lambda`.
fn single_use_outside_loop_and_lambda(e: &Expr, var: Local) -> bool {
    fn walk(e: &Expr, var: Local, repeating: bool, uses: &mut usize) -> bool {
        match e {
            Expr::Var(l) if *l == var => {
                if repeating {
                    return false;
                }
                *uses += 1;
                return *uses <= 1;
            }
            Expr::Loop { inits, body, .. } => {
                for init in inits {
                    if !walk(init, var, repeating, uses) {
                        return false;
                    }
                }
                return walk(body, var, true, uses);
            }
            Expr::Lambda { body, .. } => {
                return walk(body, var, true, uses);
            }
            _ => {}
        }
        let mut ok = true;
        e.for_each_child(&mut |c| {
            if ok {
                ok = walk(c, var, repeating, uses);
            }
        });
        ok
    }
    let mut uses = 0;
    walk(e, var, false, &mut uses)
}

/// Direct `Recur` argument lists belonging to the loop whose body is `e`.
fn own_recurs<'e>(e: &'e Expr, out: &mut Vec<&'e [Expr]>) {
    match e {
        Expr::Recur(args) => out.push(args),
        Expr::Loop { .. } | Expr::Lambda { .. } => {}
        _ => e.for_each_child(&mut |c| own_recurs(c, out)),
    }
}

/// Removes the argument positions marked `true` in `drop_mask` from all `Recur`s of this loop.
fn remove_recur_args(e: &mut Expr, drop_mask: &[bool]) {
    match e {
        Expr::Recur(args) => {
            let mut keep = drop_mask.iter().map(|d| !d);
            args.retain(|_| keep.next().unwrap_or(true));
        }
        Expr::Loop { .. } | Expr::Lambda { .. } => {}
        _ => for_each_child_mut(e, &mut |c| remove_recur_args(c, drop_mask)),
    }
}

fn update_refs(
    e: &Expr,
    owner: FnId,
    ext_calls: &mut [usize],
    as_value: &mut [usize],
    delta: isize,
) {
    match e {
        Expr::Call {
            callee: Callee::Direct { f, .. },
            ..
        } if *f != owner => {
            let slot = &mut ext_calls[index(*f)];
            *slot = slot.checked_add_signed(delta).expect("ref count underflow");
        }
        Expr::Fn { f, .. } => {
            let slot = &mut as_value[index(*f)];
            *slot = slot.checked_add_signed(delta).expect("ref count underflow");
        }
        _ => {}
    }
    e.for_each_child(&mut |c| update_refs(c, owner, ext_calls, as_value, delta));
}

fn postorder_fns(m: &Module) -> Vec<FnId> {
    fn collect_direct(e: &Expr, out: &mut Vec<usize>) {
        if let Expr::Call {
            callee: Callee::Direct { f, .. },
            ..
        } = e
        {
            out.push(index(*f));
        }
        e.for_each_child(&mut |c| collect_direct(c, out));
    }

    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    let mut graph = vec![Vec::new(); ids.len()];
    for (i, &id) in ids.iter().enumerate() {
        let mut calls = Vec::new();
        collect_direct(&m.functions[id].body, &mut calls);
        calls.sort_unstable();
        calls.dedup();
        graph[i] = calls;
    }
    let mut visited = vec![false; ids.len()];
    let mut out = Vec::with_capacity(ids.len());
    let mut stack = Vec::new();
    for start in 0..ids.len() {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        // (node, next edge to visit), matching recursive DFS postorder without recursion.
        stack.push((start, 0usize));
        while let Some((v, next)) = stack.pop() {
            if next < graph[v].len() {
                stack.push((v, next + 1));
                let w = graph[v][next];
                if !visited[w] {
                    visited[w] = true;
                    stack.push((w, 0));
                }
            } else {
                out.push(ids[v]);
            }
        }
    }
    out
}

fn node_count(e: &Expr) -> usize {
    let mut count = 1;
    e.for_each_child(&mut |c| count += node_count(c));
    count
}

fn index(id: FnId) -> usize {
    u32::from(id.into_raw()) as usize
}

/// Whether two pure lambdas with their ordered free captures are structurally alpha-equivalent
/// (same parameter types, capture types, and body up to renaming bound locals and captures).
fn alpha_eq_lambda(
    m: &Module,
    a: &LambdaBinding,
    a_caps: &[Local],
    b: &LambdaBinding,
    b_caps: &[Local],
) -> bool {
    if a.ty != b.ty
        || a.suspends != b.suspends
        || a.params.len() != b.params.len()
        || a_caps.len() != b_caps.len()
    {
        return false;
    }
    let mut map = FxHashMap::default();
    let mut rhs_used = FxHashSet::default();
    for (&al, &bl) in a_caps.iter().zip(b_caps) {
        if !bind_alpha(m, al, bl, &mut map, &mut rhs_used) {
            return false;
        }
    }
    for (&al, &bl) in a.params.iter().zip(&b.params) {
        if !bind_alpha(m, al, bl, &mut map, &mut rhs_used) {
            return false;
        }
    }
    alpha_eq_expr(m, &a.body, &b.body, &mut map, &mut rhs_used)
}

fn bind_alpha(
    m: &Module,
    a: Local,
    b: Local,
    map: &mut FxHashMap<Local, Local>,
    rhs_used: &mut FxHashSet<Local>,
) -> bool {
    if m.locals[a].ty != m.locals[b].ty {
        return false;
    }
    if map.insert(a, b).is_some() || !rhs_used.insert(b) {
        return false;
    }
    true
}

fn lit_eq(a: &Lit, b: &Lit) -> bool {
    match (a, b) {
        (Lit::Float(x), Lit::Float(y)) => x.to_bits() == y.to_bits(),
        _ => a == b,
    }
}

fn alpha_eq_expr(
    m: &Module,
    a: &Expr,
    b: &Expr,
    map: &mut FxHashMap<Local, Local>,
    rhs_used: &mut FxHashSet<Local>,
) -> bool {
    match (a, b) {
        (Expr::Lit(la), Expr::Lit(lb)) => lit_eq(la, lb),
        (Expr::Var(va), Expr::Var(vb)) => map.get(va) == Some(vb),
        (Expr::Fn { f: fa, ty_args: ta }, Expr::Fn { f: fb, ty_args: tb }) => fa == fb && ta == tb,
        (
            Expr::Let {
                var: va,
                value: vala,
                body: ba,
            },
            Expr::Let {
                var: vb,
                value: valb,
                body: bb,
            },
        ) => {
            alpha_eq_expr(m, vala, valb, map, rhs_used)
                && bind_alpha(m, *va, *vb, map, rhs_used)
                && alpha_eq_expr(m, ba, bb, map, rhs_used)
        }
        (
            Expr::Call {
                callee: ca,
                args: aa,
                fails: fa,
                suspends: sa,
            },
            Expr::Call {
                callee: cb,
                args: ab,
                fails: fb,
                suspends: sb,
            },
        ) => {
            fa == fb
                && sa == sb
                && aa.len() == ab.len()
                && match (ca, cb) {
                    (
                        Callee::Direct { f: f1, ty_args: t1 },
                        Callee::Direct { f: f2, ty_args: t2 },
                    ) => f1 == f2 && t1 == t2,
                    (Callee::Indirect(e1), Callee::Indirect(e2)) => {
                        alpha_eq_expr(m, e1, e2, map, rhs_used)
                    }
                    _ => false,
                }
                && aa
                    .iter()
                    .zip(ab)
                    .all(|(x, y)| alpha_eq_expr(m, x, y, map, rhs_used))
        }
        (
            Expr::Builtin {
                op: oa,
                ty_args: ta,
                args: aa,
            },
            Expr::Builtin {
                op: ob,
                ty_args: tb,
                args: ab,
            },
        ) => {
            oa == ob
                && ta == tb
                && aa.len() == ab.len()
                && aa
                    .iter()
                    .zip(ab)
                    .all(|(x, y)| alpha_eq_expr(m, x, y, map, rhs_used))
        }
        (
            Expr::Ctor {
                ctor: ca,
                ty_args: ta,
                args: aa,
            },
            Expr::Ctor {
                ctor: cb,
                ty_args: tb,
                args: ab,
            },
        ) => {
            ca == cb
                && ta == tb
                && aa.len() == ab.len()
                && aa
                    .iter()
                    .zip(ab)
                    .all(|(x, y)| alpha_eq_expr(m, x, y, map, rhs_used))
        }
        (
            Expr::Field {
                base: ba,
                ctor: ca,
                index: ia,
            },
            Expr::Field {
                base: bb,
                ctor: cb,
                index: ib,
            },
        ) => ca == cb && ia == ib && alpha_eq_expr(m, ba, bb, map, rhs_used),
        (Expr::Tuple(aa), Expr::Tuple(ab)) => {
            aa.len() == ab.len()
                && aa
                    .iter()
                    .zip(ab)
                    .all(|(x, y)| alpha_eq_expr(m, x, y, map, rhs_used))
        }
        (
            Expr::List {
                elem: ea,
                elems: esa,
                tail: ta,
            },
            Expr::List {
                elem: eb,
                elems: esb,
                tail: tb,
            },
        ) => {
            ea == eb
                && esa.len() == esb.len()
                && esa
                    .iter()
                    .zip(esb)
                    .all(|(x, y)| alpha_eq_expr(m, x, y, map, rhs_used))
                && match (ta, tb) {
                    (None, None) => true,
                    (Some(x), Some(y)) => alpha_eq_expr(m, x, y, map, rhs_used),
                    _ => false,
                }
        }
        (
            Expr::If {
                cond: ca,
                then: ta,
                else_: ea,
            },
            Expr::If {
                cond: cb,
                then: tb,
                else_: eb,
            },
        ) => {
            alpha_eq_expr(m, ca, cb, map, rhs_used)
                && alpha_eq_expr(m, ta, tb, map, rhs_used)
                && alpha_eq_expr(m, ea, eb, map, rhs_used)
        }
        (
            Expr::Match {
                scrutinee: sa,
                arms: aa,
            },
            Expr::Match {
                scrutinee: sb,
                arms: ab,
            },
        ) => {
            alpha_eq_expr(m, sa, sb, map, rhs_used)
                && aa.len() == ab.len()
                && aa
                    .iter()
                    .zip(ab)
                    .all(|(x, y)| alpha_eq_arm(m, x, y, map, rhs_used))
        }
        (
            Expr::Binary {
                op: oa,
                ty: ta,
                lhs: la,
                rhs: ra,
            },
            Expr::Binary {
                op: ob,
                ty: tb,
                lhs: lb,
                rhs: rb,
            },
        ) => {
            oa == ob
                && ta == tb
                && alpha_eq_expr(m, la, lb, map, rhs_used)
                && alpha_eq_expr(m, ra, rb, map, rhs_used)
        }
        (
            Expr::Unary {
                op: oa,
                ty: ta,
                operand: xa,
            },
            Expr::Unary {
                op: ob,
                ty: tb,
                operand: xb,
            },
        ) => oa == ob && ta == tb && alpha_eq_expr(m, xa, xb, map, rhs_used),
        (
            Expr::Lambda {
                params: pa,
                ty: ta,
                body: ba,
                suspends: sa,
            },
            Expr::Lambda {
                params: pb,
                ty: tb,
                body: bb,
                suspends: sb,
            },
        ) => {
            ta == tb
                && sa == sb
                && pa.len() == pb.len()
                && pa
                    .iter()
                    .zip(pb)
                    .all(|(&x, &y)| bind_alpha(m, x, y, map, rhs_used))
                && alpha_eq_expr(m, ba, bb, map, rhs_used)
        }
        (Expr::Concat(pa), Expr::Concat(pb)) => {
            pa.len() == pb.len()
                && pa.iter().zip(pb).all(|(x, y)| match (x, y) {
                    (StrPart::Lit(s1), StrPart::Lit(s2)) => s1 == s2,
                    (StrPart::Value(e1, t1), StrPart::Value(e2, t2)) => {
                        t1 == t2 && alpha_eq_expr(m, e1, e2, map, rhs_used)
                    }
                    _ => false,
                })
        }
        (
            Expr::Loop {
                vars: va,
                inits: ia,
                body: ba,
            },
            Expr::Loop {
                vars: vb,
                inits: ib,
                body: bb,
            },
        ) => {
            va.len() == vb.len()
                && ia.len() == ib.len()
                && ia
                    .iter()
                    .zip(ib)
                    .all(|(x, y)| alpha_eq_expr(m, x, y, map, rhs_used))
                && va
                    .iter()
                    .zip(vb)
                    .all(|(&x, &y)| bind_alpha(m, x, y, map, rhs_used))
                && alpha_eq_expr(m, ba, bb, map, rhs_used)
        }
        (Expr::Recur(aa), Expr::Recur(ab)) => {
            aa.len() == ab.len()
                && aa
                    .iter()
                    .zip(ab)
                    .all(|(x, y)| alpha_eq_expr(m, x, y, map, rhs_used))
        }
        (
            Expr::Provide {
                base: None,
                bindings: ba,
            },
            Expr::Provide {
                base: None,
                bindings: bb,
            },
        ) => ba.is_empty() && bb.is_empty(),
        (Expr::Assert(aa), Expr::Assert(ab)) => alpha_eq_assert(m, aa, ab, map, rhs_used),
        _ => false,
    }
}

fn alpha_eq_arm(
    m: &Module,
    a: &Arm,
    b: &Arm,
    map: &mut FxHashMap<Local, Local>,
    rhs_used: &mut FxHashSet<Local>,
) -> bool {
    alpha_eq_pat(m, &a.pat, &b.pat, map, rhs_used)
        && match (&a.guard, &b.guard) {
            (None, None) => true,
            (Some(g1), Some(g2)) => alpha_eq_expr(m, g1, g2, map, rhs_used),
            _ => false,
        }
        && alpha_eq_expr(m, &a.body, &b.body, map, rhs_used)
}

fn alpha_eq_pat(
    m: &Module,
    a: &Pat,
    b: &Pat,
    map: &mut FxHashMap<Local, Local>,
    rhs_used: &mut FxHashSet<Local>,
) -> bool {
    match (a, b) {
        (Pat::Wild, Pat::Wild) => true,
        (Pat::Bind(la), Pat::Bind(lb)) => bind_alpha(m, *la, *lb, map, rhs_used),
        (Pat::Lit(la), Pat::Lit(lb)) => lit_eq(la, lb),
        (
            Pat::Ctor {
                ctor: ca,
                fields: fa,
            },
            Pat::Ctor {
                ctor: cb,
                fields: fb,
            },
        ) => {
            ca == cb
                && fa.len() == fb.len()
                && fa
                    .iter()
                    .zip(fb)
                    .all(|(x, y)| alpha_eq_pat(m, x, y, map, rhs_used))
        }
        (Pat::Tuple(pa), Pat::Tuple(pb)) => {
            pa.len() == pb.len()
                && pa
                    .iter()
                    .zip(pb)
                    .all(|(x, y)| alpha_eq_pat(m, x, y, map, rhs_used))
        }
        (
            Pat::List {
                elems: ea,
                rest: ra,
            },
            Pat::List {
                elems: eb,
                rest: rb,
            },
        ) => {
            ea.len() == eb.len()
                && ea
                    .iter()
                    .zip(eb)
                    .all(|(x, y)| alpha_eq_pat(m, x, y, map, rhs_used))
                && match (ra, rb) {
                    (None, None) => true,
                    (Some(x), Some(y)) => alpha_eq_pat(m, x, y, map, rhs_used),
                    _ => false,
                }
        }
        _ => false,
    }
}

fn alpha_eq_assert(
    m: &Module,
    a: &Assert,
    b: &Assert,
    map: &mut FxHashMap<Local, Local>,
    rhs_used: &mut FxHashSet<Local>,
) -> bool {
    if a.text != b.text || a.location != b.location {
        return false;
    }
    match (&a.cond, &b.cond) {
        (
            AssertCond::Compare {
                op: oa,
                op_ty: ota,
                ty: ta,
                lhs: la,
                rhs: ra,
            },
            AssertCond::Compare {
                op: ob,
                op_ty: otb,
                ty: tb,
                lhs: lb,
                rhs: rb,
            },
        ) => {
            oa == ob
                && ota == otb
                && ta == tb
                && alpha_eq_expr(m, la, lb, map, rhs_used)
                && alpha_eq_expr(m, ra, rb, map, rhs_used)
        }
        (
            AssertCond::Shown {
                cond: ca,
                op: oa,
                ty: ta,
                lhs: la,
                rhs: ra,
            },
            AssertCond::Shown {
                cond: cb,
                op: ob,
                ty: tb,
                lhs: lb,
                rhs: rb,
            },
        ) => {
            oa == ob
                && ta == tb
                && alpha_eq_expr(m, ca, cb, map, rhs_used)
                && alpha_eq_expr(m, la, lb, map, rhs_used)
                && alpha_eq_expr(m, ra, rb, map, rhs_used)
        }
        (AssertCond::Bool(ca), AssertCond::Bool(cb)) => alpha_eq_expr(m, ca, cb, map, rhs_used),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use emela_resolve::{
        MemoryFs, ModuleId, ModuleName, NoBuiltins, build_import_graph, collect_modules, imports,
        resolve,
    };
    use emela_types::{CheckOptions, check_program_with};
    use la_arena::ArenaMap;

    use super::*;
    use crate::build::*;
    use crate::ir::{BinOp, FnType, OpTy, dump, verify, verify_monomorphic};
    use crate::opt::Stats;
    use crate::{LowerInput, Roots, bundled_files, core_sources, lower_with};

    /// Compiles a single-file Emela program through the full monomorphic + post-mono pipeline.
    fn lower_mono(src: &str, optimize: bool) -> (Module, Stats) {
        let fs = MemoryFs::new(["src/main.emel".to_owned()]);
        let (mut modules, diagnostics) = collect_modules(&fs, Path::new("src"), false);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let entry = modules
            .iter()
            .find(|(_, m)| m.file == Path::new("src/main.emel"))
            .unwrap()
            .0;
        let mut texts: ArenaMap<ModuleId, &str> = ArenaMap::default();
        texts.insert(entry, src);
        for (name, text) in core_sources() {
            let (id, shadowed) =
                modules.add_core(ModuleName::parse(name), Path::new("<core>").join(name));
            assert_eq!(shadowed, None);
            texts.insert(id, text);
        }

        let mut trees = ArenaMap::default();
        let mut import_lists = ArenaMap::default();
        for (id, text) in texts.iter() {
            let parse = emela_syntax::parse_with(text, emela_syntax::SyntaxFeatures::new(|_| true));
            assert!(parse.diagnostics().is_empty(), "{:?}", parse.diagnostics());
            import_lists.insert(id, imports(&parse.tree()));
            trees.insert(id, parse.tree());
        }
        let (_, graph_diags) = build_import_graph(&modules, &import_lists);
        assert!(graph_diags.is_empty(), "{graph_diags:?}");
        let (program, res_diags) = resolve(&modules, &trees, &NoBuiltins);
        let res_diags: Vec<_> = res_diags
            .iter()
            .filter(|d| !d.to_string().contains("E1204"))
            .collect();
        assert!(res_diags.is_empty(), "{res_diags:?}");

        let main = program.modules[entry].items.iter().copied().find(|&def| {
            let data = &program.defs[def];
            data.name == "main" && data.kind == emela_resolve::hir::DefKind::Fn
        });
        let types = check_program_with(
            &program,
            &CheckOptions {
                main,
                ..CheckOptions::default()
            },
        );
        let diags: Vec<_> = types
            .diags
            .iter()
            .filter(|d| {
                !matches!(
                    d.kind,
                    emela_types::DiagnosticKind::UnusedTypeParam { .. }
                        | emela_types::DiagnosticKind::MainValueDiscarded { .. }
                        | emela_types::DiagnosticKind::UnreachableArm
                        | emela_types::DiagnosticKind::UnraisedError { .. }
                )
            })
            .collect();
        assert!(diags.is_empty(), "{diags:?}");

        let shown_paths = modules
            .iter()
            .filter(|(_, m)| m.file.starts_with("src"))
            .map(|(id, m)| (id, emela_resolve::shown_path(&m.file)))
            .collect();
        let input = LowerInput {
            hir: &program,
            types: &types,
            modules: &modules,
            sources: texts,
            entry: Some(entry),
            tests: Vec::new(),
            paths: Default::default(),
            shown_paths,
            bundled_files: bundled_files(),
            language: Some("c"),
        };
        let lowered = lower_with(&input, Roots::Exported, optimize).expect("lowering failed");
        verify(&lowered.module).expect("verify failed");
        verify_monomorphic(&lowered.module).expect("verify_monomorphic failed");
        (lowered.module, lowered.stats)
    }

    fn count_expr(e: &Expr, pred: &impl Fn(&Expr) -> bool) -> usize {
        let mut n = usize::from(pred(e));
        e.for_each_child(&mut |c| n += count_expr(c, pred));
        n
    }

    /// `Std.Map.update` with a capturing lambda specializes away the closure and collapses all
    /// `Some`/`None` allocations in the specialized function.
    #[test]
    fn map_update_with_capturing_lambda_eliminates_closure_and_options() {
        let src = "\
import Std.Map.{Map}

fn bump(m: Map[String, Int], key: String, delta: Int) -> Map[String, Int] {
  Map.update(m, key, |old| old match {
    Some(n) -> Some(n + delta)
    None    -> Some(delta)
  })
}

fn main() {
  m = bump(Map.empty(), \"a\", dbg(1))
  m2 = bump(m, \"a\", dbg(2))
  dbg(Map.get(m2, \"a\"))
}
";
        let (m, stats) = lower_mono(src, true);
        let ir = dump::dump(&m);
        assert!(
            stats.spec_ho >= 1,
            "expected spec_ho to fire: {stats:?}\n{ir}"
        );

        let spec_fns: Vec<_> = m
            .functions
            .iter()
            .filter(|(_, f)| f.name.starts_with("Std.Map.update") && f.name.contains("$ho"))
            .collect();
        assert_eq!(
            spec_fns.len(),
            1,
            "expected one specialized Map.update$ho function:\n{ir}"
        );
        let (_, spec) = spec_fns[0];
        let option_enum = m.option.expect("Option enum exists");

        // No indirect calls, no lambdas, and no Option constructors left in Map.update$ho.
        let indirect = count_expr(&spec.body, &|e| {
            matches!(
                e,
                Expr::Call {
                    callee: Callee::Indirect(_),
                    ..
                }
            )
        });
        let lambdas = count_expr(&spec.body, &|e| matches!(e, Expr::Lambda { .. }));
        let option_ctors = count_expr(
            &spec.body,
            &|e| matches!(e, Expr::Ctor { ctor, .. } if ctor.enum_id == option_enum),
        );
        assert_eq!(indirect, 0, "indirect call left in {}:\n{ir}", spec.name);
        assert_eq!(lambdas, 0, "lambda left in {}:\n{ir}", spec.name);
        assert_eq!(
            option_ctors, 0,
            "Some/None allocation left in {}:\n{ir}",
            spec.name
        );

        // `main` (which inlined `bump`) should construct no closure.
        let (_, main_fn) = m
            .functions
            .iter()
            .find(|(_, f)| f.name == "main")
            .expect("main present");
        let main_lambdas = count_expr(&main_fn.body, &|e| matches!(e, Expr::Lambda { .. }));
        assert_eq!(main_lambdas, 0, "closure still created in main:\n{ir}");
    }

    /// `Std.Map.update` whose callback can return either `Some` or `None` (insert/update/delete)
    /// collapses all intermediate `Option` constructors via `spec_ho` + branching `iota`.
    #[test]
    fn map_update_branching_some_or_none_eliminates_options() {
        let src = "\
import Std.Map.{Map}

fn main() {
  step = dbg(1)
  m0 = Map.from_list([(\"a\", 2), (\"b\", 1)])
  upd = |old: Option[Int]| old match {
    Some(n) -> if n > step { Some(n - step) } else { None }
    None    -> Some(step)
  }
  m1 = Map.update(m0, \"a\", upd)
  m2 = Map.update(m1, \"b\", upd)
  dbg((Map.get(m2, \"a\"), Map.get(m2, \"b\")))
}
";
        let (m, stats) = lower_mono(src, true);
        let ir = dump::dump(&m);
        assert!(
            stats.spec_ho >= 2,
            "expected both call sites rewritten: {stats:?}\n{ir}"
        );

        // Both calls share one deduplicated `Std.Map.update...$ho0` specialization.
        let spec_fns: Vec<_> = m
            .functions
            .iter()
            .filter(|(_, f)| f.name.starts_with("Std.Map.update") && f.name.contains("$ho"))
            .collect();
        assert_eq!(
            spec_fns.len(),
            1,
            "expected deduplicated Map.update$ho0:\n{ir}"
        );
        let (_, spec) = spec_fns[0];
        let option_enum = m.option.expect("Option enum exists");
        assert_eq!(
            count_expr(&spec.body, &|e| {
                matches!(e, Expr::Ctor { ctor, .. } if ctor.enum_id == option_enum)
            }),
            0,
            "Some/None left in {}:\n{ir}",
            spec.name
        );
        let (_, main_fn) = m
            .functions
            .iter()
            .find(|(_, f)| f.name == "main")
            .expect("main present");
        assert_eq!(
            count_expr(&main_fn.body, &|e| matches!(e, Expr::Lambda { .. })),
            0,
            "let-bound closure not eliminated in main:\n{ir}"
        );
    }

    /// `Std.Map.fold` with a capturing lambda specializes away the closure and indirect call.
    #[test]
    fn map_fold_with_capturing_lambda_specializes() {
        let src = "\
import Std.Map.{Map}

fn main() {
  scale = dbg(3)
  m = Map.from_list([(\"a\", 1), (\"b\", 2)])
  total = Map.fold(m, from: 0, f: |acc, _k, v| acc + v * scale)
  dbg(total)
}
";
        let (m, stats) = lower_mono(src, true);
        let ir = dump::dump(&m);
        assert!(
            stats.spec_ho >= 1,
            "expected spec_ho to fire: {stats:?}\n{ir}"
        );
        let spec_fns: Vec<_> = m
            .functions
            .iter()
            .filter(|(_, f)| f.name.starts_with("Std.Map.fold") && f.name.contains("$ho"))
            .collect();
        assert_eq!(spec_fns.len(), 1, "expected one Map.fold$ho:\n{ir}");
        assert_eq!(
            count_expr(&spec_fns[0].1.body, &|e| {
                matches!(
                    e,
                    Expr::Call {
                        callee: Callee::Indirect(_),
                        ..
                    }
                )
            }),
            0,
            "indirect call left in {}:\n{ir}",
            spec_fns[0].1.name
        );
    }

    /// `List.fold` with a capturing lambda specializes and eliminates the closure and indirect
    /// call inside the fold loop, while passing `verify` and `verify_monomorphic`.
    #[test]
    fn list_fold_with_capturing_lambda_specializes() {
        let src = "\
fn weighted_sum(xs: List[Int], weight: Int) -> Int {
  List.fold(xs, from: 0, f: |acc, x| acc + x * weight)
}

fn main() {
  xs = [dbg(1), 2, 3]
  dbg(weighted_sum(xs, dbg(5)))
}
";
        let (m, stats) = lower_mono(src, true);
        let ir = dump::dump(&m);
        assert!(
            stats.spec_ho >= 1,
            "expected spec_ho to fire: {stats:?}\n{ir}"
        );

        let spec_fns: Vec<_> = m
            .functions
            .iter()
            .filter(|(_, f)| f.name.starts_with("List.fold") && f.name.contains("$ho"))
            .collect();
        assert_eq!(
            spec_fns.len(),
            1,
            "expected one specialized List.fold$ho function:\n{ir}"
        );
        let (_, spec) = spec_fns[0];
        let indirect = count_expr(&spec.body, &|e| {
            matches!(
                e,
                Expr::Call {
                    callee: Callee::Indirect(_),
                    ..
                }
            )
        });
        assert_eq!(indirect, 0, "indirect call left in {}:\n{ir}", spec.name);

        let (_, main_fn) = m
            .functions
            .iter()
            .find(|(_, f)| f.name == "main")
            .expect("main present");
        let main_lambdas = count_expr(&main_fn.body, &|e| matches!(e, Expr::Lambda { .. }));
        assert_eq!(main_lambdas, 0, "closure left in main:\n{ir}");
    }

    /// `ArrayMapRange` (fused from `Array.from_list(List.map(List.range(0, n * n), ...))`) calling
    /// a single-caller loop function (`dot`) recognizes the call as inside a loop and inlines
    /// `dot` directly into the `ArrayMapRange` body.
    #[test]
    fn array_map_range_inlines_single_caller_loop_dot() {
        let src = "\
import Std.Array.{Array}

fn dot(a: Array[Float], b: Array[Float], row: Int, col: Int, n: Int) -> Float {
  List.fold(List.range(0, n), 0.0, |acc, k| {
    x = Array.get(a, row * n + k) |> Option.or(0.0)
    y = Array.get(b, k * n + col) |> Option.or(0.0)
    acc + x * y
  })
}

fn matmul(a: Array[Float], b: Array[Float], n: Int) -> Array[Float] {
  Array.from_list(List.map(List.range(0, n * n), |idx| {
    row = idx / n
    col = idx % n
    dot(a, b, row, col, n)
  }))
}

fn main() {
  n = dbg(2)
  a = Array.from_list([1.0, 2.0, 3.0, 4.0])
  b = Array.from_list([5.0, 6.0, 7.0, 8.0])
  dbg(Array.to_list(matmul(a, b, n)))
}
";
        let (m, stats) = lower_mono(src, true);
        let ir = dump::dump(&m);
        assert!(
            stats.map_range >= 1,
            "expected ArrayMapRange fusion: {stats:?}\n{ir}"
        );

        let dot_id = m
            .functions
            .iter()
            .find(|(_, f)| f.name == "dot")
            .map(|(id, _)| id);
        if let Some(dot_id) = dot_id {
            let remaining_calls: usize = m
                .functions
                .iter()
                .map(|(_, f)| {
                    count_expr(&f.body, &|e| {
                        matches!(
                            e,
                            Expr::Call {
                                callee: Callee::Direct { f, .. },
                                ..
                            } if *f == dot_id
                        )
                    })
                })
                .sum();
            assert_eq!(
                remaining_calls, 0,
                "expected `dot` to be inlined into ArrayMapRange:\n{ir}"
            );
        }
        // `ArrayMapRange`'s 3rd argument (`args[2]`) should directly contain the inlined `dot` loop.
        let mut found_inlined_loop_in_map_range = false;
        for (_, func) in m.functions.iter() {
            fn check_map_range(e: &Expr, found: &mut bool) {
                if let Expr::Builtin {
                    op: crate::intrinsics::Builtin::ArrayMapRange,
                    args,
                    ..
                } = e
                    && let Some(step) = args.get(2)
                    && count_expr(step, &|sub| matches!(sub, Expr::Loop { .. })) >= 1
                {
                    *found = true;
                }
                e.for_each_child(&mut |c| check_map_range(c, found));
            }
            check_map_range(&func.body, &mut found_inlined_loop_in_map_range);
        }
        assert!(
            found_inlined_loop_in_map_range,
            "expected inlined dot loop inside ArrayMapRange's step lambda:\n{ir}"
        );
    }

    /// Loop-invariant alias of `fn_param` inside an `Expr::Loop` (as loopification produces before
    /// `invariant_vars`) is properly dropped from `Loop` / `Recur` and replaced at indirect calls.
    #[test]
    fn specializes_loop_with_invariant_fn_alias_and_is_idempotent() {
        let mut m = Module::new();
        let fn_ty = m.func(FnType {
            ev: true,
            ..FnType::pure(vec![TypeId::INT], TypeId::INT)
        });
        let repeat = m.declare("repeat", false);
        let n_p = m.local("n", TypeId::INT);
        let acc_p = m.local("acc", TypeId::INT);
        let f_p = m.local("f", fn_ty);
        let n_v = m.local("n_v", TypeId::INT);
        let acc_v = m.local("acc_v", TypeId::INT);
        let f_v = m.local("f_v", fn_ty);
        let repeat_body = Expr::Loop {
            vars: vec![n_v, acc_v, f_v],
            inits: vec![var(n_p), var(acc_p), var(f_p)],
            body: Box::new(if_(
                bin(BinOp::Le, OpTy::Int, var(n_v), int(0)),
                var(acc_v),
                Expr::Recur(vec![
                    bin(BinOp::Sub, OpTy::Int, var(n_v), int(1)),
                    call_value(
                        var(f_v),
                        vec![
                            var(acc_v),
                            Expr::Provide {
                                base: None,
                                bindings: Vec::new(),
                            },
                        ],
                    ),
                    var(f_v),
                ]),
            )),
        };
        m.define(repeat, vec![n_p, acc_p, f_p], TypeId::INT, repeat_body);

        let main = m.declare("main", true);
        let step = m.local("step", TypeId::INT);
        let x = m.local("x", TypeId::INT);
        let ev = m.local("ev", TypeId::EVIDENCE);
        let lam = lambda(
            vec![x, ev],
            fn_ty,
            bin(BinOp::Add, OpTy::Int, var(x), var(step)),
        );
        let main_body = let_(step, int(3), call(repeat, vec![int(10), int(0), lam]));
        m.define(main, Vec::new(), TypeId::INT, main_body);

        verify_monomorphic(&m).unwrap();
        let n1 = run(&mut m);
        assert_eq!(n1, 1);
        verify_monomorphic(&m).unwrap();

        // Loop variable `f_v` should be dropped, leaving 2 loop variables.
        let Expr::Loop { vars, .. } = &m.functions[repeat].body else {
            panic!("expected Loop: {:?}", m.functions[repeat].body);
        };
        assert_eq!(vars.len(), 2);

        // Second run is a no-op.
        let n2 = run(&mut m);
        assert_eq!(n2, 0);
        verify_monomorphic(&m).unwrap();
    }

    /// A lambda capturing a finalizer-bearing local (`Cell[Int]`) is not specialized.
    #[test]
    fn skips_lambda_capturing_finalizer() {
        let mut m = Module::new();
        let fn_ty = m.func(FnType::pure(vec![TypeId::INT], TypeId::INT));
        let cell_ty = m.cell(TypeId::INT);

        let loopy = m.declare("loopy", false);
        let n_p = m.local("n", TypeId::INT);
        let f_p = m.local("f", fn_ty);
        let i_v = m.local("i", TypeId::INT);
        let loopy_body = Expr::Loop {
            vars: vec![i_v],
            inits: vec![var(n_p)],
            body: Box::new(if_(
                bin(BinOp::Le, OpTy::Int, var(i_v), int(0)),
                int(0),
                Expr::Recur(vec![call_value(var(f_p), vec![var(i_v)])]),
            )),
        };
        m.define(loopy, vec![n_p, f_p], TypeId::INT, loopy_body);

        let main = m.declare("main", true);
        let c = m.local("c", cell_ty);
        let x = m.local("x", TypeId::INT);
        let lam = lambda(
            vec![x],
            fn_ty,
            bin(
                BinOp::Add,
                OpTy::Int,
                var(x),
                builtin_ty(
                    crate::intrinsics::Builtin::CellGet,
                    vec![TypeId::INT],
                    vec![var(c)],
                ),
            ),
        );
        let main_body = let_(
            c,
            builtin_ty(
                crate::intrinsics::Builtin::CellNew,
                vec![TypeId::INT],
                vec![int(1)],
            ),
            call(loopy, vec![int(5), lam]),
        );
        m.define(main, Vec::new(), TypeId::INT, main_body);

        verify_monomorphic(&m).unwrap();
        assert_eq!(run(&mut m), 0);
        verify_monomorphic(&m).unwrap();
    }

    /// `postorder_fns` uses an explicit stack so a deep linear call chain cannot overflow the
    /// call stack, while still returning callees before callers in exact DFS postorder.
    #[test]
    fn postorder_fns_handles_deep_call_chain_without_stack_overflow() {
        const DEPTH: usize = 20_000;
        let mut m = Module::new();
        let ids: Vec<FnId> = (0..DEPTH)
            .map(|i| m.declare(&format!("f{i}"), false))
            .collect();
        for i in 0..DEPTH - 1 {
            let body = call(ids[i + 1], Vec::new());
            m.define(ids[i], Vec::new(), TypeId::INT, body);
        }
        m.define(ids[DEPTH - 1], Vec::new(), TypeId::INT, int(0));
        let order = postorder_fns(&m);
        assert_eq!(order.len(), DEPTH);
        let expected: Vec<FnId> = ids.into_iter().rev().collect();
        assert_eq!(order, expected);
    }
}
