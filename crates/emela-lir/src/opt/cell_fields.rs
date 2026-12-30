//! Cells that are fields of a record, stored in the record.
//!
//! The scheduler (`Rootstock.Scheduler`) keeps its state in records of cells: a fiber has thirteen.
//! As written, each cell is an object of its own, so making a fiber makes fourteen objects, and
//! reading a cell follows two references. Where a cell is made for one field and never leaves it,
//! the field can hold the content instead.
//!
//! # Contract
//!
//! ```text
//! Rule ID: cell fields
//! Theory: unboxing of a reference that only one place holds
//! Equation: c = cell(v); r = make R(.., c, ..)   ⇒   r = make R(.., v, ..)
//!           c = r.i; x = read(c)                 ⇒   x = field_get#i(r)
//!           c = r.i; write(c, v)                 ⇒   field_set#i(r, v)
//! Preconditions: the module is at Stage::ClosuresConverted, so a cell that a function value
//!         captures is an operand of a `make_closure`. R is an enum with one variant that is neither
//!         an error nor external. For the field i of R, in the whole module: every `make` of R gets a
//!         cell that is made in the same sequence and has no other use, and every read of the field
//!         is used by `read` and `write` only.
//! Postconditions: the field has the type of the content and is in `VariantDef::mutable`. Only
//!         `Builtin::FieldGet` and `Builtin::FieldSet` read and write it. A second run changes
//!         nothing.
//! Preserves: evaluation order, effects, failures, and what every read gives: the content is read and
//!         written where it was. The record stays alive where its cell did, so only the time at which
//!         memory is released changes.
//! Deopt: any other use of a cell of the field leaves the field as it is in the whole module. A
//!         function value that captures the cell is such a use. It must not capture the record
//!         instead: one that the record holds would then never be released.
//! Budget: three walks of the module; it only removes statements.
//! Measures: Stats::cell_fields (the fields that hold their content).
//! ```
//!
//! # A record with a mutable field
//!
//! It is one object that every reference sees change. The backends therefore never hold it by value,
//! store it inline in an array, or share one made of constants as static data
//! (`emela_core::EnumDef::is_mutable`). [`super::sra`] still replaces one whose mutable fields nothing
//! reads or writes, because a `field_get` is not a read that it knows.
//!
//! The sequence of the `make` has to be that of the cell: a cell that is made in front of a loop is
//! one cell for all the records that the loop makes.

use emela_core::{Builtin, EnumId, Type, TypeId};
use rustc_hash::{FxHashMap, FxHashSet};

use super::field_reads::{stmt_uses, term_uses};
use crate::heap::compact;
use crate::ir::{FnId, Function, Module, Operand, SeqId, Stmt, StmtId, Value, VarId};

/// A field of a record type.
type FieldRef = (EnumId, usize);

/// Stores the cells of record fields in their records. Returns the number of fields.
pub(crate) fn run(m: &mut Module) -> u32 {
    let mut fields = candidates(m);
    if fields.is_empty() {
        return 0;
    }
    let mut made = FxHashSet::default();
    for (_, f) in m.functions.iter() {
        if f.body.is_some() {
            check(f, &mut fields, &mut made);
        }
    }
    // A record that is never made has no field to store anything in.
    fields.retain(|(id, _), _| made.contains(id));
    if fields.is_empty() {
        return 0;
    }

    for (&(id, i), &content) in &fields {
        let variant = &mut m.core.enums[id].variants[0];
        variant.tys[i] = content;
        variant.mutable.push(i);
        variant.mutable.sort_unstable();
    }
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    for id in ids {
        if let Some(f) = rewrite(&m.functions[id], &fields) {
            m.functions[id] = f;
            super::check_function(m, id);
        }
    }
    u32::try_from(fields.len()).unwrap_or(u32::MAX)
}

/// The fields that are cells, with the type of the content.
fn candidates(m: &Module) -> FxHashMap<FieldRef, TypeId> {
    let mut out = FxHashMap::default();
    for (id, def) in m.core.enums.iter() {
        let [variant] = def.variants.as_slice() else {
            continue;
        };
        if def.error || def.external {
            continue;
        }
        for (i, &ty) in variant.tys.iter().enumerate() {
            // A field that holds its content already may hold a cell that is itself the content.
            if let Type::Cell(content) = m.core.ty(ty)
                && !variant.mutable.contains(&i)
                && u16::try_from(i).is_ok()
            {
                out.insert((id, i), *content);
            }
        }
    }
    out
}

/// How often a variable is used, and how often as the cell of a `read` or a `write`.
#[derive(Default, Clone, Copy)]
struct Uses {
    all: u32,
    as_cell: u32,
}

/// The cell that the value reads or writes.
fn cell_of(value: &Value) -> Option<VarId> {
    match value {
        Value::Builtin {
            op: Builtin::CellGet | Builtin::CellSet,
            args,
        } => match args.first() {
            Some(Operand::Var(c)) => Some(*c),
            _ => None,
        },
        _ => None,
    }
}

