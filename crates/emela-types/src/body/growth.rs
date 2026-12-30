//! Finds the references that make the inferred sets of a group grow without end.
//!
//! The inferred E and R of a definition are placed at each reference from another definition of
//! its group with the type arguments of the reference ([`InstanceSet`]). When definitions refer to
//! each other with larger and larger type arguments (`f[A]` calls `g[A]`, which calls
//! `f[List[A]]`), an element that names a type parameter (`State[A]`) comes back larger
//! (`State[List[A]]`, `State[List[List[A]]]`, ...), and the least solution is infinite. There is no
//! polymorphic recursion within a group (`[type.inference]`), so this is a mismatch of the sets,
//! reported at the reference that makes the element larger.
//!
//! # When an element grows without end
//!
//! Only the type parameters of an element are replaced, so an element that grows without end has
//! one that gets deeper and deeper. Placing type arguments makes it deeper only where a type
//! parameter is inside an argument (`List[A]`, not `A`), by the depth of the parameter there. A
//! parameter that gets deeper than the deepest type written in the constraints and the arguments,
//! plus these depths over all arguments of all references, went through one argument twice and was
//! deeper the second time. It then goes through it again and again: every type that a `with` or an
//! `escape` removes is one of those written, so nothing removes the element any more. A solution
//! that is finite stays within the limit ([`Limits::depth`]), also when type arguments are swapped
//! or dropped on the way. An argument without a type parameter (`List[Int]`) can make the element
//! deeper than that, once.
//!
//! An argument that names a parameter twice (`(A, A)`) doubles the size with each step, so that the
//! limit on the depth may be out of reach. An element with a parameter deeper than the types written
//! and [`MAX_SIZE`] parts counts as growing too. This is an approximation: such a solution could be
//! finite.
//!
//! The elements of the sets inside a type (`fn() -> Int uses { State[A] }`) count as parts of it,
//! with what the set variables among them stand for ([`Nested`]).

use smol_str::SmolStr;

use super::nested::Nested;
use super::{BodyInfer, InstanceSet, RowDiff};
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::infer::SetKind;
use crate::ty::{Row, RowElem, Tag, Ty, substitute_row};

/// The number of parts of an element's type arguments from which it counts as growing, if a type
/// parameter in them is deeper than the types written.
const MAX_SIZE: usize = 1 << 14;

/// How deep a type parameter in the type arguments of an element of the solution can be.
#[derive(PartialEq, Eq)]
pub(super) struct Limits {
    /// The deepest type written in the constraints and the arguments of the references.
    written: usize,
    /// The deepest type parameter in a finite solution.
    depth: usize,
}

/// A reference that makes the elements of one effect or error larger without end.
#[derive(Clone)]
pub(super) struct Growing {
    /// The index in `BodyInfer::instance_sets`.
    set: usize,
    /// An element of the referenced definition's set that gets larger at the reference.
    tag: Tag,
}

