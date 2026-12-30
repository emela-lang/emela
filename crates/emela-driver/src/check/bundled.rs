//! The types of the bundled modules, inferred once in the process for the checks that read all of
//! them.

use std::sync::{Arc, Mutex, PoisonError};

use emela_resolve::hir::Program;
use emela_types::{
    CheckOptions, KnownTypes, ProgramTypes, check_program_knowing, check_program_with,
};

use crate::check::analysis::Analysis;
use crate::pipeline::CoreSource;

/// Checks the types of `hir`, whose bundled modules are from `core`.
///
/// If every bundled module was read, what is in their bodies comes from the last check in the
/// process that inferred it from the same sources. The language server checks again after each
/// edit, and inferring those bodies would be most of the time of a check. The tables then have
/// nothing for the expressions in the bundled modules.
///
/// They have it if no other module was read, which is how the language server answers about a
/// position in the copy of a bundled module (`[lsp.bundled-source]`).
pub(crate) fn check_types(
    analysis: &Analysis,
    core: &[CoreSource],
    hir: &Program,
    options: &CheckOptions,
) -> ProgramTypes {
    static KNOWN: Mutex<Option<(Vec<CoreSource>, Arc<KnownTypes>)>> = Mutex::new(None);

    let read = analysis.files.iter().count();
    let bundled = (analysis.files.iter())
        .filter(|&(module, _)| analysis.modules.is_core(module))
        .count();
    if bundled < core.len() {
        return check_program_with(hir, options);
    }
    let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let earlier = known()
        .as_ref()
        .filter(|(from, _)| from == core)
        .map(|(_, types)| Arc::clone(types));
    match earlier {
        Some(types) if read > bundled => check_program_knowing(hir, options, &types),
        Some(_) => check_program_with(hir, options),
        None => {
            let types = check_program_with(hir, options);
            if let Some(new) = KnownTypes::new(hir, &types) {
                *known() = Some((core.to_vec(), Arc::new(new)));
            }
            types
        }
    }
}
