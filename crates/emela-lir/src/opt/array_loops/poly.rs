//! What [`array_loops`](super) knows about a number or a condition inside a loop: an `Int` as a
//! polynomial over values that stay the same while the loop runs and the loop's counter, and a
//! `Bool` as comparisons of such polynomials.

use std::collections::BTreeMap;

use crate::ir::VarId;

/// The array that a variable of the loop's body holds, up to the contents of its elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum ArrayId {
    /// The array of a variable that stays the same while the loop runs.
    Fixed(VarId),
    /// The array that the loop hands from turn to turn in this one of its variables. A turn passes
    /// on the array it got, with elements replaced, so its size never changes.
    Carried(usize),
    /// An immutable `Bytes` value that stays the same while the loop runs.
    Bytes(VarId),
}

/// A factor of a term.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Atom {
    /// The counter of the loop.
    Counter,
    /// An `Int` variable that stays the same while the loop runs.
    Var(VarId),
    /// `Array.size` of the array.
    Size(ArrayId),
    /// What this one of the loop's variables holds in the first turn of the new loop.
    Start(usize),
}

/// The most factors of a term, and the most terms: enough for a position in an array of three
/// dimensions.
const MAX_FACTORS: usize = 3;
const MAX_TERMS: usize = 12;

/// An `Int` as a polynomial with coefficients modulo 2^32.
///
/// `+`, `-` and `*` of Int wrap (spec 16.1), so an expression made of them has the same 32 bits as
/// its polynomial evaluated in any order: two expressions with the same normal form are equal for
/// every value of their variables, overflow included. Nothing else follows from the normal form;
/// in particular an order between two values needs their exact values, which
/// [`Plan`](super::plan::Plan) proves apart.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct Poly {
    /// Each term's factors, sorted, with its coefficient, which is not 0. The term without factors
    /// is the constant.
    terms: BTreeMap<Vec<Atom>, i32>,
}

impl Poly {
    pub(super) fn constant(n: i32) -> Self {
        Self::term(Vec::new(), n)
    }

    pub(super) fn atom(a: Atom) -> Self {
        Self::term(vec![a], 1)
    }

    fn term(factors: Vec<Atom>, coefficient: i32) -> Self {
        let mut p = Self::default();
        p.add_term(factors, coefficient);
        p
    }

    fn add_term(&mut self, factors: Vec<Atom>, coefficient: i32) {
        let c = self
            .terms
            .get(&factors)
            .copied()
            .unwrap_or(0)
            .wrapping_add(coefficient);
        if c == 0 {
            self.terms.remove(&factors);
        } else {
            self.terms.insert(factors, c);
        }
    }

    /// `self + other * scale`.
    pub(super) fn plus(&self, other: &Self, scale: i32) -> Self {
        let mut out = self.clone();
        for (factors, c) in &other.terms {
            out.add_term(factors.clone(), c.wrapping_mul(scale));
        }
        out
    }

    /// The product, or `None` if it is larger than the pass looks at.
    pub(super) fn times(&self, other: &Self) -> Option<Self> {
        let mut out = Self::default();
        for (a, x) in &self.terms {
            for (b, y) in &other.terms {
                let mut factors = [a.as_slice(), b.as_slice()].concat();
                factors.sort_unstable();
                out.add_term(factors, x.wrapping_mul(*y));
            }
        }
        out.fits().then_some(out)
    }

    /// Whether the polynomial is small enough to look at.
    pub(super) fn fits(&self) -> bool {
        self.terms.len() <= MAX_TERMS && self.terms.keys().all(|t| t.len() <= MAX_FACTORS)
    }

    /// The value, if it is a constant.
    pub(super) fn as_constant(&self) -> Option<i32> {
        match self.terms.len() {
            0 => Some(0),
            1 => self.terms.get(&Vec::new()).copied(),
            _ => None,
        }
    }

    /// The array, if the polynomial is the size of one.
    pub(super) fn as_size(&self) -> Option<ArrayId> {
        let mut terms = self.terms.iter();
        match (terms.next(), terms.next()) {
            (Some((factors, 1)), None) => match factors.as_slice() {
                [Atom::Size(a)] => Some(*a),
                _ => None,
            },
            _ => None,
        }
    }

    /// The polynomial without its constant term, and that term.
    pub(super) fn split_constant(&self) -> (Self, i32) {
        let mut rest = self.clone();
        let c = rest.terms.remove(&Vec::new()).unwrap_or(0);
        (rest, c)
    }

