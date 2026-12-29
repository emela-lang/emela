//! Static resolution of handlers: a call of an operation whose handler is known at compile time is
//! a direct call of the function that implements it.
//!
//! Lowering passes the handlers in scope as a table, the evidence (`[effect.handler]`): `use E`
//! is a lookup in it, and a call of an operation is a call of a closure of the handler value. The
//! handler a `with` provides is written in the program, though, so the table that a function gets
//! at a call is mostly known there. This pass copies the function for the handlers it gets, and in
//! the copy the lookup and the closure are gone.
//!
//! # Contract
//!
//! ```text
//! Rule ID: static_handlers
//! Theory: specialisation of a function on a statically known argument (its evidence)
//! Equation: with ev = {E = H(c)}:
//!             (use[E](ev)).op(a)  →  H.op(a, c)
//!             f(a, ev)            →  f'(a, ev, c)   where f' is f with ev = {E = H(c)}
//!           H.op is the body of the operation in H as a function, whose last parameters are what
//!           the body captures (c: the state of the handler, and the table it was made with)
//! Preconditions: a monomorphic module. H is a function whose body is a handler value or a tuple of
//!                them, or a handler value written where it is bound; the operation has no type
//!                parameters of its own. f has a body and is not a const.
//! Postconditions: the call is marked as failing and suspending exactly when the operation's body
//!                 does. A copy takes no parameter that it does not read. A handler that no call
//!                 can reach is gone, and so are the functions only it refers to. A second run
//!                 changes nothing that the first could decide.
//! Preserves: evaluation order, effects, failures, suspension points, and the order and count of
//!            the releases of `with`. A handler value and a table are made without an effect, and
//!            the captured values are variables in scope, so passing them does nothing. The
//!            binding of a handler with a release stays where it was, for the release.
//! Deopt: a table or a handler that is not known (the table a function value gets when it is
//!        called, a handler chosen by a branch, a handler member) stays a lookup and a closure
//!        call. An effect whose handler is not known is left out of the known part of the table,
//!        and the copy looks it up in the table it still takes.
//! Budget: [`MAX_DEPTH`] handlers known inside one another, fewer if a copy would take more than
//!         [`MAX_LEAVES`] variables for what they captured, [`MAX_COPIES`] copies of a function and
//!         [`MAX_GROWTH`] times the nodes of the module, at least [`MIN_GROWTH`]. A call over the
//!         budget is left as it was.
//! Measures: [`crate::opt::Stats::handlers`]; a loop that calls an operation.
//! ```
//!
//! # What a copy is made for
//!
//! A copy is identified by the function and, per parameter, the shape of the known value
//! ([`Key`]): which handler provides which effect, and the shapes of what that handler captured.
//! Only the effects that the function looks up, itself or through the functions it gives the table
//! to, are in the shape ([`Needs`]), so two calls that differ in another effect share the copy. The
//! values themselves (a state, a cell) are not in the shape: the copy takes them as parameters
//! ([`leaves`]).
//!
//! A function that calls itself inside a `with` gets a longer chain of tables on every call.
//! [`MAX_DEPTH`] cuts the shape, so the copies are finitely many: beyond it the innermost table is
//! not known.
//!
//! # Position
//!
//! The pass runs once, on the monomorphic module, before the δ stage
//! ([`crate::opt::after_monomorphization`]): an effect and a call are concrete there, and δ then
//! copies a small operation into its caller, which it cannot do with a lookup.

use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use la_arena::ArenaMap;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ir::{
    Callee, EffectId, ErrorDisplay, Expr, FnId, Function, Lit, Local, Module, Pat, Type, TypeId,
    WithBind,
};
use crate::opt::reduce::subst::{for_each_binder, fresh_like, freshen_with};
use crate::tail::for_each_child_mut;

/// How many handlers may be known inside one another in the shape a copy is made for: the handler
/// of the table, the handlers of the table it captured, and so on.
const MAX_DEPTH: usize = 3;

/// The most variables a copy may take for what the handlers it is made for captured. Handlers that
/// depend on many others would otherwise give a copy a parameter for each path between them.
const MAX_LEAVES: usize = 16;

/// The most copies of one function or operation.
const MAX_COPIES: usize = 16;

/// The nodes of all copies are at most this many times the nodes of the module,
const MAX_GROWTH: usize = 2;

/// or this many, if that is more.
const MIN_GROWTH: usize = 20_000;

/// An index into [`Pass::sites`].
type SiteId = usize;

/// A place that makes a handler value: the operations, with what they capture as `params`.
struct Site {
    /// The parameters of the handler's function, or for a handler value written where it is bound
    /// its free variables.
    params: Vec<Local>,
    name: String,
    ops: Vec<Expr>,
    /// The function it is in, for [`Function::origin`].
    owner: FnId,
    effect: EffectId,
}

/// What is known about a variable: the handlers in a table, or a handler. The variables in it are
/// in scope wherever the variable is, since a binding is in scope of the bindings around it.
#[derive(Clone)]
enum Value {
    /// The known part of a table. An effect that is not in it may be in the table.
    Table(Rc<BTreeMap<EffectId, Rc<Known>>>),
    Handler(Rc<Known>),
    /// The handlers of a handler of several effects.
    Tuple(Vec<Rc<Known>>),
}

/// A handler value made at `site`.
struct Known {
    site: SiteId,
    /// Per parameter of the site, the variable that holds it and what is known about that.
    captured: Vec<(Local, Option<Value>)>,
}

/// The shape of a [`Value`]: what a copy is made for.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Table(Vec<(EffectId, KnownKey)>),
    Handler(KnownKey),
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct KnownKey {
    site: SiteId,
    captured: Vec<Option<Key>>,
}

/// What can be copied.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Source {
    Fn(FnId),
    Op(SiteId, usize),
}

/// A function or operation before the pass changed it.
struct Template {
    params: Vec<Local>,
    ret: TypeId,
    body: Expr,
    fails: bool,
    suspends: bool,
    nodes: usize,
}

