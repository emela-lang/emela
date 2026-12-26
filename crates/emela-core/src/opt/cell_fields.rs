//! Cells that are fields of a record, stored in the record.
//!
//! The scheduler (`Rootstock.Scheduler`) keeps its state in records of cells: a fiber has fourteen.
//! As written, each cell is an object of its own, so making a fiber makes fifteen objects, and
//! reading a cell follows two references. Where a cell is made for one field and never leaves it,
//! the field can hold the content instead.
//!
//! # Contract
//!
//! ```text
//! Rule ID: cell-fields
//! Theory: unboxing of a reference that only one place holds
//! Equation: R(.., cell(v), ..)  →  R(.., v, ..)
//!           read(r.f)           →  FieldGet(r)
//!           write(r.f, v)       →  FieldSet(r, v)
//!           let c = r.f in e    →  let r' = r in e, where c occurs in e only in `read(c)` and
//!                                  `write(c, v)`, and in no lambda
//! Preconditions: the module is monomorphic. For the field f of the record type R (an enum with one
//!                constructor), every constructor of R in the module makes the cell in place, and
//!                every use of the field is one of the three above. No pattern binds the field.
//! Postconditions: the field has the type of the content and is in `VariantDef::mutable`. No other
//!                 expression reads or writes it. A second run changes nothing.
//! Preserves: everything a program can observe. The content is read and written where it was. The
//!            record is alive where the cell was read, so an alias `c` keeps the record alive where
//!            it kept the cell, which only changes when memory is released.
//! Deopt: any other use of the field leaves its cells as they are, in the whole module. A lambda that
//!        reads the alias is one: it would hold the record, and a record that holds the lambda would
//!        then never be released on a target that counts references.
//! Budget: shrinks the module.
//! Measures: [`crate::opt::Stats::cell_fields`].
//! ```

use rustc_hash::{FxHashMap, FxHashSet};

use crate::intrinsics::Builtin;
use crate::ir::{CtorRef, EnumId, Expr, Local, Module, Pat, Type, TypeId};
use crate::opt::analysis::uses;
use crate::tail::for_each_child_mut;

/// A field of a record type.
type FieldRef = (EnumId, usize);

/// Stores the cells of record fields in their records. Returns the number of fields.
pub(super) fn cell_fields(m: &mut Module) -> u32 {
    let mut candidates = FxHashSet::default();
    for (id, def) in m.enums.iter() {
        if def.error || def.external || def.variants.len() != 1 {
            continue;
        }
        for (i, &ty) in def.variants[0].tys.iter().enumerate() {
            if matches!(m.types[ty], Type::Cell(_)) && u16::try_from(i).is_ok() {
                candidates.insert((id, i));
            }
        }
    }
    if candidates.is_empty() {
        return 0;
    }
    let mut check = Check {
        candidates,
        made: FxHashSet::default(),
    };
    for (_, f) in m.functions.iter() {
        check.expr(&f.body);
    }
    // The type of a record that is never made has no field to store.
    let Check {
        mut candidates,
        made,
    } = check;
    candidates.retain(|(id, _)| made.contains(id));
    if candidates.is_empty() {
        return 0;
    }

    super::each_body(m, &mut |m, body| {
        Rewrite {
            m,
            fields: &candidates,
            aliases: FxHashMap::default(),
        }
        .expr(body);
    });
    for &(id, i) in &candidates {
        let ty = m.enums[id].variants[0].tys[i];
        let Type::Cell(content) = m.types[ty] else {
            unreachable!("a candidate is a cell")
        };
        let variant = &mut m.enums[id].variants[0];
        variant.tys[i] = content;
        variant.mutable.push(i);
        variant.mutable.sort_unstable();
    }
    u32::try_from(candidates.len()).unwrap_or(u32::MAX)
}

/// The field that `e` reads.
fn field_of(e: &Expr) -> Option<FieldRef> {
    match e {
        Expr::Field { ctor, index, .. } => Some((ctor.enum_id, *index)),
        _ => None,
    }
}

/// Whether `op` works on the cell that is its first argument.
fn on_cell(op: Builtin) -> bool {
    matches!(op, Builtin::CellGet | Builtin::CellSet)
}

/// Finds the uses of a field that keep its cells.
struct Check {
    candidates: FxHashSet<FieldRef>,
    /// The record types that some expression makes.
    made: FxHashSet<EnumId>,
}

