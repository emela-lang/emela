//! W4410 (experimental): an effect that arguments use by name is provided again inside the
//! callee, so the arguments reach the callee's provider instead of the caller's.
//!
//! A function provides E by name to an argument when the R of the parameter's function type
//! writes out E and the R of the function does not (`[effect.escape]`). Code that the argument
//! runs is then served by that provider. When the argument carries other functions in a set
//! type parameter (`body: fn() -> A uses { State[M], R }`), the functions in R run under the
//! provider too: an effect alias captured by one of them (`m <- State[Model]`, `[effect.use]`)
//! resolves where it is called, so it reads the callee's `State[Model]` and not the caller's.
//! The program type checks, since the inner provider serves the same effect.
//!
//! The analysis records, per function, which effects it provides over which of its set type
//! parameters ("shadows"):
//!
//! - From its signature: a parameter whose function type writes out E (not in the function's
//!   own R) shadows E over each set type parameter in that R.
//! - From its body: a call of G with set argument S that shadows E, where the instantiated S
//!   contains the function's own set type parameter T, shadows the instantiated E over T.
//!
//! This repeats until nothing changes. Then a call of G whose instantiated S contains E itself
//! (by name, with the same type arguments) is reported.

use emela_resolve::hir::{DefId, ExprId, ExprKind, Item, Program, Res};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::check::program_types::ProgramTypes;
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::ty::{Row, RowElem, Tag, Ty};

/// (set type parameter index, effect) pairs per function.
type Shadows = FxHashMap<DefId, Vec<(u32, Tag)>>;

pub(crate) fn check(program: &Program, types: &ProgramTypes) -> Vec<Diagnostic> {
    let mut shadows = Shadows::default();
    let fns: Vec<(DefId, ExprId)> = program
        .items
        .iter()
        .filter_map(|(def, item)| match item {
            Item::Fn(f) => f.body.map(|b| (def, b)),
            _ => None,
        })
        .collect();
    for &(def, _) in &fns {
        for pair in from_signature(types, def) {
            push(&mut shadows, def, pair);
        }
    }
    let calls: Vec<(DefId, Vec<(ExprId, DefId)>)> = fns
        .iter()
        .map(|&(def, body)| (def, calls_in(program, body)))
        .collect();
    loop {
        let mut changed = false;
        for (def, calls) in &calls {
            for &(callee_expr, callee) in calls {
                for (s, effect) in shadows.get(&callee).cloned().unwrap_or_default() {
                    let Some((row, effect)) = instantiate(types, callee_expr, s, &effect) else {
                        continue;
                    };
                    for t in own_params(types, *def, &row) {
                        changed |= push(&mut shadows, *def, (t, effect.clone()));
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut diags = Vec::new();
    let mut seen = FxHashSet::default();
    for (_, calls) in &calls {
        for &(callee_expr, callee) in calls {
            for (s, effect) in shadows.get(&callee).cloned().unwrap_or_default() {
                let Some((row, effect)) = instantiate(types, callee_expr, s, &effect) else {
                    continue;
                };
                if !row.effect_tags().any(|t| *t == effect) || !seen.insert(callee_expr) {
                    continue;
                }
                diags.push(Diagnostic {
                    span: Some(program.exprs[callee_expr].span),
                    kind: DiagnosticKind::EffectShadowedInCallee {
                        effect: Row::of_tag(effect)
                            .display_effects(&types.ty_table.cons, &[])
                            .to_string()
                            .into(),
                        callee: program.defs[callee].name.clone(),
                    },
                });
            }
        }
    }
    diags
}

fn push(shadows: &mut Shadows, def: DefId, pair: (u32, Tag)) -> bool {
    let list = shadows.entry(def).or_default();
    if list.contains(&pair) {
        return false;
    }
    list.push(pair);
    true
}

/// The pairs a function's signature gives (see the module documentation).
fn from_signature(types: &ProgramTypes, def: DefId) -> Vec<(u32, Tag)> {
    let Some(sig) = types.sigs.get(def) else {
        return Vec::new();
    };
    let Ty::Fn(f) = &sig.scheme.ty else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for param in &f.params {
        let Ty::Fn(p) = param else { continue };
        for tag in p.uses.effect_tags() {
            if f.uses.effect_tags().any(|o| o.def == tag.def) {
                continue;
            }
            for elem in p.uses.elems() {
                if let RowElem::Bound(i) = elem {
                    out.push((*i, tag.clone()));
                }
            }
        }
    }
    out
}

/// The direct calls in a body: the callee expression and the fn it names.
fn calls_in(program: &Program, body: ExprId) -> Vec<(ExprId, DefId)> {
    let mut out = Vec::new();
    let mut stack = vec![body];
    while let Some(e) = stack.pop() {
        if let ExprKind::Call { callee, .. } = &program.exprs[e].kind
            && let ExprKind::Path(Res::Def(def)) = &program.exprs[*callee].kind
        {
            out.push((*callee, *def));
        }
        stack.extend(program.child_exprs(e));
    }
    out
}

/// The set instantiating the callee's set type parameter `s` at `callee_expr`, and `effect` with
/// the callee's type arguments put in.
fn instantiate(
    types: &ProgramTypes,
    callee_expr: ExprId,
    s: u32,
    effect: &Tag,
) -> Option<(Row, Tag)> {
    let row = types.type_rows.get(callee_expr)?.get(s as usize)?.clone();
    let args = types
        .type_args
        .get(callee_expr)
        .cloned()
        .unwrap_or_default();
    let effect = Tag {
        def: effect.def,
        args: effect
            .args
            .iter()
            .map(|a| crate::ty::substitute_bound(a, &args))
            .collect(),
    };
    Some((row, effect))
}

/// The set type parameters of `def` in `row`: written ones (`Bound`) and, for a function without
/// a declared type, generalized set variables.
fn own_params(types: &ProgramTypes, def: DefId, row: &Row) -> Vec<u32> {
    let generalized = types.generalized_rows.get(def);
    row.elems()
        .iter()
        .filter_map(|e| match e {
            RowElem::Bound(i) => Some(*i),
            RowElem::Var(v) => generalized
                .into_iter()
                .flatten()
                .find(|(w, _)| w == v)
                .map(|&(_, i)| i),
            _ => None,
        })
        .collect()
}
