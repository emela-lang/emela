//! Solves the inclusion constraints of a group, and places the solved E and R of its definitions at
//! the references between them.
//!
//! The solution can name the referenced definition's type parameters and invisible sets
//! (`Bound(i)`), which mean nothing in the referring definition, so it is placed with the
//! arguments of the reference ([`InstanceSet`](super::InstanceSet)) rather than included as is.
//!
//! # Sets inside the type arguments
//!
//! The type arguments of an element can have sets inside them, which are solved with the others:
//! the `?e` of `Cell[fn() -> () uses { ?e }]`. It belongs to the referenced definition. The
//! referring one would read it in its own terms and could add to it, so the element is placed with
//! what `?e` stands for and not with the variable ([`Nested`]).
//!
//! That is only known once everything is solved, which needs the placed elements. The first
//! solution takes what `?e` stands for by the time an element with it is placed. If it turns out
//! to stand for more, the constraints are solved again from the start, as nothing of that solution
//! may stay:
//!
//! 1. With a name in place of `?e`, an element that no reference replaces. This solution tells
//!    which set is inside which. One that is inside itself has no end, and is reported (E3002).
//! 2. With what the names stand for.
//!
//! Both compare with the same effects of declared sets ([`Choice::First`]), so the second solution
//! has the sets of the first.

use rustc_hash::{FxHashMap, FxHashSet};

use super::errors::Choice;
use super::growth::{Growing, Limits, row_param_depth};
use super::{BodyInfer, RowDiff};
use crate::infer::{InferCtx, Origin, SetKind, inner_row_vars};
use crate::ty::{Row, RowElem, RowVar, substitute_row};

/// What is placed at references for the set variables inside the elements, and which elements are
/// left out.
#[derive(Default)]
pub(super) struct Nested {
    values: FxHashMap<RowVar, Row>,
    /// Set while names take the place of the values.
    names: Option<Names>,
    /// The variables that stand for a set without end. An element with one of them is not placed.
    infinite: FxHashSet<RowVar>,
    /// The references that make the elements of a set larger without end.
    pub(super) growing: Vec<Growing>,
}

/// The names of set variables: that of the i-th of `vars` is `Bound(first + i)`, beyond the set
/// arguments of all references.
struct Names {
    first: u32,
    vars: Vec<RowVar>,
}

impl Names {
    fn add(&mut self, v: RowVar) -> Row {
        self.vars.push(v);
        self.name(self.vars.len() - 1)
    }

    fn name(&self, index: usize) -> Row {
        Row::from_elems([RowElem::Bound(self.first + index as u32)])
    }

    /// `row` with the variables in place of their names.
    fn resolve(&self, row: &Row) -> Row {
        let arguments = (0..self.first).map(|i| Row::from_elems([RowElem::Bound(i)]));
        let vars = self.vars.iter().map(|v| Row::var(*v));
        substitute_row(row, &[], &arguments.chain(vars).collect::<Vec<_>>())
    }
}

impl Nested {
    /// `row`, a solution whose inner set variables are not solved, with what is placed for these.
    fn fill(&mut self, ctx: &mut InferCtx, row: Row) -> Row {
        let inner = inner_row_vars(&row);
        if inner.is_empty() {
            return row;
        }
        for v in inner {
            if !self.values.contains_key(&v) {
                let value = match &mut self.names {
                    Some(names) => names.add(v),
                    None => value(ctx, v).unwrap_or_default(),
                };
                self.values.insert(v, value);
            }
        }
        let mut out = Row::empty();
        for e in each(&row) {
            if matches!(e.elems(), [RowElem::Var(_)]) {
                out.append(e);
            } else if !inner_row_vars(&e).iter().any(|v| self.infinite.contains(v)) {
                out.append(self.known(ctx, |ctx| ctx.resolve_row(&e)));
            }
        }
        out
    }

    /// What `f` returns when the set variables stand for what is placed for them, and the others
    /// for nothing.
    pub(super) fn known<T>(&mut self, ctx: &mut InferCtx, f: impl FnOnce(&mut InferCtx) -> T) -> T {
        ctx.with_row_solution(&mut self.values, f)
    }

    /// Has the set variables contain what was placed for them.
    ///
    /// They can have less than that. An element that several set parameters can take goes into none
    /// if one of them has the same element (`BodyInfer::solve_round`): it can be the same as one
    /// with a value inside, but not as one with a name.
    fn require(&self, ctx: &mut InferCtx) {
        for (&v, value) in &self.values {
            let kind = if ctx.is_effect_var(v) {
                SetKind::Effects
            } else {
                SetKind::Errors
            };
            ctx.add_subset_of(kind, value.clone(), Row::var(v), Origin::Instance);
        }
    }

