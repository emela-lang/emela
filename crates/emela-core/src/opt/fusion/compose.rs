//! The law `array_compose`: a loop that reads the array of another loop computes its elements
//! itself.
//!
//! ```text
//! let b = ArrayMapRange(0, n, |j| E) in
//! … ArrayMapRange(lo, hi, |i| … ArrayLoadUnchecked(b, i) …) … Array.size(b) …
//! →
//! let s = n in
//! … ArrayMapRange(lo, hi, |i| let x = E[j := i] in … x …) … s …
//! ```
//!
//! The first loop is the *producer*, the second the *reader*. The contract is the entry of the law
//! in [`super::law`]; this module says why each precondition is there.
//!
//! # Why the result is the same
//!
//! - **Every element is the one the array held.** The analysis
//!   [`sizes`](crate::opt::analysis::sizes) proves for the reader that 0 <= i < Array.size(b), and
//!   for the producer that n >= 0, so that Array.size(b) is n. Position i of b was E with j = i. E
//!   may load without a test itself: such a load is in range for every j below n, and i is one.
//! - **Nothing a program can observe moves.** E is evaluated later than before: after the checks
//!   between the two loops, and between the elements of the reader. It is total (no effect, failure,
//!   suspension or defect, and it ends), so neither the order nor a defect that comes first can
//!   show it. The end n is evaluated where it was.
//! - **No operation is added.** E is moved, not copied. It is bound at the start of the iteration and
//!   evaluated once for each i, however often the reader reads the element, and the counter takes a
//!   position at most once. An element the reader needs only in some iterations was computed for all
//!   of them before.
//! - **Every Float operation rounds as before**: they are the same operations on the same operands.
//!
//! # Where the reader may be
//!
//! The producer and the reader run in the same activation of one function, lambda, iteration of a
//! loop or body of a `with` ([`Place::frame`]), so the reader runs at most once for each time the
//! producer did. The body of a `with` counts as its own: no computation moves across a release.
//!
//! The read must be in the body of the reader itself, not in a loop or lambda in it.
//!
//! # Arrays that are written in place
//!
//! `Array.set(a, i, v)` writes into `a` when nothing else refers to it, and the specification
//! promises that where `a` is not used later. When E reads `a`, moving E past such a write would make
//! the program use `a` later, and the write would copy the array. So nothing between the two loops
//! may write an array ([`Place::writes`]), neither an `Array.set` nor a call that may do one.
//!
//! A write inside the function of an `ArrayMapRange` is not between them. It cannot reach an array
//! from outside, which the next iteration needs again.
//!
//! # Several loops
//!
//! One producer may read another, and one reader several. The law decides them from the last to the
//! first. A producer with two readers is composed when both have already been composed into one loop:
//! in `t = b.scale(k); a.add(t).sub(t)` the sum is composed into the difference first, and then
//! both reads of `t` are in it.

use rustc_hash::FxHashMap;

use crate::intrinsics::Builtin;
use crate::ir::{Callee, Expr, Lit, Local, Module, TypeId};
use crate::opt::RuleStats;
use crate::opt::analysis::sizes::{SizeFacts, counted_loop, counted_loop_mut, never_returns};
use crate::opt::elementwise::{Context, writes_itself};
use crate::opt::reduce::subst::{is_atom, size};

/// The most expression nodes the body of a composed loop may have. An operation on vectors is about
/// ten nodes, so this is a chain of about fifty of them. Past it, a loop that needs more values at
/// the same time than the machine has registers gains nothing from being one loop.
pub const MAX_COMPOSED_NODES: u32 = 512;

/// Composes the loops of `body`. `facts` must be those of `body`.
pub(in crate::opt) fn array_compose(
    m: &mut Module,
    cx: &mut Context,
    facts: &SizeFacts,
    body: &mut Expr,
) -> RuleStats {
    let mut walk = Collect {
        m,
        cx,
        facts,
        at: Place::default(),
        frames: 0,
        most: 0,
        producers: Vec::new(),
        index: FxHashMap::default(),
        loops: FxHashMap::default(),
    };
    walk.expr(body);
    let Collect {
        producers, loops, ..
    } = walk;
    if producers.is_empty() {
        return RuleStats::default();
    }
    let (plan, stats) = decide(m, cx, &producers, &loops);
    if stats.applied > 0 {
        Compose {
            m,
            plan,
            sizes: FxHashMap::default(),
            elements: FxHashMap::default(),
            moved: FxHashMap::default(),
        }
        .expr(body);
    }
    stats
}