/// A body to rewrite.
enum Work {
    /// A function of the input, in place.
    Original(FnId),
    /// A copy, whose body is `source`'s with `params` for its parameters.
    Copy {
        f: FnId,
        source: Source,
        params: Vec<Local>,
        known: Vec<Option<Value>>,
    },
}

/// What [`static_handlers`] did.
#[derive(Default)]
pub(crate) struct Resolved {
    /// How many calls of an operation became direct calls.
    pub calls: u32,
    /// Whether the module has functions that nothing calls any more. Their bodies are not
    /// well-formed, so the caller drops them.
    pub changed: bool,
}

/// Resolves the handlers of `m` that are known at compile time, from `roots`, and removes the
/// handlers that nothing uses.
pub(crate) fn static_handlers(m: &mut Module, roots: &[FnId]) -> Resolved {
    let mut roots = roots.to_vec();
    roots.extend(m.scheduler.iter().flat_map(crate::ir::Scheduler::functions));
    roots.extend(m.error_display.values().filter_map(|d| match d {
        ErrorDisplay::Impl(f) => Some(*f),
        ErrorDisplay::Structure => None,
    }));
    let traits = m.traits;
    roots.extend(
        [traits.eq, traits.compare, traits.show]
            .into_iter()
            .flatten(),
    );

    let makers = makers(m);
    crate::opt::each_body(m, &mut |m, body| name_parts(m, body, &makers));
    let mut pass = Pass::new(m, &makers);
    if pass.sites.is_empty() {
        return Resolved::default();
    }
    for &f in &roots {
        pass.reach(f);
    }
    while let Some(work) = pass.work.pop_front() {
        pass.rewrite(work);
    }
    let calls = pass.resolved;
    let copies: FxHashSet<FnId> = pass.copies.into_iter().collect();
    let removed = Used::keep(m, &roots, &copies, &makers);
    Resolved {
        calls,
        changed: removed || !copies.is_empty(),
    }
}

/// The functions that return a handler value, or a tuple of them, and do nothing else.
fn makers(m: &Module) -> FxHashSet<FnId> {
    m.functions
        .iter()
        .filter(|(_, f)| f.external.is_none() && !f.constant && !f.fails && !f.suspends)
        .filter(|(_, f)| match &f.body {
            Expr::Handler { .. } => true,
            Expr::Tuple(es) => es.iter().all(|e| matches!(e, Expr::Handler { .. })),
            _ => false,
        })
        .map(|(id, _)| id)
        .collect()
}

/// Gives a name to what the value of a binding is made of, where the pass has to refer to it: the
/// table a handler is made with (`h = H(provide(…))`), and what a handler value captures (`h = let
/// cell = …; State {…}`). The order of evaluation stays.
fn name_parts(m: &mut Module, e: &mut Expr, makers: &FxHashSet<FnId>) {
    for_each_child_mut(e, &mut |c| name_parts(m, c, makers));
    match e {
        Expr::With { binds, .. } => {
            let mut named = Vec::with_capacity(binds.len());
            for mut bind in binds.drain(..) {
                for (var, value) in take_parts(m, &mut bind.value, makers) {
                    named.push(WithBind::new(var, value));
                }
                named.push(bind);
            }
            *binds = named;
        }
        Expr::Let { value, .. } => {
            let parts = take_parts(m, value, makers);
            if parts.is_empty() {
                return;
            }
            let mut new = std::mem::replace(e, Expr::Lit(Lit::Unit));
            for (var, value) in parts.into_iter().rev() {
                new = Expr::Let {
                    var,
                    value: Box::new(value),
                    body: Box::new(new),
                };
            }
            *e = new;
        }
        _ => {}
    }
}

fn take_parts(m: &mut Module, value: &mut Expr, makers: &FxHashSet<FnId>) -> Vec<(Local, Expr)> {
    let mut parts = Vec::new();
    // Only the lets in front of a handler value: another value keeps its scopes.
    let mut end = &*value;
    while let Expr::Let { body, .. } = end {
        end = body;
    }
    if matches!(end, Expr::Handler { .. }) {
        while let Expr::Let { .. } = value {
            let Expr::Let {
                var,
                value: part,
                body,
            } = std::mem::replace(value, Expr::Lit(Lit::Unit))
            else {
                unreachable!()
            };
            parts.push((var, *part));
            *value = *body;
        }
    }
    if let Expr::Call {
        callee: Callee::Direct { f, .. },
        args,
        ..
    } = value
        && makers.contains(f)
        // Naming one argument moves it before the others, so the others must be variables.
        && args
            .iter()
            .all(|a| matches!(a, Expr::Var(_) | Expr::Lit(_) | Expr::Provide { .. }))
    {
        for arg in args {
            if matches!(arg, Expr::Provide { .. }) {
                let var = m.local("ev", TypeId::EVIDENCE);
                parts.push((var, std::mem::replace(arg, Expr::Var(var))));
            }
        }
    }
    parts
}

/// The effects that are looked up in a table, and whether a handler value is used, per variable:
/// by the function the variable is in, and by those it is given to.
///
/// Computed over the input. A table given to a function value adds nothing: what it looks up is
/// not known, and it gets the table itself.
#[derive(Default)]
struct Needs {
    effects: FxHashMap<Local, FxHashSet<EffectId>>,
    handlers: FxHashSet<Local>,
}