    /// `(a, b)` with `self = a * counter + b`, neither mentioning the counter. `None` if the
    /// counter is multiplied by itself.
    pub(super) fn split_counter(&self) -> Option<(Self, Self)> {
        let (mut slope, mut rest) = (Self::default(), Self::default());
        for (factors, c) in &self.terms {
            let others: Vec<Atom> = factors
                .iter()
                .copied()
                .filter(|a| *a != Atom::Counter)
                .collect();
            match factors.len() - others.len() {
                0 => rest.add_term(others, *c),
                1 => slope.add_term(others, *c),
                _ => return None,
            }
        }
        Some((slope, rest))
    }

    pub(super) fn has_counter(&self) -> bool {
        self.atoms().any(|a| a == Atom::Counter)
    }

    pub(super) fn atoms(&self) -> impl Iterator<Item = Atom> + '_ {
        self.terms.keys().flatten().copied()
    }

    /// The terms: their factors and coefficients.
    pub(super) fn terms(&self) -> impl Iterator<Item = (&[Atom], i32)> {
        self.terms
            .iter()
            .map(|(factors, c)| (factors.as_slice(), *c))
    }
}

/// A `Bool` as comparisons of `Int`s. There is no negation: [`Cond::not`] pushes it down to the
/// comparisons.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Cond {
    Known(bool),
    Lt(Poly, Poly),
    Le(Poly, Poly),
    Eq(Poly, Poly),
    Ne(Poly, Poly),
    /// Every one holds.
    And(Vec<Cond>),
    /// At least one holds.
    Or(Vec<Cond>),
    /// A condition the pass does not look into. `fixed` says that it stays the same while the loop
    /// runs.
    Other {
        fixed: bool,
    },
}

impl Cond {
    /// `a < b`, with `-1 < b` written as `0 <= b`, the form in which a bounds test has its lower
    /// bound.
    pub(super) fn lt(a: Poly, b: Poly) -> Self {
        match (a.as_constant(), b.as_constant()) {
            (Some(x), Some(y)) => Cond::Known(x < y),
            _ if a == b => Cond::Known(false),
            (Some(x), None) if x < i32::MAX => Cond::Le(Poly::constant(x + 1), b),
            _ => Cond::Lt(a, b),
        }
    }

    pub(super) fn le(a: Poly, b: Poly) -> Self {
        match (a.as_constant(), b.as_constant()) {
            (Some(x), Some(y)) => Cond::Known(x <= y),
            _ if a == b => Cond::Known(true),
            _ => Cond::Le(a, b),
        }
    }

    pub(super) fn eq(a: Poly, b: Poly) -> Self {
        // The difference is 0 for every value of the variables, or a constant other than 0.
        match a.plus(&b, -1).as_constant() {
            Some(d) => Cond::Known(d == 0),
            None => Cond::Eq(a, b),
        }
    }

    pub(super) fn not(self) -> Self {
        match self {
            Cond::Known(b) => Cond::Known(!b),
            Cond::Lt(a, b) => Cond::le(b, a),
            Cond::Le(a, b) => Cond::lt(b, a),
            Cond::Eq(a, b) => Cond::Ne(a, b),
            Cond::Ne(a, b) => Cond::Eq(a, b),
            Cond::And(cs) => Cond::Or(cs.into_iter().map(Cond::not).collect()),
            Cond::Or(cs) => Cond::And(cs.into_iter().map(Cond::not).collect()),
            Cond::Other { fixed } => Cond::Other { fixed },
        }
    }

    pub(super) fn and(self, other: Self) -> Self {
        match (self, other) {
            (Cond::Known(true), c) | (c, Cond::Known(true)) => c,
            (Cond::Known(false), _) | (_, Cond::Known(false)) => Cond::Known(false),
            (Cond::And(mut a), Cond::And(b)) => {
                a.extend(b);
                Cond::And(a)
            }
            (Cond::And(mut a), c) => {
                a.push(c);
                Cond::And(a)
            }
            (c, Cond::And(mut b)) => {
                b.insert(0, c);
                Cond::And(b)
            }
            (a, b) => Cond::And(vec![a, b]),
        }
    }

    pub(super) fn or(self, other: Self) -> Self {
        self.not().and(other.not()).not()
    }

    /// Whether the condition has the same value in every turn.
    pub(super) fn is_fixed(&self) -> bool {
        match self {
            Cond::Known(_) => true,
            Cond::Lt(a, b) | Cond::Le(a, b) | Cond::Eq(a, b) | Cond::Ne(a, b) => {
                !a.has_counter() && !b.has_counter()
            }
            Cond::And(cs) | Cond::Or(cs) => cs.iter().all(Cond::is_fixed),
            Cond::Other { fixed } => *fixed,
        }
    }

    /// The conditions that hold when this one does, each on its own.
    pub(super) fn conjuncts(self) -> Vec<Self> {
        match self {
            Cond::And(cs) => cs.into_iter().flat_map(Cond::conjuncts).collect(),
            c => vec![c],
        }
    }

