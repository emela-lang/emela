//! Expressions (spec 17.5).

use super::items::{HandlerItems, handler_items};
use super::patterns::pattern;
use super::types::{effect_type_args, effects_and_errors, path, ret_type, type_};
use super::{
    at_local_fn_start, closure_param_list, delimited, literal, newlines_with_doc,
    old_lambda_param_list,
};
use crate::SyntaxKind::{self, *};
use crate::diagnostic::DiagnosticCode;
use crate::parser::{CompletedMarker, Parser};

/// When an expression fails to parse, stop without consuming the next token if it belongs to
/// what follows.
const RECOVERY: &[SyntaxKind] = &[
    R_PAREN, R_BRACK, L_BRACE, R_BRACE, COMMA, EQ, COLON, THIN_ARROW, NEWLINE, INTERP_END,
    INSTEAD_KW,
];

/// `"fail" expr | "assert" expr | for_stmt | pipe_expr { ( "escape" | "match" ) "{" { arm NL } "}" }`
pub(crate) fn expr(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let kind = match p.current() {
        FAIL_KW => FAIL_EXPR,
        ASSERT_KW => ASSERT_EXPR,
        FOR_KW => return Some(for_expr(p)),
        _ => {
            let mut lhs = expr_bp(p, 0)?;
            loop {
                let kind = match p.current() {
                    ESCAPE_KW => ESCAPE_EXPR,
                    MATCH_KW => MATCH_EXPR,
                    _ => break,
                };
                let m = lhs.precede(p);
                p.bump();
                arm_list(p);
                lhs = m.complete(p, kind);
            }
            return Some(lhs);
        }
    };
    let m = p.start();
    p.bump();
    expr(p);
    Some(m.complete(p, kind))
}

/// `for_stmt = "for" pattern "<-" expr block`
fn for_expr(p: &mut Parser<'_>) -> CompletedMarker {
    let m = p.start();
    p.bump();
    pattern(p);
    p.expect(LEFT_ARROW);
    expr(p);
    block_or_error(p);
    m.complete(p, FOR_EXPR)
}

/// `binding | effect_alias | ensure_stmt | scoped_with | expr`．
/// `binding = pattern [ ":" type ] "=" expr`
///
/// The left side is parsed as an expression first, and rewrapped in BINDING if `:` or `=`
/// follows. A lower_name immediately followed by `<-` starts an effect alias
/// (`[grammar.expr]`). A statement that starts with the reserved word `ensure` is an ensure
/// statement; without the feature `ensure`, where the word has no syntax, one that has the form of
/// an ensure statement is read as one and reported ([`disabled_ensure_stmt`]). `scoped` directly
/// followed by `with` on the same line starts a [`scoped_with`]; anywhere else it is a name.
pub(crate) fn stmt(p: &mut Parser<'_>) {
    if p.at(ENSURE_KW) {
        ensure_stmt(p);
        return;
    }
    if p.at_reserved_word("ensure") && disabled_ensure_stmt(p) {
        return;
    }
    if p.at(LOWER_NAME) && p.nth(1) == LEFT_ARROW {
        effect_alias(p);
        return;
    }
    if disabled_provide(p) {
        return;
    }
    // A line break between the two is a NEWLINE, because no line that starts with `with` continues
    // the one before it (`[lex.continuation]`).
    if p.at_contextual_kw("scoped") && p.nth(1) == WITH_KW {
        scoped_with(p);
        return;
    }
    let Some(lhs) = expr(p) else { return };
    if !p.at(COLON) && !p.at(EQ) {
        return;
    }
    let m = lhs.precede(p);
    if p.eat(COLON) {
        type_(p);
    }
    p.expect(EQ);
    expr(p);
    m.complete(p, BINDING);
}

/// `ensure_stmt = "ensure" ( pattern "=" expr [ "where" expr ] | expr ) "instead" block`
/// (Experimental `ensure`, `[fn.ensure]`).
///
/// One diagnostic is reported for a missing `instead`, and what is left of the line is skipped.
/// A block in its place is read to its end, so that the next statement is read as one.
fn ensure_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump_kind(ENSURE_KW);
    let read = ensure_head(p, true);
    if p.eat(INSTEAD_KW) {
        block_or_error(p);
    } else if read || !at_stmt_end(p) {
        p.error(DiagnosticCode::ExpectedInEnsure, "expected `instead`");
        if p.at(L_BRACE) {
            block(p);
        } else if !at_stmt_end(p) {
            skip_to_line_end(p);
        }
    }
    m.complete(p, ENSURE_STMT);
}

