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
//! - Report a guard written after `if` instead of `where` (E1406).
//! - Report `pure` where it cannot be written (E5005).
//! - Report a uses clause on an `@external type` (E5007), with the type to wrap it in.
//! - Report an anonymous function written as a statement that is not the last of its block
//!   (E1112).
//! - Report what a local fn cannot have (E1212, E1213) and a local fn as the last statement of its
//!   block (E1214).
//! - Report an ensure statement or a `scoped with` as the last statement of its block (E1116,
//!   E1117).
//! - Report an element of the parentheses of a loop expression that is not a name followed by
//!   `:`, with the form to write (E1101, `[grammar.expr]`).
//! - Report `by` after a named item of a `with`, and `default` after the declaration of a label
//!   (E1101, `[effect.label]`), with the form to write.
//! - Report a default value of a parameter where it cannot be written (E1215), and every one
//!   without the feature `default-arguments` (E1101).
//! - Report brackets of type parameters or type arguments with nothing in them (E1101, E1102).

use rowan::{TextRange, TextSize};

use crate::SyntaxKind::*;
use crate::ast::{AstNode, EffectDecl, EnsureStmt, HandlerDecl, MemberSig, Supply, TypeDecl};
use crate::diagnostic::{Diagnostic, DiagnosticCode};
use crate::lexer::classify_word;
use crate::{SyntaxFeatures, SyntaxKind, SyntaxNode, SyntaxToken, Token};

/// `tokens` are the tokens of `src`, of which `root` was built, read with `features`.
pub(crate) fn validate(
    root: &SyntaxNode,
    src: &str,
    tokens: &[Token],
    features: SyntaxFeatures,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    walk(root, &mut diagnostics);
    if features.markup {
        markup(root, features, &mut diagnostics);
    }
    // Few files have such a word, and the tree takes much longer to go through than the tokens.
    let may_have_dyn_handler = |t: &Token| {
        matches!(t.kind, HANDLER_KW | WITH_KW | LAYER_KW)
            || (t.kind == LOWER_NAME && &src[t.range] == "provide")
    };
    if !features.dyn_handler && tokens.iter().any(may_have_dyn_handler) {
        disabled_dyn_handler(root, &mut diagnostics);
    }
    let may_have_scoped_with = |t: &Token| t.kind == LOWER_NAME && &src[t.range] == "scoped";
    if tokens.iter().any(may_have_scoped_with) {
        scoped_withs(root, features, &mut diagnostics);
    }
    if tokens.iter().any(|t| t.kind == EQ) {
        default_values(root, features, &mut diagnostics);
    }
    diagnostics
}

/// Each default value (Experimental `default-arguments`, `[fn.args]`). Without the feature, E1101 at
/// its `=`, where the list goes on or ends, and not E1215 (`[diag.list]`). With it, E1215 for one on
/// `self` or on what is not a parameter of a top-level fn: a field is a parameter of a constructor,
/// and a loop expression declares the names in its parentheses.
fn default_values(root: &SyntaxNode, features: SyntaxFeatures, out: &mut Vec<Diagnostic>) {
    let params = (root.descendants()).filter(|n| matches!(n.kind(), PARAM | FIELD | LOOP_PARAM));
    for param in params {
        let tokens = param.children_with_tokens().filter_map(|e| e.into_token());
        let Some(eq) = tokens.into_iter().find(|t| t.kind() == EQ) else {
            continue;
        };
        if !features.default_arguments {
            let closure = param.parent().and_then(|list| list.first_token());
            let message = match closure {
                Some(open) if open.kind() == PIPE => "expected `|`",
                _ => "expected `)`",
            };
            let code = DiagnosticCode::DisabledDefaultValue;
            error(out, eq.text_range(), code, message);
        } else if has_token(&param, SELF_KW) || !is_top_level_fn_param(&param) {
            let end = param.text_range().end();
            error(
                out,
                TextRange::new(eq.text_range().start(), end),
                DiagnosticCode::MisplacedDefaultValue,
                "a default value can be given only to a parameter of a top-level fn",
            );
        }
    }
}