/// The variable and the content of a statement that makes a cell.
fn new_cell(stmt: &Stmt) -> Option<(VarId, &Operand)> {
    match stmt {
        Stmt::Let {
            dst: Some(c),
            value:
                Value::Builtin {
                    op: Builtin::CellNew,
                    args,
                },
            on_defect: None,
            on_suspend: None,
            ..
        } => Some((*c, args.first()?)),
        _ => None,
    }
}

fn count_uses(f: &Function) -> FxHashMap<VarId, Uses> {
    let mut uses: FxHashMap<VarId, Uses> = FxHashMap::default();
    for (_, seq) in f.seqs.iter() {
        for &s in &seq.stmts {
            let stmt = &f.stmts[s];
            stmt_uses(stmt, |v| uses.entry(v).or_default().all += 1);
            if let Stmt::Let { value, .. } = stmt
                && let Some(c) = cell_of(value)
            {
                uses.entry(c).or_default().as_cell += 1;
            }
        }
        term_uses(&seq.term, |v| uses.entry(v).or_default().all += 1);
    }
    uses
}

/// Removes the fields from `fields` whose cells `f` uses in another way, and notes the records it
/// makes.
fn check(f: &Function, fields: &mut FxHashMap<FieldRef, TypeId>, made: &mut FxHashSet<EnumId>) {
    let uses = count_uses(f);
    let used = |v: VarId| uses.get(&v).copied().unwrap_or_default();
    for (_, seq) in f.seqs.iter() {
        // The cells made so far in this sequence that only one statement uses.
        let mut own = FxHashSet::default();
        for &s in &seq.stmts {
            let stmt = &f.stmts[s];
            if let Some((c, _)) = new_cell(stmt)
                && used(c).all == 1
            {
                own.insert(c);
            }
            let Stmt::Let { dst, value, .. } = stmt else {
                continue;
            };
            match value {
                Value::Make { ctor, args } => {
                    made.insert(ctor.enum_id);
                    for (i, arg) in args.iter().enumerate() {
                        if !matches!(arg, Operand::Var(c) if own.contains(c)) {
                            fields.remove(&(ctor.enum_id, i));
                        }
                    }
                }
                Value::Field { ctor, index, .. } => {
                    if let Some(c) = dst
                        && used(*c).all != used(*c).as_cell
                    {
                        fields.remove(&(ctor.enum_id, *index));
                    }
                }
                _ => {}
            }
        }
    }
}

/// `f` with the contents of `fields` in their records, if it uses one of them.
fn rewrite(f: &Function, fields: &FxHashMap<FieldRef, TypeId>) -> Option<Function> {
    f.body?;
    // The cells that are gone: the record and the field of one that was read out of a record, and
    // the content of one that was made for a record.
    let mut places: FxHashMap<VarId, (VarId, u16)> = FxHashMap::default();
    let mut contents: FxHashMap<VarId, Operand> = FxHashMap::default();
    let mut gone: FxHashSet<StmtId> = FxHashSet::default();
    for (_, seq) in f.seqs.iter() {
        let mut cells: FxHashMap<VarId, (StmtId, &Operand)> = FxHashMap::default();
        for &s in &seq.stmts {
            let stmt = &f.stmts[s];
            if let Some((c, content)) = new_cell(stmt) {
                cells.insert(c, (s, content));
            }
            match stmt {
                Stmt::Let {
                    dst,
                    value: Value::Field { base, ctor, index },
                    ..
                } if fields.contains_key(&(ctor.enum_id, *index)) => {
                    gone.insert(s);
                    if let Some(c) = dst {
                        let index = u16::try_from(*index).expect("checked for the candidates");
                        places.insert(*c, (*base, index));
                    }
                }
                Stmt::Let {
                    value: Value::Make { ctor, args },
                    ..
                } => {
                    for (i, arg) in args.iter().enumerate() {
                        if fields.contains_key(&(ctor.enum_id, i))
                            && let Operand::Var(c) = arg
                        {
                            let (made, content) = cells[c];
                            gone.insert(made);
                            contents.insert(*c, content.clone());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if gone.is_empty() {
        return None;
    }

    let mut f = f.clone();
    let seqs: Vec<SeqId> = f.seqs.iter().map(|(id, _)| id).collect();
    for id in seqs {
        let mut stmts = std::mem::take(&mut f.seqs[id].stmts);
        stmts.retain(|s| !gone.contains(s));
        for &s in &stmts {
            let Stmt::Let { value, .. } = &mut f.stmts[s] else {
                continue;
            };
            match value {
                Value::Builtin { op, args } => {
                    let place = match args.first() {
                        Some(Operand::Var(c)) => places.get(c),
                        _ => None,
                    };
                    if let Some(&(record, index)) = place {
                        *op = match op {
                            Builtin::CellGet => Builtin::FieldGet(index),
                            Builtin::CellSet => Builtin::FieldSet(index),
                            _ => unreachable!("only `read` and `write` use the cell"),
                        };
                        args[0] = Operand::Var(record);
                    }
                }
                Value::Make { args, .. } => {
                    for arg in args {
                        if let Operand::Var(c) = arg
                            && let Some(content) = contents.get(c)
                        {
                            *arg = content.clone();
                        }
                    }
                }
                _ => {}
            }
        }
        f.seqs[id].stmts = stmts;
    }
    Some(compact(&f))
}
