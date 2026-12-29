//! Removal of the code for values that nothing makes.
//!
//! A module of the library handles every case that a program may need, and a program needs few of
//! them. The scheduler (`Rootstock.Scheduler`) is the one where it counts: the same queues, waits and
//! interruptions serve tasks, scopes, withs, clocks and calls of the host. A program that only waits
//! for the host never makes a `Scope`, an `Owner` or a wait for a time, but the code that handles
//! them is there, with its instances of `Std.Map` and `List`. This pass finds the constructors that
//! code that can run applies, and removes the code that only another value could reach.
//!
//! # Contract
//!
//! ```text
//! Rule ID: unmade_values
//! Theory: reachability from the roots together with the constructors that reachable code applies,
//!         as one least fixed point
//! Equation: match e { p -> a; q -> b }  →  match e { q -> b }    no value that is made matches p
//!           let x = e in a              →  let x = e in ⊥        no value of the type of x is made
//!           λx. a                       →  λx. ⊥                 no value of the type of x is made
//!           H { op = λx. a }            →  H { op = λx. ⊥ }      no code that can run calls op
//!           where ⊥ is a `panic` that never runs
//! Preconditions: a monomorphic module; `roots` are the functions that the target calls. Of the
//!                functions of [`Module::scheduler`] it calls those of a launch, and each other one
//!                only for the code that [`Scheduler`] says
//! Postconditions: the module is well typed. A function that only the removed code called is still
//!                 there, and monomorphizing again from the roots drops it. A function of the
//!                 scheduler that the target does not call has the body ⊥
//! Preserves: everything observable: the code that is removed cannot run
//! Deopt: the values that the target makes count as made: those of the types in the signature of an
//!        external function and of a root, the `Option`s of the builtins, and the exits and causes
//!        of the concurrency operations. Constructors are told apart by the type they are applied
//!        at only where no conversion can change that type ([`Live::is_plain`])
//! Budget: none is needed, since the module only gets smaller
//! Measures: [`crate::opt::Stats::unmade`]; the size of the output of a program that waits
//! ```
//!
//! # Which values are made
//!
//! A constructor makes a value once code that can run applies it to values. An enum type has a
//! value when one of its constructors made one, a tuple or a cell when what it holds has one, and a
//! list always, since it may be empty. So `[x, ..rest]` matches no `List[With]` in a program without
//! a `With`, and the `Node` of a `Map[(Int64, Int), Wait]` is never made if every insertion into
//! such a map is in code that needs a wait for a time.
//!
//! The two questions depend on each other: what can run decides what is made, and an arm can run
//! only if a value it matches is made. [`Live`] starts with nothing made and adds what the reachable
//! code makes until nothing changes, so a `Node` that only the code under a `Node` arm makes does
//! not count.
//!
//! A type may lead to ever larger instances of itself, as `Tree[A]` does if it holds a
//! `Tree[(A, A)]`. Whether an instance has a value depends on little of its arguments ([`Arg`]), so
//! the instances to tell apart are few.
//!
//! # What the target calls
//!
//! The target calls some functions of the scheduler for every launch, and the others for something
//! that the program does: a release that raised, a release that may suspend, a call of an external
//! function that suspends, a suspension point. These count as called once code that can run does it.
//! So a program that waits for the host but has no release has no code that notes the failure of one.
//!
//! # Position
//!
//! The pass runs once, on the monomorphic module, after the handlers are resolved
//! ([`crate::opt::handlers`]) and only for a program that has the scheduler. Without it the pass
//! found next to nothing in the programs of this repository: their output shrank by 0.0% to 0.1%.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::intrinsics::{Builtin, Sig};
use crate::ir::typing::Typer;
use crate::ir::{
    Arm, BinOp, Callee, CtorRef, EXIT_FAILURE, EffectId, EnumId, ErrorDisplay, Expr, FiberOp, FnId,
    KernelOp, Lit, Local, Module, OPTION_NONE, OPTION_SOME, Pat, Scheduler, StrPart, Type, TypeId,
};
use crate::tail::for_each_child_mut;