/// Whether `param` is a parameter of a top-level fn: of an FN_DECL directly under the root, since
/// the fns of traits, impls and handlers are FN_DECLs too.
fn is_top_level_fn_param(param: &SyntaxNode) -> bool {
    (param.ancestors().nth(2)).is_some_and(|f| {
        f.kind() == FN_DECL && f.parent().is_some_and(|parent| parent.kind() == ROOT)
    })
}

/// What the grammar has only with the feature `dyn-handler` (`[effect.dyn-handler]`), in a module
/// that does not enable it: E1109 at `dyn`, at `provide` and at a static `handler` member
/// (`[diag.list]`). A member of a capability opened without parentheses is not a form of its own
/// there: its `(` is missing (E1101).
fn disabled_dyn_handler(root: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let mut disabled = |range, what: &str| {
        let message = format!("{what} is experimental");
        error(out, range, DiagnosticCode::DisabledDynHandler, &message);
    };
    let mut without_args = Vec::new();
    for node in root.descendants() {
        match node.kind() {
            DYN_MARK => disabled(node.text_range(), "`dyn handler`"),
            PROVIDE_EXPR => {
                if let Some(word) = node.first_token() {
                    disabled(word.text_range(), "`provide`");
                }
            }
            MEMBER_SIG if is_static_member(&node) => {
                disabled(name_or(&node), "a static `handler` member");
            }
            HANDLER_DECL if is_static_member(&node) => {
                disabled(name_or(&node), "a static `handler` member");
            }
            SUPPLY
                if child_kind(&node, CAP_MEMBER).is_some()
                    && child_kind(&node, ARG_LIST).is_none() =>
            {
                without_args.push(node.text_range().end());
            }
            _ => {}
        }
    }
    for end in without_args {
        let code = DiagnosticCode::ExpectedToken;
        error(out, TextRange::empty(end), code, "expected `(`");
    }
}

/// Each `scoped with` (Experimental `scoped-with`, `[fn.block]`): without the feature E1109 at
/// `scoped` (`[diag.list]`), and not E1117; with it E1117 for one that is the last statement of
/// its block, which has no body. Not for one without an item (E1101).
fn scoped_withs(root: &SyntaxNode, features: SyntaxFeatures, out: &mut Vec<Diagnostic>) {
    for node in root.descendants().filter(|n| n.kind() == SCOPED_WITH) {
        let Some(scoped) = node.first_token() else {
            continue;
        };
        if !features.scoped_with {
            let code = DiagnosticCode::DisabledScopedWith;
            let message = "`scoped with` is an experimental statement";
            error(out, scoped.text_range(), code, message);
        } else if node.next_sibling().is_none() && node.first_child().is_some() {
            out.push(Diagnostic {
                range: scoped.text_range(),
                code: DiagnosticCode::ScopedWithWithoutRest,
                message: "this `scoped with` has nothing after it".to_owned(),
                note: None,
                help: Some("write after it the statements that use what it opens".to_owned()),
            });
        }
    }
}

/// Whether the declaration (MEMBER_SIG) or the implementation (HANDLER_DECL) is that of a static
/// `handler` member.
fn is_static_member(node: &SyntaxNode) -> bool {
    if node.kind() == MEMBER_SIG {
        MemberSig::cast(node.clone()).is_some_and(|m| m.is_static())
    } else {
        HandlerDecl::cast(node.clone()).is_some_and(|h| h.is_static_member())
    }
}

