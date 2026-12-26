//! Copies without end.
//!
//! A fn whose types are all written can call itself with other type arguments
//! (`[type.inference]`), and a type can contain itself with other ones:
//!
//! ```text
//! fn depth[A](n: Int, x: A) -> Int uses {} { if n == 0 { 0 } else { 1 + depth(n - 1, [x]) } }
//! enum Nest[A] { End, More(A, Nest[(A, A)]) }
//! ```
//!
//! The recursion ends and every value is finite, but `depth` needs a copy for `Int`, one for
//! `List[Int]`, one for `List[List[Int]]` and so on, and so does showing or comparing a
//! `Nest[Int]`. Monomorphization finds this out, stops, and tells what it is about
//! ([`Monomorphized::endless`](super::Monomorphized::endless)).
//!
//! Each copy knows which copy asked for it ([`Request`]). Endless copies contain an endless chain of
//! such requests, and with it endlessly many copies of one function. The types in them are made
//! from the finitely many constructors of the program, so again and again the type arguments of one
//! of them hold those of an earlier one ([`Mono::holds`]; Kruskal's tree theorem). How much they
//! have grown ([`Request::from`]) is added up over the copies that come from the same first one,
//! which passes any limit ([`MAX_GROWN`]) if they have no end.
//!
//! Copies that have an end usually do not come near it. A trait function that takes a type apart
//! asks for smaller type arguments, and for ones that are little larger if it wraps the value on
//! the way. Other recursion soon asks for the same ones again, and a type that contains itself in
//! the usual way (`List[Tree]` in `Tree`) has few parts that hold it. Recursion that has an end but
//! makes its type arguments larger all the way there can pass the limit, and is then taken for
//! endless.

use std::cell::RefCell;
use std::cmp::Reverse;

use la_arena::ArenaMap;
use rustc_hash::{FxHashMap, FxHashSet};

use super::Mono;
use crate::ir::*;

/// How much type arguments may grow ([`Mono::size`]), all of them together. With `[x]` for `x` it is
/// reached after 141 copies, with `(x, x)` after 12.
const MAX_GROWN: usize = 10_000;

/// What has an instance for each list of type arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Generic {
    /// A function of the input.
    Fn(FnId),
    /// An enum, whose values the trait function `trait_fn` takes apart (such as `Eq.eq`).
    Enum { id: EnumId, trait_fn: FnId },
}

/// How large the type arguments of one instantiation are ([`Mono::size`]).
#[derive(Clone, Copy, Default)]
struct Sizes {
    largest: usize,
    sum: usize,
}

/// Whether `size` is larger than `other`, as far as the sizes tell: the largest one there is also
/// stands for all beyond it.
fn is_larger(size: usize, other: usize) -> bool {
    size > other || size == usize::MAX
}

/// Where a copy comes from.
struct Request {
    of: Generic,
    args: Box<[TypeId]>,
    sizes: Sizes,
    /// The copy whose body asked for it.
    by: Option<FnId>,
    /// The first copy of `of` among those that led to this one, or this one.
    first: FnId,
    /// What the type arguments have grown from, as a [`Sizes::sum`]: the same as the earlier ones
    /// that they hold, or their own if they hold none.
    from: usize,
    /// Of a first one: see [`MAX_GROWN`].
    grown: usize,
}

/// What [`Mono`] keeps to find copies without end.
#[derive(Default)]
pub(super) struct Growth {
    /// The copy whose body is being made.
    pub(super) current: Option<FnId>,
    /// Per copy with type arguments. A copy without any is made once, so no endless chain goes on
    /// through such copies.
    requests: ArenaMap<FnId, Request>,
    /// The answers of [`Mono::size`].
    sizes: FxHashMap<TypeId, usize>,
    /// The answers of [`Mono::holds`].
    holds: RefCell<FxHashMap<(TypeId, TypeId), bool>>,
    /// What has copies without end ([`Monomorphized::endless`](super::Monomorphized::endless)).
    /// Once found, no more bodies are made.
    pub(super) endless: Vec<Generic>,
}

