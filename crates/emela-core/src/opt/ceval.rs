//! Compile-time evaluation of closed pure expressions on the monomorphic Core IR.
//!
//! An expression whose free variables are all known values and that does nothing observable (no
//! effect, failure, suspension, defect or output) has one value, whenever it runs. This pass
//! computes that value with an interpreter while compiling and writes it in place of the
//! expression, when the value can be written as a constant expression.
//!
//! # Contract
//!
//! ```text
//! Rule ID: ceval
//! Theory: partial evaluation (constant folding of calls) under a fuel bound
//! Equation: e → v       when e is closed under the known values, and evaluating it reaches the
//!                       value v without an effect, a failure, a suspension or a defect
//!           let x = e in b → b    when e was evaluated so and x is no longer read in b
//! Preconditions: the module is monomorphic. The interpreter evaluates only the constructs it
//!                knows; anything else stops it (an operation call, a handler, `with`, a fiber
//!                operation, a call that may fail or suspend, an external function, `dbg`,
//!                `inspect`, `panic`, `todo`, an assertion, a builtin it does not implement, a
//!                division by zero, an index out of bounds, a match no arm takes). The evaluation
//!                of one module takes at most FUEL steps in all, where work on a whole array,
//!                string or value (a copy, a comparison) counts by its size.
//! Postconditions: the replaced expression is a literal, a tuple, a constructor or a list
//!                 literal of at most MAX_NODES nodes, where a string counts by its length, of the
//!                 replaced expression's type. A binding is removed only when its value was
//!                 evaluated so and it has no read left.
//! Preserves: every observable behaviour. The replaced expression did nothing observable and
//!            would have produced exactly this value: the interpreter implements the operations
//!            with the semantics of the targets (32- and 64-bit wrapping arithmetic, truncating
//!            division, IEEE floats), and it gives up instead of guessing where it is not sure.
//!            Only running time, allocations and code size change.
//! Deopt: an expression the interpreter stops on, one whose value has no constant form (a closure,
//!        an array, a value too large), and every expression once the fuel is spent, stays.
//! Budget: FUEL interpreter steps per module; MAX_NODES nodes per written value.
//! Measures: [`crate::opt::Stats::ceval`].
//! ```
//!
//! # Memoisation
//!
//! A call of a function is pure in everything the interpreter evaluates, so the interpreter
//! remembers the result of each call by its callee and arguments (scalars and short strings by
//! value, the rest by identity) for the evaluation of one expression. A recursion that recomputes
//! the same calls (a naive Fibonacci, a tree built from equal subtrees) then costs the number of
//! distinct calls, not the number of calls. Such a tree holds each subtree several times, so a walk
//! over a value takes fuel for each visit ([`equal`], [`Interp::holds_cell`]) or ends at MAX_NODES
//! ([`reify`]).
//!
//! # Arrays written in place
//!
//! `Array.set` copies the array unless nothing else holds it. A loop that passes itself
//! `set(xs, i, v)` for its variable `xs` holds it once more, in `xs`, which the `recur` overwrites
//! next. The interpreter therefore takes the array out of `xs` first ([`Interp::set_own`]), or a
//! loop over n elements would copy n arrays. A variable read after its value was taken has no
//! value, which stops the evaluation, so this can only leave an expression to run time. A copy that
//! is made takes fuel in proportion to its length, so that the fuel bounds the time.

use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::intrinsics::Builtin;
use crate::ir::*;

/// Interpreter steps for one module. A debug build of the compiler interprets far more slowly, so
/// it gets less; the fuel decides only how much is folded, never what the program does.
#[cfg(not(debug_assertions))]
pub const FUEL: u64 = 100_000_000;
/// Interpreter steps for one module (a debug build of the compiler). No program of the tests gets a
/// value for which it needs more. One that runs out takes the time for all of them, for nothing.
#[cfg(debug_assertions)]
pub const FUEL: u64 = 1_000_000;
/// The largest value written back, in expression nodes.
pub const MAX_NODES: usize = 4096;
/// The bytes of a string that count as one node of a value written back: about what a node takes in
/// the output.
const BYTES_PER_NODE: usize = 8;
/// The longest array the interpreter makes from a range. The length of a range is a number, not
/// something the program wrote out, so the work it asks for is bounded here.
const MAX_RANGE: i32 = MAX_NODES as i32;
/// The steps that each element of an `Array.fill`, an `Array.from_list` or an `Array.to_list` takes.
/// Nothing is computed for it, so they are for its memory: all of FUEL makes arrays of a few hundred
/// megabytes.
const FILLED: u64 = 12;
/// The bytes of a new string that take one step. Copying them is far quicker than a step, so this is
/// for their memory too: all of FUEL makes strings of a few hundred megabytes.
const BYTES_MADE: u64 = 2;
/// The bytes of a string that are compared or searched in about the time of one step.
const BYTES_READ: u64 = 64;
/// The bytes of the longest string that a memo key holds by value: it is hashed and compared in about
/// the time of one step.
const BY_VALUE: usize = BYTES_READ as usize;
/// The most results remembered in the evaluation of one expression.
const MAX_MEMO: usize = 4_000_000;
/// The deepest nesting of evaluations, which bounds the interpreter's stack. A debug build's
/// frames are many times larger.
#[cfg(not(debug_assertions))]
const MAX_DEPTH: u32 = 100_000;
#[cfg(debug_assertions)]
const MAX_DEPTH: u32 = 10_000;
/// The stack of the thread the pass runs on: enough for MAX_DEPTH and for releasing long lists.
const STACK: usize = 1 << 30;

/// A value of the interpreter.
#[derive(Clone)]
enum V {
    Int(i32),
    I64(i64),
    F(f64),
    B(bool),
    S(Rc<str>),
    Unit,
    Ctor(CtorRef, Rc<[V]>),
    Tup(Rc<[V]>),
    Nil,
    Cons(Rc<(V, V)>),
    Arr(Rc<Vec<V>>),
    Clo(Rc<Clo>),
    Fn(FnId),
    /// A handler value: its operations, as closures.
    Handler(Rc<[V]>),
    /// An evidence table: effects and their handlers, later bindings first.
    Ev(Rc<Vec<(EffectId, V)>>),
    /// A mutable cell (the state of a State).
    Cell(Rc<std::cell::RefCell<V>>),
}

/// A closure: the lambda and the values of its free variables.
struct Clo {
    params: *const [Local],
    body: *const Expr,
    captured: Vec<(Local, V)>,
}

/// Why the interpreter stopped.
enum Stop {
    /// It cannot or must not go on; the expression stays.
    Bail,
    /// A `Recur` of the innermost loop.
    Recur(Vec<V>),
}

type R<T> = Result<T, Stop>;

/// A memo key: a scalar or a short string by value, anything else by identity (the key keeps it
/// alive).
#[derive(Clone)]
struct Key(V);

