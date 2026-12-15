//! Shape checks after the tree is built. The parser reads leniently; constraints outside the
//! grammar are checked here.
//!
//! - The left side of a binding is parsed as an expression, so check that it reads as a pattern.
//!   Also check that `_` and a bare `..`, which only patterns allow, do not appear outside it.
//! - Check the constraints beyond the spec 17.3 grammar that syntax alone decides (whether
//!   `@external` is needed, empty enums, the shape of handler and impl fns).
//! - Check the arguments of `@external` (spec 12.1, 12.3) and of `@export` (spec 12.7, 16.6.2).
//! - Report the old impl and handler heads with the head to write instead (E1402, E1403), the
//!   old effect clause `use` with the uses clause to write instead (E1404), and the old form of an
//!   anonymous function with the closure to write instead (E1405).
//! - Report a guard written after `if` instead of `where` (W1401).
//! - Report a word that is reserved from 0.30 written as an identifier (W1001).
//! - Report an anonymous function written as a statement that is not the last of its block
//!   (E1112).
//! - Report what a local fn cannot have (E1212, E1213) and a local fn as the last statement of its
//!   block (E1214).
//! - Report an element of the parentheses of a loop expression that is not a name followed by
//!   `:`, with the form to write (E1101, `[grammar.expr]`).

use rowan::{TextRange, TextSize};

use crate::SyntaxKind::*;
use crate::diagnostic::{Diagnostic, DiagnosticCode};
use crate::{SyntaxKind, SyntaxNode};

pub(crate) fn validate(root: &SyntaxNode) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    walk(root, &mut diagnostics);
    future_reserved_names(root, &mut diagnostics);
    markup(root, &mut diagnostics);
    diagnostics
}

/// Markup (`.emelx`, experimental): a tag is a lower name, an attribute name is a lower name
/// (no `-`, E1503), and an element is closed by its own name (E1502).
fn markup(root: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let names = |node: &SyntaxNode| {
        node.children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| t.kind() == MARKUP_NAME)
            .collect::<Vec<_>>()
    };
    for node in root.descendants() {
        match node.kind() {
            MARKUP_ELEMENT | MARKUP_FRAGMENT => {
                let open = names(&node).into_iter().next();
                if let Some(tag) = &open
                    && crate::lexer::classify_lower(tag.text()).is_none()
                {
                    out.push(Diagnostic {
                        range: tag.text_range(),
                        code: DiagnosticCode::MarkupName,
                        message: format!("tag `{}` is not a lower name", tag.text()),
                        help: Some(
                            "a tag names an fn in scope, so it is a lower name (`button`, `my_list`)"
                                .into(),
                        ),
                    });
                }
                let close = node.children().find(|c| c.kind() == MARKUP_CLOSE);
                let self_closing = node
                    .children_with_tokens()
                    .any(|e| e.kind() == MARKUP_SLASH_R_ANGLE);
                match close {
                    None if !self_closing => {
                        let start = node.text_range().start();
                        let end = open
                            .as_ref()
                            .map_or(start + TextSize::of('<'), |t| t.text_range().end());
                        out.push(Diagnostic {
                            range: TextRange::new(start, end),
                            code: DiagnosticCode::MarkupUnclosed,
                            message: "this element is not closed".into(),
                            help: None,
                        });
                    }
                    Some(close) => {
                        let closing = names(&close).into_iter().next();
                        let open_text = open.as_ref().map(|t| t.text().to_owned());
                        let close_text = closing.as_ref().map(|t| t.text().to_owned());
                        if open_text != close_text {
                            let shown = |n: &Option<String>| match n {
                                Some(n) => format!("`</{n}>`"),
                                None => "`</>`".to_owned(),
                            };
                            out.push(Diagnostic {
                                range: close.text_range(),
                                code: DiagnosticCode::MarkupUnclosed,
                                message: format!(
                                    "expected {}, found {}",
                                    shown(&open_text),
                                    shown(&close_text)
                                ),
                                help: None,
                            });
                        }
                    }
                    None => {}
                }
            }
            MARKUP_ATTR => {
                let Some(name) = names(&node).into_iter().next() else {
                    continue;
                };
                if crate::lexer::classify_lower(name.text()).is_none() {
                    let help = name
                        .text()
                        .contains('-')
                        .then(|| format!("write `{}`", name.text().replace('-', "_")));
                    out.push(Diagnostic {
                        range: name.text_range(),
                        code: DiagnosticCode::MarkupName,
                        message: format!(
                            "attribute `{}` is not a lower name: it is the name of a parameter",
                            name.text()
                        ),
                        help,
                    });
                }
            }
            _ => {}
        }
    }
}

