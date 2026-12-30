//! Declarations (spec 17.3).

use super::expressions::{block, cap_member_supply, expr, supply};
use super::types::{
    effect_type_args, effects_and_errors, fails_clause, old_uses_clause_on_next_line, path,
    ret_type, type_, uses_clause,
};
use super::{newlines_with_doc, param_list, pattern_param_list};
use crate::SyntaxKind::*;
use crate::diagnostic::DiagnosticCode;
use crate::parser::{Marker, Parser};

/// `{ import NL } { decl NL }`. A declaration not followed by a newline gets a diagnostic, and
/// the parser skips to the next declaration.
pub(crate) fn source_file(p: &mut Parser<'_>) {
    let root = p.start();
    let mut seen_decl = false;
    loop {
        let doc = newlines_with_doc(p);
        if p.at_eof() {
            if let Some(doc) = doc {
                doc.abandon(p);
            }
            break;
        }
        let m = doc.unwrap_or_else(|| p.start());
        if p.at(IMPORT_KW) {
            if seen_decl {
                p.error(
                    DiagnosticCode::ImportAfterDeclaration,
                    "imports must come before declarations",
                );
            }
            import(p, m);
        } else {
            seen_decl = true;
            decl(p, m);
        }
        if !p.at(NEWLINE) && !p.at_eof() && !p.at_line_start() {
            p.error(
                DiagnosticCode::ExpectedStatementEnd,
                "expected newline after declaration",
            );
            skip_to_decl(p);
        }
    }
    root.complete(p, ROOT);
}

/// `"import" module_path [ "." "{" import_item { "," import_item } "}" ]`
fn import(p: &mut Parser<'_>, m: Marker) {
    p.bump_kind(IMPORT_KW);
    if p.at(TYPE_NAME) {
        path(p);
    } else {
        p.err_recover(
            DiagnosticCode::ExpectedToken,
            "expected module path",
            &[NEWLINE],
        );
    }
    if p.at(DOT) && p.nth(1) == L_BRACE {
        let list = p.start();
        p.bump();
        super::delimited(p, L_BRACE, R_BRACE, |p| {
            if matches!(p.current(), LOWER_NAME | TYPE_NAME | UPPER_NAME) {
                p.bump();
            } else {
                p.err_recover(
                    DiagnosticCode::ExpectedToken,
                    "expected name to import",
                    &[COMMA, R_BRACE, NEWLINE],
                );
            }
        });
        list.complete(p, IMPORT_LIST);
    }
    m.complete(p, IMPORT);
}

/// `{ annotation NL } [ "pub" [ "opaque" ] ] item | impl_decl`
fn decl(p: &mut Parser<'_>, m: Marker) {
    let mut annotated = false;
    while p.at(AT) {
        annotated = true;
        let named = annotation(p);
        if named && !p.at_eof() && !p.eat(NEWLINE) && !p.at_line_start() {
            p.error(
                DiagnosticCode::ExpectedToken,
                "expected newline after annotation",
            );
        }
        while p.eat(NEWLINE) {}
    }
    let public = p.eat(PUB_KW);
    if p.at(OPAQUE_KW) {
        if !public {
            p.error(
                DiagnosticCode::MisplacedOpaque,
                "`opaque` must follow `pub`",
            );
        } else if !matches!(p.nth(1), TYPE_KW | ENUM_KW) {
            p.error(
                DiagnosticCode::MisplacedOpaque,
                "`opaque` can only be used on `type` and `enum`",
            );
        }
        p.bump();
    }
    if p.at(IMPL_KW) && (public || annotated) {
        p.error(
            DiagnosticCode::ModifierOnImpl,
            "`impl` cannot have `pub` or annotations",
        );
    }
    // `pure` is a node of its own, so that the name of the fn is still the only name token of the
    // declaration.
    if p.at_pure_fn() {
        let mark = p.start();
        p.bump();
        mark.complete(p, PURE_MARK);
    }
    match p.current() {
        _ if p.at_dyn_handler() || p.at_suspend_dyn_handler() => dyn_handler_decl(p, m, false),
        FN_KW | SUSPEND_KW => fn_decl(p, m, false),
        TYPE_KW => type_decl(p, m),
        ERROR_KW => error_decl(p, m),
        ENUM_KW => enum_decl(p, m),
        CONST_KW => const_decl(p, m),
        EFFECT_KW => effect_decl(p, m),
        HANDLER_KW if p.at_handler_without_dyn() => {
            p.error_with_help(
                "expected `dyn` before `handler`",
                "write `dyn handler`, which has `->` before its effects",
            );
            // The declaration is read as a `dyn handler`, whose mark is empty.
            p.start().complete(p, DYN_MARK);
            dyn_handler_decl(p, m, false);
        }
        HANDLER_KW => handler_decl(p, m),
        LAYER_KW => layer_decl(p, m),
        TRAIT_KW => trait_decl(p, m),
        IMPL_KW => impl_decl(p, m),
        _ => {
            p.error(DiagnosticCode::ExpectedNode, "expected declaration");
            if !p.at_eof() {
                skip_to_decl(p);
            }
            m.complete(p, ERROR);
        }
    }
}