impl Needs {
    fn of(m: &Module) -> Self {
        let mut needs = Needs::default();
        // (from, to, the effects `to` has of its own): `from` is given to `to`.
        let mut flows: Vec<(Local, Local, Vec<EffectId>)> = Vec::new();
        for (_, f) in m.functions.iter() {
            needs.collect(m, &f.body, &mut Vec::new(), &mut flows);
        }
        let mut into: FxHashMap<Local, Vec<usize>> = FxHashMap::default();
        for (i, (_, to, _)) in flows.iter().enumerate() {
            into.entry(*to).or_default().push(i);
        }
        let mut work: Vec<Local> = needs.effects.keys().copied().collect();
        work.extend(needs.handlers.iter().copied());
        while let Some(to) = work.pop() {
            for &i in into.get(&to).map_or(&[][..], Vec::as_slice) {
                let (from, _, own) = &flows[i];
                let mut changed = false;
                if let Some(effects) = needs.effects.get(&to) {
                    let new: Vec<EffectId> = effects
                        .iter()
                        .copied()
                        .filter(|e| !own.contains(e))
                        .collect();
                    let known = needs.effects.entry(*from).or_default();
                    for e in new {
                        changed |= known.insert(e);
                    }
                }
                if needs.handlers.contains(&to) {
                    changed |= needs.handlers.insert(*from);
                }
                if changed {
                    work.push(*from);
                }
            }
        }
        needs
    }

    /// `loops` are the variables of the enclosing loops, innermost last.
    fn collect(
        &mut self,
        m: &Module,
        e: &Expr,
        loops: &mut Vec<Vec<Local>>,
        flows: &mut Vec<(Local, Local, Vec<EffectId>)>,
    ) {
        match e {
            Expr::Use { ctx, effect } => {
                if let Expr::Var(l) = &**ctx {
                    self.effects.entry(*l).or_default().insert(*effect);
                }
            }
            Expr::Call { callee, args, .. } => match callee {
                Callee::Op { handler, .. } => {
                    if let Expr::Var(l) = &**handler {
                        self.handlers.insert(*l);
                    }
                }
                Callee::Direct { f, .. } => {
                    for (arg, &p) in args.iter().zip(&m.functions[*f].params) {
                        flow(arg, p, flows);
                    }
                }
                Callee::Indirect(_) => {}
            },
            Expr::Let { var, value, .. } => flow(value, *var, flows),
            Expr::With { binds, .. } => {
                for b in binds {
                    flow(&b.value, b.var, flows);
                }
            }
            Expr::Loop { vars, inits, body } => {
                for (init, &v) in inits.iter().zip(vars) {
                    flow(init, v, flows);
                    self.collect(m, init, loops, flows);
                }
                loops.push(vars.clone());
                self.collect(m, body, loops, flows);
                loops.pop();
                return;
            }
            Expr::Recur(args) => {
                if let Some(vars) = loops.last() {
                    for (arg, &v) in args.iter().zip(vars) {
                        flow(arg, v, flows);
                    }
                }
            }
            _ => {}
        }
        e.for_each_child(&mut |c| self.collect(m, c, loops, flows));
    }
}

/// Adds that the value `e` is given to `to`.
fn flow(e: &Expr, to: Local, flows: &mut Vec<(Local, Local, Vec<EffectId>)>) {
    match e {
        Expr::Var(l) => flows.push((*l, to, Vec::new())),
        // A handler in the new table is used if its effect is looked up there. That is not
        // followed: the handler is known or not by itself.
        Expr::Provide {
            base: Some(base),
            bindings,
        } => {
            if let Expr::Var(l) = &**base {
                flows.push((*l, to, bindings.iter().map(|(e, _)| *e).collect()));
            }
        }
        _ => {}
    }
}

struct Pass<'m> {
    m: &'m mut Module,
    sites: Vec<Site>,
    /// The sites of the functions that return handler values, one per handler.
    makers: FxHashMap<FnId, Vec<SiteId>>,
    /// The sites of the handler values bound where they are written, by the variable. `None` for a
    /// variable bound twice, in the two branches of a loop the unswitch has copied.
    bound: FxHashMap<Local, Option<SiteId>>,
    /// The functions of the input.
    originals: ArenaMap<FnId, Rc<Template>>,
    ops: FxHashMap<(SiteId, usize), Option<Rc<Template>>>,
    needs: Needs,
    made: FxHashMap<(Source, Vec<Option<Key>>), FnId>,
    count: FxHashMap<Source, usize>,
    /// The nodes that copies may still add.
    budget: usize,
    copies: Vec<FnId>,
    names: FxHashSet<String>,
    reached: FxHashSet<FnId>,
    work: VecDeque<Work>,
    resolved: u32,
    /// For the body being rewritten: what is known about its variables, and for a copy the
    /// variable of the input that each of them is, and the reverse.
    known: FxHashMap<Local, Value>,
    input: FxHashMap<Local, Local>,
    renamed: FxHashMap<Local, Local>,
}

impl<'m> Pass<'m> {
    fn new(m: &'m mut Module, maker_fns: &FxHashSet<FnId>) -> Self {
        let mut sites = Vec::new();
        let mut makers = FxHashMap::default();
        let mut bound = FxHashMap::default();
        let mut originals = ArenaMap::default();
        let mut nodes = 0;
        for (id, f) in m.functions.iter() {
            if maker_fns.contains(&id) {
                let handlers = match &f.body {
                    Expr::Tuple(es) => es.as_slice(),
                    e => std::slice::from_ref(e),
                };
                let ids = handlers
                    .iter()
                    .map(|h| add_site(&mut sites, h, f.params.clone(), &f.name, id))
                    .collect();
                makers.insert(id, ids);
            }
            bound_sites(&f.body, id, &mut sites, &mut bound);
            if f.external.is_none() && !f.constant {
                let size = node_count(&f.body);
                nodes += size;
                originals.insert(
                    id,
                    Rc::new(Template {
                        params: f.params.clone(),
                        ret: f.ret,
                        body: f.body.clone(),
                        fails: f.fails,
                        suspends: f.suspends,
                        nodes: size,
                    }),
                );
            }
        }
        let needs = Needs::of(m);
        let names = m.functions.iter().map(|(_, f)| f.name.clone()).collect();
        Pass {
            m,
            sites,
            makers,
            bound,
            originals,
            ops: FxHashMap::default(),
            needs,
            made: FxHashMap::default(),
            count: FxHashMap::default(),
            budget: (nodes * MAX_GROWTH).max(MIN_GROWTH),
            copies: Vec::new(),
            names,
            reached: FxHashSet::default(),
            work: VecDeque::new(),
            resolved: 0,
            known: FxHashMap::default(),
            input: FxHashMap::default(),
            renamed: FxHashMap::default(),
        }
    }