/// The words added to `[kw.future]` that stay names until 0.30. In 0.30 they move to `keyword`
/// in `lexer/name.rs` (they become `RESERVED_KW`), and W1001 is removed.
const RESERVED_FROM_0_30: &[&str] = &[
    "finally", "break", "continue", "for", "null", "nil", "typeof",
];

/// W1001: each of [`RESERVED_FROM_0_30`] written as an identifier, in any position (a
/// declaration, a parameter, a field, a local, a use), at the word (`[kw.future]`). The words are
/// all lower case, so only a `LOWER_NAME` token can be one. `for` in the old impl head
/// `impl Show for User` is the parser's marker of that head, not a name: E1402 reports it, and
/// W1001 does not.
fn future_reserved_names(root: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let names = root
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == LOWER_NAME && RESERVED_FROM_0_30.contains(&t.text()));
    for token in names {
        let word = token.text();
        if word == "for" && token.parent().is_some_and(|p| p.kind() == IMPL_DECL) {
            continue;
        }
        out.push(Diagnostic {
            range: token.text_range(),
            code: DiagnosticCode::FutureReservedName,
            message: format!("`{word}` will be a reserved word"),
            help: Some(format!("rename it; `{word}` is reserved from 0.30")),
        });
    }
}

fn walk(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    if node.kind() == BINDING {
        let mut children = node.children();
        if let Some(lhs) = children.next() {
            binding_target(&lhs, out);
        }
        for child in children {
            walk(&child, out);
        }
        return;
    }
    match node.kind() {
        EFFECT_ALIAS => effect_alias(node, out),
        FN_DECL => {
            fn_decl(node, out);
            fn_externals(node, out);
        }
        ANNOTATION if is_named(node, "export") => export(node, out),
        TYPE_DECL => {
            // A built-in type of the bundled sources (`Bytes`) has no fields either; name
            // resolution checks where `@intrinsic` may appear.
            if child_kind(node, FIELD_LIST).is_none()
                && !is_external(node)
                && !has_annotation(node, "intrinsic")
            {
                error(
                    out,
                    name_or(node),
                    DiagnosticCode::MissingExternal,
                    "a type without fields must be `@external`",
                );
            }
            // The annotation on `@external type` takes no arguments (spec 12.3).
            for list in annotations(node, "external").filter_map(|a| child_kind(&a, ANNOT_ARG_LIST))
            {
                error(
                    out,
                    list.text_range(),
                    DiagnosticCode::MalformedAttributeArgs,
                    "`@external` on a type takes no arguments",
                );
            }
        }
        OP_SIG | MEMBER_SIG => {
            if let Some(clause) = child_kind(node, USES_CLAUSE) {
                let message = if node.kind() == OP_SIG {
                    "effect operations cannot have a `uses` clause"
                } else {
                    "handler members cannot have a `uses` clause"
                };
                error(
                    out,
                    clause.text_range(),
                    DiagnosticCode::UseOnEffectOp,
                    message,
                );
            }
        }
        MATCH_GUARD => {
            if let Some(keyword) = crate::rewrite::guard_after_if(node) {
                out.push(Diagnostic {
                    range: keyword.text_range(),
                    code: DiagnosticCode::GuardAfterIf,
                    message: "a guard written after `if` is deprecated".to_owned(),
                    help: Some("write `where` instead of `if`".to_owned()),
                });
            }
        }
        USES_CLAUSE => {
            if let Some((keyword, uses)) = crate::rewrite::old_uses_clause(node) {
                let old = crate::rewrite::old_uses_text(node);
                error(
                    out,
                    keyword.text_range(),
                    DiagnosticCode::OldUseClause,
                    &format!("write `{uses}` instead of `{old}`"),
                );
            }
        }
        ENUM_DECL => {
            if let Some(list) = child_kind(node, VARIANT_LIST)
                && child_kind(&list, VARIANT).is_none()
            {
                error(
                    out,
                    name_or(node),
                    DiagnosticCode::EmptyEnum,
                    "an enum needs at least one variant",
                );
            }
        }
        IMPL_DECL => {
            if let Some((range, head)) = crate::rewrite::old_impl_head(node) {
                let text = node.text().to_string();
                let start = node.text_range().start();
                let old =
                    &text[usize::from(range.start() - start)..usize::from(range.end() - start)];
                let old = old.split_whitespace().collect::<Vec<_>>().join(" ");
                error(
                    out,
                    range,
                    DiagnosticCode::OldImplHead,
                    &format!("write `{head}` instead of `{old}`"),
                );
            }
        }
        HANDLER_DECL => {
            if let Some((implements, _, head)) = crate::rewrite::old_handler_head(node) {
                error(
                    out,
                    implements.text_range(),
                    DiagnosticCode::OldHandlerHead,
                    &format!("write `{head}` instead of `implements`"),
                );
            }
            missing_handler_bodies(node, out);
        }
        LAMBDA_EXPR => {
            if let Some((_, rewritten, head)) = crate::rewrite::old_lambda(node) {
                // A rewrite that spans lines is long; its parameter list is enough to show it.
                let shown = if rewritten.contains('\n') {
                    format!("{head} ...")
                } else {
                    rewritten
                };
                out.push(Diagnostic {
                    range: old_lambda_head(node),
                    code: DiagnosticCode::OldLambda,
                    message: "anonymous functions are written `|x| body`".to_owned(),
                    help: Some(format!("write `{shown}`")),
                });
            }
        }
        BLOCK_EXPR => {
            unused_lambdas(node, out);
            unused_local_fn(node, out);
        }
        LOCAL_FN => {
            local_fn_modifiers(node, out);
            // An attribute is already reported as one; what it would say on a top-level fn
            // (E1301 for `@export`) is not added.
            for child in node.children().filter(|c| c.kind() != ANNOTATION) {
                walk(&child, out);
            }
            return;
        }
        LOOP_PARAM => loop_param(node, out),
        UNDERSCORE_EXPR => error(
            out,
            node.text_range(),
            DiagnosticCode::PatternFormOutsidePattern,
            "`_` can only be used in patterns",
        ),
        REST_EXPR | SPREAD_ARG if node.first_child().is_none() => error(
            out,
            node.text_range(),
            DiagnosticCode::PatternFormOutsidePattern,
            "`..` without an expression can only be used in patterns",
        ),
        _ => {}
    }
    for child in node.children() {
        walk(&child, out);
    }
}

