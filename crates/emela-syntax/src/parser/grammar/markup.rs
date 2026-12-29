//! Markup in `.emelx` files (experimental `markup`, `[grammar.markup]`). The lexer makes the tokens
//! of markup only for such a file, so for a `.emel` file this grammar is never entered.
//!
//! The names of the tags, and the holes without an expression, are checked by validation.

use super::expressions::expr;
use super::literal;
use crate::SyntaxKind::{self, *};
use crate::diagnostic::DiagnosticCode;
use crate::parser::{CompletedMarker, Parser};

pub(super) fn element(p: &mut Parser<'_>) -> CompletedMarker {
    let m = p.start();
    p.bump_kind(MARKUP_L_ANGLE);
    let fragment = !p.eat(MARKUP_NAME);
    loop {
        match p.current() {
            MARKUP_NAME => attr(p),
            MARKUP_R_ANGLE | MARKUP_SLASH_R_ANGLE | EOF => break,
            // The lexer has reported it.
            ERROR_TOKEN => p.bump(),
            _ => not_an_attr(p),
        }
    }
    let kind = if fragment {
        MARKUP_FRAGMENT
    } else {
        MARKUP_ELEMENT
    };
    if p.eat(MARKUP_SLASH_R_ANGLE) {
        return m.complete(p, kind);
    }
    if !p.eat(MARKUP_R_ANGLE) {
        // Validation reports the element that is not closed.
        return m.complete(p, kind);
    }
    loop {
        match p.current() {
            MARKUP_TEXT | INTERP_START => text_run(p),
            MARKUP_HOLE_START if at_empty_hole(p) => text_run(p),
            MARKUP_HOLE_START => hole(p),
            MARKUP_L_ANGLE => {
                element(p);
            }
            MARKUP_L_ANGLE_SLASH => {
                let c = p.start();
                p.bump();
                p.eat(MARKUP_NAME);
                p.expect(MARKUP_R_ANGLE);
                c.complete(p, MARKUP_CLOSE);
                break;
            }
            EOF => break,
            // An error token from the lexer (`>` in text); keep it in the tree.
            _ => p.bump(),
        }
    }
    m.complete(p, kind)
}

/// A value in an opening tag without the name of an attribute: `<p {x}/>`.
fn not_an_attr(p: &mut Parser<'_>) {
    p.error(
        DiagnosticCode::ExpectedNode,
        "expected an attribute name, `>` or `/>`",
    );
    let m = p.start();
    match p.current() {
        STRING_QUOTE | TRIPLE_QUOTE => {
            literal(p, |p| {
                expr(p);
            });
        }
        MARKUP_HOLE_START => hole(p),
        _ => p.bump(),
    }
    m.complete(p, ERROR);
}

fn attr(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump_kind(MARKUP_NAME);
    if p.eat(EQ) {
        match p.current() {
            STRING_QUOTE | TRIPLE_QUOTE => {
                literal(p, |p| {
                    expr(p);
                });
            }
            MARKUP_HOLE_START => hole(p),
            _ => p.error(
                DiagnosticCode::ExpectedNode,
                "expected a string literal or `{expression}` as the attribute value",
            ),
        }
    }
    m.complete(p, MARKUP_ATTR);
}

/// `{expr}`. Validation reports a hole without an expression, unless it may be one with only
/// comments ([`text_run`]).
fn hole(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump_kind(MARKUP_HOLE_START);
    if !p.at(MARKUP_HOLE_END) && !p.at_eof() {
        expr(p);
    }
    close(p, MARKUP_HOLE_END);
    m.complete(p, MARKUP_HOLE);
}

/// The `}` of a hole or an interpolation. What is before it is no part of the expression, and is
/// reported once. The lexer has reported a missing `}`.
fn close(p: &mut Parser<'_>, end: SyntaxKind) {
    if !p.at(end) && !p.at_eof() {
        p.expect(end);
        while !p.at_eof() && !p.at(end) {
            p.bump();
        }
    }
    p.eat(end);
}

/// Whether the hole here has no expression. It is then part of the text around it.
fn at_empty_hole(p: &Parser<'_>) -> bool {
    p.at(MARKUP_HOLE_START) && p.nth(1) == MARKUP_HOLE_END
}

fn text_run(p: &mut Parser<'_>) {
    let m = p.start();
    loop {
        match p.current() {
            MARKUP_TEXT => p.bump(),
            MARKUP_HOLE_START if at_empty_hole(p) => hole(p),
            INTERP_START => {
                let i = p.start();
                p.bump();
                expr(p);
                close(p, INTERP_END);
                i.complete(p, INTERP);
            }
            _ => break,
        }
    }
    m.complete(p, MARKUP_TEXT_RUN);
}
