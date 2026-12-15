//! Markup in `.emelx` files (experimental, Project Calyx). The lexer produces the markup tokens
//! only for `.emelx`, so for `.emel` this grammar is never entered.
//!
//! ```text
//! element  = "<" [ name ] { attr } ( "/>" | ">" { child } "</" [ name ] ">" )
//! attr     = name [ "=" ( string | hole ) ]
//! child    = text_run | hole | element
//! text_run = ( text | "#{" expr "}" ) { text | "#{" expr "}" }
//! hole     = "{" expr "}"
//! ```
//!
//! An element without a name is a fragment. Validation checks that the closing name matches.

use super::expressions::expr;
use super::literal;
use crate::SyntaxKind::*;
use crate::diagnostic::DiagnosticCode;
use crate::parser::{CompletedMarker, Parser};

pub(super) fn element(p: &mut Parser<'_>) -> CompletedMarker {
    let m = p.start();
    p.bump_kind(MARKUP_L_ANGLE);
    let fragment = !p.eat(MARKUP_NAME);
    while p.at(MARKUP_NAME) {
        attr(p);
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
        // The lexer has reported what is in the way, or the end of the input.
        while !p.at_eof() && !p.at(MARKUP_R_ANGLE) && !p.at(MARKUP_SLASH_R_ANGLE) {
            p.bump();
        }
        if !p.eat(MARKUP_SLASH_R_ANGLE) && !p.eat(MARKUP_R_ANGLE) {
            return m.complete(p, kind);
        }
    }
    loop {
        match p.current() {
            MARKUP_TEXT | INTERP_START => text_run(p),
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

fn attr(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump_kind(MARKUP_NAME);
    if p.eat(EQ) {
        match p.current() {
            STRING_QUOTE => {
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

fn hole(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump_kind(MARKUP_HOLE_START);
    if p.at(MARKUP_HOLE_END) {
        p.error(
            DiagnosticCode::ExpectedNode,
            "expected an expression in `{}`",
        );
    } else {
        expr(p);
    }
    // Recover inside a broken hole up to its `}`.
    while !p.at_eof() && !p.at(MARKUP_HOLE_END) {
        p.bump();
    }
    p.eat(MARKUP_HOLE_END);
    m.complete(p, MARKUP_HOLE);
}

fn text_run(p: &mut Parser<'_>) {
    let m = p.start();
    loop {
        match p.current() {
            MARKUP_TEXT => p.bump(),
            INTERP_START => {
                let i = p.start();
                p.bump();
                expr(p);
                p.eat(INTERP_END);
                i.complete(p, INTERP);
            }
            _ => break,
        }
    }
    m.complete(p, MARKUP_TEXT_RUN);
}
