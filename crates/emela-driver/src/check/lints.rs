//! Lints (`[diag]`): warnings about how a correct program is written. `emela lint` and the language
//! server report them, through [`crate::lint`]; `check`, `build`, `run` and `test` do not.

use emela_resolve::ModuleId;
use emela_resolve::hir::Item;
use emela_types::Ty;

use crate::check::analysis::Analysis;
use crate::check::program::TypedProgram;
use crate::diagnostic::code;
use crate::diagnostic::{Diagnostic, Span};
use crate::ide::actions::visible;

/// The lints of the files that were read, in the order of the module table and of their positions,
/// but not of the dependencies, core and std. In single-file mode these are the file given and the
/// files it reaches through imports, whose warnings are reported as well.
pub(crate) fn lints(program: &TypedProgram, analysis: &Analysis) -> Vec<Diagnostic> {
    let mut lints = Vec::new();
    for (module, _) in analysis.files.iter() {
        if !analysis.is_bundled_or_dependency(module) {
            omitted_annotations(program, analysis, module, &mut lints);
        }
    }
    lints
}

/// W3003 (`[module.pub-signature]`): a top-level `pub fn` with a body that omits its return type,
/// or its uses clause when the inferred R is not empty.
///
/// The message shows the clauses that are omitted. Hidden sets are left out of E and R, since no
/// clause can name them; in the return type they are shown.
fn omitted_annotations(
    program: &TypedProgram,
    analysis: &Analysis,
    module: ModuleId,
    lints: &mut Vec<Diagnostic>,
) {
    let hir = &program.hir;
    let cons = &program.types.ty_table.cons;
    let (Some(items), Some(&file)) = (hir.modules.get(module), analysis.files.get(module)) else {
        return;
    };
    for &def in &items.items {
        let data = &hir.defs[def];
        let (Some(Item::Fn(item)), Some(span), Some(sig)) =
            (hir.item(def), data.span, program.types.sigs.get(def))
        else {
            continue;
        };
        let Ty::Fn(ty) = &sig.scheme.ty else {
            continue;
        };
        if !data.is_pub || item.body.is_none() {
            continue;
        }
        let params = &sig.scheme.params;
        let declared = item.sig.type_params.len() as u32;
        let mut omitted = Vec::new();
        if item.sig.ret.is_none() {
            omitted.push(format!("-> {}", ty.ret.display_with(cons, params)));
            let fails = visible(&ty.fails, declared);
            if !fails.is_empty() {
                omitted.push(format!("fails {}", fails.display_with(cons, params)));
            }
        }
        if item.sig.uses.is_none() {
            let uses = visible(&ty.uses, declared);
            if !uses.is_empty() {
                omitted.push(format!("uses {}", uses.display_uses(cons, params)));
            }
        }
        if omitted.is_empty() {
            continue;
        }
        lints.push(
            Diagnostic::warning(format!(
                "public function `{}` omits `{}`",
                data.name,
                omitted.join(" ")
            ))
            .with_code(code::OMITTED_ANNOTATIONS)
            .with_span(Span::new(file, span.range)),
        );
    }
}