/// `"@" lower_name [ "(" annot_arg { "," annot_arg } ")" ]`
///
/// `annot_arg = lower_name | literal | lower_name ":" literal | qualified`
///
/// `qualified = type_name { "." type_name } "." lower_name`. Validation checks that only `@entry`
/// takes one.
///
/// Returns `true` if there is a name. Without one, the caller should not add more diagnostics.
pub(crate) fn annotation(p: &mut Parser<'_>) -> bool {
    let m = p.start();
    p.bump_kind(AT);
    let named = p.expect(LOWER_NAME);
    if p.at(L_PAREN) {
        let args = p.start();
        super::delimited(p, L_PAREN, R_PAREN, |p| {
            let arg = p.start();
            if p.at(LOWER_NAME) {
                p.bump();
                if p.eat(COLON) {
                    annot_literal(p);
                }
            } else if p.at(TYPE_NAME) {
                annot_path(p);
            } else {
                annot_literal(p);
            }
            arg.complete(p, ANNOT_ARG);
        });
        args.complete(p, ANNOT_ARG_LIST);
    }
    m.complete(p, ANNOTATION);
    named
}

/// `Http.Server.serve`: type names joined by `.`, then a lower name.
fn annot_path(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump_kind(TYPE_NAME);
    loop {
        if !p.at(DOT) {
            p.error(
                DiagnosticCode::ExpectedToken,
                "expected `.` and a function name after the module path",
            );
            break;
        }
        p.bump();
        if p.eat(TYPE_NAME) {
            continue;
        }
        p.expect(LOWER_NAME);
        break;
    }
    m.complete(p, ANNOT_PATH);
}

fn annot_literal(p: &mut Parser<'_>) {
    if matches!(p.current(), INT | FLOAT | STRING_QUOTE | TRIPLE_QUOTE) {
        super::literal(p, |p| {
            super::expressions::expr(p);
        });
    } else {
        p.err_recover(
            DiagnosticCode::ExpectedToken,
            "expected name or literal",
            &[COMMA, R_PAREN, NEWLINE],
        );
    }
}

/// Reads at least one token and stops before the next declaration at the start of a line, or
/// before the end of the input.
fn skip_to_decl(p: &mut Parser<'_>) {
    let m = p.start();
    while !p.at_eof() {
        p.bump();
        if p.at_decl_start() {
            break;
        }
    }
    m.complete(p, ERROR);
}

/// `effect_ref { "+" effect_ref }` after the `:` of a handler or a handler member, with
/// `effect_ref = type_ref [ "[" type { "," type } "]" ]` (`[grammar.decl]`). Each effect is a
/// HANDLER_EFFECT.
fn handler_effects(p: &mut Parser<'_>) {
    loop {
        if p.at(TYPE_NAME) {
            let c = p.start();
            path(p);
            effect_type_args(p);
            c.complete(p, HANDLER_EFFECT);
        } else {
            p.expect(TYPE_NAME);
            return;
        }
        if !p.eat(PLUS) {
            return;
        }
    }
}

/// `[ "pure" ] [ "suspend" ] "fn" lower_name [ type_params ] "(" [ params ] ")" [ signature ] [ block ]`
///
/// `signature = [ "->" type [ "fails" error_set ] ] [ "uses" effect_set ]`
///
/// With `patterns` (an fn in an impl or a handler), each parameter is a pattern with an optional
/// type (`pat_param`, `[fn.decl]`); otherwise it is a name (`param`). `pure` is read by [`decl`],
/// since only a top-level fn has it. An fn in an impl or a handler can also be a delegation,
/// `"fn" lower_name "by" expr`.
fn fn_decl(p: &mut Parser<'_>, m: Marker, patterns: bool) {
    fn_head_and_body(p, patterns);
    m.complete(p, FN_DECL);
}

/// The part of a fn from `suspend` to its body, shared by top-level and local fns and the fns of
/// impls and handlers (with `patterns`, as in [`fn_decl`]). Returns whether there is a body.
pub(super) fn fn_head_and_body(p: &mut Parser<'_>, patterns: bool) -> bool {
    p.eat(SUSPEND_KW);
    p.expect(FN_KW);
    decl_name(p, LOWER_NAME);
    if p.at(L_BRACK) {
        type_param_list(p);
    }
    if p.at(L_PAREN) {
        if patterns {
            pattern_param_list(p);
        } else {
            param_list(p);
        }
    } else if patterns && p.at_contextual_kw("by") {
        // `fn name by e` (`[effect.handler]`, `[trait.impl]`): no parameters and no body.
        let by = p.start();
        p.bump();
        expr(p);
        by.complete(p, DELEGATION);
        return false;
    } else {
        p.expect(L_PAREN);
    }
    if p.at(THIN_ARROW) {
        ret_type(p);
    } else if p.at_contextual_kw("fails") {
        p.error(
            DiagnosticCode::ExpectedToken,
            "expected `->` before `fails`",
        );
    }
    if !effects_and_errors(p) {
        old_uses_clause_on_next_line(p);
    }
    if p.at(L_BRACE) {
        block(p);
        return true;
    }
    false
}

