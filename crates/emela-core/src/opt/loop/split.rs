//! Loop variables that are an `Option` of numbers, a tuple or a record, held as their tag and
//! fields, or their fields.
//!
//! ```text
//! loop (best = None) {                        loop (some = false, at = 0, low = 0.0) {
//!   … match best {                              … if some {
//!       Some((at, low)) -> … recur(best)              … recur(some, at, low)
//!       None -> recur(Some((i, d)))      →          } else { recur(true, i, d) }
//!     }                                         }
//!   … best                                      … if some { Some((at, low)) } else { None }
//! }                                           }
//! ```
//!
//! A fold that looks for the best element keeps it in an `Option`, and each better element makes a
//! new one: a block for the `Some`, and on some targets one for the tuple inside. The loop reads it
//! back in the next iteration through the reference. With the rewrite the loop holds a flag and
//! numbers, and the `Option` is made once, when the loop ends.
//!
//! A tuple or a record is held as its fields in the same way:
//!
//! ```text
//! loop (at = (xs, 0)) {                       loop (rest = xs, n = 0) {
//!   match at {                                  match rest {
//!     ([], n) -> n                       →        [] -> n
//!     ([_, ..t], n) -> recur((t, n + 1))          [_, ..t] -> recur(t, n + 1)
//!   }                                           }
//! }                                           }
//! ```
//!
//! # Contract
//!
//! ```text
//! Rule ID: loop.split_var
//! Theory: a value of a sum of products is its tag and its fields
//! Equation: loop (x = K(e)) { B } → loop (t = tag K, y… = e…) { B' }, where B' is B with every
//!           `match x` a test of t, every `Recur(K'(e'))` a `Recur(tag K', e'…)`, and x built
//!           again from t and y… where a path that leaves the loop reads it. A product has no t,
//!           and a `match` on it is a `match` on the one field that decides which arm is taken.
//! Preconditions: the type of x is a sum, an enum with two variants whose fields are numbers,
//!                `Bool`s, or tuples and records of them, at most [`MAX_FIELDS`] in all; or a
//!                product, a tuple or a record whose fields hold no finalizer. The init of a sum is
//!                a constructor of variables and literals, or a variable bound to one. That of a
//!                product is a constructor, a variable that only the loop reads, bound to a
//!                constructor of variables and constants in the same lambda and loop body, or any
//!                other variable p. The loop then runs in `match p { K(y…) -> … }`, and no path
//!                that leaves it reads whole the x that the iteration started with. On a path that
//!                continues the loop, x is only matched or passed to the next iteration in its own
//!                place, and what is passed there is x or a constructor on every branch. At least
//!                one branch makes a constructor with fields: otherwise there is nothing to gain.
//!                The loop has at most [`MAX_LOOP_VARS`] variables after.
//! Postconditions: x is no longer bound and no read of it is left. For a sum, the loop has one
//!                 variable for the tag and one for each number of each variant. A number of the
//!                 variant that x is not in holds zero, and nothing reads it. For a product, it has
//!                 one for each field, and splits those that the rule applies to. A second run
//!                 changes nothing.
//! Preserves: evaluation order, effects, failures, suspension points, and the order and count of
//!            the releases of `with`. What follows the choice of the next value (the rest of the
//!            iteration, up to the `Recur`) is copied into the branches that make the choice, so it
//!            runs after them as before, and only one copy runs. The arguments of the `Recur` that
//!            were evaluated before the choice are bound before it; a product that goes straight to
//!            the `Recur` is evaluated there, after arguments that have no effect. The fields are
//!            plain data: they own no finalizer, and values have no identity, so an equal value
//!            built later cannot be told apart. A branch that binds a value that may hold a
//!            finalizer, itself or in its fields, gives up, because the copied code would run
//!            inside the scope of that value.
//! Allocation: never more than one value per run of the loop above what the source makes in the
//!             loop and its init. A value from outside is left alone where the loop may give it
//!             back for this reason: a short loop that passes it through would allocate at each
//!             exit.
//! Deopt: anything else is left alone: x read whole on a path that continues (it would be built in
//!        every iteration), or inside a lambda, a handler or a `with` (it would be captured); a
//!        next value from a call; a literal inside the pattern of a field of a sum; a `match` on a
//!        product that more than one field decides; more than [`MAX_COPIED`] expressions to copy.
//!        Like the other loop transformations, a refusal is not counted in `Stats::deopt`.
//! Budget: the copies count against [`MAX_COPIED`] for one loop variable.
//! Measures: [`crate::opt::Stats::split_vars`]; a fold with an `Option`, a tuple or a record as
//!           accumulator.
//! ```
//!
//! The rule runs after the reductions of the sweep, which put the step of a fold into the loop and
//! reduce the matches of constructors that are known.

use std::cell::Cell;

use rustc_hash::FxHashMap;

use crate::ir::{Arm, CtorRef, Expr, Lit, Local, Module, Pat, Type, TypeId};
use crate::opt::analysis::effect;
use crate::opt::analysis::uses::{self, UseCounts};
use crate::opt::reduce::may_hold_finalizer;
use crate::opt::reduce::subst::{fresh_like, freshen, rename, size, use_count};
use crate::opt::{PassStats, each_body};

/// The most numbers one loop variable becomes, in both variants together. Eight hold two points and
/// a pair of numbers; a value with more is better kept in memory than in as many registers.
const MAX_FIELDS: usize = 8;

/// How deep tuples and records may nest in a field. It also ends the walk of a recursive type.
const MAX_TYPE_DEPTH: usize = 4;

/// The most variables a loop may have after a split. Each is a register, or a slot of the frame of
/// a loop that suspends. It also ends the split of a record that has itself as a field.
const MAX_LOOP_VARS: usize = 24;

/// The most expressions one rewrite may copy: the arms that both variants reach, and the rest of
/// the iteration in each branch that chooses the next value.
const MAX_COPIED: u32 = 192;

/// Splits the loop variables of every loop in every function body.
///
/// See the module docs for the contract.
pub(in crate::opt) fn split_vars(m: &mut Module) -> PassStats {
    let mut stats = PassStats::default();
    each_body(m, &mut |m, body| {
        let uses = uses::of_body(body);
        rewrite(m, body, &uses, &mut MadeVars::default(), &mut stats);
    });
    stats
}

#[derive(Clone)]
struct Made {
    value: Expr,
    read_once: bool,
}

/// The variables in scope that are bound to a constructor. The unswitch copies a loop into both
/// branches of an `if`, which may then bind one variable to different values.
type MadeVars = FxHashMap<Local, Made>;

/// `made` inside a body that may run many times, and would make a value from outside each time.
fn repeated(made: &MadeVars) -> MadeVars {
    let mut made = made.clone();
    made.values_mut().for_each(|made| made.read_once = false);
    made
}