/// How many enum, tuple and cell types [`Live::has_value`] looks at before it says that there is a
/// value. It bounds the depth of the recursion, and the time for a type that leads to exponentially
/// many instances (one that permutes its parameters, say).
const MAX_LOOKS: usize = 1000;

/// Removes the code for values that nothing makes from the functions that `roots` and the functions
/// of the scheduler reach, and the bodies of the functions of the scheduler that nothing calls.
/// Returns how many arms and bodies it removed.
pub(crate) fn remove(m: &mut Module, roots: &[FnId]) -> u32 {
    let mut live = Live::new(m);
    live.roots(roots);
    let dead = live.run();
    let Live {
        functions, reached, ..
    } = live;
    let mut removed = 0;
    if !dead.is_empty() {
        for f in functions {
            cut(&mut m.functions[f].body, &dead, &mut removed);
        }
    }
    for f in m.scheduler.iter().flat_map(Scheduler::functions) {
        if !reached.contains(&f) {
            m.functions[f].body = never();
            removed += 1;
        }
    }
    removed
}

/// The functions of `m` that code that can run may call, with values for all their parameters.
/// Monomorphization asks for them when an impl is missing
/// ([`crate::mono::Monomorphized::missing_impls`]), in any program and before the handlers are
/// resolved.
pub(crate) fn called(m: &Module, roots: &[FnId]) -> FxHashSet<FnId> {
    let mut live = Live::new(m);
    live.roots(roots);
    live.run();
    (std::mem::take(&mut live.functions).into_iter())
        .filter(|&f| live.arrive(&m.functions[f].params))
        .collect()
}

/// Bodies that cannot run, by address. Nothing in the module moves between the analysis and
/// [`cut`], which looks a body up before it changes what contains it, so an address names one body.
type Dead = FxHashSet<*const Expr>;

/// What the last walk of a function found.
struct Walked {
    /// [`Live::version`] when the walk began.
    version: u32,
    /// Whether something was not made or not called yet, so that another walk may find more.
    open: bool,
    /// The bodies that cannot run.
    dead: Vec<*const Expr>,
}

/// What matters of an argument `T` of a type. A value of the type may hold a `T`, and is made by the
/// constructors applied at that very type or at any type ([`Live::is_made`]). So two types whose
/// arguments are the same in this have values alike.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Arg {
    /// `T`, if it is in [`Live::parts`].
    part: Option<TypeId>,
    /// [`Live::is_plain`].
    plain: bool,
    has_value: bool,
}

/// An enum type, with what matters of its arguments.
type Instance = (EnumId, Vec<Arg>);

/// What the code that can run reaches and makes. The sets only grow.
struct Live<'a> {
    m: &'a Module,
    typer: Typer<'a>,
    /// The functions that the code refers to, in the order they were found.
    functions: Vec<FnId>,
    reached: FxHashSet<FnId>,
    /// The operations it calls, by the effect of their handler.
    performed: FxHashSet<(EffectId, usize)>,
    /// The constructors applied at a plain type ([`Live::is_plain`]), by that type.
    made_at: FxHashSet<(TypeId, usize)>,
    /// The types of [`Live::made_at`] and those in them.
    parts: FxHashSet<TypeId>,
    /// The constructors applied at another type, or by the target: they may make a value of every
    /// type of their enum.
    made_loose: FxHashSet<CtorRef>,
    /// All of them.
    made: FxHashSet<CtorRef>,
    /// How often one of the sets above that decide what can run grew.
    version: u32,
    /// The types known to have a value.
    with_value: FxHashSet<TypeId>,
    enums_with_value: FxHashSet<Instance>,
    /// The enum types that [`Live::look`] has looked at in this round of [`Live::has_value`], and how
    /// many types there were with those of other kinds ([`MAX_LOOKS`]).
    looked: FxHashSet<Instance>,
    looks: usize,
    plain: FxHashMap<TypeId, bool>,
    /// The enums in types whose values the target makes.
    given: FxHashSet<EnumId>,
    /// [`Walked::open`] and [`Walked::dead`] of the walk under way.
    open: bool,
    dead: Vec<*const Expr>,
}