/// `"[" type_param { "," type_param } "]"`．`type_param = ( upper_name | type_name ) [ ":" bound { "+" bound } ]`
fn type_param_list(p: &mut Parser<'_>) {
    let m = p.start();
    super::delimited(p, L_BRACK, R_BRACK, |p| {
        let param = p.start();
        // A type parameter is an uppercase name or a type name (spec 2.3).
        if !p.eat(UPPER_NAME) && !p.eat(TYPE_NAME) {
            p.err_recover(
                DiagnosticCode::ExpectedToken,
                "expected type parameter name",
                &[COLON, COMMA, R_BRACK, NEWLINE],
            );
        }
        if p.eat(COLON) {
            loop {
                if p.at(TYPE_NAME) {
                    path(p);
                } else {
                    p.expect(TYPE_NAME);
                }
                if !p.eat(PLUS) {
                    break;
                }
            }
        }
        param.complete(p, TYPE_PARAM);
    });
    m.complete(p, TYPE_PARAM_LIST);
}

/// `"type" type_name [ type_params ] [ "(" [ fields ] ")" ] [ "uses" effect_ref ] [ derive ]`
fn type_decl(p: &mut Parser<'_>, m: Marker) {
    p.bump_kind(TYPE_KW);
    decl_name(p, TYPE_NAME);
    if p.at(L_BRACK) {
        type_param_list(p);
    }
    if p.at(L_PAREN) {
        field_list(p);
    }
    bound_clause(p);
    derive_clause(p);
    m.complete(p, TYPE_DECL);
}

/// `"error" type_name [ "(" [ fields ] ")" ] [ derive ]`
fn error_decl(p: &mut Parser<'_>, m: Marker) {
    p.bump_kind(ERROR_KW);
    decl_name(p, TYPE_NAME);
    if p.at(L_PAREN) {
        field_list(p);
    }
    derive_clause(p);
    m.complete(p, ERROR_DECL);
}

/// `"enum" type_name [ type_params ] [ "uses" effect_ref ] "{" variant { sep variant } "}"
/// [ derive ]`．`sep = "," | NL`
fn enum_decl(p: &mut Parser<'_>, m: Marker) {
    p.bump_kind(ENUM_KW);
    decl_name(p, TYPE_NAME);
    if p.at(L_BRACK) {
        type_param_list(p);
    }
    bound_clause(p);
    if p.at(L_BRACE) {
        variant_list(p);
    } else {
        p.expect(L_BRACE);
    }
    derive_clause(p);
    m.complete(p, ENUM_DECL);
}

fn variant_list(p: &mut Parser<'_>) {
    let list = p.start();
    p.bump_kind(L_BRACE);
    separated_items(p, "variants", |p, m| {
        while p.at(AT) {
            annotation(p);
            while p.eat(NEWLINE) {}
        }
        if matches!(p.current(), LOWER_NAME | UPPER_NAME) {
            // Only the name class differs. Report it and read it as a variant.
            p.error(
                DiagnosticCode::ExpectedToken,
                "expected variant name (a type name)",
            );
            p.bump();
            if p.at(L_PAREN) {
                variant_fields(p);
            }
            m.complete(p, VARIANT);
            return;
        }
        if !p.at(TYPE_NAME) {
            m.abandon(p);
            p.err_recover(
                DiagnosticCode::ExpectedToken,
                "expected variant name",
                &[COMMA, R_BRACE, NEWLINE],
            );
            return;
        }
        p.bump();
        if p.at(L_PAREN) {
            variant_fields(p);
        }
        m.complete(p, VARIANT);
    });
    p.expect(R_BRACE);
    list.complete(p, VARIANT_LIST);
}