fn rewrite(
    m: &mut Module,
    e: &mut Expr,
    uses: &UseCounts,
    made: &mut MadeVars,
    stats: &mut PassStats,
) {
    match e {
        Expr::Let { var, value, body } => {
            rewrite(m, value, uses, made, stats);
            let is_made = matches!(**value, Expr::Ctor { .. } | Expr::Tuple(_))
                && is_made_of(value, &is_free);
            let new = is_made.then(|| Made {
                value: (**value).clone(),
                read_once: uses.get(var) == Some(&1),
            });
            let outer = set(made, *var, new);
            rewrite(m, body, uses, made, stats);
            set(made, *var, outer);
        }
        Expr::Lambda { body, .. } => rewrite(m, body, uses, &mut repeated(made), stats),
        Expr::Loop { inits, body, .. } => {
            for init in inits {
                rewrite(m, init, uses, made, stats);
            }
            rewrite(m, body, uses, &mut repeated(made), stats);
        }
        _ => crate::tail::for_each_child_mut(e, &mut |c| rewrite(m, c, uses, made, stats)),
    }
    let Expr::Loop { vars, inits, body } = e else {
        return;
    };
    let mut around = Vec::new();
    let mut slot = 0;
    while slot < vars.len() {
        if split(m, vars, inits, body, slot, made, &mut around).is_some() {
            stats.split_vars += 1;
            // A variable before this one may have been passed to it, which its own rewrite refuses.
            slot = 0;
        } else {
            slot += 1;
        }
    }
    if !around.is_empty() {
        let split = std::mem::replace(e, Expr::Lit(Lit::Unit));
        *e = bind_all(around, split);
    }
}

/// Binds `var` in `made`, or takes it out, and returns what it was bound to.
fn set(made: &mut MadeVars, var: Local, new: Option<Made>) -> Option<Made> {
    match new {
        Some(new) => made.insert(var, new),
        None => made.remove(&var),
    }
}

/// Splits the variable at `slot`, or leaves the loop as it is. `around` gets the `match` that takes
/// an init from outside apart before the loop.
fn split(
    m: &mut Module,
    vars: &mut Vec<Local>,
    inits: &mut Vec<Expr>,
    body: &mut Expr,
    slot: usize,
    made: &MadeVars,
    around: &mut Vec<Bind>,
) -> Option<()> {
    let var = vars[slot];
    let ty = m.locals[var].ty;
    let shape = Shape::of(m, ty)?;
    let hint = m.locals[var].hint.clone();
    let mut new_vars = Vec::new();
    let mut new_inits = Vec::new();
    let mut env = Env::default();
    let mut outside = None;
    match &shape {
        Shape::Sum(tys) => {
            let init = match &inits[slot] {
                Expr::Var(x) => &made.get(x)?.value,
                init => init,
            };
            let Expr::Ctor { ctor, args, .. } = init else {
                return None;
            };
            if !is_made_of(init, &is_atom) {
                return None;
            }
            let mut init_parts = Vec::new();
            for (arg, &ty) in args.iter().zip(&tys[ctor.variant]) {
                atomic_part(m, arg, ty, &mut init_parts)?;
            }
            let tag = m.local(&format!("{hint}_tag"), TypeId::BOOL);
            new_vars.push(tag);
            new_inits.push(is_first(ctor.variant));
            let mut fields = [Vec::new(), Vec::new()];
            for (variant, tys) in tys.iter().enumerate() {
                let start = new_vars.len();
                for &ty in tys {
                    let part = m.part(ty, &mut |m, ty| {
                        let x = m.local(&hint, ty);
                        new_vars.push(x);
                        Expr::Var(x)
                    });
                    fields[variant].push(part);
                }
                if variant == ctor.variant {
                    new_inits.append(&mut init_parts);
                } else {
                    for &x in &new_vars[start..] {
                        new_inits.push(zero(m, m.locals[x].ty)?);
                    }
                }
            }
            let tag = Expr::Var(tag);
            env.whole.insert(var, Split { tag, fields });
        }
        Shape::Product(tys) => {
            let mut fields = |vars: &mut Vec<Local>| {
                vars.extend(tys.iter().map(|&ty| m.local(&hint, ty)));
                let parts = vars.iter().map(|&x| Part::Atom(Expr::Var(x)));
                Part::Product(ty, parts.collect())
            };
            env.parts.insert(var, fields(&mut new_vars));
            let init = match &inits[slot] {
                Expr::Var(x) => made
                    .get(x)
                    .filter(|made| made.read_once)
                    .map_or(&inits[slot], |made| &made.value),
                init => init,
            };
            match init {
                Expr::Ctor { args, .. } | Expr::Tuple(args) => new_inits.clone_from(args),
                Expr::Var(x) => {
                    let mut taken = Vec::new();
                    let pat = fields(&mut taken).pattern(m);
                    outside = Some(Bind::Take(*x, pat));
                    new_inits.extend(taken.into_iter().map(Expr::Var));
                }
                _ => return None,
            }
        }
    }
    if vars.len() - 1 + new_vars.len() > MAX_LOOP_VARS {
        return None;
    }

    let mut splitter = Splitter {
        m,
        ty,
        shape: &shape,
        slot,
        vars,
        new_vars: &new_vars,
        dirty: None,
        copied: 0,
        gained: false,
        rebuilt: false,
    };
    let mut new_body = splitter.go(body.clone(), &env, Mode::Tail)?;
    if !splitter.gained {
        return None;
    }
    if outside.is_some() && splitter.rebuilt {
        // Rebuilding an outside value on a zero-iteration exit would allocate where the source
        // did not. For a pure numeric/Bool product (holding no references or arrays), track a
        // `changed: Bool` flag so an unmodified exit returns the original value with zero
        // allocations while mutated turns keep every field in registers.
        let (Some(Bind::Take(orig_x, _)), Shape::Product(tys)) = (&outside, &shape) else {
            return None;
        };
        if vars.len() - 1 + new_vars.len() + 1 > MAX_LOOP_VARS
            || !tys.iter().all(|&t| is_scalar(m, t))
        {
            return None;
        }
        let orig_x = *orig_x;
        let changed = m.local(&format!("{hint}_changed"), TypeId::BOOL);
        new_vars.push(changed);
        new_inits.push(Expr::Lit(Lit::Bool(false)));
        let mut dirty_splitter = Splitter {
            m,
            ty,
            shape: &shape,
            slot,
            vars,
            new_vars: &new_vars,
            dirty: Some((orig_x, changed)),
            copied: 0,
            gained: false,
            rebuilt: false,
        };
        new_body = dirty_splitter.go(body.clone(), &env, Mode::Tail)?;
        if !dirty_splitter.gained {
            return None;
        }
    }
    debug_assert_eq!(use_count(&new_body, var), 0, "a read of the split variable");
    *body = new_body;
    vars.splice(slot..=slot, new_vars);
    inits.splice(slot..=slot, new_inits);
    around.extend(outside);
    Some(())
}

/// What a loop variable is made of.
enum Shape {
    /// An enum of two variants that hold only numbers, with the types of the fields of each. It
    /// becomes the tag and every number.
    Sum([Vec<TypeId>; 2]),
    /// A tuple or a record, with the types of its fields. It becomes the fields, each as one value:
    /// a field that is a product or a sum again is a loop variable of its own, split in its turn.
    Product(Vec<TypeId>),
}