/// E1101 for an element of the parentheses of a loop expression that the parser read without a
/// name (`[fn.loop]`, `[diag.list]`). The message is what the parser expected at the element: a
/// name, or `:` after a name. The help writes the element as a named one: a name alone is the
/// shorthand `i:`, and anything else gets the placeholder `name:`, which is not a guess from the
/// element. A type name followed by `[` as the initial value (`xs: List[Int]`) is a type written
/// where the value goes: the parser stopped at `[`, and the help is the one of E2106.
fn loop_param(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let name = node
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == LOWER_NAME);
    if let Some(name) = name {
        if let Some(brackets) = child_kind(node, ERROR) {
            let start = brackets.text_range().start();
            let bracket = TextRange::at(start, TextSize::of("["));
            out.push(Diagnostic {
                range: bracket,
                code: DiagnosticCode::ExpectedToken,
                message: "expected `)`".to_owned(),
                help: Some(loop_init_type_help(name.text())),
            });
        }
        return;
    }
    let Some(element) = node.children().next() else {
        return;
    };
    let text = element.text().to_string();
    let first = element.first_token().filter(|t| t.kind() == LOWER_NAME);
    let (range, message) = match &first {
        Some(t) => {
            let mut next = t.next_token();
            while let Some(tok) = next.as_ref().filter(|tok| tok.kind().is_trivia()) {
                next = tok.next_token();
            }
            let range = next.map_or(TextRange::empty(t.text_range().end()), |tok| {
                tok.text_range()
            });
            (range, "expected `:`")
        }
        None => (element.text_range(), "expected parameter name"),
    };
    let help = if element.kind() == NAME_REF && first.is_some() {
        format!("write `{text}:` to start `{text}` from the value of `{text}`")
    } else {
        format!("give it a name: `name: {text}`")
    };
    out.push(Diagnostic {
        range,
        code: DiagnosticCode::ExpectedToken,
        message: message.to_owned(),
        help: Some(help),
    });
}