impl PartialEq for Key {
    fn eq(&self, o: &Self) -> bool {
        match (&self.0, &o.0) {
            (V::Int(a), V::Int(b)) => a == b,
            (V::I64(a), V::I64(b)) => a == b,
            (V::F(a), V::F(b)) => a.to_bits() == b.to_bits(),
            (V::B(a), V::B(b)) => a == b,
            (V::S(a), V::S(b)) if a.len() <= BY_VALUE => a == b,
            (V::S(a), V::S(b)) => Rc::ptr_eq(a, b),
            (V::Unit, V::Unit) | (V::Nil, V::Nil) => true,
            (V::Ctor(c, a), V::Ctor(d, b)) => c == d && Rc::ptr_eq(a, b),
            (V::Tup(a), V::Tup(b)) => Rc::ptr_eq(a, b),
            (V::Cons(a), V::Cons(b)) => Rc::ptr_eq(a, b),
            (V::Arr(a), V::Arr(b)) => Rc::ptr_eq(a, b),
            (V::Clo(a), V::Clo(b)) => Rc::ptr_eq(a, b),
            (V::Fn(a), V::Fn(b)) => a == b,
            (V::Handler(a), V::Handler(b)) => Rc::ptr_eq(a, b),
            (V::Ev(a), V::Ev(b)) => Rc::ptr_eq(a, b),
            (V::Cell(a), V::Cell(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Eq for Key {}

impl std::hash::Hash for Key {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        match &self.0 {
            V::Int(a) => a.hash(h),
            V::I64(a) => a.hash(h),
            V::F(a) => a.to_bits().hash(h),
            V::B(a) => a.hash(h),
            V::S(a) if a.len() <= BY_VALUE => a.hash(h),
            V::S(a) => (Rc::as_ptr(a) as *const u8 as usize).hash(h),
            V::Unit | V::Nil => 0u8.hash(h),
            V::Ctor(c, a) => {
                c.variant.hash(h);
                (Rc::as_ptr(a) as *const V as usize).hash(h)
            }
            V::Tup(a) => (Rc::as_ptr(a) as *const V as usize).hash(h),
            V::Cons(a) => (Rc::as_ptr(a) as usize).hash(h),
            V::Arr(a) => (Rc::as_ptr(a) as usize).hash(h),
            V::Clo(a) => (Rc::as_ptr(a) as usize).hash(h),
            V::Fn(f) => f.hash(h),
            V::Handler(a) => (Rc::as_ptr(a) as *const V as usize).hash(h),
            V::Ev(a) => (Rc::as_ptr(a) as usize).hash(h),
            V::Cell(a) => (Rc::as_ptr(a) as usize).hash(h),
        }
    }
}

struct Interp<'a> {
    m: &'a Module,
    fuel: u64,
    depth: u32,
    memo: FxHashMap<(FnId, Vec<Key>), V>,
    free: FxHashMap<*const Expr, Rc<[Local]>>,
    /// The strings of the literals evaluated so far, so that a literal in a loop is copied once.
    literals: FxHashMap<*const String, Rc<str>>,
    /// The variables of the loops being evaluated, the innermost last.
    loops: Vec<*const [Local]>,
    /// Whether each function calls itself, so that remembering its results may pay.
    recursive: FxHashMap<FnId, bool>,
    /// A cell was made: a call may now read or write state, so its result is no longer a function
    /// of its arguments, and nothing more is remembered.
    stateful: bool,
    /// A closure was made.
    closures: bool,
}

/// The values of the locals of one activation. Activations have few locals, so a vector searched
/// from the end is faster than a hash map; a local bound again (a loop variable) is overwritten.
#[derive(Default)]
struct Env(Vec<(Local, V)>);

impl Env {
    fn get(&self, x: &Local) -> Option<&V> {
        self.0.iter().rev().find(|(y, _)| y == x).map(|(_, v)| v)
    }

    fn insert(&mut self, x: Local, v: V) {
        match self.0.iter_mut().rev().find(|(y, _)| *y == x) {
            Some(slot) => slot.1 = v,
            None => self.0.push((x, v)),
        }
    }

    /// Takes the value of `x` out, so that `x` has none until it is bound again.
    fn take(&mut self, x: &Local) -> Option<V> {
        let i = self.0.iter().rposition(|(y, _)| y == x)?;
        Some(self.0.swap_remove(i).1)
    }
}

impl FromIterator<(Local, V)> for Env {
    fn from_iter<I: IntoIterator<Item = (Local, V)>>(it: I) -> Self {
        Env(it.into_iter().collect())
    }
}

/// The values known at a point of a function body that the pass walks.
type Known = FxHashMap<Local, V>;

impl<'a> Interp<'a> {
    fn tick(&mut self) -> R<()> {
        self.pay(1)
    }

    fn pay(&mut self, steps: u64) -> R<()> {
        if self.fuel < steps {
            self.fuel = 0;
            return Err(Stop::Bail);
        }
        self.fuel -= steps;
        Ok(())
    }

    /// Pays for the copy of `n` elements. Eight elements take about as long as one step.
    fn copy(&mut self, n: usize) -> R<()> {
        self.pay(n as u64 / 8)
    }

    /// Pays for the work of reading `n` bytes of a string.
    fn read(&mut self, n: usize) -> R<()> {
        self.pay(n as u64 / BYTES_READ)
    }

    /// Pays for a new array, list or string before it is made. One that is too long for the fuel
    /// takes none, as nothing was done for it.
    fn make(&mut self, steps: u64) -> R<()> {
        self.fuel = self.fuel.checked_sub(steps).ok_or(Stop::Bail)?;
        Ok(())
    }

    /// Pays for `n` more bytes of a new string.
    fn make_bytes(&mut self, n: usize) -> R<()> {
        self.make(n as u64 / BYTES_MADE)
    }

    /// The text of a number as a new string.
    fn digits(&mut self, text: &str) -> R<V> {
        self.make_bytes(text.len())?;
        Ok(V::S(text.into()))
    }

    fn eval(&mut self, e: &Expr, env: &mut Env) -> R<V> {
        self.tick()?;
        if self.depth >= MAX_DEPTH {
            return Err(Stop::Bail);
        }
        self.depth += 1;
        let r = self.eval_inner(e, env);
        self.depth -= 1;
        r
    }

    fn eval_inner(&mut self, e: &Expr, env: &mut Env) -> R<V> {
        match e {
            Expr::Lit(l) => lit(self, l),
            Expr::Var(x) => env.get(x).cloned().ok_or(Stop::Bail),
            Expr::Fn { f, .. } => Ok(V::Fn(*f)),
            Expr::Let { var, value, body } => {
                let v = self.eval(value, env)?;
                env.insert(*var, v);
                self.eval(body, env)
            }
            Expr::Call {
                callee,
                args,
                fails,
                suspends,
            } => {
                if *fails || *suspends {
                    return Err(Stop::Bail);
                }
                let f = match callee {
                    Callee::Direct { f, .. } => V::Fn(*f),
                    Callee::Indirect(c) => self.eval(c, env)?,
                    Callee::Op { handler, op, .. } => match self.eval(handler, env)? {
                        V::Handler(ops) => ops.get(*op).cloned().ok_or(Stop::Bail)?,
                        _ => return Err(Stop::Bail),
                    },
                };
                let mut vs = Vec::with_capacity(args.len());
                for a in args {
                    vs.push(self.eval(a, env)?);
                }
                self.apply(&f, vs)
            }
            Expr::Builtin { op, args, .. } => {
                let mut vs = Vec::with_capacity(args.len());
                for a in args {
                    vs.push(self.eval(a, env)?);
                }
                let v = self.builtin(*op, vs)?;
                debug_assert!(implemented(*op), "{op:?} is not in `implemented`");
                Ok(v)
            }
            Expr::Ctor { ctor, args, .. } => {
                let mut vs = Vec::with_capacity(args.len());
                for a in args {
                    vs.push(self.eval(a, env)?);
                }
                Ok(V::Ctor(*ctor, vs.into()))
            }
            Expr::Field { base, ctor, index } => match self.eval(base, env)? {
                V::Ctor(c, fs) if c == *ctor => fs.get(*index).cloned().ok_or(Stop::Bail),
                _ => Err(Stop::Bail),
            },
            Expr::Tuple(es) => {
                let mut vs = Vec::with_capacity(es.len());
                for a in es {
                    vs.push(self.eval(a, env)?);
                }
                Ok(if vs.is_empty() {
                    V::Unit
                } else {
                    V::Tup(vs.into())
                })
            }
            Expr::List { elems, tail, .. } => {
                let mut vs = Vec::with_capacity(elems.len());
                for a in elems {
                    vs.push(self.eval(a, env)?);
                }
                let mut list = match tail {
                    Some(t) => self.eval(t, env)?,
                    None => V::Nil,
                };
                for v in vs.into_iter().rev() {
                    list = V::Cons(Rc::new((v, list)));
                }
                Ok(list)
            }
            Expr::If { cond, then, else_ } => match self.eval(cond, env)? {
                V::B(true) => self.eval(then, env),
                V::B(false) => self.eval(else_, env),
                _ => Err(Stop::Bail),
            },
            Expr::Match { scrutinee, arms } => {
                let v = self.eval(scrutinee, env)?;
                for arm in arms {
                    if bind(self, &arm.pat, &v, env)? {
                        if let Some(g) = &arm.guard {
                            match self.eval(g, env)? {
                                V::B(true) => {}
                                V::B(false) => continue,
                                _ => return Err(Stop::Bail),
                            }
                        }
                        return self.eval(&arm.body, env);
                    }
                }
                Err(Stop::Bail)
            }
            Expr::Binary { op, ty, lhs, rhs } => {
                if matches!(op, BinOp::And | BinOp::Or) {
                    let l = self.eval(lhs, env)?;
                    return match (op, l) {
                        (BinOp::And, V::B(false)) => Ok(V::B(false)),
                        (BinOp::Or, V::B(true)) => Ok(V::B(true)),
                        (_, V::B(_)) => self.eval(rhs, env),
                        _ => Err(Stop::Bail),
                    };
                }
                let l = self.eval(lhs, env)?;
                let r = self.eval(rhs, env)?;
                binary(self, *op, *ty, l, r)
            }
            Expr::Unary { op, operand, .. } => match (op, self.eval(operand, env)?) {
                (UnOp::Neg, V::Int(a)) => Ok(V::Int(a.wrapping_neg())),
                (UnOp::Neg, V::I64(a)) => Ok(V::I64(a.wrapping_neg())),
                (UnOp::Neg, V::F(a)) => Ok(V::F(-a)),
                (UnOp::Not, V::B(a)) => Ok(V::B(!a)),
                _ => Err(Stop::Bail),
            },
            Expr::Lambda {
                params,
                body,
                suspends: false,
                ..
            } => {
                let free = self.free_of(e);
                let mut captured = Vec::with_capacity(free.len());
                for x in free.iter() {
                    captured.push((*x, env.get(x).cloned().ok_or(Stop::Bail)?));
                }
                self.closures = true;
                Ok(V::Clo(Rc::new(Clo {
                    params: params.as_slice() as *const [Local],
                    body: body.as_ref() as *const Expr,
                    captured,
                })))
            }
            Expr::Concat(parts) => {
                let mut out = String::new();
                for p in parts {
                    match p {
                        StrPart::Lit(s) => {
                            self.make_bytes(s.len())?;
                            out.push_str(s);
                        }
                        StrPart::Value(e, _) => {
                            let s: Rc<str> = match self.eval(e, env)? {
                                V::S(s) => s,
                                V::Int(i) => i.to_string().into(),
                                V::I64(i) => i.to_string().into(),
                                V::B(b) => if b { "True" } else { "False" }.into(),
                                _ => return Err(Stop::Bail),
                            };
                            self.make_bytes(s.len())?;
                            out.push_str(&s);
                        }
                    }
                }
                Ok(V::S(out.into()))
            }
            Expr::Loop { vars, inits, body } => {
                for (x, i) in vars.iter().zip(inits) {
                    let v = self.eval(i, env)?;
                    env.insert(*x, v);
                }
                loop {
                    self.loops.push(vars.as_slice() as *const [Local]);
                    let r = self.eval(body, env);
                    self.loops.pop();
                    match r {
                        Err(Stop::Recur(vs)) => {
                            for (x, v) in vars.iter().zip(vs) {
                                env.insert(*x, v);
                            }
                            self.tick()?;
                        }
                        other => return other,
                    }
                }
            }
            Expr::Provide { base, bindings } => {
                let mut table = match base {
                    Some(b) => match self.eval(b, env)? {
                        V::Ev(t) => (*t).clone(),
                        V::Unit => Vec::new(),
                        _ => return Err(Stop::Bail),
                    },
                    None => Vec::new(),
                };
                if bindings.is_empty() {
                    return Ok(if table.is_empty() {
                        V::Unit
                    } else {
                        V::Ev(Rc::new(table))
                    });
                }
                for (effect, h) in bindings {
                    let h = self.eval(h, env)?;
                    table.insert(0, (*effect, h));
                }
                Ok(V::Ev(Rc::new(table)))
            }
            Expr::Use { ctx, effect } => match self.eval(ctx, env)? {
                V::Ev(t) => t
                    .iter()
                    .find(|(e, _)| e == effect)
                    .map(|(_, h)| h.clone())
                    .ok_or(Stop::Bail),
                _ => Err(Stop::Bail),
            },
            Expr::Handler { ops, .. } => {
                let mut vs = Vec::with_capacity(ops.len());
                for op in ops {
                    vs.push(self.eval(op, env)?);
                }
                Ok(V::Handler(vs.into()))
            }
            // A binding with a release runs code however the `with` ends; it is left to run time.
            Expr::With { binds, body } => {
                for b in binds {
                    if b.release.is_some() {
                        return Err(Stop::Bail);
                    }
                    let v = self.eval(&b.value, env)?;
                    env.insert(b.var, v);
                }
                self.eval(body, env)
            }
            Expr::Recur(args) => {
                let mut vs = Vec::with_capacity(args.len());
                for (i, a) in args.iter().enumerate() {
                    vs.push(match self.set_own(a, &args[i + 1..], env)? {
                        Some(v) => v,
                        None => self.eval(a, env)?,
                    });
                }
                Err(Stop::Recur(vs))
            }
            _ => Err(Stop::Bail),
        }
    }

    /// Evaluates the argument `a` of a `recur` when it is `Array.set(x, i, v)` of a variable `x` of
    /// that loop which no argument after it (`rest`) reads: `x` gives up its array, so the write
    /// is in place when nothing else holds the array.
    fn set_own(&mut self, a: &Expr, rest: &[Expr], env: &mut Env) -> R<Option<V>> {
        let Expr::Builtin {
            op: Builtin::ArraySet,
            args,
            ..
        } = a
        else {
            return Ok(None);
        };
        let [Expr::Var(x), index, value] = args.as_slice() else {
            return Ok(None);
        };
        // SAFETY: the loop is being evaluated, so the expression that holds its variables lives.
        let own = self
            .loops
            .last()
            .is_some_and(|vars| unsafe { &**vars }.contains(x));
        if !own || rest.iter().any(|e| self.free_of(e).contains(x)) {
            return Ok(None);
        }
        self.tick()?;
        let index = self.eval(index, env)?;
        let value = self.eval(value, env)?;
        let array = env.take(x).ok_or(Stop::Bail)?;
        self.builtin(Builtin::ArraySet, vec![array, index, value])
            .map(Some)
    }

    /// Whether `v` is or holds a cell, through data, closures, handlers and evidence, a step for each
    /// part. A part that several others hold is visited once: the paths to it can be exponentially
    /// many.
    fn holds_cell(&mut self, v: &V) -> R<bool> {
        /// Whether this is the first visit of `part`. One that a single value holds has no other.
        fn first<T: ?Sized>(seen: &mut FxHashSet<*const ()>, part: &Rc<T>) -> bool {
            Rc::strong_count(part) == 1 || seen.insert(Rc::as_ptr(part).cast())
        }
        let mut seen = FxHashSet::default();
        let mut next = vec![v];
        while let Some(v) = next.pop() {
            self.tick()?;
            match v {
                V::Cell(_) => return Ok(true),
                V::Ctor(_, vs) | V::Tup(vs) | V::Handler(vs) if first(&mut seen, vs) => {
                    next.extend(vs.iter());
                }
                V::Arr(vs) if first(&mut seen, vs) => next.extend(vs.iter()),
                V::Cons(c) if first(&mut seen, c) => next.extend([&c.1, &c.0]),
                V::Ev(t) if first(&mut seen, t) => next.extend(t.iter().map(|(_, h)| h)),
                V::Clo(c) if first(&mut seen, c) => next.extend(c.captured.iter().map(|(_, v)| v)),
                _ => {}
            }
        }
        Ok(false)
    }

    /// The free variables of `e`, computed once per expression.
    fn free_of(&mut self, e: &Expr) -> Rc<[Local]> {
        let key = e as *const Expr;
        if let Some(f) = self.free.get(&key) {
            return f.clone();
        }
        let f: Rc<[Local]> = free_vars(e).into_iter().collect::<Vec<_>>().into();
        self.free.insert(key, f.clone());
        f
    }

    fn apply(&mut self, f: &V, args: Vec<V>) -> R<V> {
        match f {
            V::Fn(id) => {
                let func = &self.m.functions[*id];
                if func.external.is_some() || func.fails || func.suspends {
                    return Err(Stop::Bail);
                }
                if func.params.len() != args.len() {
                    return Err(Stop::Bail);
                }
                let id = *id;
                let recursive = *self
                    .recursive
                    .entry(id)
                    .or_insert_with(|| calls(&self.m.functions[id].body, id));
                let key = (recursive && !self.stateful)
                    .then(|| (id, args.iter().cloned().map(Key).collect::<Vec<_>>()));
                if let Some(v) = key.as_ref().and_then(|k| self.memo.get(k)) {
                    return Ok(v.clone());
                }
                let mut env: Env = func.params.iter().copied().zip(args).collect();
                let body: &Expr = &self.m.functions[id].body;
                let v = match self.eval(body, &mut env) {
                    Err(Stop::Recur(_)) => return Err(Stop::Bail),
                    other => other?,
                };
                if let Some(key) = key
                    && !self.stateful
                    && self.memo.len() < MAX_MEMO
                {
                    self.memo.insert(key, v.clone());
                }
                Ok(v)
            }
            V::Clo(c) => {
                // SAFETY: the lambda lives in the module or in the expression being evaluated,
                // both of which outlive the evaluation that made the closure (see `try_eval`).
                let (params, body) = unsafe { (&*c.params, &*c.body) };
                if params.len() != args.len() {
                    return Err(Stop::Bail);
                }
                let mut env: Env = c.captured.iter().cloned().collect();
                env.0.extend(params.iter().copied().zip(args));
                match self.eval(body, &mut env) {
                    Err(Stop::Recur(_)) => Err(Stop::Bail),
                    other => other,
                }
            }
            _ => Err(Stop::Bail),
        }
    }

    fn builtin(&mut self, op: Builtin, mut a: Vec<V>) -> R<V> {
        use Builtin::*;
        // The array is moved out of the arguments, so it is copied only when something else
        // holds it.
        if op == ArraySet {
            let (Some(v), Some(V::Int(i)), Some(V::Arr(mut a)), None) =
                (a.pop(), a.pop(), a.pop(), a.pop())
            else {
                return Err(Stop::Bail);
            };
            let i = usize::try_from(i).map_err(|_| Stop::Bail)?;
            if i >= a.len() {
                return Err(Stop::Bail);
            }
            if Rc::strong_count(&a) > 1 {
                self.copy(a.len())?;
            }
            Rc::make_mut(&mut a)[i] = v;
            return Ok(V::Arr(a));
        }
        let some = |v: V| -> R<V> {
            let id = self.m.option.ok_or(Stop::Bail)?;
            Ok(V::Ctor(
                CtorRef {
                    enum_id: id,
                    variant: OPTION_SOME,
                },
                vec![v].into(),
            ))
        };
        let none = || -> R<V> {
            let id = self.m.option.ok_or(Stop::Bail)?;
            Ok(V::Ctor(
                CtorRef {
                    enum_id: id,
                    variant: OPTION_NONE,
                },
                Vec::new().into(),
            ))
        };
        match (op, a.as_slice()) {
            (StringByteSize, [V::S(s)]) => {
                Ok(V::Int(i32::try_from(s.len()).map_err(|_| Stop::Bail)?))
            }
            // In ASCII text every byte is a grapheme cluster except that CR LF is one (spec
            // 16.2); anything else is left to the runtime's Unicode tables.
            (StringLength, [V::S(s)]) => {
                self.read(s.len())?;
                if !s.is_ascii() {
                    return Err(Stop::Bail);
                }
                let length = s.len() - s.matches("\r\n").count();
                Ok(V::Int(i32::try_from(length).map_err(|_| Stop::Bail)?))
            }
            (StringAppend, [V::S(x), V::S(y)]) => {
                self.make_bytes(x.len().saturating_add(y.len()))?;
                Ok(V::S(format!("{x}{y}").into()))
            }
            // The lengths alone tell that no part of a string is longer than it.
            (StringContains | StringStartsWith | StringEndsWith, [V::S(x), V::S(y)])
                if y.len() > x.len() =>
            {
                Ok(V::B(false))
            }
            (StringContains, [V::S(x), V::S(y)]) => {
                self.read(x.len())?;
                Ok(V::B(x.contains(&**y)))
            }
            (StringStartsWith, [V::S(x), V::S(y)]) => {
                self.read(y.len())?;
                Ok(V::B(x.starts_with(&**y)))
            }
            (StringEndsWith, [V::S(x), V::S(y)]) => {
                self.read(y.len())?;
                Ok(V::B(x.ends_with(&**y)))
            }
            (IntToString, [V::Int(i)]) => self.digits(&i.to_string()),
            (Int64ToString, [V::I64(i)]) => self.digits(&i.to_string()),
            (Int64FromInt, [V::Int(i)]) => Ok(V::I64(i64::from(*i))),
            (Int64ToInt, [V::I64(i)]) => Ok(V::Int(*i as i32)),
            (IntBitAnd, [V::Int(x), V::Int(y)]) => Ok(V::Int(x & y)),
            (IntBitOr, [V::Int(x), V::Int(y)]) => Ok(V::Int(x | y)),
            (IntBitXor, [V::Int(x), V::Int(y)]) => Ok(V::Int(x ^ y)),
            (IntBitNot, [V::Int(x)]) => Ok(V::Int(!x)),
            (Int64BitAnd, [V::I64(x), V::I64(y)]) => Ok(V::I64(x & y)),
            (Int64BitOr, [V::I64(x), V::I64(y)]) => Ok(V::I64(x | y)),
            (Int64BitXor, [V::I64(x), V::I64(y)]) => Ok(V::I64(x ^ y)),
            (Int64BitNot, [V::I64(x)]) => Ok(V::I64(!x)),
            (IntShiftLeft, [V::Int(x), V::Int(n)]) if *n >= 0 => Ok(V::Int(if *n >= 32 {
                0
            } else {
                x.wrapping_shl(*n as u32)
            })),
            (IntShiftRight, [V::Int(x), V::Int(n)]) if *n >= 0 => Ok(V::Int(if *n >= 32 {
                if *x < 0 { -1 } else { 0 }
            } else {
                x >> n
            })),
            (IntShiftRightUnsigned, [V::Int(x), V::Int(n)]) if *n >= 0 => Ok(V::Int(if *n >= 32 {
                0
            } else {
                ((*x as u32) >> n) as i32
            })),
            (Int64ShiftLeft, [V::I64(x), V::Int(n)]) if *n >= 0 => Ok(V::I64(if *n >= 64 {
                0
            } else {
                x.wrapping_shl(*n as u32)
            })),
            (Int64ShiftRight, [V::I64(x), V::Int(n)]) if *n >= 0 => Ok(V::I64(if *n >= 64 {
                if *x < 0 { -1 } else { 0 }
            } else {
                x >> n
            })),
            (Int64ShiftRightUnsigned, [V::I64(x), V::Int(n)]) if *n >= 0 => {
                Ok(V::I64(if *n >= 64 {
                    0
                } else {
                    ((*x as u64) >> n) as i64
                }))
            }
            (FloatFromInt, [V::Int(i)]) => Ok(V::F(f64::from(*i))),
            (CellNew, [v]) => {
                self.stateful = true;
                Ok(V::Cell(Rc::new(std::cell::RefCell::new(v.clone()))))
            }
            (CellGet, [V::Cell(c)]) => Ok(c.borrow().clone()),
            (CellSet, [V::Cell(c), v]) => {
                *c.borrow_mut() = v.clone();
                Ok(V::Unit)
            }
            (ArrayFromList, [l]) => {
                let mut n = 0;
                let mut rest = l;
                while let V::Cons(c) = rest {
                    self.tick()?;
                    n += 1;
                    rest = &c.1;
                }
                // Without the steps taken to count them.
                self.make(n * (FILLED - 1))?;
                Ok(V::Arr(Rc::new(list_vec(l)?)))
            }
            (ArrayToList, [V::Arr(a)]) => {
                self.make(a.len() as u64 * FILLED)?;
                Ok(vec_list(a))
            }
            (ArrayFill, [v, V::Int(n)]) => {
                let n = u32::try_from(*n).unwrap_or(0);
                self.make(u64::from(n) * FILLED)?;
                Ok(V::Arr(Rc::new(vec![v.clone(); n as usize])))
            }
            (ArraySize, [V::Arr(a)]) => Ok(V::Int(i32::try_from(a.len()).map_err(|_| Stop::Bail)?)),
            (ArrayGet, [V::Arr(a), V::Int(i)]) => {
                match usize::try_from(*i).ok().and_then(|i| a.get(i)) {
                    Some(v) => some(v.clone()),
                    None => none(),
                }
            }
            (ArrayGetOr, [V::Arr(a), V::Int(i), d]) => Ok(usize::try_from(*i)
                .ok()
                .and_then(|i| a.get(i))
                .cloned()
                .unwrap_or_else(|| d.clone())),
            (ArrayLoadUnchecked, [V::Arr(a), V::Int(i)]) => usize::try_from(*i)
                .ok()
                .and_then(|i| a.get(i))
                .cloned()
                .ok_or(Stop::Bail),
            (ArraySlice, [V::Arr(a), V::Int(from), V::Int(to)]) => {
                let at = |i: i32| usize::try_from(i).map_or(0, |i| i.min(a.len()));
                let (from, to) = (at(*from), at(*to));
                self.copy(to.saturating_sub(from))?;
                Ok(V::Arr(Rc::new(
                    a.get(from..to).map_or_else(Vec::new, <[V]>::to_vec),
                )))
            }
            (ArrayMapRange, [V::Int(lo), V::Int(hi), f]) => {
                let n = hi.checked_sub(*lo).ok_or(Stop::Bail)?;
                if n > MAX_RANGE {
                    return Err(Stop::Bail);
                }
                (*lo..*hi)
                    .map(|i| self.apply(f, vec![V::Int(i)]))
                    .collect::<R<Vec<V>>>()
                    .map(|vs| V::Arr(Rc::new(vs)))
            }
            _ => Err(Stop::Bail),
        }
    }
}

/// Whether [`Interp::builtin`] has a value for some arguments of `op`.
fn implemented(op: Builtin) -> bool {
    use Builtin::*;
    matches!(
        op,
        StringByteSize
            | StringLength
            | StringAppend
            | StringContains
            | StringStartsWith
            | StringEndsWith
            | IntToString
            | Int64ToString
            | Int64FromInt
            | Int64ToInt
            | IntBitAnd
            | IntBitOr
            | IntBitXor
            | IntBitNot
            | Int64BitAnd
            | Int64BitOr
            | Int64BitXor
            | Int64BitNot
            | IntShiftLeft
            | IntShiftRight
            | IntShiftRightUnsigned
            | Int64ShiftLeft
            | Int64ShiftRight
            | Int64ShiftRightUnsigned
            | FloatFromInt
            | CellNew
            | CellGet
            | CellSet
            | ArrayFromList
            | ArrayToList
            | ArrayFill
            | ArraySize
            | ArrayGet
            | ArrayGetOr
            | ArrayLoadUnchecked
            | ArraySlice
            | ArrayMapRange
            | ArraySet
    )
}

fn lit(it: &mut Interp<'_>, l: &Lit) -> R<V> {
    Ok(match l {
        Lit::Int(i) => V::Int(*i),
        Lit::Int64(i) => V::I64(*i),
        Lit::Float(f) => V::F(*f),
        Lit::Bool(b) => V::B(*b),
        Lit::String(s) => {
            // The literal is in the module or in the expression being evaluated, and neither
            // changes nor moves during the evaluation (see `try_eval`).
            let key: *const String = s;
            if let Some(string) = it.literals.get(&key) {
                return Ok(V::S(string.clone()));
            }
            it.make_bytes(s.len())?;
            let string: Rc<str> = s.as_str().into();
            it.literals.insert(key, string.clone());
            V::S(string)
        }
        Lit::Unit => V::Unit,
        // The evaluator has no unsigned values: an expression that reaches one is left to run.
        Lit::UInt8(_) | Lit::UInt(_) | Lit::UInt64(_) => return Err(Stop::Bail),
    })
}

fn list_vec(mut l: &V) -> R<Vec<V>> {
    let mut out = Vec::new();
    loop {
        match l {
            V::Nil => return Ok(out),
            V::Cons(c) => {
                out.push(c.0.clone());
                l = &c.1;
            }
            _ => return Err(Stop::Bail),
        }
    }
}

fn vec_list(a: &[V]) -> V {
    let mut l = V::Nil;
    for v in a.iter().rev() {
        l = V::Cons(Rc::new((v.clone(), l)));
    }
    l
}

/// Matches `v` against `p`, binding into `env`.
fn bind(it: &mut Interp<'_>, p: &Pat, v: &V, env: &mut Env) -> R<bool> {
    Ok(match (p, v) {
        (Pat::Wild, _) => true,
        (Pat::Bind(x), _) => {
            env.insert(*x, v.clone());
            true
        }
        (Pat::Lit(l), v) => {
            let l = lit(it, l)?;
            equal(it, &l, v)?
        }
        (Pat::Ctor { ctor, fields }, V::Ctor(c, fs)) => {
            if ctor != c {
                return Ok(false);
            }
            if fields.len() != fs.len() {
                return Err(Stop::Bail);
            }
            for (p, v) in fields.iter().zip(fs.iter()) {
                if !bind(it, p, v, env)? {
                    return Ok(false);
                }
            }
            true
        }
        (Pat::Tuple(ps), V::Tup(vs)) => {
            if ps.len() != vs.len() {
                return Err(Stop::Bail);
            }
            for (p, v) in ps.iter().zip(vs.iter()) {
                if !bind(it, p, v, env)? {
                    return Ok(false);
                }
            }
            true
        }
        (Pat::Tuple(ps), V::Unit) if ps.is_empty() => true,
        (Pat::List { elems, rest }, _) => {
            let mut cur = v;
            for p in elems {
                match cur {
                    V::Cons(c) => {
                        if !bind(it, p, &c.0, env)? {
                            return Ok(false);
                        }
                        cur = &c.1;
                    }
                    V::Nil => return Ok(false),
                    _ => return Err(Stop::Bail),
                }
            }
            match rest {
                Some(r) => bind(it, r, cur, env)?,
                None => match cur {
                    V::Nil => true,
                    V::Cons(_) => false,
                    _ => return Err(Stop::Bail),
                },
            }
        }
        _ => return Err(Stop::Bail),
    })
}

/// Structural equality, a step for each part that is compared; a closure, a function or an array
/// stops the interpreter.
fn equal(it: &mut Interp<'_>, a: &V, b: &V) -> R<bool> {
    it.tick()?;
    Ok(match (a, b) {
        (V::Int(x), V::Int(y)) => x == y,
        (V::I64(x), V::I64(y)) => x == y,
        (V::F(x), V::F(y)) => x == y,
        (V::B(x), V::B(y)) => x == y,
        (V::S(x), V::S(y)) => {
            if x.len() == y.len() {
                it.read(x.len())?;
            }
            x == y
        }
        (V::Unit, V::Unit) | (V::Nil, V::Nil) => true,
        (V::Nil, V::Cons(_)) | (V::Cons(_), V::Nil) => false,
        (V::Cons(x), V::Cons(y)) => equal(it, &x.0, &y.0)? && equal(it, &x.1, &y.1)?,
        (V::Ctor(c, xs), V::Ctor(d, ys)) => {
            if c != d {
                return Ok(false);
            }
            for (x, y) in xs.iter().zip(ys.iter()) {
                if !equal(it, x, y)? {
                    return Ok(false);
                }
            }
            true
        }
        (V::Tup(xs), V::Tup(ys)) => {
            for (x, y) in xs.iter().zip(ys.iter()) {
                if !equal(it, x, y)? {
                    return Ok(false);
                }
            }
            true
        }
        _ => return Err(Stop::Bail),
    })
}

fn binary(it: &mut Interp<'_>, op: BinOp, ty: OpTy, l: V, r: V) -> R<V> {
    use BinOp::*;
    Ok(match (ty, l, r) {
        (OpTy::Int, V::Int(a), V::Int(b)) => match op {
            Add => V::Int(a.wrapping_add(b)),
            Sub => V::Int(a.wrapping_sub(b)),
            Mul => V::Int(a.wrapping_mul(b)),
            Div if b == 0 => return Err(Stop::Bail),
            Div => V::Int(a.wrapping_div(b)),
            Rem if b == 0 => return Err(Stop::Bail),
            Rem => V::Int(a.wrapping_rem(b)),
            Eq => V::B(a == b),
            Ne => V::B(a != b),
            Lt => V::B(a < b),
            Le => V::B(a <= b),
            Gt => V::B(a > b),
            Ge => V::B(a >= b),
            And | Or => return Err(Stop::Bail),
        },
        (OpTy::Int64, V::I64(a), V::I64(b)) => match op {
            Add => V::I64(a.wrapping_add(b)),
            Sub => V::I64(a.wrapping_sub(b)),
            Mul => V::I64(a.wrapping_mul(b)),
            Div if b == 0 => return Err(Stop::Bail),
            Div => V::I64(a.wrapping_div(b)),
            Rem if b == 0 => return Err(Stop::Bail),
            Rem => V::I64(a.wrapping_rem(b)),
            Eq => V::B(a == b),
            Ne => V::B(a != b),
            Lt => V::B(a < b),
            Le => V::B(a <= b),
            Gt => V::B(a > b),
            Ge => V::B(a >= b),
            And | Or => return Err(Stop::Bail),
        },
        (OpTy::Float, V::F(a), V::F(b)) => match op {
            Add => V::F(a + b),
            Sub => V::F(a - b),
            Mul => V::F(a * b),
            Div => V::F(a / b),
            Rem => V::F(a % b),
            Eq => V::B(a == b),
            Ne => V::B(a != b),
            Lt => V::B(a < b),
            Le => V::B(a <= b),
            Gt => V::B(a > b),
            Ge => V::B(a >= b),
            And | Or => return Err(Stop::Bail),
        },
        (OpTy::Bool | OpTy::String | OpTy::Structural, a, b) => match op {
            Eq => V::B(equal(it, &a, &b)?),
            Ne => V::B(!equal(it, &a, &b)?),
            _ => match (a, b) {
                (V::S(x), V::S(y)) => {
                    it.read(x.len().min(y.len()))?;
                    match op {
                        Lt => V::B(x.as_bytes() < y.as_bytes()),
                        Le => V::B(x.as_bytes() <= y.as_bytes()),
                        Gt => V::B(x.as_bytes() > y.as_bytes()),
                        Ge => V::B(x.as_bytes() >= y.as_bytes()),
                        _ => return Err(Stop::Bail),
                    }
                }
                _ => return Err(Stop::Bail),
            },
        },
        _ => return Err(Stop::Bail),
    })
}

/// The variables `e` reads that it does not bind itself (locals are unique in a module).
fn free_vars(e: &Expr) -> FxHashSet<Local> {
    let mut used = FxHashSet::default();
    let mut bound = FxHashSet::default();
    collect(e, &mut used, &mut bound);
    used.retain(|x| !bound.contains(x));
    used
}

fn collect(e: &Expr, used: &mut FxHashSet<Local>, bound: &mut FxHashSet<Local>) {
    match e {
        Expr::Var(x) => {
            used.insert(*x);
        }
        Expr::Let { var, .. } => {
            bound.insert(*var);
        }
        Expr::Lambda { params, .. } => bound.extend(params.iter().copied()),
        Expr::Loop { vars, .. } => bound.extend(vars.iter().copied()),
        Expr::Match { arms, .. } | Expr::Escape { arms, .. } => {
            for arm in arms {
                pat_binds(&arm.pat, bound);
            }
        }
        Expr::With { binds, .. } => {
            for b in binds {
                bound.insert(b.var);
            }
        }
        _ => {}
    }
    e.for_each_child(&mut |c| collect(c, used, bound));
}

fn pat_binds(p: &Pat, bound: &mut FxHashSet<Local>) {
    match p {
        Pat::Bind(x) => {
            bound.insert(*x);
        }
        Pat::Ctor { fields: ps, .. } | Pat::Tuple(ps) => {
            ps.iter().for_each(|p| pat_binds(p, bound))
        }
        Pat::List { elems, rest } => {
            elems.iter().for_each(|p| pat_binds(p, bound));
            if let Some(r) = rest {
                pat_binds(r, bound);
            }
        }
        Pat::Wild | Pat::Lit(_) => {}
    }
}

/// Whether evaluating `e` could be worth doing at compile time: it calls something or loops.
fn has_work(e: &Expr) -> bool {
    if matches!(
        e,
        Expr::Call { .. } | Expr::Loop { .. } | Expr::Builtin { .. } | Expr::Concat(_)
    ) {
        return true;
    }
    if matches!(e, Expr::Lambda { .. }) {
        return false;
    }
    let mut found = false;
    e.for_each_child(&mut |c| found |= has_work(c));
    found
}

/// Writes `v` as an expression of type `ty`, within `budget` nodes.
fn reify(m: &Module, v: &V, ty: TypeId, budget: &mut usize) -> Option<Expr> {
    if *budget == 0 {
        return None;
    }
    *budget -= 1;
    let t = m.ty(ty).clone();
    Some(match (v, t) {
        (V::Int(i), Type::Int) => Expr::Lit(Lit::Int(*i)),
        (V::I64(i), Type::Int64) => Expr::Lit(Lit::Int64(*i)),
        (V::F(f), Type::Float) => Expr::Lit(Lit::Float(*f)),
        (V::B(b), Type::Bool) => Expr::Lit(Lit::Bool(*b)),
        (V::S(s), Type::String) => {
            *budget = budget.checked_sub(s.len() / BYTES_PER_NODE)?;
            Expr::Lit(Lit::String(s.to_string()))
        }
        (V::Unit, Type::Unit) => Expr::Lit(Lit::Unit),
        (V::Tup(vs), Type::Tuple(ts)) if vs.len() == ts.len() => {
            let mut es = Vec::with_capacity(vs.len());
            for (v, t) in vs.iter().zip(ts) {
                es.push(reify(m, v, t, budget)?);
            }
            Expr::Tuple(es)
        }
        (V::Ctor(c, vs), Type::Enum(id, args)) if c.enum_id == id => {
            let def = m.variant(*c);
            if def.tys.len() != vs.len() {
                return None;
            }
            let mut es = Vec::with_capacity(vs.len());
            for (v, &ft) in vs.iter().zip(&def.tys) {
                let ft = match m.ty(ft) {
                    Type::Param(i) => *args.get(*i)?,
                    _ if mentions_param(m, ft) => return None,
                    _ => ft,
                };
                es.push(reify(m, v, ft, budget)?);
            }
            Expr::Ctor {
                ctor: *c,
                ty_args: args,
                args: es,
            }
        }
        (V::Nil | V::Cons(_), Type::List(elem)) => {
            let mut es = Vec::new();
            let mut rest = v;
            while let V::Cons(c) = rest {
                es.push(reify(m, &c.0, elem, budget)?);
                rest = &c.1;
            }
            Expr::List {
                elem,
                elems: es,
                tail: None,
            }
        }
        _ => return None,
    })
}

fn mentions_param(m: &Module, ty: TypeId) -> bool {
    match m.ty(ty) {
        Type::Param(_) => true,
        Type::Array(t) | Type::List(t) | Type::Cell(t) => mentions_param(m, *t),
        Type::Tuple(ts) | Type::Enum(_, ts) | Type::Handler(_, ts) => {
            ts.iter().any(|t| mentions_param(m, *t))
        }
        // A set type argument (`Item[{R}]`) names its parameters in the summary.
        Type::Set(s) => !s.params.is_empty(),
        Type::Fn(_) => true,
        _ => false,
    }
}

/// Runs the pass on every function of the monomorphic module `m`. Returns the expressions it
/// replaced and the bindings it removed.
pub(crate) fn ceval(m: &mut Module) -> u32 {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("emela-ceval".into())
            .stack_size(STACK)
            .spawn_scoped(scope, || ceval_on_this_thread(m))
            .map_or(0, |h| {
                h.join().unwrap_or_else(|p| std::panic::resume_unwind(p))
            })
    })
}

fn ceval_on_this_thread(m: &mut Module) -> u32 {
    let snapshot = m.clone();
    let mut cx = Cx {
        snapshot: &snapshot,
        fuel: FUEL,
        count: 0,
        no_value: FxHashMap::default(),
        sites: Vec::new(),
    };
    super::each_body(m, &mut |m, body| {
        let mut known = Known::default();
        walk(&mut cx, m, body, &mut known);
    });
    cx.count
}

/// The state of the pass over one module.
struct Cx<'s> {
    snapshot: &'s Module,
    fuel: u64,
    count: u32,
    /// Whether a call of each function gives no value ([`Cx::gives_no_value`]).
    no_value: FxHashMap<FnId, bool>,
    /// The copies of the evaluated expressions in which closures were made: a closure points into
    /// the expression it was made in, so the copy lives as long as the pass, longer than every
    /// value that may hold the closure. A boxed expression does not move when the vector grows.
    // The box is what keeps the address: an `Expr` stored inline would move when the vector grows.
    #[allow(clippy::vec_box)]
    sites: Vec<Box<Expr>>,
}