impl Shape {
    fn of(m: &mut Module, ty: TypeId) -> Option<Shape> {
        if let Some(tys) = product(m, ty) {
            let plain = !tys.iter().any(|&ty| may_hold_finalizer(m, ty));
            return plain.then_some(Shape::Product(tys));
        }
        let Type::Enum(enum_id, ty_args) = m.ty(ty).clone() else {
            return None;
        };
        let def = &m.enums[enum_id];
        if def.external || def.error || def.variants.len() != 2 {
            return None;
        }
        let tys = [def.variants[0].tys.clone(), def.variants[1].tys.clone()];
        let fields = tys.map(|tys| -> Vec<TypeId> {
            tys.into_iter()
                .map(|ty| m.types.subst(ty, &ty_args))
                .collect()
        });
        let mut count = 0;
        for &ty in fields.iter().flatten() {
            count += numbers(m, ty, 0)?;
        }
        (1..=MAX_FIELDS)
            .contains(&count)
            .then_some(Shape::Sum(fields))
    }
}

/// How many numbers a value of `ty` is, or `None` if it is anything but numbers.
fn numbers(m: &mut Module, ty: TypeId, depth: usize) -> Option<usize> {
    if is_scalar(m, ty) {
        return Some(1);
    }
    if depth >= MAX_TYPE_DEPTH {
        return None;
    }
    let mut count = 0;
    for ty in product(m, ty)? {
        count += numbers(m, ty, depth + 1)?;
    }
    Some(count)
}

fn is_scalar(m: &Module, ty: TypeId) -> bool {
    matches!(
        m.ty(ty),
        Type::Int
            | Type::Int64
            | Type::UInt8
            | Type::UInt
            | Type::UInt64
            | Type::Float
            | Type::Bool
    )
}

/// The types of the fields of a tuple or a record.
fn product(m: &mut Module, ty: TypeId) -> Option<Vec<TypeId>> {
    match m.ty(ty).clone() {
        Type::Tuple(tys) => Some(tys),
        Type::Enum(id, args) => {
            let def = &m.enums[id];
            if def.external || def.error || def.variants.len() != 1 {
                return None;
            }
            let tys = def.variants[0].tys.clone();
            if tys.is_empty() {
                return None;
            }
            Some(tys.into_iter().map(|ty| m.types.subst(ty, &args)).collect())
        }
        _ => None,
    }
}

/// The value of the numbers of the variant that is not there.
fn zero(m: &Module, ty: TypeId) -> Option<Expr> {
    Some(Expr::Lit(match m.ty(ty) {
        Type::Int => Lit::Int(0),
        Type::Int64 => Lit::Int64(0),
        Type::UInt8 => Lit::UInt8(0),
        Type::UInt => Lit::UInt(0),
        Type::UInt64 => Lit::UInt64(0),
        Type::Float => Lit::Float(0.0),
        Type::Bool => Lit::Bool(false),
        _ => return None,
    }))
}

/// The tag of a variant: whether it is the first one.
fn is_first(variant: usize) -> Expr {
    Expr::Lit(Lit::Bool(variant == 0))
}

/// Whether `e` is a variable or the literal of a number.
fn is_atom(e: &Expr) -> bool {
    match e {
        Expr::Var(_) => true,
        Expr::Lit(lit) => !matches!(lit, Lit::String(_) | Lit::Unit),
        _ => false,
    }
}

/// Whether `e` is a variable or an allocation-free constant.
fn is_free(e: &Expr) -> bool {
    match e {
        Expr::Var(_) | Expr::Lit(_) => true,
        Expr::List { elems, tail, .. } => elems.is_empty() && tail.is_none(),
        _ => false,
    }
}

fn is_made_of(e: &Expr, leaf: &dyn Fn(&Expr) -> bool) -> bool {
    match e {
        Expr::Ctor { args, .. } | Expr::Tuple(args) => args.iter().all(|e| is_made_of(e, leaf)),
        _ => leaf(e),
    }
}

/// Appends the numbers of `e`, a value of the type `ty` made of atoms. A tuple or a record behind
/// a variable is not atoms: reading it takes a `match`.
fn atomic_part(m: &mut Module, e: &Expr, ty: TypeId, out: &mut Vec<Expr>) -> Option<()> {
    if is_scalar(m, ty) {
        out.push(e.clone());
        return Some(());
    }
    let (Expr::Ctor { args, .. } | Expr::Tuple(args)) = e else {
        return None;
    };
    for (arg, ty) in args.iter().zip(product(m, ty)?) {
        atomic_part(m, arg, ty, out)?;
    }
    Some(())
}

/// A product or a field, taken apart.
#[derive(Clone)]
enum Part {
    /// A value that is not taken apart: a variable or the literal of a number.
    Atom(Expr),
    /// A tuple or a record of the type.
    Product(TypeId, Vec<Part>),
}

impl Part {
    /// The atoms, in order.
    fn atoms(&self, out: &mut Vec<Expr>) {
        match self {
            Part::Atom(e) => out.push(e.clone()),
            Part::Product(_, parts) => parts.iter().for_each(|p| p.atoms(out)),
        }
    }

    /// The value, built again.
    fn build(&self, m: &Module) -> Expr {
        match self {
            Part::Atom(e) => e.clone(),
            Part::Product(ty, parts) => construct(m, *ty, 0, parts),
        }
    }

    fn pattern(&self, m: &Module) -> Pat {
        match self {
            Part::Atom(Expr::Var(x)) => Pat::Bind(*x),
            Part::Atom(_) => Pat::Wild,
            Part::Product(ty, parts) => {
                let fields = parts.iter().map(|p| p.pattern(m)).collect();
                match m.ty(*ty) {
                    Type::Enum(id, _) => Pat::Ctor {
                        ctor: CtorRef {
                            enum_id: *id,
                            variant: 0,
                        },
                        fields,
                    },
                    _ => Pat::Tuple(fields),
                }
            }
        }
    }
}

/// The value of `ty` that is the variant of an enum, or a tuple, with the fields `parts`.
fn construct(m: &Module, ty: TypeId, variant: usize, parts: &[Part]) -> Expr {
    let args = parts.iter().map(|p| p.build(m)).collect();
    match m.ty(ty) {
        Type::Enum(id, ty_args) => Expr::Ctor {
            ctor: CtorRef {
                enum_id: *id,
                variant,
            },
            ty_args: ty_args.clone(),
            args,
        },
        _ => Expr::Tuple(args),
    }
}

impl Module {
    /// The parts of a value of `ty`, with the atom that `atom` makes for each number.
    fn part(&mut self, ty: TypeId, atom: &mut dyn FnMut(&mut Module, TypeId) -> Expr) -> Part {
        match product(self, ty) {
            Some(tys) => Part::Product(ty, tys.into_iter().map(|ty| self.part(ty, atom)).collect()),
            None => Part::Atom(atom(self, ty)),
        }
    }
}

/// A value of the enum, taken apart.
#[derive(Clone)]
struct Split {
    /// Whether the value is of the first variant: a variable, or a literal where it is known.
    tag: Expr,
    /// The fields of each variant.
    fields: [Vec<Part>; 2],
}

impl Split {
    /// The variant, where it is known.
    fn known(&self) -> Option<usize> {
        match self.tag {
            Expr::Lit(Lit::Bool(first)) => Some(usize::from(!first)),
            _ => None,
        }
    }
}

/// The variables that are no longer bound, with what they stand for.
#[derive(Clone, Default)]
struct Env {
    /// Values of a sum: the loop variable, and the names the body gives it or its next value.
    whole: FxHashMap<Local, Split>,
    /// The same of a product, and the products in the fields of a sum that a pattern bound.
    parts: FxHashMap<Local, Part>,
}

impl Env {
    fn tracks(&self, x: Local) -> bool {
        self.whole.contains_key(&x) || self.parts.contains_key(&x)
    }