impl Check {
    fn expr(&mut self, e: &Expr) {
        match e {
            Expr::Ctor { ctor, args, .. } => {
                self.made.insert(ctor.enum_id);
                for (i, arg) in args.iter().enumerate() {
                    if !matches!(
                        arg,
                        Expr::Builtin {
                            op: Builtin::CellNew,
                            ..
                        }
                    ) {
                        self.candidates.remove(&(ctor.enum_id, i));
                    }
                }
            }
            Expr::Builtin { op, args, .. } if on_cell(*op) => {
                if let Expr::Field { base, .. } = &args[0] {
                    self.expr(base);
                    args[1..].iter().for_each(|a| self.expr(a));
                    return;
                }
            }
            Expr::Let { var, value, body } => {
                if let (Some(field), Expr::Field { base, .. }) = (field_of(value), &**value)
                    && self.candidates.contains(&field)
                    && only_on_cell(body, *var)
                {
                    self.expr(base);
                    self.expr(body);
                    return;
                }
            }
            Expr::Field { .. } => {
                if let Some(field) = field_of(e) {
                    self.candidates.remove(&field);
                }
            }
            Expr::Match { arms, .. } | Expr::Escape { arms, .. } => {
                arms.iter().for_each(|arm| self.pat(&arm.pat));
            }
            _ => {}
        }
        e.for_each_child(&mut |c| self.expr(c));
    }

    fn pat(&mut self, p: &Pat) {
        match p {
            Pat::Wild | Pat::Bind(_) | Pat::Lit(_) => {}
            Pat::Ctor { ctor, fields } => {
                for (i, field) in fields.iter().enumerate() {
                    if !matches!(field, Pat::Wild) {
                        self.candidates.remove(&(ctor.enum_id, i));
                    }
                    self.pat(field);
                }
            }
            Pat::Tuple(ps) => ps.iter().for_each(|p| self.pat(p)),
            Pat::List { elems, rest } => {
                elems.iter().for_each(|p| self.pat(p));
                if let Some(rest) = rest {
                    self.pat(rest);
                }
            }
        }
    }
}

/// Whether every read of `var` in `e` is the cell that a `CellGet` or a `CellSet` works on, outside of
/// every lambda.
fn only_on_cell(e: &Expr, var: Local) -> bool {
    fn count(e: &Expr, var: Local, found: &mut u32) {
        if matches!(e, Expr::Lambda { .. }) {
            return;
        }
        if let Expr::Builtin { op, args, .. } = e
            && on_cell(*op)
            && matches!(args[0], Expr::Var(v) if v == var)
        {
            *found += 1;
        }
        e.for_each_child(&mut |c| count(c, var, found));
    }
    let mut found = 0;
    count(e, var, &mut found);
    uses::of_expr(e, var) == found
}

struct Rewrite<'a> {
    m: &'a mut Module,
    fields: &'a FxHashSet<FieldRef>,
    /// The locals that hold a record in place of the cell of its field.
    aliases: FxHashMap<Local, (TypeId, usize)>,
}

impl Rewrite<'_> {
    fn expr(&mut self, e: &mut Expr) {
        match e {
            Expr::Ctor { ctor, args, .. } => {
                let id = ctor.enum_id;
                for (i, arg) in args.iter_mut().enumerate() {
                    if self.fields.contains(&(id, i))
                        && let Expr::Builtin { args, .. } = arg
                    {
                        *arg = args.pop().expect("a cell is made with its content");
                    }
                }
            }
            Expr::Let { var, value, .. } => {
                if let Expr::Field { base, ctor, index } = &mut **value
                    && self.fields.contains(&(ctor.enum_id, *index))
                {
                    let record = self.record(base, *ctor);
                    self.aliases.insert(*var, (record, *index));
                    self.m.locals[*var].ty = record;
                    let base = std::mem::replace(&mut **base, Expr::Var(*var));
                    **value = base;
                }
            }
            Expr::Builtin { op, ty_args, args } if on_cell(*op) => {
                let found = match &mut args[0] {
                    Expr::Var(v) => self.aliases.get(v).copied(),
                    Expr::Field { base, ctor, index }
                        if self.fields.contains(&(ctor.enum_id, *index)) =>
                    {
                        let (record, index) = (self.record(base, *ctor), *index);
                        let any = Expr::Lit(crate::ir::Lit::Unit);
                        let base = std::mem::replace(&mut **base, any);
                        args[0] = base;
                        Some((record, index))
                    }
                    _ => None,
                };
                if let Some((record, index)) = found {
                    let index = u16::try_from(index).expect("checked for the candidates");
                    *op = match op {
                        Builtin::CellGet => Builtin::FieldGet(index),
                        _ => Builtin::FieldSet(index),
                    };
                    ty_args.insert(0, record);
                }
            }
            _ => {}
        }
        for_each_child_mut(e, &mut |c| self.expr(c));
    }

    /// The type of `base`, a value of the record type of `ctor`.
    fn record(&mut self, base: &Expr, ctor: CtorRef) -> TypeId {
        let mut typer = crate::Typer::new(self.m);
        let ty = typer.type_of(base);
        let ty = typer.ty(ty).clone();
        assert!(
            matches!(ty, Type::Enum(id, _) if id == ctor.enum_id),
            "the base of a field is a value of its record type"
        );
        self.m.types.intern(ty)
    }
}