impl<'a> Live<'a> {
    fn new(m: &'a Module) -> Self {
        Live {
            m,
            typer: Typer::new(m),
            functions: Vec::new(),
            reached: FxHashSet::default(),
            performed: FxHashSet::default(),
            made_at: FxHashSet::default(),
            parts: FxHashSet::default(),
            made_loose: FxHashSet::default(),
            made: FxHashSet::default(),
            version: 0,
            with_value: FxHashSet::default(),
            enums_with_value: FxHashSet::default(),
            looked: FxHashSet::default(),
            looks: 0,
            plain: FxHashMap::default(),
            given: FxHashSet::default(),
            open: false,
            dead: Vec::new(),
        }
    }

    /// Reaches what the target calls, with the values it calls it with.
    fn roots(&mut self, roots: &[FnId]) {
        let m = self.m;
        for &f in roots {
            self.reach(f);
            self.give_signature(f);
        }
        self.scheduled(|s| s.for_launch());
        let traits = [m.traits.eq, m.traits.compare, m.traits.show];
        for f in traits.into_iter().flatten() {
            self.reach(f);
        }
    }

    /// Walks the functions until nothing new is made. Returns the bodies that cannot run.
    fn run(&mut self) -> Dead {
        let mut walked: Vec<Walked> = Vec::new();
        let mut again = true;
        while again {
            again = false;
            let mut i = 0;
            while i < self.functions.len() {
                let done = walked
                    .get(i)
                    .is_some_and(|w| !w.open || w.version == self.version);
                if !done {
                    again = true;
                    self.open = false;
                    let version = self.version;
                    self.function(self.functions[i]);
                    let result = Walked {
                        version,
                        open: self.open,
                        dead: std::mem::take(&mut self.dead),
                    };
                    if i < walked.len() {
                        walked[i] = result;
                    } else {
                        walked.push(result);
                    }
                }
                i += 1;
            }
        }
        walked.into_iter().flat_map(|w| w.dead).collect()
    }

    // ---- What is made ----

    fn reach(&mut self, f: FnId) {
        if self.reached.insert(f) {
            self.functions.push(f);
            if self.m.functions[f].external.is_some() {
                self.give_signature(f);
                if self.m.functions[f].suspends {
                    self.scheduled(|s| s.for_host_call());
                }
            }
        }
    }

    /// The target calls these functions of the scheduler.
    fn scheduled<const N: usize>(&mut self, functions: impl FnOnce(&Scheduler) -> [FnId; N]) {
        let m = self.m;
        let Some(s) = &m.scheduler else {
            return;
        };
        // The target cannot make a launch: it has only the ones that `start` returned.
        let launch = m.functions[s.start].ret;
        for f in functions(s) {
            self.reach(f);
            for &p in &m.functions[f].params {
                if m.locals[p].ty != launch {
                    self.give(m.locals[p].ty);
                }
            }
        }
    }

    /// The target calls `f`, or `f` is a function of the host.
    fn give_signature(&mut self, f: FnId) {
        let m = self.m;
        let func = &m.functions[f];
        for &p in &func.params {
            self.give(m.locals[p].ty);
        }
        self.give(func.ret);
    }

    /// The target makes values of the type, and of every type in it.
    fn give(&mut self, ty: TypeId) {
        let mut enums = Vec::new();
        enums_in(&self.typer, ty, &mut enums);
        while let Some(id) = enums.pop() {
            if self.given.insert(id) {
                self.make_all(id);
                for v in &self.m.enums[id].variants {
                    for &t in &v.tys {
                        enums_in(&self.typer, t, &mut enums);
                    }
                }
            }
        }
    }

    /// The target makes values of the enum with every constructor, at any type.
    fn make_all(&mut self, enum_id: EnumId) {
        for variant in 0..self.m.enums[enum_id].variants.len() {
            self.make_loose(CtorRef { enum_id, variant });
        }
    }

    fn make_loose(&mut self, ctor: CtorRef) {
        if self.made_loose.insert(ctor) {
            self.made.insert(ctor);
            self.version += 1;
        }
    }