    /// What the loop holds in place of `x`.
    fn atoms(&self, x: Local) -> Option<Vec<Expr>> {
        let mut out = Vec::new();
        if let Some(split) = self.whole.get(&x) {
            out.push(split.tag.clone());
            split
                .fields
                .iter()
                .flatten()
                .for_each(|p| p.atoms(&mut out));
        } else {
            self.parts.get(&x)?.atoms(&mut out);
        }
        Some(out)
    }

    /// Makes `x` another name of `of`.
    fn alias(&mut self, x: Local, of: Local) -> Option<()> {
        if let Some(split) = self.whole.get(&of).cloned() {
            self.whole.insert(x, split);
        } else {
            self.parts.insert(x, self.parts.get(&of)?.clone());
        }
        Some(())
    }

    /// The part that `e` reads, if it is a variable or fields of a variable that `self` tracks.
    fn part(&self, e: &Expr) -> Option<Part> {
        match e {
            Expr::Var(x) => self.parts.get(x).cloned(),
            Expr::Field { base, index, .. } => match self.part(base)? {
                Part::Product(_, mut parts) => Some(parts.swap_remove(*index)),
                Part::Atom(_) => None,
            },
            _ => None,
        }
    }

    /// Whether `e` reads a variable that `self` tracks.
    fn is_read_in(&self, e: &Expr) -> bool {
        if let Expr::Var(x) = e {
            return self.tracks(*x);
        }
        let mut read = false;
        e.for_each_child(&mut |c| read = read || self.is_read_in(c));
        read
    }
}

/// Where the value of an expression goes.
#[derive(Clone, Copy)]
enum Mode<'k> {
    /// The expression is in tail position of the loop: it continues the loop or leaves it.
    Tail,
    /// The value is the next one of the variable, and the rest of the iteration takes it.
    Next(&'k Rest),
    /// The value is used in some other way, on a path that may continue.
    Value,
}

/// The rest of an iteration after the choice of the next value: `let next = …; body`.
struct Rest {
    next: Local,
    body: Expr,
    /// Whether the original was used, so that the next use has to be a copy.
    used: Cell<bool>,
}

/// The arms of a `match` that are being turned into tests, with whether each was used.
struct Arms {
    arms: Vec<Arm>,
    used: Vec<Cell<bool>>,
}

impl Arms {
    fn new(arms: Vec<Arm>) -> Arms {
        let used = arms.iter().map(|_| Cell::new(false)).collect();
        Arms { arms, used }
    }
}

/// What a `match` takes apart.
enum Scrutinee {
    /// A value of the enum, known to be of the variant.
    Variant(usize, Split),
    /// A tuple or a record.
    Part(Part),
}

/// A binding to put around an expression.
enum Bind {
    Let(Local, Expr),
    /// `match x { pattern -> … }` with a pattern that always matches.
    Take(Local, Pat),
}

fn bind_all(binds: Vec<Bind>, body: Expr) -> Expr {
    binds.into_iter().rev().fold(body, |body, bind| match bind {
        Bind::Let(var, value) => Expr::Let {
            var,
            value: Box::new(value),
            body: Box::new(body),
        },
        Bind::Take(x, pat) => Expr::Match {
            scrutinee: Box::new(Expr::Var(x)),
            arms: vec![Arm {
                pat,
                guard: None,
                body,
            }],
        },
    })
}

/// Rewrites the body of one loop for one variable. Every method answers `None` where the rule gives
/// up, and the caller drops what was built.
struct Splitter<'a> {
    m: &'a mut Module,
    /// The type of the variable.
    ty: TypeId,
    shape: &'a Shape,
    /// The position of the variable in the loop.
    slot: usize,
    vars: &'a [Local],
    new_vars: &'a [Local],
    /// `(original_outside_var, changed_flag)` when splitting a pure numeric/Bool outside product
    /// whose exit may return the untouched original value without allocating.
    dirty: Option<(Local, Local)>,
    /// The expressions copied so far.
    copied: u32,
    /// Whether a constructor with fields is no longer made.
    gained: bool,
    /// Whether an exit rebuilds the iteration-start value rather than a fresh next value.
    rebuilt: bool,
}