/// A point of a body in evaluation order. Between two points with equal places there is no write of
/// an array, and the later one is reached at most once for each time the earlier one is.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Place {
    /// The function, lambda, loop body or body of a `with` the point is in.
    frame: u32,
    /// How many writes of an array may have been made before it, on the path with the most of them.
    writes: u32,
}

/// `let b = ArrayMapRange(0, n, |counter| element)`, where n is the size of b.
struct Producer<'a> {
    counter: Local,
    element: &'a Expr,
    ty: TypeId,
    /// Where b has been built.
    at: Place,
    /// For each load of an element that the law can replace, the counter of the loop it is in.
    loads: Vec<Local>,
    /// Whether b is read in another way than by such a load or by Array.size.
    escapes: bool,
}

/// `ArrayMapRange(lo, hi, |counter| …)`, by its counter.
struct Loop {
    /// Where the loop starts.
    at: Place,
    /// The frame of its body.
    body: u32,
    /// The number of nodes of its body.
    nodes: u32,
}

/// Finds the producers of a body and their reads.
struct Collect<'a, 'm> {
    m: &'m Module,
    cx: &'m Context,
    facts: &'m SizeFacts,
    at: Place,
    /// The number of frames so far.
    frames: u32,
    /// The most writes on any path so far, with the paths that do not return.
    most: u32,
    /// In the order of their bindings.
    producers: Vec<Producer<'a>>,
    index: FxHashMap<Local, usize>,
    loops: FxHashMap<Local, Loop>,
}

