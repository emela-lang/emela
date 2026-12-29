//! Which of the trait functions called without an impl can be called when the program runs
//! ([`Monomorphized::missing_impls`]).
//!
//! `Never` satisfies every trait without an impl (`emela_types::Traits::satisfies`), so a generic
//! function copied for it can call a trait function that has none. That is no error where no value
//! arrives: `List.map([], f)` makes a copy of `f` that takes a `Never`, which nothing calls. The
//! copies are made all the same, and the ones that can be called are found here, on the finished
//! module and only if an impl is missing, so that it costs nothing otherwise.
//!
//! The walk follows calls and function values from the roots. It leaves out what needs a value of a
//! type that has none ([`Values`]): the body of a function or lambda that takes one, a match arm
//! whose pattern has one in it, and what is evaluated after an expression that would give one.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::ir::typing::Typer;
use crate::ir::*;

/// A copy of a trait function for a type without an impl. Its body panics.
pub(super) struct Missing {
    pub f: FnId,
    /// The trait function, as `Show.show`, and the name of the type.
    pub call: (String, String),
}

/// The calls of `missing` that the functions `roots` of `m` can reach.
pub(super) fn reached(m: &Module, roots: &[FnId], missing: Vec<Missing>) -> Vec<(String, String)> {
    let mut walk = Walk {
        m,
        typer: Typer::new(m),
        values: Values::default(),
        seen: FxHashSet::default(),
        work: Vec::new(),
        called: FxHashSet::default(),
    };
    for &f in roots {
        walk.reach(f);
    }
    for display in m.error_display.values() {
        if let ErrorDisplay::Impl(f) = *display {
            walk.reach(f);
        }
    }
    while let Some(f) = walk.work.pop() {
        let function = &m.functions[f];
        if walk.arrive(&function.params) {
            walk.called.insert(f);
            walk.ends(&function.body);
        }
    }
    let mut calls = Vec::new();
    for Missing { f, call } in missing {
        if walk.called.contains(&f) && !calls.contains(&call) {
            calls.push(call);
        }
    }
    calls
}

struct Walk<'a> {
    m: &'a Module,
    typer: Typer<'a>,
    values: Values,
    /// The functions found so far, and those whose bodies are still to be walked.
    seen: FxHashSet<FnId>,
    work: Vec<FnId>,
    /// The functions found whose arguments can arrive.
    called: FxHashSet<FnId>,
}

impl<'a> Walk<'a> {
    fn reach(&mut self, f: FnId) {
        if self.seen.insert(f) {
            self.work.push(f);
        }
    }

    fn has_value(&mut self, ty: TypeId) -> bool {
        self.values.has(self.m, self.typer.types(), ty)
    }

    /// Whether there are values for all of `params`.
    fn arrive(&mut self, params: &[Local]) -> bool {
        (params.iter()).all(|&p| self.has_value(self.m.locals[p].ty))
    }

    /// Finds the functions that evaluating `e` can call or refer to. Returns whether it can end
    /// with a value; what comes after `e` is reached only then.
    fn ends(&mut self, e: &'a Expr) -> bool {
        match e {
            Expr::Let { .. } => {
                // In a loop, so long chains do not deepen the stack.
                let mut e = e;
                while let Expr::Let { value, body, .. } = e {
                    if !self.ends(value) {
                        return false;
                    }
                    e = body;
                }
                self.ends(e)
            }
            Expr::Fn { f, .. } => {
                self.reach(*f);
                true
            }
            Expr::Lambda { params, body, .. } => {
                if self.arrive(params) {
                    self.ends(body);
                }
                true
            }
            Expr::If { cond, then, else_ } => {
                self.ends(cond) && (self.ends(then) | self.ends(else_))
            }
            Expr::Binary {
                op: BinOp::And | BinOp::Or,
                lhs,
                rhs,
                ..
            } => {
                let ends = self.ends(lhs);
                if ends {
                    self.ends(rhs);
                }
                ends
            }
            Expr::Match { scrutinee, arms } => {
                if !self.ends(scrutinee) {
                    return false;
                }
                let ty = self.typer.type_of(scrutinee);
                let mut ends = false;
                for arm in arms {
                    if self.matches(&arm.pat, ty) {
                        ends |= self.arm(arm);
                    }
                }
                ends
            }
            Expr::Escape { body, arms } => {
                let mut ends = self.ends(body);
                for arm in arms {
                    ends |= self.arm(arm);
                }
                ends
            }
            Expr::With { binds, body } => {
                for bind in binds {
                    if !self.ends(&bind.value) {
                        return false;
                    }
                    if let Some(release) = &bind.release {
                        self.ends(&release.body);
                    }
                }
                self.ends(body)
            }
            // The others evaluate all their parts first.
            _ => {
                let mut ends = true;
                e.for_each_child(&mut |part| ends = ends && self.ends(part));
                if !ends {
                    return false;
                }
                if let Expr::Call {
                    callee: Callee::Direct { f, .. },
                    ..
                } = e
                {
                    self.reach(*f);
                }
                let ty = self.typer.type_of(e);
                self.has_value(ty)
            }
        }
    }