    /// The code makes a value of the enum type `ty` with its constructor `variant`.
    fn make(&mut self, ty: TypeId, variant: usize) {
        let Type::Enum(enum_id, _) = *self.typer.ty(ty) else {
            return;
        };
        let ctor = CtorRef { enum_id, variant };
        if !self.is_plain(ty) {
            self.make_loose(ctor);
        } else if self.made_at.insert((ty, variant)) {
            self.add_parts(ty);
            self.made.insert(ctor);
            self.version += 1;
        }
    }

    /// Adds `ty` and the types in it to [`Live::parts`].
    fn add_parts(&mut self, ty: TypeId) {
        if self.parts.insert(ty) {
            match self.typer.ty(ty).clone() {
                Type::Tuple(ts) | Type::Enum(_, ts) => {
                    ts.into_iter().for_each(|t| self.add_parts(t));
                }
                Type::List(t) | Type::Array(t) | Type::Cell(t) => self.add_parts(t),
                _ => {}
            }
        }
    }

    /// Whether the constructor `variant` of the enum type `ty` is applied somewhere, at a type whose
    /// values may be of type `ty`. True if `ty` is not an enum type.
    fn is_made(&mut self, ty: TypeId, variant: usize) -> bool {
        let Type::Enum(enum_id, _) = *self.typer.ty(ty) else {
            return true;
        };
        let plain = self.is_plain(ty);
        self.is_made_at(CtorRef { enum_id, variant }, plain, Some(ty))
    }

    /// [`Live::is_made`] for the constructor of an enum type that is plain or not. `ty` is the type, if
    /// it may be in [`Live::made_at`].
    fn is_made_at(&self, ctor: CtorRef, plain: bool, ty: Option<TypeId>) -> bool {
        if plain {
            ty.is_some_and(|ty| self.made_at.contains(&(ty, ctor.variant)))
                || self.made_loose.contains(&ctor)
        } else {
            self.made.contains(&ctor)
        }
    }

    /// Whether a value of type `ty` was made at type `ty`, and does not get another type.
    ///
    /// The other types are those that [`crate::ir::verify`] accepts for one another though their ids
    /// differ: `Any` and `Never` stand for every type, sets do not count, and function types differ in
    /// what a call may do. `Option[Never]`, the type of a `None`, is one of them.
    fn is_plain(&mut self, ty: TypeId) -> bool {
        if let Some(&plain) = self.plain.get(&ty) {
            return plain;
        }
        let plain = match self.typer.ty(ty).clone() {
            Type::Tuple(ts) | Type::Enum(_, ts) => ts.into_iter().all(|t| self.is_plain(t)),
            Type::List(t) | Type::Array(t) | Type::Cell(t) => self.is_plain(t),
            Type::Any
            | Type::Never
            | Type::Param(_)
            | Type::Set(_)
            | Type::Fn(_)
            | Type::Handler(..)
            | Type::Evidence => false,
            Type::Int
            | Type::Int64
            | Type::UInt8
            | Type::UInt
            | Type::UInt64
            | Type::Float
            | Type::Bool
            | Type::String
            | Type::Bytes
            | Type::Unit => true,
        };
        self.plain.insert(ty, plain);
        plain
    }

    /// Whether a value of type `ty` may be made.
    fn has_value(&mut self, ty: TypeId) -> bool {
        // `look` answers no for a type it has looked at before. That is right if no type got a value
        // since: the first value of a type does not contain a value of that type. If one did, some
        // of the answers may have come too early.
        loop {
            let found = self.enums_with_value.len();
            let has = self.look(ty, &[]);
            self.looked.clear();
            self.looks = 0;
            if has || self.enums_with_value.len() == found {
                return has;
            }
        }
    }