/// A walk over the parts of a type, which goes into each type once: types that contain each other
/// can have far more ways through them than there are types.
#[derive(Default)]
pub(super) struct Walk {
    /// The types it has been in.
    seen: FxHashSet<TypeId>,
    /// The types it is inside of.
    path: Vec<Step>,
}

struct Step {
    ty: TypeId,
    /// Of the type arguments of an enum.
    sizes: Sizes,
    /// See [`Request::from`].
    from: usize,
    /// See [`MAX_GROWN`]; for the types down to this one.
    grown: usize,
}

impl Walk {
    pub(super) fn has_been_in(&self, ty: TypeId) -> bool {
        self.seen.contains(&ty)
    }

    pub(super) fn leave(&mut self) {
        self.path.pop();
    }
}

/// The definitions that a chain without end goes round through, the ones that make the type
/// arguments larger first. `round` has them from the last one back, each with the sizes of its
/// type arguments; `asked` has those of what the last one asks for.
///
/// What counts first is the largest argument: a definition with more type parameters than the one
/// before it has larger ones together without making any.
fn growing_first(
    round: impl IntoIterator<Item = (Generic, Sizes)>,
    mut asked: Sizes,
) -> Vec<Generic> {
    let mut found = Vec::new();
    for (of, own) in round {
        let largest = asked.largest.saturating_sub(own.largest);
        found.push(((largest, asked.sum.saturating_sub(own.sum)), of));
        asked = own;
    }
    found.sort_by_key(|&(growth, _)| Reverse(growth));
    found.into_iter().map(|(_, of)| of).collect()
}