/// The help of E2106 and E1101 for a type written as the initial value of the parameter `name`
/// of a loop expression (`[diag.list]`).
pub fn loop_init_type_help(name: &str) -> String {
    format!(
        "the parentheses of `loop` take initial values; the type of `{name}` is inferred from its initial value"
    )
}

/// From `fn` to the end of the parameter list of the old form of an anonymous function.
fn old_lambda_head(node: &SyntaxNode) -> TextRange {
    let start = node.text_range().start();
    let end =
        child_kind(node, PARAM_LIST).map_or(node.text_range().end(), |l| l.text_range().end());
    TextRange::new(start, end)
}

/// E1112: the value of an anonymous function written as a statement before the last one is
/// discarded (`[fn.block]`). A line that starts with `||` starts such a function (`[lex.continuation]`),
/// so the help names the way to continue a line with the logical or.
fn unused_lambdas(block: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let stmts: Vec<SyntaxNode> = block.children().filter(|n| n.kind() != ERROR).collect();
    let Some((_, init)) = stmts.split_last() else {
        return;
    };
    for stmt in init.iter().filter(|s| s.kind() == LAMBDA_EXPR) {
        out.push(Diagnostic {
            range: stmt.text_range(),
            code: DiagnosticCode::UnusedLambda,
            message: "this anonymous function is never used".to_owned(),
            help: crate::rewrite::starts_line_with_or(stmt)
                .then(|| crate::rewrite::OR_AT_LINE_START_HELP.to_owned()),
        });
    }
}

/// E1212 and E1213: what a top-level fn can have and a local fn cannot (`[fn.local]`). Each is
/// reported where it is written; type parameters are E1213, which names type parameters where
/// they cannot be written.
fn local_fn_modifiers(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let mut found: Vec<(TextRange, DiagnosticCode, &str)> = Vec::new();
    for element in node.children_with_tokens() {
        let (code, what) = match element.kind() {
            ANNOTATION => (
                DiagnosticCode::LocalFnModifier,
                "a local function cannot have attributes",
            ),
            PUB_KW => (
                DiagnosticCode::LocalFnModifier,
                "a local function cannot be `pub`",
            ),
            SUSPEND_KW => (
                DiagnosticCode::LocalFnModifier,
                "a local function cannot be `suspend`",
            ),
            TYPE_PARAM_LIST => (
                DiagnosticCode::MisplacedTypeParams,
                "a local function cannot have type parameters",
            ),
            _ => continue,
        };
        found.push((element.text_range(), code, what));
    }
    for (range, code, message) in found {
        out.push(Diagnostic {
            range,
            code,
            message: message.to_owned(),
            help: Some("remove it".to_owned()),
        });
    }
}

