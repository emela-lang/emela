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
//! The sets inside a type (`fn() -> Int uses { R }`) are not counted: a set that contains itself is
//! reported separately (`BodyInfer::check_infinite_sets`).

use smol_str::SmolStr;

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
pub(super) struct Growing {
    /// The index in `BodyInfer::instance_sets`.
    set: usize,
    /// An element of the referenced definition's set that gets larger at the reference.
    tag: Tag,
}

impl BodyInfer<'_> {
    /// The limits for the current group, or `None` if no reference makes a type larger. Only the
    /// types are measured, so the solution of the previous round is forgotten first. Of the
    /// constraints, only the first `collected` count, those from before solving: the ones added
    /// since can have elements that grow.
    pub(super) fn growth_limits(
        &mut self,
        collected: usize,
        row_diffs: &[RowDiff],
    ) -> Option<Limits> {
        self.ctx.forget_row_solution();
        let sets = self.instance_sets.clone();
        let mut growth = 0;
        let mut written = 0;
        for arg in sets.iter().flat_map(|set| &set.args) {
            let arg = self.ctx.resolve(arg);
            growth += param_depth(&arg).unwrap_or(0);
            written = written.max(depth(&arg));
        }
        if growth == 0 {
            return None;
        }
        let rows = (self.ctx.first_subsets(collected).iter())
            .flat_map(|c| [c.sub.clone(), c.sup.clone()])
            .chain(row_diffs.iter().map(|d| Row::from_elems(d.minus.clone())))
            .collect::<Vec<_>>();
        for row in rows {
            for e in self.ctx.resolve_row(&row).elems() {
                written = written.max(match e {
                    RowElem::Of(ty) => depth(ty),
                    e => e.effect_tag().map_or(0, tag_depth),
                });
            }
        }
        Some(Limits {
            written,
            depth: written + growth,
        })
    }

    /// The solved E (R) of the definition `set` refers to, with the arguments of the reference
    /// placed, without the elements that `growing` leaves out. `Err` is an element that exceeds
    /// `limits`.
    pub(super) fn place_limited(
        &mut self,
        index: usize,
        limits: &Limits,
        growing: &[Growing],
    ) -> Result<Row, Growing> {
        let set = &self.known_args(index);
        let mut out = Row::empty();
        for e in self.ctx.resolve_row(&set.inferred).elems() {
            let placed = place(set, e);
            if let Some(tag) = e.effect_tag()
                && let Some(deeper) = deeper(tag, &placed)
            {
                let left_out = |g: &Growing| g.set == index && g.tag.def == tag.def;
                if growing.iter().any(left_out) {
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

    /// The reference `index` of `BodyInfer::instance_sets`, with what is known of its arguments in
    /// place of type variables, which hide how deep they are.
    fn known_args(&mut self, index: usize) -> InstanceSet {
        let mut set = self.instance_sets[index].clone();
        for arg in &mut set.args {
            *arg = self.ctx.resolve(arg);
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

fn tag_depth(tag: &Tag) -> usize {
    tag.args.iter().map(depth).max().unwrap_or(0)
}

fn tag_size(tag: &Tag) -> usize {
    let mut n = 0;
    for arg in &tag.args {
        for_each_part(arg, &mut |_| n += 1);
    }
    n
}

/// How many types `ty` has inside one another, not counting the innermost one.
fn depth(ty: &Ty) -> usize {
    let mut max = 0;
    for_each_part(ty, &mut |d| max = max.max(d.at));
    max
}

/// The depth of the deepest type parameter in `ty`.
fn param_depth(ty: &Ty) -> Option<usize> {
    let mut max = None;
    for_each_part(ty, &mut |d| {
        if let Ty::Bound(_) = d.ty {
            max = max.max(Some(d.at));
        }
    });
    max
}

/// A part of a type, inside `at` others.
struct Part<'a> {
    ty: &'a Ty,
    at: usize,
}

/// Calls `f` with `ty` and the types inside it, leaving out those inside its sets.
fn for_each_part(ty: &Ty, f: &mut dyn FnMut(Part<'_>)) {
    fn walk(ty: &Ty, at: usize, f: &mut dyn FnMut(Part<'_>)) {
        f(Part { ty, at });
        let mut inner = |ty: &Ty| walk(ty, at + 1, f);
        match ty {
            Ty::Fn(fun) => {
                fun.params.iter().for_each(&mut inner);
                inner(&fun.ret);
            }
            Ty::Cap(tags, _) => tags.iter().flat_map(|t| &t.args).for_each(inner),
            Ty::Set(..) => {}
            ty => ty.for_each_child(inner),
        }
    }
    walk(ty, 0, f);
}