/// Reads elements separated by commas or newlines, from right after `{` up to before `}`.
///
/// `item` reads each element. The marker it gets is opened at the doc comment's position, so the
/// element node is completed with it. Does not consume `}`.
pub(crate) fn separated_items(
    p: &mut Parser<'_>,
    what: &str,
    mut item: impl FnMut(&mut Parser<'_>, Marker),
) {
    loop {
        let doc = newlines_with_doc(p);
        if p.at(R_BRACE) || p.at_eof() || (p.at_decl_start() && !at_annotated_variant(p)) {
            if let Some(doc) = doc {
                doc.abandon(p);
            }
            break;
        }
        let m = doc.unwrap_or_else(|| p.start());
        let before = p.position();
        item(p, m);
        if p.position() == before {
            // Not even one token was read. Skip that token to make progress.
            let e = p.start();
            p.bump();
            e.complete(p, ERROR);
            continue;
        }
        if p.eat(COMMA) || matches!(p.current(), NEWLINE | R_BRACE | EOF) || p.at_line_start() {
            continue;
        }
        p.error(
            DiagnosticCode::ExpectedToken,
            format!("expected `,` or newline between {what}"),
        );
        let e = p.start();
        while !matches!(p.current(), NEWLINE | R_BRACE | EOF) && !p.at_decl_start() {
            p.bump();
        }
        e.complete(p, ERROR);
    }
}

/// At attributes followed, across newlines, by a type name: the start of a variant
/// (`variant = { annotation } type_name ...`, `[grammar.decl]`), not of the next declaration. An
/// enum missing its `}` before `@test fn` still ends there. It reads with [`Parser::peek`], since
/// the arguments of an attribute may be longer than the parser's fuel.
fn at_annotated_variant(p: &Parser<'_>) -> bool {
    let mut n = 0;
    while p.peek(n) == AT {
        n += 1;
        if p.peek(n) != LOWER_NAME {
            return false;
        }
        n += 1;
        if p.peek(n) == L_PAREN {
            let mut depth = 0usize;
            loop {
                match p.peek(n) {
                    L_PAREN => depth += 1,
                    R_PAREN => depth -= 1,
                    NEWLINE | EOF => return false,
                    _ => {}
                }
                n += 1;
                if depth == 0 {
                    break;
                }
            }
        }
        while p.peek(n) == NEWLINE {
            n += 1;
        }
    }
    n > 0 && p.peek(n) == TYPE_NAME
}

/// FIELD_LIST if named, TUPLE_FIELD_LIST if unnamed; mixing them is E1202.
fn variant_fields(p: &mut Parser<'_>) {
    let m = p.start();
    let mut named = None;
    super::delimited(p, L_PAREN, R_PAREN, |p| {
        let is_named = p.at(AT) || (p.at(LOWER_NAME) && p.nth(1) == COLON);
        if *named.get_or_insert(is_named) != is_named {
            p.error(
                DiagnosticCode::MixedVariantFields,
                "a variant cannot mix named and positional fields",
            );
        }
        if is_named {
            field(p);
        } else {
            type_(p);
        }
    });
    m.complete(
        p,
        if named == Some(true) {
            FIELD_LIST
        } else {
            TUPLE_FIELD_LIST
        },
    );
}

/// `"(" [ field { "," field } ] ")"`
fn field_list(p: &mut Parser<'_>) {
    let m = p.start();
    super::delimited(p, L_PAREN, R_PAREN, field);
    m.complete(p, FIELD_LIST);
}

/// `{ annotation } lower_name ":" type`
fn field(p: &mut Parser<'_>) {
    let m = p.start();
    while p.at(AT) {
        annotation(p);
    }
    if !p.at(LOWER_NAME) {
        p.err_recover(
            DiagnosticCode::ExpectedToken,
            "expected field name",
            &[COMMA, R_PAREN, NEWLINE],
        );
        m.complete(p, FIELD);
        return;
    }
    p.bump();
    // Read a type even without `:` if one follows.
    if p.expect(COLON) || at_type_start(p) {
        type_(p);
    }
    super::default_value(p);
    m.complete(p, FIELD);
}

/// `"uses" effect_ref` of a capability-bound type (`[type.rules]`), as a USES_CLAUSE.
fn bound_clause(p: &mut Parser<'_>) {
    if p.at_contextual_kw("uses") {
        uses_clause(p);
    }
}

/// `"derive" type_ref { "," type_ref }`. May be written on the next line.
///
/// Comment-only lines and blank lines in between are skipped (spec 2.5). A doc comment in between
/// opens the node at its position, as for declarations, so `sink` puts it inside DERIVE_CLAUSE.
fn derive_clause(p: &mut Parser<'_>) {
    let mut newlines = 0;
    while p.nth(newlines) == NEWLINE {
        newlines += 1;
    }
    if !p.nth_at_contextual_kw(newlines, "derive") {
        return;
    }
    let m = newlines_with_doc(p).unwrap_or_else(|| p.start());
    p.bump();
    loop {
        if p.at(TYPE_NAME) {
            path(p);
        } else {
            p.expect(TYPE_NAME);
        }
        if !p.eat(COMMA) {
            break;
        }
    }
    m.complete(p, DERIVE_CLAUSE);
}

/// On a different token, reports a diagnostic and, unless the declaration continues, wraps it in
/// ERROR and skips it.
fn decl_name(p: &mut Parser<'_>, kind: crate::SyntaxKind) {
    if p.eat(kind) {
        return;
    }
    p.err_recover(
        DiagnosticCode::ExpectedToken,
        format!("expected {}", kind.describe()),
        &[L_PAREN, L_BRACK, L_BRACE, NEWLINE],
    );
}

fn at_type_start(p: &Parser<'_>) -> bool {
    matches!(
        p.current(),
        TYPE_NAME | UPPER_NAME | SELF_TYPE_KW | L_PAREN | FN_KW
    )
}

/// `"const" upper_name [ ":" type ] "=" expr`
fn const_decl(p: &mut Parser<'_>, m: Marker) {
    p.bump_kind(CONST_KW);
    decl_name(p, UPPER_NAME);
    if p.eat(COLON) {
        type_(p);
    }
    if p.expect(EQ) || !matches!(p.current(), NEWLINE | EOF) {
        expr(p);
    }
    m.complete(p, CONST_DECL);
}

/// `"effect" type_name [ type_params ] "{" { effect_member NL } "}"` with
/// `effect_member = op_sig | member_sig`, or a label
/// `"effect" type_name "of" type_ref [ "[" type { "," type } "]" ]`. `default` after a label is
/// read into the EFFECT_LABEL, and validation reports it (E1101, `[diag.list]`).
fn effect_decl(p: &mut Parser<'_>, m: Marker) {
    p.bump_kind(EFFECT_KW);
    decl_name(p, TYPE_NAME);
    if p.at_contextual_kw("of") {
        let c = p.start();
        p.bump();
        if p.at(TYPE_NAME) {
            path(p);
            effect_type_args(p);
        } else {
            p.expect(TYPE_NAME);
        }
        if p.at_contextual_kw("default") {
            p.bump();
        }
        c.complete(p, EFFECT_LABEL);
        m.complete(p, EFFECT_DECL);
        return;
    }
    if p.at(L_BRACK) {
        type_param_list(p);
    }
    item_list_in(p, true, |p, m| {
        let at_member = p.at(HANDLER_KW)
            || (p.at(SUSPEND_KW) && p.nth(1) == HANDLER_KW)
            || p.at_dyn_handler()
            || p.at_suspend_dyn_handler();
        if at_member {
            member_sig(p, m);
            return;
        }
        if !matches!(p.current(), FN_KW | SUSPEND_KW) {
            item_error(
                p,
                m,
                "expected operation (`fn`) or handler member (`handler`)",
            );
            return;
        }
        op_sig(p, m);
    });
    m.complete(p, EFFECT_DECL);
}

/// `[ "suspend" ] "handler" type_name "(" [ params ] ")" ":" effect_ref { "+" effect_ref }
/// [ "fails" error_set ]`, a handler member (`[effect.decl]`).
///
/// Experimental `dyn-handler` (`[effect.dyn-handler]`): `"handler" type_name ":" effects`, a static
/// member, and `[ "suspend" ] "dyn" "handler" type_name "(" [ params ] ")" "->" effects
/// [ "fails" error_set ]`, a dynamic one.
///
/// A uses clause is read as for an operation (`effects_and_errors`); validation reports it.
fn member_sig(p: &mut Parser<'_>, m: Marker) {
    let suspend = p.eat(SUSPEND_KW);
    let dynamic = dyn_mark(p);
    p.expect(HANDLER_KW);
    decl_name(p, TYPE_NAME);
    if p.at(L_PAREN) {
        param_list(p);
    } else if suspend || dynamic || !matches!(p.current(), COLON | THIN_ARROW) {
        p.expect(L_PAREN);
    }
    if before_effects(p, dynamic) || p.at(TYPE_NAME) {
        handler_effects(p);
    }
    effects_and_errors(p);
    m.complete(p, MEMBER_SIG);
}

/// `[ "suspend" ] "fn" lower_name [ type_params ] "(" [ params ] ")" "->" type [ "fails" error_set ]`
///
/// Type parameters are only allowed on built-in effects (spec 8.1); the type checker reports E1213.
/// A uses clause is read too, and validation reports it over the clause (E1211, like E1210 for
/// impl fns), so that the `{` or newline after it does not pile up syntax errors.
fn op_sig(p: &mut Parser<'_>, m: Marker) {
    p.eat(SUSPEND_KW);
    p.expect(FN_KW);
    decl_name(p, LOWER_NAME);
    if p.at(L_BRACK) {
        type_param_list(p);
    }
    if p.at(L_PAREN) {
        param_list(p);
    } else {
        p.expect(L_PAREN);
    }
    if p.at(THIN_ARROW) {
        ret_type(p);
    } else {
        p.expect(THIN_ARROW);
    }
    if !effects_and_errors(p) {
        old_uses_clause_on_next_line(p);
    }
    m.complete(p, OP_SIG);
}

/// `"handler" type_name [ type_params ] [ "(" [ fields ] ")" ] ":" effect_ref { "+" effect_ref }
/// "{" { handler_item NL } "}"`
///
/// Type parameters are read on an inner handler too; the type checker reports them (E1213).
///
/// The body, and the block of init, are left out only in a built-in handler (`@intrinsic`).
///
/// `handler_item = "init" [ "(" [ params ] ")" ] block | "release" block
///               | [ "suspend" ] "fn" lower_name "(" [ pat_param { "," pat_param } ] ")" block
///               | handler_decl`
fn handler_decl(p: &mut Parser<'_>, m: Marker) {
    p.bump_kind(HANDLER_KW);
    decl_name(p, TYPE_NAME);
    if p.at(L_BRACK) {
        type_param_list(p);
    }
    if p.at(L_PAREN) {
        field_list(p);
    }
    // Without `:`, the old `implements` (E1403, reported by validation) or a following type name
    // is still read as the effect.
    if p.at_contextual_kw("implements") {
        p.bump();
        handler_effects(p);
    } else if before_effects(p, false) || p.at(TYPE_NAME) {
        handler_effects(p);
    }
    // A built-in handler (`@intrinsic`) has no body; validation reports a missing body elsewhere
    // as before (`[kw.annotation]`).
    if matches!(p.current(), NEWLINE | EOF | R_BRACE) {
        m.complete(p, HANDLER_DECL);
        return;
    }
    handler_items(p, HandlerItems::Handler);
    m.complete(p, HANDLER_DECL);
}

/// Where a list of the items that implement effects is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HandlerItems {
    /// The body of a `handler` with `:`.
    Handler,
    /// `provide { ... }`, which has no init.
    Provide,
    /// The implementation of a static `handler` member, which has no init and no release.
    StaticMember,
}