impl Cx<'_> {
    /// Whether the evaluation of `e` gives no value, whatever the values of its variables are: every
    /// way through it comes to something that the interpreter does not go past, or to a `recur`.
    /// Evaluating the rest of `e` would then only take fuel, and take it again when the pass comes
    /// to the parts of `e`.
    ///
    /// What has a value is up to the interpreter ([`Interp::eval_inner`]). This only has to be right
    /// when it says that there is none, so it says so of what is listed here and of nothing else.
    fn has_no_value(&mut self, e: &Expr) -> bool {
        match e {
            Expr::Lambda { suspends, .. } => *suspends,
            Expr::Recur(_)
            | Expr::Assert(_)
            | Expr::Fail(_)
            | Expr::Escape { .. }
            | Expr::Fiber { .. } => true,
            Expr::If { cond, then, else_ } => {
                self.has_no_value(cond) || (self.has_no_value(then) && self.has_no_value(else_))
            }
            Expr::Match { scrutinee, arms } => {
                self.has_no_value(scrutinee) || arms.iter().all(|arm| self.has_no_value(&arm.body))
            }
            Expr::Binary {
                op: BinOp::And | BinOp::Or,
                lhs,
                ..
            } => self.has_no_value(lhs),
            Expr::With { binds, .. } if binds.iter().any(|b| b.release.is_some()) => true,
            Expr::Builtin { op, .. } if !implemented(*op) => true,
            Expr::Call {
                callee,
                fails,
                suspends,
                ..
            } if *fails
                || *suspends
                || matches!(callee, Callee::Direct { f, .. } if self.gives_no_value(*f)) =>
            {
                true
            }
            _ => {
                let mut found = false;
                e.for_each_child(&mut |c| found = found || self.has_no_value(c));
                found
            }
        }
    }

    /// Whether a call of `f` gives no value ([`Self::has_no_value`]).
    fn gives_no_value(&mut self, f: FnId) -> bool {
        if let Some(&answer) = self.no_value.get(&f) {
            return answer;
        }
        // The answer for a call of `f` inside `f`: it is not known yet.
        self.no_value.insert(f, false);
        let func = &self.snapshot.functions[f];
        let answer =
            func.external.is_some() || func.fails || func.suspends || self.has_no_value(&func.body);
        self.no_value.insert(f, answer);
        answer
    }
}