impl Mono<'_> {
    /// Records that the body being made asks for the new copy `new` of `of` for `args`.
    pub(super) fn requested(&mut self, new: FnId, of: Generic, args: &[TypeId]) {
        if args.is_empty() {
            return;
        }
        let by = self.growth.current;
        let sizes = self.sizes(args);
        let mut first = new;
        let mut from = None;
        let mut round = Vec::new();
        let mut at = by;
        while from.is_none()
            && let Some(earlier) = at.and_then(|f| self.growth.requests.get(f))
        {
            round.push((earlier.of, earlier.sizes));
            if earlier.of == of {
                first = earlier.first;
                from = self.all_hold(args, &earlier.args).then_some(earlier.from);
            }
            at = earlier.by;
        }
        let request = Request {
            of,
            args: args.into(),
            sizes,
            by,
            first,
            from: from.unwrap_or(sizes.sum),
            grown: 0,
        };
        self.growth.requests.insert(new, request);
        if let Some(from) = from {
            let grown = &mut self.growth.requests[first].grown;
            *grown = grown.saturating_add(sizes.sum - from);
            if *grown > MAX_GROWN && self.growth.endless.is_empty() {
                self.growth.endless = growing_first(round, sizes);
            }
        }
    }

    /// Goes into `ty` on a walk for the trait function `trait_fn`.
    pub(super) fn enter(&mut self, trait_fn: FnId, ty: TypeId, walk: &mut Walk) {
        let (id, args) = match self.out.ty(ty) {
            Type::Enum(id, args) => (Some(*id), args.clone()),
            _ => (None, Vec::new()),
        };
        let sizes = self.sizes(&args);
        let mut from = sizes.sum;
        let mut grown = walk.path.last().map_or(0, |step| step.grown);
        if let Some(id) = id
            && !args.is_empty()
        {
            let held = walk.path.iter().rposition(|step| {
                is_larger(sizes.sum, step.sizes.sum)
                    && matches!(self.out.ty(step.ty), Type::Enum(outer, earlier)
                        if *outer == id && self.all_hold(&args, earlier))
            });
            if let Some(held) = held {
                from = walk.path[held].from;
                grown = grown.saturating_add(sizes.sum - from);
                if grown > MAX_GROWN && self.growth.endless.is_empty() {
                    let steps = walk.path[held..].iter().rev();
                    let round = steps.filter_map(|step| match *self.out.ty(step.ty) {
                        Type::Enum(id, _) => Some((Generic::Enum { id, trait_fn }, step.sizes)),
                        _ => None,
                    });
                    self.growth.endless = growing_first(round, sizes);
                }
            }
        }
        walk.seen.insert(ty);
        walk.path.push(Step {
            ty,
            sizes,
            from,
            grown,
        });
    }

    /// Whether each of `tys` holds the one of `earlier` at its position ([`Mono::holds`]).
    fn all_hold(&self, tys: &[TypeId], earlier: &[TypeId]) -> bool {
        // By size first: one of them that is too small settles it without a look into the others.
        let pairs = || tys.iter().copied().zip(earlier.iter().copied());
        pairs().all(|(ty, part)| self.can_hold(ty, part))
            && pairs().all(|(ty, part)| self.holds(ty, part))
    }

    /// Whether leaving out parts of `ty` can give `part`: `List[Int]` holds `Int`, and
    /// `(List[Int], List[Int])` holds `(Int, Int)`.
    fn holds(&self, ty: TypeId, part: TypeId) -> bool {
        if ty == part {
            return true;
        }
        if !self.can_hold(ty, part) {
            return false;
        }
        if let Some(&holds) = self.growth.holds.borrow().get(&(ty, part)) {
            return holds;
        }
        let inside = self.parts(ty);
        let holds = inside.iter().any(|&t| self.holds(t, part))
            || self.same_constructor(ty, part) && self.all_hold(&inside, &self.parts(part));
        self.growth.holds.borrow_mut().insert((ty, part), holds);
        holds
    }

    /// Whether the sizes let `ty` hold `part`: another type that it holds is smaller.
    fn can_hold(&self, ty: TypeId, part: TypeId) -> bool {
        ty == part || is_larger(self.growth.sizes[&ty], self.growth.sizes[&part])
    }

    /// Whether the types differ only in their parts.
    fn same_constructor(&self, a: TypeId, b: TypeId) -> bool {
        match (self.out.ty(a), self.out.ty(b)) {
            (Type::Enum(a, _), Type::Enum(b, _)) => a == b,
            (Type::Tuple(a), Type::Tuple(b)) => a.len() == b.len(),
            (Type::List(_), Type::List(_))
            | (Type::Array(_), Type::Array(_))
            | (Type::Cell(_), Type::Cell(_)) => true,
            (Type::Fn(a), Type::Fn(b)) => {
                a.params.len() == b.params.len()
                    && (a.fails, a.suspends, a.ev, a.uses) == (b.fails, b.suspends, b.ev, b.uses)
            }
            (&Type::Handler(a), &Type::Handler(b)) => {
                self.out.effects[a].decl == self.out.effects[b].decl
            }
            _ => false,
        }
    }

    /// The types that `ty` is made from.
    fn parts(&self, ty: TypeId) -> Vec<TypeId> {
        match self.out.ty(ty) {
            Type::Tuple(ts) | Type::Enum(_, ts) => ts.clone(),
            Type::List(t) | Type::Array(t) | Type::Cell(t) => vec![*t],
            Type::Fn(f) => f.params.iter().copied().chain([f.ret]).collect(),
            Type::Handler(e) => self.out.effects[*e].args.clone(),
            _ => Vec::new(),
        }
    }

    fn sizes(&mut self, args: &[TypeId]) -> Sizes {
        let mut sizes = Sizes::default();
        for &ty in args {
            let size = self.size(ty);
            sizes.largest = sizes.largest.max(size);
            sizes.sum = sizes.sum.saturating_add(size);
        }
        sizes
    }

    /// The number of types that `ty` is written with.
    fn size(&mut self, ty: TypeId) -> usize {
        if let Some(&size) = self.growth.sizes.get(&ty) {
            return size;
        }
        let parts = self.parts(ty).into_iter();
        let size = parts.fold(1usize, |size, part| size.saturating_add(self.size(part)));
        self.growth.sizes.insert(ty, size);
        size
    }
}