    /// The answer of this round for `ty`, with `args` for its parameters.
    fn look(&mut self, ty: TypeId, args: &[Arg]) -> bool {
        if args.is_empty() && self.with_value.contains(&ty) {
            return true;
        }
        let m = self.m;
        let kind = self.typer.ty(ty).clone();
        if matches!(kind, Type::Tuple(_) | Type::Cell(_) | Type::Enum(..)) {
            self.looks += 1;
            if self.looks > MAX_LOOKS {
                return true;
            }
        }
        let has = match kind {
            Type::Never => false,
            Type::Param(i) => args.get(i).is_none_or(|a| a.has_value),
            Type::Tuple(ts) => ts.into_iter().all(|t| self.look(t, args)),
            Type::Cell(t) => self.look(t, args),
            Type::Enum(id, ts) if !m.enums[id].external => {
                let args = ts.into_iter().map(|t| self.arg(t, args)).collect();
                self.look_at_enum((id, args))
            }
            _ => true,
        };
        if has && args.is_empty() {
            self.with_value.insert(ty);
        }
        self.open |= !has;
        has
    }

    /// [`Live::look`] for an enum type. It looks at each once, since exponentially many ways may lead
    /// through them.
    fn look_at_enum(&mut self, instance: Instance) -> bool {
        if self.enums_with_value.contains(&instance) {
            return true;
        }
        if !self.looked.insert(instance.clone()) {
            return false;
        }
        let (enum_id, args) = &instance;
        let plain = args.iter().all(|a| a.plain);
        let parts: Option<Vec<TypeId>> = args.iter().map(|a| a.part).collect();
        let ty = parts.map(|ts| self.typer.intern(Type::Enum(*enum_id, ts)));
        let variants = &self.m.enums[*enum_id].variants;
        let has = variants.iter().enumerate().any(|(variant, v)| {
            let enum_id = *enum_id;
            let made = self.is_made_at(CtorRef { enum_id, variant }, plain, ty);
            self.open |= !made;
            made && v.tys.iter().all(|&t| self.look(t, args))
        });
        if has {
            self.enums_with_value.insert(instance);
        }
        has
    }

    /// The argument `ty` of a type, with `args` for its parameters.
    fn arg(&mut self, ty: TypeId, args: &[Arg]) -> Arg {
        if let Type::Param(i) = *self.typer.ty(ty)
            && let Some(&arg) = args.get(i)
        {
            return arg;
        }
        let plain = self.is_plain_with(ty, args);
        // Where no part stands for a parameter, it becomes `Never`, which is in no part.
        let part = plain.then(|| {
            let args: Vec<TypeId> = (args.iter())
                .map(|a| a.part.unwrap_or(TypeId::NEVER))
                .collect();
            self.typer.subst(ty, &args)
        });
        Arg {
            part: part.filter(|t| self.parts.contains(t)),
            plain,
            has_value: self.look(ty, args),
        }
    }

    /// [`Live::is_plain`] with `args` for the parameters of `ty`.
    fn is_plain_with(&mut self, ty: TypeId, args: &[Arg]) -> bool {
        if args.is_empty() {
            return self.is_plain(ty);
        }
        match self.typer.ty(ty).clone() {
            Type::Param(i) => args.get(i).is_some_and(|a| a.plain),
            Type::Tuple(ts) | Type::Enum(_, ts) => {
                ts.into_iter().all(|t| self.is_plain_with(t, args))
            }
            Type::List(t) | Type::Array(t) | Type::Cell(t) => self.is_plain_with(t, args),
            _ => self.is_plain(ty),
        }
    }

    /// Whether a value of the enum type `ty` with its constructor `variant` may be made.
    fn can_be(&mut self, ty: TypeId, variant: usize) -> bool {
        (self.made_fields(ty, variant)).is_some_and(|ts| ts.into_iter().all(|t| self.has_value(t)))
    }

    /// [`Live::fields`], if the constructor is applied ([`Live::is_made`]).
    fn made_fields(&mut self, ty: TypeId, variant: usize) -> Option<Vec<TypeId>> {
        let made = self.is_made(ty, variant);
        self.open |= !made;
        made.then(|| self.fields(ty, variant))
    }

    /// The types of what a value of the enum type `ty` with its constructor `variant` holds.
    fn fields(&mut self, ty: TypeId, variant: usize) -> Vec<TypeId> {
        match self.typer.ty(ty).clone() {
            Type::Enum(enum_id, args) => {
                self.typer.field_types(CtorRef { enum_id, variant }, &args)
            }
            _ => Vec::new(),
        }
    }