/// Evaluates `e` with the known values, within the remaining fuel.
fn try_eval(cx: &mut Cx<'_>, e: &Expr, known: &Known) -> Option<V> {
    if cx.fuel == 0 || cx.has_no_value(e) {
        return None;
    }
    let free = free_vars(e);
    if free.iter().any(|x| !known.contains_key(x)) {
        return None;
    }
    // The closures made during the evaluation point into `site` and into `snapshot`, and the value
    // may hold some of them, so `site` then stays in `cx.sites`. The pass does not go into an
    // expression that has a value, so together they are no larger than the module.
    let site = Box::new(e.clone());
    let mut it = Interp {
        m: cx.snapshot,
        fuel: cx.fuel,
        depth: 0,
        memo: FxHashMap::default(),
        free: FxHashMap::default(),
        literals: FxHashMap::default(),
        loops: Vec::new(),
        recursive: FxHashMap::default(),
        stateful: false,
        closures: false,
    };
    let mut env: Env = free.iter().map(|x| (*x, known[x].clone())).collect();
    let r = it.eval(&site, &mut env).and_then(|v| {
        // State made during this evaluation must not outlive it: a later evaluation could change it
        // at compile time while the program changes its own copy at run time. So the known values
        // hold no cell, and one can be here only if it was made now.
        if it.stateful && it.holds_cell(&v)? {
            return Err(Stop::Bail);
        }
        Ok(v)
    });
    cx.fuel = it.fuel;
    let closures = it.closures;
    drop(env);
    drop(it);
    let v = r.ok()?;
    if closures {
        cx.sites.push(site);
    }
    Some(v)
}