/// E1113: the right side of `x <- R` is not an effect name (`[grammar.lex]`). It is likely a
/// comparison with a negative value written without the space (`x <- 1` for `x < -1`), so the
/// help shows that comparison built from what was written.
fn effect_alias(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let path = child_kind(node, PATH);
    let rest = child_kind(node, ERROR);
    let operand = node
        .children()
        .find(|c| !matches!(c.kind(), PATH | TYPE_ARG_LIST | ERROR));
    let range = match (path, rest, operand) {
        (Some(path), Some(rest), _) => path.text_range().cover(rest.text_range()),
        (None, _, Some(operand)) => operand.text_range(),
        // A missing right side is reported by the parser.
        _ => return,
    };
    let name = node
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == LOWER_NAME)
        .map(|t| t.text().to_owned())
        .unwrap_or_default();
    let start = node.text_range().start();
    let text = node.text().to_string();
    let right = &text[usize::from(range.start() - start)..usize::from(range.end() - start)];
    out.push(Diagnostic {
        range,
        code: DiagnosticCode::LeftArrow,
        message: "the right side of `<-` must be an effect".to_owned(),
        help: Some(format!(
            "`x <- E` binds an effect; to compare with a negative value, write `{name} < -{right}`"
        )),
    });
}

/// E1214: a local fn as the last statement of its block is visible to nothing after it, so it
/// can never be called (`[fn.local]`).
fn unused_local_fn(block: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let Some(last) = block.children().filter(|n| n.kind() != ERROR).last() else {
        return;
    };
    if last.kind() != LOCAL_FN {
        return;
    }
    let name = last
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == LOWER_NAME);
    let (range, shown) = match &name {
        Some(name) => (name.text_range(), name.text().to_owned()),
        None => (last.text_range(), String::new()),
    };
    out.push(Diagnostic {
        range,
        code: DiagnosticCode::UnusedLocalFn,
        message: format!("local function `{shown}` is never called"),
        help: Some("call it after the declaration".to_owned()),
    });
}

/// Accepts only the expression shapes that correspond to spec 17.6 patterns.
fn binding_target(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let ok = match node.kind() {
        UNDERSCORE_EXPR | PATH_EXPR | UNIT_EXPR | LITERAL => true,
        // `self` and `Self` are not patterns (`[effect.handler]`).
        NAME_REF => !has_token(node, SELF_KW) && !has_token(node, SELF_TYPE_KW),
        // `-1` `-1.5`: a negative number is a pattern (spec 17.6).
        PREFIX_EXPR => {
            has_token(node, MINUS)
                && node.children().count() == 1
                // A LITERAL holds a number; strings are STRING.
                && node.first_child().is_some_and(|c| c.kind() == LITERAL)
        }
        STRING => node.children().all(|c| c.kind() != INTERP),
        TUPLE_EXPR | LIST_EXPR => {
            node.children().for_each(|c| binding_target(&c, out));
            true
        }
        // Only a name may follow `..`.
        REST_EXPR => match node.first_child() {
            None => true,
            Some(c) => c.kind() == NAME_REF && has_token(&c, LOWER_NAME),
        },
        // `Circle(radius:)` `User(name: n, ..)`. The callee must be a type reference.
        CALL_EXPR => {
            let mut children = node.children();
            let callee_ok = children.next().is_some_and(|c| c.kind() == PATH_EXPR);
            for args in children {
                for arg in args.children() {
                    match arg.kind() {
                        NAMED_ARG => arg.children().for_each(|c| binding_target(&c, out)),
                        // Only a bare `..` is a pattern; `..expr` is the partial update syntax.
                        SPREAD_ARG if arg.first_child().is_none() => {}
                        _ => binding_target(&arg, out),
                    }
                }
            }
            callee_ok
        }
        _ => false,
    };
    if !ok {
        error(
            out,
            node.text_range(),
            DiagnosticCode::InvalidBindingTarget,
            "invalid left-hand side of binding: expected a pattern",
        );
    }
}