    // ---- What can run ----

    fn function(&mut self, f: FnId) {
        let func = &self.m.functions[f];
        if func.external.is_none() {
            self.body(&func.params, &func.body);
        }
    }

    /// Whether there may be values for all of `vars`.
    fn arrive(&mut self, vars: &[Local]) -> bool {
        let m = self.m;
        vars.iter().all(|&x| self.has_value(m.locals[x].ty))
    }

    /// Walks a body that runs once `vars` are bound. Whether it can end with a value.
    fn body(&mut self, vars: &[Local], body: &'a Expr) -> bool {
        let runs = self.arrive(vars);
        self.expr_if(runs, body)
    }

    /// Walks an expression that can run if `runs`. Whether it can end with a value.
    fn expr_if(&mut self, runs: bool, e: &'a Expr) -> bool {
        if runs {
            return self.expr(e);
        }
        // There is nothing to remove from the others.
        if !matches!(e, Expr::Var(_) | Expr::Lit(_)) && !is_panic(e) {
            self.dead.push(std::ptr::from_ref(e));
        }
        false
    }

    /// Walks expressions evaluated in this order. Whether all can end with a value.
    fn all(&mut self, es: &'a [Expr]) -> bool {
        self.all_if(true, es)
    }

    fn all_if(&mut self, runs: bool, es: &'a [Expr]) -> bool {
        es.iter().fold(runs, |ends, e| self.expr_if(ends, e))
    }