impl<'a> Collect<'a, '_> {
    fn expr(&mut self, mut e: &'a Expr) {
        while let Expr::Let { var, value, body } = e {
            self.expr(value);
            self.producer(*var, value);
            e = body;
        }
        match e {
            Expr::Var(x) => {
                if let Some(&k) = self.index.get(x) {
                    self.producers[k].escapes = true;
                }
            }
            Expr::Builtin { op, args, .. } => self.builtin(*op, args, e),
            Expr::Lambda { body, .. } => {
                let frame = self.frame();
                self.elsewhere(frame, body);
            }
            Expr::Loop { vars, inits, body } => {
                inits.iter().for_each(|init| self.expr(init));
                if let Some((counter, _lo, hi, step_branch, exit_branch)) =
                    counted_loop(vars, inits, body)
                    && !self.subtree_may_write(step_branch)
                {
                    self.expr(hi);
                    let step_frame = self.frame();
                    self.loops.insert(
                        counter,
                        Loop {
                            at: self.at,
                            body: step_frame,
                            nodes: size(step_branch),
                        },
                    );
                    self.at.writes = self.most_writes(|w| {
                        let outer = std::mem::replace(&mut w.at.frame, step_frame);
                        w.expr(step_branch);
                        w.at.frame = outer;
                        w.framed(exit_branch);
                    });
                } else {
                    // An iteration that ends in `recur` has written too.
                    self.at.writes = self.most_writes(|w| w.framed(body));
                }
            }
            Expr::With { binds, body } => {
                // What a `with` acquires and releases is not looked at: nothing moves across it.
                self.write();
                self.at.writes = self.most_writes(|w| {
                    for b in binds {
                        w.framed(&b.value);
                        if let Some(release) = &b.release {
                            w.framed(&release.body);
                        }
                    }
                    w.framed(body);
                });
                self.write();
            }
            Expr::If { cond, then, else_ } => {
                self.expr(cond);
                self.branches([(None, &**then), (None, &**else_)]);
            }
            Expr::Match { scrutinee, arms } => {
                self.expr(scrutinee);
                self.branches(arms.iter().map(|arm| (arm.guard.as_ref(), &arm.body)));
            }
            Expr::Escape { body, arms } => {
                // A failure may leave the body after any of its writes.
                self.at.writes = self.most_writes(|w| w.expr(body));
                self.branches(arms.iter().map(|arm| (arm.guard.as_ref(), &arm.body)));
            }
            _ => {
                e.for_each_child(&mut |c| self.expr(c));
                if self.may_write(e) {
                    self.write();
                }
            }
        }
    }

    fn builtin(&mut self, op: Builtin, args: &'a [Expr], e: &'a Expr) {
        match (op, args) {
            // The size of a producer is a number the law has.
            (Builtin::ArraySize, [Expr::Var(b)]) if self.index.contains_key(b) => {}
            (Builtin::ArrayLoadUnchecked, [Expr::Var(b), Expr::Var(i)])
                if self.index.contains_key(b) =>
            {
                let producer = &mut self.producers[self.index[b]];
                if self.facts.in_loop_entry_range(*b, *i)
                    && self.loops.get(i).is_some_and(|l| l.body == self.at.frame)
                {
                    producer.loads.push(*i);
                } else {
                    producer.escapes = true;
                }
            }
            (Builtin::ArrayMapRange, [lo, hi, Expr::Lambda { params, body, .. }])
                if params.len() == 1 =>
            {
                self.expr(lo);
                self.expr(hi);
                let frame = self.frame();
                self.loops.insert(
                    params[0],
                    Loop {
                        at: self.at,
                        body: frame,
                        nodes: size(body),
                    },
                );
                self.elsewhere(frame, body);
            }
            _ => {
                args.iter().for_each(|a| self.expr(a));
                if self.may_write(e) {
                    self.write();
                }
            }
        }
    }

    /// Records `let b = value`, if it is a producer. The value has been walked.
    fn producer(&mut self, b: Local, value: &'a Expr) {
        if let Expr::Builtin {
            op: Builtin::ArrayMapRange,
            ty_args,
            args,
        } = value
            && let [_, _, Expr::Lambda { params, body, .. }] = args.as_slice()
            && self.facts.is_exact(b)
        {
            self.index.insert(b, self.producers.len());
            self.producers.push(Producer {
                counter: params[0],
                element: body,
                ty: ty_args[0],
                at: self.at,
                loads: Vec::new(),
                escapes: false,
            });
        }
    }

    fn may_write(&self, e: &Expr) -> bool {
        match e {
            Expr::Call {
                callee: Callee::Direct { f, .. },
                ..
            } => self.cx.may_write(*f),
            _ => writes_itself(e),
        }
    }

    fn subtree_may_write(&self, e: &Expr) -> bool {
        if self.may_write(e) {
            return true;
        }
        let mut found = false;
        e.for_each_child(&mut |c| found |= self.subtree_may_write(c));
        found
    }

    fn write(&mut self) {
        self.at.writes += 1;
        self.most = self.most.max(self.at.writes);
    }

    /// Runs `walk` and returns the most writes there may have been at any point of it.
    fn most_writes(&mut self, walk: impl FnOnce(&mut Self)) -> u32 {
        let before = std::mem::replace(&mut self.most, self.at.writes);
        walk(self);
        let most = self.most;
        self.most = most.max(before);
        most
    }

    /// A new frame.
    fn frame(&mut self) -> u32 {
        self.frames += 1;
        self.frames
    }

    /// Walks a part that has its own frame and runs here.
    fn framed(&mut self, e: &'a Expr) {
        let frame = self.frame();
        let outer = std::mem::replace(&mut self.at.frame, frame);
        self.expr(e);
        self.at.frame = outer;
    }

    /// Walks the body of a function, in the frame made for it. What it writes is not written here:
    /// a lambda runs when it is called, which is a write there, and the function of an
    /// `ArrayMapRange` cannot write an array from outside it.
    fn elsewhere(&mut self, frame: u32, body: &'a Expr) {
        let outer = std::mem::replace(&mut self.at.frame, frame);
        let (writes, most) = (self.at.writes, self.most);
        self.expr(body);
        (self.at.writes, self.most) = (writes, most);
        self.at.frame = outer;
    }

    /// Walks the arms of a branch. One that never returns does not lead to what comes after.
    fn branches(&mut self, arms: impl IntoIterator<Item = (Option<&'a Expr>, &'a Expr)>) {
        let mut start = self.at.writes;
        let mut end = start;
        for (guard, body) in arms {
            self.at.writes = start;
            if let Some(guard) = guard {
                self.expr(guard);
                start = self.at.writes;
            }
            self.expr(body);
            if !never_returns(self.m, body) {
                end = end.max(self.at.writes);
            }
        }
        self.at.writes = end.max(start);
    }
}