impl BodyInfer<'_> {
    /// The limits for the current group, or `None` if no reference makes a type larger. The solution
    /// of the previous round does not count, other than in `nested`: it can have elements that
    /// grow. Of the constraints, only the first `collected` count, those from before solving, for
    /// the same reason.
    pub(super) fn growth_limits(
        &mut self,
        collected: usize,
        row_diffs: &[RowDiff],
        nested: &mut Nested,
    ) -> Option<Limits> {
        let sets = &self.instance_sets;
        nested.known(&mut self.ctx, |ctx| {
            let mut growth = 0;
            let mut written = 0;
            for set in sets {
                for arg in &set.args {
                    let arg = ctx.resolve(arg);
                    growth += param_depth(&arg).unwrap_or(0);
                    written = written.max(depth(&arg));
                }
                for row in &set.rows {
                    let row = ctx.resolve_row(row);
                    growth += row_param_depth(&row).unwrap_or(0);
                    written = written.max(row_depth(&row));
                }
            }
            if growth == 0 {
                return None;
            }
            let rows = (ctx.first_subsets(collected).iter())
                .flat_map(|c| [c.sub.clone(), c.sup.clone()])
                .chain(row_diffs.iter().map(|d| Row::from_elems(d.minus.clone())))
                .collect::<Vec<_>>();
            for row in rows {
                written = written.max(row_depth(&ctx.resolve_row(&row)));
            }
            Some(Limits {
                written,
                depth: written + growth,
            })
        })
    }

    /// `solved`, the solved E (R) of the definition that the reference `index` of
    /// `BodyInfer::instance_sets` refers to, with the arguments of the reference placed, without
    /// the elements that `nested.growing` leaves out. `Err` is an element that exceeds `limits`.
    pub(super) fn place_limited(
        &mut self,
        index: usize,
        solved: &Row,
        limits: &Limits,
        nested: &mut Nested,
    ) -> Result<Row, Growing> {
        let set = &self.instance_sets[index];
        let mut out = Row::empty();
        for e in solved.elems() {
            let placed = place(set, e);
            // Variables of the arguments hide how deep they are.
            let known = nested.known(&mut self.ctx, |ctx| ctx.resolve_row(&placed));
            if let Some(tag) = e.effect_tag()
                && let Some(deeper) = deeper(tag, &known)
            {
                let left_out = |g: &Growing| g.set == index && g.tag.def == tag.def;
                if nested.growing.iter().any(left_out) {
                    continue;
                }
                let depth = tag_param_depth(deeper).unwrap_or(0);
                if depth > limits.depth || (depth > limits.written && tag_size(deeper) > MAX_SIZE) {
                    return Err(Growing {
                        set: index,
                        tag: tag.clone(),
                    });
                }
            }
            out.append(placed);
        }
        Ok(out)
    }

    /// The reference `index` of `BodyInfer::instance_sets`, with what its arguments turned out to
    /// be.
    fn known_args(&mut self, index: usize) -> InstanceSet {
        let mut set = self.instance_sets[index].clone();
        for arg in &mut set.args {
            *arg = self.ctx.resolve(arg);
        }
        for row in &mut set.rows {
            *row = self.ctx.resolve_row(row);
        }
        set
    }

    /// Reports each of `growing` with its smallest element: what the referenced definition has,
    /// and what the reference makes of it.
    pub(super) fn report_growing(&mut self, growing: &[Growing]) {
        let mut found: Vec<(usize, Tag)> = Vec::new();
        for g in growing {
            let set = self.known_args(g.set);
            let solved = self.ctx.resolve_row(&set.inferred);
            let smallest = (solved.elems().iter())
                .filter_map(RowElem::effect_tag)
                .filter(|t| t.def == g.tag.def)
                .filter(|t| deeper(t, &place(&set, &RowElem::Tag((*t).clone()))).is_some())
                .min_by_key(|t| tag_size(t));
            // Without one, only elements that another reference makes larger get here.
            if let Some(tag) = smallest {
                found.push((g.set, tag.clone()));
            }
        }
        if found.is_empty() {
            found.extend(growing.first().map(|g| (g.set, g.tag.clone())));
        }
        for (index, tag) in found {
            let set = self.known_args(index);
            let placed = place(&set, &RowElem::Tag(tag.clone()));
            let declared = self.def_params(set.of);
            let referring = set.by.map(|d| self.def_params(d)).unwrap_or_default();
            let cons = &self.ty_table.cons;
            let show = |row: &Row, params: &[_]| {
                SmolStr::new(match set.kind {
                    SetKind::Errors => row.display_with(cons, params).to_string(),
                    SetKind::Effects | SetKind::Caps => row.display_uses(cons, params).to_string(),
                })
            };
            let expected = show(&Row::of_tag(tag), &declared);
            let found = show(&placed, &referring);
            self.diags.push(Diagnostic {
                span: Some(set.span),
                kind: match set.kind {
                    SetKind::Errors => DiagnosticKind::ErrorSetMismatch { expected, found },
                    SetKind::Effects | SetKind::Caps => DiagnosticKind::EffectSetMismatch {
                        expected,
                        found,
                        widened: false,
                        external: None,
                    },
                },
            });
        }
    }
}

