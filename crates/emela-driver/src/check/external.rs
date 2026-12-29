//! `@external` in the modules of a dependency (E2303, `[module.pome]`).

use emela_resolve::ModuleId;
use emela_syntax::Parse;
use emela_syntax::ast::{self, AstNode};

use crate::check::analysis::Analysis;
use crate::diagnostic::code;
use crate::diagnostic::{Diagnostic, HELP_PREFIX, Span};

/// `@external` in the modules of a dependency (spec 4.7): only in a Pome that `[external] allow`
/// of the project allows (E2303). It MAY be on a `pub` fn: the function keeps the External of
/// the module that declares it, so the host is still reached only through the handlers of that
/// module (`[effect.external]`).
pub(crate) fn check_external_in_dependencies<'p>(
    analysis: &Analysis,
    parse_of: impl Fn(ModuleId) -> Option<&'p Parse>,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for (module, _) in analysis.modules.iter() {
        let Some(package) = analysis.modules.package_of(module) else {
            continue;
        };
        let (Some(&file), Some(parse)) = (analysis.files.get(module), parse_of(module)) else {
            continue;
        };
        for annotation in parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Annotation::cast)
        {
            // `@export` reaches the host too, so it counts as `@external` for `allow`
            // (`[module.pome]`). An entry adapter is named by `@entry` from the depending side, so
            // it may be `pub`.
            let Some(attr) = annotation
                .name()
                .map(|name| name.text().to_owned())
                .filter(|name| name == "external" || name == "export")
            else {
                continue;
            };
            let span = Span::new(file, annotation.syntax().text_range());
            if !package.external_allowed {
                diagnostics.push(
                    Diagnostic::error(format!("`{}` uses `@{attr}`, but it is not allowed", package.name))
                        .with_code(code::EXTERNAL_IN_DEPENDENCY)
                        .with_span(span)
                        .with_note(format!(
                            "{HELP_PREFIX}add it to `[external] allow` in Pome.toml, or run `emela pome add --allow-external {}`",
                            package.name
                        )),
                );
                // One error per module is enough to say the Pome needs allowing.
                break;
            }
        }
    }
    diagnostics
}