/// `"dyn"` before `handler`, as a node of its own, so that the name of the handler is still the
/// only name token of the declaration. Returns whether it is there.
fn dyn_mark(p: &mut Parser<'_>) -> bool {
    if !p.at_dyn_handler() {
        return false;
    }
    let mark = p.start();
    p.bump();
    mark.complete(p, DYN_MARK);
    true
}

/// What is written before the effects: `":"` in a `handler`, `"->"` in a `dyn handler`
/// (`[grammar.decl]`). Either one in place of the other is one E1101 with a help, and the effects
/// and the body after it are still read. Returns whether either is there.
fn before_effects(p: &mut Parser<'_>, dynamic: bool) -> bool {
    if dynamic && p.at(COLON) {
        p.replace(THIN_ARROW, "write `->` instead of `:` in a `dyn handler`");
        true
    } else if !dynamic && p.at(THIN_ARROW) {
        p.replace(
            COLON,
            "write `:` instead of `->`; only a `dyn handler` is written with `->`",
        );
        true
    } else {
        p.expect(if dynamic { THIN_ARROW } else { COLON })
    }
}

/// A top-level `dyn handler`, or with `member` the implementation of a `dyn handler` member
/// (Experimental `dyn-handler`, `[grammar.decl]`):
///
/// `"dyn" "handler" type_name [ type_params ] "(" [ params ] ")" "->" effect_ref { "+" effect_ref }
/// [ "fails" error_set ] [ block ]`,
/// `"dyn" "handler" type_name "(" [ pat_param { "," pat_param } ] ")" block`
///
/// `suspend` before it is read, and the type checker reports it (E4017). The body is left out only
/// in the bundled sources; validation reports it elsewhere.
fn dyn_handler_decl(p: &mut Parser<'_>, m: Marker, member: bool) {
    p.eat(SUSPEND_KW);
    dyn_mark(p);
    p.bump_kind(HANDLER_KW);
    decl_name(p, TYPE_NAME);
    if p.at(L_BRACK) {
        type_param_list(p);
    }
    if !p.at(L_PAREN) {
        p.expect(L_PAREN);
    } else if member {
        pattern_param_list(p);
    } else {
        param_list(p);
    }
    if !member {
        if before_effects(p, true) || p.at(TYPE_NAME) {
            handler_effects(p);
        }
        fails_clause(p);
    } else if at_effects_of_member(p) || p.at_contextual_kw("fails") {
        p.error_with_help(
            "expected `{`",
            "leave out the effects and `fails` here; the declaration of the member has them",
        );
        effects_of_member(p);
    }
    if p.at(L_BRACE) {
        block(p);
    }
    m.complete(p, HANDLER_DECL);
}