/// `e` with the arguments of the reference placed.
fn place(set: &InstanceSet, e: &RowElem) -> Row {
    substitute_row(&Row::from_elems([e.clone()]), &set.args, &set.rows)
}

/// The element that `placed` made of `tag`, if a type parameter is deeper in its type arguments.
fn deeper<'a>(tag: &Tag, placed: &'a Row) -> Option<&'a Tag> {
    let depth = tag_param_depth(tag);
    (placed.elems().iter())
        .filter_map(RowElem::effect_tag)
        .find(|t| t.def == tag.def && tag_param_depth(t) > depth)
}

/// The depth of the deepest type parameter in the type arguments of `tag`.
fn tag_param_depth(tag: &Tag) -> Option<usize> {
    tag.args.iter().filter_map(param_depth).max()
}

fn tag_size(tag: &Tag) -> usize {
    let mut n = 0;
    for arg in &tag.args {
        for_each_part(arg, 0, &mut |_| n += 1);
    }
    n
}

/// How many types and sets `ty` has inside one another, not counting the innermost one.
fn depth(ty: &Ty) -> usize {
    deepest(|f| for_each_part(ty, 0, f), |_| true).unwrap_or(0)
}

/// [`depth`] of the deepest element of `row`.
pub(super) fn row_depth(row: &Row) -> usize {
    deepest(|f| for_each_row_part(row, 0, f), |_| true).unwrap_or(0)
}

/// The depth of the deepest type parameter in `ty`.
fn param_depth(ty: &Ty) -> Option<usize> {
    deepest(|f| for_each_part(ty, 0, f), |part| part.param)
}

/// The depth of the deepest type parameter in the elements of `row`.
pub(super) fn row_param_depth(row: &Row) -> Option<usize> {
    deepest(|f| for_each_row_part(row, 0, f), |part| part.param)
}

fn deepest(
    parts: impl FnOnce(&mut dyn FnMut(Part)),
    counts: impl Fn(&Part) -> bool,
) -> Option<usize> {
    let mut max = None;
    parts(&mut |part| {
        if counts(&part) {
            max = max.max(Some(part.at));
        }
    });
    max
}

/// A type or an element of a set, inside `at` others.
struct Part {
    at: usize,
    /// Whether it is a type parameter or a set of one.
    param: bool,
}

/// Calls `f` with `ty`, which is inside `at` others, and the parts inside it.
fn for_each_part(ty: &Ty, at: usize, f: &mut dyn FnMut(Part)) {
    let param = matches!(ty, Ty::Bound(_));
    f(Part { at, param });
    match ty {
        Ty::Fn(fun) => {
            for ty in fun.params.iter().chain([&fun.ret]) {
                for_each_part(ty, at + 1, f);
            }
            for_each_row_part(&fun.fails, at + 1, f);
            for_each_row_part(&fun.uses, at + 1, f);
        }
        Ty::Set(_, row) => for_each_row_part(row, at + 1, f),
        Ty::Cap(tags, _) => {
            for ty in tags.iter().flat_map(|t| &t.args) {
                for_each_part(ty, at + 1, f);
            }
        }
        ty => ty.for_each_child(|ty| for_each_part(ty, at + 1, f)),
    }
}

/// [`for_each_part`] of the elements of `row`. The set arguments of the effect of a capability are
/// left out, as they are not solved (`InferCtx::resolve_row`).
fn for_each_row_part(row: &Row, at: usize, f: &mut dyn FnMut(Part)) {
    for e in row.elems() {
        match e {
            RowElem::Of(ty) => for_each_part(ty, at, f),
            RowElem::Tag(t) => t.args.iter().for_each(|ty| for_each_part(ty, at, f)),
            RowElem::Bound(_) => f(Part { at, param: true }),
            RowElem::Cap(_) | RowElem::Var(_) => {}
        }
    }
}
