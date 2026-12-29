//! `use` of an effect that only the host provides (E4402, `[effect.host]`, `[effect.external]`).
//!
//! Every type written in the program and every effect alias is looked at once, wherever it is
//! written, so a declaration whose type is read more than once is reported once, and an effect
//! alias that is not used is reported too. `use E` written as an expression is reported where its
//! type is inferred (`body.rs`).

use emela_resolve::hir::{Program, Res, TypeKind};

use crate::diagnostic::{Diagnostic, DiagnosticKind};

pub(crate) fn check(program: &Program, diags: &mut Vec<Diagnostic>) {
    let written = program.types.iter().flat_map(|(_, ty)| match &ty.kind {
        TypeKind::Cap(effects) => effects.as_slice(),
        _ => &[],
    });
    for effect in written.chain(&program.effect_aliases) {
        if let Res::Def(def) = effect.res
            && program.is_provided_by_host(def)
            && !program.is_in_non_pattern(effect.span)
        {
            diags.push(Diagnostic {
                span: Some(effect.span),
                kind: DiagnosticKind::use_host_effect(program, def, false),
            });
        }
    }
}