/// At the `:` or `->` of effects written in the implementation of a handler member, which has none
/// (`[effect.dyn-handler]`).
fn at_effects_of_member(p: &Parser<'_>) -> bool {
    matches!(p.current(), COLON | THIN_ARROW)
}

/// The effects and the fails clause that the implementation of a handler member repeats from its
/// declaration. They are kept in ERROR, so that the implementation is still read as one, with its
/// body. The caller reports them.
fn effects_of_member(p: &mut Parser<'_>) {
    let m = p.start();
    if at_effects_of_member(p) {
        p.bump();
        if p.at(TYPE_NAME) {
            handler_effects(p);
        }
    }
    fails_clause(p);
    m.complete(p, ERROR);
}

/// `"{" { item NL } "}"`, the items of a handler body, of `provide` or of the implementation of a
/// static `handler` member.
pub(super) fn handler_items(p: &mut Parser<'_>, place: HandlerItems) {
    item_list_in(p, true, |p, m| {
        let init = p.at_contextual_kw("init") && matches!(p.nth(1), L_BRACE | L_PAREN);
        let release = p.at_contextual_kw("release") && p.nth(1) == L_BRACE;
        let kind = if init {
            if place != HandlerItems::Handler {
                let message = "`init` can only be written in a `handler` with `:`";
                p.error(DiagnosticCode::ExpectedToken, message);
            }
            HANDLER_INIT
        } else if release {
            if place == HandlerItems::StaticMember {
                let message = "a static `handler` member has no `release`";
                p.error(DiagnosticCode::ExpectedToken, message);
            }
            HANDLER_RELEASE
        } else if p.at_dyn_handler() || p.at_suspend_dyn_handler() {
            dyn_handler_decl(p, m, true);
            return;
        } else if matches!(p.current(), FN_KW | SUSPEND_KW) {
            fn_decl(p, m, true);
            return;
        } else if p.at(HANDLER_KW) && p.nth(1) == TYPE_NAME && p.nth(2) == L_BRACE {
            // The implementation of a static `handler` member (Experimental `dyn-handler`).
            p.bump();
            p.bump();
            handler_items(p, HandlerItems::StaticMember);
            m.complete(p, HANDLER_DECL);
            return;
        } else if p.at(HANDLER_KW) {
            // An inner handler, which implements a handler member (`[effect.handler]`).
            if place != HandlerItems::Handler {
                let message = "write `handler M { ... }` or `dyn handler M(...) { ... }` here";
                p.error(DiagnosticCode::ExpectedToken, message);
                if p.nth(1) == TYPE_NAME
                    && (matches!(p.nth(2), COLON | THIN_ARROW)
                        || p.nth_at_contextual_kw(2, "fails"))
                {
                    p.bump();
                    p.bump();
                    effects_of_member(p);
                    // `init` and `release` are part of the form already reported.
                    handler_items(p, HandlerItems::Handler);
                    m.complete(p, HANDLER_DECL);
                    return;
                }
            }
            handler_decl(p, m);
            return;
        } else {
            let expected = match place {
                HandlerItems::Handler => {
                    "expected `init`, `release`, operation (`fn`) or inner handler (`handler`)"
                }
                HandlerItems::Provide => {
                    "expected `release`, operation (`fn`) or member (`handler`, `dyn handler`)"
                }
                HandlerItems::StaticMember => {
                    "expected operation (`fn`) or member (`handler`, `dyn handler`)"
                }
            };
            item_error(p, m, expected);
            return;
        };
        p.bump();
        if p.at(L_PAREN) {
            param_list(p);
        }
        // The init of a built-in handler declares only its parameters (`[task.background]`);
        // validation reports a missing block elsewhere.
        if p.at(L_BRACE) {
            block(p);
        }
        m.complete(p, kind);
    });
}