/// Constraints that depend on where the fn is.
fn fn_decl(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let has_body = child_kind(node, BLOCK_EXPR).is_some();
    let owner = node
        .parent()
        .filter(|p| p.kind() == ITEM_LIST)
        .and_then(|list| list.parent())
        .map(|decl| decl.kind());
    match owner {
        // Top level.
        None => {
            // Built-in functions in the bundled core omit the body with `@intrinsic`. Name
            // resolution checks where they may appear.
            if !is_external(node) && !has_annotation(node, "intrinsic") {
                if !has_body {
                    error(
                        out,
                        name_or(node),
                        DiagnosticCode::MissingExternal,
                        "a function without a body must be `@external`",
                    );
                } else if has_token(node, SUSPEND_KW) {
                    error(
                        out,
                        name_or(node),
                        DiagnosticCode::MissingExternal,
                        "a top-level `suspend fn` must be `@external`",
                    );
                }
            }
        }
        Some(HANDLER_DECL) => {
            let typed = child_kind(node, PARAM_LIST)
                .into_iter()
                .flat_map(|list| list.children())
                .filter(|param| param.first_child().is_some());
            for param in typed {
                error(
                    out,
                    param.text_range(),
                    DiagnosticCode::TypedHandlerParam,
                    "handler operation parameters take their types from the effect",
                );
            }
            if !has_body {
                missing_body(node, out);
            }
        }
        Some(IMPL_DECL) => {
            for clause in node
                .children()
                .filter(|c| matches!(c.kind(), RET_TYPE | FAILS_CLAUSE | USES_CLAUSE))
            {
                error(
                    out,
                    clause.text_range(),
                    DiagnosticCode::SignatureInImpl,
                    "impl methods take their signature from the trait",
                );
            }
            if !has_body {
                missing_body(node, out);
            }
        }
        // A trait fn may omit the body.
        _ => {}
    }
}

/// The languages that `@external` and `@export` name (`[ext.decl]`): the language of the code
/// that is linked with, one per build target.
const EXTERNAL_LANGUAGES: [&str; 3] = ["js", "wasm", "c"];

/// The shape of a fn's `@external(language, "a")` and `@external(language, "a", "b")` (spec 12.1):
/// one or two strings after the language name, and one annotation per language.
fn fn_externals(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let mut seen: Vec<String> = Vec::new();
    for annotation in annotations(node, "external") {
        let args: Vec<SyntaxNode> = child_kind(&annotation, ANNOT_ARG_LIST)
            .into_iter()
            .flat_map(|list| list.children())
            .filter(|arg| arg.kind() == ANNOT_ARG)
            .collect();
        // Arguments that failed to parse already have a syntax diagnostic; do not pile on.
        if args
            .iter()
            .any(|arg| arg.descendants().any(|n| n.kind() == ERROR))
        {
            continue;
        }
        let Some((first, rest)) = args.split_first() else {
            error(
                out,
                annotation.text_range(),
                DiagnosticCode::MalformedAttributeArgs,
                "`@external` on a function needs a language and a name: `@external(js, \"name\")`",
            );
            continue;
        };
        let Some(language) = annot_name(first) else {
            error(
                out,
                first.text_range(),
                DiagnosticCode::MalformedAttributeArgs,
                "the first argument of `@external` must be a language name such as `js`",
            );
            continue;
        };
        if !EXTERNAL_LANGUAGES.contains(&language.as_str()) {
            error(
                out,
                first.text_range(),
                DiagnosticCode::UnknownExternalTarget,
                &format!(
                    "unknown language `{language}` in `@external`: expected `js`, `wasm` or `c`"
                ),
            );
        } else if seen.contains(&language) {
            error(
                out,
                first.text_range(),
                DiagnosticCode::DuplicateExternalTarget,
                &format!("more than one `@external` for language `{language}`"),
            );
        } else {
            seen.push(language);
        }
        for arg in rest {
            let message = match annot_string(arg) {
                Some(true) => continue,
                Some(false) => "string interpolation is not allowed in `@external`",
                None => "arguments after the language of `@external` must be strings",
            };
            error(
                out,
                arg.text_range(),
                DiagnosticCode::MalformedAttributeArgs,
                message,
            );
        }
        if !(1..=2).contains(&rest.len()) {
            error(
                out,
                annotation.text_range(),
                DiagnosticCode::MalformedAttributeArgs,
                &format!(
                    "`@external` takes one or two strings after the language, found {}",
                    rest.len()
                ),
            );
        }
    }
}