/// What is between `ensure` and `instead`: the condition, or the pattern, the value and the
/// guard. Returns whether an expression comes after `ensure`.
///
/// The pattern is parsed as an expression, as the left side of a binding is, and it is the
/// pattern form when `=` or `:` follows. A type cannot be written on the pattern: the `:` is
/// where `=` was expected, and the type is kept in an ERROR node. It is reported only with
/// `enabled`: without the feature, the statement is E1109 as a whole.
fn ensure_head(p: &mut Parser<'_>, enabled: bool) -> bool {
    let read = expr(p).is_some();
    if p.at(COLON) {
        if enabled {
            p.error(DiagnosticCode::ExpectedInEnsure, "expected `=`");
        }
        let m = p.start();
        p.bump();
        type_(p);
        m.complete(p, ERROR);
    } else if !p.at(EQ) {
        return read;
    }
    if p.eat(EQ) {
        expr(p);
        if p.at(WHERE_KW) {
            let m = p.start();
            p.bump();
            expr(p);
            m.complete(p, MATCH_GUARD);
        }
    }
    true
}

/// An ensure statement where `ensure` and `instead` are reserved words without syntax
/// (`[kw.future]`), because the module does not enable the feature `ensure`: E1109 at `ensure`
/// (`[diag.list]`). Returns false, having read nothing, when the statement does not have the form
/// of one: when nothing is between `ensure` and `=` (`ensure = v` uses the word as a name), or no
/// `instead` with a block on its line follows what would be the condition, or the value and the
/// guard. The word then has the error of any other word of `[kw.future]`.
fn disabled_ensure_stmt(p: &mut Parser<'_>) -> bool {
    if p.is_lone_ensure() {
        return false;
    }
    let start = p.checkpoint();
    let m = p.start();
    p.error(
        DiagnosticCode::DisabledEnsure,
        "`ensure` is an experimental statement",
    );
    p.bump();
    let binds_name = p.at(EQ) || p.at(COLON);
    if !binds_name && ensure_head(p, false) && p.at_reserved_word("instead") && p.nth(1) == L_BRACE
    {
        p.bump();
        block(p);
        m.complete(p, ENSURE_STMT);
        true
    } else {
        m.abandon(p);
        p.rewind(start);
        p.set_lone_ensure();
        false
    }
}

/// `effect_alias = lower_name "<-" type_ref [ "[" type { "," type } "]" ]`.
///
/// The right side is read up to the end of the statement even when it is not an effect name, so
/// that `x <- 1` or `x <- Int.abs(3)`, likely meant as a comparison `x < -1`, gets one diagnostic
/// with a help (E1113, `validation.rs`). What follows the effect is kept in an ERROR node.
fn effect_alias(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump_kind(LOWER_NAME);
    p.bump_kind(LEFT_ARROW);
    if p.at(TYPE_NAME) {
        path(p);
        effect_type_args(p);
        if !at_stmt_end(p) {
            let rest = p.start();
            while !at_stmt_end(p) {
                p.bump();
            }
            rest.complete(p, ERROR);
        }
    } else if !at_stmt_end(p) {
        expr(p);
    } else {
        p.expect(TYPE_NAME);
    }
    m.complete(p, EFFECT_ALIAS);
}