/// `"layer" type_name [ "(" [ params ] ")" ] "{" supply { sep supply } "}"`
fn layer_decl(p: &mut Parser<'_>, m: Marker) {
    p.bump_kind(LAYER_KW);
    decl_name(p, TYPE_NAME);
    if p.at(L_PAREN) {
        param_list(p);
    }
    let list = p.start();
    if p.expect(L_BRACE) {
        separated_items(p, "handlers", |p, m| {
            m.abandon(p);
            if p.at(LOWER_NAME) && p.nth(1) == DOT {
                cap_member_supply(p);
            } else if p.at(TYPE_NAME) {
                supply(p);
            } else {
                p.err_recover(
                    DiagnosticCode::ExpectedToken,
                    "expected handler name",
                    &[COMMA, R_BRACE, NEWLINE],
                );
            }
        });
        p.expect(R_BRACE);
    }
    list.complete(p, ITEM_LIST);
    m.complete(p, LAYER_DECL);
}

/// `"trait" type_name [ ":" bound { "+" bound } ] "{" { trait_item NL } "}"`
///
/// `trait_item = "fn" lower_name "(" [ params ] ")" [ signature ] [ block ] | derive_rule`
fn trait_decl(p: &mut Parser<'_>, m: Marker) {
    p.bump_kind(TRAIT_KW);
    decl_name(p, TYPE_NAME);
    if p.eat(COLON) {
        loop {
            if p.at(TYPE_NAME) {
                path(p);
            } else {
                p.expect(TYPE_NAME);
            }
            if !p.eat(PLUS) {
                break;
            }
        }
    }
    item_list(p, |p, m| {
        if p.at(FN_KW) {
            fn_decl(p, m, false);
        } else if p.at_contextual_kw("derive") {
            // The syntax of derive rules is undecided (spec 18.1 #3). Report it and skip the
            // whole thing.
            p.error(
                DiagnosticCode::DeriveRuleUnsupported,
                "derive rules in traits are not supported yet",
            );
            skip_braced_line(p);
            m.complete(p, ERROR);
        } else {
            item_error(p, m, "expected method (`fn`)");
        }
    });
    m.complete(p, TRAIT_DECL);
}

