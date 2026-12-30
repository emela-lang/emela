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
//! such requests. After a finite prefix, every definition on the chain has been seen before.
//! Some definition occurs infinitely often. The types in its requests are made from the finitely
//! many constructors of the program, so again and again the type arguments of one request hold
//! those of an earlier one ([`Mono::holds`]; Kruskal's tree theorem). How much they have grown
//! ([`Request::growth`]) is added up over the copies that come from the same first one, which passes
//! any limit ([`MAX_GROWN`]) if they have no end.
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
use crate::ir::dump::type_name;
use crate::ir::*;

/// How much type arguments may grow ([`Mono::size`]), all of them together, once a request repeats.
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
    /// Growth since this run of increasing type arguments began ([`Mono::larger_by`]).
    /// A new definition on the path starts another run.
    growth: usize,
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
struct Walk {
    /// The types it has been in.
    seen: FxHashSet<TypeId>,
    /// The generic enums it is inside of, and the last visit to each on this path.
    path: Vec<Step>,
    last: FxHashMap<EnumId, usize>,
}

impl Walk {
    fn leave(&mut self) {
        let step = self.path.pop().unwrap();
        if let Some(previous) = step.previous {
            self.last.insert(step.id, previous);
        } else {
            self.last.remove(&step.id);
        }
    }
}

struct Step {
    id: EnumId,
    args: Vec<TypeId>,
    previous: Option<usize>,
    /// Of the type arguments of an enum.
    sizes: Sizes,
    /// See [`Request::growth`].
    growth: usize,
    /// See [`MAX_GROWN`]; for the types down to this one.
    grown: usize,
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
    /// The type as part of a copy's internal name. A shared tuple can grow from a handful of
    /// nodes to billions of characters in one step, before the copy is even recorded. Use the
    /// interned ID for such types. The copy's key and signature still use the full type.
    pub(super) fn type_in_name(&mut self, ty: TypeId) -> String {
        if self.size(ty) > MAX_GROWN {
            format!("type#{}", ty.index())
        } else {
            type_name(&self.out, &self.out.types, ty)
        }
    }

    /// Records that the body being made asks for the new copy `new` of `of` for `args`.
    pub(super) fn requested(&mut self, new: FnId, of: Generic, args: &[TypeId]) {
        if args.is_empty() {
            return;
        }
        let by = self.growth.current;
        let sizes = self.sizes(args);
        let mut first = new;
        let mut growth = 0;
        let mut round = Vec::new();
        let mut at = by;
        let mut repeated = true;
        while let Some(id) = at
            && let Some(earlier) = self.growth.requests.get(id)
        {
            round.push((earlier.of, earlier.sizes));
            // One call may switch to a large fixed type. Even several calls to the same helpers
            // can go through a different impl each time. Count growth only when every definition
            // along the way, including the one being called, has already occurred on this path.
            repeated &= earlier.first != id;
            if earlier.of == of {
                first = earlier.first;
                if !repeated || sizes.sum == args.len() {
                    break;
                }
                if let Some(extra) = self.larger_by(args, &earlier.args) {
                    growth = earlier.growth.saturating_add(extra);
                    break;
                }
            }
            at = earlier.by;
        }
        let request = Request {
            of,
            args: args.into(),
            sizes,
            by,
            first,
            growth,
            grown: 0,
        };
        self.growth.requests.insert(new, request);
        if growth > 0 {
            let grown = &mut self.growth.requests[first].grown;
            *grown = grown.saturating_add(growth);
            if *grown > MAX_GROWN && self.growth.endless.is_empty() {
                self.growth.endless = growing_first(round, sizes);
            }
        }
    }