/// `"{" { stmt NL } "}"`. `stmt = binding | effect_alias | local_fn | ensure_stmt |
/// scoped_with | expr`.
///
/// A local fn (`[fn.local]`) and a top-level declaration both start with `fn` at the start of a
/// line. When the braces of the input balance, it is a local fn, as the grammar says. When they
/// do not, a `}` is missing or extra somewhere, and the parser cannot tell which block it belongs
/// to. Then a `fn` is a local fn only if its line is indented deeper than the line of this
/// block's `{`; otherwise it ends the block, so that recovery from a missing `}` keeps the
/// declarations after it at the top level or in their impl or handler. A program whose braces
/// do not balance already has an error, so layout never changes the meaning of a valid program.
pub(crate) fn block(p: &mut Parser<'_>) -> CompletedMarker {
    let m = p.start();
    let indent = p.line_indent();
    p.bump_kind(L_BRACE);
    loop {
        let doc = newlines_with_doc(p);
        let local_fn = at_local_fn_start(p) && (p.braces_balance || p.line_indent() > indent);
        if !local_fn && (p.at(R_BRACE) || p.at_eof() || p.at_decl_start()) {
            if let Some(doc) = doc {
                doc.abandon(p);
            }
            break;
        }
        let before = p.position();
        if local_fn {
            let m = doc.unwrap_or_else(|| p.start());
            super::local_fn(p, m);
        } else {
            if let Some(doc) = doc {
                doc.abandon(p);
            }
            stmt(p);
        }
        if p.position() == before {
            // A diagnostic was reported but no token was consumed (e.g. `=` at line start).
            bump_error(p);
            continue;
        }
        if !at_stmt_end(p) {
            p.error(
                DiagnosticCode::ExpectedStatementEnd,
                "expected newline or `}` after statement",
            );
            skip_to_line_end(p);
        }
    }
    p.expect(R_BRACE);
    m.complete(p, BLOCK_EXPR)
}

fn bump_error(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    m.complete(p, ERROR);
}

/// Inside an unclosed `(` newlines are continuations, so a line start also ends a statement.
fn at_stmt_end(p: &Parser<'_>) -> bool {
    p.at(NEWLINE) || p.at(R_BRACE) || p.at_eof() || p.at_line_start()
}

/// Wraps everything up to a newline, the matching outer `}` or a declaration at the start of a
/// line in ERROR and skips it.
fn skip_to_line_end(p: &mut Parser<'_>) {
    let m = p.start();
    let mut depth = 0usize;
    while !(p.at_eof() || p.at_decl_start() || depth == 0 && (p.at(NEWLINE) || p.at(R_BRACE))) {
        match p.current() {
            L_BRACE => depth += 1,
            R_BRACE => depth -= 1,
            _ => {}
        }
        p.bump();
    }
    m.complete(p, ERROR);
}

/// `"if" expr block [ "else" ( block | if_expr ) ]`
fn if_expr(p: &mut Parser<'_>) {
    p.bump_kind(IF_KW);
    expr(p);
    block_or_error(p);
    if p.eat(ELSE_KW) {
        if p.at(IF_KW) {
            let m = p.start();
            if_expr(p);
            m.complete(p, IF_EXPR);
        } else {
            block_or_error(p);
        }
    }
}

/// Without `{`, an expression on the same line is read as the body after one diagnostic.
fn block_or_error(p: &mut Parser<'_>) {
    if p.at(L_BRACE) {
        block(p);
        return;
    }
    p.expect(L_BRACE);
    if !matches!(p.current(), NEWLINE | R_BRACE | EOF) {
        expr(p);
    }
}

/// `"{" { arm NL } "}"`．`arm = pattern [ "where" expr ] "->" expr`
fn arm_list(p: &mut Parser<'_>) {
    let m = p.start();
    if !p.expect(L_BRACE) {
        m.complete(p, MATCH_ARM_LIST);
        return;
    }
    loop {
        while p.eat(NEWLINE) {}
        if p.at(R_BRACE) || p.at_eof() || p.at_decl_start() {
            break;
        }
        let before = p.position();
        arm(p);
        if p.position() == before {
            // A diagnostic was reported but no token was consumed (e.g. `=` at line start).
            bump_error(p);
            continue;
        }
        if !at_stmt_end(p) {
            p.error(
                DiagnosticCode::ExpectedStatementEnd,
                "expected newline or `}` after match arm",
            );
            skip_to_line_end(p);
        }
    }
    p.expect(R_BRACE);
    m.complete(p, MATCH_ARM_LIST);
}

/// The parser recovers from a guard written after `if` by reading it as one written after `where`;
/// validation reports it (E1406, `[grammar.expr]`).
fn arm(p: &mut Parser<'_>) {
    let m = p.start();
    pattern(p);
    if p.at(WHERE_KW) || p.at(IF_KW) {
        let g = p.start();
        p.bump();
        expr(p);
        g.complete(p, MATCH_GUARD);
    }
    // Even without the arrow, an expression on the same line is read as the body.
    if (p.expect(THIN_ARROW) || !matches!(p.current(), NEWLINE | R_BRACE | EOF))
        && !disabled_provide(p)
    {
        expr(p);
    }
    m.complete(p, MATCH_ARM);
}