/// Which producers go, and the loop each goes into.
#[derive(Default)]
struct Plan {
    /// The counter of a producer that is composed, to the counter that takes its place.
    into: FxHashMap<Local, Local>,
}

impl Plan {
    /// The counter of the loop that computes what the loop of `counter` computed.
    fn home(&self, counter: Local) -> Local {
        self.into.get(&counter).copied().unwrap_or(counter)
    }
}

/// Decides the producers from the last to the first. A reader that is a producer itself is bound
/// after the array it reads, so it has been decided, and the loop it is in then is final.
fn decide(
    m: &Module,
    cx: &mut Context,
    producers: &[Producer],
    loops: &FxHashMap<Local, Loop>,
) -> (Plan, RuleStats) {
    let mut plan = Plan::default();
    let mut stats = RuleStats::default();
    let mut nodes: FxHashMap<Local, u32> = loops.iter().map(|(&i, l)| (i, l.nodes)).collect();
    for p in producers.iter().rev() {
        let Some(&first) = p.loads.first() else {
            // No loop reads it at its counter: this is not a site.
            continue;
        };
        let home = plan.home(first);
        // A load has three nodes and becomes one, and the element gets a `let`.
        let composed = nodes[&home] + nodes[&p.counter] + 1 - 2 * p.loads.len() as u32;
        let fits = !p.escapes
            && composed <= MAX_COMPOSED_NODES
            && p.loads
                .iter()
                .all(|i| loops[i].at == p.at && plan.home(*i) == home)
            && !cx.holds_finalizer(m, p.ty)
            && cx.reads_plain_data(m, p.element)
            && cx.is_total(m, p.element);
        if fits {
            plan.into.insert(p.counter, home);
            nodes.insert(home, composed);
            stats.applied += 1;
        } else {
            stats.deopt += 1;
        }
    }
    (plan, stats)
}

/// Rewrites a body as the plan says, in one walk in evaluation order.
struct Compose<'a> {
    m: &'a mut Module,
    plan: Plan,
    /// The size of each array that is gone, an atom.
    sizes: FxHashMap<Local, Expr>,
    /// The variable that holds the element of each array that is gone.
    elements: FxHashMap<Local, Local>,
    /// The elements each loop computes first, by its counter, in the order of the bindings of
    /// their arrays: an element may read an earlier one.
    moved: FxHashMap<Local, Vec<(Local, Expr)>>,
}

impl Compose<'_> {
    fn expr(&mut self, e: &mut Expr) {
        let mut at = e;
        while let Expr::Let { var, value, .. } = at {
            let b = *var;
            self.expr(value);
            if let Some(home) = self.home_of(value) {
                let Expr::Let { value, body, .. } = std::mem::replace(at, Expr::Lit(Lit::Unit))
                else {
                    unreachable!("matched above")
                };
                let (n, element, ty) = parts(*value);
                let hint = self.m.locals[b].hint.clone();
                let x = self.m.local(&hint, ty);
                self.elements.insert(b, x);
                self.moved.entry(home).or_default().push((x, element));
                if is_atom(&n) {
                    self.sizes.insert(b, n);
                    *at = *body;
                    continue;
                }
                let s = self.m.local("size", TypeId::INT);
                self.sizes.insert(b, Expr::Var(s));
                *at = Expr::Let {
                    var: s,
                    value: Box::new(n),
                    body,
                };
            }
            let Expr::Let { body, .. } = at else {
                unreachable!("still a `let`")
            };
            at = body;
        }
        if let Expr::Var(x) = at {
            *x = self.plan.home(*x);
            return;
        }
        if let Expr::Builtin { op, args, .. } = at
            && let Some(Expr::Var(b)) = args.first()
        {
            let new = match op {
                Builtin::ArraySize => self.sizes.get(b).cloned(),
                Builtin::ArrayLoadUnchecked => self.elements.get(b).map(|&x| Expr::Var(x)),
                _ => None,
            };
            if let Some(new) = new {
                *at = new;
                return;
            }
        }
        crate::tail::for_each_child_mut(at, &mut |c| self.expr(c));
        if let Some((i, body)) = mapped(at)
            && let Some(elements) = self.moved.remove(&i)
        {
            let rest = std::mem::replace(body, Expr::Lit(Lit::Unit));
            *body = elements
                .into_iter()
                .rev()
                .fold(rest, |body, (var, value)| Expr::Let {
                    var,
                    value: Box::new(value),
                    body: Box::new(body),
                });
        } else if let Expr::Loop { vars, inits, body } = at
            && let Some((i, step_branch)) = counted_loop_mut(vars, inits, body)
            && let Some(elements) = self.moved.remove(&i)
        {
            let rest = std::mem::replace(step_branch, Expr::Lit(Lit::Unit));
            *step_branch = elements
                .into_iter()
                .rev()
                .fold(rest, |body, (var, value)| Expr::Let {
                    var,
                    value: Box::new(value),
                    body: Box::new(body),
                });
        }
    }

    /// The loop `value` is composed into, if it is a producer the plan removes.
    fn home_of(&self, value: &mut Expr) -> Option<Local> {
        let (counter, _) = mapped(value)?;
        self.plan.into.get(&counter).copied()
    }
}