impl Splitter<'_> {
    fn go(&mut self, e: Expr, env: &Env, mode: Mode<'_>) -> Option<Expr> {
        if matches!(mode, Mode::Tail) && !continues(&e) {
            return self.leave(e, env);
        }
        self.walk(e, env, mode)
    }

    fn walk(&mut self, e: Expr, env: &Env, mode: Mode<'_>) -> Option<Expr> {
        match e {
            Expr::Let { var, value, body } => {
                if matches!(mode, Mode::Tail) && self.is_next(&body, var) {
                    let rest = Rest {
                        next: var,
                        body: *body,
                        used: Cell::new(false),
                    };
                    return self.go(*value, env, Mode::Next(&rest));
                }
                self.check_binder(var, mode)?;
                // Another name for a field.
                if let Some(part @ Part::Product(..)) = env.part(&value) {
                    let mut env = env.clone();
                    env.parts.insert(var, part);
                    return self.go(*body, &env, mode);
                }
                Some(Expr::Let {
                    var,
                    value: Box::new(self.go(*value, env, Mode::Value)?),
                    body: Box::new(self.go(*body, env, mode)?),
                })
            }
            Expr::If { cond, then, else_ } => Some(Expr::If {
                cond: Box::new(self.go(*cond, env, Mode::Value)?),
                then: Box::new(self.go(*then, env, mode)?),
                else_: Box::new(self.go(*else_, env, mode)?),
            }),
            Expr::Match { scrutinee, arms } => self.match_(*scrutinee, arms, env, mode),
            Expr::Recur(args) if matches!(mode, Mode::Tail) => self.recur(args, env),
            e => match mode {
                // It continues the loop from inside something that is not a branch.
                Mode::Tail => None,
                Mode::Next(rest) => self.next(e, env, rest),
                Mode::Value => self.value(e, env),
            },
        }
    }

    /// Gives up on a binding whose scope would take in the rest of the iteration, when leaving that
    /// scope is observable.
    fn check_binder(&self, var: Local, mode: Mode<'_>) -> Option<()> {
        let widened = matches!(mode, Mode::Next(_));
        (!widened || !may_hold_finalizer(self.m, self.m.locals[var].ty)).then_some(())
    }

    fn check_pattern(&self, pat: &Pat, mode: Mode<'_>) -> Option<()> {
        match pat {
            Pat::Bind(x) => self.check_binder(*x, mode),
            Pat::Wild | Pat::Lit(_) => Some(()),
            Pat::Ctor { fields, .. } | Pat::Tuple(fields) => {
                fields.iter().try_for_each(|f| self.check_pattern(f, mode))
            }
            Pat::List { elems, rest } => elems
                .iter()
                .chain(rest.as_deref())
                .try_for_each(|f| self.check_pattern(f, mode)),
        }
    }

    /// Whether a `Recur` in `e` passes `var` as the next value.
    fn is_next(&self, e: &Expr, var: Local) -> bool {
        match e {
            Expr::Recur(args) => matches!(args[self.slot], Expr::Var(x) if x == var),
            Expr::Loop { .. } | Expr::Lambda { .. } => false,
            _ => {
                let mut found = false;
                e.for_each_child(&mut |c| found = found || self.is_next(c, var));
                found
            }
        }
    }

    /// `Recur(…, x, …)` with the parts of `x`, or with the fields of a product that is made there.
    /// Another next value is bound to a variable first, with the arguments that are evaluated
    /// before it.
    fn recur(&mut self, mut args: Vec<Expr>, env: &Env) -> Option<Expr> {
        let (parts, mutated) = match (&mut args[self.slot], self.shape) {
            (Expr::Var(x), _) => {
                let atoms = env.atoms(*x);
                let unchanged = atoms
                    .as_ref()
                    .is_some_and(|atoms| self.matches_field_vars(atoms));
                (atoms, !unchanged)
            }
            (Expr::Ctor { args, .. } | Expr::Tuple(args), Shape::Product(_)) => {
                self.gained = true;
                (Some(std::mem::take(args)), true)
            }
            _ => (None, false),
        };
        if let Some(mut parts) = parts {
            if let Some((_, changed)) = self.dirty {
                parts.push(if mutated {
                    Expr::Lit(Lit::Bool(true))
                } else {
                    Expr::Var(changed)
                });
            }
            args.splice(self.slot..=self.slot, parts);
            let args = args.into_iter().map(|e| self.go(e, env, Mode::Value));
            return Some(Expr::Recur(args.collect::<Option<_>>()?));
        }
        let mut binds = Vec::new();
        for (arg, &var) in args[..self.slot].iter_mut().zip(self.vars) {
            if is_atom(arg) {
                continue;
            }
            // An array that is written on its way to the next iteration is written in place because
            // nothing else names it. A number has no such care.
            let ty = self.m.locals[var].ty;
            if !is_scalar(self.m, ty) {
                return None;
            }
            let bound = self.m.local("arg", ty);
            let arg = std::mem::replace(arg, Expr::Var(bound));
            binds.push(Bind::Let(bound, self.go(arg, env, Mode::Value)?));
        }
        let next = self.m.local("next", self.ty);
        let value = std::mem::replace(&mut args[self.slot], Expr::Var(next));
        let rest = Rest {
            next,
            body: Expr::Recur(args),
            used: Cell::new(false),
        };
        let e = self.go(value, env, Mode::Next(&rest))?;
        Some(bind_all(binds, e))
    }

    /// A branch that chose the next value `e`: the rest of the iteration follows.
    fn next(&mut self, e: Expr, env: &Env, rest: &Rest) -> Option<Expr> {
        let mut env = env.clone();
        let mut binds = Vec::new();
        match (e, self.shape) {
            (Expr::Var(x), _) => env.alias(rest.next, x)?,
            (e @ (Expr::Ctor { .. } | Expr::Tuple(_)), Shape::Product(_))
                if self.passes_on(rest) =>
            {
                let Expr::Recur(mut args) = self.rest(rest)? else {
                    return None;
                };
                args[self.slot] = e;
                return self.recur(args, &env);
            }
            (Expr::Ctor { args, .. } | Expr::Tuple(args), Shape::Product(tys)) => {
                self.gained = true;
                let mut parts = Vec::with_capacity(args.len());
                for (arg, &ty) in args.into_iter().zip(tys) {
                    parts.push(self.atom(arg, ty, &env, &mut binds)?);
                }
                env.parts.insert(rest.next, Part::Product(self.ty, parts));
            }
            (Expr::Ctor { ctor, args, .. }, Shape::Sum(tys)) => {
                self.gained |= !args.is_empty();
                let mut fields = [Vec::new(), Vec::new()];
                for (arg, &ty) in args.into_iter().zip(&tys[ctor.variant]) {
                    let part = self.part(arg, ty, &env, &mut binds)?;
                    fields[ctor.variant].push(part);
                }
                let other = 1 - ctor.variant;
                for &ty in &tys[other] {
                    let part = self.m.part(ty, &mut |m, ty| {
                        zero(m, ty).expect("a field of the shape is numbers")
                    });
                    fields[other].push(part);
                }
                let tag = is_first(ctor.variant);
                env.whole.insert(rest.next, Split { tag, fields });
            }
            // The rest is not reached.
            (e @ Expr::Fail(_), _) => return self.value(e, &env),
            _ => return None,
        }
        let body = self.rest(rest)?;
        let e = self.go(body, &env, Mode::Tail)?;
        Some(bind_all(binds, e))
    }

    /// Whether `rest` is just `Recur(…, next, …)` with pure earlier arguments.
    fn passes_on(&self, rest: &Rest) -> bool {
        let Expr::Recur(args) = &rest.body else {
            return false;
        };
        matches!(args[self.slot], Expr::Var(x) if x == rest.next)
            && args[..self.slot]
                .iter()
                .all(|e| effect::of_expr(self.m, e).is_pure())
            && use_count(&rest.body, rest.next) == 1
    }

    /// The rest of the iteration, copied if it was used before.
    fn rest(&mut self, rest: &Rest) -> Option<Expr> {
        let mut body = rest.body.clone();
        if rest.used.replace(true) {
            self.copy(size(&body))?;
            freshen(self.m, &mut body);
        }
        Some(body)
    }

    fn copy(&mut self, size: u32) -> Option<()> {
        self.copied += size;
        (self.copied <= MAX_COPIED).then_some(())
    }

    /// A field as one value. `binds` gets it if it has to be evaluated.
    fn atom(&mut self, e: Expr, ty: TypeId, env: &Env, binds: &mut Vec<Bind>) -> Option<Part> {
        let e = self.go(e, env, Mode::Value)?;
        if is_atom(&e) {
            return Some(Part::Atom(e));
        }
        let x = self.m.local("part", ty);
        binds.push(Bind::Let(x, e));
        Some(Part::Atom(Expr::Var(x)))
    }

    /// Takes a field apart. `binds` gets what has to be evaluated for it, in order.
    fn part(&mut self, e: Expr, ty: TypeId, env: &Env, binds: &mut Vec<Bind>) -> Option<Part> {
        if let Some(part) = env.part(&e) {
            return Some(part);
        }
        let Some(tys) = product(self.m, ty) else {
            return self.atom(e, ty, env, binds);
        };
        let x = match e {
            Expr::Ctor { args, .. } | Expr::Tuple(args) => {
                let mut parts = Vec::with_capacity(args.len());
                for (arg, ty) in args.into_iter().zip(tys) {
                    parts.push(self.part(arg, ty, env, binds)?);
                }
                return Some(Part::Product(ty, parts));
            }
            Expr::Var(x) => x,
            e => {
                let x = self.m.local("part", ty);
                let e = self.go(e, env, Mode::Value)?;
                binds.push(Bind::Let(x, e));
                x
            }
        };
        let part = self.m.part(ty, &mut |m, ty| Expr::Var(m.local("part", ty)));
        binds.push(Bind::Take(x, part.pattern(self.m)));
        Some(part)
    }

    fn match_(
        &mut self,
        scrutinee: Expr,
        arms: Vec<Arm>,
        env: &Env,
        mode: Mode<'_>,
    ) -> Option<Expr> {
        let whole = match &scrutinee {
            Expr::Var(x) => env.whole.get(x).map(|s| (*x, s)),
            _ => None,
        };
        if let Some((x, split)) = whole {
            let arms = Arms::new(arms);
            let test = |this: &mut Self, variant: usize| {
                let split = Split {
                    tag: is_first(variant),
                    fields: split.fields.clone(),
                };
                let mut env = env.clone();
                env.whole.insert(x, split.clone());
                this.arms(&arms, 0, &Scrutinee::Variant(variant, split), &env, mode)
            };
            if let Some(variant) = split.known() {
                return test(self, variant);
            }
            return Some(Expr::If {
                cond: Box::new(split.tag.clone()),
                then: Box::new(test(self, 0)?),
                else_: Box::new(test(self, 1)?),
            });
        }
        if let Some(part @ Part::Product(..)) = env.part(&scrutinee) {
            return self.match_part(part, arms, env, mode);
        }
        let scrutinee = self.go(scrutinee, env, Mode::Value)?;
        let mut out = Vec::with_capacity(arms.len());
        for Arm { pat, guard, body } in arms {
            self.check_pattern(&pat, mode)?;
            let guard = match guard {
                Some(guard) => Some(self.go(guard, env, Mode::Value)?),
                None => None,
            };
            let body = self.go(body, env, mode)?;
            out.push(Arm { pat, guard, body });
        }
        Some(Expr::Match {
            scrutinee: Box::new(scrutinee),
            arms: out,
        })
    }

    /// A `match` on a product. Where only one field decides which arm is taken, that field is
    /// matched. Where more do, the rule gives up: a test of them all would make the product again.
    fn match_part(
        &mut self,
        part: Part,
        arms: Vec<Arm>,
        env: &Env,
        mode: Mode<'_>,
    ) -> Option<Expr> {
        let mut column = None;
        for arm in &arms {
            if let Pat::Ctor { fields, .. } | Pat::Tuple(fields) = &arm.pat {
                for (i, field) in fields.iter().enumerate() {
                    if !always_matches(self.m, field) {
                        if column.is_some_and(|c| c != i) {
                            return None;
                        }
                        column = Some(i);
                    }
                }
            }
        }
        let Some(column) = column else {
            return self.arms(&Arms::new(arms), 0, &Scrutinee::Part(part), env, mode);
        };
        let Part::Product(_, parts) = &part else {
            return None;
        };
        let Part::Atom(field) = &parts[column] else {
            return None;
        };
        // The other fields are bound before the test, because a guard may read them.
        let mut binds = Vec::new();
        let mut out = Vec::with_capacity(arms.len());
        for Arm {
            mut pat,
            guard,
            body,
        } in arms
        {
            let mut env = env.clone();
            let own = match &mut pat {
                Pat::Ctor { fields, .. } | Pat::Tuple(fields) => {
                    std::mem::replace(&mut fields[column], Pat::Wild)
                }
                _ => Pat::Wild,
            };
            self.bind_part(pat, &part, &mut env, &mut binds)?;
            let guard = match guard {
                Some(guard) => Some(self.go(guard, &env, Mode::Value)?),
                None => None,
            };
            let body = self.go(body, &env, mode)?;
            out.push(Arm {
                pat: own,
                guard,
                body,
            });
        }
        let test = Expr::Match {
            scrutinee: Box::new(field.clone()),
            arms: out,
        };
        Some(bind_all(binds, test))
    }

    /// The arms from `from` on, tried on a value whose variant is known: the first that matches, or
    /// a test of its guard with the arms below it as the other branch.
    fn arms(
        &mut self,
        arms: &Arms,
        from: usize,
        value: &Scrutinee,
        env: &Env,
        mode: Mode<'_>,
    ) -> Option<Expr> {
        let matching = (from..arms.arms.len()).find(|&i| match (&arms.arms[i].pat, value) {
            (Pat::Ctor { ctor, .. }, Scrutinee::Variant(variant, _)) => ctor.variant == *variant,
            _ => true,
        })?;
        let Arm { pat, guard, body } = self.arm(arms, matching)?;
        let mut binds = Vec::new();
        let mut inner = env.clone();
        match (pat, value) {
            (Pat::Wild, _) => {}
            (Pat::Bind(x), Scrutinee::Variant(_, split)) => {
                inner.whole.insert(x, split.clone());
            }
            (Pat::Ctor { fields, .. }, Scrutinee::Variant(variant, split)) => {
                for (pat, part) in fields.into_iter().zip(&split.fields[*variant]) {
                    self.bind_part(pat, part, &mut inner, &mut binds)?;
                }
            }
            (pat, Scrutinee::Part(part)) => self.bind_part(pat, part, &mut inner, &mut binds)?,
            _ => return None,
        }
        let e = match guard {
            None => self.go(body, &inner, mode)?,
            Some(guard) => Expr::If {
                cond: Box::new(self.go(guard, &inner, Mode::Value)?),
                then: Box::new(self.go(body, &inner, mode)?),
                else_: Box::new(self.arms(arms, matching + 1, value, env, mode)?),
            },
        };
        Some(bind_all(binds, e))
    }

    /// The arm at `i`, copied if it was used before.
    fn arm(&mut self, arms: &Arms, i: usize) -> Option<Arm> {
        let arm = arms.arms[i].clone();
        if !arms.used[i].replace(true) {
            return Some(arm);
        }
        // The pattern, the guard and the body share their binders, so they are renamed together.
        let mut e = Expr::Match {
            scrutinee: Box::new(Expr::Lit(Lit::Unit)),
            arms: vec![arm],
        };
        self.copy(size(&e))?;
        freshen(self.m, &mut e);
        match e {
            Expr::Match { mut arms, .. } => arms.pop(),
            _ => None,
        }
    }

    /// An expression on a path that may continue, other than the ones [`Splitter::go`] walks: it
    /// may read a number of a tracked variable, and not the variable.
    fn value(&mut self, mut e: Expr, env: &Env) -> Option<Expr> {
        if let Some(part) = env.part(&e) {
            return match part {
                Part::Atom(e) => Some(e),
                Part::Product(..) => None,
            };
        }
        match &e {
            Expr::Var(x) if env.tracks(*x) => return None,
            Expr::Lambda { .. } | Expr::Handler { .. } | Expr::With { .. } => {
                return (!env.is_read_in(&e)).then_some(e);
            }
            _ => {}
        }
        let mut ok = true;
        crate::tail::for_each_child_mut(&mut e, &mut |c| {
            if !ok {
                return;
            }
            let child = std::mem::replace(c, Expr::Lit(Lit::Unit));
            match self.go(child, env, Mode::Value) {
                Some(new) => *c = new,
                None => ok = false,
            }
        });
        ok.then_some(e)
    }

    /// A path that leaves the loop. It runs once, so a variable that it reads whole is built again,
    /// in the branch that reads it.
    fn leave(&mut self, e: Expr, env: &Env) -> Option<Expr> {
        if !env.is_read_in(&e) {
            return Some(e);
        }
        if let Expr::Var(x) = e {
            return Some(self.build(x, env));
        }
        let mode = match e {
            Expr::If { .. } | Expr::Match { .. } => Mode::Tail,
            _ => Mode::Value,
        };
        let (copied, rebuilt) = (self.copied, self.rebuilt);
        if let Some(e) = self.walk(e.clone(), env, mode) {
            return Some(e);
        }
        (self.copied, self.rebuilt) = (copied, rebuilt);
        let mut read: Vec<Local> = env
            .whole
            .keys()
            .chain(env.parts.keys())
            .copied()
            .filter(|&x| use_count(&e, x) > 0)
            .collect();
        read.sort_by_key(|x| x.into_raw());
        let mut names = FxHashMap::default();
        let mut binds = Vec::new();
        for x in read {
            let built = fresh_like(self.m, x);
            names.insert(x, built);
            binds.push(Bind::Let(built, self.build(x, env)));
        }
        let mut e = e;
        rename(&mut e, &names);
        Some(bind_all(binds, e))
    }

    fn matches_field_vars(&self, atoms: &[Expr]) -> bool {
        let field_vars = if self.dirty.is_some() {
            &self.new_vars[..self.new_vars.len() - 1]
        } else {
            self.new_vars
        };
        atoms.len() == field_vars.len()
            && atoms
                .iter()
                .zip(field_vars)
                .all(|(e, &v)| matches!(e, Expr::Var(x) if *x == v))
    }

    /// The value of a tracked variable, built again.
    fn build(&mut self, x: Local, env: &Env) -> Expr {
        let is_initial = env
            .atoms(x)
            .is_some_and(|atoms| self.matches_field_vars(&atoms));
        self.rebuilt |= is_initial;
        let built = match env.whole.get(&x) {
            None => env.parts[&x].build(self.m),
            Some(split) => {
                let variant =
                    |variant: usize| construct(self.m, self.ty, variant, &split.fields[variant]);
                match split.known() {
                    Some(known) => variant(known),
                    None => Expr::If {
                        cond: Box::new(split.tag.clone()),
                        then: Box::new(variant(0)),
                        else_: Box::new(variant(1)),
                    },
                }
            }
        };
        if is_initial && let Some((orig, changed)) = self.dirty {
            Expr::If {
                cond: Box::new(Expr::Var(changed)),
                then: Box::new(built),
                else_: Box::new(Expr::Var(orig)),
            }
        } else {
            built
        }
    }

    /// Binds the names of a pattern to the parts of a value, and gives up on a pattern that may
    /// not match.
    fn bind_part(&self, pat: Pat, part: &Part, env: &mut Env, binds: &mut Vec<Bind>) -> Option<()> {
        match (pat, part) {
            (Pat::Wild, _) => {}
            (Pat::Bind(x), Part::Atom(e)) => binds.push(Bind::Let(x, e.clone())),
            (Pat::Bind(x), Part::Product(..)) => {
                env.parts.insert(x, part.clone());
            }
            (Pat::Ctor { fields, .. } | Pat::Tuple(fields), Part::Product(_, parts)) => {
                for (pat, part) in fields.into_iter().zip(parts) {
                    self.bind_part(pat, part, env, binds)?;
                }
            }
            (pat, Part::Atom(Expr::Var(x))) if always_matches(self.m, &pat) => {
                binds.push(Bind::Take(*x, pat));
            }
            _ => return None,
        }
        Some(())
    }
}