    /// Walks an expression that can run: reaches the functions it refers to, and makes what it makes.
    /// Whether it can end with a value. What follows a part that cannot does not run.
    fn expr(&mut self, mut e: &'a Expr) -> bool {
        let m = self.m;
        // A chain of `let`s is walked in a loop, so that it does not deepen the stack.
        while let Expr::Let { var, value, body } = e {
            if !self.expr(value) || !self.has_value(m.locals[*var].ty) {
                return self.expr_if(false, body);
            }
            e = body;
        }
        match e {
            Expr::Fn { f, .. } => {
                self.reach(*f);
                true
            }
            Expr::Call {
                callee,
                args,
                suspends,
                ..
            } => {
                if let Callee::Op { effect, op, .. } = callee
                    && *suspends
                    && m.effects[*effect].ops[*op].suspend
                {
                    self.scheduled(|s| s.for_point());
                }
                let called = match callee {
                    Callee::Direct { .. } => true,
                    Callee::Indirect(c) => self.expr(c),
                    Callee::Op { handler, .. } => self.expr(handler),
                };
                if !self.all_if(called, args) {
                    return false;
                }
                match callee {
                    Callee::Direct { f, .. } => self.reach(*f),
                    Callee::Indirect(_) => {}
                    Callee::Op { effect, op, .. } => {
                        if self.performed.insert((m.handler_effect(*effect), *op)) {
                            self.version += 1;
                        }
                    }
                }
                let result = self.typer.type_of(e);
                self.has_value(result)
            }
            Expr::Builtin { op, ty_args, args } => {
                if !self.all(args) {
                    return false;
                }
                let ret = op.info().ret;
                if let Sig::Option(_) = ret {
                    let ty = self.typer.builtin_sig(*op, ty_args).1;
                    self.make(ty, OPTION_SOME);
                    self.make(ty, OPTION_NONE);
                }
                !matches!(ret, Sig::Never)
            }
            Expr::Ctor {
                ctor,
                ty_args,
                args,
            } => {
                if !self.all(args) {
                    return false;
                }
                let ty = Type::Enum(ctor.enum_id, ty_args.clone());
                let ty = self.typer.intern(ty);
                self.make(ty, ctor.variant);
                true
            }
            Expr::Fiber { op, args } => self.all(args) && self.fiber(*op),
            Expr::Lambda { params, body, .. } => {
                self.body(params, body);
                true
            }
            Expr::Handler { effect, ops, .. } => {
                let effect = m.handler_effect(*effect);
                for (i, op) in ops.iter().enumerate() {
                    match op {
                        Expr::Lambda { body, .. } if !self.performed.contains(&(effect, i)) => {
                            self.open = true;
                            self.expr_if(false, body);
                        }
                        _ => {
                            self.expr(op);
                        }
                    }
                }
                true
            }
            Expr::Match { scrutinee, arms } => {
                let runs = self.expr(scrutinee);
                let ty = self.typer.type_of(scrutinee);
                self.arms(runs, arms, |_, _| ty)
            }
            // The errors that arrive are values of the enums that the arms name.
            Expr::Escape { body, arms } => {
                let ends = self.expr(body);
                self.arms(true, arms, |live, pat| match pat {
                    Pat::Ctor { ctor, .. } => {
                        let ty = Type::Enum(ctor.enum_id, Vec::new());
                        live.typer.intern(ty)
                    }
                    _ => TypeId::ANY,
                }) || ends
            }
            Expr::If { cond, then, else_ } => {
                let runs = self.expr(cond);
                let then = self.expr_if(runs, then);
                self.expr_if(runs, else_) || then
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let left = self.expr(lhs);
                let right = self.expr_if(left, rhs);
                // The right side of `&&` and `||` may not run.
                right || left && matches!(op, BinOp::And | BinOp::Or)
            }
            Expr::Tuple(es) => self.all(es),
            Expr::List { elems, tail, .. } => {
                let ends = self.all(elems);
                tail.as_ref().map_or(ends, |t| self.expr_if(ends, t))
            }
            Expr::Concat(parts) => parts.iter().fold(true, |ends, part| match part {
                StrPart::Value(e, _) => self.expr_if(ends, e),
                StrPart::Lit(_) => ends,
            }),
            Expr::Loop { vars, inits, body } => {
                if self.all(inits) {
                    self.body(vars, body)
                } else {
                    self.expr_if(false, body)
                }
            }
            Expr::With { binds, body } => {
                let mut runs = true;
                for b in binds {
                    runs = self.expr_if(runs, &b.value) && self.has_value(m.locals[b.var].ty);
                    if let Some(r) = &b.release {
                        self.expr_if(runs, &r.body);
                        if runs {
                            self.scheduled(|s| s.for_release());
                            if r.body.may_suspend() {
                                self.scheduled(|s| s.for_hold());
                            }
                        }
                    }
                }
                self.expr_if(runs, body)
            }
            Expr::Recur(args) => {
                self.all(args);
                false
            }
            Expr::Fail(error) => {
                if self.expr(error) {
                    // The target shows it if it reaches the entry or a test.
                    let ty = self.typer.type_of(error);
                    if let Type::Enum(id, _) = *self.typer.ty(ty)
                        && let Some(&ErrorDisplay::Impl(f)) = m.error_display.get(&id)
                    {
                        self.reach(f);
                    }
                }
                false
            }
            _ => {
                let mut ends = true;
                e.for_each_child(&mut |c| ends = self.expr(c) && ends);
                ends
            }
        }
    }