/// The counter and the body of an `ArrayMapRange` whose function is a literal.
fn mapped(e: &mut Expr) -> Option<(Local, &mut Expr)> {
    if let Expr::Builtin {
        op: Builtin::ArrayMapRange,
        args,
        ..
    } = e
        && let Some(Expr::Lambda { params, body, .. }) = args.last_mut()
        && let [counter] = params.as_slice()
    {
        return Some((*counter, body));
    }
    None
}

/// The end, the element and the type of the elements of a producer.
fn parts(value: Expr) -> (Expr, Expr, TypeId) {
    let Expr::Builtin {
        ty_args, mut args, ..
    } = value
    else {
        unreachable!("a producer is an ArrayMapRange")
    };
    let Some(Expr::Lambda { body, .. }) = args.pop() else {
        unreachable!("the function of a producer is a literal")
    };
    let Some(n) = args.pop() else {
        unreachable!("a producer has an end")
    };
    (n, *body, ty_args[0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::*;
    use crate::ir::{BinOp, FnType, OpTy, Type};
    use crate::opt::analysis::sizes;
    use crate::opt::testing::{Arrays, add, eq};

    fn run(a: &mut Arrays, params: Vec<Local>, ret: TypeId, body: Expr) -> (RuleStats, Expr) {
        a.run(params, ret, body, |m, cx, e| {
            let facts = sizes::of_body(m, e);
            array_compose(m, cx, &facts, e)
        })
    }

    /// `let b = ArrayMapRange(0, Array.size(x), |j| element) in between(ArrayMapRange(0,
    /// Array.size(b), |i| read(b[i])))`.
    struct Pair {
        a: Arrays,
        x: Local,
        b: Local,
        i: Local,
        j: Local,
    }

    impl Pair {
        fn new() -> Self {
            let mut a = Arrays::new();
            let (x, b, i, j) = (a.array("x"), a.array("b"), a.int("i"), a.int("j"));
            Pair { a, x, b, i, j }
        }

        /// `x[j] + 1.0`.
        fn element(&self) -> Expr {
            add(self.a.load(self.x, self.j), float(1.0))
        }

        fn producer(&mut self, element: Expr) -> Expr {
            let n = self.a.size(var(self.x));
            self.a.map_range(int(0), n, self.j, element)
        }

        fn reader(&mut self, element: Expr) -> Expr {
            let n = self.a.size(var(self.b));
            self.a.map_range(int(0), n, self.i, element)
        }

        /// Runs the law on `let b = producer in rest`, with x as the only parameter.
        fn run(&mut self, producer: Expr, rest: Expr) -> (RuleStats, Expr) {
            let ret = self.a.floats();
            run(&mut self.a, vec![self.x], ret, let_(self.b, producer, rest))
        }

        /// Asserts that the law looks at the pair and leaves it.
        fn declined(mut self, producer: Expr, rest: Expr, why: &str) {
            let before = let_(self.b, producer.clone(), rest.clone());
            let (stats, body) = self.run(producer, rest);
            assert_eq!((stats.applied, stats.deopt), (0, 1), "{why}");
            assert_eq!(body, before, "{why}");
        }
    }

    /// The element is computed once at the start of the turn, at the reader's counter, and the
    /// size is bound where the array was.
    #[test]
    fn the_reader_computes_the_element() {
        let mut p = Pair::new();
        let (x, b, i) = (p.x, p.b, p.i);
        let element = p.element();
        let producer = p.producer(element);
        let twice = add(p.a.load(b, i), p.a.load(b, i));
        let reader = p.reader(twice);
        let (stats, body) = p.run(producer, reader);
        assert_eq!((stats.applied, stats.deopt), (1, 0));

        let Expr::Let {
            var: s,
            value,
            body,
        } = body
        else {
            panic!("the size")
        };
        assert_eq!(*value, p.a.size(var(x)));
        let Expr::Builtin { args, .. } = *body else {
            panic!("the loop")
        };
        assert_eq!(args[..2], [int(0), var(s)]);
        let Expr::Lambda { params, body, .. } = &args[2] else {
            panic!("the function")
        };
        assert_eq!(*params, vec![i]);
        let Expr::Let {
            var: e,
            value,
            body,
        } = &**body
        else {
            panic!("the element")
        };
        assert_eq!(**value, add(p.a.load(x, i), float(1.0)));
        assert_eq!(**body, add(var(*e), var(*e)));
    }

    /// An element that may stop the program would stop it at another point.
    #[test]
    fn an_element_with_a_defect_stays() {
        let mut p = Pair::new();
        let q = p.a.int("q");
        let quotient = bin(BinOp::Div, OpTy::Int, int(1), var(p.j));
        let producer = p.producer(let_(q, quotient, float(0.0)));
        let read = p.a.load(p.b, p.i);
        let reader = p.reader(read);
        p.declined(producer, reader, "a division");
    }

    /// An `Array.set` between the loops may write into `x` only when the producer has read it.
    #[test]
    fn a_write_between_the_loops_keeps_them_apart() {
        let mut p = Pair::new();
        let y = p.a.array("y");
        let element = p.element();
        let producer = p.producer(element);
        let sum = add(p.a.load(p.b, p.i), p.a.load(y, p.i));
        let reader = p.reader(sum);
        let written = p.a.set(var(p.x), int(0), float(2.0));
        p.declined(producer, let_(y, written, reader), "a write");
    }

    /// The same, with the write in a function that is called.
    #[test]
    fn a_call_that_may_write_keeps_them_apart() {
        let mut p = Pair::new();
        let (y, z) = (p.a.array("y"), p.a.array("z"));
        let floats = p.a.floats();
        let written = p.a.set(var(z), int(0), float(2.0));
        let first = p.a.define("first", vec![z], floats, written);
        let element = p.element();
        let producer = p.producer(element);
        let read = p.a.load(p.b, p.i);
        let reader = p.reader(read);
        let rest = let_(y, call(first, vec![var(p.x)]), reader);
        p.declined(producer, rest, "a call that writes");
    }

    /// A read outside a loop at the position the reader is at does not exist; a read by a value
    /// that holds the array does.
    #[test]
    fn an_array_that_is_read_in_another_way_is_built() {
        let mut p = Pair::new();
        let y = p.a.array("y");
        let element = p.element();
        let producer = p.producer(element);
        let read = p.a.load(p.b, p.i);
        let reader = p.reader(read);
        let b = p.b;
        p.declined(producer, let_(y, reader, var(b)), "a result");
    }

    /// A lambda that is a value may run later or never.
    #[test]
    fn a_reader_in_a_lambda_stays() {
        let mut p = Pair::new();
        let floats = p.a.floats();
        let ty = p.a.m.func(FnType::pure(vec![], floats));
        let f = p.a.m.local("f", ty);
        let element = p.element();
        let producer = p.producer(element);
        let read = p.a.load(p.b, p.i);
        let reader = p.reader(read);
        let rest = let_(f, lambda(vec![], ty, reader), call_value(var(f), vec![]));
        p.declined(producer, rest, "a lambda");
    }

    /// A loop runs the reader once for each turn, and the producer ran once.
    #[test]
    fn a_reader_in_a_loop_stays() {
        let mut p = Pair::new();
        let (y, element) = (p.a.array("y"), p.element());
        let producer = p.producer(element);
        let read = p.a.load(p.b, p.i);
        let reader = p.reader(read);
        let turns = Expr::Loop {
            vars: vec![y],
            inits: vec![var(p.x)],
            body: Box::new(if_(
                eq(p.a.size(var(y)), int(0)),
                var(y),
                Expr::Recur(vec![reader]),
            )),
        };
        p.declined(producer, turns, "a loop");
    }

    /// An element that reads a cell is dropped at a point a program can see.
    #[test]
    fn an_element_with_a_finalizer_stays() {
        let mut p = Pair::new();
        let cell = p.a.m.intern(Type::Cell(TypeId::FLOAT));
        let (c, d) = (p.a.m.local("c", cell), p.a.m.local("d", cell));
        let producer = p.producer(let_(d, var(c), float(1.0)));
        let read = p.a.load(p.b, p.i);
        let reader = p.reader(read);
        let before = let_(p.b, producer, reader);
        let ret = p.a.floats();
        let (stats, body) = run(&mut p.a, vec![p.x, c], ret, before.clone());
        assert_eq!((stats.applied, stats.deopt), (0, 1));
        assert_eq!(body, before);
    }

    /// `x[j] + 1.0 + 1.0 + …`, of `nodes` nodes.
    fn long(p: &Pair, nodes: u32) -> Expr {
        let mut e = p.a.load(p.x, p.j);
        while size(&e) + 2 <= nodes {
            e = add(e, float(1.0));
        }
        assert_eq!(size(&e), nodes);
        e
    }

    /// The budget: the load of the reader becomes a variable and the element gets a `let`.
    #[test]
    fn a_loop_does_not_grow_past_the_budget() {
        let mut p = Pair::new();
        // The reader has the 3 nodes of its load.
        let fits = long(&p, MAX_COMPOSED_NODES - 3);
        let producer = p.producer(fits);
        let read = p.a.load(p.b, p.i);
        let reader = p.reader(read);
        assert_eq!(p.run(producer, reader).0.applied, 1);

        let mut p = Pair::new();
        let too_long = long(&p, MAX_COMPOSED_NODES - 1);
        let producer = p.producer(too_long);
        let read = p.a.load(p.b, p.i);
        let reader = p.reader(read);
        p.declined(producer, reader, "a long element");
    }

    /// A counted `Expr::Loop` (such as `Array.fold` or a dot product) reading an `ArrayMapRange`
    /// producer composes the producer into the loop with zero intermediate array allocation.
    #[test]
    fn a_counted_loop_reader_composes_the_producer() {
        let mut p = Pair::new();
        let acc = p.a.m.local("acc", TypeId::FLOAT);
        let element = p.element();
        let producer = p.producer(element);
        let step_i = Expr::Binary {
            op: BinOp::Add,
            ty: OpTy::Int,
            lhs: Box::new(var(p.i)),
            rhs: Box::new(int(1)),
        };
        let cond = Expr::Binary {
            op: BinOp::Lt,
            ty: OpTy::Int,
            lhs: Box::new(var(p.i)),
            rhs: Box::new(p.a.size(var(p.b))),
        };
        let fold_loop = Expr::Loop {
            vars: vec![p.i, acc],
            inits: vec![int(0), float(0.0)],
            body: Box::new(if_(
                cond,
                Expr::Recur(vec![step_i, add(var(acc), p.a.load(p.b, p.i))]),
                var(acc),
            )),
        };
        let (stats, body) = run(
            &mut p.a,
            vec![p.x],
            TypeId::FLOAT,
            let_(p.b, producer, fold_loop),
        );
        assert_eq!((stats.applied, stats.deopt), (1, 0));
        let dumped = format!("{body:?}");
        assert!(
            !dumped.contains("ArrayMapRange"),
            "producer array should be eliminated: {dumped}"
        );
    }

    /// A counted `Expr::Loop` whose bound (`i < 5`) is NOT proved `<= Array.size(b)` at the
    /// step-branch entry must not hoist the producer element above an inner `if i < Array.size(b)`
    /// guard — otherwise iterations `i >= Array.size(x)` would read out of bounds from `x`.
    #[test]
    fn counted_loop_with_inner_index_guard_does_not_compose() {
        let mut p = Pair::new();
        let acc = p.a.m.local("acc", TypeId::FLOAT);
        let producer = p.producer(p.element());
        let step_i = Expr::Binary {
            op: BinOp::Add,
            ty: OpTy::Int,
            lhs: Box::new(var(p.i)),
            rhs: Box::new(int(1)),
        };
        let outer_cond = Expr::Binary {
            op: BinOp::Lt,
            ty: OpTy::Int,
            lhs: Box::new(var(p.i)),
            rhs: Box::new(int(5)),
        };
        let inner_cond = Expr::Binary {
            op: BinOp::Lt,
            ty: OpTy::Int,
            lhs: Box::new(var(p.i)),
            rhs: Box::new(p.a.size(var(p.b))),
        };
        let guarded_read = if_(inner_cond, p.a.load(p.b, p.i), float(0.0));
        let fold_loop = Expr::Loop {
            vars: vec![p.i, acc],
            inits: vec![int(0), float(0.0)],
            body: Box::new(if_(
                outer_cond,
                Expr::Recur(vec![step_i, add(var(acc), guarded_read)]),
                var(acc),
            )),
        };
        let before = let_(p.b, producer, fold_loop);
        let (stats, body) = run(&mut p.a, vec![p.x], TypeId::FLOAT, before.clone());
        assert_eq!(stats.applied, 0, "must not compose above inner guard");
        assert_eq!(body, before);
    }

    /// Even an inner `if 5 <= Array.size(b)` guard inside the step branch must not authorize
    /// hoisting the producer element to the entry of the step branch.
    #[test]
    fn counted_loop_with_inner_size_order_guard_does_not_compose() {
        let mut p = Pair::new();
        let acc = p.a.m.local("acc", TypeId::FLOAT);
        let producer = p.producer(p.element());
        let step_i = Expr::Binary {
            op: BinOp::Add,
            ty: OpTy::Int,
            lhs: Box::new(var(p.i)),
            rhs: Box::new(int(1)),
        };
        let outer_cond = Expr::Binary {
            op: BinOp::Lt,
            ty: OpTy::Int,
            lhs: Box::new(var(p.i)),
            rhs: Box::new(int(5)),
        };
        let inner_order = Expr::Binary {
            op: BinOp::Le,
            ty: OpTy::Int,
            lhs: Box::new(int(5)),
            rhs: Box::new(p.a.size(var(p.b))),
        };
        let inner_ge0 = Expr::Binary {
            op: BinOp::Ge,
            ty: OpTy::Int,
            lhs: Box::new(var(p.i)),
            rhs: Box::new(int(0)),
        };
        let inner_lt = Expr::Binary {
            op: BinOp::Lt,
            ty: OpTy::Int,
            lhs: Box::new(var(p.i)),
            rhs: Box::new(p.a.size(var(p.b))),
        };
        let inner_bounds = Expr::Binary {
            op: BinOp::And,
            ty: OpTy::Bool,
            lhs: Box::new(inner_ge0),
            rhs: Box::new(inner_lt),
        };
        let guarded_read = if_(
            inner_order,
            if_(inner_bounds, p.a.load(p.b, p.i), float(0.0)),
            float(0.0),
        );
        let fold_loop = Expr::Loop {
            vars: vec![p.i, acc],
            inits: vec![int(0), float(0.0)],
            body: Box::new(if_(
                outer_cond,
                Expr::Recur(vec![step_i, add(var(acc), guarded_read)]),
                var(acc),
            )),
        };
        let before = let_(p.b, producer, fold_loop);
        let (stats, body) = run(&mut p.a, vec![p.x], TypeId::FLOAT, before.clone());
        assert_eq!(
            stats.applied, 0,
            "must not compose using inner 5 <= Array.size(b) guard"
        );
        assert_eq!(body, before);
    }
}