    fn arm(&mut self, arm: &'a Arm) -> bool {
        (arm.guard.as_ref()).is_none_or(|guard| self.ends(guard)) && self.ends(&arm.body)
    }

    /// Whether some value of the type `ty` could match `p`, as far as the types tell.
    fn matches(&mut self, p: &Pat, ty: TypeId) -> bool {
        let parts: Vec<(&Pat, TypeId)> = match (p, self.typer.ty(ty).clone()) {
            (Pat::Ctor { ctor, fields }, Type::Enum(_, args)) => {
                let tys = self.typer.subst_all(&self.m.variant(*ctor).tys, &args);
                fields.iter().zip(tys).collect()
            }
            (Pat::Tuple(ps), Type::Tuple(tys)) => ps.iter().zip(tys).collect(),
            (Pat::List { elems, .. }, Type::List(elem)) => {
                elems.iter().map(|p| (p, elem)).collect()
            }
            _ => Vec::new(),
        };
        (parts.into_iter()).all(|(p, ty)| self.has_value(ty) && self.matches(p, ty))
    }
}

/// A data type, with whether each of its type arguments has values. Nothing else about the arguments
/// decides whether the type has values, so there are few shapes even of a type that holds itself
/// with ever larger arguments (`enum Tree[A] { Branch(Tree[List[A]]) … }`).
type Shape = (EnumId, Vec<bool>);

/// Which types have values: all but `Never`, and the tuples and data types that take a value of
/// such a type to make.
#[derive(Default)]
struct Values {
    /// The shapes whose answer is known.
    known: FxHashMap<Shape, bool>,
    /// The shapes looked at in this round.
    round: FxHashSet<Shape>,
}

impl Values {
    /// Whether the type `ty` of `types`, which extends the table of `m`, has values.
    fn has(&mut self, m: &Module, types: &TypeTable, ty: TypeId) -> bool {
        // A value is made in finitely many steps, so a type inside itself counts as one without
        // values until a value is found. Finding one can change the answers given before it, which
        // takes another round.
        loop {
            let found = self.known.len();
            let has = self.look(m, types, ty, &[]);
            let round = std::mem::take(&mut self.round);
            if has {
                return true;
            }
            if self.known.len() == found {
                self.known.extend(round.into_iter().map(|s| (s, false)));
                return false;
            }
        }
    }

    /// The answer of this round for `ty`, whose type parameters are those of a data type with
    /// values for `params`.
    fn look(&mut self, m: &Module, types: &TypeTable, ty: TypeId, params: &[bool]) -> bool {
        match &types[ty] {
            Type::Never => false,
            Type::Param(i) => params.get(*i).copied().unwrap_or(true),
            Type::Tuple(tys) => tys.iter().all(|&t| self.look(m, types, t, params)),
            Type::Enum(id, args) => {
                let args: Vec<bool> = (args.iter())
                    .map(|&t| self.look(m, types, t, params))
                    .collect();
                let shape = (*id, args);
                if let Some(&has) = self.known.get(&shape) {
                    return has;
                }
                if !self.round.insert(shape.clone()) {
                    return false;
                }
                let def = &m.enums[*id];
                let has = def.external
                    || (def.variants.iter())
                        .any(|v| v.tys.iter().all(|&t| self.look(m, types, t, &shape.1)));
                if has {
                    self.known.insert(shape, true);
                }
                has
            }
            _ => true,
        }
    }
}