/// Markup (experimental, `[grammar.markup]`): the names of tags and attributes are lower names
/// (E1503), an element is closed by its own name (E1502), and a hole without an expression has a
/// comment and is not the value of an attribute (E1102).
fn markup(root: &SyntaxNode, features: SyntaxFeatures, out: &mut Vec<Diagnostic>) {
    for node in root.descendants() {
        match node.kind() {
            MARKUP_ELEMENT | MARKUP_FRAGMENT => {
                let open = markup_name(&node);
                if let Some(tag) = &open {
                    markup_lower_name(tag, false, features, out);
                }
                markup_closed(&node, open, out);
            }
            MARKUP_ATTR => {
                if let Some(name) = markup_name(&node) {
                    markup_lower_name(&name, true, features, out);
                }
            }
            MARKUP_HOLE if node.children().next().is_none() => {
                let in_attribute = node.parent().is_some_and(|p| p.kind() == MARKUP_ATTR);
                let commented = node
                    .children_with_tokens()
                    .any(|e| matches!(e.kind(), COMMENT | DOC_COMMENT));
                if in_attribute || !commented {
                    out.push(Diagnostic {
                        range: node.text_range(),
                        code: DiagnosticCode::ExpectedNode,
                        message: "expected an expression in `{}`".into(),
                        note: None,
                        help: None,
                    });
                }
            }
            _ => {}
        }
    }
}

/// The name of a tag, of a closing tag or of an attribute.
fn markup_name(node: &SyntaxNode) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == MARKUP_NAME)
}

/// E1503 for the name of a tag or an attribute that is not a lower name.
fn markup_lower_name(
    name: &SyntaxToken,
    attribute: bool,
    features: SyntaxFeatures,
    out: &mut Vec<Diagnostic>,
) {
    let text = name.text();
    let kind = classify_word(text, features);
    if kind == Some(LOWER_NAME) {
        return;
    }
    let is_word = matches!(kind, None | Some(UNDERSCORE | TYPE_NAME | UPPER_NAME));
    let help = if !is_word {
        let what = if attribute { "parameter" } else { "fn" };
        // `Self_` is no lower name.
        let name = text.to_lowercase();
        Some(format!(
            "`{text}` is a reserved word; name the {what} `{name}_`"
        ))
    } else {
        let joined = text.replace('-', "_");
        (text.contains('-') && classify_word(&joined, features) == Some(LOWER_NAME))
            .then(|| format!("write `{joined}`"))
    };
    out.push(Diagnostic {
        range: name.text_range(),
        code: DiagnosticCode::MarkupName,
        message: if attribute {
            format!("attribute `{text}` is not a lower name: it is the name of a parameter")
        } else {
            format!("tag `{text}` is not a lower name")
        },
        note: None,
        help,
    });
}

