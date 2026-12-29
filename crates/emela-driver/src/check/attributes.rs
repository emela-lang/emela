//! Checks of the field attributes `@key` and `@tag` (`[kw.annotation]`).
//!
//! `@key("...")` goes on a field of a type (an error declaration is one) or of the named contents
//! of a variant, and `@tag("...")` on a variant, each once and with one string literal (E3310). The keys of the fields of one type or
//! variant, and the tags of the variants of one enum, are distinct once the attributes are applied
//! (E3309). Name resolution reads their values into the HIR (`emela_resolve::string_attr_value`)
//! for the derivations; these checks only need the syntax, so they run beside the checks of
//! `@test`.

use emela_resolve::ModuleId;
use emela_syntax::ast::{self, AstNode};
use emela_syntax::{Parse, SyntaxKind, SyntaxNode};
use smol_str::SmolStr;
use std::collections::HashMap;

use crate::check::analysis::Analysis;
use crate::diagnostic::code;
use crate::diagnostic::{Diagnostic, Span};

const KEY: &str = "key";
const TAG: &str = "tag";

/// Whether `text` may have an annotation with one of `names`: `false` only if it has none.
///
/// Finding the annotations of a syntax tree makes a node for everything in the module, and these
/// annotations are in few modules, so the checks look at the text first.
pub(crate) fn may_annotate(text: &str, names: &[&str]) -> bool {
    text.match_indices('@').any(|(at, _)| {
        let name = &text[at + 1..];
        // Spaces and comments may come before the name.
        !name.starts_with(|c: char| c.is_ascii_lowercase())
            || names.iter().any(|n| name.starts_with(n))
    })
}

/// E3310 for each misplaced `@key` or `@tag` or invalid argument, and E3309 for each key or tag
/// that a field or variant before it in the same declaration already has.
pub(crate) fn check_key_tag<'p>(
    analysis: &Analysis,
    parse_of: impl Fn(ModuleId) -> Option<&'p Parse>,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for (module, _) in analysis.modules.iter() {
        let (Some(&file), Some(parse)) = (analysis.files.get(module), parse_of(module)) else {
            continue;
        };
        // Without them the keys and the tags are the names, and the same name twice is E2103.
        if !may_annotate(analysis.sources[file].text(), &[KEY, TAG]) {
            continue;
        }
        let tree = parse.tree();
        let error = |message: String, code: &'static str, node: &SyntaxNode| {
            Diagnostic::error(message)
                .with_code(code)
                .with_span(Span::new(file, node.text_range()))
        };
        for annotation in tree
            .syntax()
            .descendants()
            .filter_map(ast::Annotation::cast)
        {
            let Some(name) = annotation.name() else {
                continue;
            };
            let name = name.text();
            let placed = match name {
                KEY => on_field(&annotation),
                TAG => annotation
                    .syntax()
                    .parent()
                    .is_some_and(|p| p.kind() == SyntaxKind::VARIANT),
                _ => continue,
            };
            if !placed {
                let target = if name == KEY { "a field" } else { "a variant" };
                diagnostics.push(error(
                    format!("`@{name}` can only be placed on {target}"),
                    code::MISPLACED_KEY_TAG,
                    annotation.syntax(),
                ));
            } else if repeats_earlier(&annotation, name) {
                diagnostics.push(error(
                    format!("`@{name}` can only be placed once"),
                    code::MISPLACED_KEY_TAG,
                    annotation.syntax(),
                ));
            } else if emela_resolve::string_attr_value(&annotation).is_none() {
                diagnostics.push(error(
                    format!("`@{name}` takes one string literal"),
                    code::MISPLACED_KEY_TAG,
                    annotation.syntax(),
                ));
            }
        }
        for node in tree.syntax().descendants() {
            match node.kind() {
                SyntaxKind::FIELD_LIST if node.parent().is_some_and(|p| fields_owner(p.kind())) => {
                    let named = node
                        .children()
                        .filter_map(ast::Field::cast)
                        .filter_map(|f| {
                            let name = f.name()?;
                            let key = emela_resolve::string_attr(&f, KEY)
                                .unwrap_or_else(|| name.text().into());
                            Some((key, SmolStr::from(name.text()), f.syntax().clone()))
                        });
                    for (key, first, second, node) in repeated(named) {
                        diagnostics.push(error(
                            format!("key `{key}` is used by both `{first}` and `{second}`"),
                            code::DUPLICATE_KEY,
                            &node,
                        ));
                    }
                }
                SyntaxKind::VARIANT_LIST => {
                    let named = node
                        .children()
                        .filter_map(ast::Variant::cast)
                        .filter_map(|v| {
                            let name = v.name()?;
                            let tag = emela_resolve::string_attr(&v, TAG)
                                .unwrap_or_else(|| name.text().into());
                            Some((tag, SmolStr::from(name.text()), v.syntax().clone()))
                        });
                    for (tag, first, second, node) in repeated(named) {
                        diagnostics.push(error(
                            format!("tag `{tag}` is used by both `{first}` and `{second}`"),
                            code::DUPLICATE_KEY,
                            &node,
                        ));
                    }
                }
                _ => {}
            }
        }
    }
    diagnostics
}

/// Whether `@key` is on a field of a type, of an error declaration or of the named contents of a
/// variant.
fn on_field(annotation: &ast::Annotation) -> bool {
    let owner = annotation
        .syntax()
        .parent()
        .filter(|p| p.kind() == SyntaxKind::FIELD)
        .and_then(|f| f.parent())
        .filter(|l| l.kind() == SyntaxKind::FIELD_LIST)
        .and_then(|l| l.parent());
    owner.is_some_and(|o| fields_owner(o.kind()))
}

/// The declarations whose FIELD_LIST holds fields that `@key` applies to.
fn fields_owner(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::TYPE_DECL | SyntaxKind::ERROR_DECL | SyntaxKind::VARIANT
    )
}

/// Whether an attribute `name` comes before `annotation` on the same declaration.
fn repeats_earlier(annotation: &ast::Annotation, name: &str) -> bool {
    std::iter::successors(annotation.syntax().prev_sibling(), |n| n.prev_sibling())
        .filter_map(ast::Annotation::cast)
        .any(|a| a.name().is_some_and(|n| n.text() == name))
}

/// For each element whose key an earlier one has: the key, the earlier name, its own name and its
/// node.
fn repeated(
    elements: impl Iterator<Item = (SmolStr, SmolStr, SyntaxNode)>,
) -> Vec<(SmolStr, SmolStr, SmolStr, SyntaxNode)> {
    let mut seen: HashMap<SmolStr, SmolStr> = HashMap::new();
    let mut out = Vec::new();
    for (key, name, node) in elements {
        match seen.get(&key) {
            // The same name twice is E2103 of name resolution.
            Some(first) if *first != name => out.push((key, first.clone(), name, node)),
            Some(_) => {}
            None => {
                seen.insert(key, name);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn may_annotate_misses_no_annotation() {
        for text in [
            "@test\nfn a() {}",
            "@ test\nfn a() {}",
            "@\ntest\nfn a() {}",
            "@# a comment\ntest\nfn a() {}",
            "@external(\"a\")\nfn b()\n@test\nfn a() {}",
        ] {
            assert!(may_annotate(text, &[TAG, "test"]), "{text}");
        }
        for text in [
            "",
            "fn test() {}",
            "@external(\"@std/a\")\nfn b()",
            "\"@key\"",
        ] {
            assert!(!may_annotate(text, &[TAG, "test"]), "{text}");
        }
    }
}