/// The place and the arguments of `@export(language, "name")` and
/// `@export(language, "interface", "name")` (spec 12.7). Unlike `@external`, a fn may have several
/// for the same language. On `js` the middle argument of the three-argument form is `"default"`
/// (spec 16.6.2).
fn export(annotation: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let on_fn_with_body = annotation.parent().is_some_and(|decl| {
        decl.kind() == FN_DECL
            && decl.parent().is_none_or(|p| p.kind() != ITEM_LIST)
            && child_kind(&decl, BLOCK_EXPR).is_some()
    });
    if !on_fn_with_body {
        error(
            out,
            annotation.text_range(),
            DiagnosticCode::MalformedAttributeArgs,
            "`@export` is written on a top-level fn with a body",
        );
        return;
    }
    let args: Vec<SyntaxNode> = child_kind(annotation, ANNOT_ARG_LIST)
        .into_iter()
        .flat_map(|list| list.children())
        .filter(|arg| arg.kind() == ANNOT_ARG)
        .collect();
    if args
        .iter()
        .any(|arg| arg.descendants().any(|n| n.kind() == ERROR))
    {
        return;
    }
    let malformed = |out: &mut Vec<Diagnostic>, range| {
        error(
            out,
            range,
            DiagnosticCode::MalformedAttributeArgs,
            "expected `@export(target, \"name\")`",
        );
    };
    let Some((first, rest)) = args.split_first() else {
        malformed(out, annotation.text_range());
        return;
    };
    let Some(language) = annot_name(first) else {
        malformed(out, first.text_range());
        return;
    };
    if !EXTERNAL_LANGUAGES.contains(&language.as_str()) {
        error(
            out,
            first.text_range(),
            DiagnosticCode::UnknownExternalTarget,
            &format!("unknown language `{language}` in `@export`: expected `js`, `wasm` or `c`"),
        );
    }
    let mut strings = true;
    for arg in rest {
        match annot_string(arg) {
            Some(true) => {}
            Some(false) => {
                strings = false;
                error(
                    out,
                    arg.text_range(),
                    DiagnosticCode::MalformedAttributeArgs,
                    "string interpolation is not allowed in `@export`",
                );
            }
            None => {
                strings = false;
                malformed(out, arg.text_range());
            }
        }
    }
    if !(1..=2).contains(&rest.len()) {
        malformed(out, annotation.text_range());
    } else if language == "c" && rest.len() == 2 {
        // `[language.native.export]` gives only `@export(c, "name")` a meaning.
        error(
            out,
            annotation.text_range(),
            DiagnosticCode::MalformedAttributeArgs,
            "on the native target, `@export` takes one name: `@export(c, \"name\")`",
        );
    } else if strings
        && language == "js"
        && let [name] = rest
        && string_value(name).as_deref() == Some("default")
    {
        // `(js, "default")` would be the default export itself, the object that the
        // three-argument form adds properties to.
        error(
            out,
            name.text_range(),
            DiagnosticCode::MalformedAttributeArgs,
            "on target `js`, the name `\"default\"` is the default export: write `@export(js, \"default\", \"name\")`",
        );
    } else if strings
        && language == "js"
        && let [interface, _] = rest
        && string_value(interface).as_deref() != Some("default")
    {
        error(
            out,
            interface.text_range(),
            DiagnosticCode::MalformedAttributeArgs,
            "on target `js`, the middle argument of `@export` must be `\"default\"`",
        );
    }
}