fn always_matches(m: &Module, pat: &Pat) -> bool {
    match pat {
        Pat::Wild | Pat::Bind(_) => true,
        Pat::Lit(_) => false,
        Pat::Ctor { ctor, fields } => {
            m.enums[ctor.enum_id].variants.len() == 1
                && fields.iter().all(|pat| always_matches(m, pat))
        }
        Pat::Tuple(fields) => fields.iter().all(|pat| always_matches(m, pat)),
        Pat::List { elems, rest } => {
            elems.is_empty() && rest.as_deref().is_some_and(|pat| always_matches(m, pat))
        }
    }
}

/// Whether `e` has a `Recur` of the loop whose body it is in.
fn continues(e: &Expr) -> bool {
    match e {
        Expr::Recur(_) => true,
        Expr::Loop { .. } | Expr::Lambda { .. } => false,
        _ => {
            let mut found = false;
            e.for_each_child(&mut |c| found = found || continues(c));
            found
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_LOOP_VARS, split_vars};
    use crate::build::*;
    use crate::intrinsics::Builtin;
    use crate::ir::{BinOp, CtorRef, EnumDef, Expr, FnId, Local, Module, OpTy, Type, TypeId};
    use crate::ir::{Pat, VariantDef};

    /// `enum Found { At(Int), Nowhere }` with a function that is one loop. `Found` is not generic,
    /// so its constructors have no type arguments.
    struct Fixture {
        m: Module,
        f: FnId,
        at: CtorRef,
        nowhere: CtorRef,
        found: TypeId,
    }

    fn fixture() -> Fixture {
        let mut m = Module::new();
        let enum_id = m.add_enum(EnumDef {
            name: "Found".to_owned(),
            params: 0,
            variants: vec![
                VariantDef::positional("At", vec![TypeId::INT]),
                VariantDef::unit("Nowhere"),
            ],
            error: false,
            external: false,
        });
        let found = m.enum_type(enum_id, vec![]);
        let f = m.declare("f", false);
        Fixture {
            m,
            f,
            at: CtorRef {
                enum_id,
                variant: 0,
            },
            nowhere: CtorRef {
                enum_id,
                variant: 1,
            },
            found,
        }
    }

    fn loop_(vars: Vec<Local>, inits: Vec<Expr>, body: Expr) -> Expr {
        Expr::Loop {
            vars,
            inits,
            body: Box::new(body),
        }
    }

    fn lt(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Lt, OpTy::Int, a, b)
    }

    fn inc(a: Expr) -> Expr {
        bin(BinOp::Add, OpTy::Int, a, int(1))
    }

    /// Runs the pass, checks the types and that a second run changes nothing, and returns how many
    /// variables were split with the dump of the function.
    fn run(m: &mut Module, f: FnId) -> (u32, String) {
        let n = split_vars(m).split_vars;
        if let Err(errors) = crate::ir::verify(m) {
            panic!("ill-typed IR: {errors:?}");
        }
        let after = m.functions[f].body.clone();
        assert_eq!(split_vars(m).split_vars, 0);
        assert_eq!(m.functions[f].body, after);
        (n, crate::dump(m))
    }

    #[test]
    fn what_a_lambda_captures_is_not_made_in_its_loop() {
        // let seed = ((0, 1), 2); || loop (at = seed) {
        //   match at { (p, n) -> if n < 9 { recur((p, n + 1)) } else { at } }
        // }
        let mut x = fixture();
        let pair = x.m.tuple(vec![TypeId::INT, TypeId::INT]);
        let ty = x.m.tuple(vec![pair, TypeId::INT]);
        let [seed, at] = ["seed", "at"].map(|name| x.m.local(name, ty));
        let p = x.m.local("p", pair);
        let n = x.m.local("n", TypeId::INT);
        let step = if_(
            lt(var(n), int(9)),
            Expr::Recur(vec![Expr::Tuple(vec![var(p), inc(var(n))])]),
            var(at),
        );
        let pat = Pat::Tuple(vec![Pat::Bind(p), Pat::Bind(n)]);
        let body = loop_(
            vec![at],
            vec![var(seed)],
            match_(var(at), vec![arm(pat, step)]),
        );
        let value = Expr::Tuple(vec![Expr::Tuple(vec![int(0), int(1)]), int(2)]);
        let ty = x.m.fn_type(vec![], ty);
        let body = let_(seed, value, lambda(vec![], ty, body));
        x.m.define(x.f, vec![], ty, body);
        assert_eq!(run(&mut x.m, x.f).0, 0);
    }

    /// A path that leaves the loop inside an arm knows the variant, and one that reads only the
    /// field makes nothing.
    #[test]
    fn a_loop_that_leaves_inside_an_arm() {
        // loop (i = 0, best = Nowhere) {
        //   match best { At(n) if n < i -> best; _ -> if i < 9 { recur(i + 1, At(i)) } else { best } }
        // }
        let mut x = fixture();
        let i = x.m.local("i", TypeId::INT);
        let best = x.m.local("best", x.found);
        let n = x.m.local("n", TypeId::INT);
        let body = loop_(
            vec![i, best],
            vec![int(0), ctor(x.nowhere, vec![])],
            match_(
                var(best),
                vec![
                    arm_if(
                        p_ctor(x.at, vec![Pat::Bind(n)]),
                        lt(var(n), var(i)),
                        var(best),
                    ),
                    arm(
                        Pat::Wild,
                        if_(
                            lt(var(i), int(9)),
                            Expr::Recur(vec![inc(var(i)), ctor(x.at, vec![var(i)])]),
                            var(best),
                        ),
                    ),
                ],
            ),
        );
        x.m.define(x.f, vec![], x.found, body);
        let (n, ir) = run(&mut x.m, x.f);
        assert_eq!(n, 1, "{ir}");
        assert!(!ir.contains("match"), "{ir}");
        // The arm of `At` returns an `At`, and so does the end after it; the end after `Nowhere`
        // returns a `Nowhere`. No path tests the tag again.
        let f = ir.split("fn f(").nth(1).unwrap();
        assert_eq!(f.matches("Found.At(").count(), 2, "{ir}");
        assert_eq!(f.matches("Found.Nowhere").count(), 1, "{ir}");
        assert_eq!(f.matches("if best_tag").count(), 1, "{ir}");
    }

    /// Two variables in one loop are split one after the other, unless one is passed to the other.
    #[test]
    fn two_variables_of_one_loop() {
        // loop (i = 0, last = Nowhere, before = Nowhere) {
        //   if i < 9 { recur(i + 1, At(i), last) } else { before }
        // }
        let mut x = fixture();
        let i = x.m.local("i", TypeId::INT);
        let last = x.m.local("last", x.found);
        let before = x.m.local("before", x.found);
        let body = loop_(
            vec![i, last, before],
            vec![int(0), ctor(x.nowhere, vec![]), ctor(x.nowhere, vec![])],
            if_(
                lt(var(i), int(9)),
                Expr::Recur(vec![inc(var(i)), ctor(x.at, vec![var(i)]), var(last)]),
                var(before),
            ),
        );
        x.m.define(x.f, vec![], x.found, body);
        // `last` is read whole, by the place of `before`, so neither is split: `before` gets a
        // variable that is not taken apart, and `last` would have to be built in every iteration.
        let (n, ir) = run(&mut x.m, x.f);
        assert_eq!(n, 0, "{ir}");

        // Each with its own next value, both are.
        let mut x = fixture();
        let i = x.m.local("i", TypeId::INT);
        let low = x.m.local("low", x.found);
        let high = x.m.local("high", x.found);
        let body = loop_(
            vec![i, low, high],
            vec![int(0), ctor(x.nowhere, vec![]), ctor(x.at, vec![int(4)])],
            if_(
                lt(var(i), int(9)),
                Expr::Recur(vec![
                    inc(var(i)),
                    if_(lt(var(i), int(3)), ctor(x.at, vec![inc(var(i))]), var(low)),
                    if_(lt(var(i), int(5)), var(high), ctor(x.at, vec![var(i)])),
                ]),
                match_(
                    var(low),
                    vec![
                        arm(p_ctor(x.at, vec![Pat::Wild]), var(high)),
                        arm(p_ctor(x.nowhere, vec![]), ctor(x.nowhere, vec![])),
                    ],
                ),
            ),
        );
        x.m.define(x.f, vec![], x.found, body);
        let (n, ir) = run(&mut x.m, x.f);
        assert_eq!(n, 2, "{ir}");
    }

    /// A `Recur` in an `escape` arm, which is a tail position (`[fn.loop]`). The rule does not look
    /// for one there, and leaves the whole loop alone.
    #[test]
    fn a_loop_that_continues_from_an_escape_arm() {
        // loop (i = 0, best = Nowhere) {
        //   if i < 9 { recur(i + 1, At(i)) }
        //   else { At(1) escape { _ -> recur(i + 1, Nowhere) } }
        // }
        let mut x = fixture();
        let i = x.m.local("i", TypeId::INT);
        let best = x.m.local("best", x.found);
        let body = loop_(
            vec![i, best],
            vec![int(0), ctor(x.nowhere, vec![])],
            if_(
                lt(var(i), int(9)),
                Expr::Recur(vec![inc(var(i)), ctor(x.at, vec![var(i)])]),
                escape(
                    ctor(x.at, vec![int(1)]),
                    vec![arm(
                        Pat::Wild,
                        Expr::Recur(vec![inc(var(i)), ctor(x.nowhere, vec![])]),
                    )],
                ),
            ),
        );
        x.m.define(x.f, vec![], x.found, body);
        let (n, ir) = run(&mut x.m, x.f);
        assert_eq!(n, 0, "{ir}");
    }

    /// An array on its way to the next iteration is not given a second name: that would turn the
    /// write in place into a copy.
    #[test]
    fn an_array_written_before_the_choice_stays_where_it_is() {
        let mut x = fixture();
        let array = x.m.intern(Type::Array(TypeId::INT));
        let from = x.m.local("from", array);
        let a = x.m.local("a", array);
        let i = x.m.local("i", TypeId::INT);
        let best = x.m.local("best", x.found);
        let body = loop_(
            vec![a, i, best],
            vec![var(from), int(0), ctor(x.nowhere, vec![])],
            if_(
                lt(var(i), int(3)),
                Expr::Recur(vec![
                    builtin_ty(
                        Builtin::ArraySet,
                        vec![TypeId::INT],
                        vec![var(a), var(i), int(7)],
                    ),
                    inc(var(i)),
                    if_(lt(var(i), int(2)), ctor(x.at, vec![var(i)]), var(best)),
                ]),
                var(best),
            ),
        );
        x.m.define(x.f, vec![from], x.found, body);
        let (n, ir) = run(&mut x.m, x.f);
        assert_eq!(n, 0, "{ir}");
    }

    /// The variables of a loop are bounded, together with the ones it has.
    #[test]
    fn a_product_of_too_many_fields_stays_one_value() {
        for (fields, splits) in [(MAX_LOOP_VARS - 1, 1), (MAX_LOOP_VARS, 0)] {
            let mut m = Module::new();
            let ty = m.tuple(vec![TypeId::INT; fields]);
            let f = m.declare("f", false);
            let i = m.local("i", TypeId::INT);
            let at = m.local("at", ty);
            let body = loop_(
                vec![i, at],
                vec![int(0), Expr::Tuple(vec![int(0); fields])],
                if_(
                    lt(var(i), int(9)),
                    Expr::Recur(vec![inc(var(i)), Expr::Tuple(vec![var(i); fields])]),
                    var(i),
                ),
            );
            m.define(f, vec![], TypeId::INT, body);
            let (n, ir) = run(&mut m, f);
            assert_eq!(n, splits, "{ir}");
        }
    }
}