    /// Puts a function of the input on the worklist, once.
    fn reach(&mut self, f: FnId) {
        if (self.originals.contains_idx(f) || self.m.functions[f].constant)
            && self.reached.insert(f)
        {
            self.work.push_back(Work::Original(f));
        }
    }

    fn rewrite(&mut self, work: Work) {
        self.known.clear();
        self.input.clear();
        self.renamed.clear();
        match work {
            Work::Original(f) => {
                let body = &mut self.m.functions[f].body;
                let mut body = std::mem::replace(body, Expr::Lit(Lit::Unit));
                self.expr(&mut body);
                self.m.functions[f].body = body;
            }
            Work::Copy {
                f,
                source,
                params,
                known,
            } => {
                let t = self.template(source).expect("a source that was copied");
                let mut map: FxHashMap<Local, Local> = t
                    .params
                    .iter()
                    .copied()
                    .zip(params.iter().copied())
                    .collect();
                for (p, value) in params.into_iter().zip(known) {
                    if let Some(value) = value {
                        self.known.insert(p, value);
                    }
                }
                let mut body = t.body.clone();
                freshen_with(self.m, &mut body, &mut map);
                self.input = map.iter().map(|(&old, &new)| (new, old)).collect();
                self.renamed = map;
                self.expr(&mut body);
                self.m.functions[f].body = body;
            }
        }
    }

    /// Rewrites `e`. A binding is visited before what is in its scope.
    fn expr(&mut self, e: &mut Expr) {
        match e {
            Expr::Let { var, value, body } => {
                self.expr(value);
                self.bind(*var, value);
                self.expr(body);
            }
            Expr::With { binds, body } => {
                for b in binds {
                    self.expr(&mut b.value);
                    self.bind(b.var, &b.value);
                    if let Some(r) = &mut b.release {
                        self.expr(&mut r.body);
                    }
                }
                self.expr(body);
            }
            Expr::Loop { vars, inits, body } => {
                inits.iter_mut().for_each(|i| self.expr(i));
                for (i, &v) in vars.iter().enumerate() {
                    // The same table on every turn.
                    let value = self.value(&inits[i]).filter(|_| recurs_with(body, i, v));
                    self.set_known(v, value);
                }
                self.expr(body);
            }
            Expr::Call { .. } => {
                for_each_child_mut(e, &mut |c| self.expr(c));
                self.call(e);
            }
            Expr::Fn { f, .. } => self.reach(*f),
            _ => for_each_child_mut(e, &mut |c| self.expr(c)),
        }
    }

    fn bind(&mut self, var: Local, value: &Expr) {
        let known = match value {
            Expr::Handler { .. } => {
                let input = self.input.get(&var).copied().unwrap_or(var);
                self.bound.get(&input).copied().flatten().map(|site| {
                    let captured = self.sites[site]
                        .params
                        .iter()
                        .map(|p| {
                            let here = self.renamed.get(p).copied().unwrap_or(*p);
                            (here, self.known.get(&here).cloned())
                        })
                        .collect();
                    Value::Handler(Rc::new(Known { site, captured }))
                })
            }
            value => self.value(value),
        };
        self.set_known(var, known);
    }

    /// The two branches of a loop the unswitch has copied bind the same variables, so what was
    /// known in the first one goes.
    fn set_known(&mut self, var: Local, value: Option<Value>) {
        match value {
            Some(value) => self.known.insert(var, value),
            None => self.known.remove(&var),
        };
    }