    /// Whether the set variables stand for what was placed for them, except those without end.
    fn holds(&self, ctx: &mut InferCtx) -> bool {
        let mut placed = (self.values.iter()).filter(|(v, _)| !self.infinite.contains(v));
        placed.all(|(v, old)| value(ctx, *v).is_some_and(|new| same_set(&new, old)))
    }
}

/// What `v` stands for in the current solution, or `None` if it contains itself.
fn value(ctx: &mut InferCtx, v: RowVar) -> Option<Row> {
    ctx.take_cyclic_rows();
    let value = ctx.resolve_row(&Row::var(v));
    ctx.take_cyclic_rows().is_empty().then_some(value)
}

/// The elements of `row`, each as a set.
fn each(row: &Row) -> impl Iterator<Item = Row> {
    row.elems().iter().map(|e| Row::from_elems([e.clone()]))
}

/// The elements of `row` that are the same at every reference.
fn without_params(row: &Row) -> Row {
    let mut out = Row::empty();
    each(row)
        .filter(|e| row_param_depth(e).is_none())
        .for_each(|e| out.append(e));
    out
}

fn same_set(a: &Row, b: &Row) -> bool {
    a.elems().len() == b.elems().len() && a.elems().iter().all(|e| b.contains_exact(e))
}

impl BodyInfer<'_> {
    /// Solves the constraints collected so far, together with those that comparing tags with set
    /// type arguments (`Tasks[E, R]`, spec 11.2) and placing the solved sets of the group's
    /// definitions add. Returns the references that make the elements of a set larger without end,
    /// which are left out.
    pub(super) fn solve_group(&mut self, row_diffs: &[RowDiff]) -> Vec<Growing> {
        self.ctx.start_solving();
        let start = (!self.instance_sets.is_empty()).then(|| self.ctx.clone());
        let mut nested = Nested::default();
        self.solve_rounds(row_diffs, &mut nested, Choice::Wait);
        if let Some(start) = start
            && !nested.holds(&mut self.ctx)
        {
            self.solve_names(row_diffs, &start, &mut nested);
            self.restart_group(&start);
            self.solve_rounds(row_diffs, &mut nested, Choice::First);
            if !nested.holds(&mut self.ctx) {
                nested.require(&mut self.ctx);
                self.solve_rounds(row_diffs, &mut nested, Choice::First);
            }
            debug_assert!(nested.holds(&mut self.ctx));
        }
        nested.growing
    }

    fn restart_group(&mut self, start: &InferCtx) {
        self.ctx = start.clone();
        self.cap_provenance.clear();
    }

    /// Solves with names, and leaves what they stand for in `nested`.
    ///
    /// The arguments of a reference replace the type parameters and invisible sets in what a name
    /// stands for, but not in the name. So the elements with one are placed next to the name, and
    /// the constraints solved until these are the ones that come out.
    fn solve_names(&mut self, row_diffs: &[RowDiff], start: &InferCtx, nested: &mut Nested) {
        let arguments = self.instance_sets.iter().map(|set| set.rows.len() as u32);
        let mut names = Names {
            first: arguments.max().unwrap_or(0),
            vars: Vec::new(),
        };
        nested.values.clear();
        loop {
            self.restart_group(start);
            nested.names = Some(names);
            self.solve_rounds(row_diffs, nested, Choice::First);
            names = nested.names.take().expect("set above");

            let infinite = nested.infinite.len();
            let mut changed = false;
            let mut sets: FxHashMap<RowVar, Row> = FxHashMap::default();
            for (i, &v) in names.vars.iter().enumerate() {
                self.ctx.take_cyclic_rows();
                let set = self.ctx.resolve_row(&Row::var(v));
                // Reported now: without the elements that this leaves out, the constraints may
                // have a solution.
                for w in self.ctx.take_cyclic_rows() {
                    nested.infinite.insert(v);
                    let set = self.ctx.resolve_row(&Row::var(w));
                    self.infinite_sets.push((w, names.resolve(&set)));
                }
                let mut placed = names.name(i);
                each(&set)
                    .filter(|e| row_param_depth(&names.resolve(e)).is_some())
                    .for_each(|e| placed.append(e));
                changed |= !same_set(&placed, &nested.values[&v]);
                nested.values.insert(v, placed);
                sets.insert(v, names.resolve(&set));
            }
            for (v, set) in self.replace_variables(&names.vars, &mut sets) {
                nested.infinite.insert(v);
                self.infinite_sets.push((v, set));
            }
            if nested.infinite.len() == infinite && !changed {
                nested.values = sets;
                return;
            }
        }
    }

    /// Replaces the variables inside `sets`, the set of each of `vars`, with what they stand for.
    /// Returns the sets that are inside themselves.
    ///
    /// What was placed next to the name of a variable, the elements with a type parameter or an
    /// invisible set, is there already.
    fn replace_variables(
        &mut self,
        vars: &[RowVar],
        sets: &mut FxHashMap<RowVar, Row>,
    ) -> Vec<(RowVar, Row)> {
        // Those that are not inside an element: the set contains all of the other one.
        loop {
            let mut changed = false;
            for &v in vars {
                let mut set = sets[&v].clone();
                for w in sets[&v].vars().filter(|w| *w != v) {
                    set.extend(&without_params(&sets[&w]));
                }
                changed |= set.elems().len() > sets[&v].elems().len();
                sets.insert(v, set);
            }
            if !changed {
                break;
            }
        }
        for set in sets.values_mut() {
            let elems = set.elems().iter();
            *set = Row::from_elems(elems.filter(|e| !matches!(e, RowElem::Var(_))).cloned());
        }

        let inside = sets.iter().map(|(v, set)| (*v, without_params(set)));
        let mut inside: FxHashMap<RowVar, Row> = inside.collect();
        let mut found = Vec::new();
        for &v in vars {
            // The variable itself stays, to see whether it is inside.
            let own = inside.insert(v, Row::var(v)).expect("has all of them");
            let set = (self.ctx).with_row_solution(&mut inside, |ctx| ctx.resolve_row(&sets[&v]));
            inside.insert(v, own);
            if inner_row_vars(&set).contains(&v) {
                found.push((v, set.clone()));
            }
            sets.insert(v, set);
        }
        self.ctx.take_cyclic_rows();
        found
    }

    /// Solves until no new constraint appears, with what `nested` places for the sets inside the
    /// elements. A constraint already recorded is not added again, so the rounds end.
    ///
    /// With [`Choice::Wait`], what waits is chosen then, and the rounds go on with what that adds.
    fn solve_rounds(&mut self, row_diffs: &[RowDiff], nested: &mut Nested, choice: Choice) {
        let collected = self.ctx.subset_count();
        let mut now = choice;
        loop {
            let count = self.ctx.subset_count();
            let limits = self.growth_limits(collected, row_diffs, nested);
            let waits = self.solve_round(row_diffs, now);
            now = choice;
            match self.place_instance_sets(limits.as_ref(), nested) {
                Ok(placed) => {
                    if !placed && self.ctx.subset_count() == count {
                        if !waits {
                            return;
                        }
                        now = Choice::Closest;
                    }
                }
                // This round may have determined a type variable, which the limits did not count.
                Err(_) if self.growth_limits(collected, row_diffs, nested) != limits => {}
                // Start again without what grows, so that its larger and larger elements are not
                // reported wherever the set goes.
                Err(found) => {
                    nested.growing.push(found);
                    self.ctx.restart_solving(collected);
                }
            }
        }
    }

    /// Adds, for each reference from another definition of the group to a definition whose E or
    /// R is inferred, that the solved E (R) with the reference's type and set arguments placed is
    /// contained in the E (R) of the reference's type (`InstanceSet`). Returns whether this adds
    /// anything to what the earlier rounds placed.
    ///
    /// Each round's solution only grows. It has an end unless a reference makes the type arguments
    /// of an element larger each time, which `limits` finds (`body/growth.rs`): that is the `Err`,
    /// and is left out once it is in `nested.growing`.
    fn place_instance_sets(
        &mut self,
        limits: Option<&Limits>,
        nested: &mut Nested,
    ) -> Result<bool, Growing> {
        let mut added = false;
        for (index, set) in self.instance_sets.clone().into_iter().enumerate() {
            let solved = self.ctx.open_row(&set.inferred);
            let solved = nested.fill(&mut self.ctx, solved);
            let placed = match limits {
                Some(limits) => self.place_limited(index, &solved, limits, nested)?,
                None => substitute_row(&solved, &set.args, &set.rows),
            };
            added |= self.ctx.place_in(set.kind, placed, set.instance);
        }
        Ok(added)
    }
}