/// E1502 for an element that is not closed, or that is closed by another name than `open`.
fn markup_closed(node: &SyntaxNode, open: Option<SyntaxToken>, out: &mut Vec<Diagnostic>) {
    let shown = |name: &Option<SyntaxToken>| {
        let name = name.as_ref().map_or("", |t| t.text());
        format!("`</{name}>`")
    };
    let (range, message) = match node.children().find(|c| c.kind() == MARKUP_CLOSE) {
        Some(close) => {
            let name = markup_name(&close);
            if name.as_ref().map(|t| t.text()) == open.as_ref().map(|t| t.text()) {
                return;
            }
            let message = format!("expected {}, found {}", shown(&open), shown(&name));
            (close.text_range(), message)
        }
        None => {
            if (node.children_with_tokens()).any(|e| e.kind() == MARKUP_SLASH_R_ANGLE) {
                return;
            }
            let start = node.text_range().start();
            let end = (open.as_ref()).map_or(start + TextSize::of('<'), |t| t.text_range().end());
            let range = TextRange::new(start, end);
            (range, "this element is not closed".to_owned())
        }
    };
    out.push(Diagnostic {
        range,
        code: DiagnosticCode::MarkupUnclosed,
        message,
        note: None,
        help: None,
    });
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
    if let Some(ensure) = EnsureStmt::cast(node.clone()) {
        let pattern = ensure.pattern();
        for child in node.children() {
            if pattern.as_ref().is_some_and(|p| *p.syntax() == child) {
                ensure_pattern(node, &child, out);
            } else {
                walk(&child, out);
            }
        }
        return;
    }
    match node.kind() {
        EFFECT_ALIAS => effect_alias(node, out),
        FN_DECL => {
            fn_decl(node, out);
            pure_mark(node, out);
            fn_externals(node, out);
        }
        ANNOTATION if is_named(node, "export") => export(node, out),
        TYPE_DECL => {
            type_decl(node, out);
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
                    message: "write `where` before a guard, not `if`".to_owned(),
                    note: None,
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
                    note: None,
                    help: Some(format!("write `{shown}`")),
                });
            }
        }
        BLOCK_EXPR => {
            unused_lambdas(node, out);
            unused_local_fn(node, out);
            ensure_without_rest(node, out);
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
        TYPE_PARAM_LIST | TYPE_ARG_LIST => empty_type_list(node, out),
        LOOP_PARAM => loop_param(node, out),
        WITH_BIND => named_by_item(node, out),
        EFFECT_LABEL => label_default(node, out),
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

/// Brackets hold at least one type parameter (E1101, `[grammar.decl]`) or type argument (E1102,
/// `[grammar.type]`). The parser reads an empty `[]` as a list without elements. The diagnostic is
/// at the `]`, where the element is expected; without a `]`, the missing `]` is the only one, and
/// the parser reports the element that is missing before a comma (`[,]`).
///
/// Not where the brackets themselves cannot be written, which has its own diagnostic: after the
/// name of a local fn (E1213) and in an initial value of a loop expression (an ERROR node, E1101).
fn empty_type_list(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    if node.first_child().is_some()
        || has_token(node, COMMA)
        || node
            .parent()
            .is_some_and(|p| matches!(p.kind(), LOCAL_FN | ERROR))
    {
        return;
    }
    let Some(close) = node.last_token().filter(|t| t.kind() == R_BRACK) else {
        return;
    };
    let (code, message) = if node.kind() == TYPE_PARAM_LIST {
        let code = DiagnosticCode::ExpectedToken;
        (code, "expected type parameter name")
    } else {
        (DiagnosticCode::ExpectedNode, "expected type")
    };
    error(out, close.text_range(), code, message);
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
                note: None,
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
        note: None,
        help: Some(help),
    });
}

/// E1101 for `by` after a named item of a `with` (`x = AuditLog by FileLog`, `[effect.label]`): the
/// parser read the item as if it could be named. The message is what follows a named item. The
/// help binds the source, when it can be bound (`x = FileLog`); a capability already has a name.
fn named_by_item(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let Some(item) = child_kind(node, WITH_BY) else {
        return;
    };
    let word = |node: &SyntaxNode| {
        node.children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == LOWER_NAME)
    };
    let Some(by) = word(&item) else {
        return;
    };
    let source = item.children().filter_map(Supply::cast).nth(1);
    let help = word(node)
        .zip(source)
        .map(|(name, source)| format!("write `{} = {}`", name.text(), source.syntax().text()));
    let in_parens = node.parent().is_some_and(|with| has_token(&with, L_PAREN));
    out.push(Diagnostic {
        range: by.text_range(),
        code: DiagnosticCode::ExpectedToken,
        message: format!("expected `{}`", if in_parens { ")" } else { "{" }),
        note: None,
        help,
    });
}

/// E1101 for `default` after the declaration of a label (`effect DebugLog of Console default`,
/// `[effect.label]`).
fn label_default(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let Some(word) = node
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == LOWER_NAME)
        .find(|t| t.text() == "default")
    else {
        return;
    };
    let base: String = node
        .children()
        .filter(|c| matches!(c.kind(), PATH | TYPE_ARG_LIST))
        .map(|c| c.text().to_string())
        .collect();
    let label = node
        .parent()
        .and_then(EffectDecl::cast)
        .and_then(|e| e.name());
    out.push(Diagnostic {
        range: word.text_range(),
        code: DiagnosticCode::ExpectedToken,
        message: "expected newline after declaration".to_owned(),
        note: None,
        help: label.map(|label| {
            let label = label.text();
            format!(
                "remove `default`, and write `{label} by {base}` in the `with` that provides `{base}`"
            )
        }),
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
            note: None,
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
            note: None,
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
        note: None,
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
        note: None,
        help: Some("call it after the declaration".to_owned()),
    });
}