    /// Whether the type itself or any of its fields or elements has the property. Finding one
    /// ends the whole search, so there is no need to enter a type twice. Keep the path on a
    /// worklist: a chain of lists and tuples between two enum fields can be arbitrarily deep.
    pub(super) fn any_part(
        &mut self,
        f: FnId,
        ty: TypeId,
        found: impl Fn(&Self, TypeId) -> bool,
    ) -> bool {
        if !self.growth.endless.is_empty() {
            return true;
        }
        if !matches!(
            self.out.ty(ty),
            Type::List(_) | Type::Tuple(_) | Type::Enum(..)
        ) {
            return found(self, ty);
        }
        let mut walk = Walk::default();
        let mut todo = vec![Some(ty)];
        while let Some(item) = todo.pop() {
            let Some(ty) = item else {
                walk.leave();
                continue;
            };
            if !walk.seen.insert(ty) {
                continue;
            }
            if found(self, ty) {
                return true;
            }
            match self.out.ty(ty).clone() {
                Type::List(t) => todo.push(Some(t)),
                Type::Tuple(ts) => todo.extend(ts.into_iter().rev().map(Some)),
                // Nothing inside is shown or compared (`EnumDef::external_display`).
                Type::Enum(id, _) if self.out.enums[id].external => {}
                Type::Enum(id, args) => {
                    // Visit the fields in declaration order. Only generic enums can appear on
                    // this path again with other arguments.
                    if !args.is_empty() {
                        todo.push(None);
                    }
                    for v in self.out.enums[id].variants.iter().rev() {
                        for &t in v.tys.iter().rev() {
                            todo.push(Some(self.out.types.subst(t, &args)));
                        }
                    }
                    if !args.is_empty() {
                        self.enter(f, id, args, &mut walk);
                        if !self.growth.endless.is_empty() {
                            return true;
                        }
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn enter(&mut self, trait_fn: FnId, id: EnumId, args: Vec<TypeId>, walk: &mut Walk) {
        let sizes = self.sizes(&args);
        let mut growth = 0;
        let mut grown = walk.path.last().map_or(0, |step| step.grown);
        let previous = walk.last.insert(id, walk.path.len());
        // As for requests, a first change of type can be to a fixed type. Look only at
        // repeated visits to this enum, and only if an argument can have grown.
        let mut at = previous;
        while let Some(i) = at {
            let step = &walk.path[i];
            if step.previous.is_none() || sizes.sum == args.len() {
                break;
            }
            if is_larger(sizes.sum, step.sizes.sum)
                && let Some(extra) = self.larger_by(&args, &step.args)
            {
                growth = step.growth.saturating_add(extra);
                grown = grown.saturating_add(growth);
                if grown > MAX_GROWN && self.growth.endless.is_empty() {
                    let round = walk.path[i..]
                        .iter()
                        .rev()
                        .map(|s| (Generic::Enum { id: s.id, trait_fn }, s.sizes));
                    self.growth.endless = growing_first(round, sizes);
                }
                break;
            }
            at = step.previous;
        }
        walk.path.push(Step {
            id,
            args,
            previous,
            sizes,
            growth,
            grown,
        });
    }

    /// How much larger the arguments have become, if each holds its predecessor. A type moved
    /// from another argument is already present. From (Int, T) to ((T, T), T), for example,
    /// only the tuple is new, however large T is.
    fn larger_by(&self, tys: &[TypeId], earlier: &[TypeId]) -> Option<usize> {
        if !self.all_hold(tys, earlier) {
            return None;
        }
        let mut extra = 0usize;
        for (&ty, &old) in tys.iter().zip(earlier) {
            if ty == old || earlier.contains(&ty) {
                continue;
            }
            let size = self.growth.sizes[&ty];
            if size == usize::MAX {
                return Some(usize::MAX);
            }
            let base = self.growth.sizes[&old];
            let mut added = size - base;
            // The difference can include a larger argument from another position, even
            // several times. Count the new constructors down to the reused arguments, stopping
            // as soon as the difference or the limit settles it.
            if earlier.iter().any(|t| self.growth.sizes[t] > base) {
                let mut todo = vec![ty];
                let mut count = 0;
                while let Some(t) = todo.pop() {
                    if earlier.contains(&t) {
                        continue;
                    }
                    count += 1;
                    if count >= added || count > MAX_GROWN {
                        break;
                    }
                    todo.extend(self.parts(t));
                }
                added = count;
            }
            extra = extra.saturating_add(added);
        }
        Some(extra)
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
            (&Type::Handler(a, _), &Type::Handler(b, _)) => a == b,
            _ => false,
        }
    }

    /// The types that `ty` is made from.
    fn parts(&self, ty: TypeId) -> Vec<TypeId> {
        match self.out.ty(ty) {
            Type::Tuple(ts) | Type::Enum(_, ts) | Type::Handler(_, ts) => ts.clone(),
            Type::List(t) | Type::Array(t) | Type::Cell(t) => vec![*t],
            Type::Fn(f) => f.params.iter().copied().chain([f.ret]).collect(),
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