/// `"provide" "{" { provide_item NL } "}"` (Experimental `dyn-handler`, `[effect.dyn-handler]`).
fn provide_expr(p: &mut Parser<'_>) {
    p.bump();
    handler_items(p, HandlerItems::Provide);
}

/// `provide { ... }` where `provide` is a name, because the module does not enable the feature
/// `dyn-handler`. No statement, no body of an arm and no
/// expression in parentheses starts with a name followed by `{`, so this
/// changes no program without a syntax error. Validation reports it (E1109). Returns whether it
/// was read.
fn disabled_provide(p: &mut Parser<'_>) -> bool {
    if !p.at_contextual_kw("provide") || p.nth(1) != L_BRACE {
        return false;
    }
    let m = p.start();
    provide_expr(p);
    m.complete(p, PROVIDE_EXPR);
    true
}

/// `"with" ( with_items | "(" with_items ")" ) block`, `with_items = with_item { "," with_item }`,
/// `with_item = [ lower_name "=" ] supply | type_ref [ type_args ] "by" source`,
/// `source = supply | cap_path`
///
/// The parentheses around the item list, when written, are tokens of the WITH_EXPR itself, so
/// the items are its child nodes in both forms. A trailing comma is accepted in both forms
/// (`[grammar.notation]`). Inside the parentheses the lexer has already made line breaks
/// continuations (`[lex.continuation]`).
///
/// An item bound to a name (`src = Files.Open("in.txt")`, `[effect.with]`) is wrapped in a
/// WITH_BIND that holds the name, `=` and the item. A handler member of a capability
/// (`fs.Open(path)`) is a SUPPLY whose first child is a CAP_MEMBER instead of a PATH, on either
/// side of `by` (`Source by fs.Open(path)`, `[effect.label]`).
///
/// An item `X by S` is a WITH_BY that holds X, `by` and the source S: a PATH, a SUPPLY, or, for a
/// capability (`Console by self.inner`), the expression that [`cap_path`] reads. `by` after a named
/// item is read too, and validation reports it (E1101).
fn with_expr(p: &mut Parser<'_>) {
    with_head(p, &[L_BRACE]);
    block_or_error(p);
}

/// `scoped_with = "scoped" "with" ( with_items | "(" with_items ")" )` (Experimental
/// `scoped-with`, `[fn.block]`). Its body is the rest of its block, so it has none of its own.
/// Without the feature it is read too, and validation reports it (E1109): a name followed by `with`
/// on the same line is a syntax error anyway.
fn scoped_with(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    with_head(p, &[NEWLINE, R_BRACE, EOF]);
    m.complete(p, SCOPED_WITH);
}

/// `with` and its items. `ends` is what can follow the items written without parentheses.
fn with_head(p: &mut Parser<'_>, ends: &[SyntaxKind]) {
    p.bump_kind(WITH_KW);
    if p.eat(L_PAREN) {
        with_items(p, &[R_PAREN]);
        p.expect(R_PAREN);
    } else {
        with_items(p, ends);
    }
}

/// `with_item { "," with_item } [ "," ]`, up to one of `ends` (`)`, the `{` of the body, or the end
/// of a `scoped with`), which is left for the caller. At least one item is read: an empty list
/// reports the missing item (E1101).
fn with_items(p: &mut Parser<'_>, ends: &[SyntaxKind]) {
    loop {
        let bind = (p.at(LOWER_NAME) && p.nth(1) == EQ).then(|| {
            let m = p.start();
            p.bump();
            p.bump();
            m
        });
        if p.at(LOWER_NAME) && p.nth(1) == DOT {
            cap_member_supply(p);
        } else if p.at(TYPE_NAME) {
            let target = supply(p);
            // `AuditLog by HandlerA` provides an effect or a label with a source.
            if p.at_contextual_kw("by") {
                let m = target.precede(p);
                p.bump();
                if p.at(LOWER_NAME) && p.nth(1) == DOT && p.nth(2) == TYPE_NAME {
                    cap_member_supply(p);
                } else if p.at(LOWER_NAME) || p.at(SELF_KW) {
                    cap_path(p);
                } else if p.at(TYPE_NAME) {
                    supply(p);
                } else {
                    p.expect(TYPE_NAME);
                }
                m.complete(p, WITH_BY);
            }
        } else {
            p.expect(TYPE_NAME);
        }
        if let Some(m) = bind {
            m.complete(p, WITH_BIND);
        }
        if !p.eat(COMMA) || ends.contains(&p.current()) {
            break;
        }
    }
}