/// E1116: an ensure statement as the last statement of its block has no rest (`[fn.ensure]`), at
/// `ensure`. Not one without `instead` or its block (E1101), which is not written to its end, nor
/// one without the feature (E1109). An error in its head does not matter.
fn ensure_without_rest(block: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let Some(last) = block.children().last().filter(|n| n.kind() == ENSURE_STMT) else {
        return;
    };
    let complete = has_token(&last, INSTEAD_KW)
        && last
            .children()
            .last()
            .is_some_and(|b| b.kind() == BLOCK_EXPR);
    if let Some(ensure) = last
        .first_token()
        .filter(|t| t.kind() == ENSURE_KW && complete)
    {
        out.push(Diagnostic {
            range: ensure.text_range(),
            code: DiagnosticCode::EnsureWithoutRest,
            message: "this `ensure` has nothing after it".to_owned(),
            note: None,
            help: Some(
                "write after it the statements that run when the condition holds".to_owned(),
            ),
        });
    }
}

/// E1111 for the parts of the left side of an ensure statement that are not patterns
/// (`[grammar.expr]`). Not without the feature, where the statement is E1109 as a whole.
fn ensure_pattern(ensure: &SyntaxNode, pattern: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    if !has_token(ensure, ENSURE_KW) {
        return;
    }
    let reported = out.len();
    binding_target(pattern, out);
    for d in &mut out[reported..] {
        d.code = DiagnosticCode::InvalidEnsurePattern;
    }
}

/// Whether an expression has the shape of a pattern (spec 17.6), apart from the expressions in it.
pub fn has_pattern_shape(node: &SyntaxNode) -> bool {
    match node.kind() {
        UNDERSCORE_EXPR | PATH_EXPR | UNIT_EXPR | LITERAL | TUPLE_EXPR | LIST_EXPR => true,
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
        // Only a name may follow `..`.
        REST_EXPR => match node.first_child() {
            None => true,
            Some(c) => c.kind() == NAME_REF && has_token(&c, LOWER_NAME),
        },
        // Only a bare `..` is a pattern; `..expr` is the partial update syntax.
        SPREAD_ARG => node.first_child().is_none(),
        // `Circle(radius:)` `User(name: n, ..)`. The callee must be a type reference.
        CALL_EXPR => node.first_child().is_some_and(|c| c.kind() == PATH_EXPR),
        _ => false,
    }
}