fn type_of(m: &Module, e: &Expr) -> TypeId {
    let mut typer = crate::Typer::new(m);
    typer.type_of(e)
}

fn walk(cx: &mut Cx<'_>, m: &mut Module, e: &mut Expr, known: &mut Known) {
    if cx.fuel == 0 {
        return;
    }
    match e {
        Expr::Let { var, value, body } => {
            let var = *var;
            match try_eval(cx, value, known) {
                Some(v) => {
                    if has_work(value) {
                        let ty = m.locals[var].ty;
                        let mut budget = MAX_NODES;
                        if let Some(c) = reify(m, &v, ty, &mut budget) {
                            **value = c;
                            cx.count += 1;
                        }
                    }
                    known.insert(var, v);
                }
                None => walk_parts(cx, m, value, known),
            }
            walk(cx, m, body, known);
            if known.contains_key(&var) && crate::opt::reduce::subst::use_count(body, var) == 0 {
                let body = std::mem::replace(body.as_mut(), Expr::Lit(Lit::Unit));
                *e = body;
                cx.count += 1;
            }
        }
        Expr::Lambda { .. } => walk_parts(cx, m, e, known),
        _ => {
            if has_work(e)
                && let Some(v) = try_eval(cx, e, known)
            {
                let ty = type_of(m, e);
                let mut budget = MAX_NODES;
                if let Some(c) = reify(m, &v, ty, &mut budget) {
                    *e = c;
                    cx.count += 1;
                }
                // A value with no constant form: its parts were just evaluated as part of it, and
                // evaluating them again one by one would repeat the work.
                return;
            }
            walk_parts(cx, m, e, known);
        }
    }
}

/// Walks the parts of `e`, which has no value as a whole.
fn walk_parts(cx: &mut Cx<'_>, m: &mut Module, e: &mut Expr, known: &mut Known) {
    match e {
        Expr::Let { .. } => walk(cx, m, e, known),
        _ => e.for_each_child_mut_compat(&mut |c| walk(cx, m, c, known)),
    }
}

trait ChildrenMut {
    fn for_each_child_mut_compat(&mut self, f: &mut dyn FnMut(&mut Expr));
}

impl ChildrenMut for Expr {
    fn for_each_child_mut_compat(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        crate::tail::for_each_child_mut(self, &mut |c| f(c));
    }
}

/// Whether `e` calls `f` directly.
fn calls(e: &Expr, f: FnId) -> bool {
    if matches!(e, Expr::Call { callee: Callee::Direct { f: g, .. }, .. } if *g == f) {
        return true;
    }
    let mut found = false;
    e.for_each_child(&mut |c| found |= calls(c, f));
    found
}