    /// Walks the arms, which can run if `runs`, for the values that are made. `ty` gives the type of
    /// what a pattern looks at. Whether one of the arms can end with a value.
    fn arms(
        &mut self,
        runs: bool,
        arms: &'a [Arm],
        mut ty: impl FnMut(&mut Self, &'a Pat) -> TypeId,
    ) -> bool {
        let mut ends = false;
        for arm in arms {
            let ty = ty(self, &arm.pat);
            if !runs || !self.matches(&arm.pat, ty) {
                self.dead.push(std::ptr::from_ref(&arm.body));
            } else if arm.guard.as_ref().is_none_or(|g| self.expr(g)) {
                ends |= self.expr(&arm.body);
            }
            // The guard of any other arm is evaluated, but gives no value: the arm stays for it.
        }
        ends
    }

    /// Whether `pat` matches a value of type `ty` that may be made.
    fn matches(&mut self, pat: &Pat, ty: TypeId) -> bool {
        match pat {
            Pat::Wild | Pat::Lit(_) => true,
            Pat::Bind(x) => self.has_value(self.m.locals[*x].ty),
            Pat::Ctor { ctor, fields } => {
                self.can_be(ty, ctor.variant)
                    && (fields.iter().zip(self.fields(ty, ctor.variant)))
                        .all(|(p, t)| self.matches(p, t))
            }
            Pat::Tuple(ps) => match self.typer.ty(ty).clone() {
                Type::Tuple(ts) => ps.iter().zip(ts).all(|(p, t)| self.matches(p, t)),
                _ => true,
            },
            Pat::List { elems, rest } => {
                let elem = match *self.typer.ty(ty) {
                    Type::List(elem) => elem,
                    _ => TypeId::ANY,
                };
                elems
                    .iter()
                    .all(|p| self.has_value(elem) && self.matches(p, elem))
                    && rest.as_deref().is_none_or(|p| self.matches(p, ty))
            }
        }
    }

    /// What a concurrency operation makes. Whether it can end with a value.
    fn fiber(&mut self, op: FiberOp) -> bool {
        match op {
            FiberOp::CauseRaise { .. } => return false,
            FiberOp::CauseKind { kind } => self.make_all(kind),
            FiberOp::Kernel(KernelOp::Interruption { cause }) => self.make_all(cause),
            FiberOp::Kernel(KernelOp::Capture { exit, .. }) => {
                self.make_all(exit);
                let m = self.m;
                for &cause in &m.enums[exit].variants[EXIT_FAILURE].tys {
                    self.give(cause);
                }
            }
            // A recast gives a value the type back that it was made at, or changes the E of a cause.
            FiberOp::CauseToString | FiberOp::Kernel(_) => {}
        }
        true
    }
}

/// Adds the enums that `ty` names. Those in the fields of their constructors are not in it.
fn enums_in(typer: &Typer, ty: TypeId, enums: &mut Vec<EnumId>) {
    match typer.ty(ty) {
        Type::Tuple(ts) => ts.iter().for_each(|&t| enums_in(typer, t, enums)),
        Type::List(t) | Type::Array(t) | Type::Cell(t) => enums_in(typer, *t, enums),
        Type::Enum(id, args) => {
            enums.push(*id);
            args.iter().for_each(|&t| enums_in(typer, t, enums));
        }
        Type::Fn(f) => {
            f.params.iter().for_each(|&t| enums_in(typer, t, enums));
            enums_in(typer, f.ret, enums);
        }
        _ => {}
    }
}

/// Removes the arms and replaces the other bodies in `e` that are in `dead`, counting them.
fn cut(e: &mut Expr, dead: &Dead, removed: &mut u32) {
    if dead.contains(&std::ptr::from_ref(e)) {
        *e = never();
        *removed += 1;
        return;
    }
    if let Expr::Match { arms, .. } | Expr::Escape { arms, .. } = e {
        let keep: Vec<bool> = (arms.iter())
            .map(|a| !dead.contains(&std::ptr::from_ref(&a.body)))
            .collect();
        for arm in arms.iter_mut() {
            if let Some(guard) = &mut arm.guard {
                cut(guard, dead, removed);
            }
            cut(&mut arm.body, dead, removed);
        }
        let mut keep = keep.into_iter();
        arms.retain(|_| keep.next().unwrap_or(true));
    }
    match e {
        Expr::Match { scrutinee, arms } => {
            cut(scrutinee, dead, removed);
            // Its value is never made.
            if arms.is_empty() {
                arms.push(Arm {
                    pat: Pat::Wild,
                    guard: None,
                    body: never(),
                });
            }
        }
        Expr::Escape { body, .. } => cut(body, dead, removed),
        _ => for_each_child_mut(e, &mut |c| cut(c, dead, removed)),
    }
}

/// An expression that is never evaluated.
fn never() -> Expr {
    Expr::Builtin {
        op: Builtin::Panic,
        ty_args: Vec::new(),
        args: vec![Expr::Lit(Lit::String("unreachable".to_owned()))],
    }
}

fn is_panic(e: &Expr) -> bool {
    matches!(
        e,
        Expr::Builtin {
            op: Builtin::Panic,
            ..
        }
    )
}