    /// What is known about the value of `e`, which is not evaluated: a table or a handler that is
    /// made of variables.
    fn value(&self, e: &Expr) -> Option<Value> {
        match e {
            Expr::Var(l) => self.known.get(l).cloned(),
            Expr::Use { ctx, effect } => match self.value(ctx)? {
                Value::Table(t) => t.get(effect).cloned().map(Value::Handler),
                _ => None,
            },
            Expr::Provide { base, bindings } => {
                let mut table = match base.as_ref().and_then(|b| self.value(b)) {
                    Some(Value::Table(t)) => (*t).clone(),
                    _ => BTreeMap::new(),
                };
                for (effect, h) in bindings {
                    match self.value(h) {
                        Some(Value::Handler(k)) => table.insert(*effect, k),
                        // The binding hides the one of the base.
                        _ => table.remove(effect),
                    };
                }
                Some(Value::Table(Rc::new(table)))
            }
            Expr::Call {
                callee: Callee::Direct { f, .. },
                args,
                ..
            } => {
                let sites = self.makers.get(f)?;
                let captured: Vec<Local> = args
                    .iter()
                    .map(|a| match a {
                        Expr::Var(l) => Some(*l),
                        _ => None,
                    })
                    .collect::<Option<_>>()?;
                let mut handlers: Vec<Rc<Known>> = sites
                    .iter()
                    .map(|&site| {
                        let captured = captured
                            .iter()
                            .map(|l| (*l, self.known.get(l).cloned()))
                            .collect();
                        Rc::new(Known { site, captured })
                    })
                    .collect();
                if matches!(self.m.ty(self.m.functions[*f].ret), Type::Tuple(_)) {
                    Some(Value::Tuple(handlers))
                } else {
                    handlers.pop().map(Value::Handler)
                }
            }
            // The handler of one effect, taken from the tuple of a handler of several.
            Expr::Match { scrutinee, arms } => {
                let index = projection(arms)?;
                match self.value(scrutinee)? {
                    Value::Tuple(hs) => hs.get(index).cloned().map(Value::Handler),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn call(&mut self, e: &mut Expr) {
        let Expr::Call {
            callee,
            args,
            fails,
            suspends,
        } = e
        else {
            return;
        };
        let (source, captured) = match callee {
            Callee::Op {
                handler,
                effect,
                op,
                ty_args,
            } if ty_args.is_empty() => {
                let Some(Value::Handler(h)) = self.value(handler) else {
                    return;
                };
                debug_assert_eq!(self.sites[h.site].effect, self.m.handler_effect(*effect));
                (Source::Op(h.site, *op), h.captured.clone())
            }
            Callee::Direct { f, .. } => (Source::Fn(*f), Vec::new()),
            Callee::Op { .. } | Callee::Indirect(_) => return,
        };
        // A function that makes a handler value is not copied: the value is for the places where
        // the handler is not known.
        if let Source::Fn(f) = source
            && (self.makers.contains_key(&f) || !self.originals.contains_idx(f))
        {
            self.reach(f);
            return;
        }
        let Some(t) = self.template(source) else {
            return;
        };
        let mut known: Vec<Option<Value>> = args.iter().map(|a| self.value(a)).collect();
        known.extend(captured.iter().map(|(_, v)| v.clone()));
        if known.len() != t.params.len() {
            return;
        }
        let mut values: Vec<Option<Value>>;
        let mut more: Vec<Local>;
        let mut depth = MAX_DEPTH;
        loop {
            values = (known.iter().zip(&t.params))
                .map(|(v, &p)| v.as_ref().and_then(|v| self.narrow(v, p, depth)))
                .collect();
            more = Vec::new();
            values.iter().flatten().for_each(|v| leaves(v, &mut more));
            // At depth 0 nothing is known.
            if more.len() <= MAX_LEAVES {
                break;
            }
            depth -= 1;
        }
        if let Source::Fn(f) = source
            && values.iter().all(Option::is_none)
        {
            self.reach(f);
            return;
        }
        let Some(f) = self.copy(source, &t, &values) else {
            if let Source::Fn(f) = source {
                self.reach(f);
            }
            return;
        };
        if let Source::Op(..) = source {
            self.resolved += 1;
        }
        args.extend(captured.iter().map(|(l, _)| Expr::Var(*l)));
        args.extend(more.into_iter().map(Expr::Var));
        *callee = Callee::Direct {
            f,
            ty_args: Vec::new(),
        };
        *fails = t.fails;
        *suspends = t.suspends;
    }

    /// The part of `value` that the variable `p` of the input needs, with at most `depth` handlers
    /// inside one another. `None` if there is none.
    fn narrow(&self, value: &Value, p: Local, depth: usize) -> Option<Value> {
        if depth == 0 {
            return None;
        }
        let handler = |k: &Known| {
            let params = &self.sites[k.site].params;
            let captured = k
                .captured
                .iter()
                .zip(params)
                .map(|((l, v), p)| {
                    let v = v.as_ref().and_then(|v| self.narrow(v, *p, depth - 1));
                    (*l, v)
                })
                .collect();
            Rc::new(Known {
                site: k.site,
                captured,
            })
        };
        match value {
            Value::Table(t) => {
                let needed = self.needs.effects.get(&p)?;
                let table: BTreeMap<_, _> = t
                    .iter()
                    .filter(|(e, _)| needed.contains(e))
                    .map(|(&e, k)| (e, handler(k)))
                    .collect();
                (!table.is_empty()).then(|| Value::Table(Rc::new(table)))
            }
            Value::Handler(k) => {
                (self.needs.handlers.contains(&p)).then(|| Value::Handler(handler(k)))
            }
            Value::Tuple(_) => None,
        }
    }

    /// The copy of `source` for `values`, made on first use. `None` over the budget.
    fn copy(&mut self, source: Source, t: &Template, values: &[Option<Value>]) -> Option<FnId> {
        let key: Vec<Option<Key>> = values.iter().map(|v| v.as_ref().and_then(key)).collect();
        if let Some(&f) = self.made.get(&(source, key.clone())) {
            return Some(f);
        }
        let count = self.count.entry(source).or_default();
        if *count >= MAX_COPIES || self.budget < t.nodes {
            return None;
        }
        *count += 1;
        self.budget -= t.nodes;
        let params: Vec<Local> = t.params.iter().map(|&p| fresh_like(self.m, p)).collect();
        let mut all = params.clone();
        let known: Vec<Option<Value>> = values
            .iter()
            .map(|v| v.as_ref().map(|v| self.with_fresh_leaves(v, &mut all)))
            .collect();
        let (base, owner) = match source {
            Source::Fn(f) => (self.m.functions[f].name.clone(), f),
            Source::Op(site, op) => {
                let site = &self.sites[site];
                let op = &self.m.effects[site.effect].ops[op].name;
                (format!("{}.{op}", site.name), site.owner)
            }
        };
        let name = self.name(base, &key);
        let f = self.m.functions.alloc(Function {
            name,
            origin: self.m.functions[owner].origin.clone(),
            exported: false,
            host_exports: Vec::new(),
            params: all,
            ret: t.ret,
            type_params: 0,
            set_params: Vec::new(),
            fails: t.fails,
            body: Expr::Lit(Lit::Unit),
            external: None,
            suspends: t.suspends,
            constant: false,
            sets: None,
        });
        self.made.insert((source, key), f);
        self.copies.push(f);
        self.work.push_back(Work::Copy {
            f,
            source,
            params,
            known,
        });
        Some(f)
    }

    /// `value` with a fresh variable for each of its [`leaves`], which are added to `out` in the
    /// same order.
    fn with_fresh_leaves(&mut self, value: &Value, out: &mut Vec<Local>) -> Value {
        match value {
            Value::Table(t) => Value::Table(Rc::new(
                t.iter()
                    .map(|(&e, k)| (e, self.known_with_fresh_leaves(k, out)))
                    .collect(),
            )),
            Value::Handler(k) => Value::Handler(self.known_with_fresh_leaves(k, out)),
            Value::Tuple(_) => unreachable!("a tuple of handlers is not a parameter"),
        }
    }

    fn known_with_fresh_leaves(&mut self, k: &Known, out: &mut Vec<Local>) -> Rc<Known> {
        let captured = k
            .captured
            .iter()
            .map(|(l, v)| {
                let l = fresh_like(self.m, *l);
                out.push(l);
                (l, v.as_ref().map(|v| self.with_fresh_leaves(v, out)))
            })
            .collect();
        Rc::new(Known {
            site: k.site,
            captured,
        })
    }

    /// The function or operation as it was in the input. `None` for an operation that is not
    /// written as a lambda of the operation's own parameters.
    fn template(&mut self, source: Source) -> Option<Rc<Template>> {
        let (site, op) = match source {
            Source::Fn(f) => return self.originals.get(f).cloned(),
            Source::Op(site, op) => (site, op),
        };
        if let Some(t) = self.ops.get(&(site, op)) {
            return t.clone();
        }
        let t = match self.sites[site].ops.get(op) {
            Some(Expr::Lambda {
                params,
                ty,
                body,
                suspends,
            }) => match self.m.ty(*ty) {
                Type::Fn(f) if !f.ev => {
                    let mut params = params.clone();
                    params.extend(&self.sites[site].params);
                    Some(Rc::new(Template {
                        params,
                        ret: f.ret,
                        body: (**body).clone(),
                        fails: f.fails,
                        suspends: *suspends,
                        nodes: node_count(body),
                    }))
                }
                _ => None,
            },
            _ => None,
        };
        self.ops.insert((site, op), t.clone());
        t
    }

    /// A name for the copy of `base`: with the handlers it is made for in brackets, as the type
    /// arguments of a copy are.
    fn name(&mut self, base: String, key: &[Option<Key>]) -> String {
        let mut handlers: Vec<&str> = Vec::new();
        for k in key.iter().flatten() {
            let mut add = |k: &KnownKey| handlers.push(&self.sites[k.site].name);
            match k {
                Key::Table(t) => t.iter().for_each(|(_, k)| add(k)),
                Key::Handler(k) => add(k),
            }
        }
        handlers.dedup();
        let base = if handlers.is_empty() {
            base
        } else {
            format!("{base}[by {}]", handlers.join(", "))
        };
        let mut name = base.clone();
        let mut i = 2;
        while !self.names.insert(name.clone()) {
            name = format!("{base}#{i}");
            i += 1;
        }
        name
    }
}

fn add_site(
    sites: &mut Vec<Site>,
    handler: &Expr,
    params: Vec<Local>,
    name: &str,
    owner: FnId,
) -> SiteId {
    let Expr::Handler { effect, ops, .. } = handler else {
        unreachable!("a site is a handler value")
    };
    sites.push(Site {
        params,
        name: name.to_owned(),
        ops: ops.clone(),
        owner,
        effect: *effect,
    });
    sites.len() - 1
}

/// Adds the handler values in `e` that are bound where they are written.
fn bound_sites(
    e: &Expr,
    owner: FnId,
    sites: &mut Vec<Site>,
    bound: &mut FxHashMap<Local, Option<SiteId>>,
) {
    let mut add = |var: Local, value: &Expr| {
        if let Expr::Handler { name, .. } = value {
            let site = add_site(sites, value, free_variables(value), name, owner);
            bound
                .entry(var)
                .and_modify(|s| *s = None)
                .or_insert(Some(site));
        }
    };
    match e {
        Expr::Let { var, value, .. } => add(*var, value),
        Expr::With { binds, .. } => binds.iter().for_each(|b| add(b.var, &b.value)),
        _ => {}
    }
    e.for_each_child(&mut |c| bound_sites(c, owner, sites, bound));
}

/// The variables that `e` reads and does not bind, in the order of their first read.
fn free_variables(e: &Expr) -> Vec<Local> {
    fn reads(e: &Expr, out: &mut Vec<Local>, seen: &mut FxHashSet<Local>) {
        if let Expr::Var(l) = e
            && seen.insert(*l)
        {
            out.push(*l);
        }
        e.for_each_child(&mut |c| reads(c, out, seen));
    }
    fn binders(e: &Expr, out: &mut FxHashSet<Local>) {
        for_each_binder(e, &mut |l| {
            out.insert(l);
        });
        e.for_each_child(&mut |c| binders(c, out));
    }
    let mut out = Vec::new();
    // Every variable is bound once in the module, so one that is bound in `e` is read only there.
    let mut seen = FxHashSet::default();
    binders(e, &mut seen);
    reads(e, &mut out, &mut seen);
    out
}

/// The variables that a copy made for `value` takes besides the parameters: what its handlers
/// captured, and what the handlers of a captured table captured.
fn leaves(value: &Value, out: &mut Vec<Local>) {
    let mut handler = |k: &Known| {
        for (l, v) in &k.captured {
            out.push(*l);
            if let Some(v) = v {
                leaves(v, out);
            }
        }
    };
    match value {
        Value::Table(t) => t.values().for_each(|k| handler(k)),
        Value::Handler(k) => handler(k),
        Value::Tuple(_) => {}
    }
}

fn key(value: &Value) -> Option<Key> {
    fn known(k: &Known) -> KnownKey {
        KnownKey {
            site: k.site,
            captured: k
                .captured
                .iter()
                .map(|(_, v)| v.as_ref().and_then(key))
                .collect(),
        }
    }
    match value {
        Value::Table(t) => Some(Key::Table(t.iter().map(|(&e, k)| (e, known(k))).collect())),
        Value::Handler(k) => Some(Key::Handler(known(k))),
        Value::Tuple(_) => None,
    }
}

/// The index of the element that a `match` of one tuple pattern takes from a tuple.
fn projection(arms: &[crate::ir::Arm]) -> Option<usize> {
    let [arm] = arms else { return None };
    let (Pat::Tuple(ps), None, Expr::Var(x)) = (&arm.pat, &arm.guard, &arm.body) else {
        return None;
    };
    ps.iter().position(|p| matches!(p, Pat::Bind(l) if l == x))
}

/// Whether every `Recur` of the loop with body `e` passes `v` as its argument `i`.
fn recurs_with(e: &Expr, i: usize, v: Local) -> bool {
    match e {
        Expr::Recur(args) => matches!(args.get(i), Some(Expr::Var(l)) if *l == v),
        Expr::Loop { .. } | Expr::Lambda { .. } => true,
        _ => {
            let mut all = true;
            e.for_each_child(&mut |c| all = all && recurs_with(c, i, v));
            all
        }
    }
}

fn node_count(e: &Expr) -> usize {
    let mut count = 1;
    e.for_each_child(&mut |c| count += node_count(c));
    count
}

/// Removal of the tables and handlers that nothing uses after the resolution: the parameters of the
/// copies with their arguments, the variables of loops and bindings that hold a table or a handler,
/// and the entries of a table for an effect that is not looked up.
///
/// The analysis starts from the roots and follows what is used. The value of a variable that may be
/// removed is followed once something reads the variable, the handler in a table once its effect is
/// looked up somewhere, and a function once something refers to it. What was not followed is not
/// used, however its parts refer to one another.
struct Used<'a> {
    m: &'a Module,
    copies: &'a FxHashSet<FnId>,
    makers: &'a FxHashSet<FnId>,
    /// The variables that may be removed.
    removable: FxHashSet<Local>,
    read: FxHashSet<Local>,
    /// The values given to a variable that nothing has read so far.
    values: FxHashMap<Local, Vec<&'a Expr>>,
    looked_up: FxHashSet<EffectId>,
    /// The handlers in tables for an effect that nothing has looked up so far.
    offered: FxHashMap<EffectId, Vec<&'a Expr>>,
    functions: FxHashSet<FnId>,
    work: Vec<&'a Expr>,
}

impl<'a> Used<'a> {
    /// Removes what is not used in the functions that `roots` reach. Returns whether it removed
    /// something. The bodies of the other functions are not kept well-formed.
    fn keep(
        m: &mut Module,
        roots: &[FnId],
        copies: &FxHashSet<FnId>,
        makers: &FxHashSet<FnId>,
    ) -> bool {
        let mut cx = Used {
            m,
            copies,
            makers,
            removable: FxHashSet::default(),
            read: FxHashSet::default(),
            values: FxHashMap::default(),
            looked_up: FxHashSet::default(),
            offered: FxHashMap::default(),
            functions: FxHashSet::default(),
            work: Vec::new(),
        };
        for &f in copies {
            cx.removable.extend(&cx.m.functions[f].params);
        }
        for (_, f) in cx.m.functions.iter() {
            cx.binders(&f.body);
        }
        for &f in roots {
            cx.function(f);
        }
        while let Some(e) = cx.work.pop() {
            cx.follow(e, &mut Vec::new());
        }
        let Used {
            removable,
            read,
            looked_up,
            functions,
            ..
        } = cx;
        let mut remove = Remove {
            unread: removable.difference(&read).copied().collect(),
            looked_up,
            kept: FxHashMap::default(),
            makers,
            removed: false,
        };
        for &f in copies {
            let params = &m.functions[f].params;
            let kept = params.iter().map(|p| !remove.unread.contains(p)).collect();
            remove.kept.insert(f, kept);
        }
        let mut functions: Vec<FnId> = functions.into_iter().collect();
        functions.sort_unstable();
        for f in functions {
            let mut body = std::mem::replace(&mut m.functions[f].body, Expr::Lit(Lit::Unit));
            remove.expr(m, &mut body, &mut Vec::new());
            m.functions[f].body = body;
        }
        for &f in copies {
            m.functions[f].params.retain(|p| !remove.unread.contains(p));
        }
        remove.removed
    }

    /// Whether `var` holds a table, a handler or a tuple of handlers.
    fn is_evidence(&self, var: Local) -> bool {
        match self.m.ty(self.m.locals[var].ty) {
            Type::Evidence | Type::Handler(..) => true,
            Type::Tuple(ts) => ts
                .iter()
                .all(|&t| matches!(self.m.ty(t), Type::Handler(..))),
            _ => false,
        }
    }

    fn binders(&mut self, e: &Expr) {
        match e {
            Expr::Let { var, value, .. }
                if self.is_evidence(*var) && is_inert(value, self.makers) =>
            {
                self.removable.insert(*var);
            }
            Expr::With { binds, .. } => {
                for b in binds {
                    if self.is_evidence(b.var) && is_inert(&b.value, self.makers) {
                        self.removable.insert(b.var);
                    }
                }
            }
            Expr::Loop { vars, .. } => {
                for &v in vars {
                    if self.is_evidence(v) {
                        self.removable.insert(v);
                    }
                }
            }
            _ => {}
        }
        e.for_each_child(&mut |c| self.binders(c));
    }

    fn function(&mut self, f: FnId) {
        if self.functions.insert(f) {
            self.work.push(&self.m.functions[f].body);
        }
    }

    fn read(&mut self, l: Local) {
        if self.read.insert(l) {
            self.work.extend(self.values.remove(&l).unwrap_or_default());
        }
    }

    /// Follows `e`, which is evaluated. `loops` are the variables of the enclosing loops.
    fn follow(&mut self, e: &'a Expr, loops: &mut Vec<&'a [Local]>) {
        match e {
            Expr::Var(l) => self.read(*l),
            Expr::Fn { f, .. } => self.function(*f),
            Expr::Let { var, value, body } => {
                self.give(value, *var, loops);
                self.follow(body, loops);
            }
            Expr::With { binds, body } => {
                for b in binds {
                    self.give(&b.value, b.var, loops);
                    if let Some(r) = &b.release {
                        self.follow(&r.body, loops);
                    }
                }
                self.follow(body, loops);
            }
            Expr::Use { ctx, effect } => {
                self.follow(ctx, loops);
                if self.looked_up.insert(*effect) {
                    self.work
                        .extend(self.offered.remove(effect).unwrap_or_default());
                }
            }
            Expr::Provide { base, bindings } => {
                if let Some(base) = base {
                    self.follow(base, loops);
                }
                for (effect, h) in bindings {
                    if self.looked_up.contains(effect) || !is_inert(h, self.makers) {
                        self.follow(h, loops);
                    } else {
                        self.offered.entry(*effect).or_default().push(h);
                    }
                }
            }
            Expr::Call {
                callee: Callee::Direct { f, .. },
                args,
                ..
            } => {
                self.function(*f);
                if self.copies.contains(f) {
                    for (arg, &p) in args.iter().zip(&self.m.functions[*f].params) {
                        self.give(arg, p, loops);
                    }
                } else {
                    args.iter().for_each(|a| self.follow(a, loops));
                }
            }
            Expr::Loop { vars, inits, body } => {
                for (init, &v) in inits.iter().zip(vars) {
                    self.give(init, v, loops);
                }
                loops.push(vars);
                self.follow(body, loops);
                loops.pop();
            }
            Expr::Recur(args) => {
                let vars = loops.last().copied().unwrap_or_default();
                for (arg, &v) in args.iter().zip(vars) {
                    self.give(arg, v, loops);
                }
            }
            _ => e.for_each_child(&mut |c| self.follow(c, loops)),
        }
    }

    /// `var` gets `value`. A value whose evaluation does something is evaluated even if nothing
    /// reads `var`, so then `var` stays.
    fn give(&mut self, value: &'a Expr, var: Local, loops: &mut Vec<&'a [Local]>) {
        if self.removable.contains(&var) && is_inert(value, self.makers) {
            if self.read.contains(&var) {
                self.follow(value, loops);
            } else {
                self.values.entry(var).or_default().push(value);
            }
        } else {
            self.read(var);
            self.follow(value, loops);
        }
    }
}

/// Whether the evaluation of `e` does nothing but make a table or a handler value.
fn is_inert(e: &Expr, makers: &FxHashSet<FnId>) -> bool {
    match e {
        Expr::Var(_) | Expr::Lit(_) | Expr::Handler { .. } => true,
        Expr::Tuple(es) => es.iter().all(|e| matches!(e, Expr::Handler { .. })),
        Expr::Use { ctx, .. } => is_inert(ctx, makers),
        Expr::Provide { base, bindings } => {
            base.as_ref().is_none_or(|b| is_inert(b, makers))
                && bindings.iter().all(|(_, h)| is_inert(h, makers))
        }
        Expr::Call {
            callee: Callee::Direct { f, .. },
            args,
            ..
        } => makers.contains(f) && args.iter().all(|a| is_inert(a, makers)),
        Expr::Match { scrutinee, arms } => {
            projection(arms).is_some() && is_inert(scrutinee, makers)
        }
        _ => false,
    }
}

/// What [`Used`] found not to be used, and its removal.
struct Remove<'a> {
    unread: FxHashSet<Local>,
    looked_up: FxHashSet<EffectId>,
    /// Per copy, which parameters stay.
    kept: FxHashMap<FnId, Vec<bool>>,
    makers: &'a FxHashSet<FnId>,
    removed: bool,
}

impl Remove<'_> {
    /// Removes from `e` the variables that nothing reads where they are bound, with the values
    /// they get, and the handlers of effects that are not looked up. `loops` tells which variables
    /// of the enclosing loops stay.
    fn expr(&mut self, m: &mut Module, e: &mut Expr, loops: &mut Vec<Vec<bool>>) {
        while let Expr::Let { var, body, .. } = e
            && self.unread.contains(var)
        {
            self.removed = true;
            *e = std::mem::replace(&mut **body, Expr::Lit(Lit::Unit));
        }
        match e {
            Expr::With { binds, .. } => binds.retain_mut(|b| self.bind(m, b)),
            Expr::Provide { bindings, .. } => {
                let before = bindings.len();
                bindings.retain(|(effect, h)| {
                    self.looked_up.contains(effect) || !is_inert(h, self.makers)
                });
                self.removed |= bindings.len() < before;
            }
            Expr::Call {
                callee: Callee::Direct { f, .. },
                args,
                ..
            } => {
                if let Some(kept) = self.kept.get(f) {
                    keep(args, kept);
                }
            }
            Expr::Recur(args) => {
                if let Some(kept) = loops.last() {
                    keep(args, kept);
                }
            }
            Expr::Loop { vars, inits, body } => {
                let stays: Vec<bool> = vars.iter().map(|v| !self.unread.contains(v)).collect();
                self.removed |= stays.contains(&false);
                keep(vars, &stays);
                keep(inits, &stays);
                for init in inits {
                    self.expr(m, init, loops);
                }
                loops.push(stays);
                self.expr(m, body, loops);
                loops.pop();
                return;
            }
            _ => {}
        }
        for_each_child_mut(e, &mut |c| self.expr(m, c, loops));
    }

    /// Whether the binding stays. One with a release stays for it, without the handler: the release
    /// reads what the init made, not the handler.
    fn bind(&mut self, m: &mut Module, b: &mut WithBind) -> bool {
        if !self.unread.contains(&b.var) {
            return true;
        }
        self.removed = true;
        match &mut b.release {
            Some(release) if release.body != Expr::Lit(Lit::Unit) => {
                release.mark = false;
                b.var = m.local("h", TypeId::UNIT);
                b.value = Expr::Lit(Lit::Unit);
                true
            }
            _ => false,
        }
    }
}

/// Keeps the elements of `items` for which `kept` is true.
fn keep<T>(items: &mut Vec<T>, kept: &[bool]) {
    let mut kept = kept.iter();
    items.retain(|_| kept.next().copied().unwrap_or(true));
}