    /// Whether `other` holds whenever this comparison does. Only what follows without knowing the
    /// size of the numbers.
    pub(super) fn implies(&self, other: &Self) -> bool {
        match (self, other) {
            (Cond::Other { .. }, _) | (_, Cond::Other { .. }) => false,
            (a, b) if a == b => true,
            (Cond::Lt(a, b), Cond::Le(c, d)) => a == c && b == d,
            (Cond::Lt(a, b), Cond::Ne(c, d)) => (a == c && b == d) || (a == d && b == c),
            (Cond::Eq(a, b), Cond::Eq(c, d) | Cond::Le(c, d)) => {
                (a == c && b == d) || (a == d && b == c)
            }
            (Cond::Ne(a, b), Cond::Ne(c, d)) => a == d && b == c,
            // A smaller constant bound is weaker.
            (Cond::Le(a, b), Cond::Le(c, d)) => {
                b == d && matches!((a.as_constant(), c.as_constant()), (Some(x), Some(y)) if y <= x)
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::VarData;
    use crate::repr::Repr;
    use emela_core::TypeId;
    use la_arena::Arena;

    fn vars(n: usize) -> Vec<VarId> {
        let mut arena: Arena<VarData> = Arena::new();
        (0..n)
            .map(|i| {
                arena.alloc(VarData {
                    hint: format!("v{i}"),
                    repr: Repr::I32,
                    ty: TypeId::INT,
                })
            })
            .collect()
    }

    fn var(v: VarId) -> Poly {
        Poly::atom(Atom::Var(v))
    }

    #[test]
    fn a_position_has_one_normal_form() {
        let v = vars(2);
        let (i, n) = (var(v[0]), var(v[1]));
        let j = Poly::atom(Atom::Counter);
        // (i + 1) * n + j - n and j + i * n
        let a = i
            .plus(&Poly::constant(1), 1)
            .times(&n)
            .unwrap()
            .plus(&j, 1)
            .plus(&n, -1);
        let b = j.plus(&i.times(&n).unwrap(), 1);
        assert_eq!(a, b);
        assert_eq!(
            a.split_counter(),
            Some((Poly::constant(1), i.times(&n).unwrap()))
        );
    }

    #[test]
    fn a_coefficient_wraps() {
        let x = var(vars(1)[0]);
        let half = x.times(&Poly::constant(1 << 31)).unwrap();
        assert_eq!(half.plus(&half, 1), Poly::constant(0));
    }

    #[test]
    fn the_counter_squared_has_no_slope() {
        let j = Poly::atom(Atom::Counter);
        assert_eq!(j.times(&j).unwrap().split_counter(), None);
    }

    #[test]
    fn a_large_product_is_given_up() {
        let v = vars(4);
        let p = var(v[0]).times(&var(v[1])).unwrap();
        let q = var(v[2]).times(&var(v[3])).unwrap();
        assert_eq!(p.times(&q), None);
    }

    #[test]
    fn negation_reaches_the_comparisons() {
        let v = vars(2);
        let (a, b) = (var(v[0]), var(v[1]));
        let c = Cond::lt(a.clone(), b.clone()).and(Cond::Ne(a.clone(), b.clone()));
        assert_eq!(
            c.clone().not(),
            Cond::Or(vec![
                Cond::Le(b.clone(), a.clone()),
                Cond::Eq(a.clone(), b.clone())
            ])
        );
        assert_eq!(c.clone().not().not(), c);
    }

    #[test]
    fn a_lower_bound_has_one_form() {
        let p = var(vars(1)[0]);
        assert_eq!(
            Cond::lt(Poly::constant(-1), p.clone()),
            Cond::Le(Poly::constant(0), p.clone())
        );
        // `!(p < 0)`
        assert_eq!(
            Cond::lt(p.clone(), Poly::constant(0)).not(),
            Cond::Le(Poly::constant(0), p)
        );
    }

    /// `a < b` says nothing about `a + 1 < b + 1`, which wraps for the largest `b`.
    #[test]
    fn an_order_does_not_move_to_other_numbers() {
        let v = vars(2);
        let (a, b) = (var(v[0]), var(v[1]));
        let one = Poly::constant(1);
        let c = Cond::lt(a.clone(), b.clone());
        assert!(c.implies(&Cond::Le(a.clone(), b.clone())));
        assert!(c.implies(&Cond::Ne(b.clone(), a.clone())));
        assert!(!c.implies(&Cond::Lt(a.plus(&one, 1), b.plus(&one, 1))));
        assert!(!Cond::Le(a.clone(), b.clone()).implies(&Cond::Lt(a, b)));
    }
}