/// The text of a string argument without interpolation, as written (escapes are not decoded;
/// `"default"` has none).
fn string_value(arg: &SyntaxNode) -> Option<String> {
    let string = child_kind(arg, STRING)?;
    Some(
        string
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| t.kind() == STRING_TEXT)
            .map(|t| t.text().to_owned())
            .collect(),
    )
}

/// Whether the annotation's name (the token after `@`) is `name`.
fn is_named(annotation: &SyntaxNode, name: &str) -> bool {
    annotation
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == LOWER_NAME)
        .is_some_and(|t| t.text() == name)
}

/// The name of an annotation argument that is a bare name (`js`).
fn annot_name(arg: &SyntaxNode) -> Option<String> {
    if arg.first_child().is_some() || has_token(arg, COLON) {
        return None;
    }
    arg.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == LOWER_NAME)
        .map(|t| t.text().to_owned())
}

/// Whether the annotation argument is just a string: `Some(true)` without interpolation,
/// `Some(false)` with it, `None` if it is not a string.
fn annot_string(arg: &SyntaxNode) -> Option<bool> {
    if has_token(arg, LOWER_NAME) {
        return None;
    }
    let string = child_kind(arg, STRING)?;
    Some(child_kind(&string, INTERP).is_none())
}

fn missing_body(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    error(
        out,
        name_or(node),
        DiagnosticCode::MissingBody,
        "this function needs a body",
    );
}

fn is_external(node: &SyntaxNode) -> bool {
    has_annotation(node, "external")
}

/// Only a built-in handler (`@intrinsic`, `[kw.annotation]`) leaves out its body and the block of
/// its init. Elsewhere the missing `{` is reported as the parser reported it before it read
/// handlers without a body.
fn missing_handler_bodies(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let top = node.parent().is_none_or(|p| p.kind() != ITEM_LIST);
    if top && has_annotation(node, "intrinsic") {
        return;
    }
    let expected = |out: &mut Vec<Diagnostic>, end: TextSize| {
        error(
            out,
            TextRange::empty(end),
            DiagnosticCode::ExpectedToken,
            "expected `{`",
        );
    };
    let Some(list) = child_kind(node, ITEM_LIST) else {
        expected(out, node.text_range().end());
        return;
    };
    for init in list.children().filter(|c| c.kind() == HANDLER_INIT) {
        if child_kind(&init, BLOCK_EXPR).is_none() {
            expected(out, init.text_range().end());
        }
    }
}

fn has_annotation(node: &SyntaxNode, name: &str) -> bool {
    annotations(node, name).next().is_some()
}

fn annotations<'a>(node: &SyntaxNode, name: &'a str) -> impl Iterator<Item = SyntaxNode> + 'a {
    node.children()
        .filter(|c| c.kind() == ANNOTATION)
        .filter(move |a| {
            a.children_with_tokens()
                .filter_map(|e| e.into_token())
                .any(|t| t.kind() == LOWER_NAME && t.text() == name)
        })
}

fn child_kind(node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxNode> {
    node.children().find(|c| c.kind() == kind)
}

/// The range to report on. A whole declaration is long, so use its name token if it has one.
fn name_or(node: &SyntaxNode) -> TextRange {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| matches!(t.kind(), LOWER_NAME | TYPE_NAME | UPPER_NAME))
        .map_or(node.text_range(), |t| t.text_range())
}

fn has_token(node: &SyntaxNode, kind: SyntaxKind) -> bool {
    node.children_with_tokens().any(|t| t.kind() == kind)
}

fn error(out: &mut Vec<Diagnostic>, range: TextRange, code: DiagnosticCode, message: &str) {
    out.push(Diagnostic {
        range,
        code,
        message: message.to_owned(),
        help: None,
    });
}