/// `"impl" type_ref [ type_params ] ":" type_ref "{" { impl_item NL } "}"`．
/// `impl_item = "fn" lower_name ( "(" [ impl_param { "," impl_param } ] ")" block | "by" expr )`,
/// `impl_param = "self" | pat_param` (`[trait.impl]`)
///
/// The type and its type parameters (`Map[K: Eq, V: Eq]`) become an IMPL_TYPE; the trait is the
/// PATH after `:`. The type parameters are read as those of an fn, so `List[Int]` and
/// `Pair[A, A]` parse; name resolution checks the head (E3303).
///
/// The old forms (`impl Show for User`, `impl[A: Eq] Box[A]: Eq`) are read without a diagnostic
/// into the tree the rewritten head would give (the leading type parameters as a TYPE_PARAM_LIST
/// directly under IMPL_DECL), so name resolution and type checking go on as after the rewrite;
/// validation reports E1402.
fn impl_decl(p: &mut Parser<'_>, m: Marker) {
    p.bump_kind(IMPL_KW);
    // The old `impl[A: Eq] Box[A]: Eq` puts the type parameters first (E1402, reported by
    // validation).
    if p.at(L_BRACK) {
        type_param_list(p);
    }
    let head = p.start();
    if p.at(TYPE_NAME) {
        path(p);
    } else {
        p.expect(TYPE_NAME);
    }
    if p.at(FOR_KW) {
        // The old `impl Show for User` (E1402, reported by validation): the first name is the
        // trait and the type follows `for`.
        head.abandon(p);
        p.bump();
        impl_type(p);
    } else {
        if p.at(L_BRACK) {
            type_param_list(p);
        }
        head.complete(p, IMPL_TYPE);
        // Even without `:`, a following type name is read as the trait.
        if p.expect(COLON) || p.at(TYPE_NAME) {
            if p.at(TYPE_NAME) {
                path(p);
            } else {
                p.expect(TYPE_NAME);
            }
        }
    }
    item_list(p, |p, m| {
        if p.at(FN_KW) {
            fn_decl(p, m, true);
        } else {
            item_error(p, m, "expected method (`fn`)");
        }
    });
    m.complete(p, IMPL_DECL);
}

/// The type of an impl with its type parameters: `type_ref [ type_params ]`.
fn impl_type(p: &mut Parser<'_>) {
    let m = p.start();
    if p.at(TYPE_NAME) {
        path(p);
    } else {
        p.expect(TYPE_NAME);
    }
    if p.at(L_BRACK) {
        type_param_list(p);
    }
    m.complete(p, IMPL_TYPE);
}

/// A declaration body `"{" { item NL } "}"`. `item` reads each item and completes it with the
/// marker it gets.
fn item_list(p: &mut Parser<'_>, item: impl FnMut(&mut Parser<'_>, Marker)) {
    item_list_in(p, false, item);
}

/// [`item_list`]. With `handlers`, `handler` at the start of a line is an item of the body (a
/// handler member of an effect, or an inner handler of a handler), not a new declaration.
fn item_list_in(p: &mut Parser<'_>, handlers: bool, mut item: impl FnMut(&mut Parser<'_>, Marker)) {
    let list = p.start();
    if !p.expect(L_BRACE) {
        list.complete(p, ITEM_LIST);
        return;
    }
    loop {
        let doc = newlines_with_doc(p);
        if p.at(R_BRACE)
            || p.at_eof()
            || (p.at_top_decl_start() && !(handlers && (p.at(HANDLER_KW) || p.at_dyn_handler())))
        {
            if let Some(doc) = doc {
                doc.abandon(p);
            }
            break;
        }
        let m = doc.unwrap_or_else(|| p.start());
        let before = p.position();
        item(p, m);
        if p.position() == before {
            let e = p.start();
            p.bump();
            e.complete(p, ERROR);
            continue;
        }
        if !matches!(p.current(), NEWLINE | R_BRACE | EOF) && !p.at_line_start() {
            p.error(
                DiagnosticCode::ExpectedStatementEnd,
                "expected newline or `}` after item",
            );
            let e = p.start();
            while !matches!(p.current(), NEWLINE | R_BRACE | EOF) && !p.at_decl_start() {
                p.bump();
            }
            e.complete(p, ERROR);
        }
    }
    p.expect(R_BRACE);
    list.complete(p, ITEM_LIST);
}

/// Reads up to a newline or the matching outer `}`. Inner `{ }` are read whole.
fn skip_braced_line(p: &mut Parser<'_>) {
    let mut depth = 0usize;
    while !p.at_eof() {
        match p.current() {
            NEWLINE | R_BRACE if depth == 0 => break,
            L_BRACE => depth += 1,
            R_BRACE => depth -= 1,
            _ => {}
        }
        p.bump();
    }
}

/// An unreadable item in a body. Reports a diagnostic and wraps everything up to the end of the
/// line or before `}` in ERROR.
fn item_error(p: &mut Parser<'_>, m: Marker, message: &str) {
    p.error(DiagnosticCode::ExpectedToken, message);
    while !matches!(p.current(), NEWLINE | R_BRACE | EOF) && !p.at_top_decl_start() {
        p.bump();
    }
    m.complete(p, ERROR);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bare variant needs no annotation lookahead. An annotation can
    /// introduce either another variant or the declaration after an unclosed enum.
    #[test]
    fn annotated_variant_lookahead_does_not_consume_the_next_item() {
        for (src, expected) in [
            ("Red", false),
            ("@tag(\"red\")\nRed", true),
            ("@test\nfn red() {}", false),
            // A statement break inside malformed arguments ends the
            // lookahead even if another line supplies a closing paren.
            ("@tag({ one\n two }) Red", false),
            ("@tag(\"red\"", false),
        ] {
            let parser = Parser::new(src, &crate::lex(src).tokens);
            assert_eq!(at_annotated_variant(&parser), expected, "{src}");
            assert_eq!(parser.position(), 0);
        }
    }
}