/// `cap_path = ( lower_name | "self" ) { "." lower_name }`: a capability as the source of an item
/// `X by S` (`[grammar.expr]`), read into the nodes of the same expression (NAME_REF, FIELD_EXPR).
///
/// A handler member after the last `.` (`self.inner.Open(path)`), which only a variable can have
/// here, is kept in an ERROR node with its arguments, so that the rest of the items is read.
fn cap_path(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    let mut path = m.complete(p, NAME_REF);
    while p.at(DOT) {
        let m = path.precede(p);
        p.bump();
        if !p.expect(LOWER_NAME) && p.at(TYPE_NAME) {
            let e = p.start();
            p.bump();
            if p.at(L_PAREN) {
                arg_list(p);
            }
            e.complete(p, ERROR);
        }
        path = m.complete(p, FIELD_EXPR);
    }
}

/// `"loop" lower_name "(" [ loop_param { "," loop_param } ] ")" [ signature ] block`
/// (`[fn.loop]`). The signature is read as the one of a top-level fn.
fn loop_expr(p: &mut Parser<'_>) {
    p.bump_kind(LOOP_KW);
    p.expect(LOWER_NAME);
    if p.at(L_PAREN) {
        loop_param_list(p);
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
    effects_and_errors(p);
    block_or_error(p);
}

/// `loop_param = lower_name ":" [ expr ]`, in parentheses.
///
/// An element that does not start with a name and `:` is read as an expression into a
/// LOOP_PARAM without a name, so that validation reports it once with a help (E1101,
/// `[grammar.expr]`). A type name followed by `[` as the initial value (`xs: List[Int]`, a type
/// written where the value goes) keeps the brackets in an ERROR node, which validation reports
/// too.
fn loop_param_list(p: &mut Parser<'_>) {
    let m = p.start();
    delimited(p, L_PAREN, R_PAREN, |p| {
        let param = p.start();
        if p.at(LOWER_NAME) && p.nth(1) == COLON {
            p.bump();
            p.bump();
            if !matches!(p.current(), COMMA | R_PAREN | NEWLINE) {
                let type_name = p.at(TYPE_NAME);
                expr(p);
                if type_name && p.at(L_BRACK) {
                    let e = p.start();
                    effect_type_args(p);
                    e.complete(p, ERROR);
                }
            }
            super::default_value(p);
        } else if !matches!(p.current(), COMMA | R_PAREN) {
            expr(p);
        }
        param.complete(p, LOOP_PARAM);
    });
    m.complete(p, LOOP_PARAM_LIST);
}

/// `lower_name "." type_name "(" [ args ] ")"`: a handler member of a capability as an item of
/// `with`, as an item of `layer`, or on the right of `by` (`[grammar.decl]`, `[grammar.expr]`).
/// Only a static `handler` member has no arguments (Experimental `dyn-handler`,
/// `[effect.dyn-handler]`); in a module without the feature, validation reports the missing `(`.
pub(super) fn cap_member_supply(p: &mut Parser<'_>) {
    let m = p.start();
    let c = p.start();
    p.bump_kind(LOWER_NAME);
    p.bump_kind(DOT);
    p.expect(TYPE_NAME);
    c.complete(p, CAP_MEMBER);
    if p.at(L_PAREN) {
        arg_list(p);
    }
    m.complete(p, SUPPLY);
}

/// `supply = type_ref [ "[" type { "," type } "]" ] [ "(" [ args ] ")" ]`: a handler, a layer, an
/// effect or a label, with the type arguments of a handler with type parameters (`Memory[Int]`) or of an
/// effect on either side of `by` (`State[Int]`), and the arguments of a handler's init
/// (`WorkerKv(binding: "KV")`). With either, the PATH, the TYPE_ARG_LIST and the ARG_LIST are
/// wrapped in a SUPPLY; without, the item is the PATH itself.
pub(super) fn supply(p: &mut Parser<'_>) -> CompletedMarker {
    let target = path(p);
    if !p.at(L_PAREN) && !p.at(L_BRACK) {
        return target;
    }
    let m = target.precede(p);
    effect_type_args(p);
    if p.at(L_PAREN) {
        arg_list(p);
    }
    m.complete(p, SUPPLY)
}

/// Higher binds tighter. Comparisons do not associate.
fn infix_power(kind: SyntaxKind) -> Option<u8> {
    Some(match kind {
        PIPE_GT => 1,
        PIPE2 => 2,
        AMP2 => 3,
        EQ2 | NEQ | LT | LTEQ | GT | GTEQ => 4,
        PLUS | MINUS => 5,
        STAR | SLASH | PERCENT => 6,
        _ => return None,
    })
}

/// Pratt parsing of binary operators of strength `min` or more. Left-associative.
fn expr_bp(p: &mut Parser<'_>, min: u8) -> Option<CompletedMarker> {
    let mut lhs = unary(p)?;
    let mut after_comparison = false;
    loop {
        // `<-` is one token (`[grammar.lex]`), so `a<-1` is not `a < -1`. It is reported once,
        // and the rest is read as the right operand of a comparison.
        if p.at(LEFT_ARROW) && min <= 4 {
            p.error(
                DiagnosticCode::LeftArrow,
                "`<-` can only bind an effect at the start of a statement (`x <- E`); to compare with a negative value, write `a < -b`",
            );
            let m = lhs.precede(p);
            p.bump();
            expr_bp(p, 5);
            lhs = m.complete(p, ERROR);
            after_comparison = true;
            continue;
        }
        let Some(power) = infix_power(p.current()) else {
            break;
        };
        if power < min {
            break;
        }
        let is_comparison = power == 4;
        if is_comparison && after_comparison {
            p.error(
                DiagnosticCode::ChainedComparison,
                "comparison operators cannot be chained",
            );
        }
        let m = lhs.precede(p);
        p.bump();
        expr_bp(p, power + 1);
        lhs = m.complete(p, BIN_EXPR);
        after_comparison = is_comparison;
    }
    Some(lhs)
}

/// `( "!" | "-" ) unary | lambda | postfix`, and `use E` as the operand of a postfix, which is not
/// in the grammar.
fn unary(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    match p.current() {
        // `lambda = ( "||" | "|" [ lambda_param { "," lambda_param } ] "|" ) expr`. `|` and `||`
        // never start any other operand, so in operand position they start an anonymous
        // function. The body is an `expr`, so it takes everything to its right
        // (`[grammar.expr]`), and nothing follows the lambda in the same expression.
        PIPE | PIPE2 => {
            let m = p.start();
            closure_param_list(p);
            // A newline right after the list ends the statement; `expr` reports the missing body.
            expr(p);
            Some(m.complete(p, LAMBDA_EXPR))
        }
        BANG | MINUS => {
            let m = p.start();
            p.bump();
            unary(p);
            Some(m.complete(p, PREFIX_EXPR))
        }
        USE_KW => {
            let m = p.start();
            p.bump();
            if p.at(TYPE_NAME) {
                path(p);
                effect_type_args(p);
            } else {
                p.expect(TYPE_NAME);
            }
            // `use E` is a type, not an expression (`[grammar.expr]`). It is read with what
            // follows it, without an error here: name resolution reports it (E4410,
            // `[effect.use]`), and the formatter keeps it.
            let use_expr = m.complete(p, USE_EXPR);
            Some(postfix_ops(p, use_expr))
        }
        _ => {
            let lhs = primary(p)?;
            Some(postfix_ops(p, lhs))
        }
    }
}

/// `{ "(" [ args ] ")" | "." lower_name }` after `primary`
fn postfix_ops(p: &mut Parser<'_>, mut lhs: CompletedMarker) -> CompletedMarker {
    loop {
        match p.current() {
            L_PAREN => {
                let m = lhs.precede(p);
                arg_list(p);
                lhs = m.complete(p, CALL_EXPR);
            }
            DOT => {
                let m = lhs.precede(p);
                p.bump();
                // `fs.Open(path)` opens a handler member of a capability inside an init
                // (`[grammar.expr]`). Where it can be written is checked by type inference.
                if p.at(TYPE_NAME) {
                    p.bump();
                } else {
                    p.expect(LOWER_NAME);
                }
                lhs = m.complete(p, FIELD_EXPR);
            }
            // Postfix `!` and `?` (`[grammar.expr]`). A line break never precedes them
            // (`[fn.operator]`): a `!` at the start of a line starts a new statement with prefix
            // `!`, and a `?` there is not an expression.
            BANG if !p.at_line_start() => {
                let m = lhs.precede(p);
                p.bump();
                lhs = m.complete(p, DIVERT_EXPR);
            }
            QUESTION if !p.at_line_start() => {
                let m = lhs.precede(p);
                p.bump();
                // A name after `?` always starts `?T?`. An upper name is read too, so that a type
                // parameter there is reported by name resolution (E2106).
                if matches!(p.current(), TYPE_NAME | UPPER_NAME) && !p.at_line_start() {
                    if p.at(TYPE_NAME) {
                        path(p);
                    } else {
                        let v = p.start();
                        p.bump();
                        v.complete(p, TYPE_VAR);
                    }
                    if p.at(QUESTION) && !p.at_line_start() {
                        p.bump();
                    } else {
                        p.error(DiagnosticCode::ExpectedToken, "expected `?`");
                    }
                }
                lhs = m.complete(p, REJOIN_EXPR);
            }
            _ => return lhs,
        }
    }
}

fn primary(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let m = p.start();
    let kind = match p.current() {
        INT | FLOAT | STRING_QUOTE | TRIPLE_QUOTE => {
            m.abandon(p);
            return Some(literal(p, interp));
        }
        // `Self` as an expression constructs a handler in its init (`[grammar.expr]`). Where it
        // can be written is checked by name resolution.
        LOWER_NAME | UPPER_NAME | SELF_KW | SELF_TYPE_KW => {
            p.bump();
            NAME_REF
        }
        UNDERSCORE => {
            p.bump();
            UNDERSCORE_EXPR
        }
        TYPE_NAME => {
            path(p);
            PATH_EXPR
        }
        L_PAREN => paren_expr(p),
        L_BRACK => {
            list_expr(p);
            LIST_EXPR
        }
        L_BRACE => {
            m.abandon(p);
            return Some(block(p));
        }
        IF_KW => {
            if_expr(p);
            IF_EXPR
        }
        // Prefix `match x { ... }` is not in the grammar (spec 6.5). It is read in that shape to
        // recover, keeping the arms for the later passes.
        MATCH_KW => {
            p.error(
                DiagnosticCode::PrefixMatch,
                "`match` comes after the value: write `value match { ... }`",
            );
            p.bump();
            expr(p);
            arm_list(p);
            MATCH_EXPR
        }
        WITH_KW => {
            with_expr(p);
            WITH_EXPR
        }
        PROVIDE_KW => {
            provide_expr(p);
            PROVIDE_EXPR
        }
        LOOP_KW => {
            loop_expr(p);
            LOOP_EXPR
        }
        BREAK_KW => {
            p.bump();
            BREAK_EXPR
        }
        // Markup, only in `.emelx` (experimental).
        MARKUP_L_ANGLE => {
            m.abandon(p);
            return Some(super::markup::element(p));
        }
        // The old form `fn(params) { ... }` (E1405, reported by validation). It is read into the
        // node of an anonymous function, so the later passes need not tell the forms apart, and
        // the formatter rewrites it (`[fmt.closure]`).
        FN_KW => {
            p.bump();
            if p.at(L_PAREN) {
                old_lambda_param_list(p);
            } else {
                p.expect(L_PAREN);
            }
            block_or_error(p);
            LAMBDA_EXPR
        }
        _ => {
            m.abandon(p);
            p.err_recover(
                DiagnosticCode::ExpectedNode,
                "expected expression",
                RECOVERY,
            );
            return None;
        }
    };
    Some(m.complete(p, kind))
}

fn interp(p: &mut Parser<'_>) {
    expr(p);
}

/// `()`, `(expr)`, or a tuple of two or more. `(a,)` gets a diagnostic and becomes a tuple.
fn paren_expr(p: &mut Parser<'_>) -> SyntaxKind {
    p.bump_kind(L_PAREN);
    let mut count = 0;
    let mut trailing_comma = false;
    while !p.at(R_PAREN) && !p.at_eof() {
        count += 1;
        if !disabled_provide(p) {
            expr(p);
        }
        trailing_comma = p.eat(COMMA);
        if !trailing_comma {
            break;
        }
    }
    if count == 1 && trailing_comma {
        p.error(
            DiagnosticCode::SingleElementTuple,
            "a tuple needs at least two elements",
        );
    }
    p.expect(R_PAREN);
    match (count, trailing_comma) {
        (0, _) => UNIT_EXPR,
        (1, false) => PAREN_EXPR,
        _ => TUPLE_EXPR,
    }
}

/// `"[" [ expr { "," expr } [ "," ".." expr ] ] "]"`
fn list_expr(p: &mut Parser<'_>) {
    p.bump_kind(L_BRACK);
    let mut has_element = false;
    let mut seen_rest = false;
    while !p.at(R_BRACK) && !p.at_eof() {
        if seen_rest {
            p.error(DiagnosticCode::MisplacedListRest, "`..` must come last");
        }
        if p.at(DOT2) {
            if !has_element {
                p.error(
                    DiagnosticCode::MisplacedListRest,
                    "`..` needs at least one element before it",
                );
            }
            rest_expr(p);
            seen_rest = true;
        } else {
            has_element = true;
            expr(p);
        }
        if !p.eat(COMMA) {
            break;
        }
    }
    p.expect(R_BRACK);
}

/// `..` and the expression after it, if any.
fn rest_expr(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump_kind(DOT2);
    if !matches!(p.current(), COMMA | R_BRACK | R_PAREN) {
        expr(p);
    }
    m.complete(p, REST_EXPR);
}

/// `"(" [ args ] ")"`．
///
/// `args = arg { "," arg } [ "," ".." expr ] | ".." expr`，`arg = expr | lower_name ":" [ expr ]`
///
/// A trailing `..expr` is a partial update of a constructor (spec 5.3); whether the callee is a
/// constructor is not checked here. A bare `..` is also accepted so that `User(name:, ..)` can
/// be read as the left side of a binding.
fn arg_list(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump_kind(L_PAREN);
    let mut seen_named = false;
    let mut seen_spread = false;
    while !p.at(R_PAREN) && !p.at_eof() {
        if seen_spread {
            p.error(DiagnosticCode::MisplacedListRest, "`..` must come last");
        }
        if p.at(LOWER_NAME) && p.nth(1) == COLON {
            let a = p.start();
            p.bump();
            p.bump();
            if !p.at(COMMA) && !p.at(R_PAREN) {
                expr(p);
            }
            a.complete(p, NAMED_ARG);
            seen_named = true;
        } else if p.at(DOT2) {
            let a = p.start();
            p.bump();
            if !p.at(COMMA) && !p.at(R_PAREN) {
                expr(p);
            }
            a.complete(p, SPREAD_ARG);
            seen_spread = true;
        } else {
            if seen_named {
                p.error(
                    DiagnosticCode::PositionalAfterNamed,
                    "positional arguments cannot follow named arguments",
                );
            }
            expr(p);
        }
        if !p.eat(COMMA) {
            break;
        }
    }
    p.expect(R_PAREN);
    m.complete(p, ARG_LIST);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A failed lookahead must survive a rewind to that name. A later
    /// occurrence can still be a statement with the feature disabled.
    #[test]
    fn ensure_lookahead_remembers_only_the_word_at_this_position() {
        let src = "ensure = x\nensure ok instead { 0 }";
        let mut p = Parser::new(src, &crate::lex(src).tokens);
        let start = p.checkpoint();
        assert!(!disabled_ensure_stmt(&mut p));
        assert_eq!(p.position(), 0);
        p.bump();
        p.rewind(start);
        assert!(p.is_lone_ensure());
        for kind in [RESERVED_KW, EQ, LOWER_NAME, NEWLINE] {
            p.bump_kind(kind);
        }
        assert!(!p.is_lone_ensure());
        assert!(disabled_ensure_stmt(&mut p));
        assert!(p.at_eof());
    }
}