/// Accepts only the expression shapes that correspond to spec 17.6 patterns.
fn binding_target(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    match node.kind() {
        TUPLE_EXPR | LIST_EXPR => node.children().for_each(|c| binding_target(&c, out)),
        CALL_EXPR => {
            for args in node.children().skip(1) {
                for arg in args.children() {
                    match arg.kind() {
                        NAMED_ARG => arg.children().for_each(|c| binding_target(&c, out)),
                        _ => binding_target(&arg, out),
                    }
                }
            }
        }
        _ => {}
    }
    if !has_pattern_shape(node) {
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
        // Top-level built-ins omit the body with `@intrinsic`. Name resolution
        // checks where they may appear.
        None if !is_external(node) && !has_annotation(node, "intrinsic") => {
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
        // A parameter of an operation of a handler is a pattern with an optional type, which the
        // type checker checks against the effect (`[effect.handler]`).
        Some(HANDLER_DECL | PROVIDE_EXPR) => {
            if !has_body && !is_delegated(node) {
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
            if !has_body && !is_delegated(node) {
                missing_body(node, out);
            }
        }
        // A trait fn may omit the body.
        _ => {}
    }
}

/// A type without fields is an `@external type` (E1204), which cannot have a uses clause (E5007,
/// `[ext.host-type]`). Both diagnostics of a type with one say how to bind it to the capability
/// with fields.
fn type_decl(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    // The parser has reported a clause without an effect.
    let bound = child_kind(node, USES_CLAUSE)
        .filter(|c| child_kind(c, EFFECT_SET).is_some_and(|e| !text_of(&e).is_empty()));
    if is_external(node) {
        let Some(clause) = bound else { return };
        let name = type_name(node);
        let effect = child_kind(&clause, EFFECT_SET).map_or_else(String::new, |e| text_of(&e));
        out.push(Diagnostic {
            range: clause.text_range(),
            code: DiagnosticCode::BoundExternalType,
            message: format!("host type `{name}` cannot have a `uses` clause"),
            note: Some(format!(
                "the host makes its values, so they do not record a capability of `{effect}`"
            )),
            help: Some(format!(
                "declare the host type without `uses`, and wrap it: `pub opaque {}`",
                wrapping_type(node, &clause)
            )),
        });
        return;
    }
    // A built-in type of the bundled sources (`Bytes`) has no fields either; name resolution
    // checks where `@intrinsic` may appear.
    if child_kind(node, FIELD_LIST).is_some() || has_annotation(node, "intrinsic") {
        return;
    }
    let (message, help) = match bound {
        Some(clause) => (
            "a type with a `uses` clause needs fields",
            Some(format!(
                "write its fields: `{}`",
                wrapping_type(node, &clause)
            )),
        ),
        None => ("a type without fields must be `@external`", None),
    };
    out.push(Diagnostic {
        range: name_or(node),
        code: DiagnosticCode::MissingExternal,
        message: message.to_owned(),
        note: None,
        help,
    });
}

/// `type Handle(raw: RawHandle) uses Files` for the type `Handle` declared by `node`, with its type
/// parameters and its uses clause as written. The host type is given the parameters without their
/// bounds.
fn wrapping_type(node: &SyntaxNode, uses: &SyntaxNode) -> String {
    let name = type_name(node);
    let list = child_kind(node, TYPE_PARAM_LIST);
    let params = list.as_ref().map_or_else(String::new, text_of);
    let names: Vec<String> = list
        .iter()
        .flat_map(|l| l.children().filter(|p| p.kind() == TYPE_PARAM))
        .filter_map(|p| p.children_with_tokens().find_map(|e| e.into_token()))
        .map(|name| name.text().to_owned())
        .collect();
    let args = if names.is_empty() {
        String::new()
    } else {
        format!("[{}]", names.join(", "))
    };
    format!(
        "type {name}{params}(raw: Raw{name}{args}) {}",
        text_of(uses)
    )
}

fn type_name(node: &SyntaxNode) -> String {
    TypeDecl::cast(node.clone())
        .and_then(|t| t.name())
        .map_or_else(String::new, |name| name.text().to_owned())
}

fn text_of(node: &SyntaxNode) -> String {
    node.text().to_string().trim().to_owned()
}

/// `pure` is written only on an external function that is not a `suspend fn` (E5005, `[ext.decl]`).
fn pure_mark(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let Some(mark) = child_kind(node, PURE_MARK) else {
        return;
    };
    let message = if !is_external(node) || child_kind(node, BLOCK_EXPR).is_some() {
        "`pure` can only be written on an external function"
    } else if has_token(node, SUSPEND_KW) {
        "an external `suspend fn` cannot be `pure`"
    } else {
        return;
    };
    out.push(Diagnostic {
        range: mark.text_range(),
        code: DiagnosticCode::MisplacedPure,
        message: message.to_owned(),
        note: None,
        help: Some("remove `pure`".to_owned()),
    });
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

/// Whether the fn is `fn name by e` (`[trait.impl]`, `[effect.handler]`), which has no body.
fn is_delegated(node: &SyntaxNode) -> bool {
    child_kind(node, DELEGATION).is_some()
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
    if child_kind(node, DYN_MARK).is_some() {
        if child_kind(node, BLOCK_EXPR).is_none() {
            expected(out, node.text_range().end());
        }
        return;
    }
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
        note: None,
        help: None,
    });
}
